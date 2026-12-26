//! A prepared Neo plan that could not be finished stops nobody: the next turn finishes it, and
//! no turn's record goes before Neo has the turn.
#![allow(clippy::unwrap_used, clippy::panic, reason = "fixture assertions")]
use super::*;
use crate::{
    capture::drain_lane, contract::HostServices, rpc::engine::engine_capture::ProcessCapture,
    store::durability_probe::Probe,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Instant,
};

fn drain_host(root: &Path) -> Arc<FakeHost> {
    let host = neo_host(root);
    let mut config = serde_json::to_value(host.config()).unwrap();
    config["neo"]["embeddingDrain"] = json!({"enabled":true,"impact":"all"});
    host.set_config(serde_json::from_value(config).unwrap());
    host
}

fn open(host: Arc<FakeHost>) -> ProcessEngine {
    let engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
    recovery_settled(&engine);
    engine
}

fn text(n: usize) -> String {
    format!("Please remember that shelf {n} holds {n} boxes.")
}

fn turn(root: &Path, owner: &str, n: usize) -> TurnRecord {
    let mut value = user_turn_value(root, owner, &format!("run-{n}"));
    value["messages"] = json!([{"role":"user","content":text(n)}]);
    serde_json::from_value(value).unwrap()
}

/// The workspace directory under the Neo root.
fn partition(root: &Path) -> PathBuf {
    fn find(root: &Path) -> Option<PathBuf> {
        for entry in fs::read_dir(root).ok()?.flatten() {
            let path = entry.path();
            if path.join("turn-journal.jsonl").exists() {
                return Some(path);
            }
            if let Some(found) = path.is_dir().then(|| find(&path)).flatten() {
                return Some(found);
            }
        }
        None
    }
    find(root).unwrap()
}

