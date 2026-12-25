//! RS1c (R-CAP-8 to R-CAP-10): a capture answers before its Neo embedding drain. Readers
//! wait a moment for it and lose nothing else by it, no agent waits for another one's, and
//! a drain lost to a crash after the answer is caught up exactly once.
#![allow(clippy::unwrap_used, clippy::panic, reason = "fixture assertions")]
use super::*;
use crate::{
    capture::drain_lane::{self, Waited},
    embedding::{
        seam::{EmbedHook, Handed},
        EmbedKind,
    },
};
use std::{
    collections::HashMap,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
    thread,
    time::Instant,
};

/// A Neo host whose captures drain their embedding queue (the default at the pin).
fn drain_host(root: &Path) -> Arc<FakeHost> {
    let host = neo_host(root);
    let mut config = serde_json::to_value(host.config()).unwrap();
    config["neo"]["embeddingDrain"] = json!({"enabled":true,"impact":"all"});
    host.set_config(serde_json::from_value(config).unwrap());
    host
}

fn base(root: &Path) -> PathBuf {
    root.join("db")
}

fn find(root: &Path, name: &str) -> Option<PathBuf> {
    for entry in fs::read_dir(root).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find(&path, name) {
                return Some(found);
            }
        } else if entry.file_name() == name {
            return Some(path);
        }
    }
    None
}

/// The embedding queue's rows in file order.
fn queue(root: &Path) -> Vec<Value> {
    find(root, "embedding-queue.jsonl")
        .map(|path| fs::read_to_string(path).unwrap())
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// Queue IDs whose latest row is still pending.
fn pending(root: &Path) -> Vec<String> {
    let mut latest = HashMap::new();
    let mut order = Vec::new();
    for row in queue(root) {
        let id = row["id"].as_str().unwrap().to_owned();
        if !latest.contains_key(&id) {
            order.push(id.clone());
        }
        latest.insert(id, row["status"].as_str().unwrap_or_default().to_owned());
    }
    order
        .into_iter()
        .filter(|id| latest[id] == "pending")
        .collect()
}

/// How many `done` rows each queue ID has, and the position of its first one.
fn done_rows(root: &Path) -> HashMap<String, (usize, usize)> {
    let mut done: HashMap<String, (usize, usize)> = HashMap::new();
    for (at, row) in queue(root).iter().enumerate() {
        if row["status"] == "done" {
            let entry = done
                .entry(row["id"].as_str().unwrap().to_owned())
                .or_insert((0, at));
            entry.0 += 1;
        }
    }
    done
}

fn recall_params(root: &Path, budget: Option<Value>) -> Value {
    let turn = user_turn_value(root, "owner-a", "recall");
    let mut query = json!({"query":"Which labels does the archive test project use?",
        "principal":turn["principal"],"agent":{"origin":"user","background":false}});
    if let Some(budget) = budget {
        query["budget"] = budget;
    }
    json!({"query":query,"options":{"reranker":"off"}})
}

fn drain_phase<'a>(recall: &'a Value, list: &str) -> Option<&'a Value> {
    recall["timing"]["phases"][list]
        .as_array()
        .unwrap()
        .iter()
        .find(|phase| phase["phase"] == "neo-drain-wait")
}

fn drained(root: &Path) {
    drained_of(root, "agent", "owner-a");
}

fn drained_of(root: &Path, agent: &str, owner: &str) {
    let person = crate::context::harness_user_principal(owner);
    let end = Instant::now() + Duration::from_secs(60);
    let waited = drain_lane::wait(&base(root), agent, &person, end);
    assert!(!matches!(waited, Waited::Expired(_)), "{waited:?}");
}

fn open(host: Arc<FakeHost>) -> ProcessEngine {
    let engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
    recovery_settled(&engine);
    engine
}

fn scratch() -> tempfile::TempDir {
    tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap()
}

/// A turn of `owner` with `agent` about `subject`.
fn about(root: &Path, agent: &str, owner: &str, subject: &str) -> TurnRecord {
    let mut value = user_turn_value(root, owner, &format!("run-{subject}"));
    value["agentId"] = json!(agent);
    value["principal"]["agentId"] = json!(agent);
    value["sessionKey"] = json!(format!("agent:{agent}:{subject}"));
    let workspace = fs::canonicalize(root.join(format!("workspace-{agent}"))).unwrap();
    value["principal"]["workspace"] = json!(format!("workspace-dir:v1:{}", workspace.display()));
    value["messages"] = json!([
        {"role":"user","content":format!("Please remember that the {subject} project ships on Friday.")},
        {"role":"assistant","content":format!("I noted the Friday of the {subject} project.")}
    ]);
    serde_json::from_value(value).unwrap()
}

fn recall(engine: &ProcessEngine, params: &Value) -> Value {
    methods::dispatch(engine, "engine.recall", params, &Cancel::never()).unwrap()
}

