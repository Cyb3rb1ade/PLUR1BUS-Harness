//! Startup discovers and replays only physically bound native Neo plans, without new turns.
#![allow(clippy::unwrap_used, clippy::panic, reason = "fixture assertions")]
#[path = "recall_support.rs"]
mod support;
use plur1bus_engine::{
    capture::shared_scope::CapturePolicy,
    context::{harness_user_principal, RequestContext},
    contract::{Cancel, EngineError, TurnRecord},
    neo::{episode_store::EpisodeStore, merged::Layout, session_store::SessionStore},
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

#[path = "support/neo_episode.rs"]
mod fixtures;
use fixtures::*;
fn reopen(f: &Fixture) -> EpisodeStore {
    let mood = Arc::new(plur1bus_engine::capture::emotion_pool::EmotionalPool::new(
        f.host.clone(),
        json!({}),
    ));
    EpisodeStore::open(f.root.path(), f.host.clone(), f.policy.clone(), mood).unwrap()
}
#[test]
fn startup_finishes_prepared_episode_checkpoint_without_a_new_message() {
    let f = setup();
    assert_eq!(
        reopen(&f)
            .recover_pending(&Cancel::never())
            .unwrap()
            .bindings,
        0
    );
    assert!(!f.directory.exists());
    f.policy.stop_after_first.store(true, Ordering::SeqCst);
    assert!(f
        .journal
        .process(&f.turn, &f.context, &Cancel::never())
        .is_err());
    let original = fs::read(f.directory.join("episodes.jsonl")).unwrap();
    f.policy.stop_after_first.store(false, Ordering::SeqCst);
    f.policy.allowed.store(true, Ordering::SeqCst);
    let recovery = reopen(&f);
    let report = recovery.recover_pending(&Cancel::never()).unwrap();
    assert_eq!(report.bindings, 1);
    assert_eq!(report.capture_records, 0);
    assert_eq!(report.episode_revisions, 0);
    assert_eq!(
        original,
        fs::read(f.directory.join("episodes.jsonl")).unwrap()
    );
    let state = SessionStore::open(f.root.path(), f.host.clone()).unwrap();
    assert_eq!(
        state
            .read(
                &f.turn.principal,
                &f.turn.agent,
                &plur1bus_engine::text::js::JsString::from("stable-session"),
                &Cancel::never()
            )
            .unwrap()
            .count,
        5.
    );
    assert_eq!(
        recovery.recover_pending(&Cancel::never()).unwrap().bindings,
        0
    );
}
#[test]
fn startup_replays_capture_rows_but_does_not_invent_unprepared_episodes() {
    let f = setup();
    let policy = Arc::new(Policy {
        allowed: AtomicBool::new(true),
        stop_after_first: AtomicBool::new(true),
        journal: f.directory.join("turn-journal.jsonl"),
    });
    let journal = plur1bus_engine::neo::capture_journal::CaptureJournal::open(
        f.root.path(),
        f.host.clone(),
        policy,
    )
    .unwrap();
    assert!(journal
        .record(&f.turn, &f.context, &Cancel::never())
        .is_err());
    let report = reopen(&f).recover_pending(&Cancel::never()).unwrap();
    assert_eq!(report.bindings, 1);
    assert_eq!(report.capture_records, 25);
    assert_eq!(report.episode_revisions, 0);
    assert_eq!(rows(&f.directory, "turn-journal.jsonl").len(), 5);
    assert!(!f.directory.join("episodes.jsonl").exists());
}
/// Journal files of the workspace directory and their bytes, excluding prepared plans.
fn journals(directory: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out: Vec<_> = fs::read_dir(directory)
        .unwrap()
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "jsonl"))
        .map(|entry| {
            (
                entry.file_name().to_string_lossy().into_owned(),
                fs::read(entry.path()).unwrap(),
            )
        })
        .collect();
    out.sort();
    out
}
/// RE-D159: a revoked policy closes the binding's prepared plans; journals stay as written.
#[test]
fn revoked_startup_policy_closes_pending_plans_and_keeps_written_journals() {
    let f = setup();
    f.policy.stop_after_first.store(true, Ordering::SeqCst);
    assert!(f
        .journal
        .process(&f.turn, &f.context, &Cancel::never())
        .is_err());
    let path = native_file(&f.directory, "native-episode-pending-");
    let written = journals(&f.directory);
    let report = reopen(&f).recover_pending(&Cancel::never()).unwrap();
    assert_eq!((report.bindings, report.closed), (1, 1));
    assert!(report.deferred.is_empty());
    assert!(!path.exists());
    assert_eq!(written, journals(&f.directory));
    f.policy.stop_after_first.store(false, Ordering::SeqCst);
    f.policy.allowed.store(true, Ordering::SeqCst);
    assert_eq!(
        reopen(&f)
            .recover_pending(&Cancel::never())
            .unwrap()
            .bindings,
        0
    );
}
/// A plan under another binding's name replays nothing: it is closed as a changed binding.
#[test]
fn renamed_pending_file_does_not_authorize_another_binding() {
    let f = setup();
    f.policy.stop_after_first.store(true, Ordering::SeqCst);
    assert!(f
        .journal
        .process(&f.turn, &f.context, &Cancel::never())
        .is_err());
    f.policy.stop_after_first.store(false, Ordering::SeqCst);
    f.policy.allowed.store(true, Ordering::SeqCst);
    let path = native_file(&f.directory, "native-episode-pending-");
    let renamed = f
        .directory
        .join(format!("native-episode-pending-{}.json", "0".repeat(64)));
    fs::rename(&path, &renamed).unwrap();
    let written = journals(&f.directory);
    let report = reopen(&f).recover_pending(&Cancel::never()).unwrap();
    assert_eq!((report.bindings, report.closed), (1, 1));
    assert_eq!(report.episode_revisions, 0);
    assert!(!renamed.exists());
    assert_eq!(written, journals(&f.directory));
}
#[test]
fn incomplete_atomic_write_siblings_are_ignored_without_being_deleted() {
    let f = setup();
    f.policy.stop_after_first.store(true, Ordering::SeqCst);
    assert!(f
        .journal
        .process(&f.turn, &f.context, &Cancel::never())
        .is_err());
    f.policy.stop_after_first.store(false, Ordering::SeqCst);
    f.policy.allowed.store(true, Ordering::SeqCst);
    let pending = native_file(&f.directory, "native-episode-pending-");
    let temporary = pending.with_file_name(format!(
        "{}.17.000000000001.tmp",
        pending.file_name().unwrap().to_string_lossy()
    ));
    fs::write(&temporary, b"{incomplete").unwrap();
    assert_eq!(
        reopen(&f)
            .recover_pending(&Cancel::never())
            .unwrap()
            .bindings,
        1
    );
    assert_eq!(fs::read(temporary).unwrap(), b"{incomplete");
}
#[test]
fn startup_waits_for_existing_writer_and_respects_its_cancellation_deadline() {
    use std::time::{Duration, Instant};
    let f = setup();
    f.policy.stop_after_first.store(true, Ordering::SeqCst);
    assert!(f
        .journal
        .process(&f.turn, &f.context, &Cancel::never())
        .is_err());
    f.policy.stop_after_first.store(false, Ordering::SeqCst);
    f.policy.allowed.store(true, Ordering::SeqCst);
    let path = native_file(&f.directory, "native-episode-pending-");
    let before = fs::read(&path).unwrap();
    let lease = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(f.directory.join(".native-capture-leases/workspace.lock"))
        .unwrap();
    lease.lock().unwrap();
    let cancel = Cancel::with_deadline(Instant::now() + Duration::from_millis(40));
    assert!(reopen(&f).recover_pending(&cancel).is_err());
    assert_eq!(before, fs::read(path).unwrap());
    drop(lease);
    assert_eq!(
        reopen(&f)
            .recover_pending(&Cancel::never())
            .unwrap()
            .bindings,
        1
    );
}
#[test]
fn startup_restores_two_original_principals_without_borrowing_either_identity() {
    let f = setup();
    f.host.set_workspace("beta", f.root.path().into());
    struct StopEachAgent(PathBuf);
    impl CapturePolicy for StopEachAgent {
        fn allowed(&self, ctx: &RequestContext) -> Result<bool, EngineError> {
            let already = fs::read_to_string(&self.0)
                .unwrap_or_default()
                .lines()
                .any(|line| {
                    serde_json::from_str::<Value>(line)
                        .is_ok_and(|row| row["agentId"] == ctx.agent_id.as_str())
                });
            Ok(!already)
        }
    }
    let writer = plur1bus_engine::neo::capture_journal::CaptureJournal::open(
        f.root.path(),
        f.host.clone(),
        Arc::new(StopEachAgent(f.directory.join("turn-journal.jsonl"))),
    )
    .unwrap();
    assert!(writer
        .record(&f.turn, &f.context, &Cancel::never())
        .is_err());
    let mut value = serde_json::to_value(&f.turn).unwrap();
    value["agentId"] = json!("beta");
    value["principal"]["agentId"] = json!("beta");
    value["principal"]["user"] = json!(harness_user_principal("second-owner"));
    let other: TurnRecord = serde_json::from_value(value).unwrap();
    let ctx = RequestContext::build(&other.principal, &other.agent, f.host.as_ref()).unwrap();
    assert!(writer.record(&other, &ctx, &Cancel::never()).is_err());
    assert_eq!(rows(&f.directory, "turn-journal.jsonl").len(), 2);
    let report = reopen(&f).recover_pending(&Cancel::never()).unwrap();
    assert_eq!(report.bindings, 2);
    assert_eq!(report.capture_records, 50);
    let actual = rows(&f.directory, "turn-journal.jsonl");
    assert_eq!(actual.len(), 10);
    for row in actual {
        assert_eq!(
            row["ownerUserId"],
            if row["agentId"] == "alpha" {
                f.context.owner_user_id.as_str()
            } else {
                ctx.owner_user_id.as_str()
            }
        );
        assert_eq!(row["scope"], "agent_private");
    }
    assert_eq!(
        reopen(&f)
            .recover_pending(&Cancel::never())
            .unwrap()
            .bindings,
        0
    );
}
#[test]
fn opening_capture_hook_recovers_before_it_accepts_new_work() {
    let f = setup();
    f.policy.stop_after_first.store(true, Ordering::SeqCst);
    assert!(f
        .journal
        .process(&f.turn, &f.context, &Cancel::never())
        .is_err());
    f.policy.stop_after_first.store(false, Ordering::SeqCst);
    f.policy.allowed.store(true, Ordering::SeqCst);
    let mood = Arc::new(plur1bus_engine::capture::emotion_pool::EmotionalPool::new(
        f.host.clone(),
        json!({}),
    ));
    let _hook = plur1bus_engine::neo::capture_hook::NativeNeoCaptureHook::open(
        f.root.path(),
        f.host.clone(),
        f.policy.clone(),
        mood,
    )
    .unwrap();
    let state = SessionStore::open(f.root.path(), f.host.clone()).unwrap();
    assert_eq!(
        state
            .read(
                &f.turn.principal,
                &f.turn.agent,
                &plur1bus_engine::text::js::JsString::from("stable-session"),
                &Cancel::never()
            )
            .unwrap()
            .count,
        5.
    );
    assert_eq!(rows(&f.directory, "episodes.jsonl").len(), 1);
}

