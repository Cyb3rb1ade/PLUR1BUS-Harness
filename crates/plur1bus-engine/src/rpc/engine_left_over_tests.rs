//! What a turn leaves behind when it cannot be finished at once: it waits for whatever is missing,
//! nobody else waits for it, its text goes when it has to, and Neo gets the rest.
#![allow(clippy::unwrap_used, clippy::panic, reason = "fixture assertions")]
use super::*;
use crate::{
    capture::drain_lane,
    embedding::seam::{EmbedHook, REFUSES_MARKED, UNEMBEDDABLE},
    store::{directory::TrustedDirectory, kernel_lease, lock::Lock},
};
use std::{collections::BTreeMap, time::Instant};

const HOUR: i64 = 60 * 60 * 1000;
const DAY: i64 = 24 * HOUR;
const FIRST: &str = "The first shelf is red.";
const SECOND: &str = "The second shelf is green.";
const THIRD: &str = "The third shelf is blue.";

/// A Neo host whose drains take every entry and whose steps wait one second for the workspace.
fn impatient(root: &Path) -> Arc<FakeHost> {
    let host = neo_host(root);
    set(&host, |config| {
        config["neo"]["agentEndBudgetMs"] = json!(1000);
        config["neo"]["embeddingDrain"] = json!({"enabled":true,"impact":"all"});
    });
    host
}
fn set(host: &FakeHost, change: impl FnOnce(&mut Value)) {
    let mut config = serde_json::to_value(host.config()).unwrap();
    change(&mut config);
    host.set_config(serde_json::from_value(config).unwrap());
}
fn opened(host: Arc<dyn HostServices>, root: &Path) -> ProcessEngine {
    let engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
    engine_capture::ProcessCapture::open(&engine, &root.join("db")).unwrap();
    recovery_settled(&engine);
    engine
}
fn said(turn: TurnRecord, run: &str, texts: &[&str]) -> TurnRecord {
    let mut value = serde_json::to_value(turn).unwrap();
    value["runId"] = json!(run);
    let messages = texts
        .iter()
        .map(|text| json!({"role":"user","content":text}));
    value["messages"] = Value::Array(messages.collect());
    serde_json::from_value(value).unwrap()
}
fn by_a(root: &Path, run: &str, texts: &[&str]) -> TurnRecord {
    said(user_turn(root, "owner-a", run), run, texts)
}
fn eventually(what: &str, holds: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !holds() {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}
fn partition(root: &Path) -> PathBuf {
    let workspaces = fs::read_dir(root.join("db/_neo/workspaces")).unwrap();
    let mut found: Vec<_> = workspaces.map(|entry| entry.unwrap().path()).collect();
    assert_eq!(found.len(), 1);
    found.remove(0)
}
/// Under how many IDs this message is in Neo, whoever said it.
fn in_neo(root: &Path, text: &str) -> usize {
    let mut found = std::collections::BTreeSet::new();
    let workspaces = fs::read_dir(root.join("db/_neo/workspaces"));
    for workspace in workspaces.into_iter().flatten().flatten() {
        let journal = fs::read_to_string(workspace.path().join("turn-journal.jsonl"));
        for line in journal.unwrap_or_default().lines() {
            // A line that is being written is read next time.
            let Ok(row) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            if row["content"] == text {
                found.insert(row["id"].to_string());
            }
        }
    }
    found.len()
}
/// The latest state of each queue entry.
fn entries(root: &Path) -> Vec<String> {
    let mut latest = BTreeMap::new();
    let queue = fs::read_to_string(partition(root).join("embedding-queue.jsonl")).unwrap();
    for line in queue.lines() {
        if let Ok(row) = serde_json::from_str::<Value>(line) {
            let state = row["status"].as_str().unwrap().to_owned();
            latest.insert(row["id"].to_string(), state);
        }
    }
    latest.into_values().collect()
}
fn embedded(root: &Path) -> bool {
    entries(root).iter().all(|state| state == "done")
}
fn scopes(root: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(root.join("db/_capture-admissions")).unwrap();
    let mut found: Vec<_> = entries
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir() && !path.ends_with(".leases"))
        .collect();
    found.sort();
    found
}
/// What is set aside, each with its reason.
fn aside(root: &Path) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for scope in scopes(root) {
        let files = fs::read_dir(scope.join("set-aside"));
        for file in files.into_iter().flatten() {
            let path = file.unwrap().path();
            if path.extension().is_some_and(|kind| kind == "json") {
                let text = fs::read_to_string(path).unwrap();
                let value: Value = serde_json::from_str(&text).unwrap();
                let reason = value["record"]["setAside"].as_str().unwrap().to_owned();
                found.push((reason, text));
            }
        }
    }
    found
}
fn reasons(root: &Path) -> Vec<String> {
    aside(root).into_iter().map(|(reason, _)| reason).collect()
}
/// Whether any file of the admissions, whatever its name, still has this text.
fn text_left(root: &Path, text: &str) -> bool {
    let dirs = scopes(root)
        .into_iter()
        .flat_map(|scope| [scope.join("set-aside"), scope]);
    let files = dirs.flat_map(|dir| fs::read_dir(dir).into_iter().flatten().flatten());
    let mut texts = files.map(|file| fs::read_to_string(file.path()).unwrap_or_default());
    texts.any(|all| all.contains(text))
}
/// The records that wait.
fn waiting(root: &Path) -> usize {
    let (records, _) = crate::capture::retained_work(&root.join("db")).unwrap();
    records.len()
}
/// Both leases every writer of the workspace takes.
struct Holder(
    #[allow(dead_code, reason = "held")] kernel_lease::KernelLease,
    #[allow(dead_code, reason = "held")] crate::store::lock::LockGuard,
);
fn hold(root: &Path) -> Holder {
    let partition = partition(root);
    let leases = TrustedDirectory::open(&partition.join(".native-capture-leases")).unwrap();
    let kernel = kernel_lease::acquire(&leases, "workspace", &Cancel::never(), &mut || {}).unwrap();
    let neo = Lock::try_acquire_neo(&partition.join(".neo-write.lock"), Duration::from_secs(300));
    Holder(kernel, neo.unwrap().unwrap())
}
/// A turn with these messages has its cards, Neo does not have it, and the process has ended.
fn one_waits(root: &Path, host: &Arc<FakeHost>, texts: &[&str]) {
    let engine = opened(host.clone(), root);
    assert_eq!(capture(&engine, by_a(root, "run-0", &[FIRST]))["stored"], 1);
    let held = hold(root);
    let told = capture(&engine, by_a(root, "run-1", texts));
    assert_eq!(told["stored"], texts.len(), "{told}");
    engine.close(None).unwrap();
    drop(held);
    assert_eq!(waiting(root), 1);
}
/// `count` attempts of its own for what waits: the host answers with an error.
fn attempts(root: &Path, host: &Arc<FakeHost>, count: usize) {
    host.set_failing(true);
    for _ in 0..count {
        opened(host.clone(), root).close(None).unwrap();
    }
    host.set_failing(false);
}
/// The same record after it has used up its attempts.
fn used_up(root: &Path, host: &Arc<FakeHost>, texts: &[&str]) {
    one_waits(root, host, texts);
    attempts(root, host, 6);
    assert_eq!(waiting(root), 0);
    assert_eq!(reasons(root), ["recovery-exhausted"]);
}
fn forget(root: &Path, engine: &ProcessEngine, text: &str) {
    let cards = rows(root, "agent");
    let card = cards.iter().find(|card| card.text == text).unwrap();
    let caller = user_turn_value(root, "owner-a", "run-forget");
    let request = json!({"id":card.id,"p":caller["principal"],"a":caller["agent"]});
    methods::dispatch(engine, "engine.memory.forget", &request, &Cancel::never()).unwrap();
}
/// The switch in the settings file, as another program sets it: nothing here hears of it.
fn switched_off_beside(root: &Path) {
    let turn = by_a(root, "run-1", &[SECOND]);
    let context =
        crate::context::RequestContext::build(&turn.principal, &turn.agent, host(root).as_ref())
            .unwrap();
    let beside = tempfile::tempdir_in(root).unwrap();
    let switch = json!({"agentId":"agent","workspaceIdentity":context.workspace_key,
        "expectedRevision":0,"enabled":false,"actorId":"system"});
    let policies = crate::ops::workspace_policy::PolicyStore::new(beside.path()).unwrap();
    policies.set(&switch, 10_000).unwrap();
    let file = "control/workspace-policy.json";
    let to = root.join("db").join(file);
    crate::store::paths::secure_dir(to.parent().unwrap()).unwrap();
    fs::copy(beside.path().join(file), to).unwrap();
}

