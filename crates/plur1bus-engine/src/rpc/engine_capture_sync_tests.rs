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
