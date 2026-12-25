//! RS1b: what an answer promises about durability and revocation, through the process.
#![allow(clippy::unwrap_used, reason = "fixture assertions")]
use super::*;
use crate::{
    embedding::seam::{EmbedHook, Handed},
    store::durability_probe::{fail_full_syncs, Probe},
};
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicUsize, Ordering::SeqCst},
};

fn scratch() -> tempfile::TempDir {
    tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap()
}

fn open(host: Arc<FakeHost>) -> ProcessEngine {
    let engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
    recovery_settled(&engine);
    engine
}

/// A failed sync is reported as the store failure it is: never `not_captured`, which would
/// let the caller drop its copy.
pub(super) fn sync_failed(answer: &Value) {
    let reason = answer["reason"].as_str().unwrap_or_default();
    assert!(reason.starts_with("Error textLen="), "{answer}");
    assert_eq!(answer["stored"], 0, "{answer}");
}

fn full(probe: &Probe) -> usize {
    probe.counts().get("full-file").copied().unwrap_or(0)
}

/// The latest status of every queue row.
fn queue(root: &Path) -> Vec<String> {
    fn find(root: &Path, out: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(root).into_iter().flatten().flatten() {
            if entry.path().is_dir() {
                find(&entry.path(), out);
            } else if entry.file_name() == "embedding-queue.jsonl" {
                out.push(entry.path());
            }
        }
    }
    let mut files = Vec::new();
    find(root, &mut files);
    let mut latest = BTreeMap::new();
    for file in files {
        for line in fs::read_to_string(file).unwrap().lines() {
            let row: Value = serde_json::from_str(line).unwrap();
            latest.insert(
                row["id"].as_str().unwrap().to_owned(),
                row["status"].as_str().unwrap().to_owned(),
            );
        }
    }
    latest.into_values().collect()
}

/// One promise, one behaviour: with Neo or without, the answer comes after exactly one full
/// sync of a file.
#[test]
fn a_capture_answers_after_one_full_sync_with_and_without_neo() {
    for neo in [true, false] {
        let scratch = scratch();
        let root = scratch.path();
        let engine = open(if neo { neo_host(root) } else { host(root) });
        let first = user_turn(root, "owner-a", "run-first");
        assert_eq!(capture(&engine, first)["stored"], 2, "neo {neo}");
        let probe = Probe::start(root);
        let second = user_turn(root, "owner-a", "run-second");
        assert_eq!(capture(&engine, second)["stored"], 2, "neo {neo}");
        assert_eq!(full(&probe), 1, "neo {neo}: {:?}", probe.counts());
    }
}

/// A turn whose full sync failed is settled in the WAL, but nobody may hear so: its caller
/// would drop the only other copy. Every delivery tries the sync again first.
#[test]
fn a_failed_full_sync_is_made_up_for_before_a_turn_is_called_a_duplicate() {
    for neo in [true, false] {
        let scratch = scratch();
        let root = scratch.path();
        let engine = open(if neo { neo_host(root) } else { host(root) });
        let turn = || user_turn(root, "owner-a", "run-1");
        fail_full_syncs(root, 2);
        sync_failed(&capture(&engine, turn()));
        assert_eq!(rows(root, "agent").len(), 2);
        let probe = Probe::start(root);
        sync_failed(&capture(&engine, turn()));
        assert_eq!(full(&probe), 0);
        assert_eq!(
            capture(&engine, turn())["reason"],
            "duplicate-turn",
            "neo {neo}"
        );
        assert_eq!(full(&probe), 1);
        // Paid: the next one costs nothing.
        assert_eq!(
            capture(&engine, turn())["reason"],
            "duplicate-turn",
            "neo {neo}"
        );
        assert_eq!(full(&probe), 1);
        assert_eq!(rows(root, "agent").len(), 2);
        fail_full_syncs(root, 1);
        let second = user_turn(root, "owner-a", "run-2");
        sync_failed(&capture(&engine, second));
        // Owed again, for every turn of the agent.
        assert_eq!(capture(&engine, turn())["reason"], "duplicate-turn");
        assert_eq!(full(&probe), 2);
    }
}

