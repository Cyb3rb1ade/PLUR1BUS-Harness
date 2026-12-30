//! RS1b crash matrix (R-CAP-1, R-CAP-4): a capture aborted after any of its ordered steps
//! is either whole or absent once recovery has run, and replaying it yields exactly one
//! capture with correct derived indexes. With ordered writes a power loss leaves a prefix
//! of these steps, the same state as an abort at that point.
#![allow(clippy::unwrap_used, clippy::panic, reason = "fixture assertions")]
use super::*;

const MEASURED_SESSION: &str = "agent:agent:measured";
const REMINDER: &str = "Please remind me in 20 minutes to water the tomatoes in the garden.";

/// The turn that is cut off. With a reminder the step after its cards writes something as well.
fn measured(root: &Path, reminder: bool) -> TurnRecord {
    let mut value = user_turn_value(root, "owner-a", "durability-measured");
    if reminder {
        value["messages"][0]["content"] = json!(REMINDER);
    }
    value["sessionKey"] = json!(MEASURED_SESSION);
    serde_json::from_value(value).unwrap()
}

/// The child: warm up, then capture the measured turn and abort at the requested step.
#[test]
fn durability_abort_child() {
    let Some(root) = std::env::var_os("PLUR1BUS_RX_DURABILITY_ABORT_ROOT") else {
        return;
    };
    let root = PathBuf::from(root);
    let at: usize = std::env::var("PLUR1BUS_RX_DURABILITY_ABORT_AT")
        .unwrap()
        .parse()
        .unwrap();
    let engine = ProcessEngine::new(neo_host(&root), Some(Seam::FlatEmbedder)).unwrap();
    let warm = capture(&engine, user_turn(&root, "owner-a", "durability-warm"));
    assert!(warm["stored"].as_u64().unwrap() > 0, "{warm}");
    recovery_settled(&engine);
    crate::store::durability::abort_after(at);
    let reminder = std::env::var_os("PLUR1BUS_RX_DURABILITY_ABORT_REMINDER").is_some();
    let result = capture(&engine, measured(&root, reminder));
    crate::store::durability::abort_after(0);
    assert!(result["stored"].as_u64().unwrap() > 0, "{result}");
    fs::write(root.join("completed"), b"").unwrap();
}

fn run_child(at: usize, reminder: bool) -> (tempfile::TempDir, bool) {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    if reminder {
        child.env("PLUR1BUS_RX_DURABILITY_ABORT_REMINDER", "1");
    }
    let status = child
        .args([
            "--exact",
            "rpc::engine::capture_tests::durability::durability_abort_child",
            "--nocapture",
        ])
        .env("PLUR1BUS_RX_DURABILITY_ABORT_ROOT", scratch.path())
        .env("PLUR1BUS_RX_DURABILITY_ABORT_AT", at.to_string())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    let completed = scratch.path().join("completed").exists();
    assert_eq!(status.success(), completed, "step {at}");
    (scratch, completed)
}

pub(super) fn find(root: &Path, name: &str) -> Option<PathBuf> {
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

pub(super) fn jsonl(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// The measured session's turn rows and whether every turn ID is unique.
fn measured_turns(root: &Path) -> (usize, bool) {
    let Some(path) = find(root, "turn-journal.jsonl") else {
        return (0, true);
    };
    let rows = jsonl(&path);
    let mut ids = std::collections::HashSet::new();
    let unique = rows.iter().all(|row| ids.insert(row["id"].to_string()));
    let measured = rows
        .iter()
        .filter(|row| row.to_string().contains(MEASURED_SESSION))
        .count();
    (measured, unique)
}

/// Every journal row is in the derived indexes, and the candidate index holds no row the
/// candidate journal does not.
fn derived_consistent(root: &Path, at: usize) {
    let Some(turns) = find(root, "turn-journal.jsonl") else {
        return;
    };
    let dir = turns.parent().unwrap();
    let index: Value =
        serde_json::from_slice(&fs::read(dir.join("record-index.json")).unwrap()).unwrap();
    let known: std::collections::HashSet<_> = index["ids"]["turns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    for row in jsonl(&turns) {
        assert!(known.contains(row["id"].as_str().unwrap()), "step {at}");
    }
    let candidates: std::collections::BTreeSet<_> = jsonl(&dir.join("memory-candidates.jsonl"))
        .iter()
        .map(|row| row["id"].as_str().unwrap().to_owned())
        .collect();
    let indexed: std::collections::BTreeSet<_> = jsonl(&dir.join("candidate-index.jsonl"))
        .iter()
        .map(|row| row["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(indexed, candidates, "step {at}");
}

#[test]
fn a_capture_aborted_after_any_step_is_whole_or_absent_and_replays_exactly_once() {
    aborted_after_any_step(false);
}

/// "Cards done" and "classifier starts" are one write (RS1d). Wherever the turn is cut off around it,
/// its reminder is there once, never twice and never missing.
#[test]
fn a_reminder_of_a_capture_aborted_after_any_step_is_made_exactly_once() {
    aborted_after_any_step(true);
}

fn aborted_after_any_step(reminder: bool) {
    let reminders = |root: &Path| {
        let rows = rows(root, "agent").into_iter();
        rows.filter(|row| row.memory_kind == "reminder").count()
    };
    // The reference: the same capture without an abort.
    let (reference, completed) = run_child(usize::MAX, reminder);
    assert!(completed);
    let (whole, unique) = measured_turns(reference.path());
    assert!(whole > 0 && unique);
    let lance = rows(reference.path(), "agent").len();
    assert_eq!(reminders(reference.path()), usize::from(reminder));
    // The two cards of the turn before it.
    let before = 2;
    assert_eq!(lance, before + 2 + usize::from(reminder));
    let mut steps = 0;
    for at in 1.. {
        let (scratch, completed) = run_child(at, reminder);
        if completed {
            break;
        }
        steps += 1;
        let root = scratch.path();
        let engine = ProcessEngine::new(neo_host(root), Some(Seam::FlatEmbedder)).unwrap();
        engine.open(&"agent".parse().unwrap()).unwrap();
        recovery_settled(&engine);
        // Recovered: never half visible.
        let (seen, unique) = measured_turns(root);
        assert!(unique, "step {at}");
        assert!(seen == 0 || seen == whole, "step {at}: {seen} of {whole}");
        let stored = rows(root, "agent").len();
        assert!(stored == lance || stored == before, "step {at}: {stored}");
        // The caller replays the unanswered capture: exactly one capture results.
        let replayed = capture(&engine, measured(root, reminder));
        assert!(
            replayed["stored"].as_u64().is_some_and(|n| n > 0)
                || replayed["reason"] == "duplicate-turn",
            "step {at}: {replayed}"
        );
        assert_eq!(measured_turns(root), (whole, true), "step {at}");
        assert_eq!(rows(root, "agent").len(), lance, "step {at}");
        assert_eq!(reminders(root), usize::from(reminder), "step {at}");
        derived_consistent(root, at);
        engine.close(None).unwrap();
    }
    // The capture has many ordered steps; every one of them was cut once.
    assert!(steps >= 9, "{steps}");
}
