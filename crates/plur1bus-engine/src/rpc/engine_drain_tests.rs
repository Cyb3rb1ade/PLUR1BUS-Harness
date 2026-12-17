//! RS1c (R-CAP-8 to R-CAP-10): a capture answers before its Neo embedding drain. Readers
//! wait for the drain within their budget, drains run in capture order, and a drain lost
//! to a crash after the answer is caught up exactly once.
#![allow(clippy::unwrap_used, clippy::panic, reason = "fixture assertions")]
use super::*;
use crate::capture::drain_lane::{self, Waited};
use std::{collections::HashMap, thread, time::Instant};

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
    let waited = drain_lane::wait(
        &base(root),
        "agent",
        Instant::now() + Duration::from_secs(60),
    );
    assert!(!matches!(waited, Waited::Expired(_)), "{waited:?}");
}

#[test]
fn a_recall_right_after_the_answer_waits_for_the_drain_and_reads_after_it() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let engine = ProcessEngine::new(drain_host(root), Some(Seam::FlatEmbedder)).unwrap();
    recovery_settled(&engine);
    drain_lane::gate(&base(root), Some(false));
    let result = capture(&engine, user_turn(root, "owner-a", "run-1"));
    assert_eq!(result["stored"], 2, "{result}");
    // Answered before the drain: the turn's queue entries are durable and still pending.
    let queued = pending(root);
    assert!(!queued.is_empty());
    let release = base(root);
    let releaser = thread::spawn(move || {
        thread::sleep(Duration::from_millis(100));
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

#[test]
fn a_drain_past_the_recall_budget_is_noted_and_the_recall_goes_on() {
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
        &recall_params(root, Some(json!({"softMs":40,"hardMs":10000}))),
        &Cancel::never(),
    );
    let elapsed = started.elapsed();
    drain_lane::gate(&base(root), None);
    // No error: the wait ends with the soft budget and is noted in the timing.
    let recalled = recalled.unwrap();
    assert!(elapsed < Duration::from_secs(5), "{elapsed:?}");
    assert!(drain_phase(&recalled, "errors").is_some(), "{recalled}");
    assert!(drain_phase(&recalled, "completed").is_some(), "{recalled}");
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