/// The names of the stages a recall ran, per table, and the lines of its blocks. Card IDs
/// are random and decide the order of equal scores, so they are left out and lines sorted.
fn stages_and_content(recall: &Value) -> (Vec<String>, Vec<String>) {
    let stages = recall["timing"]["namespacePhases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|phase| phase["phase"].as_str().unwrap().to_owned())
        .collect();
    let id = regex::Regex::new("[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}").unwrap();
    let mut lines: Vec<_> = recall["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|block| {
            let name = block["name"].as_str().unwrap().to_owned();
            let text = block["text"].as_str().unwrap().to_owned();
            text.lines()
                .map(|line| format!("{name}: {}", id.replace_all(line, "ID")))
                .collect::<Vec<_>>()
        })
        .collect();
    lines.sort();
    (stages, lines)
}

/// A drain that does not come back costs a recall a short wait and nothing else: the same
/// stages, the same content as without a drain, also when the query itself takes 250 ms. In
/// the second case the wait alone is longer than the soft budget (chosen here): a wait taken
/// from that budget would cost stages. Budgets and bounds are seconds apart, so that a slow
/// machine cannot decide the test.
#[test]
fn a_recall_next_to_a_hanging_drain_keeps_its_stages_and_its_content() {
    for (query_ms, soft_ms, chosen) in [(0, 60_000, None), (250, 10_000, Some(11_000))] {
        let marker = format!("hanging-{query_ms}");
        let run = |drain: bool| {
            let scratch = scratch();
            let root = scratch.path();
            let host = drain_host(root);
            let mut config = serde_json::to_value(host.config()).unwrap();
            config["neo"]["embeddingDrain"]["enabled"] = json!(drain);
            host.set_config(serde_json::from_value(config).unwrap());
            let engine = open(host);
            if drain {
                drain_lane::gate(&base(root), Some(false));
            }
            let result = capture(&engine, about(root, "agent", "owner-a", &marker));
            if !drain {
                drained(root);
            }
            assert_eq!(result["stored"], 2, "{result}");
            let mut params = recall_params(root, Some(json!({"softMs":soft_ms,"hardMs":120_000})));
            params["query"]["query"] = json!(format!("When does the {marker} project ship?"));
            // The first recall of a process warms caches; the second one is compared.
            recall(&engine, &params);
            if let Some(ms) = chosen {
                drain_lane::set_patience(&base(root), Duration::from_millis(ms));
            }
            let recalled = recall(&engine, &params);
            assert_eq!(recalled["degraded"], Value::Null, "{recalled}");
            assert_eq!(
                recalled["timing"]["phases"]["softBudgetMs"].as_f64(),
                Some(f64::from(soft_ms))
            );
            let waited = drain_phase(&recalled, "completed").map(|p| p["ms"].as_f64().unwrap());
            assert_eq!(waited.is_some(), drain, "{recalled}");
            assert_eq!(drain_phase(&recalled, "errors").is_some(), drain);
            // A quarter of the soft budget, never more than 100 ms (a quarter here is 15 s).
            let least = chosen.unwrap_or(100) as f64;
            assert!(
                waited.is_none_or(|ms| ms >= least && ms < least + 5_000.0),
                "{waited:?}"
            );
            assert!(!drain || !pending(root).is_empty());
            drain_lane::gate(&base(root), None);
            engine.close(None).unwrap();
            stages_and_content(&recalled)
        };
        let _slow = EmbedHook::on(&format!("When does the {marker}"), move |by, _| {
            if by == Handed::Seam(EmbedKind::Query) {
                thread::sleep(Duration::from_millis(query_ms));
            }
        });
        let (without, with) = (run(false), run(true));
        assert!(without.0.len() > 3, "{without:?}");
        assert!(
            without.1.iter().any(|block| block.contains(&marker)),
            "{without:?}"
        );
        assert_eq!(with, without, "query {query_ms} ms");
    }
}

/// The caller's hard limit ends the wait too; it is not moved by it.
#[test]
fn the_wait_for_a_drain_does_not_outlast_the_hard_limit() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = open(drain_host(root));
    drain_lane::set_patience(&base(root), Duration::from_secs(60));
    drain_lane::gate(&base(root), Some(false));
    capture(&engine, about(root, "agent", "owner-a", "limited"));
    let started = Instant::now();
    let budget = json!({"softMs":100,"hardMs":5_000});
    let recalled = recall(&engine, &recall_params(root, Some(budget)));
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(recalled["degraded"]["reason"], "timeout", "{recalled}");
    drain_lane::gate(&base(root), None);
    engine.close(None).unwrap();
}

/// Only the drains of the same agent and the same person are waited for.
#[test]
fn a_recall_does_not_wait_for_another_persons_drain() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = open(drain_host(root));
    drain_lane::gate(&base(root), Some(false));
    capture(&engine, about(root, "agent", "owner-a", "private"));
    let mut params = recall_params(root, None);
    params["query"]["principal"]["user"] = json!(crate::context::harness_user_principal("owner-b"));
    let recalled = recall(&engine, &params);
    assert!(drain_phase(&recalled, "completed").is_none(), "{recalled}");
    drain_lane::gate(&base(root), None);
    engine.close(None).unwrap();
}

