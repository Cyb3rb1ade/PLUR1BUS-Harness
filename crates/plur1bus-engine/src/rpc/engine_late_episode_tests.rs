//! Episodes of messages that come late, of plans whose messages were forgotten meanwhile, and of
//! sessions that a late turn had stopped before.
use super::{
    forget_neo::{card, forget, journal, lines, say, scratch},
    *,
};
use crate::{
    context::RequestContext,
    neo::{episode_store::EpisodeStore, turn_batch::MessageMetadata},
    rpc::diagnostics::reported,
    store::durability_probe::Probe,
};
use std::collections::BTreeMap;

const HOUR: i64 = 3_600_000;
const GREEN: [(&str, &str); 2] = [("user", USER), ("assistant", ASSISTANT)];
const GATE: [(&str, &str); 2] = [
    (
        "user",
        "Please remember that the harbour gate is closed on Sunday.",
    ),
    ("assistant", "I noted the closing day of the harbour gate."),
];
const OAK: [(&str, &str); 2] = [
    (
        "user",
        "Please remember that the new shelves are made of oak.",
    ),
    ("assistant", "I noted what the new shelves are made of."),
];
const HOLIDAY: [(&str, &str); 2] = [
    (
        "user",
        "Please remember that Friday is a public holiday here.",
    ),
    ("assistant", "I noted the holiday on Friday."),
];

/// One person's session. The engine stores the cards; the episodes are made by a store of the
/// test on the same files, in this thread.
struct Session {
    scratch: tempfile::TempDir,
    host: Arc<FakeHost>,
    engine: ProcessEngine,
    store: EpisodeStore,
    context: RequestContext,
    start: i64,
}
fn session() -> Session {
    let scratch = scratch();
    let root = scratch.path();
    let host = neo_host(root);
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    let turn = say(root, "owner-a", "any", &GATE);
    let context = RequestContext::build(&turn.principal, &turn.agent, host.as_ref()).unwrap();
    let base = root.join("db");
    crate::store::paths::secure_dir(&base.join("_neo")).unwrap();
    let store = EpisodeStore::open(
        &base.join("_neo"),
        host.clone(),
        engine_capture::workspace_capture_policy(&base),
        engine.mood.pool(),
    )
    .unwrap();
    let start = host.now_ms();
    reported::take();
    Session {
        scratch,
        host,
        engine,
        store,
        context,
        start,
    }
}
impl Session {
    fn root(&self) -> &Path {
        self.scratch.path()
    }
    fn file(&self, name: &str) -> PathBuf {
        journal(self.root(), name)
    }
    /// The file of the workspace whose name begins like this.
    fn native(&self, prefix: &str) -> PathBuf {
        let files = fs::read_dir(self.file("")).unwrap().flatten();
        let mut found = files.filter(|file| file.file_name().to_string_lossy().starts_with(prefix));
        found.next().unwrap().path()
    }
    /// The Neo step of a run whose messages were said this long after the beginning.
    fn tell(&self, run: &str, said: &[(&str, &str)], at: i64) -> Result<usize, EngineError> {
        self.tell_until(run, said, at, &Cancel::never())
    }
    fn tell_until(
        &self,
        run: &str,
        said: &[(&str, &str)],
        at: i64,
        cancel: &Cancel,
    ) -> Result<usize, EngineError> {
        let turn = say(self.root(), "owner-a", run, said);
        let times: Vec<_> = (0..said.len() as i64)
            .map(|n| MessageMetadata {
                timestamp_ms: Some(self.start + at + n),
                ..MessageMetadata::default()
            })
            .collect();
        self.host
            .set_now_ms(self.host.now_ms().max(self.start + at));
        self.store
            .process_host_messages(&turn, &self.context, &times, cancel)
    }
    /// The latest line of each episode, as what was said in it.
    fn told(&self) -> Vec<Vec<String>> {
        let turns = lines(&self.file("turn-journal.jsonl"));
        let text = |id: &Value| {
            let row = turns.iter().find(|row| row["id"] == *id).unwrap();
            row["content"].as_str().unwrap().to_owned()
        };
        let mut latest = BTreeMap::new();
        for row in lines(&self.file("episodes.jsonl")) {
            let said: Vec<_> = row["memoryIds"]
                .as_array()
                .unwrap()
                .iter()
                .map(text)
                .collect();
            latest.insert(row["id"].as_str().unwrap().to_owned(), said);
        }
        let mut told: Vec<_> = latest.into_values().collect();
        told.sort();
        told
    }
    /// The run stops right after the first line of its episode is written.
    fn cut_off(&self, run: &str, said: &[(&str, &str)], at: i64) {
        let cancel = Cancel::never();
        let probe = Probe::start(&self.file("episodes.jsonl"));
        let stop = cancel.clone();
        probe.after_sync("append-file", move || stop.cancel());
        assert!(self.tell_until(run, said, at, &cancel).is_err());
        drop(probe);
        assert!(self.plan().is_object());
    }
    fn plan(&self) -> Value {
        lines(&self.native("native-episode-pending-")).remove(0)["plan"].clone()
    }
    fn forget(&self, text: &str) {
        let card = card(self.root(), "owner-a", |row| row.text == text);
        forget(&self.engine, self.root(), "owner-a", &card);
    }
    /// The cards of these messages, and nothing else of them.
    fn cards(&self, run: &str, said: &[(&str, &str)]) {
        let run = say(self.root(), "owner-a", run, said);
        assert_eq!(capture(&self.engine, run)["stored"], said.len());
        let directory = self.file("");
        for name in ["turn-journal.jsonl", "episodes.jsonl"] {
            fs::write(directory.join(name), "").unwrap();
        }
        fs::remove_file(self.native("native-hook-state-")).unwrap();
    }
}
fn texts(parts: &[&[(&str, &str)]]) -> Vec<String> {
    let said = parts.iter().copied().flatten();
    said.map(|(_, text)| (*text).to_owned()).collect()
}
fn sorted(mut told: Vec<Vec<String>>) -> Vec<Vec<String>> {
    told.sort();
    told
}

