//! RY-B4: captures advance the derived indexes from verified source offsets. Each case
//! leaves the files the way a crash, a cap or another writer can leave them between two
//! captures in the same process, then checks the second capture against what a complete
//! rebuild yields. Debug builds also compare every advanced projection with the full one.
#![allow(clippy::unwrap_used, clippy::panic, reason = "fixture assertions")]
#[path = "recall_support.rs"]
mod support;
use plur1bus_engine::{
    capture::shared_scope::CapturePolicy,
    context::{harness_user_principal, RequestContext},
    contract::{Cancel, EngineError, TurnRecord},
    neo::{capture_journal::CaptureJournal, merged::Layout},
};
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{atomic::Ordering, Arc},
};

struct Allow;
impl CapturePolicy for Allow {
    fn allowed(&self, _: &RequestContext) -> Result<bool, EngineError> {
        Ok(true)
    }
}
fn turn(root: &Path, run: &str) -> TurnRecord {
    serde_json::from_value(json!({
        "agentId":"alpha",
        "principal":{"agentId":"alpha","workspace":format!("workspace-dir:v1:{}",root.display()),
            "user":harness_user_principal("one"),"channel":"telegram","accountId":"fixture",
            "chat":{"id":"fixture","kind":"direct"},"trust":"proved"},
        "agent":{"origin":"user","background":false},"runId":run,"sessionKey":format!("session-{run}"),
        "incognito":false,"messages":[
            {"role":"user","content":format!("Architecture decision chosen for {run}")},
            {"role":"assistant","content":format!("I will plan the implementation of {run}")},
            {"role":"user","content":format!("yes exactly, {run}")},
            {"role":"assistant","content":format!("maybe we could use a queue for {run}")},
            {"role":"user","content":format!("never leak workspace data of {run}")}
        ]
    }))
    .unwrap()
}
struct Fixture {
    root: tempfile::TempDir,
    journal: CaptureJournal,
    context: RequestContext,
    directory: PathBuf,
}
fn setup() -> Fixture {
    let root = support::canonical_tempdir();
    let host = Arc::new(support::TestHost::new(root.path().join("state")));
    host.set_workspace("alpha", root.path().into());
    host.time.store(1_794_139_200_000, Ordering::SeqCst);
    let first = turn(root.path(), "first");
    let context = RequestContext::build(&first.principal, &first.agent, host.as_ref()).unwrap();
    let directory = root
        .path()
        .join("workspaces")
        .join(Layout::for_key(&context.workspace_key).canonical);
    let journal = CaptureJournal::open(root.path(), host, Arc::new(Allow)).unwrap();
    let f = Fixture {
        root,
        journal,
        context,
        directory,
    };
    // The first capture fills every journal and remembers the offsets it projected.
    assert_eq!(f.capture("first").turns, 5);
    f
}
impl Fixture {
    fn capture(&self, run: &str) -> plur1bus_engine::neo::capture_journal::JournalResult {
        self.journal
            .record(
                &turn(self.root.path(), run),
                &self.context,
                &Cancel::never(),
            )
            .unwrap()
    }
    fn path(&self, name: &str) -> PathBuf {
        self.directory.join(name)
    }
    fn rows(&self, name: &str) -> Vec<Value> {
        fs::read_to_string(self.path(name))
            .unwrap()
            .lines()
            .filter(|line| !line.is_empty())
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
    fn record_index(&self) -> Value {
        serde_json::from_slice(&fs::read(self.path("record-index.json")).unwrap()).unwrap()
    }
    /// Replace a file through a new inode, as an atomic writer or a restore does.
    fn replace(&self, name: &str, bytes: &[u8]) {
        let staged = self.path(".offsets-staged");
        fs::write(&staged, bytes).unwrap();
        fs::rename(&staged, self.path(name)).unwrap();
    }
}
fn ids(value: &Value) -> Vec<String> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect()
}
fn row_ids(rows: &[Value]) -> Vec<String> {
    rows.iter()
        .map(|row| row["id"].as_str().unwrap().to_owned())
        .collect()
}

/// A killed append leaves part of a line behind. The next capture removes it, appends after
/// the last complete line and indexes exactly the complete rows.
#[test]
fn a_torn_last_line_is_cut_and_the_next_capture_indexes_complete_rows() {
    let f = setup();
    let before = f.rows("memory-candidates.jsonl").len();
    let mut file = fs::OpenOptions::new()
        .append(true)
        .open(f.path("memory-candidates.jsonl"))
        .unwrap();
    file.write_all(b"{\"id\":\"torn-candidate\",\"statem")
        .unwrap();
    drop(file);
    let added = f.capture("second").candidates;
    assert!(added > 0);
    let candidates = f.rows("memory-candidates.jsonl");
    assert_eq!(candidates.len(), before + added);
    assert!(!row_ids(&candidates).contains(&"torn-candidate".to_owned()));
    let mut indexed = row_ids(&f.rows("candidate-index.jsonl"));
    indexed.sort();
    let mut expected = row_ids(&candidates);
    expected.sort();
    assert_eq!(indexed, expected);
}