/// One agent's drain hangs; the other agent's entries are embedded all the same.
#[test]
fn an_agent_does_not_wait_for_another_agents_drain() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = open(drain_host(root));
    let go = Arc::new(AtomicBool::new(false));
    let (gate, hangs) = (go.clone(), Arc::new(AtomicBool::new(false)));
    let seen = hangs.clone();
    let _hook = EmbedHook::on("slow-agent", move |by, cancel| {
        while by == Handed::Drain && !gate.load(SeqCst) && !cancel.is_cancelled() {
            seen.store(true, SeqCst);
            thread::sleep(Duration::from_millis(1));
        }
    });
    assert_eq!(
        capture(&engine, about(root, "agent", "owner-a", "slow-agent"))["stored"],
        2
    );
    assert_eq!(
        capture(&engine, about(root, "other", "owner-b", "quick-agent"))["stored"],
        2
    );
    drained_of(root, "other", "owner-b");
    assert!(hangs.load(SeqCst));
    let person = crate::context::harness_user_principal("owner-a");
    assert!(matches!(
        drain_lane::wait(&base(root), "agent", &person, Instant::now()),
        Waited::Expired(_)
    ));
    go.store(true, SeqCst);
    drained(root);
    engine.close(None).unwrap();
}

/// A drain's time limit counts from its own start. Behind others for longer than its
/// capture's limit leaves over, it still runs.
#[test]
fn a_drain_that_had_to_wait_still_has_its_whole_time() {
    let scratch = scratch();
    let root = scratch.path();
    let host = drain_host(root);
    let mut config = serde_json::to_value(host.config()).unwrap();
    // 10 s are reserved and 3 s required: from the capture on, 2 s would be left to wait.
    config["runtime"] = json!({"captureTimeoutMs":15_000});
    host.set_config(serde_json::from_value(config).unwrap());
    let engine = open(host);
    drain_lane::gate(&base(root), Some(false));
    assert_eq!(
        capture(&engine, about(root, "agent", "owner-a", "patient"))["stored"],
        2
    );
    thread::sleep(Duration::from_millis(2500));
    drain_lane::gate(&base(root), None);
    drained(root);
    assert!(pending(root).is_empty(), "{:?}", queue(root));
    engine.close(None).unwrap();
}

/// No drain before the sources are durable, and none if they could not be made so.
#[test]
fn a_capture_whose_full_sync_failed_hands_over_no_drain() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = open(drain_host(root));
    let handed = Arc::new(AtomicUsize::new(0));
    let seen = handed.clone();
    let _hook = EmbedHook::on("unsynced", move |by, _| {
        seen.fetch_add(usize::from(by == Handed::Drain), SeqCst);
    });
    crate::store::durability_probe::fail_full_syncs(root, 1);
    let turn = || about(root, "agent", "owner-a", "unsynced");
    sync::sync_failed(&capture(&engine, turn()));
    drained(root);
    assert_eq!(handed.load(SeqCst), 0);
    assert!(!pending(root).is_empty());
    // Made up for at the next delivery; the entries wait for the owner's next drain.
    assert_eq!(capture(&engine, turn())["reason"], "duplicate-turn");
    assert_eq!(
        capture(&engine, about(root, "agent", "owner-a", "next"))["stored"],
        2
    );
    drained(root);
    assert!(handed.load(SeqCst) > 0);
    assert!(pending(root).is_empty(), "{:?}", queue(root));
    engine.close(None).unwrap();
}

/// After the answer the caller may go: its cancellation does not reach the drain.
#[test]
fn a_callers_cancellation_after_the_answer_does_not_stop_the_drain() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = open(drain_host(root));
    drain_lane::gate(&base(root), Some(false));
    let mut turn = about(root, "agent", "owner-a", "gone-caller");
    let caller = Cancel::never();
    turn.cancel = caller.clone();
    assert_eq!(capture(&engine, turn)["stored"], 2);
    caller.cancel();
    drain_lane::gate(&base(root), None);
    drained(root);
    assert!(pending(root).is_empty(), "{:?}", queue(root));
    engine.close(None).unwrap();
}

/// Closing without any budget left stops the drain that runs; its entries stay pending.
#[test]
fn closing_without_a_budget_stops_the_running_drain() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = open(drain_host(root));
    let (running, over) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let (seen, heard) = (running.clone(), over.clone());
    let _hook = EmbedHook::on("closing", move |by, cancel| {
        if by == Handed::Drain {
            seen.store(true, SeqCst);
            let end = Instant::now() + Duration::from_secs(45);
            while !cancel.is_cancelled() && Instant::now() < end {
                thread::sleep(Duration::from_millis(1));
            }
            heard.store(cancel.is_cancelled(), SeqCst);
        }
    });
    assert_eq!(
        capture(&engine, about(root, "agent", "owner-a", "closing"))["stored"],
        2
    );
    while !running.load(SeqCst) {
        thread::sleep(Duration::from_millis(1));
    }
    let started = Instant::now();
    let _ = engine.capture.close(Some(Duration::ZERO));
    drained(root);
    assert!(over.load(SeqCst));
    drop(engine);
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "{:?}",
        started.elapsed()
    );
    assert!(!pending(root).is_empty());
}

