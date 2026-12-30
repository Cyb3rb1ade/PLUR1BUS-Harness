//! RY-B4: a capture into a populated workspace parses what was appended since the last
//! one, not the whole history again.
#![allow(clippy::unwrap_used, reason = "test assertions")]
use super::*;
use crate::{contract::testing::FakeHost, store::directory::TrustedDirectory};
use std::sync::Arc;

/// Allows until it is switched off, and counts how often it was asked.
#[derive(Default)]
struct Policy {
    off: std::sync::atomic::AtomicBool,
    asked: std::sync::atomic::AtomicUsize,
}
impl CapturePolicy for Policy {
    fn allowed(&self, _context: &RequestContext) -> Result<bool, EngineError> {
        use std::sync::atomic::Ordering::SeqCst;
        self.asked.fetch_add(1, SeqCst);
        Ok(!self.off.load(SeqCst))
    }
}

struct Fixture {
    _root: tempfile::TempDir,
    host: Arc<FakeHost>,
    policy: Arc<Policy>,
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
    let policy = Arc::new(Policy::default());
    let journal = CaptureJournal::open(root.path(), host.clone(), policy.clone()).unwrap();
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
        host,
        policy,
        journal,
        principal,
        agent,
        binding,
        dir,
    }
}

/// R-CAP-5: one decision serves the write steps of one capture, never the next capture on
/// the same thread, and never work that hands text to a provider.
#[test]
fn a_decision_is_reused_only_by_the_write_steps_of_its_own_capture() {
    use std::sync::atomic::Ordering::SeqCst;
    let f = fixture();
    let check = || {
        f.journal
            .check(&f.binding, &f.principal, &f.agent, &Cancel::never())
    };
    let asked = || f.policy.asked.swap(0, SeqCst);
    asked();
    let first = crate::store::durability::Capture::begin();
    check().unwrap();
    check().unwrap();
    assert_eq!(asked(), 1);
    {
        let _afresh = DecideAfresh::begin();
        check().unwrap();
        check().unwrap();
        assert_eq!(asked(), 2);
        f.policy.off.store(true, SeqCst);
        check().unwrap_err();
        f.policy.off.store(false, SeqCst);
    }
    asked();
    check().unwrap();
    assert_eq!(asked(), 0);
    drop(first);
    f.policy.off.store(true, SeqCst);
    let _second = crate::store::durability::Capture::begin();
    check().unwrap_err();
}

/// That decision is the one of the caller whose capture it is. A plan that a request from another chat left
/// open is written on the authority of that request, and it is asked for it at every step.
#[test]
fn a_plan_of_another_caller_is_proved_at_every_step() {
    use std::sync::atomic::Ordering::SeqCst;
    const ROWS: usize = 6;
    let asked_for = |chat: &str| {
        let f = fixture();
        let mut planned_by = serde_json::to_value(&f.principal).unwrap();
        planned_by["chat"]["id"] = chat.into();
        let planned_by = serde_json::from_value(planned_by).unwrap();
        let caller = crate::neo::caller::encode(&planned_by, &f.agent).unwrap();
        let mut plan = vec![Vec::new(); FILES.len()];
        plan[0].extend((0..ROWS).map(|n| row(&f, &format!("row-{n}"))));
        journal_io::write_plan(&f.dir, &f.binding.file, &f.binding.proof, &plan, &caller).unwrap();
        f.policy.asked.store(0, SeqCst);
        let capture = crate::store::durability::Capture::begin();
        f.journal
            .recover(&f.principal, &f.agent, &Cancel::never())
            .unwrap();
        drop(capture);
        let written = journal_io::rows(&f.dir, FILES[0], &Cancel::never()).unwrap();
        assert_eq!(written.len(), ROWS);
        f.policy.asked.load(SeqCst)
    };
    let (own, others) = (asked_for("fixture"), asked_for("another"));
    assert!(own < ROWS && others > own + ROWS, "{own} and {others}");
}

