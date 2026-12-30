//! The directory of Neo's journal is exchanged while a capture works in it, through the process.
#![allow(clippy::unwrap_used, reason = "fixture assertions")]
use super::{
    durability::{find, jsonl},
    sync::sync_failed,
    *,
};
use crate::store::durability_probe::Probe;
use std::os::unix::fs::symlink;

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