#[test]
fn a_recall_right_after_the_answer_waits_for_the_drain_and_reads_after_it() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let engine = ProcessEngine::new(drain_host(root), Some(Seam::FlatEmbedder)).unwrap();
    recovery_settled(&engine);
    drain_lane::set_patience(&base(root), Duration::from_secs(60));
    drain_lane::gate(&base(root), Some(false));
    let result = capture(&engine, user_turn(root, "owner-a", "run-1"));
    assert_eq!(result["stored"], 2, "{result}");
    // Answered before the drain: the turn's queue entries are durable and still pending.
    let queued = pending(root);
    assert!(!queued.is_empty());
    let release = base(root);
    let releaser = thread::spawn(move || {
        // Late enough for the recall to be waiting by then, also on a slow machine.
        thread::sleep(Duration::from_secs(3));
        drain_lane::gate(&release, None);
    });
    let recalled = methods::dispatch(
        &engine,
        "engine.recall",
        &recall_params(root, None),
        &Cancel::never(),
    )
    .unwrap();
    releaser.join().unwrap();
    // The recall read after the drain: nothing it waited for is pending any more.
    assert!(pending(root).is_empty(), "{:?}", queue(root));
    assert!(find(root, "vector-index.json").is_some());
    let waited = drain_phase(&recalled, "completed").unwrap_or_else(|| panic!("{recalled}"));
    assert!(waited["ms"].as_f64().unwrap() >= 50.0, "{recalled}");
    assert!(drain_phase(&recalled, "errors").is_none(), "{recalled}");
    assert_eq!(recalled["degraded"], Value::Null, "{recalled}");
    // Nothing pending: the next recall does not wait and notes nothing.
    let again = methods::dispatch(
        &engine,
        "engine.recall",
        &recall_params(root, None),
        &Cancel::never(),
    )
    .unwrap();
    assert!(drain_phase(&again, "completed").is_none(), "{again}");
    engine.close(None).unwrap();
}

/// The rule itself, without a clock: a quarter of the soft budget, never more than 100 ms.
#[test]
fn the_patience_for_a_drain_is_a_quarter_of_the_soft_budget_and_at_most_100_ms() {
    use crate::{recall::budget::RecallBudget, rpc::engine::engine_recall::drain_patience};
    for (soft_ms, micros) in [
        (0.0, 0),
        (40.0, 10_000),
        (200.0, 50_000),
        (399.0, 99_750),
        (400.0, 100_000),
        (401.0, 100_000),
        (1e12, 100_000),
        (f64::MAX, 100_000),
    ] {
        assert_eq!(
            drain_patience(soft_ms),
            Duration::from_micros(micros),
            "{soft_ms}"
        );
    }
    let unasked = RecallBudget::resolve(&json!({}), &json!({}));
    assert_eq!(
        drain_patience(unasked.soft_ms),
        Duration::from_millis(100),
        "without a budget"
    );
}

#[test]
fn a_drain_past_the_recalls_patience_is_noted_and_the_recall_goes_on() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let engine = ProcessEngine::new(drain_host(root), Some(Seam::FlatEmbedder)).unwrap();
    recovery_settled(&engine);
    drain_lane::gate(&base(root), Some(false));
    let result = capture(&engine, user_turn(root, "owner-a", "run-1"));
    assert_eq!(result["stored"], 2, "{result}");
    let started = Instant::now();
    let recalled = methods::dispatch(
        &engine,
        "engine.recall",
        &recall_params(root, Some(json!({"softMs":60_000,"hardMs":120_000}))),
        &Cancel::never(),
    );
    let elapsed = started.elapsed();
    drain_lane::gate(&base(root), None);
    // No error: the wait ends and is noted in the timing, and the recall goes on.
    let recalled = recalled.unwrap();
    let patience = engine_recall::drain_patience(60_000.0);
    assert!(elapsed >= patience, "{elapsed:?}");
    assert!(elapsed < Duration::from_secs(30), "{elapsed:?}");
    assert_eq!(recalled["degraded"], Value::Null, "{recalled}");
    assert!(drain_phase(&recalled, "errors").is_some(), "{recalled}");
    let waited = drain_phase(&recalled, "completed").unwrap_or_else(|| panic!("{recalled}"));
    // Half the patience as the floor: its end is set a moment before the wait is timed. A
    // quarter of this budget would be 15 s, so the upper bound also shows the 100 ms limit.
    let least = patience.as_secs_f64() * 1000.0;
    let ms = waited["ms"].as_f64().unwrap();
    assert!(ms >= least / 2.0 && ms < least + 5_000.0, "{recalled}");
    drained(root);
    assert!(pending(root).is_empty());
    engine.close(None).unwrap();
}

