//! Native capture journals over real files: authority, replay and interrupted publication.
#![allow(clippy::unwrap_used, clippy::panic, reason = "fixture assertions")]
#[path = "recall_support.rs"]
mod support;
use plur1bus_engine::neo::sources::Forgotten;
use plur1bus_engine::{
    capture::shared_scope::CapturePolicy,
    context::{harness_user_principal, RequestContext},
    contract::{Cancel, EngineError, TurnRecord},
    neo::{
        capture_journal::CaptureJournal,
        merged::{Layout, MetadataReader, RecordKind},
    },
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

struct Policy {
    allowed: AtomicBool,
    stop_after_first: AtomicBool,
    journal: PathBuf,
}
impl CapturePolicy for Policy {
    fn allowed(&self, _: &RequestContext) -> Result<bool, EngineError> {
        if self.stop_after_first.load(Ordering::SeqCst)
            && fs::metadata(&self.journal).is_ok_and(|m| m.len() > 0)
        {
            self.allowed.store(false, Ordering::SeqCst);
        }
        Ok(self.allowed.load(Ordering::SeqCst))
    }
}
fn turn(root: &Path, user: &str) -> TurnRecord {
    serde_json::from_value(json!({
        "agentId":"alpha",
        "principal":{"agentId":"alpha","workspace":format!("workspace-dir:v1:{}",root.display()),
            "user":harness_user_principal(user),"channel":"telegram","accountId":"fixture",
            "chat":{"id":"fixture","kind":"direct"},"trust":"proved"},
        "agent":{"origin":"user","background":false},"runId":"run-one","sessionKey":"stable-session",
        "incognito":false,"messages":[
            {"role":"user","content":"Architecture decision chosen"},
            {"role":"assistant","content":"I will plan the implementation"},
            {"role":"user","content":"yes exactly"},
            {"role":"assistant","content":"maybe we could use a queue"},
            {"role":"user","content":"never leak workspace data"}
        ]
    })).unwrap()
}
struct Fixture {
    root: tempfile::TempDir,
    host: Arc<support::TestHost>,
    policy: Arc<Policy>,
    journal: CaptureJournal,
    turn: TurnRecord,
    context: RequestContext,
    directory: PathBuf,
}
fn setup() -> Fixture {
    setup_config(json!({}))
}
fn setup_config(config: Value) -> Fixture {
    let root = support::canonical_tempdir();
    let host = Arc::new(
        support::TestHost::new(root.path().join("state"))
            .with_config(serde_json::from_value(config).unwrap()),
    );
    host.set_workspace("alpha", root.path().into());
    host.time.store(1_794_139_200_000, Ordering::SeqCst);
    let turn = turn(root.path(), "one");
    let context = RequestContext::build(&turn.principal, &turn.agent, host.as_ref()).unwrap();
    let directory = root
        .path()
        .join("workspaces")
        .join(Layout::for_key(&context.workspace_key).canonical);
    let policy = Arc::new(Policy {
        allowed: AtomicBool::new(true),
        stop_after_first: AtomicBool::new(false),
        journal: directory.join("turn-journal.jsonl"),
    });
    let journal = CaptureJournal::open(root.path(), host.clone(), policy.clone()).unwrap();
    Fixture {
        root,
        host,
        policy,
        journal,
        turn,
        context,
        directory,
    }
}
#[path = "support/neo_capture_cap.rs"]
mod cap_tests;
fn rows(directory: &Path, file: &str) -> Vec<Value> {
    fs::read_to_string(directory.join(file))
        .unwrap()
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}
#[test]
fn capture_rechecks_the_host_workspace_before_creating_its_journals() {
    let f = setup();
    let next = f.root.path().join("next-workspace");
    fs::create_dir(&next).unwrap();
    f.host.move_workspace_after_next_lookup("alpha", next);
    let refused = f.journal.record(&f.turn, &f.context, &Cancel::never());
    assert!(matches!(
        refused,
        Err(EngineError::Store(
            plur1bus_engine::contract::StoreError::InvalidInput
        ))
    ));
    assert!(!f.directory.exists());
    f.host.set_workspace("alpha", f.root.path().to_path_buf());
    assert_eq!(
        f.journal
            .record(&f.turn, &f.context, &Cancel::never())
            .unwrap()
            .turns,
        5
    );
}

#[test]
fn five_turns_are_durable_private_and_replay_does_not_duplicate_any_journal() {
    let f = setup();
    let result = f
        .journal
        .record(&f.turn, &f.context, &Cancel::never())
        .unwrap();
    assert_eq!(
        (
            result.turns,
            result.candidates,
            result.reactions,
            result.behavior,
            result.queued
        ),
        (5, 5, 2, 2, 12)
    );
    let files = [
        "turn-journal.jsonl",
        "memory-candidates.jsonl",
        "reaction-ledger.jsonl",
        "behavior-cards.jsonl",
        "embedding-queue.jsonl",
        "candidate-index.jsonl",
    ];
    let before: Vec<_> = files
        .iter()
        .map(|name| fs::read(f.directory.join(name)).unwrap())
        .collect();
    for file in files {
        for row in rows(&f.directory, file) {
            assert_eq!(row["agentId"], "alpha");
            assert_eq!(row["ownerUserId"], f.context.owner_user_id);
            assert_eq!(row["visibility"]["scope"], "agent_private");
            assert_eq!(
                row["visibility"]["workspaceIdentity"],
                f.context.workspace_key
            );
        }
    }
    let reopened = CaptureJournal::open(f.root.path(), f.host.clone(), f.policy.clone()).unwrap();
    let replay = reopened
        .record(&f.turn, &f.context, &Cancel::never())
        .unwrap();
    assert_eq!(
        (
            replay.turns,
            replay.candidates,
            replay.reactions,
            replay.behavior,
            replay.queued
        ),
        (0, 0, 0, 0, 0)
    );
    assert_eq!(
        before,
        files
            .iter()
            .map(|name| fs::read(f.directory.join(name)).unwrap())
            .collect::<Vec<_>>()
    );
    let reader =
        MetadataReader::open(f.root.path(), &f.context.workspace_key, Forgotten::none()).unwrap();
    assert_eq!(
        reader
            .read_metadata(RecordKind::Candidates, 20, &f.context)
            .unwrap()
            .len(),
        5
    );
    let other = turn(f.root.path(), "two");
    let context = RequestContext::build(&other.principal, &other.agent, f.host.as_ref()).unwrap();
    assert!(reader
        .read_metadata(RecordKind::Candidates, 20, &context)
        .unwrap()
        .is_empty());
}
#[test]
fn incognito_cancelled_and_disabled_capture_create_no_persistent_state() {
    let mut f = setup();
    f.turn.incognito = true;
    f.journal
        .record(&f.turn, &f.context, &Cancel::never())
        .unwrap();
    assert_eq!(fs::read_dir(f.root.path()).unwrap().count(), 0);
    f.turn.incognito = false;
    let cancel = Cancel::never();
    cancel.cancel();
    assert!(f.journal.record(&f.turn, &f.context, &cancel).is_err());
    assert_eq!(fs::read_dir(f.root.path()).unwrap().count(), 0);
    f.policy.allowed.store(false, Ordering::SeqCst);
    assert!(f
        .journal
        .record(&f.turn, &f.context, &Cancel::never())
        .is_err());
    assert_eq!(fs::read_dir(f.root.path()).unwrap().count(), 0);
}
#[test]
fn interrupted_plan_resumes_frozen_records_once_after_policy_is_restored() {
    let f = setup();
    f.policy.stop_after_first.store(true, Ordering::SeqCst);
    assert!(f
        .journal
        .record(&f.turn, &f.context, &Cancel::never())
        .is_err());
    let initial = rows(&f.directory, "turn-journal.jsonl");
    assert_eq!(initial.len(), 1);
    assert!(f
        .journal
        .recover(&f.turn.principal, &f.turn.agent, &Cancel::never())
        .is_err());
    f.policy.stop_after_first.store(false, Ordering::SeqCst);
    f.policy.allowed.store(true, Ordering::SeqCst);
    f.host.time.fetch_add(60_000, Ordering::SeqCst);
    let reopened = CaptureJournal::open(f.root.path(), f.host.clone(), f.policy.clone()).unwrap();
    assert!(
        reopened
            .recover(&f.turn.principal, &f.turn.agent, &Cancel::never())
            .unwrap()
            > 0
    );
    let turns = rows(&f.directory, "turn-journal.jsonl");
    assert_eq!(turns.len(), 5);
    assert!(turns
        .iter()
        .all(|row| row["createdAt"] == initial[0]["createdAt"]));
    assert_eq!(
        reopened
            .recover(&f.turn.principal, &f.turn.agent, &Cancel::never())
            .unwrap(),
        0
    );
    let replay = reopened
        .record(&f.turn, &f.context, &Cancel::never())
        .unwrap();
    assert_eq!((replay.turns, replay.candidates, replay.queued), (0, 0, 0));
}
const SOURCES: [&str; 5] = [
    "turn-journal.jsonl",
    "memory-candidates.jsonl",
    "reaction-ledger.jsonl",
    "behavior-cards.jsonl",
    "embedding-queue.jsonl",
];
fn journals(directory: &Path) -> Vec<Vec<u8>> {
    SOURCES
        .iter()
        .map(|name| fs::read(directory.join(name)).unwrap())
        .collect()
}
fn counts(
    result: &plur1bus_engine::neo::capture_journal::JournalResult,
) -> (usize, usize, usize, usize, usize) {
    (
        result.turns,
        result.candidates,
        result.reactions,
        result.behavior,
        result.queued,
    )
}
/// Every journal still begins with `first`. What follows belongs to `owner` and names none of
/// the IDs in `first`, neither as its own nor as a source.
fn assert_own_rows(f: &Fixture, first: &[Vec<u8>], owner: &RequestContext) {
    let mut foreign = Vec::new();
    for bytes in first {
        for line in std::str::from_utf8(bytes).unwrap().lines() {
            let row: Value = serde_json::from_str(line).unwrap();
            foreign.push(row["id"].as_str().unwrap().to_owned());
        }
    }
    for (name, first) in SOURCES.iter().zip(first) {
        let now = fs::read(f.directory.join(name)).unwrap();
        assert!(now.starts_with(first), "{name}");
        let added = std::str::from_utf8(&now[first.len()..]).unwrap();
        assert!(!added.is_empty(), "{name}");
        for id in &foreign {
            assert!(!added.contains(id.as_str()), "{name}: {id}");
        }
        for line in added.lines() {
            let row: Value = serde_json::from_str(line).unwrap();
            assert_eq!(row["ownerUserId"], owner.owner_user_id, "{name}");
            assert_eq!(row["visibility"]["ownerUserId"], owner.owner_user_id);
        }
    }
}
/// The second person's turn, in the same session.
fn second(f: &Fixture) -> (TurnRecord, RequestContext) {
    let turn = turn(f.root.path(), "two");
    let context = RequestContext::build(&turn.principal, &turn.agent, f.host.as_ref()).unwrap();
    (turn, context)
}
#[test]
fn another_owner_or_changed_host_binding_cannot_reuse_existing_identities() {
    let f = setup();
    f.journal
        .record(&f.turn, &f.context, &Cancel::never())
        .unwrap();
    let before = fs::read(f.directory.join("turn-journal.jsonl")).unwrap();
    let other = turn(f.root.path(), "two");
    let other_context =
        RequestContext::build(&other.principal, &other.agent, f.host.as_ref()).unwrap();
    assert!(f
        .journal
        .record(&f.turn, &other_context, &Cancel::never())
        .is_err());
    assert_eq!(
        fs::read(f.directory.join("turn-journal.jsonl")).unwrap(),
        before
    );
    // Another person who says the same in the same session gets rows of their own. No byte of
    // the first person's rows changes, and none of their IDs is used again.
    let first = journals(&f.directory);
    let result = f
        .journal
        .record(&other, &other_context, &Cancel::never())
        .unwrap();
    assert_eq!(counts(&result), (5, 5, 2, 2, 12));
    assert_own_rows(&f, &first, &other_context);
    let both = journals(&f.directory);
    for (turn, context) in [(&other, &other_context), (&f.turn, &f.context)] {
        let again = f.journal.record(turn, context, &Cancel::never()).unwrap();
        assert_eq!(counts(&again), (0, 0, 0, 0, 0));
    }
    assert_eq!(journals(&f.directory), both);
    assert!(f
        .journal
        .record(&other, &f.context, &Cancel::never())
        .is_err());
    assert_eq!(journals(&f.directory), both);
    let before = fs::read(f.directory.join("turn-journal.jsonl")).unwrap();
    let new_workspace = support::canonical_tempdir();
    f.host.set_workspace("alpha", new_workspace.path().into());
    assert!(f
        .journal
        .record(&f.turn, &f.context, &Cancel::never())
        .is_err());
    assert_eq!(
        fs::read(f.directory.join("turn-journal.jsonl")).unwrap(),
        before
    );
}

fn pending(directory: &Path) -> PathBuf {
    fs::read_dir(directory)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("native-capture-pending-")
        })
        .unwrap()
}
#[test]
fn torn_final_line_is_replaced_but_complete_corruption_is_refused() {
    use std::io::Write;
    let f = setup();
    f.policy.stop_after_first.store(true, Ordering::SeqCst);
    assert!(f
        .journal
        .record(&f.turn, &f.context, &Cancel::never())
        .is_err());
    let file = f.directory.join("turn-journal.jsonl");
    fs::OpenOptions::new()
        .append(true)
        .open(&file)
        .unwrap()
        .write_all(b"{\"id\":\"turn-partial")
        .unwrap();
    f.policy.stop_after_first.store(false, Ordering::SeqCst);
    f.policy.allowed.store(true, Ordering::SeqCst);
    f.journal
        .recover(&f.turn.principal, &f.turn.agent, &Cancel::never())
        .unwrap();
    assert_eq!(rows(&f.directory, "turn-journal.jsonl").len(), 5);
    fs::OpenOptions::new()
        .append(true)
        .open(&file)
        .unwrap()
        .write_all(b"{broken}\n")
        .unwrap();
    let before = fs::read(&file).unwrap();
    assert!(f
        .journal
        .record(&f.turn, &f.context, &Cancel::never())
        .is_err());
    assert_eq!(before, fs::read(&file).unwrap());
}
#[test]
fn corrupt_or_foreign_pending_plan_cannot_append_records() {
    let f = setup();
    f.policy.stop_after_first.store(true, Ordering::SeqCst);
    assert!(f
        .journal
        .record(&f.turn, &f.context, &Cancel::never())
        .is_err());
    f.policy.stop_after_first.store(false, Ordering::SeqCst);
    f.policy.allowed.store(true, Ordering::SeqCst);
    let path = pending(&f.directory);
    let original = fs::read(&path).unwrap();
    let journal = fs::read(f.directory.join("turn-journal.jsonl")).unwrap();
    for mode in ["owner", "row", "invalid"] {
        let mut value: Value = serde_json::from_slice(&original).unwrap();
        match mode {
            "owner" => value["ownership"]["ownerUserId"] = json!(harness_user_principal("two")),
            "row" => value["records"][4][0]["ownerUserId"] = json!(harness_user_principal("two")),
            _ => value = Value::Null,
        }
        fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        assert!(f
            .journal
            .recover(&f.turn.principal, &f.turn.agent, &Cancel::never())
            .is_err());
        assert_eq!(
            journal,
            fs::read(f.directory.join("turn-journal.jsonl")).unwrap()
        );
    }
    fs::write(&path, original).unwrap();
    assert!(
        f.journal
            .recover(&f.turn.principal, &f.turn.agent, &Cancel::never())
            .unwrap()
            > 0
    );
}
#[test]
fn competing_writers_commit_once_and_waiting_is_cancellable() {
    use std::time::{Duration, Instant};
    let f = setup();
    std::thread::scope(|scope| {
        let mut workers = Vec::new();
        for _ in 0..4 {
            workers.push(scope.spawn(|| {
                f.journal
                    .record(&f.turn, &f.context, &Cancel::never())
                    .unwrap()
            }));
        }
        assert_eq!(
            workers
                .into_iter()
                .map(|w| w.join().unwrap().turns)
                .sum::<usize>(),
            5
        );
    });
    let lease = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(f.directory.join(".native-capture-leases/workspace.lock"))
        .unwrap();
    lease.lock().unwrap();
    let before = fs::read(pending(&f.directory)).unwrap();
    let cancel = Cancel::with_deadline(Instant::now() + Duration::from_millis(50));
    assert!(f.journal.record(&f.turn, &f.context, &cancel).is_err());
    assert_eq!(before, fs::read(pending(&f.directory)).unwrap());
}
/// The plans of one root in another one are refused, as ever. What tells the roots apart is
/// the ID that is copied with a root, no longer the inode: the whole root goes on in a copy.
#[test]
fn restored_same_path_requires_the_id_of_its_root() {
    let parent = support::canonical_tempdir();
    let path = parent.path().join("neo");
    fs::create_dir(&path).unwrap();
    let host = Arc::new(support::TestHost::new(parent.path().join("state")));
    host.set_workspace("alpha", path.clone());
    let t = turn(&path, "one");
    let ctx = RequestContext::build(&t.principal, &t.agent, host.as_ref()).unwrap();
    let directory = path
        .join("workspaces")
        .join(Layout::for_key(&ctx.workspace_key).canonical);
    let policy = Arc::new(Policy {
        allowed: AtomicBool::new(true),
        stop_after_first: AtomicBool::new(true),
        journal: directory.join("turn-journal.jsonl"),
    });
    let writer = CaptureJournal::open(&path, host.clone(), policy.clone()).unwrap();
    assert!(writer.record(&t, &ctx, &Cancel::never()).is_err());
    policy.stop_after_first.store(false, Ordering::SeqCst);
    policy.allowed.store(true, Ordering::SeqCst);
    let moved = parent.path().join("old");
    fs::rename(&path, &moved).unwrap();
    fs::create_dir(&path).unwrap();
    // Another root, which has an ID of its own.
    let other = CaptureJournal::open(&path, host.clone(), policy.clone()).unwrap();
    other.record(&t, &ctx, &Cancel::never()).unwrap();
    fs::rename(path.join("workspaces"), path.join("own")).unwrap();
    fs::rename(moved.join("workspaces"), path.join("workspaces")).unwrap();
    assert!(writer
        .recover(&t.principal, &t.agent, &Cancel::never())
        .is_err());
    let reopened = CaptureJournal::open(&path, host.clone(), policy.clone()).unwrap();
    assert!(reopened
        .recover(&t.principal, &t.agent, &Cancel::never())
        .is_err());
    assert!(reopened.record(&t, &ctx, &Cancel::never()).is_err());
    assert_eq!(rows(&directory, "turn-journal.jsonl").len(), 1);
    // Without any ID of its own it does not take them over either.
    let own = fs::read(path.join("root-id.json")).unwrap();
    fs::remove_file(path.join("root-id.json")).unwrap();
    let reopened = CaptureJournal::open(&path, host.clone(), policy.clone()).unwrap();
    assert!(reopened
        .recover(&t.principal, &t.agent, &Cancel::never())
        .is_err());
    assert!(!path.join("root-id.json").exists());
    // The whole root, in new directories: the plan goes on.
    let whole = fs::read(moved.join("root-id.json")).unwrap();
    assert_ne!(whole, own);
    fs::write(path.join("root-id.json"), whole).unwrap();
    let reopened = CaptureJournal::open(&path, host, policy).unwrap();
    assert!(
        reopened
            .recover(&t.principal, &t.agent, &Cancel::never())
            .unwrap()
            > 0
    );
    assert_eq!(rows(&directory, "turn-journal.jsonl").len(), 5);
}
#[cfg(unix)]
#[test]
fn capture_child_fixture() {
    use std::io::{Read, Write};
    let Some(root) = std::env::var_os("PLUR1BUS_NEO_CAPTURE_CRASH_FIXTURE") else {
        return;
    };
    let root = PathBuf::from(root);
    struct PauseAfterFirst(PathBuf);
    impl CapturePolicy for PauseAfterFirst {
        fn allowed(&self, _: &RequestContext) -> Result<bool, EngineError> {
            if fs::metadata(&self.0).is_ok_and(|m| m.len() > 0) {
                println!("CAPTURE_FIRST_ROW_DURABLE");
                std::io::stdout().flush().unwrap();
                let mut byte = [0];
                let _ = std::io::stdin().read(&mut byte);
            }
            Ok(true)
        }
    }
    let host = Arc::new(support::TestHost::new(root.join("state")));
    host.set_workspace("alpha", root.clone());
    host.time.store(1_794_139_200_000, Ordering::SeqCst);
    let t = turn(&root, "one");
    let ctx = RequestContext::build(&t.principal, &t.agent, host.as_ref()).unwrap();
    let file = root
        .join("workspaces")
        .join(Layout::for_key(&ctx.workspace_key).canonical)
        .join("turn-journal.jsonl");
    let journal = CaptureJournal::open(&root, host, Arc::new(PauseAfterFirst(file))).unwrap();
    journal.record(&t, &ctx, &Cancel::never()).unwrap();
}
#[cfg(unix)]
#[test]
fn sigkill_after_first_durable_row_releases_both_leases_and_recovers() {
    use std::{
        io::{BufRead, BufReader},
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    let f = setup();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            std::any::type_name_of_val(&capture_child_fixture)
                .split_once("::")
                .map_or("", |(_, name)| name),
            "--nocapture",
        ])
        .env("PLUR1BUS_NEO_CAPTURE_CRASH_FIXTURE", f.root.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if line.unwrap().contains("CAPTURE_FIRST_ROW_DURABLE") {
                let _ = tx.send(());
                break;
            }
        }
    });
    let ready = rx.recv_timeout(Duration::from_secs(20));
    child.kill().unwrap();
    assert!(!child.wait().unwrap().success());
    reader.join().unwrap();
    ready.unwrap();
    assert_eq!(rows(&f.directory, "turn-journal.jsonl").len(), 1);
    let cancel = Cancel::with_deadline(Instant::now() + Duration::from_secs(5));
    assert_eq!(
        f.journal
            .recover(&f.turn.principal, &f.turn.agent, &cancel)
            .unwrap(),
        25
    );
    assert_eq!(rows(&f.directory, "turn-journal.jsonl").len(), 5);
    assert_eq!(rows(&f.directory, "embedding-queue.jsonl").len(), 12);
    assert_eq!(
        f.journal
            .recover(&f.turn.principal, &f.turn.agent, &cancel)
            .unwrap(),
        0
    );
}