fn json_lines(path: &Path) -> Vec<Value> {
    let text = fs::read_to_string(path).unwrap_or_default();
    text.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// How many messages of the journal are the one of each of these turns. A message whose vector
/// is there has a second line with the same ID.
fn journaled(root: &Path, turns: usize) -> Vec<usize> {
    let rows = json_lines(&partition(root).join("turn-journal.jsonl"));
    (0..turns)
        .map(|n| {
            let ids: BTreeSet<_> = rows
                .iter()
                .filter(|row| row["content"] == json!(text(n)))
                .map(|row| row["id"].as_str().unwrap())
                .collect();
            ids.len()
        })
        .collect()
}

/// Every message once, no record and no plan left. A drain that ran beside this has written the
/// queue before it closes its plan.
#[track_caller]
fn complete(root: &Path, turns: usize) {
    eventually("a plan stays open", || stuck(root) == 0);
    assert_eq!(journaled(root, turns), vec![1; turns]);
    assert_eq!(rows(root, "agent").len(), turns);
    assert_eq!(admission_files(root), Vec::<PathBuf>::new());
    assert_eq!(stuck(root), 0);
}

/// The queue entries still pending.
fn waiting(root: &Path) -> usize {
    let mut latest = BTreeMap::new();
    for row in json_lines(&partition(root).join("embedding-queue.jsonl")) {
        latest.insert(row["id"].to_string(), row["status"] == "pending");
    }
    latest.values().filter(|pending| **pending).count()
}

fn eventually(what: &str, holds: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !holds() {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The embedding plans that are not finished.
fn stuck(root: &Path) -> usize {
    fs::read_dir(partition(root))
        .unwrap()
        .flatten()
        .filter(|entry| {
            let name = entry.file_name().into_string().unwrap();
            name.starts_with("native-embedding-pending-") && name.ends_with(".json") && {
                let plan: Value = serde_json::from_slice(&fs::read(entry.path()).unwrap()).unwrap();
                !plan["plan"].is_null()
            }
        })
        .count()
}

fn drained(root: &Path) {
    for owner in ["owner-a", "owner-b"] {
        let person = crate::context::harness_user_principal(owner);
        let end = Instant::now() + Duration::from_secs(60);
        let waited = drain_lane::wait(&root.join("db"), "agent", &person, end);
        assert!(
            !matches!(waited, drain_lane::Waited::Expired(_)),
            "{waited:?}"
        );
    }
}

fn scratch() -> tempfile::TempDir {
    tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap()
}

/// A turn whose drain loses its host right after it wrote `file`, as when a Core is killed or
/// only its connection ends. The engine lives on.
fn host_gone_after(
    root: &Path,
    host: &Arc<FakeHost>,
    engine: &ProcessEngine,
    turn: TurnRecord,
    file: &str,
) {
    drain_lane::gate(&root.join("db"), Some(false));
    let first = capture(engine, turn);
    assert_eq!(first["stored"], 1, "{first}");
    let probe = Probe::start(&partition(root).join(file));
    let gone = host.clone();
    probe.after_sync("ordered-file", move || gone.set_away(true));
    drain_lane::gate(&root.join("db"), None);
    drained(root);
}

#[test]
fn a_plan_its_host_left_behind_costs_no_turn_of_the_person() {
    let scratch = scratch();
    let root = scratch.path();
    let host = drain_host(root);
    let engine = open(host.clone());
    let first = turn(root, "owner-a", 0);
    host_gone_after(root, &host, &engine, first, "vectors.0.f32");
    assert_eq!(stuck(root), 1, "the drain was not cut off");
    host.set_away(false);
    for n in 1..9 {
        let result = capture(&engine, turn(root, "owner-a", n));
        assert_eq!(result["stored"], 1, "{n}: {result}");
        assert_eq!(journaled(root, n + 1), vec![1; n + 1]);
    }
    drained(root);
    complete(root, 9);
    assert_eq!(waiting(root), 0);
    engine.close(None).unwrap();
}

/// The journal does not wait for a plan at all, also when nobody can finish it now.
#[test]
fn an_open_plan_does_not_hold_up_the_journal() {
    let scratch = scratch();
    let root = scratch.path();
    let host = drain_host(root);
    let engine = open(host.clone());
    let first = turn(root, "owner-a", 0);
    host_gone_after(root, &host, &engine, first, "vectors.0.f32");
    // Neither the lane nor the recovery works here.
    engine.close(None).unwrap();
    host.set_away(false);
    let mut config = serde_json::to_value(host.config()).unwrap();
    config["neo"]["embeddingDrain"]["enabled"] = json!(false);
    host.set_config(serde_json::from_value(config).unwrap());
    let turn = turn(root, "owner-a", 1);
    let context =
        crate::context::RequestContext::build(&turn.principal, &turn.agent, host.as_ref()).unwrap();
    let neo = partition(root).ancestors().nth(2).unwrap().to_path_buf();
    let policy = Arc::new(crate::capture::shared_scope::WorkspaceCapturePolicy::new(
        root.join("db"),
    ));
    let journal =
        crate::neo::capture_journal::CaptureJournal::open(&neo, host.clone(), policy).unwrap();
    journal.record(&turn, &context, &Cancel::never()).unwrap();
    assert_eq!(stuck(root), 1);
    assert_eq!(journaled(root, 2), vec![1, 1]);
}

/// Once every row is written the publication is finished without the host.
#[test]
fn a_publication_whose_rows_are_written_needs_no_host_any_more() {
    let scratch = scratch();
    let root = scratch.path();
    let host = drain_host(root);
    let engine = open(host.clone());
    let first = turn(root, "owner-a", 0);
    host_gone_after(root, &host, &engine, first, "embedding-queue.jsonl");
    assert!(host.workspace_dir(&"agent".parse().unwrap()).is_err());
    assert_eq!(stuck(root), 0);
    complete(root, 1);
    engine.close(None).unwrap();
}

/// Another person of the workspace shares the vector file with the plan.
#[test]
fn a_plan_its_host_left_behind_costs_nobody_else_their_vectors() {
    let scratch = scratch();
    let root = scratch.path();
    let host = drain_host(root);
    let engine = open(host.clone());
    // The recovery does not come back by itself here: the turn alone has to do.
    engine.close(None).unwrap();
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    engine.capture.hold_recovery();
    let first = turn(root, "owner-a", 0);
    host_gone_after(root, &host, &engine, first, "vectors.0.f32");
    assert_eq!(stuck(root), 1);
    host.set_away(false);
    let other = capture(&engine, turn(root, "owner-b", 1));
    assert_eq!(other["stored"], 1, "{other}");
    drained(root);
    complete(root, 2);
    assert_eq!(waiting(root), 0);
    engine.close(None).unwrap();
}

/// Nobody says anything any more: the recovery comes back when the host does.
#[test]
fn a_plan_is_finished_without_another_turn_once_the_host_is_back() {
    let scratch = scratch();
    let root = scratch.path();
    let host = drain_host(root);
    let engine = open(host.clone());
    let first = turn(root, "owner-a", 0);
    host_gone_after(root, &host, &engine, first, "vectors.0.f32");
    // Longer than the first waits: every one of them finds no host.
    std::thread::sleep(Duration::from_secs(4));
    assert_eq!(stuck(root), 1);
    host.set_away(false);
    eventually("the plan stays open", || stuck(root) == 0);
    eventually("the entries stay pending", || waiting(root) == 0);
    complete(root, 1);
    engine.close(None).unwrap();
}

/// The host goes in the middle of a capture and stays away over more starts of the engine than a
/// record has attempts. None of them was one.
#[test]
fn a_record_outlives_every_start_without_a_host() {
    let scratch = scratch();
    let root = scratch.path();
    let host = drain_host(root);
    let engine = open(host.clone());
    assert_eq!(capture(&engine, turn(root, "owner-a", 0))["stored"], 1);
    drained(root);
    {
        let probe = Probe::start(&partition(root).join("turn-journal.jsonl"));
        let gone = host.clone();
        probe.after_sync("ordered-file", move || gone.set_away(true));
        let cut_off = capture(&engine, turn(root, "owner-a", 1));
        assert_eq!(cut_off["stored"], 0, "{cut_off}");
    }
    assert_eq!(admission_files(root).len(), 1);
    engine.close(None).unwrap();
    for _ in 0..7 {
        let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
        ProcessCapture::open(&engine, &root.join("db")).unwrap();
        assert!(engine.capture.recovered_for_test(Duration::from_secs(180)));
        engine.close(None).unwrap();
        assert_eq!(admission_files(root).len(), 1);
    }
    host.set_away(false);
    let engine = open(host.clone());
    ProcessCapture::open(&engine, &root.join("db")).unwrap();
    eventually("the record stays", || admission_files(root).is_empty());
    drained(root);
    complete(root, 2);
    engine.close(None).unwrap();
}

/// The same without another start and without another turn.
#[test]
fn a_record_is_finished_without_another_turn_once_the_host_is_back() {
    let scratch = scratch();
    let root = scratch.path();
    let host = drain_host(root);
    let engine = open(host.clone());
    assert_eq!(capture(&engine, turn(root, "owner-a", 0))["stored"], 1);
    drained(root);
    {
        let probe = Probe::start(&partition(root).join("turn-journal.jsonl"));
        let gone = host.clone();
        probe.after_sync("ordered-file", move || gone.set_away(true));
        capture(&engine, turn(root, "owner-a", 1));
    }
    std::thread::sleep(Duration::from_secs(4));
    assert_eq!(admission_files(root).len(), 1);
    host.set_away(false);
    eventually("the record stays", || admission_files(root).is_empty());
    drained(root);
    complete(root, 2);
    engine.close(None).unwrap();
}

/// A plan that is given up after its vectors were begun leaves a vector file that says whose it
/// is. Without that no later drain could use it.
#[test]
fn a_plan_given_up_halfway_leaves_a_usable_vector_file() {
    let scratch = scratch();
    let root = scratch.path();
    let host = drain_host(root);
    let engine = open(host.clone());
    let first = turn(root, "owner-a", 0);
    host_gone_after(root, &host, &engine, first, "vectors.0.f32");
    assert_eq!(stuck(root), 1);
    assert!(!partition(root).join("native-vector-space.json").exists());
    engine.close(None).unwrap();
    host.set_away(false);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let days = now.unwrap() + Duration::from_secs(8 * 24 * 60 * 60);
    host.set_now_ms(i64::try_from(days.as_millis()).unwrap());
    let engine = open(host.clone());
    assert_eq!(capture(&engine, turn(root, "owner-a", 1))["stored"], 1);
    drained(root);
    complete(root, 2);
    assert_eq!(waiting(root), 0);
    engine.close(None).unwrap();
}

/// A start alone takes up what the last process left behind. Nobody has to say anything first,
/// and without such work nothing is composed.
#[test]
fn a_start_goes_on_with_what_was_left_behind() {
    let scratch = scratch();
    let root = scratch.path();
    let host = drain_host(root);
    let engine = open(host.clone());
    let first = turn(root, "owner-a", 0);
    host_gone_after(root, &host, &engine, first, "vectors.0.f32");
    assert_eq!(stuck(root), 1);
    engine.close(None).unwrap();
    host.set_away(false);
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    engine.resume_left_behind();
    assert!(engine.capture.recovered_for_test(Duration::from_secs(180)));
    complete(root, 1);
    engine.close(None).unwrap();
    let engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
    engine.resume_left_behind();
    assert!(!engine.capture.is_composed());
    engine.close(None).unwrap();
}

/// The process ends after an answer and before its drain. That leaves neither a plan nor a record,
/// and the person says nothing any more: the next start takes the entries up, also when its host
/// comes later.
#[test]
fn a_start_takes_up_entries_that_nobody_embedded() {
    let scratch = scratch();
    let root = scratch.path();
    let host = drain_host(root);
    entries_left(root, &host);
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    engine.resume_left_behind();
    assert!(engine.capture.is_composed());
    assert!(engine.capture.recovered_for_test(Duration::from_secs(180)));
    std::thread::sleep(Duration::from_secs(2));
    assert!(waiting(root) > 0);
    host.set_away(false);
    eventually("the entries stay pending", || waiting(root) == 0);
    complete(root, 1);
    engine.close(None).unwrap();
    let engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
    engine.resume_left_behind();
    assert!(!engine.capture.is_composed());
    engine.close(None).unwrap();
}

/// What was switched off meanwhile holds for them too: the embedding for all, or the capture in
/// this workspace.
#[test]
fn entries_of_an_earlier_process_need_what_every_drain_needs() {
    for off in ["drain", "workspace"] {
        let scratch = scratch();
        let root = scratch.path();
        let host = drain_host(root);
        entries_left(root, &host);
        let left = waiting(root);
        host.set_away(false);
        if off == "drain" {
            let mut config = serde_json::to_value(host.config()).unwrap();
            config["neo"]["embeddingDrain"]["enabled"] = json!(false);
            host.set_config(serde_json::from_value(config).unwrap());
        } else {
            revoke_for(root, &turn(root, "owner-a", 0));
        }
        let engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
        engine.resume_left_behind();
        assert_eq!(engine.capture.is_composed(), off == "workspace", "{off}");
        std::thread::sleep(Duration::from_secs(4));
        assert_eq!(waiting(root), left, "{off}");
        engine.close(None).unwrap();
    }
}

/// One turn is stored and answered. Its host is gone before the drain, and the process ends.
fn entries_left(root: &Path, host: &Arc<FakeHost>) {
    let engine = open(host.clone());
    drain_lane::gate(&root.join("db"), Some(false));
    assert_eq!(capture(&engine, turn(root, "owner-a", 0))["stored"], 1);
    host.set_away(true);
    drain_lane::gate(&root.join("db"), None);
    drained(root);
    engine.close(None).unwrap();
    assert!(waiting(root) > 0);
    assert_eq!(stuck(root), 0);
    assert_eq!(admission_files(root), Vec::<PathBuf>::new());
}

/// A turn whose host goes while Neo writes it, and the end of its process: one record waits.
fn record_left(root: &Path, host: &Arc<FakeHost>) {
    let engine = open(host.clone());
    assert_eq!(capture(&engine, turn(root, "owner-a", 0))["stored"], 1);
    drained(root);
    {
        let probe = Probe::start(&partition(root).join("turn-journal.jsonl"));
        let gone = host.clone();
        probe.after_sync("ordered-file", move || gone.set_away(true));
        capture(&engine, turn(root, "owner-a", 1));
    }
    engine.close(None).unwrap();
    assert_eq!(admission_files(root).len(), 1);
}
fn record(root: &Path) -> Value {
    let bytes = fs::read(&admission_files(root)[0]).unwrap();
    serde_json::from_slice::<Value>(&bytes).unwrap()["record"].clone()
}
fn count_attempts(root: &Path, attempts: u32, own: bool) {
    let mut record = record(root);
    record["recoveryAttempts"] = json!(attempts);
    if own {
        record["ownAttempts"] = json!(true);
    } else {
        record.as_object_mut().unwrap().remove("ownAttempts");
    }
    let text = json!({"record":record}).to_string();
    fs::write(&admission_files(root)[0], text).unwrap();
}

/// A record that has had attempts of its own waits for a host like every other one, and goes on
/// with it. Before, only a start or the person's next turn tried it again.
#[test]
fn a_record_with_earlier_attempts_goes_on_once_the_host_is_back() {
    let scratch = scratch();
    let root = scratch.path();
    let host = drain_host(root);
    record_left(root, &host);
    count_attempts(root, 3, true);
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    engine.resume_left_behind();
    assert!(engine.capture.recovered_for_test(Duration::from_secs(180)));
    std::thread::sleep(Duration::from_secs(4));
    assert_eq!(record(root)["recoveryAttempts"], 3);
    host.set_away(false);
    eventually("the record stays", || admission_files(root).is_empty());
    drained(root);
    eventually("the entries stay pending", || waiting(root) == 0);
    complete(root, 2);
    engine.close(None).unwrap();
}

/// Earlier versions counted waiting for another plan or the host. Such a record is not used up.
#[test]
fn attempts_that_an_earlier_version_counted_do_not_use_a_record_up() {
    let scratch = scratch();
    let root = scratch.path();
    let host = drain_host(root);
    record_left(root, &host);
    count_attempts(root, 5, false);
    host.set_away(false);
    let engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
    engine.resume_left_behind();
    assert!(engine.capture.recovered_for_test(Duration::from_secs(180)));
    eventually("the record stays", || admission_files(root).is_empty());
    drained(root);
    complete(root, 2);
    engine.close(None).unwrap();
}

/// The card is stored and the rest of the turn waits. Recovery finishes it, and what it finds in
/// the queue gets its vectors, also where the plan of an earlier version names no caller.
#[test]
fn a_turn_finished_after_its_card_gets_its_vectors() {
    use crate::capture::pipeline::PostPoint;
    let scratch = scratch();
    let root = scratch.path();
    let host = drain_host(root);
    let engine = open(host.clone());
    assert_eq!(capture(&engine, turn(root, "owner-a", 0))["stored"], 1);
    drained(root);
    let gone = host.clone();
    let once = AtomicBool::new(false);
    crate::capture::pipeline::at_post_points(root.join("state"), move |point, _| {
        if point == PostPoint::Acknowledged && !once.swap(true, Ordering::SeqCst) {
            gone.set_away(true);
        }
    });
    capture(&engine, turn(root, "owner-a", 1));
    drained(root);
    engine.close(None).unwrap();
    assert_eq!(record(root)["phase"], "post-store");
    assert!(waiting(root) > 0);
    for entry in fs::read_dir(partition(root)).unwrap().flatten() {
        if entry
            .file_name()
            .to_str()
            .unwrap()
            .starts_with("native-capture-pending-")
        {
            // As text: the order of the fields counts.
            let plan = fs::read_to_string(entry.path()).unwrap();
            let from = plan.find("\"caller\":").unwrap();
            let to = plan.find(",\"records\":").unwrap();
            let plan = format!("{}\"caller\":null{}", &plan[..from], &plan[to..]);
            fs::write(entry.path(), plan).unwrap();
        }
    }
    host.set_away(false);
    let engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
    engine.resume_left_behind();
    eventually("the record stays", || admission_files(root).is_empty());
    eventually("the entries stay pending", || waiting(root) == 0);
    complete(root, 2);
    engine.close(None).unwrap();
}

/// The host goes before anything is prepared: no plan is left, only entries that nobody embedded.
#[test]
fn a_drain_without_a_host_runs_again_once_it_is_back() {
    let scratch = scratch();
    let root = scratch.path();
    let host = drain_host(root);
    let engine = open(host.clone());
    drain_lane::gate(&root.join("db"), Some(false));
    assert_eq!(capture(&engine, turn(root, "owner-a", 0))["stored"], 1);
    host.set_away(true);
    drain_lane::gate(&root.join("db"), None);
    drained(root);
    std::thread::sleep(Duration::from_secs(2));
    assert!(waiting(root) > 0);
    assert_eq!(stuck(root), 0);
    host.set_away(false);
    eventually("the entries stay pending", || waiting(root) == 0);
    complete(root, 1);
    engine.close(None).unwrap();
}

/// Rows go out of the journals only when no plan is open. The cap that had to wait runs with the
/// next turn, and takes no message along that is not in the archive.
#[test]
fn the_cap_that_waited_for_a_plan_runs_once_it_is_finished() {
    const MOST: usize = 500;
    let scratch = scratch();
    let root = scratch.path();
    let host = drain_host(root);
    let mut config = serde_json::to_value(host.config()).unwrap();
    config["neo"]["maxRecords"] = json!(MOST);
    host.set_config(serde_json::from_value(config).unwrap());
    let engine = open(host.clone());
    let first = turn(root, "owner-a", 0);
    host_gone_after(root, &host, &engine, first, "vectors.0.f32");
    engine.close(None).unwrap();
    assert_eq!(stuck(root), 1);
    // More than the journal may hold, as turns that went on beside the plan leave it.
    let journal = partition(root).join("turn-journal.jsonl");
    let mut text = fs::read_to_string(&journal).unwrap();
    let row = json_lines(&journal).remove(0);
    for n in 0..MOST + 20 {
        let mut more = row.clone();
        more["id"] = json!(format!("turn_filler{n}"));
        more["content"] = json!(format!("filler {n}"));
        text.push_str(&format!("{more}\n"));
    }
    fs::write(&journal, text).unwrap();
    host.set_away(false);
    let engine = open(host.clone());
    for n in 1..3 {
        assert_eq!(capture(&engine, turn(root, "owner-a", n))["stored"], 1);
        drained(root);
    }
    assert_eq!(stuck(root), 0);
    assert_eq!(waiting(root), 0);
    engine.close(None).unwrap();
    let left = json_lines(&journal).len();
    assert!(left < MOST + 20, "{left} rows");
    let everywhere = fs::read_to_string(&journal).unwrap() + &archived(root);
    for content in (0..3)
        .map(self::text)
        .chain((0..MOST + 20).map(|n| format!("filler {n}\"")))
    {
        assert!(everywhere.contains(&content), "{content}");
    }
}

/// The rows that the cap has archived.
fn archived(root: &Path) -> String {
    use std::io::Read;
    let mut all = String::new();
    for entry in fs::read_dir(partition(root).join("archives"))
        .unwrap()
        .flatten()
    {
        flate2::read::MultiGzDecoder::new(fs::File::open(entry.path()).unwrap())
            .read_to_string(&mut all)
            .unwrap();
    }
    all
}

/// Somebody holds the workspace over more starts than a record has attempts.
#[test]
fn a_record_outlives_every_start_beside_a_writer_that_does_not_let_go() {
    use crate::store::{directory::TrustedDirectory, kernel_lease, lock::Lock};
    let scratch = scratch();
    let root = scratch.path();
    let host = drain_host(root);
    let mut config = serde_json::to_value(host.config()).unwrap();
    config["neo"]["agentEndBudgetMs"] = json!(1000);
    host.set_config(serde_json::from_value(config).unwrap());
    let engine = open(host.clone());
    assert_eq!(capture(&engine, turn(root, "owner-a", 0))["stored"], 1);
    drained(root);
    let leases = TrustedDirectory::open(&partition(root).join(".native-capture-leases")).unwrap();
    let kernel = kernel_lease::acquire(&leases, "workspace", &Cancel::never(), &mut || {}).unwrap();
    let neo = Lock::try_acquire_neo(
        &partition(root).join(".neo-write.lock"),
        Duration::from_secs(300),
    )
    .unwrap()
    .unwrap();
    assert_eq!(capture(&engine, turn(root, "owner-a", 1))["stored"], 1);
    engine.close(None).unwrap();
    for _ in 0..7 {
        assert_eq!(admission_files(root).len(), 1);
        let engine = open(host.clone());
        ProcessCapture::open(&engine, &root.join("db")).unwrap();
        recovery_settled(&engine);
        engine.close(None).unwrap();
    }
    drop((neo, kernel));
    let engine = open(host);
    ProcessCapture::open(&engine, &root.join("db")).unwrap();
    eventually("the record stays", || admission_files(root).is_empty());
    drained(root);
    complete(root, 2);
    engine.close(None).unwrap();
}

/// The Core is killed in the middle of a turn: its call ends, and with it the turn. What Neo has of
/// it by then gets its vectors all the same.
#[test]
fn a_turn_whose_caller_is_gone_still_gets_its_vectors() {
    let scratch = scratch();
    let root = scratch.path();
    let host = drain_host(root);
    let engine = open(host.clone());
    assert_eq!(capture(&engine, turn(root, "owner-a", 0))["stored"], 1);
    drained(root);
    {
        let given_up = turn(root, "owner-a", 1);
        let cancel = given_up.cancel.clone();
        crate::capture::pipeline::at_post_points(root.join("state"), move |_, _| cancel.cancel());
        capture(&engine, given_up);
    }
    assert_eq!(journaled(root, 2), vec![1, 1]);
    eventually("the entries stay pending", || waiting(root) == 0);
    engine.close(None).unwrap();
}

/// One drain at a time works on a workspace, and it may be another person's. One that finds it at
/// work leaves, and comes back.
#[test]
fn a_drain_that_found_another_one_at_work_comes_back() {
    use crate::store::{directory::TrustedDirectory, kernel_lease};
    let scratch = scratch();
    let root = scratch.path();
    let engine = open(drain_host(root));
    assert_eq!(capture(&engine, turn(root, "owner-a", 0))["stored"], 1);
    drained(root);
    let leases = TrustedDirectory::open(&partition(root).join(".native-capture-leases")).unwrap();
    let other =
        kernel_lease::acquire(&leases, "embedding-drain", &Cancel::never(), &mut || {}).unwrap();
    assert_eq!(capture(&engine, turn(root, "owner-a", 1))["stored"], 1);
    drained(root);
    assert!(waiting(root) > 0);
    drop(other);
    eventually("the entries stay pending", || waiting(root) == 0);
    complete(root, 2);
    engine.close(None).unwrap();
}

/// A host that stays away is asked after 1, 2, 4 ... seconds, and the log hears of it once.
#[test]
fn a_host_that_stays_away_makes_no_tight_loop_and_no_full_log() {
    let scratch = scratch();
    let root = scratch.path();
    let host = drain_host(root);
    let engine = open(host.clone());
    assert_eq!(capture(&engine, turn(root, "owner-a", 0))["stored"], 1);
    drained(root);
    {
        let probe = Probe::start(&partition(root).join("turn-journal.jsonl"));
        let gone = host.clone();
        probe.after_sync("ordered-file", move || gone.set_away(true));
        capture(&engine, turn(root, "owner-a", 1));
    }
    let pipeline = engine.capture.pipeline_for_test();
    let before = engine.capture.retries_for_test();
    std::thread::sleep(Duration::from_secs(16));
    // At 1, 3, 7 and 15 seconds; a slow machine comes back less often.
    let retries = engine.capture.retries_for_test() - before;
    assert!((2..=5).contains(&retries), "{retries} rounds in 16 seconds");
    let (met, told) = pipeline.told_for_test();
    assert!(met > told, "{met} {told}");
    // One line for each stage that ran into it.
    assert!((1..=2).contains(&told), "{told} lines");
    assert_eq!(admission_files(root).len(), 1);
    // The next time is another state, and is told again.
    host.set_away(false);
    capture(&engine, turn(root, "owner-a", 2));
    eventually("the record stays", || admission_files(root).is_empty());
    drained(root);
    complete(root, 3);
    drop(pipeline);
    engine.close(None).unwrap();
}