/// A source shorter than the remembered offset (a cap or repair rewrote it) is projected
/// from its complete bytes. Keys of removed rows stay, as the full projection keeps them.
#[test]
fn an_offset_past_the_end_of_a_source_projects_the_whole_file_again() {
    let f = setup();
    let before = ids(&f.record_index()["ids"]["turns"]);
    let turns = fs::read_to_string(f.path("turn-journal.jsonl")).unwrap();
    let first = turns.split_inclusive('\n').next().unwrap();
    f.replace("turn-journal.jsonl", first.as_bytes());
    assert_eq!(f.capture("second").turns, 5);
    let after = ids(&f.record_index()["ids"]["turns"]);
    assert_eq!(after.len(), before.len() + 5);
    assert_eq!(after[..before.len()], before[..]);
    assert_eq!(f.rows("turn-journal.jsonl").len(), 6);
}

/// Rows appended after the last projection, as an earlier capture leaves them when it is
/// killed between its source sync and its projections, reach every index.
#[test]
fn a_projection_older_than_its_journal_catches_up_with_the_appended_rows() {
    let f = setup();
    let mut extra = f.rows("turn-journal.jsonl").pop().unwrap();
    extra["id"] = json!("appended-before-a-crash");
    let mut file = fs::OpenOptions::new()
        .append(true)
        .open(f.path("turn-journal.jsonl"))
        .unwrap();
    writeln!(file, "{extra}").unwrap();
    drop(file);
    f.capture("second");
    let turns = ids(&f.record_index()["ids"]["turns"]);
    assert!(turns.contains(&"appended-before-a-crash".to_owned()));
    let history: Value =
        serde_json::from_slice(&fs::read(f.path("native-append-history.json")).unwrap()).unwrap();
    assert!(history["records"][0]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["id"] == "appended-before-a-crash"));
}

/// A projection file that is not the one this process wrote (a newer writer's, a restored
/// copy) is the starting point, exactly as for a full projection: its keys survive.
#[test]
fn a_projection_newer_than_the_remembered_one_is_projected_from_the_file() {
    let f = setup();
    let mut index = f.record_index();
    index["ids"]["turns"]
        .as_array_mut()
        .unwrap()
        .push(json!("kept-from-a-newer-writer"));
    index["embeddingQueue"]["statuses"]["queued-by-a-newer-writer"] = json!("done");
    f.replace("record-index.json", format!("{index}\n").as_bytes());
    let mut candidates = f.rows("candidate-index.jsonl");
    let mut newer = candidates[0].clone();
    newer["id"] = json!("indexed-by-a-newer-writer");
    candidates.push(newer);
    let text: String = candidates.iter().map(|row| format!("{row}\n")).collect();
    f.replace("candidate-index.jsonl", text.as_bytes());
    f.capture("second");
    let index = f.record_index();
    assert!(ids(&index["ids"]["turns"]).contains(&"kept-from-a-newer-writer".to_owned()));
    assert_eq!(
        index["embeddingQueue"]["statuses"]["queued-by-a-newer-writer"],
        "done"
    );
    assert!(
        row_ids(&f.rows("candidate-index.jsonl")).contains(&"indexed-by-a-newer-writer".to_owned())
    );
}

/// A source replaced by a new inode of the same length with other bytes is not mistaken for
/// the remembered one: the statuses and candidates come from the new content.
#[test]
fn a_replaced_source_of_the_same_length_is_projected_from_its_new_bytes() {
    let f = setup();
    let queue = fs::read_to_string(f.path("embedding-queue.jsonl")).unwrap();
    let skipped = queue.replace("\"status\":\"pending\"", "\"status\":\"skipped\"");
    assert_eq!(skipped.len(), queue.len());
    f.replace("embedding-queue.jsonl", skipped.as_bytes());
    // Flip the case of the first statement's first letter: same length, other bytes.
    let mut candidates = fs::read(f.path("memory-candidates.jsonl")).unwrap();
    let marker = b"\"statement\":\"";
    let at = candidates
        .windows(marker.len())
        .position(|w| w == marker)
        .unwrap()
        + marker.len();
    assert!(candidates[at].is_ascii_alphabetic());
    candidates[at] ^= 0x20;
    f.replace("memory-candidates.jsonl", &candidates);
    let revised: Value = serde_json::from_slice(
        candidates
            .split(|b| *b == b'\n')
            .find(|line| line.windows(marker.len()).any(|w| w == marker))
            .unwrap(),
    )
    .unwrap();
    f.capture("second");
    let statuses = f.record_index()["embeddingQueue"]["statuses"].clone();
    let first_queue: Vec<_> = skipped
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect();
    assert!(!first_queue.is_empty());
    for row in &first_queue {
        assert_eq!(statuses[row["id"].as_str().unwrap()], "skipped");
    }
    let indexed = f
        .rows("candidate-index.jsonl")
        .into_iter()
        .find(|row| row["id"] == revised["id"])
        .unwrap();
    assert_eq!(indexed["statement"], revised["statement"]);
}

/// Many captures in a row keep every index equal to a complete rebuild.
#[test]
fn consecutive_captures_keep_every_index_complete() {
    let f = setup();
    for run in 0..6 {
        assert_eq!(f.capture(&format!("run-{run}")).turns, 5);
    }
    let turns = f.rows("turn-journal.jsonl");
    assert_eq!(turns.len(), 35);
    let mut indexed = ids(&f.record_index()["ids"]["turns"]);
    indexed.sort();
    let mut expected = row_ids(&turns);
    expected.sort();
    assert_eq!(indexed, expected);
    let queue = f.rows("embedding-queue.jsonl");
    let statuses = f.record_index()["embeddingQueue"]["statuses"].clone();
    assert_eq!(statuses.as_object().unwrap().len(), queue.len());
}