#[test]
fn two_captures_drain_in_their_order_and_each_entry_once() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let engine = ProcessEngine::new(drain_host(root), Some(Seam::FlatEmbedder)).unwrap();
    recovery_settled(&engine);
    drain_lane::gate(&base(root), Some(false));
    let first = capture(&engine, user_turn(root, "owner-a", "run-a"));
    assert_eq!(first["stored"], 2, "{first}");
    let of_first = pending(root);
    let mut second = user_turn_value(root, "owner-a", "run-b");
    second["messages"] = json!([
        {"role":"user","content":"Please remember that the archive test project ships every Friday."},
        {"role":"assistant","content":"I noted the Friday shipping day."}
    ]);
    let second = capture(&engine, serde_json::from_value(second).unwrap());
    assert_eq!(second["stored"], 2, "{second}");
    let of_second: Vec<_> = pending(root)
        .into_iter()
        .filter(|id| !of_first.contains(id))
        .collect();
    assert!(!of_first.is_empty() && !of_second.is_empty());
    drain_lane::gate(&base(root), None);
    drained(root);
    assert!(pending(root).is_empty(), "{:?}", queue(root));
    let done = done_rows(root);
    for id in of_first.iter().chain(&of_second) {
        assert_eq!(done.get(id).map(|(count, _)| *count), Some(1), "{id}");
    }
    let last_first = of_first.iter().map(|id| done[id].1).max().unwrap();
    let first_second = of_second.iter().map(|id| done[id].1).min().unwrap();
    assert!(last_first < first_second, "{:?}", queue(root));
    engine.close(None).unwrap();
}

/// The child: capture, hear the answer, then die as the drain starts (no destructors).
#[test]
fn drain_abort_child() {
    let Some(root) = std::env::var_os("PLUR1BUS_RX_DRAIN_ABORT_ROOT") else {
        return;
    };
    let root = PathBuf::from(root);
    let engine = ProcessEngine::new(drain_host(&root), Some(Seam::FlatEmbedder)).unwrap();
    recovery_settled(&engine);
    drain_lane::gate(&base(&root), Some(false));
    let result = capture(&engine, user_turn(&root, "owner-a", "run-lost"));
    assert_eq!(result["stored"], 2, "{result}");
    fs::write(root.join("answered"), b"").unwrap();
    drain_lane::gate(&base(&root), Some(true));
    thread::sleep(Duration::from_secs(30));
    fs::write(root.join("survived"), b"").unwrap();
}

#[test]
fn a_drain_lost_after_the_answer_is_caught_up_exactly_once() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "rpc::engine::capture_tests::drain::drain_abort_child",
            "--nocapture",
        ])
        .env("PLUR1BUS_RX_DRAIN_ABORT_ROOT", root)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(!status.success());
    assert!(root.join("answered").exists());
    assert!(!root.join("survived").exists());
    // The answered capture is durable; only its drain is missing.
    let lost = pending(root);
    assert!(!lost.is_empty());
    assert_eq!(rows(root, "agent").len(), 2);
    let engine = ProcessEngine::new(drain_host(root), Some(Seam::FlatEmbedder)).unwrap();
    engine.open(&"agent".parse().unwrap()).unwrap();
    recovery_settled(&engine);
    // The owner's next capture drains what the lost drain left, together with its own.
    let mut next = user_turn_value(root, "owner-a", "run-next");
    next["messages"] = json!([
        {"role":"user","content":"Please remember that the archive test project ships every Friday."},
        {"role":"assistant","content":"I noted the Friday shipping day."}
    ]);
    let result = capture(&engine, serde_json::from_value(next).unwrap());
    assert_eq!(result["stored"], 2, "{result}");
    drained(root);
    assert!(pending(root).is_empty(), "{:?}", queue(root));
    let done = done_rows(root);
    for id in &lost {
        assert_eq!(done.get(id).map(|(count, _)| *count), Some(1), "{id}");
    }
    // A later drain finds nothing left to embed: still exactly once.
    let mut later = user_turn_value(root, "owner-a", "run-later");
    later["messages"] = json!([
        {"role":"user","content":"Please remember that the archive test project uses a blue folder."},
        {"role":"assistant","content":"I noted the blue folder."}
    ]);
    capture(&engine, serde_json::from_value(later).unwrap());
    drained(root);
    let again = done_rows(root);
    for id in &lost {
        assert_eq!(again[id].0, 1, "{id}");
    }
    // The lost capture's own turn stays exactly once (no replay of an answered capture).
    assert_eq!(rows(root, "agent").len(), 6);
    engine.close(None).unwrap();
}

/// Delete every card of this turn, as its owner would.
fn forget_cards(engine: &ProcessEngine, root: &Path, turn: &TurnRecord) -> Vec<MemoryRow> {
    let caller = serde_json::to_value(turn).unwrap();
    let cards: Vec<_> = rows(root, "agent")
        .into_iter()
        .filter(|card| turn.messages.iter().any(|said| said.content == card.text))
        .collect();
    assert_eq!(cards.len(), turn.messages.len());
    for card in &cards {
        let request = json!({"id":card.id,"p":caller["principal"],"a":caller["agent"]});
        methods::dispatch(engine, "engine.memory.forget", &request, &Cancel::never()).unwrap();
    }
    cards
}