/// A policy that cannot be asked for as long as its flag is set (a transient failure).
struct Flaky(AtomicBool);
impl CapturePolicy for Flaky {
    fn allowed(&self, _: &RequestContext) -> Result<bool, EngineError> {
        if self.0.load(Ordering::SeqCst) {
            // One that answers with a failure. One that is gone is not counted.
            return Err(EngineError::Host(
                plur1bus_engine::contract::HostError::Failed,
            ));
        }
        Ok(true)
    }
}
/// The files of the attempt counts under the Neo root.
fn attempt_files(root: &Path) -> Vec<PathBuf> {
    fs::read_dir(root.join(".native-recovery-attempts"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect()
}
/// The attempt counts under the Neo root. Each names the plan it was counted for.
fn attempt_counts(root: &Path) -> Vec<u64> {
    attempt_files(root)
        .iter()
        .map(|path| {
            let count: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
            assert_eq!(count.as_object().unwrap().len(), 2, "{count}");
            assert_eq!(count["plan"].as_str().unwrap().len(), 64, "{count}");
            count["attempts"].as_u64().unwrap()
        })
        .collect()
}
/// Allows everything until the turn journal is longer than it was: a write that is cut off
/// after its first journal, in a workspace that already has rows.
struct StopAfterGrowth(PathBuf, u64);
impl CapturePolicy for StopAfterGrowth {
    fn allowed(&self, _: &RequestContext) -> Result<bool, EngineError> {
        Ok(fs::metadata(&self.0).map_or(0, |file| file.len()) <= self.1)
    }
}
/// Leave the plan of this turn behind, as a process that died after the first journal does.
fn leave_plan(f: &Fixture, turn: &TurnRecord) {
    let path = f.directory.join("turn-journal.jsonl");
    let length = fs::metadata(&path).map_or(0, |file| file.len());
    let journal = plur1bus_engine::neo::capture_journal::CaptureJournal::open(
        f.root.path(),
        f.host.clone(),
        Arc::new(StopAfterGrowth(path, length)),
    )
    .unwrap();
    assert!(journal.record(turn, &f.context, &Cancel::never()).is_err());
}
/// RE-D162 / m1: a binding's attempt count does not outlive the plan it was counted for.
/// The owner's own live replay clears it, so a later plan of the same binding starts at
/// zero instead of one failed attempt away from `recovery-exhausted`.
#[test]
fn a_live_replay_clears_the_bindings_attempt_count() {
    let f = setup();
    leave_plan(&f, &f.turn);
    // Four recovery attempts fail transiently; each is counted, the plan stays.
    let flaky = Arc::new(Flaky(AtomicBool::new(true)));
    let mood = Arc::new(plur1bus_engine::capture::emotion_pool::EmotionalPool::new(
        f.host.clone(),
        json!({}),
    ));
    let store = EpisodeStore::open(f.root.path(), f.host.clone(), flaky.clone(), mood).unwrap();
    for attempt in 1..=4 {
        let report = store.recover_pending(&Cancel::never()).unwrap();
        assert_eq!((report.bindings, report.closed), (1, 0), "{attempt}");
        assert_eq!(attempt_counts(f.root.path()), [attempt]);
    }
    // The owner's next turn replays the plan live: the count is gone with it.
    flaky.0.store(false, Ordering::SeqCst);
    store.record(&f.turn, &f.context, &Cancel::never()).unwrap();
    assert!(attempt_counts(f.root.path()).is_empty());
    assert_eq!(store.recover_pending(&Cancel::never()).unwrap().bindings, 0);
}

/// A count belongs to the plan it was counted for. When the file of a count could not be
/// removed, the binding's next plan must not inherit it and be discarded too early.
#[test]
fn a_count_that_stayed_behind_is_not_the_next_plans_count() {
    let f = setup();
    let flaky = Arc::new(Flaky(AtomicBool::new(true)));
    let mood = Arc::new(plur1bus_engine::capture::emotion_pool::EmotionalPool::new(
        f.host.clone(),
        json!({}),
    ));
    let store = EpisodeStore::open(f.root.path(), f.host.clone(), flaky.clone(), mood).unwrap();
    leave_plan(&f, &f.turn);
    for _ in 1..=4 {
        store.recover_pending(&Cancel::never()).unwrap();
    }
    let [file] = attempt_files(f.root.path()).try_into().unwrap();
    let count = fs::read(&file).unwrap();
    flaky.0.store(false, Ordering::SeqCst);
    store.record(&f.turn, &f.context, &Cancel::never()).unwrap();
    flaky.0.store(true, Ordering::SeqCst);
    // The owner's next turn is cut off too: another plan of the same binding. The old count
    // is still there, as after a removal that failed.
    let mut next = f.turn.clone();
    next.run_id = Some("run-two".to_owned());
    next.messages = serde_json::from_value(json!([
        {"role":"user","content":"The archive shelf holds the green folders"}
    ]))
    .unwrap();
    leave_plan(&f, &next);
    assert!(attempt_files(f.root.path()).is_empty());
    fs::write(&file, count).unwrap();
    for attempt in 1..=4 {
        let report = store.recover_pending(&Cancel::never()).unwrap();
        assert_eq!((report.bindings, report.closed), (1, 0), "{attempt}");
        assert_eq!(attempt_counts(f.root.path()), [attempt]);
    }
    flaky.0.store(false, Ordering::SeqCst);
    let report = store.recover_pending(&Cancel::never()).unwrap();
    assert_eq!((report.bindings, report.closed), (1, 0));
    assert!(report.capture_records > 0);
    assert!(attempt_files(f.root.path()).is_empty());
}