/// What a late turn left behind in earlier versions: the newest line of the open episode has the
/// late messages only, and the state of the session knows nothing of that line.
fn as_a_late_turn_left_it(s: &Session, rebuilt: bool) {
    s.tell("run-b", &OAK, 5 * HOUR).unwrap();
    let state = fs::read_to_string(s.native("native-hook-state-")).unwrap();
    let mut first = lines(&s.file("episodes.jsonl"));
    assert_eq!(first.len(), 1);
    s.tell("run-a", &GATE, 0).unwrap();
    let own = lines(&s.file("episodes.jsonl")).pop().unwrap();
    assert_ne!(own["id"], first[0]["id"]);
    let mut late = own.clone();
    late["id"] = first[0]["id"].clone();
    late["revision"] = json!(1);
    late["continued"] = json!(true);
    first.push(late.clone());
    if rebuilt {
        late["revision"] = json!(2);
        late["nativeRebuildSourceHash"] = json!("0".repeat(64));
        first.push(late);
    }
    let rows: String = first.iter().map(|row| format!("{row}\n")).collect();
    fs::write(s.file("episodes.jsonl"), rows).unwrap();
    // The late messages count as told. The order of the fields matters in this file.
    let list = "\"episodedTurnIds\":[";
    assert_eq!(state.matches(list).count(), 1);
    let ids = own["memoryIds"].as_array().unwrap().iter();
    let ids: String = ids.map(|id| format!("{id},")).collect();
    let state = state.replace(list, &format!("{list}{ids}"));
    fs::write(s.native("native-hook-state-"), state).unwrap();
}