/// A new process does not know whether its predecessor's last sync succeeded.
#[test]
fn the_first_duplicate_of_a_new_process_is_answered_after_a_full_sync() {
    for neo in [true, false] {
        let scratch = scratch();
        let root = scratch.path();
        let host = if neo { neo_host(root) } else { host(root) };
        let turn = || user_turn(root, "owner-a", "run-1");
        {
            let engine = open(host.clone());
            assert_eq!(capture(&engine, turn())["stored"], 2);
            engine.close(None).unwrap();
        }
        let engine = open(host);
        fail_full_syncs(root, 1);
        let probe = Probe::start(root);
        sync_failed(&capture(&engine, turn()));
        assert_eq!(
            capture(&engine, turn())["reason"],
            "duplicate-turn",
            "neo {neo}"
        );
        assert_eq!(full(&probe), 1, "neo {neo}");
        // With Neo every source journal is ordered first, and the directory that names them
        // is synced too.
        let ordered = probe.counts().get("ordered-file").copied().unwrap_or(0);
        let directories = probe.counts().get("full-directory").copied().unwrap_or(0);
        assert_eq!(
            (ordered > 2, directories),
            (neo, usize::from(neo && cfg!(unix)))
        );
        assert_eq!(capture(&engine, turn())["reason"], "duplicate-turn");
        assert_eq!(full(&probe), 1, "neo {neo}");
    }
}

/// The owner switches capture off while the drain works: the text that is out is out, no
/// other follows, and nothing of it is published.
#[test]
fn a_revocation_during_the_drain_stops_the_next_text() {
    let scratch = scratch();
    let root = scratch.path();
    let host = neo_host(root);
    let mut config = serde_json::to_value(host.config()).unwrap();
    config["neo"]["embeddingDrain"] = json!({"enabled":true,"impact":"all"});
    host.set_config(serde_json::from_value(config).unwrap());
    let engine = open(host.clone());
    let mut value = user_turn_value(root, "owner-a", "run-1");
    value["messages"] = json!([
        {"role":"user","content":"Please remember that the revoked-drain fence is painted blue."},
        {"role":"assistant","content":"Noted: the revoked-drain fence is painted blue."}
    ]);
    let turn: TurnRecord = serde_json::from_value(value).unwrap();
    let context =
        crate::context::RequestContext::build(&turn.principal, &turn.agent, host.as_ref()).unwrap();
    let handed = Arc::new(AtomicUsize::new(0));
    let (seen, base) = (handed.clone(), root.join("db"));
    let _hook = EmbedHook::on("revoked-drain", move |by, _| {
        if by == Handed::Drain && seen.fetch_add(1, SeqCst) == 0 {
            crate::ops::workspace_policy::PolicyStore::new(&base)
                .unwrap()
                .set(
                    &json!({"agentId":"agent","workspaceIdentity":context.workspace_key,
                    "expectedRevision":0,"enabled":false,"actorId":"system"}),
                    10_000,
                )
                .unwrap();
        }
    });
    assert_eq!(capture(&engine, turn)["stored"], 2);
    engine.close(None).unwrap();
    assert_eq!(handed.load(SeqCst), 1);
    let queue = queue(root);
    assert!(queue.len() > 1, "{queue:?}");
    assert!(queue.iter().all(|status| status == "pending"), "{queue:?}");
}

/// Whether the caller has to keep its copy: neither stored nor called a duplicate.
fn refused(answer: &Value) -> bool {
    answer["stored"] == 0 && answer["reason"] != "duplicate-turn"
}

fn ordered(probe: &Probe) -> usize {
    probe.counts().get("ordered-file").copied().unwrap_or(0)
}

fn directories(probe: &Probe) -> usize {
    probe.counts().get("full-directory").copied().unwrap_or(0)
}