/// A process that ends between its last word and the drain, and in the middle of the next turn. Its
/// Core had registered the channel. Run by [`left_by_a_killed_engine`] only.
#[test]
fn an_engine_that_is_killed() {
    let Some(root) = std::env::var_os("PLUR1BUS_TEST_KILLED_ENGINE") else {
        return;
    };
    let root = PathBuf::from(root);
    register_channel();
    let engine = opened(impatient(&root), &root);
    drain_lane::gate(&root.join("db"), Some(false));
    let first = over_channel(by_a(&root, "run-0", &[FIRST]));
    assert_eq!(capture(&engine, first)["stored"], 1);
    let there = root.join("there");
    let _hook = EmbedHook::on("second shelf", move |_, _| {
        fs::write(&there, "").unwrap();
        loop {
            std::thread::sleep(Duration::from_secs(1));
        }
    });
    let second = over_channel(by_a(&root, "run-1", &[SECOND]));
    let _ = engine.capture(second, options()).unwrap().done.recv();
}
/// None of the four channels that every engine knows, and no other test registers it.
const CHANNEL: &str = "harbour";
fn register_channel() {
    crate::context::RouteVocabulary::shared()
        .register(CHANNEL)
        .unwrap();
}
fn over_channel(turn: TurnRecord) -> TurnRecord {
    let mut value = serde_json::to_value(turn).unwrap();
    value["principal"]["channel"] = json!(CHANNEL);
    serde_json::from_value(value).unwrap()
}
fn left_by_a_killed_engine() -> tempfile::TempDir {
    let scratch = scratch();
    let root = scratch.path();
    let name = std::any::type_name_of_val(&an_engine_that_is_killed);
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name.split_once("::").unwrap().1])
        .env("PLUR1BUS_TEST_KILLED_ENGINE", root)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    eventually("the child never got there", || root.join("there").exists());
    child.kill().unwrap();
    child.wait().unwrap();
    scratch
}