/// Such a session goes on with a new episode. That is reported once, nothing is told twice, and
/// the stored lines stay as they are.
#[test]
fn a_session_that_a_late_turn_had_stopped_goes_on() {
    for rebuilt in [false, true] {
        let s = session();
        as_a_late_turn_left_it(&s, rebuilt);
        let before = fs::read_to_string(s.file("episodes.jsonl")).unwrap();
        // The messages are told, so there is nothing to begin and nothing to report.
        assert_eq!(s.tell("run-a", &GATE, 0).unwrap(), 0);
        assert_eq!(s.tell("run-b", &OAK, 5 * HOUR).unwrap(), 0);
        assert_eq!(reported::take(), []);
        assert_eq!(s.tell("run-c", &GREEN, 5 * HOUR + 60_000).unwrap(), 1);
        assert_eq!(reported::take(), [("neo", "episode-state-behind")]);
        assert_eq!(s.tell("run-d", &HOLIDAY, 5 * HOUR + 120_000).unwrap(), 1);
        assert_eq!(reported::take(), []);
        assert_eq!(
            s.told(),
            sorted(vec![texts(&[&GATE]), texts(&[&GREEN, &HOLIDAY])])
        );
        let after = fs::read_to_string(s.file("episodes.jsonl")).unwrap();
        assert!(after.starts_with(&before));
        s.engine.close(None).unwrap();
    }
}

/// Anything else that does not fit stays an error, and nothing is written.
#[test]
fn a_damaged_episode_is_no_reason_to_begin_a_new_one() {
    type Damage = fn(&mut Vec<Value>);
    let cases: [(&str, Damage); 9] = [
        ("foreign", |rows| {
            rows[1]["ownerUserId"] = json!(crate::context::harness_user_principal("owner-b"));
        }),
        ("foreign before", |rows| {
            rows[0]["ownerUserId"] = json!(crate::context::harness_user_principal("owner-b"));
        }),
        ("revision", |rows| rows[1]["revision"] = json!("one")),
        ("left out", |rows| rows[1]["revision"] = json!(3)),
        ("without messages", |rows| {
            rows[1]["memoryIds"] = json!(null)
        }),
        ("no messages", |rows| rows[1]["memoryIds"] = json!([7])),
        ("its own line is gone", |rows| drop(rows.remove(0))),
        ("other messages", |rows| {
            rows[0]["memoryIds"] = rows[1]["memoryIds"].clone();
        }),
        ("all gone", Vec::clear),
    ];
    for (case, damage) in cases {
        let s = session();
        as_a_late_turn_left_it(&s, false);
        let mut rows = lines(&s.file("episodes.jsonl"));
        damage(&mut rows);
        let rows: String = rows.iter().map(|row| format!("{row}\n")).collect();
        stays_an_error(&s, case, &rows);
    }
    let s = session();
    as_a_late_turn_left_it(&s, false);
    let rows = fs::read_to_string(s.file("episodes.jsonl")).unwrap();
    stays_an_error(&s, "unreadable", &format!("{{\"id\":\n{rows}"));
}
fn stays_an_error(s: &Session, case: &str, rows: &str) {
    fs::write(s.file("episodes.jsonl"), rows).unwrap();
    let state = || fs::read(s.native("native-hook-state-")).unwrap();
    let before = state();
    let result = s.tell("run-c", &GREEN, 5 * HOUR + 60_000);
    assert!(
        matches!(
            result,
            Err(EngineError::Store(
                StoreError::Corrupt | StoreError::InvalidInput
            ))
        ),
        "{case}: {result:?}"
    );
    assert_eq!(reported::take(), [], "{case}");
    let after = fs::read_to_string(s.file("episodes.jsonl")).unwrap();
    assert_eq!(after, rows, "{case}");
    assert_eq!(state(), before, "{case}");
    s.engine.close(None).unwrap();
}

/// A late turn whose messages were forgotten meanwhile gives no episode, and one of which a
/// message is left gives one of that. The open episode goes on.
#[test]
fn a_late_turn_does_not_bring_back_what_was_forgotten() {
    for gone in [&[USER, ASSISTANT][..], &[USER][..]] {
        let s = session();
        s.cards("run-a", &GREEN);
        s.tell("run-b", &OAK, 5 * HOUR).unwrap();
        for text in gone {
            s.forget(text);
        }
        s.tell("run-a", &GREEN, 0).unwrap();
        s.tell("run-c", &HOLIDAY, 5 * HOUR + 60_000).unwrap();
        let mut expected = vec![texts(&[&OAK, &HOLIDAY])];
        if gone.len() == 1 {
            expected.push(vec![ASSISTANT.to_owned()]);
        }
        assert_eq!(s.told(), sorted(expected));
        s.engine.close(None).unwrap();
    }
}