/// The one partition below `workspaces` that is not among `known`.
fn partition(root: &Path, known: &[PathBuf]) -> PathBuf {
    let mut found: Vec<_> = fs::read_dir(root.join("db/_neo/workspaces"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| !known.contains(path))
        .collect();
    assert_eq!(found.len(), 1, "{found:?}");
    found.remove(0)
}

fn in_workspace(root: &Path, name: &str, run: &str) -> TurnRecord {
    let mut value = user_turn_value(root, "owner-a", run);
    let workspace = fs::canonicalize(root.join(name)).unwrap();
    value["principal"]["workspace"] = json!(format!("workspace-dir:v1:{}", workspace.display()));
    serde_json::from_value(value).unwrap()
}

/// A sync changes nothing, so a source file that refuses an append does not make a stored
/// turn unknown. The answer still waits for a full sync that succeeded.
#[test]
fn a_stored_turn_is_a_duplicate_while_a_source_file_refuses_appends() {
    let refusals: &[&str] = if cfg!(unix) {
        &["read-only", "second-name"]
    } else {
        &["read-only"]
    };
    for how in refusals {
        let scratch = scratch();
        let root = scratch.path();
        let turn = || user_turn(root, "owner-a", "run-1");
        {
            let engine = open(neo_host(root));
            assert_eq!(capture(&engine, turn())["stored"], 2);
            engine.close(None).unwrap();
        }
        let sources: Vec<_> = fs::read_dir(partition(root, &[]))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|kind| kind == "jsonl"))
            .collect();
        assert!(sources.len() > 2, "{sources:?}");
        let writable = fs::metadata(&sources[0]).unwrap().permissions();
        for (n, file) in sources.iter().enumerate() {
            if *how == "read-only" {
                let mut permissions = writable.clone();
                permissions.set_readonly(true);
                fs::set_permissions(file, permissions).unwrap();
            } else {
                fs::hard_link(file, root.join(format!("second-{n}"))).unwrap();
            }
        }
        let engine = open(neo_host(root));
        fail_full_syncs(root, 1);
        let probe = Probe::start(root);
        let first = capture(&engine, turn());
        assert!(refused(&first), "{how}: {first}");
        let second = capture(&engine, turn());
        assert_eq!(second["reason"], "duplicate-turn", "{how}");
        assert_eq!(full(&probe), 1, "{how}");
        assert_eq!(rows(root, "agent").len(), 2);
        engine.close(None).unwrap();
        for file in &sources {
            fs::set_permissions(file, writable.clone()).unwrap();
        }
    }
}

/// A source that is no file any more cannot be synced, and that is no duplicate.
#[cfg(unix)]
#[test]
fn a_source_that_cannot_be_synced_keeps_the_answer_back() {
    let scratch = scratch();
    let root = scratch.path();
    let turn = || user_turn(root, "owner-a", "run-1");
    {
        let engine = open(neo_host(root));
        assert_eq!(capture(&engine, turn())["stored"], 2);
        engine.close(None).unwrap();
    }
    let source = partition(root, &[]).join("turn-journal.jsonl");
    let elsewhere = root.join("elsewhere");
    fs::rename(&source, &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &source).unwrap();
    let engine = open(neo_host(root));
    for _ in 0..2 {
        let answer = capture(&engine, turn());
        assert!(refused(&answer), "{answer}");
    }
    fs::rename(&elsewhere, &source).unwrap();
    assert_eq!(capture(&engine, turn())["reason"], "duplicate-turn");
}

/// Keep the agent's key from being written down, so that a new directory is a new workspace.
fn unrecorded(engine: &ProcessEngine) {
    engine.keys.as_ref().unwrap().hold(true);
}

/// The host names another directory for the agent, whose key is not written down. What the agent
/// owes in the old workspace is not settled by a payment in the new one.
#[test]
fn a_payment_in_a_new_workspace_does_not_hide_what_the_old_one_owes() {
    let agent = || "agent".parse().unwrap();
    // Windows has no directory sync.
    let entries = usize::from(cfg!(unix));
    // A sync that failed in this process is made up for from wherever the agent is.
    {
        let scratch = scratch();
        let root = scratch.path();
        let host = neo_host(root);
        let engine = open(host.clone());
        unrecorded(&engine);
        fail_full_syncs(root, 1);
        let first = capture(&engine, in_workspace(root, "workspace-agent", "run-1"));
        assert!(refused(&first), "{first}");
        let old = partition(root, &[]);
        fs::create_dir_all(root.join("workspace-new")).unwrap();
        host.set_workspace(&agent(), root.join("workspace-new"));
        let probe = Probe::start(&old);
        let moved = capture(&engine, in_workspace(root, "workspace-new", "run-1"));
        assert_eq!(moved["reason"], "duplicate-turn", "{moved}");
        assert!(ordered(&probe) > 2, "{:?}", probe.counts());
        assert_eq!(directories(&probe), entries, "{:?}", probe.counts());
    }
    // What a process before this one owes there is unknown until the agent is back.
    let scratch = scratch();
    let root = scratch.path();
    let host = neo_host(root);
    {
        let engine = open(host.clone());
        unrecorded(&engine);
        let first = capture(&engine, in_workspace(root, "workspace-agent", "run-1"));
        assert_eq!(first["stored"], 2);
        engine.close(None).unwrap();
    }
    let old = partition(root, &[]);
    let engine = open(host.clone());
    unrecorded(&engine);
    fs::create_dir_all(root.join("workspace-new")).unwrap();
    host.set_workspace(&agent(), root.join("workspace-new"));
    // Nothing is known of the agent yet, and this caller names a workspace it has left.
    let unknown = capture(&engine, in_workspace(root, "workspace-agent", "run-1"));
    assert!(refused(&unknown), "{unknown}");
    let moved = capture(&engine, in_workspace(root, "workspace-new", "run-1"));
    assert_eq!(moved["reason"], "duplicate-turn", "{moved}");
    host.set_workspace(&agent(), root.join("workspace-agent"));
    let back = || capture(&engine, in_workspace(root, "workspace-agent", "run-1"));
    fail_full_syncs(root, 1);
    let answer = back();
    assert!(refused(&answer), "{answer}");
    let probe = Probe::start(&old);
    assert_eq!(back()["reason"], "duplicate-turn");
    let synced = ordered(&probe);
    assert!(synced > 2, "{:?}", probe.counts());
    assert_eq!(directories(&probe), entries);
    // Paid: the next one costs nothing.
    assert_eq!(back()["reason"], "duplicate-turn");
    assert_eq!((ordered(&probe), directories(&probe)), (synced, entries));
    // The caller still names the workspace the agent has left: it is judged by what is known.
    host.set_workspace(&agent(), root.join("workspace-new"));
    assert_eq!(back()["reason"], "duplicate-turn");
}

