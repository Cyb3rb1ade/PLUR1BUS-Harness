//! The directory of Neo's journal is exchanged while a capture works in it, through the process.
#![allow(clippy::unwrap_used, reason = "fixture assertions")]
use super::{
    durability::{find, jsonl},
    sync::sync_failed,
    *,
};
use crate::{
    capture::{
        isolation_probe,
        pipeline::{at_post_points, PostPoint},
    },
    store::{
        durability::{in_step, scope_id},
        durability_probe::Probe,
    },
};
use std::{os::unix::fs::symlink, sync::mpsc, thread};

/// What stands at the path of the directory once the first row of the turn is in its journal.
#[derive(Clone, Copy, Debug)]
enum Exchange {
    /// Another directory.
    Directory,
    /// In the place of the directory above a link to somebody else's.
    Link,
    /// The same, but the link leads back to where the directory is now.
    LinkBack,
    /// Nothing. The directory above was renamed.
    Renamed,
}

fn said(n: usize) -> String {
    format!("Please remember that shelf {n} of the archive always holds green labels.")
}
fn turn(root: &Path, n: usize) -> TurnRecord {
    let mut value = user_turn_value(root, "owner-a", &format!("run-step-{n}"));
    value["messages"] = json!([{"role":"user","content":said(n)}]);
    serde_json::from_value(value).unwrap()
}
fn files(directory: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files = Vec::new();
    for entry in fs::read_dir(directory).unwrap().flatten() {
        let name = entry.file_name().into_string().unwrap();
        let content = fs::read(entry.path()).unwrap_or_default();
        files.push((name, content));
    }
    files.sort();
    files
}

/// Nothing goes to where the path leads now, and the caller does not hear that the turn is stored. Once
/// the directory is back, the turn is delivered again: its card and its message are there once.
#[test]
fn a_journal_exchanged_under_a_capture_gets_nothing_and_loses_nothing() {
    for exchange in [
        Exchange::Directory,
        Exchange::Link,
        Exchange::LinkBack,
        Exchange::Renamed,
    ] {
        let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap());
        let scratch = scratch.unwrap();
        let root = scratch.path();
        let engine = ProcessEngine::new(neo_host(root), Some(Seam::FlatEmbedder)).unwrap();
        assert_eq!(capture(&engine, turn(root, 0))["stored"], 1);
        recovery_settled(&engine);
        let journal = find(root, "turn-journal.jsonl").unwrap();
        let store = journal.parent().unwrap().to_path_buf();
        let above = store.parent().unwrap().to_path_buf();
        let foreign = root.join("foreign").join(store.file_name().unwrap());
        fs::create_dir_all(&foreign).unwrap();
        fs::write(foreign.join("turn-journal.jsonl"), "theirs\n").unwrap();
        let before = files(&foreign);
        // What is exchanged, and where the own one waits meanwhile.
        let place = match exchange {
            Exchange::Directory => store.clone(),
            _ => above.clone(),
        };
        let aside = root.join("aside");
        let probe = Probe::start(&journal);
        {
            let (place, aside, foreign) = (place.clone(), aside.clone(), foreign.clone());
            probe.after_sync("ordered-file", move || {
                fs::rename(&place, &aside).unwrap();
                match exchange {
                    Exchange::Directory => fs::rename(&foreign, &place).unwrap(),
                    Exchange::Link => symlink(foreign.parent().unwrap(), &place).unwrap(),
                    Exchange::LinkBack => symlink(&aside, &place).unwrap(),
                    Exchange::Renamed => {}
                }
            });
        }
        sync_failed(&capture(&engine, turn(root, 1)));
        drop(probe);
        assert!(aside.exists(), "{exchange:?}");
        match exchange {
            Exchange::Directory => fs::rename(&place, &foreign).unwrap(),
            Exchange::Link | Exchange::LinkBack => fs::remove_file(&place).unwrap(),
            Exchange::Renamed if place.exists() => fs::remove_dir_all(&place).unwrap(),
            Exchange::Renamed => {}
        }
        assert_eq!(files(&foreign), before, "{exchange:?}");
        fs::rename(&aside, &place).unwrap();
        // The capture could not let go of its lock while the directory was away. Then the lock runs out
        // after five minutes; here it does at once.
        let _ = fs::remove_dir_all(store.join(".neo-write.lock"));

        let again = capture(&engine, turn(root, 1));
        assert!(
            again["stored"] == 1 || again["reason"] == "duplicate-turn",
            "{exchange:?}: {again}"
        );
        assert_eq!(capture(&engine, turn(root, 2))["stored"], 1, "{exchange:?}");
        assert_eq!(rows(root, "agent").len(), 3, "{exchange:?}");
        let journaled = jsonl(&journal);
        for n in 0..3 {
            let of_turn = journaled.iter().filter(|row| row["content"] == said(n));
            assert_eq!(of_turn.count(), 1, "{exchange:?} turn {n}");
        }
        engine.close(None).unwrap();
    }
}