/// Whether the journal has a turn is known only to the capture that put it there, and only of that turn,
/// that person and that workspace. Everybody else looks.
#[test]
fn only_the_capture_that_wrote_a_turn_knows_that_the_journal_has_it() {
    let f = fixture();
    let turn = |run: &str| -> TurnRecord {
        serde_json::from_value(serde_json::json!({
        "agentId":"agent","principal":f.principal,"agent":f.agent,"runId":run,
        "sessionKey":"session","incognito":false,"messages":[
            {"role":"user","content":"Every new service requires a documented recovery procedure."}
        ]}))
        .unwrap()
    };
    let has = |turn: &TurnRecord, ctx: &RequestContext| f.journal.has(turn, ctx).unwrap();
    let (this, another, ctx) = (turn("this"), turn("another"), f.binding.ctx.clone());
    let capture = crate::store::durability::Capture::begin();
    assert!(!has(&this, &ctx));
    f.journal.record(&this, &ctx, &Cancel::never()).unwrap();
    assert!(has(&this, &ctx));
    assert!(!has(&another, &ctx));
    let (mut person, mut workspace) = (ctx.clone(), ctx.clone());
    person.owner_user_id = "somebody-else".into();
    workspace.workspace_key = "elsewhere".into();
    assert!(!has(&this, &person) && !has(&this, &workspace));
    drop(capture);
    assert!(!has(&this, &ctx));
    let _next = crate::store::durability::Capture::begin();
    assert!(!has(&this, &ctx));
}

/// Tells a story about every episode; the owner may switch capture off meanwhile.
struct Narrator {
    revokes: Option<Arc<Policy>>,
    calls: std::sync::atomic::AtomicUsize,
}
impl crate::contract::LlmPort for Narrator {
    fn complete(
        &self,
        _params: crate::contract::LlmParams,
        _cancel: &Cancel,
    ) -> Result<crate::contract::LlmResult, crate::contract::HostError> {
        use std::sync::atomic::Ordering::SeqCst;
        self.calls.fetch_add(1, SeqCst);
        if let Some(policy) = &self.revokes {
            policy.off.store(true, SeqCst);
        }
        Ok(crate::contract::LlmResult {
            text: serde_json::json!({"title":"A told title","summary":"A told summary",
                "narrativeArc":"decision","topics":[],"people":[],"emotion":"joy"})
            .to_string(),
            usage: None,
            model: None,
        })
    }
}