/// Only the engine starts anew, beside a running Core. It is at work before the Core has connected
/// and registered its channels. Until then the callers of such a channel are nobody else's: their
/// records, plans and entries wait, and that is no attempt.
#[test]
fn a_channel_that_is_not_registered_yet_is_no_other_caller() {
    let scratch = left_by_a_killed_engine();
    let root = scratch.path();
    assert_eq!((waiting(root), rows(root, "agent").len()), (1, 1));
    let left = entries(root);
    assert!(left.contains(&"pending".to_owned()), "{left:?}");
    let engine = ProcessEngine::new(impatient(root), Some(Seam::FlatEmbedder)).unwrap();
    engine.resume_left_behind();
    assert!(engine.capture.recovered_for_test(Duration::from_secs(180)));
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!((waiting(root), reasons(root).len()), (1, 0));
    let files = scopes(root)
        .into_iter()
        .flat_map(|scope| fs::read_dir(scope).unwrap());
    let mut files = files
        .map(|file| file.unwrap().path())
        .filter(|path| path.is_file());
    let record: Value = serde_json::from_slice(&fs::read(files.next().unwrap()).unwrap()).unwrap();
    assert_eq!(record["record"].get("recoveryAttempts"), None);
    register_channel();
    eventually("the record waits", || waiting(root) == 0);
    eventually("the entries wait", || embedded(root));
    assert_eq!(rows(root, "agent").len(), 2);
    assert_eq!((in_neo(root, FIRST), in_neo(root, SECOND)), (1, 1));
    assert_eq!(reasons(root), Vec::<String>::new());
    engine.close(None).unwrap();
}