/// A check asks the host once where the agent works. A host that names another directory in the middle of a
/// capture ends it at the next check: the turn is not stored there. Once the agent is back, it is, once.
#[test]
fn a_workspace_that_the_host_moves_under_a_capture_ends_it() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let host = neo_host(root);
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    assert_eq!(capture(&engine, turn(root, 0))["stored"], 1);
    recovery_settled(&engine);
    let agent = "agent".parse().unwrap();
    let home = host.workspace_dir(&agent).unwrap().unwrap();
    let elsewhere = root.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let moves = Mutex::new(Some((host.clone(), agent.clone(), elsewhere)));
    at_post_points(root.join("state"), move |point, _| {
        if point == PostPoint::Unacknowledged {
            if let Some((host, agent, elsewhere)) = moves.lock().unwrap().take() {
                host.set_workspace(&agent, elsewhere);
            }
        }
    });
    let first = capture(&engine, turn(root, 1));
    assert_eq!(first["stored"], 0, "{first}");
    assert!(first["reason"].is_string(), "{first}");
    host.set_workspace(&agent, home);
    assert_eq!(capture(&engine, turn(root, 1))["stored"], 1);
    assert_eq!(rows(root, "agent").len(), 2);
}

/// How often this thread held the lock of Neo's journal.
fn held(report: &str) -> usize {
    let start = format!("[{:?}] Neo Held count=", thread::current().id());
    let count = report.lines().find_map(|line| line.strip_prefix(&start));
    count.map_or(0, |rest| rest.split(' ').next().unwrap().parse().unwrap())
}

/// What one more message costs once everything has been opened before. A path is walked from the root where
/// its directory is opened, before what goes by path, and once more before the answer, not around every
/// access. The host is asked once for each check, and in the engine process that is a call to the Core. Neo
/// puts the turn into its journal once, before its card is stored; the step after the card only makes the
/// episode.
#[test]
fn a_capture_looks_at_the_same_things_only_so_often() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let host = neo_host(root);
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    for n in 0..2 {
        assert_eq!(capture(&engine, turn(root, n))["stored"], 1);
    }
    recovery_settled(&engine);
    let probe = Probe::start(root);
    let journal = isolation_probe::Probe::start(root);
    let (tell, told) = mpsc::channel();
    let tell = Mutex::new(tell);
    let asked = host.workspace_lookups();
    at_post_points(root.join("state"), move |point, _| {
        if point == PostPoint::Answering {
            let last = in_step(|held| held.len()).unwrap();
            let looked = host.workspace_lookups();
            let seen = (scope_id().unwrap(), last, held(&journal.report()), looked);
            tell.lock().unwrap().send(seen).unwrap();
        }
    });
    assert_eq!(capture(&engine, turn(root, 2))["stored"], 1);
    let (scope, last, locked, looked) = told.try_recv().unwrap();
    assert_eq!(locked, 2);
    let (walks, looked) = (probe.walks_in(scope), looked - asked);
    assert!(
        walks <= 60 && last <= 3 && looked <= 31,
        "{walks} walks and {last} at the end, {looked} questions to the host"
    );
}