/// The IDs of the turn rows with one of these texts, and the IDs that have a vector.
fn turns_and_vectors(root: &Path, texts: &[MemoryRow]) -> (Vec<String>, Vec<String>) {
    let turns = fs::read_to_string(find(root, "turn-journal.jsonl").unwrap())
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| texts.iter().any(|card| row["content"] == card.text))
        .map(|row| row["id"].as_str().unwrap().to_owned())
        .collect();
    let index: Value =
        serde_json::from_slice(&fs::read(find(root, "vector-index.json").unwrap()).unwrap())
            .unwrap();
    let vectors = index["entries"].as_object().unwrap().keys().cloned();
    (turns, vectors.collect())
}

/// `engine.memory.forget` deletes a card and leaves the Neo journals alone. The drain asks its
/// record: before the drain starts, and while the text is with the provider.
#[test]
fn a_deleted_card_gets_no_neo_vector() {
    for during in [false, true] {
        let scratch = scratch();
        let root = scratch.path();
        let engine = open(drain_host(root));
        let subject = format!("deleted-{during}");
        let turn = about(root, "agent", "owner-a", &subject);
        let (handed, go) = (
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicBool::new(!during)),
        );
        let (seen, gate) = (handed.clone(), go.clone());
        // The user's whole message, not what Neo may have derived from it.
        let _hook = EmbedHook::on(&turn.messages[0].content.clone(), move |by, cancel| {
            if by == Handed::Drain {
                seen.fetch_add(1, SeqCst);
                while !gate.load(SeqCst) && !cancel.is_cancelled() {
                    thread::sleep(Duration::from_millis(1));
                }
            }
        });
        drain_lane::gate(&base(root), Some(false));
        assert_eq!(capture(&engine, turn.clone())["stored"], 2);
        if during {
            drain_lane::gate(&base(root), None);
            let end = Instant::now() + Duration::from_secs(20);
            while handed.load(SeqCst) == 0 {
                assert!(Instant::now() < end, "no drain runs");
                thread::sleep(Duration::from_millis(1));
            }
        }
        let cards = forget_cards(&engine, root, &turn);
        drain_lane::gate(&base(root), None);
        go.store(true, SeqCst);
        drained(root);
        let after = about(root, "agent", "owner-a", "kept");
        assert_eq!(capture(&engine, after)["stored"], 2);
        drained(root);
        assert_eq!(handed.load(SeqCst), usize::from(during));
        assert!(pending(root).is_empty(), "{:?}", queue(root));
        let (turns, vectors) = turns_and_vectors(root, &cards);
        assert_eq!(turns.len(), 2);
        assert!(!vectors.is_empty());
        assert!(!turns.iter().any(|id| vectors.contains(id)), "{vectors:?}");
        engine.close(None).unwrap();
    }
}

/// A record of deletions that cannot be read lets no text out.
#[test]
fn an_unreadable_record_of_deletions_stops_the_drain() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = open(drain_host(root));
    let handed = Arc::new(AtomicUsize::new(0));
    let seen = handed.clone();
    let _hook = EmbedHook::on("unread-record", move |by, _| {
        seen.fetch_add(usize::from(by == Handed::Drain), SeqCst);
    });
    drain_lane::gate(&base(root), Some(false));
    let turn = about(root, "agent", "owner-a", "unread-record");
    assert_eq!(capture(&engine, turn)["stored"], 2);
    let registry = crate::store::tombstone::TombstoneRegistry::new(&base(root), "agent").unwrap();
    let record = registry.path();
    fs::create_dir_all(record.parent().unwrap()).unwrap();
    fs::write(record, "{}\n").unwrap();
    drain_lane::gate(&base(root), None);
    drained(root);
    assert_eq!(handed.load(SeqCst), 0);
    assert!(!pending(root).is_empty());
    fs::remove_file(record).unwrap();
    let next = capture(&engine, about(root, "agent", "owner-a", "read-again"));
    assert_eq!(next["stored"], 2);
    drained(root);
    assert!(pending(root).is_empty(), "{:?}", queue(root));
    engine.close(None).unwrap();
}

/// The provider does not come back to a drain. The next capture of the same person stores
/// its turn with everything Neo keeps of it and answers, long before the time for which it
/// would wait for the workspace.
#[test]
fn a_capture_beside_a_hanging_drain_does_not_wait_for_it() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = open(drain_host(root));
    let (go, hangs) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let (gate, seen) = (go.clone(), hangs.clone());
    let _hook = EmbedHook::on("hanging-provider", move |by, cancel| {
        while by == Handed::Drain && !gate.load(SeqCst) && !cancel.is_cancelled() {
            seen.store(true, SeqCst);
            thread::sleep(Duration::from_millis(1));
        }
    });
    let first = capture(&engine, about(root, "agent", "owner-a", "hanging-provider"));
    assert_eq!(first["stored"], 2);
    let end = Instant::now() + Duration::from_secs(20);
    while !hangs.load(SeqCst) {
        assert!(Instant::now() < end, "no drain runs");
        thread::sleep(Duration::from_millis(1));
    }
    let of_first = pending(root).len();
    let started = Instant::now();
    let second = capture(&engine, about(root, "agent", "owner-a", "next-turn"));
    let waited = started.elapsed();
    assert_eq!(second["stored"], 2, "{second}");
    // The Neo budget, for which it waited before, is twenty seconds.
    assert!(waited < Duration::from_secs(10), "{waited:?}");
    assert_eq!(pending_admissions(root), 0);
    assert!(pending(root).len() > of_first);
    let journal = find(root, "turn-journal.jsonl").unwrap();
    assert!(fs::read_to_string(journal).unwrap().contains("next-turn"));
    go.store(true, SeqCst);
    drained(root);
    assert!(pending(root).is_empty(), "{:?}", queue(root));
    assert!(done_rows(root).values().all(|(count, _)| *count == 1));
    engine.close(None).unwrap();
}

