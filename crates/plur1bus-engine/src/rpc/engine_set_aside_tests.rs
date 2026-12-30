//! No record of a turn goes before Neo has the turn. What nobody can go on with is set aside with
//! its reason, told by `1staid check`, and gone after seven days or with `memory forget`.
#![allow(clippy::unwrap_used, clippy::panic, reason = "fixture assertions")]
use super::*;
use crate::{
    capture::pipeline::{at_post_points, PostPoint},
    rpc::engine::engine_capture::ProcessCapture,
    store::{directory::TrustedDirectory, kernel_lease, lock::Lock},
};

const DAY: i64 = 24 * 60 * 60 * 1000;

fn scratch() -> tempfile::TempDir {
    tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap()
}
/// A Neo host whose steps wait one second for the workspace.
fn impatient(root: &Path) -> Arc<FakeHost> {
    let host = neo_host(root);
    let mut config = serde_json::to_value(host.config()).unwrap();
    config["neo"]["agentEndBudgetMs"] = json!(1000);
    host.set_config(serde_json::from_value(config).unwrap());
    host
}
fn open(host: &Arc<FakeHost>, root: &Path) -> ProcessEngine {
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    ProcessCapture::open(&engine, &root.join("db")).unwrap();
    recovery_settled(&engine);
    engine
}
fn turn(root: &Path, run: &str, text: &str) -> TurnRecord {
    let mut value = user_turn_value(root, "owner-a", run);
    value["messages"] = json!([{"role":"user","content":text}]);
    serde_json::from_value(value).unwrap()
}
fn journal(root: &Path) -> PathBuf {
    let workspaces = fs::read_dir(root.join("db/_neo/workspaces")).unwrap();
    let mut found: Vec<_> = workspaces.map(|entry| entry.unwrap().path()).collect();
    assert_eq!(found.len(), 1);
    found.remove(0).join("turn-journal.jsonl")
}
fn journaled(root: &Path, text: &str) -> usize {
    let rows = fs::read_to_string(journal(root)).unwrap();
    rows.lines()
        .filter(|line| {
            let row: Value = serde_json::from_str(line).unwrap();
            row["content"] == text
        })
        .count()
}
/// The records that are set aside, each with its reason.
fn aside(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for scope in fs::read_dir(root.join("db/_capture-admissions")).unwrap() {
        let Ok(files) = fs::read_dir(scope.unwrap().path().join("set-aside")) else {
            continue;
        };
        for file in files {
            let path = file.unwrap().path();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o077, 0);
            }
            let value: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
            found.push(value["record"]["setAside"].as_str().unwrap().to_owned());
        }
    }
    found
}
/// The records that still wait.
fn waiting(root: &Path) -> usize {
    crate::capture::retained_work(&root.join("db"))
        .unwrap()
        .0
        .len()
}
fn told(root: &Path, now: i64) -> Value {
    let base = root.join("db");
    crate::neo::check::check(&base, &base.join("_neo"), now).unwrap()["standing"].clone()
}
/// Both leases every writer of the workspace takes.
struct Holder(
    #[allow(dead_code, reason = "held")] kernel_lease::KernelLease,
    #[allow(dead_code, reason = "held")] crate::store::lock::LockGuard,
);
fn hold(root: &Path) -> Holder {
    let partition = journal(root).parent().unwrap().to_path_buf();
    let leases = TrustedDirectory::open(&partition.join(".native-capture-leases")).unwrap();
    let kernel = kernel_lease::acquire(&leases, "workspace", &Cancel::never(), &mut || {}).unwrap();
    let neo = Lock::try_acquire_neo(&partition.join(".neo-write.lock"), Duration::from_secs(300));
    Holder(kernel, neo.unwrap().unwrap())
}

/// A turn whose record has used up its attempts, with the engine closed after it.
fn used_up(root: &Path, host: &Arc<FakeHost>) {
    let engine = open(host, root);
    assert_eq!(
        capture(&engine, turn(root, "run-0", "The first shelf is red."))["stored"],
        1
    );
    let held = hold(root);
    let said = capture(&engine, turn(root, "run-1", "The second shelf is green."));
    assert_eq!(said["stored"], 1, "{said}");
    engine.close(None).unwrap();
    drop(held);
    assert_eq!(waiting(root), 1);
    host.set_failing(true);
    for round in 0..6 {
        assert_eq!(waiting(root), 1, "{round}");
        open(host, root).close(None).unwrap();
    }
    host.set_failing(false);
    assert_eq!(waiting(root), 0);
}

#[test]
fn a_record_that_used_up_its_attempts_is_set_aside_and_told() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    used_up(root, &host);
    assert_eq!(aside(root), ["recovery-exhausted"]);
    let told = told(root, host.now_ms());
    assert_eq!(told[0]["agent"], "agent");
    assert_eq!(told[0]["setAside"], json!({"recovery-exhausted":1}));
    // Later turns go on, and nobody comes back for what is set aside.
    let engine = open(&host, root);
    assert_eq!(
        capture(&engine, turn(root, "run-2", "The third shelf is blue."))["stored"],
        1
    );
    assert_eq!(journaled(root, "The third shelf is blue."), 1);
    assert_eq!(journaled(root, "The second shelf is green."), 0);
    assert_eq!(aside(root).len(), 1);
    engine.close(None).unwrap();
    // Seven days, as for everything that is retained.
    let now = host.now_ms();
    host.set_now_ms(now + 7 * DAY - 1000);
    open(&host, root).close(None).unwrap();
    assert_eq!(aside(root).len(), 1);
    host.set_now_ms(now + 7 * DAY + 1000);
    open(&host, root).close(None).unwrap();
    assert_eq!(aside(root), Vec::<String>::new());
}