/// The storing is switched off while a turn waits. Its text goes, whatever else has changed since,
/// and whether anybody would still go on with it.
#[test]
fn what_was_switched_off_goes_whatever_else_has_changed() {
    for case in ["settings", "attempts"] {
        let scratch = scratch();
        let root = scratch.path();
        let host = impatient(root);
        one_waits(root, &host, &[SECOND]);
        if case == "attempts" {
            attempts(root, &host, 5);
            assert_eq!(waiting(root), 1);
        } else {
            set(&host, |config| config["duplicateThreshold"] = json!(0.97));
        }
        switched_off_beside(root);
        opened(host, root).close(None).unwrap();
        assert_eq!((waiting(root), reasons(root).len()), (0, 0), "{case}");
        assert!(!text_left(root, SECOND), "{case}");
    }
}

/// The same for a turn that was set aside before. The switch of this engine takes its text along,
/// that of another program is seen at the next start and within the hour.
#[test]
fn what_was_set_aside_goes_with_the_switch() {
    for case in ["here", "start", "hour"] {
        let scratch = scratch();
        let root = scratch.path();
        let host = impatient(root);
        used_up(root, &host, &[SECOND]);
        let running = (case == "hour").then(|| opened(host.clone(), root));
        if case == "here" {
            revoke_for(root, &by_a(root, "run-1", &[SECOND]));
            assert!(!text_left(root, SECOND), "{case}");
        } else {
            switched_off_beside(root);
            assert!(text_left(root, SECOND), "{case}");
        }
        let engine = running.unwrap_or_else(|| opened(host.clone(), root));
        assert_eq!(text_left(root, SECOND), case == "hour", "{case}");
        host.set_now_ms(host.now_ms() + 2 * HOUR);
        let swept = engine
            .capture
            .look_at_clock_for_test(Duration::from_secs(60));
        assert_eq!(swept, Some(true), "{case}");
        assert!(!text_left(root, SECOND), "{case}");
        engine.close(None).unwrap();
    }
}

/// A process ends while it sets something aside. The half of it has the whole text and goes after an
/// hour, as beside the records that wait.
#[test]
fn a_half_written_file_among_what_was_set_aside_goes() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    used_up(root, &host, &[SECOND]);
    let dirs = scopes(root)
        .into_iter()
        .map(|scope| scope.join("set-aside"));
    let dir = dirs.into_iter().find(|dir| dir.is_dir()).unwrap();
    let whole = fs::read_dir(&dir).unwrap().next().unwrap().unwrap();
    let name = whole.file_name().into_string().unwrap();
    // As `atomic_write` names it.
    let half = dir.join(format!(".{name}.4711.{:012x}.tmp", 7));
    fs::rename(whole.path(), &half).unwrap();
    // Nothing else is left: a start still has to look at it.
    host.set_now_ms(modified_ms(&half) + 2 * HOUR);
    let engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
    engine.resume_left_behind();
    assert!(engine.capture.is_composed());
    assert!(engine.capture.recovered_for_test(Duration::from_secs(180)));
    assert!(!text_left(root, SECOND));
    engine.close(None).unwrap();
}