/// Without a clash the IDs are those of the Node plugin; only the message that somebody else
/// has already said gets another one.
#[test]
fn only_a_message_that_somebody_else_said_gets_an_id_of_its_own() {
    let f = setup();
    let (mut other, context) = second(&f);
    other.messages.truncate(2);
    other.messages[0].content = "A sentence of their own about the harbor".into();
    f.journal
        .record(&f.turn, &f.context, &Cancel::never())
        .unwrap();
    f.journal
        .record(&other, &context, &Cancel::never())
        .unwrap();
    let ids = |owner: &RequestContext| -> Vec<String> {
        rows(&f.directory, "turn-journal.jsonl")
            .iter()
            .filter(|row| row["ownerUserId"] == owner.owner_user_id)
            .map(|row| row["id"].as_str().unwrap().to_owned())
            .collect()
    };
    let plain = |turn: &TurnRecord, context: &RequestContext| -> Vec<String> {
        use plur1bus_engine::{neo::turns, text::js::JsString};
        turn.messages
            .iter()
            .map(|message| {
                turns::stable_turn_id(
                    &JsString::from(context.workspace_key.as_str()),
                    &JsString::from("alpha"),
                    &JsString::from("stable-session"),
                    if message.role == plur1bus_engine::contract::MessageRole::User {
                        turns::Role::User
                    } else {
                        turns::Role::Assistant
                    },
                    &JsString::from(message.content.as_str()),
                    &[],
                    0,
                )
                .to_utf8_lossy()
            })
            .collect()
    };
    let (first, theirs) = (ids(&f.context), ids(&context));
    assert_eq!(first, plain(&f.turn, &f.context));
    assert_eq!(theirs.len(), 2);
    assert_eq!(theirs[0], plain(&other, &context)[0]);
    assert_eq!(first[1], plain(&other, &context)[1]);
    assert_ne!(theirs[1], first[1]);
}