#[test]
fn a_forgotten_message_does_not_stay_in_what_was_set_aside() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    used_up(root, &host);
    let engine = open(&host, root);
    let forget = |text: &str| {
        let caller = user_turn_value(root, "owner-a", "run-forget");
        let card = rows(root, "agent")
            .into_iter()
            .find(|card| card.text == text);
        let request = json!({"id":card.unwrap().id,"p":caller["principal"],"a":caller["agent"]});
        methods::dispatch(&engine, "engine.memory.forget", &request, &Cancel::never()).unwrap();
    };
    forget("The first shelf is red.");
    assert_eq!(aside(root).len(), 1);
    forget("The second shelf is green.");
    assert_eq!(aside(root), Vec::<String>::new());
    engine.close(None).unwrap();
}

/// The same turn delivered again is finished under today's settings, and then nothing of it is set
/// aside any more.
#[test]
fn a_turn_that_was_set_aside_can_be_delivered_again() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    let engine = open(&host, root);
    assert_eq!(
        capture(&engine, turn(root, "run-0", "The first shelf is red."))["stored"],
        1
    );
    let journal = journal(root);
    let whole = fs::read(&journal).unwrap();
    // A journal nobody can read: Neo refuses this turn, and that is no reason to lose it.
    fs::write(&journal, b"{\"id\":\n").unwrap();
    let said = capture(&engine, turn(root, "run-1", "The second shelf is green."));
    assert_eq!(said["stored"], 1, "{said}");
    assert_eq!(waiting(root), 0);
    assert_eq!(aside(root), ["store-refused"]);
    fs::write(&journal, whole).unwrap();
    engine.close(None).unwrap();
    let engine = open(&host, root);
    let again = capture(&engine, turn(root, "run-1", "The second shelf is green."));
    // The card is there already, and Neo gets what it lacks.
    assert_eq!(again["reason"], "duplicate-turn");
    assert_eq!(journaled(root, "The second shelf is green."), 1);
    assert_eq!(aside(root), Vec::<String>::new());
    assert_eq!((waiting(root), rows(root, "agent").len()), (0, 2));
    engine.close(None).unwrap();
}

/// A message that makes no card has no other record than Neo's.
#[test]
fn a_turn_without_a_card_waits_for_neo_too() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    let engine = open(&host, root);
    assert_eq!(
        capture(&engine, turn(root, "run-0", "The first shelf is red."))["stored"],
        1
    );
    let held = hold(root);
    let said = capture(&engine, turn(root, "run-1", "ok"));
    assert_eq!(said, json!({"stored":0,"skipped":0}));
    assert_eq!(waiting(root), 1);
    drop(held);
    capture(&engine, turn(root, "run-2", "The third shelf is blue."));
    assert_eq!(journaled(root, "ok"), 1);
    assert_eq!(waiting(root), 0);
    assert_eq!(rows(root, "agent").len(), 2);
    engine.close(None).unwrap();
}

/// The caller gives up after the card is stored. It hears that the turn is stored, so nobody will
/// deliver it again.
#[test]
fn a_caller_that_gives_up_after_the_card_leaves_neo_its_message() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    let engine = open(&host, root);
    assert_eq!(
        capture(&engine, turn(root, "run-0", "The first shelf is red."))["stored"],
        1
    );
    let given_up = turn(root, "run-1", "The second shelf is green.");
    let cancel = given_up.cancel.clone();
    let held = Mutex::new(Some(hold(root)));
    at_post_points(root.join("state"), move |point, _| {
        if point == PostPoint::Acknowledged && held.lock().unwrap().take().is_some() {
            cancel.cancel();
        }
    });
    let said = capture(&engine, given_up);
    assert_eq!(said["stored"], 1, "{said}");
    capture(&engine, turn(root, "run-2", "The third shelf is blue."));
    assert_eq!(journaled(root, "The second shelf is green."), 1);
    assert_eq!(waiting(root), 0);
    engine.close(None).unwrap();
}

/// What waits longer than ten minutes is told with its agent, a shorter wait is nobody's business.
#[test]
fn a_neo_that_does_not_go_on_is_told_after_ten_minutes() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    let engine = open(&host, root);
    assert_eq!(
        capture(&engine, turn(root, "run-0", "The first shelf is red."))["stored"],
        1
    );
    let held = hold(root);
    capture(&engine, turn(root, "run-1", "The second shelf is green."));
    engine.close(None).unwrap();
    drop(held);
    let now = host.now_ms();
    assert_eq!(told(root, now + 9 * 60 * 1000), json!([]));
    let told = told(root, now + 11 * 60 * 1000);
    assert_eq!(
        (&told[0]["agent"], &told[0]["waiting"]),
        (&json!("agent"), &json!(1))
    );
}