/// Seven days are the end of what was set aside, also when nobody says anything any more.
#[test]
fn what_was_set_aside_has_an_end_without_another_turn() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    used_up(root, &host, &[SECOND]);
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    engine.resume_left_behind();
    assert!(engine.capture.is_composed());
    assert!(engine.capture.recovered_for_test(Duration::from_secs(180)));
    assert_eq!(reasons(root).len(), 1);
    host.set_now_ms(host.now_ms() + 8 * DAY);
    let swept = engine
        .capture
        .look_at_clock_for_test(Duration::from_secs(60));
    assert_eq!((swept, reasons(root).len()), (Some(true), 0));
    engine.close(None).unwrap();
    // Then there is nothing to look at.
    let engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
    engine.resume_left_behind();
    assert!(!engine.capture.is_composed());
    engine.close(None).unwrap();
}

/// The deletions of one agent cannot be read. That keeps its own text until its end, and nobody
/// else's.
#[test]
fn a_damaged_list_of_deletions_keeps_nobody_elses_text() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    used_up(root, &host, &[SECOND]);
    // The same record of another agent, in scopes before and after this one.
    let mut other: Value = serde_json::from_str(&aside(root).remove(0).1).unwrap();
    other["record"]["proof"]["agent"] = json!("other");
    for scope in ["0000000000000000", "ffffffffffffffff"] {
        let dir = root.join("db/_capture-admissions").join(scope);
        crate::store::paths::secure_dir(&dir).unwrap();
        crate::store::paths::secure_dir(&dir.join("set-aside")).unwrap();
        let file = dir
            .join("set-aside")
            .join(format!("{}.json", "a".repeat(64)));
        crate::store::atomic_write::atomic_write(&file, other.to_string().as_bytes()).unwrap();
    }
    let deletions =
        crate::store::tombstone::TombstoneRegistry::new(&root.join("db"), "other").unwrap();
    fs::create_dir_all(deletions.path().parent().unwrap()).unwrap();
    fs::write(deletions.path(), b"{\"damaged\":\n{\"twice\":\n").unwrap();
    let engine = opened(host.clone(), root);
    assert_eq!(reasons(root).len(), 3);
    forget(root, &engine, SECOND);
    assert_eq!(reasons(root).len(), 2);
    host.set_now_ms(host.now_ms() + 8 * DAY);
    engine
        .capture
        .look_at_clock_for_test(Duration::from_secs(60));
    assert_eq!(reasons(root).len(), 0);
    engine.close(None).unwrap();
}

/// Two messages, and one of them is forgotten: while the turn waits, or after it was set aside. The
/// other one gets into Neo, and nothing of the forgotten one is left.
#[test]
fn a_forgotten_message_takes_no_other_one_along() {
    for case in ["waits", "set aside"] {
        let scratch = scratch();
        let root = scratch.path();
        let host = impatient(root);
        if case == "waits" {
            one_waits(root, &host, &[SECOND, THIRD]);
        } else {
            used_up(root, &host, &[SECOND, THIRD]);
        }
        let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
        engine.capture.hold_recovery();
        forget(root, &engine, SECOND);
        engine.close(None).unwrap();
        let engine = opened(host, root);
        if case == "set aside" {
            assert!(!text_left(root, SECOND) && text_left(root, THIRD));
            let again = capture(&engine, by_a(root, "run-1", &[SECOND, THIRD]));
            assert_eq!(again["reason"], "duplicate-turn");
        }
        assert_eq!((waiting(root), reasons(root).len()), (0, 0), "{case}");
        assert_eq!(
            (in_neo(root, SECOND), in_neo(root, THIRD)),
            (0, 1),
            "{case}"
        );
        engine.close(None).unwrap();
    }
}

/// The card of a turn that waits is changed. What was said is still what was said.
#[test]
fn a_changed_card_costs_neo_no_message() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    one_waits(root, &host, &[SECOND]);
    let cards = rows(root, "agent");
    let card = cards.iter().find(|card| card.text == SECOND).unwrap();
    let store = Store::open(&root.join("db/current/agent"), OpenMode::ReadWrite, None).unwrap();
    let patch = crate::store::RowPatch {
        retrieval_count: Some(1.0),
        ..Default::default()
    };
    store.patch(&card.id, &patch).unwrap();
    drop(store);
    opened(host, root).close(None).unwrap();
    assert_eq!((waiting(root), reasons(root).len()), (0, 0));
    assert_eq!(in_neo(root, SECOND), 1);
}