/// Everybody after the first one has IDs that differ from each other's too.
#[test]
fn a_third_person_gets_ids_that_nobody_else_has() {
    let f = setup();
    for (index, name) in ["one", "two", "three", "four"].into_iter().enumerate() {
        let turn = turn(f.root.path(), name);
        let context = RequestContext::build(&turn.principal, &turn.agent, f.host.as_ref()).unwrap();
        for expected in [(5, 5, 2, 2, 12), (0, 0, 0, 0, 0)] {
            let result = f.journal.record(&turn, &context, &Cancel::never()).unwrap();
            assert_eq!(counts(&result), expected, "{name}");
        }
        let mut ids: Vec<_> = rows(&f.directory, "turn-journal.jsonl")
            .iter()
            .map(|row| row["id"].as_str().unwrap().to_owned())
            .collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 5 * (index + 1));
    }
}

/// An ID that holds a row of this person and one of somebody else is not theirs alone: whoever
/// looks it up can get the other row. The message is written once more under an ID of its own.
#[test]
fn an_id_shared_by_two_owners_is_not_used_again() {
    let f = setup();
    f.journal
        .record(&f.turn, &f.context, &Cancel::never())
        .unwrap();
    let path = f.directory.join("turn-journal.jsonl");
    let mut foreign = rows(&f.directory, "turn-journal.jsonl").remove(0);
    foreign["ownerUserId"] = json!("foreign-owner");
    let before = fs::read_to_string(&path).unwrap() + &foreign.to_string() + "\n";
    fs::write(&path, &before).unwrap();
    for expected in [1, 0] {
        let result = f
            .journal
            .record(&f.turn, &f.context, &Cancel::never())
            .unwrap();
        assert_eq!(result.turns, expected);
    }
    let after = fs::read_to_string(&path).unwrap();
    let added: Value = serde_json::from_str(after.strip_prefix(&before).unwrap()).unwrap();
    assert_eq!(added["ownerUserId"], f.context.owner_user_id);
    assert_eq!(added["content"], foreign["content"]);
    assert_ne!(added["id"], foreign["id"]);
}

