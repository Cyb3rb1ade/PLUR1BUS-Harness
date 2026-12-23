//! RS1b: one full sync per capture scope; full syncs everywhere else.
#![allow(clippy::unwrap_used, reason = "test assertions")]
use super::{sync_directory, sync_file, undeferred, Capture, Kind};
use crate::store::durability_probe::Probe;
use std::fs::File;

fn files(root: &std::path::Path) -> (File, File, File) {
    let a = File::create(root.join("a.jsonl")).unwrap();
    let b = File::create(root.join("b.json")).unwrap();
    (a, b, File::open(root).unwrap())
}

#[test]
fn outside_a_capture_every_sync_is_a_full_sync() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let (a, b, dir) = files(&root);
    let probe = Probe::start(&root);
    sync_file(&a, &root.join("a.jsonl"), Kind::Source, "append-file").unwrap();
    sync_file(&b, &root.join("b.json"), Kind::Replace, "atomic-file").unwrap();
    sync_directory(&dir, &root, true, "append-directory").unwrap();
    let counts = probe.counts();
    assert_eq!(counts.get("append-file"), Some(&1));
    assert_eq!(counts.get("atomic-file"), Some(&1));
    assert_eq!(counts.get("append-directory"), Some(&1));
    assert_eq!(counts.get("ordered-file"), None);
}

#[test]
fn a_capture_orders_its_writes_and_ends_with_one_full_sync_per_new_source_directory() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let (a, b, dir) = files(&root);
    let probe = Probe::start(&root);
    let capture = Capture::begin();
    // A nested scope (a recovery inside a capture) does not end the outer one.
    let nested = Capture::begin();
    for _ in 0..3 {
        sync_file(&a, &root.join("a.jsonl"), Kind::Source, "append-file").unwrap();
        sync_file(&b, &root.join("b.json"), Kind::Replace, "atomic-file").unwrap();
        sync_directory(&dir, &root, false, "atomic-directory").unwrap();
    }
    nested.finish().unwrap();
    assert!(super::active());
    sync_directory(&dir, &root, true, "append-directory").unwrap();
    sync_directory(&dir, &root, true, "append-directory").unwrap();
    assert_eq!(probe.counts().get("ordered-file"), Some(&6));
    assert_eq!(probe.counts().get("full-file"), None);
    capture.finish().unwrap();
    assert!(!super::active());
    let counts = probe.counts();
    assert_eq!(counts.get("full-file"), Some(&1));
    assert_eq!(counts.get("full-directory"), Some(&1));
    for kind in [
        "append-file",
        "atomic-file",
        "atomic-directory",
        "append-directory",
    ] {
        assert_eq!(counts.get(kind), None, "{kind}");
    }
}

#[test]
fn a_cap_inside_a_capture_keeps_its_full_syncs() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let (a, _, _) = files(&root);
    let probe = Probe::start(&root);
    let capture = Capture::begin();
    undeferred(|| sync_file(&a, &root.join("a.jsonl"), Kind::Source, "append-file")).unwrap();
    assert!(super::active());
    let counts = probe.counts();
    assert_eq!(counts.get("append-file"), Some(&1));
    assert_eq!(counts.get("ordered-file"), None);
    drop(capture);
    assert!(!super::active());
}

#[test]
fn a_capture_without_source_writes_needs_no_full_sync() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let (_, b, _) = files(&root);
    let probe = Probe::start(&root);
    let capture = Capture::begin();
    sync_file(&b, &root.join("b.json"), Kind::Replace, "atomic-file").unwrap();
    capture.finish().unwrap();
    assert_eq!(probe.counts().get("full-file"), None);
}

/// RY-B2 handoff 4 inside a capture: a torn tail cut by a publication that appends no row is
/// a source write like any other. The capture's one full sync covers it before the answer.
#[test]
fn a_tail_cut_inside_a_capture_is_durable_before_the_answer() {
    use crate::store::directory::TrustedDirectory;
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let path = root.join("journal.jsonl");
    std::fs::write(&path, "{\"id\":\"a\"}\n{\"torn\"").unwrap();
    let directory = TrustedDirectory::open(&root).unwrap();
    // Counts this one file only.
    let probe = Probe::start(&path);
    let capture = Capture::begin();
    directory
        .publish_jsonl(|publication| Ok(publication.truncate_tail("journal.jsonl", 18, 11)?))
        .unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"{\"id\":\"a\"}\n");
    assert_eq!(probe.counts().get("ordered-file"), Some(&1));
    assert_eq!(probe.counts().get("full-file"), None);
    capture.finish().unwrap();
    assert_eq!(probe.counts().get("full-file"), Some(&1));
}