/// The Core's replay brings a turn under the other person key. As long as the record of the first
/// delivery is not finished, the second one is not said: also when the first one is just ending, or
/// when its record cannot be finished now. The Core keeps the line and brings it again.
#[test]
fn a_repeated_delivery_waits_for_the_record_of_the_first() {
    let scratch = scratch();
    let root = scratch.path();
    crate::capture::accept::hold_back(root.join("state"));
    let core = Arc::new(CrashHost {
        inner: neo_host(root),
        root: root.to_path_buf(),
        phase: "recovery-fails".into(),
    });
    let engine = ProcessEngine::new(core, Some(Seam::FlatEmbedder)).unwrap();
    let first = said(live(root), "journal:line", &[SECOND]);
    let cancel = first.cancel.clone();
    let once = AtomicBool::new(false);
    let _hook = EmbedHook::on("second shelf", move |_, _| {
        if !once.swap(true, Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(500));
            cancel.cancel();
        }
    });
    let first = engine.capture(first, options()).unwrap();
    eventually("Neo has nothing", || in_neo(root, SECOND) == 1);
    fs::write(root.join("fail"), "").unwrap();
    let line = said(journaled(root), "journal:line", &[SECOND]);
    let beside = capture(&engine, line.clone());
    assert_eq!(done(&first)["reason"], "aborted");
    assert!(!handled(&beside), "{beside}");
    let again = capture(&engine, line.clone());
    assert!(!handled(&again), "{again}");
    assert_eq!((in_neo(root, SECOND), waiting(root)), (1, 1));
    fs::remove_file(root.join("fail")).unwrap();
    assert_eq!(capture(&engine, line)["reason"], "duplicate-turn");
    assert_eq!((in_neo(root, SECOND), waiting(root)), (1, 0));
    assert_eq!(rows(root, "agent").len(), 1);
    engine.close(None).unwrap();
}

/// The provider is not ready when a start takes up what waits in the queue. It is asked again, and
/// so it is at the next start.
#[test]
fn entries_that_the_provider_could_not_embed_are_taken_up_again() {
    let _one = refusing();
    for case in ["later", "next start"] {
        let scratch = scratch();
        let root = scratch.path();
        let host = impatient(root);
        let text = format!("The fourth shelf is broken. {UNEMBEDDABLE}");
        let engine = opened(host.clone(), root);
        drain_lane::gate(&root.join("db"), Some(false));
        let turn = by_a(root, "run-0", &[text.as_str()]);
        assert_eq!(capture(&engine, turn)["stored"], 1);
        host.set_away(true);
        drain_lane::gate(&root.join("db"), None);
        engine.close(None).unwrap();
        host.set_away(false);
        assert!(!embedded(root));
        REFUSES_MARKED.store(true, Ordering::SeqCst);
        let mut engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
        engine.resume_left_behind();
        eventually("nobody takes them up", || {
            entries(root).iter().all(|state| state != "pending")
        });
        if case == "next start" {
            engine.close(None).unwrap();
            engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
        }
        REFUSES_MARKED.store(false, Ordering::SeqCst);
        if case == "next start" {
            engine.resume_left_behind();
        }
        eventually("nobody comes back for them", || embedded(root));
        engine.close(None).unwrap();
    }
}

