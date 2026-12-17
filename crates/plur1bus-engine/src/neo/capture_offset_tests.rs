//! RY-B4: a capture into a populated workspace parses what was appended since the last
//! one, not the whole history again.
#![allow(clippy::unwrap_used, reason = "test assertions")]
use super::*;
use crate::{contract::testing::FakeHost, store::directory::TrustedDirectory};
use std::sync::Arc;

struct Allow;
impl CapturePolicy for Allow {
    fn allowed(&self, _context: &RequestContext) -> Result<bool, EngineError> {
        Ok(true)
    }
}

struct Fixture {
    _root: tempfile::TempDir,
    journal: CaptureJournal,
    principal: Principal,
    agent: AgentContext,
    binding: Binding,
    dir: TrustedDirectory,
}

fn fixture() -> Fixture {
    use crate::context::harness_user_principal;
    use serde_json::json;
    let root = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let host = Arc::new(FakeHost::new(
        root.path().join("state"),
        serde_json::from_value(json!({})).unwrap(),
    ));
    host.set_workspace(&"agent".parse().unwrap(), root.path().to_path_buf());
    let journal = CaptureJournal::open(root.path(), host, Arc::new(Allow)).unwrap();
    let principal: Principal = serde_json::from_value(json!({
        "agentId": "agent", "workspace": format!("workspace-dir:v1:{}", root.path().display()),
        "user": harness_user_principal("owner"), "channel": "telegram", "accountId": "fixture",
        "chat": {"id": "fixture", "kind": "direct"}, "trust": "proved"
    }))
    .unwrap();
    let agent: AgentContext =
        serde_json::from_value(json!({"origin": "user", "background": false})).unwrap();
    let binding = journal.bind(&principal, &agent).unwrap();
    let dir = journal.directory(&binding, true).unwrap().unwrap();
    Fixture {
        _root: root,
        journal,
        principal,
        agent,
        binding,
        dir,
    }
}

fn row(f: &Fixture, id: &str) -> Json {
    let mut row = object(vec![
        ("id", text(id)),
        ("createdAt", text("2026-12-17T10:00:00.000Z")),
        ("content", text("a turn of the populated history")),
    ]);
    capture_plan::stamp(&mut row, &f.binding.ctx).unwrap();
    row
}

/// Publish one new turn through a durable plan and replay, as a capture does.
fn capture(f: &Fixture, id: &str) -> usize {
    let mut plan = vec![Vec::new(); FILES.len()];
    plan[0].push(row(f, id));
    let caller = crate::neo::caller::encode(&f.principal, &f.agent).unwrap();
    journal_io::write_plan(&f.dir, &f.binding.file, &f.binding.proof, &plan, &caller).unwrap();
    let before = journal_io::PARSED.with(std::cell::Cell::get);
    assert_eq!(
        f.journal
            .recover(&f.principal, &f.agent, &Cancel::never())
            .unwrap(),
        1
    );
    journal_io::PARSED.with(std::cell::Cell::get) - before
}

#[test]
fn a_capture_parses_only_the_rows_appended_since_the_previous_one() {
    let f = fixture();
    let history: String = (0..2000)
        .map(|i| format!("{}\n", write_json(&row(&f, &format!("history-{i}")))))
        .collect();
    std::fs::write(f.dir.path().join(FILES[0]), &history).unwrap();
    // The first capture after start-up reads the history once.
    assert!(capture(&f, "first") >= history.len());
    // The next one parses its own rows and plan, not the 2,000 rows again.
    let parsed = capture(&f, "second");
    assert!(
        parsed < history.len() / 10,
        "parsed {parsed} bytes of a {} byte history",
        history.len()
    );
    let turns = journal_io::rows(&f.dir, FILES[0], &Cancel::never()).unwrap();
    assert_eq!(turns.len(), 2002);
}

/// Source rows folded into the record index, the dedupe history and the candidate index
/// during one capture.
fn folded_by(f: &Fixture, id: &str) -> usize {
    let before = super::super::journal_memo::FOLDED.with(std::cell::Cell::get);
    capture(f, id);
    super::super::journal_memo::FOLDED.with(std::cell::Cell::get) - before
}