/// The enrichment of an episode hands text to a provider too. A revocation while that works
/// counts at once, also inside a capture: what comes back is not published.
#[test]
fn a_revocation_during_the_enrichment_of_an_episode_publishes_nothing() {
    use crate::{capture::emotion_pool::EmotionalPool, neo::episode_store::EpisodeStore};
    use serde_json::json;
    for revoked in [false, true] {
        let f = fixture();
        let narrator = Arc::new(Narrator {
            revokes: revoked.then(|| f.policy.clone()),
            calls: Default::default(),
        });
        let mood = Arc::new(EmotionalPool::new(f.host.clone(), json!({})));
        let episodes = EpisodeStore::open(f._root.path(), f.host.clone(), f.policy.clone(), mood)
            .unwrap()
            .with_narrative(narrator.clone());
        let turn: TurnRecord = serde_json::from_value(json!({
            "agentId":"agent","principal":f.principal,"agent":f.agent,"runId":"run",
            "sessionKey":"session","incognito":false,"messages":[
                {"role":"user","content":"The release planning meeting takes place every Thursday morning."},
                {"role":"assistant","content":"The team records technical decisions in the project documentation."},
                {"role":"user","content":"Every new service requires a documented recovery procedure."}
            ]}))
        .unwrap();
        let capture = crate::store::durability::Capture::begin();
        let result = episodes.process(&turn, &f.binding.ctx, &Cancel::never());
        drop(capture);
        assert_eq!(result.is_err(), revoked, "{result:?}");
        assert_eq!(narrator.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        let published = std::fs::read_to_string(f.dir.path().join("episodes.jsonl"))
            .unwrap_or_default()
            .contains("A told title");
        assert_eq!(published, !revoked);
    }
}

/// The enrichment has asked for the last time and is allowed; the owner switches capture off
/// before the plan is prepared, or before it is published. Neither goes on.
#[test]
fn a_revocation_after_the_enrichment_of_an_episode_publishes_nothing() {
    use crate::{
        capture::emotion_pool::EmotionalPool,
        neo::episode_store::{EpisodeStore, PUBLISHING},
    };
    use serde_json::json;
    use std::sync::atomic::Ordering::SeqCst;
    for revoked_at in ["never", "prepare", "publish"] {
        let f = fixture();
        let narrator = Arc::new(Narrator {
            revokes: None,
            calls: Default::default(),
        });
        let mood = Arc::new(EmotionalPool::new(f.host.clone(), json!({})));
        let episodes = EpisodeStore::open(f._root.path(), f.host.clone(), f.policy.clone(), mood)
            .unwrap()
            .with_narrative(narrator.clone());
        let turn: TurnRecord = serde_json::from_value(json!({
            "agentId":"agent","principal":f.principal,"agent":f.agent,"runId":"run",
            "sessionKey":"session","incognito":false,"messages":[
                {"role":"user","content":"The release planning meeting takes place every Thursday morning."},
                {"role":"assistant","content":"The team records technical decisions in the project documentation."},
                {"role":"user","content":"Every new service requires a documented recovery procedure."}
            ]}))
        .unwrap();
        let policy = f.policy.clone();
        PUBLISHING.set(Some(Box::new(move |step| {
            if step == revoked_at {
                policy.off.store(true, SeqCst);
            }
        })));
        let capture = crate::store::durability::Capture::begin();
        let result = episodes.process(&turn, &f.binding.ctx, &Cancel::never());
        drop(capture);
        PUBLISHING.set(None);
        assert_eq!(
            result.is_err(),
            revoked_at != "never",
            "{revoked_at}: {result:?}"
        );
        assert_eq!(narrator.calls.load(SeqCst), 1);
        let published = std::fs::read_to_string(f.dir.path().join("episodes.jsonl"))
            .unwrap_or_default()
            .contains("A told title");
        assert_eq!(published, revoked_at == "never", "{revoked_at}");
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

/// RY-B2 handoff 4: a journal the plan writes no row to, with a torn last line, has its
/// tail cut and nothing appended. The cut file is still rechecked around the directory
/// sync: a file swapped in during that sync is refused.
#[cfg(unix)]
#[test]
fn a_tail_cut_that_publishes_no_row_is_rechecked_before_the_directory_sync() {
    let f = fixture();
    capture(&f, "first");
    let candidates = f.dir.path().join(FILES[1]);
    std::fs::write(&candidates, b"{\"id\":\"torn").unwrap();
    let probe = crate::store::durability_probe::Probe::start(f.dir.path());
    let swapped = candidates.clone();
    probe.after_sync("trusted-directory", move || {
        let copy = swapped.with_extension("copy");
        std::fs::copy(&swapped, &copy).unwrap();
        std::fs::rename(&copy, &swapped).unwrap();
    });
    let mut plan = vec![Vec::new(); FILES.len()];
    plan[0].push(row(&f, "second"));
    let caller = crate::neo::caller::encode(&f.principal, &f.agent).unwrap();
    journal_io::write_plan(&f.dir, &f.binding.file, &f.binding.proof, &plan, &caller).unwrap();
    let result = f.journal.recover(&f.principal, &f.agent, &Cancel::never());
    assert!(
        matches!(result, Err(EngineError::Store(StoreError::UntrustedPath))),
        "{result:?}"
    );
    // The tail was cut; nothing was appended to that journal.
    assert_eq!(std::fs::read(&candidates).unwrap(), b"");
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

/// The simulated restart of one workspace leaves the memos of every other workspace alone:
/// the memos are process-wide and the tests run in parallel. (Before, `restart` cleared
/// them all, and a parallel test's second capture parsed its whole history again.)
#[test]
fn a_restart_of_one_workspace_keeps_the_memos_of_another() {
    let (kept, restarted) = (fixture(), fixture());
    let history: String = (0..500)
        .map(|i| format!("{}\n", write_json(&row(&kept, &format!("history-{i}")))))
        .collect();
    std::fs::write(kept.dir.path().join(FILES[0]), &history).unwrap();
    capture(&kept, "first");
    capture(&restarted, "first");
    restart(&restarted);
    assert!(folded_by(&kept, "second") < 10);
}

/// What a restarted process has forgotten: every memo and the seal verdict.
fn restart(f: &Fixture) {
    // Only this fixture's directory: the memos are process-wide and tests run in parallel.
    super::super::journal_memo::forget_under(f.dir.path());
    super::super::journal_index::forget_under(f.dir.path());
    super::super::candidate_projection::forget_under(f.dir.path());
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

fn history_rows(f: &Fixture, n: usize) -> String {
    (0..n)
        .map(|i| format!("{}\n", write_json(&row(f, &format!("history-{i}")))))
        .collect()
}

/// Review W4: every projection falls back to the full path when advancing fails.
#[test]
fn a_failed_advance_falls_back_to_the_full_projection() {
    use super::super::{candidate_projection, journal_index, memo_lru};
    let f = fixture();
    std::fs::write(f.dir.path().join(FILES[0]), history_rows(&f, 20)).unwrap();
    capture(&f, "first");
    let cancel = Cancel::never();
    memo_lru::fail_next("record-index");
    assert_eq!(
        journal_index::project(&f.dir, &cancel).unwrap(),
        journal_index::project_full(&f.dir, &cancel).unwrap()
    );
    assert!(!memo_lru::injected("record-index"));
    memo_lru::fail_next("candidate-index");
    assert_eq!(
        candidate_projection::rebuild(&f.dir, &[], &cancel).unwrap(),
        candidate_projection::rebuild_full(&f.dir, &[], &cancel).unwrap()
    );
    assert!(!memo_lru::injected("candidate-index"));
}

/// Keep the evidence of these rows of the turn journal, as a cap does that takes them.
fn take(f: &Fixture, rows: std::ops::Range<usize>) {
    use super::super::append_history;
    let cancel = Cancel::never();
    let live = journal_io::shared_rows(&f.dir, FILES[0], &cancel).unwrap();
    append_history::preserve_removed(&f.dir, 0, live[rows].iter(), 0, &cancel, &|| Ok(())).unwrap();
}

/// The evidence goes on from what is remembered of it, in the order in which rows went, and a
/// row counts once however often its cap was tried.
#[test]
fn the_dedupe_history_goes_on_from_the_remembered_one() {
    use super::super::append_history;
    let f = fixture();
    std::fs::write(f.dir.path().join(FILES[0]), history_rows(&f, 20)).unwrap();
    take(&f, 0..10);
    take(&f, 0..10);
    take(&f, 5..20);
    let kept = append_history::read(&f.dir, &Cancel::never()).unwrap();
    let ids: Vec<_> = kept[0]
        .iter()
        .map(|row| journal_io::id(row).unwrap())
        .collect();
    let live = journal_io::shared_rows(&f.dir, FILES[0], &Cancel::never()).unwrap();
    let expected: Vec<_> = live
        .iter()
        .map(|row| journal_io::id(row).unwrap())
        .collect();
    assert_eq!(ids, expected);
}

/// Nobody asks for an entry of the embedding queue whose target is known already.
#[test]
fn the_embedding_queue_leaves_no_evidence() {
    use super::super::append_history;
    let f = fixture();
    let queue = FILES
        .iter()
        .position(|name| *name == "embedding-queue.jsonl");
    let entry = [row(&f, "queued")];
    let cancel = Cancel::never();
    append_history::preserve_removed(&f.dir, queue.unwrap(), entry.iter(), 0, &cancel, &|| Ok(()))
        .unwrap();
    assert!(!f.dir.path().join("native-append-history.json").exists());
}

/// Review W3 (P8): a dedupe history replaced by another writer is the starting point, not
/// the remembered one; its extra evidence survives.
#[test]
fn a_dedupe_history_from_another_writer_is_kept() {
    use super::super::append_history;
    let f = fixture();
    std::fs::write(f.dir.path().join(FILES[0]), history_rows(&f, 2)).unwrap();
    let cancel = Cancel::never();
    take(&f, 0..1);
    let path = f.dir.path().join("native-append-history.json");
    let mut history: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let mut foreign = history["records"][0][0].clone();
    foreign["id"] = serde_json::json!("from-another-writer");
    history["records"][0].as_array_mut().unwrap().push(foreign);
    std::fs::write(&path, format!("{history}\n")).unwrap();
    take(&f, 0..2);
    let kept = append_history::read(&f.dir, &cancel).unwrap();
    assert_eq!(kept[0].len(), 3);
    assert!(kept[0]
        .iter()
        .any(|row| journal_io::id(row).unwrap() == JsString::from("from-another-writer")));
}

/// Review W3 (P5): a source shorter than the remembered offset, read without a capture
/// appending to it again, takes the full path without underflow.
#[test]
fn a_source_shorter_than_the_remembered_offset_takes_the_full_path() {
    use super::super::{candidate_projection, journal_index};
    let f = fixture();
    std::fs::write(f.dir.path().join(FILES[0]), history_rows(&f, 40)).unwrap();
    capture(&f, "first");
    std::fs::write(f.dir.path().join(FILES[0]), history_rows(&f, 3)).unwrap();
    let cancel = Cancel::never();
    let before = super::super::journal_memo::FOLDED.with(std::cell::Cell::get);
    assert_eq!(
        journal_index::project(&f.dir, &cancel).unwrap(),
        journal_index::project_full(&f.dir, &cancel).unwrap()
    );
    assert_eq!(
        candidate_projection::rebuild(&f.dir, &[], &cancel).unwrap(),
        candidate_projection::rebuild_full(&f.dir, &[], &cancel).unwrap()
    );
    // The three remaining rows were folded again from the file, not skipped.
    assert!(super::super::journal_memo::FOLDED.with(std::cell::Cell::get) - before >= 3);
}

/// Review P16: a fold with a winning row the projection leaves out is not remembered, so
/// the next rebuild folds everything again instead of keeping that row's position.
#[test]
fn a_fold_with_an_unindexed_winner_is_not_remembered() {
    use super::super::candidate_projection;
    let f = fixture();
    let mut lines = String::new();
    for i in 0..30 {
        let mut candidate = row(&f, &format!("candidate-{i}"));
        if i == 7 {
            super::super::derived_fields::set(&mut candidate, "__parseError", Json::Bool(true))
                .unwrap();
        }
        lines.push_str(&write_json(&candidate));
        lines.push('\n');
    }
    std::fs::write(f.dir.path().join(FILES[1]), &lines).unwrap();
    let cancel = Cancel::never();
    let first = candidate_projection::rebuild(&f.dir, &[], &cancel).unwrap();
    std::fs::write(f.dir.path().join("candidate-index.jsonl"), &first).unwrap();
    let before = super::super::journal_memo::FOLDED.with(std::cell::Cell::get);
    let second = candidate_projection::rebuild(&f.dir, &[], &cancel).unwrap();
    assert_eq!(second, first);
    assert!(super::super::journal_memo::FOLDED.with(std::cell::Cell::get) - before >= 30);
}