/// A turn is cut off after Neo has it, and its provider stays away for a while. The recovery does
/// not finish it without its card, and the replay does not say it a second time.
#[test]
fn a_turn_that_waits_does_not_lose_its_card_to_an_outage() {
    let _one = refusing();
    let scratch = scratch();
    let root = scratch.path();
    let text = format!("The fifth shelf is empty. {UNEMBEDDABLE}");
    let engine = ProcessEngine::new(neo_host(root), Some(Seam::FlatEmbedder)).unwrap();
    let first = said(live(root), "journal:line", &[text.as_str()]);
    let cancel = first.cancel.clone();
    let once = AtomicBool::new(false);
    let _hook = EmbedHook::on("fifth shelf", move |_, _| {
        if !once.swap(true, Ordering::SeqCst) {
            cancel.cancel();
            std::thread::sleep(Duration::from_millis(300));
        }
    });
    REFUSES_MARKED.store(true, Ordering::SeqCst);
    let first = capture(&engine, first);
    // The recovery has come back at least once.
    std::thread::sleep(Duration::from_secs(4));
    let kept = waiting(root);
    REFUSES_MARKED.store(false, Ordering::SeqCst);
    assert_eq!((&first["stored"], kept), (&json!(0), 1));
    let line = said(journaled(root), "journal:line", &[text.as_str()]);
    assert_eq!(capture(&engine, line)["reason"], "duplicate-turn");
    assert_eq!((in_neo(root, &text), waiting(root)), (1, 0));
    assert_eq!(rows(root, "agent").len(), 1);
    engine.close(None).unwrap();
}

/// A host that is gone for single agents.
struct AwayFor {
    inner: Arc<FakeHost>,
    agents: Mutex<Vec<String>>,
}
impl HostServices for AwayFor {
    fn state_dir(&self) -> &Path {
        self.inner.state_dir()
    }
    fn config(&self) -> EngineConfig {
        self.inner.config()
    }
    fn workspace_dir(&self, agent: &AgentId) -> Result<Option<PathBuf>, HostError> {
        let away = self.agents.lock().unwrap();
        if away.iter().any(|one| one == agent.as_str()) {
            return Err(HostError::Unavailable);
        }
        drop(away);
        self.inner.workspace_dir(agent)
    }
    fn llm(&self) -> Option<&dyn LlmPort> {
        self.inner.llm()
    }
    fn secrets(&self) -> Option<&dyn SecretPort> {
        self.inner.secrets()
    }
    fn egress(&self) -> &dyn EgressGate {
        self.inner.egress()
    }
    fn emit(&self, event: &str, payload: Value) {
        self.inner.emit(event, payload);
    }
    fn now_ms(&self) -> i64 {
        self.inner.now_ms()
    }
    fn platform(&self) -> &PlatformCapabilities {
        self.inner.platform()
    }
    fn journal_backlog(&self) -> Option<JournalBacklog> {
        self.inner.journal_backlog()
    }
}

/// What one agent has waits for good, longer with every look. A moment without a host costs another
/// agent a moment all the same.
#[test]
fn a_record_that_stays_held_up_keeps_no_other_agent_waiting() {
    let scratch = scratch();
    let root = scratch.path();
    let host = Arc::new(AwayFor {
        inner: neo_host(root),
        agents: Mutex::default(),
    });
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    let cut_off = |agent: &'static str, marker: &'static str, turn: TurnRecord| {
        let away = host.clone();
        let once = AtomicBool::new(false);
        let _hook = EmbedHook::on(marker, move |_, _| {
            if !once.swap(true, Ordering::SeqCst) {
                away.agents.lock().unwrap().push(agent.to_owned());
            }
        });
        capture(&engine, turn);
    };
    let of = |agent: &str| {
        let (records, _) = crate::capture::retained_work(&root.join("db")).unwrap();
        records.iter().filter(|(one, _)| one == agent).count()
    };
    let stuck = by_a(root, "run-stuck", &["The cellar shelf stays shut."]);
    cut_off("agent", "cellar shelf", stuck);
    assert_eq!(of("agent"), 1);
    // After 1, 3, 7 and 15 seconds: the next look is at 31.
    std::thread::sleep(Duration::from_secs(17));
    let brief = foreign_owner_turn(root, "run-brief");
    let brief = said(brief, "run-brief", &["The attic shelf opens soon."]);
    cut_off("other", "attic shelf", brief);
    assert_eq!(of("other"), 1);
    host.agents.lock().unwrap().retain(|one| one != "other");
    let started = Instant::now();
    eventually("the other one waits", || of("other") == 0);
    let took = started.elapsed();
    assert!(took < Duration::from_secs(8), "{took:?}");
    assert_eq!(of("agent"), 1);
    host.agents.lock().unwrap().clear();
    engine.close(None).unwrap();
}