/// Rows without an owner, as the Node plugin writes them, belong to nobody here. They are not
/// adopted and not changed, and the message is stored all the same, for each person.
#[test]
fn rows_without_an_owner_are_neither_adopted_nor_in_the_way() {
    let f = setup();
    f.journal
        .record(&f.turn, &f.context, &Cancel::never())
        .unwrap();
    for name in SOURCES {
        let old: String = rows(&f.directory, name)
            .into_iter()
            .map(|mut row| {
                for key in ["ownerUserId", "workspaceIdentity", "scope"] {
                    for part in ["visibility", "origin"] {
                        row[part].as_object_mut().unwrap().remove(key);
                    }
                    row.as_object_mut().unwrap().remove(key);
                }
                format!("{row}\n")
            })
            .collect();
        assert!(!old.contains("ownerUserId"), "{name}");
        fs::write(f.directory.join(name), old).unwrap();
    }
    let (other, context) = second(&f);
    for (turn, context) in [(&other, &context), (&f.turn, &f.context)] {
        let before = journals(&f.directory);
        let result = f.journal.record(turn, context, &Cancel::never()).unwrap();
        assert_eq!(counts(&result), (5, 5, 2, 2, 12));
        assert_own_rows(&f, &before, context);
        let after = journals(&f.directory);
        let again = f.journal.record(turn, context, &Cancel::never()).unwrap();
        assert_eq!(counts(&again), (0, 0, 0, 0, 0));
        assert_eq!(journals(&f.directory), after);
    }
}