#[test]
fn the_projections_advance_from_the_previous_offsets_and_rebuild_when_a_file_moved() {
    let f = fixture();
    let history: String = (0..2000)
        .map(|i| format!("{}\n", write_json(&row(&f, &format!("history-{i}")))))
        .collect();
    std::fs::write(f.dir.path().join(FILES[0]), &history).unwrap();
    // Without a previous projection every row is folded into the record index. (RS1b,
    // R-CAP-7: the dedupe history is no longer folded on every capture.)
    assert!(folded_by(&f, "first") >= 2000);
    // Advanced from the remembered offsets: the captured row in the record index, nothing
    // from the 2,000 earlier rows.
    assert!(folded_by(&f, "second") < 10);
    // A projection that is not the one this process wrote is projected from its file again.
    let index = f.dir.path().join("record-index.json");
    let text = std::fs::read_to_string(&index).unwrap();
    std::fs::write(
        &index,
        text.replacen("\"turns\":[", "\"turns\":[\"restored\",", 1),
    )
    .unwrap();
    assert!(folded_by(&f, "third") >= 2000);
    let text = std::fs::read_to_string(&index).unwrap();
    assert!(text.contains("\"restored\""));
    // A source that no longer starts with the folded bytes is folded in full as well.
    let journal = f.dir.path().join(FILES[0]);
    let text = std::fs::read_to_string(&journal).unwrap();
    std::fs::write(&journal, text.replacen("history-0\"", "history-X\"", 1)).unwrap();
    assert!(folded_by(&f, "fourth") >= 2000);
    assert!(folded_by(&f, "fifth") < 10);
}

/// What a restarted process has forgotten: every memo and the seal verdict.
fn restart(f: &Fixture) {
    super::super::journal_memo::forget_all();
    super::super::journal_index::forget_all();
    super::super::candidate_projection::forget_all();
    super::super::derived_seal::forget(f.dir.path());
}

fn indexed_turns(f: &Fixture) -> Vec<String> {
    let index: serde_json::Value =
        serde_json::from_slice(&std::fs::read(f.dir.path().join("record-index.json")).unwrap())
            .unwrap();
    index["ids"]["turns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_str().unwrap().to_owned())
        .collect()
}

/// RS1b (R-CAP-3): after a crash the derived files can be newer than the synced sources
/// only if the device lost ordered writes. The seal written before them shows it, and
/// the restarted process rebuilds them from the sources instead of keeping the lost rows.
#[test]
fn a_derived_index_newer_than_its_source_is_detected_and_rebuilt_after_a_restart() {
    let f = fixture();
    capture(&f, "first");
    let journal = f.dir.path().join(FILES[0]);
    let synced = std::fs::read(&journal).unwrap();
    capture(&f, "second");
    assert!(indexed_turns(&f).contains(&"second".to_owned()));
    // The power loss keeps the derived files and their seal, but not the second row.
    std::fs::write(&journal, &synced).unwrap();
    restart(&f);
    capture(&f, "third");
    let turns = indexed_turns(&f);
    assert!(turns.contains(&"first".to_owned()), "{turns:?}");
    assert!(turns.contains(&"third".to_owned()), "{turns:?}");
    assert!(!turns.contains(&"second".to_owned()), "{turns:?}");
    // The caller replays the lost capture; it is indexed once again.
    capture(&f, "second");
    assert_eq!(
        indexed_turns(&f)
            .iter()
            .filter(|id| *id == "second")
            .count(),
        1
    );
}

/// A restart with sources that still hold everything the derived files reflect keeps the
/// derived files as their starting point (entries for capped rows survive).
#[test]
fn a_derived_index_in_step_with_its_source_survives_a_restart() {
    let f = fixture();
    capture(&f, "first");
    let index = f.dir.path().join("record-index.json");
    let text = std::fs::read_to_string(&index).unwrap();
    // An entry for a row capped long ago: only the index still knows it.
    std::fs::write(
        &index,
        text.replacen("\"turns\":[", "\"turns\":[\"capped\",", 1),
    )
    .unwrap();
    restart(&f);
    capture(&f, "second");
    assert!(indexed_turns(&f).contains(&"capped".to_owned()));
}