/// A record that has had attempts waits for its host. Somebody else delivers the same turn and has
/// no host for it either: the recovery comes back for the record as before.
#[test]
fn a_delivery_by_somebody_else_leaves_the_record_waiting() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    one_waits(root, &host, &[SECOND]);
    attempts(root, &host, 3);
    let core = Arc::new(CrashHost {
        inner: host,
        root: root.to_path_buf(),
        phase: "recovery-fails".into(),
    });
    fs::write(root.join("fail"), "").unwrap();
    let engine = opened(core, root);
    std::thread::sleep(Duration::from_millis(1500));
    let mut line = serde_json::to_value(by_a(root, "run-1", &[SECOND])).unwrap();
    line["principal"]["user"] = json!(crate::context::harness_user_principal("owner-b"));
    let line = capture(&engine, serde_json::from_value(line).unwrap());
    assert_eq!(line["reason"], "duplicate-turn");
    fs::remove_file(root.join("fail")).unwrap();
    eventually("nobody comes back for it", || waiting(root) == 0);
    assert_eq!(in_neo(root, SECOND), 1);
    engine.close(None).unwrap();
}

/// The record cannot be written for a while, as on a full disk: not even an attempt is counted then.
#[cfg(unix)]
#[test]
fn a_record_that_cannot_be_written_is_taken_up_later() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    one_waits(root, &host, &[SECOND]);
    let scope = scopes(root).remove(0);
    let mode = |mode| fs::set_permissions(&scope, fs::Permissions::from_mode(mode)).unwrap();
    mode(0o500);
    let engine = opened(host, root);
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(waiting(root), 1);
    mode(0o700);
    eventually("nobody comes back for it", || waiting(root) == 0);
    assert_eq!((in_neo(root, SECOND), reasons(root).len()), (1, 0));
    engine.close(None).unwrap();
}

/// The journal is over its bound and its archive cannot be written. It stays whole and grows on, and
/// no message is refused for that.
#[test]
fn an_archive_nobody_can_write_costs_no_message() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    set(&host, |config| config["neo"]["maxRecords"] = json!(500));
    let engine = opened(host.clone(), root);
    assert_eq!(capture(&engine, by_a(root, "run-0", &[FIRST]))["stored"], 1);
    engine.close(None).unwrap();
    let journal = partition(root).join("turn-journal.jsonl");
    let mut text = fs::read_to_string(&journal).unwrap();
    let row: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
    for n in 0..520 {
        let mut more = row.clone();
        more["id"] = json!(format!("turn_filler{n}"));
        more["content"] = json!(format!("filler {n}"));
        text.push_str(&format!("{more}\n"));
    }
    fs::write(&journal, text).unwrap();
    fs::write(partition(root).join("archives"), b"no directory").unwrap();
    let engine = opened(host, root);
    for (n, text) in [SECOND, THIRD].into_iter().enumerate() {
        let told = capture(&engine, by_a(root, &format!("run-{}", n + 1), &[text]));
        assert_eq!(told["stored"], 1, "{told}");
        assert_eq!(in_neo(root, text), 1, "{text}");
    }
    assert_eq!((waiting(root), reasons(root).len()), (0, 0));
    let left = fs::read_to_string(&journal).unwrap();
    assert!((0..520).all(|n| left.contains(&format!("\"filler {n}\""))));
    engine.close(None).unwrap();
}