/// The first person's rows can go away between two attempts of the second one. The second
/// attempt still finds the rows of the first attempt.
#[test]
fn a_repeated_turn_finds_its_own_rows_after_the_other_persons_are_gone() {
    let f = setup();
    let (other, context) = second(&f);
    f.journal
        .record(&f.turn, &f.context, &Cancel::never())
        .unwrap();
    let first = journals(&f.directory);
    f.journal
        .record(&other, &context, &Cancel::never())
        .unwrap();
    for (name, first) in SOURCES.iter().zip(&first) {
        let path = f.directory.join(name);
        let now = fs::read(&path).unwrap();
        fs::write(&path, &now[first.len()..]).unwrap();
    }
    let left = journals(&f.directory);
    let again = f
        .journal
        .record(&other, &context, &Cancel::never())
        .unwrap();
    assert_eq!(counts(&again), (0, 0, 0, 0, 0));
    assert_eq!(journals(&f.directory), left);
}

/// The first person's turns are gone and something derived from them is not: its ID comes from
/// the turn's, so the second person's turn needs its own all the same.
#[test]
fn derived_rows_without_their_turn_do_not_stop_another_person() {
    for kept in &SOURCES[1..] {
        let f = setup();
        let (other, context) = second(&f);
        f.journal
            .record(&f.turn, &f.context, &Cancel::never())
            .unwrap();
        for name in &SOURCES {
            if name != kept {
                fs::write(f.directory.join(name), "").unwrap();
            }
        }
        let first = journals(&f.directory);
        let result = f
            .journal
            .record(&other, &context, &Cancel::never())
            .unwrap();
        assert_eq!(counts(&result), (5, 5, 2, 2, 12), "{kept}");
        assert_own_rows(&f, &first, &context);
        let both = journals(&f.directory);
        let again = f
            .journal
            .record(&other, &context, &Cancel::never())
            .unwrap();
        assert_eq!(counts(&again), (0, 0, 0, 0, 0));
        assert_eq!(journals(&f.directory), both);
    }
}