/// A card is deleted while its turn's text is with the provider, and the same text is captured
/// again before the provider is back. Neither turn gets a vector, no card comes back, and the
/// first entry hears nothing of the drain that had handed it out.
#[test]
fn a_text_deleted_and_captured_again_beside_a_drain_stays_deleted() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = open(drain_host(root));
    let turn = about(root, "agent", "owner-a", "deleted-and-said-again");
    let (handed, go) = (
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicBool::new(false)),
    );
    let (seen, gate) = (handed.clone(), go.clone());
    let _hook = EmbedHook::on(&turn.messages[0].content.clone(), move |by, cancel| {
        if by == Handed::Drain {
            seen.fetch_add(1, SeqCst);
            while !gate.load(SeqCst) && !cancel.is_cancelled() {
                thread::sleep(Duration::from_millis(1));
            }
        }
    });
    assert_eq!(capture(&engine, turn.clone())["stored"], 2);
    let end = Instant::now() + Duration::from_secs(20);
    while handed.load(SeqCst) == 0 {
        assert!(Instant::now() < end, "no drain runs");
        thread::sleep(Duration::from_millis(1));
    }
    let cards = forget_cards(&engine, root, &turn);
    let mut again = serde_json::to_value(&turn).unwrap();
    again["runId"] = json!("run-again");
    again["sessionKey"] = json!("agent:agent:again");
    let again = capture(&engine, serde_json::from_value(again).unwrap());
    assert_eq!(again["stored"], 0, "{again}");
    go.store(true, SeqCst);
    drained(root);
    let after = about(root, "agent", "owner-a", "kept-beside");
    assert_eq!(capture(&engine, after)["stored"], 2);
    drained(root);
    assert_eq!(handed.load(SeqCst), 1);
    assert!(pending(root).is_empty(), "{:?}", queue(root));
    let (turns, vectors) = turns_and_vectors(root, &cards);
    assert!(turns.len() > 2, "{turns:?}");
    assert!(!vectors.is_empty());
    assert!(!turns.iter().any(|id| vectors.contains(id)), "{vectors:?}");
    for card in rows(root, "agent") {
        let gone = cards.iter().any(|gone| gone.text == card.text);
        assert!(!gone || card.status == "deleted", "{card:?}");
    }
    engine.close(None).unwrap();
}

/// The child: its provider never comes back, and the process dies in that call.
#[test]
fn embedding_abort_child() {
    let Some(root) = std::env::var_os("PLUR1BUS_RX_EMBEDDING_ABORT_ROOT") else {
        return;
    };
    let root = PathBuf::from(root);
    let engine = open(drain_host(&root));
    let _hook = EmbedHook::on("abort-in-drain", |by, _| {
        if by == Handed::Drain {
            std::process::abort();
        }
    });
    capture(&engine, about(&root, "agent", "owner-a", "abort-in-drain"));
    thread::sleep(Duration::from_secs(30));
    fs::write(root.join("survived"), b"").unwrap();
}

/// A process dies with the drain's lease in its hands. The next one gets it at once.
#[test]
fn a_drain_lease_ends_with_its_process() {
    let scratch = scratch();
    let root = scratch.path();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "rpc::engine::capture_tests::drain::embedding_abort_child",
            "--nocapture",
        ])
        .env("PLUR1BUS_RX_EMBEDDING_ABORT_ROOT", root)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(!status.success());
    assert!(!root.join("survived").exists());
    let lost = pending(root);
    assert!(!lost.is_empty());
    let engine = open(drain_host(root));
    let next = capture(&engine, about(root, "agent", "owner-a", "after-abort"));
    assert_eq!(next["stored"], 2, "{next}");
    drained(root);
    assert!(pending(root).is_empty(), "{:?}", queue(root));
    let done = done_rows(root);
    for id in &lost {
        assert_eq!(done.get(id).map(|(count, _)| *count), Some(1), "{id}");
    }
    engine.close(None).unwrap();
}