/// A plan was left open by a crash, and one of its messages is forgotten before it is finished.
/// The others get their episode without it, though the host does not send them again.
#[test]
fn an_open_plan_is_told_without_the_message_forgotten_since() {
    let rest = &GREEN[1..];
    for (gone, left) in [(&[USER][..], rest), (&[USER, ASSISTANT][..], &[])] {
        for recovered_at_start in [false, true] {
            let s = session();
            s.cards("run-2", &GREEN);
            s.tell("run-1", &GATE, 0).unwrap();
            let before = fs::read(s.file("episodes.jsonl")).unwrap();
            s.cut_off("run-2", &GREEN, 60_000);
            fs::write(s.file("episodes.jsonl"), &before).unwrap();
            for text in gone {
                s.forget(text);
            }
            if recovered_at_start {
                let report = s.store.recover_pending(&Cancel::never()).unwrap();
                assert_eq!((report.closed, report.deferred.len()), (0, 0));
                assert_eq!(report.episode_revisions, usize::from(!left.is_empty()));
                assert!(s.plan().is_null());
                assert_eq!(s.told(), [texts(&[&GATE, left])]);
            }
            s.tell("run-3", &HOLIDAY, 120_000).unwrap();
            assert_eq!(s.told(), [texts(&[&GATE, left, &HOLIDAY])]);
            assert!(s.plan().is_null());
            let written = fs::read_to_string(s.file("episodes.jsonl")).unwrap();
            assert!(!written.contains(USER));
            assert_eq!(reported::take(), []);
            s.engine.close(None).unwrap();
        }
    }
}

/// The line of the episode was written before the crash. What it tells is not told again, and the
/// session goes on.
#[test]
fn a_plan_whose_episode_was_written_is_not_told_twice() {
    for first in [true, false] {
        let s = session();
        s.cards("run-2", &GREEN);
        if !first {
            s.tell("run-1", &GATE, 0).unwrap();
        }
        s.cut_off("run-2", &GREEN, 60_000);
        s.forget(USER);
        let before = lines(&s.file("episodes.jsonl"));
        s.tell("run-3", &HOLIDAY, 120_000).unwrap();
        assert!(s.plan().is_null());
        let after = lines(&s.file("episodes.jsonl"));
        assert_eq!(after[..before.len()], before);
        let open = if first {
            texts(&[&GREEN])
        } else {
            texts(&[&GATE, &GREEN])
        };
        assert_eq!(s.told(), sorted(vec![open, texts(&[&HOLIDAY])]));
        s.engine.close(None).unwrap();
    }
}

/// A plan that does not fit the files any more is given up as before, and that is reported.
#[test]
fn a_plan_with_a_forgotten_message_that_fits_nothing_is_given_up() {
    let s = session();
    s.cards("run-2", &GREEN);
    s.tell("run-1", &GATE, 0).unwrap();
    let before = fs::read(s.file("episodes.jsonl")).unwrap();
    s.cut_off("run-2", &GREEN, 60_000);
    fs::write(s.file("episodes.jsonl"), &before).unwrap();
    s.forget(USER);
    let path = s.native("native-episode-pending-");
    let plan = fs::read_to_string(&path).unwrap();
    let list = "\"previous\":{";
    assert_eq!(plan.matches(list).count(), 1);
    let other = plan.replace(list, &format!("{list}\"unexpected\":true,"));
    fs::write(&path, other).unwrap();
    s.tell("run-3", &HOLIDAY, 120_000).unwrap();
    assert_eq!(reported::take(), [("neo", "episode-plan-given-up")]);
    assert_eq!(s.told(), [texts(&[&GATE, &HOLIDAY])]);
    s.engine.close(None).unwrap();
}