/// A process that dies after the plan is written finishes it with the IDs in the plan.
#[test]
fn an_interrupted_plan_keeps_the_ids_that_it_chose() {
    let f = setup();
    let (other, context) = second(&f);
    f.journal
        .record(&f.turn, &f.context, &Cancel::never())
        .unwrap();
    let first = journals(&f.directory);
    let policy = Arc::new(StopAfterPlan(f.directory.clone()));
    let journal = CaptureJournal::open(f.root.path(), f.host.clone(), policy).unwrap();
    assert!(journal.record(&other, &context, &Cancel::never()).is_err());
    assert_eq!(journals(&f.directory), first);
    let reopened = CaptureJournal::open(f.root.path(), f.host.clone(), f.policy.clone()).unwrap();
    assert!(
        reopened
            .recover(&other.principal, &other.agent, &Cancel::never())
            .unwrap()
            > 0
    );
    assert_own_rows(&f, &first, &context);
    let both = journals(&f.directory);
    let again = reopened.record(&other, &context, &Cancel::never()).unwrap();
    assert_eq!(counts(&again), (0, 0, 0, 0, 0));
    assert_eq!(journals(&f.directory), both);
}
/// Refuses from the moment the plan of a capture is on the disk.
struct StopAfterPlan(PathBuf);
impl CapturePolicy for StopAfterPlan {
    fn allowed(&self, _: &RequestContext) -> Result<bool, EngineError> {
        let planned = fs::read_dir(&self.0).unwrap().flatten().any(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.starts_with("native-capture-pending-")
                && fs::read_to_string(entry.path()).is_ok_and(|text| text.contains("turn_"))
        });
        Ok(!planned)
    }
}