/// The drain job behind another drain: it waits a moment for it and works then, and says so
/// when the other one does not end. A run that did nothing must not read `completed`.
#[test]
fn a_drain_job_waits_for_another_drain_or_says_that_it_was_left_out() {
    use crate::{
        context::RouteVocabulary,
        contract::{JobName, JobOutcome},
        jobs::authority::JobAuthority,
        store::{directory::TrustedDirectory, kernel_lease},
    };
    let scratch = scratch();
    let root = scratch.path();
    let host = drain_host(root);
    let mut config = serde_json::to_value(host.config()).unwrap();
    config["neo"]["agentEndBudgetMs"] = json!(1000);
    host.set_config(serde_json::from_value(config).unwrap());
    let engine = open(host.clone());
    // The capture's own drain stays behind the gate.
    drain_lane::gate(&base(root), Some(false));
    let turn = about(root, "agent", "owner-a", "job");
    capture(&engine, turn.clone());
    let open_entries = pending(root).len();
    assert!(open_entries > 0);
    let queue_file = find(root, "embedding-queue.jsonl").unwrap();
    let leases = queue_file.with_file_name(".native-capture-leases");
    let leases = TrustedDirectory::open(&leases).unwrap();
    let run = || {
        let authority = JobAuthority::from_host(
            host.as_ref(),
            JobName::EmbeddingDrain,
            &turn.agent_id,
            turn.principal.clone(),
            serde_json::from_value(json!({"origin":"cron","background":true})).unwrap(),
            RouteVocabulary::shared(),
        )
        .unwrap();
        let options = serde_json::from_value(json!({"trigger":"cron"})).unwrap();
        engine
            .run_authorized_job(authority, options, &Cancel::never())
            .unwrap()
    };
    let other = kernel_lease::try_acquire(&leases, "embedding-drain")
        .unwrap()
        .unwrap();
    let left_out = run();
    assert_eq!(left_out.outcome, JobOutcome::Skipped);
    assert_eq!(left_out.reason.as_deref(), Some("already_running"));
    assert_eq!(pending(root).len(), open_entries);
    let ends = thread::spawn(move || {
        thread::sleep(Duration::from_millis(300));
        drop(other);
    });
    let done = run();
    ends.join().unwrap();
    assert_eq!((done.outcome, done.reason), (JobOutcome::Completed, None));
    assert!(pending(root).is_empty());
    drain_lane::gate(&base(root), None);
    engine.close(None).unwrap();
}

/// Warm-up and the recall comparison read the same vectors as a recall and wait for the
/// capture's drain as well.
#[test]
fn warm_up_and_comparison_wait_for_the_drain_too() {
    for reader in ["warm-up", "comparison"] {
        let scratch = scratch();
        let root = scratch.path();
        let engine = open(drain_host(root));
        drain_lane::set_patience(&base(root), Duration::from_secs(60));
        drain_lane::gate(&base(root), Some(false));
        let turn = about(root, "agent", "owner-a", reader);
        assert_eq!(capture(&engine, turn)["stored"], 2, "{reader}");
        assert!(!pending(root).is_empty(), "{reader}");
        let release = base(root);
        let releaser = thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            drain_lane::gate(&release, None);
        });
        let budget = json!({"softMs":30_000,"hardMs":60_000});
        let mut params = recall_params(root, Some(budget));
        if reader == "warm-up" {
            params["query"]["warmOnly"] = json!(true);
            let recalled = recall(&engine, &params);
            assert!(drain_phase(&recalled, "completed").is_some(), "{recalled}");
        } else {
            let query = serde_json::from_value(params["query"].clone()).unwrap();
            let options = serde_json::from_value(params["options"].clone()).unwrap();
            engine
                .compare_recall(&query, &options, &Cancel::never())
                .unwrap();
        }
        // Read after the drain: nothing of it is pending any more.
        let left = pending(root);
        releaser.join().unwrap();
        assert!(left.is_empty(), "{reader}: {left:?}");
        engine.close(None).unwrap();
    }
}

/// The card of a message with a media marker does not hold the marker, its Neo turn does. The
/// drain knows the deleted text all the same.
#[test]
fn a_deleted_card_with_a_media_marker_gets_no_neo_vector() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = open(drain_host(root));
    let mut turn = about(root, "agent", "owner-a", "marked");
    let said = "The marked reply says the lighthouse is painted red.";
    turn.messages[1].content = format!("<!-- media-output-id: 0a1b2c3d-4e5f -->\n{said}");
    let handed = Arc::new(AtomicUsize::new(0));
    let seen = handed.clone();
    let _hook = EmbedHook::on(said, move |by, _| {
        seen.fetch_add(usize::from(by == Handed::Drain), SeqCst);
    });
    drain_lane::gate(&base(root), Some(false));
    assert_eq!(capture(&engine, turn.clone())["stored"], 2);
    let caller = serde_json::to_value(&turn).unwrap();
    let card = rows(root, "agent")
        .into_iter()
        .find(|card| card.text == said)
        .unwrap();
    let request = json!({"id":card.id,"p":caller["principal"],"a":caller["agent"]});
    methods::dispatch(&engine, "engine.memory.forget", &request, &Cancel::never()).unwrap();
    drain_lane::gate(&base(root), None);
    drained(root);
    assert_eq!(handed.load(SeqCst), 0);
    assert!(pending(root).is_empty(), "{:?}", queue(root));
    engine.close(None).unwrap();
}