/// The first full sync of a new workspace fails. The next capture finds its files there and
/// not empty, but nobody has synced their names yet: it does, before it answers.
#[cfg(unix)]
#[test]
fn a_capture_syncs_the_entries_that_a_failed_one_left_unsynced() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = open(neo_host(root));
    let turn = |agent: &str, owner: &str, run: &str| {
        let mut value = user_turn_value(root, owner, run);
        let workspace = fs::canonicalize(root.join(format!("workspace-{agent}"))).unwrap();
        value["principal"]["workspace"] =
            json!(format!("workspace-dir:v1:{}", workspace.display()));
        value["agentId"] = json!(agent);
        value["principal"]["agentId"] = json!(agent);
        serde_json::from_value(value).unwrap()
    };
    let mut known = Vec::new();
    // Again for a second workspace, whose neighbours are all durable by then.
    for agent in ["agent", "other"] {
        fail_full_syncs(root, 1);
        let first = capture(&engine, turn(agent, "owner-a", "run-1"));
        assert!(refused(&first), "{first}");
        let partition = partition(root, &known);
        let workspaces = partition.parent().unwrap().to_path_buf();
        let counted = |run: &str| {
            let below = Probe::start(&partition);
            let above = Probe::start(&workspaces);
            let answer = capture(&engine, turn(agent, "owner-b", run));
            assert_eq!(answer["stored"], 2, "{answer}");
            (directories(&below), directories(&above))
        };
        // The files in the partition, and the partition itself.
        assert_eq!(counted("run-2"), (1, 2), "{agent}");
        assert_eq!(counted("run-3"), (0, 0), "{agent}");
        known.push(partition);
    }
}

/// The host does not answer who the caller of a duplicate is. That turn waits; no other turn
/// of the agent waits behind it.
#[test]
fn a_duplicate_that_waits_for_its_identity_holds_up_no_other_turn() {
    let scratch = scratch();
    let root = scratch.path();
    let turn = |run: &str| user_turn(root, "owner-a", run);
    {
        let engine = open(neo_host(root));
        assert_eq!(capture(&engine, turn("run-1"))["stored"], 2);
        engine.close(None).unwrap();
    }
    fs::write(root.join("hang"), "").unwrap();
    let host = Arc::new(CrashHost {
        inner: neo_host(root),
        root: root.to_path_buf(),
        phase: "hang-first".into(),
    });
    let engine = Arc::new(ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap());
    // The first lookup is to be the turn's and not that of the key recorder.
    engine.keys.as_ref().unwrap().hold(true);
    let repeated = engine.capture(turn("run-1"), options()).unwrap();
    let end = std::time::Instant::now() + Duration::from_secs(20);
    while !root.join("hang-entered").exists() {
        assert!(std::time::Instant::now() < end, "no lookup hangs");
        std::thread::sleep(Duration::from_millis(1));
    }
    let other = engine.capture(turn("run-2"), options()).unwrap();
    let stored = other.done.recv_timeout(Duration::from_secs(20));
    let waiting = repeated.done.try_recv().is_err();
    fs::remove_file(root.join("hang")).unwrap();
    let stored = serde_json::to_value(stored.unwrap()).unwrap();
    assert_eq!(stored["stored"], 2, "{stored}");
    assert!(waiting);
    let repeated = repeated.done.recv_timeout(Duration::from_secs(20)).unwrap();
    assert_eq!(repeated.reason.as_deref(), Some("duplicate-turn"));
}
