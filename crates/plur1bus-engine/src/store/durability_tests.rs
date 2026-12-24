//! RS1b: one full sync per capture scope; full syncs everywhere else.
#![allow(clippy::unwrap_used, reason = "test assertions")]
use super::{sync_directory, sync_file, undeferred, Capture, Kind};
use crate::{contract::StoreError, store::durability_probe::Probe};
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

/// Neo switched off: the turn's WAL and record are all a capture writes here, and its answer
/// promises as much as any other's.
#[test]
fn a_capture_without_source_writes_ends_with_one_full_sync_too() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let (_, b, _) = files(&root);
    let probe = Probe::start(&root);
    let capture = Capture::begin();
    for _ in 0..3 {
        sync_file(&b, &root.join("b.json"), Kind::Replace, "atomic-file").unwrap();
    }
    capture.finish().unwrap();
    assert_eq!(probe.counts().get("full-file"), Some(&1));
    // Nothing written, nothing synced.
    Capture::begin().finish().unwrap();
    assert_eq!(probe.counts().get("full-file"), Some(&1));
}

/// Work that must follow the capture's durability hears how it went, after the full sync.
#[test]
fn work_after_a_capture_runs_after_its_full_sync_and_hears_whether_it_succeeded() {
    use crate::store::durability_probe::fail_full_syncs;
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let (a, _, _) = files(&root);
    let probe = std::rc::Rc::new(Probe::start(&root));
    let heard = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    for fails in [false, true] {
        fail_full_syncs(&root, usize::from(fails));
        let capture = Capture::begin();
        sync_file(&a, &root.join("a.jsonl"), Kind::Source, "append-file").unwrap();
        let (counts, out) = (probe.clone(), heard.clone());
        super::after_finish(Box::new(move |synced| {
            let full = counts.counts().get("full-file").copied().unwrap_or(0);
            out.borrow_mut().push((synced, full));
        }));
        assert_eq!(capture.finish().is_err(), fails);
    }
    assert_eq!(*heard.borrow(), [(true, 1), (false, 1)]);
}

/// The barrier is a real call on the file: a descriptor that no file system can sync is an
/// error, not a success. The counts above cannot see that.
#[test]
fn the_barrier_reaches_the_descriptor() {
    let (reader, _writer) = std::io::pipe().unwrap();
    let pipe = File::from(std::os::fd::OwnedFd::from(reader));
    let capture = Capture::begin();
    let path = std::path::Path::new("/pipe");
    for kind in [Kind::Source, Kind::Replace] {
        assert!(sync_file(&pipe, path, kind, "append-file").is_err());
    }
    // What was never ordered is not synced at the end either.
    capture.finish().unwrap();
}

#[cfg(target_vendor = "apple")]
#[test]
fn a_file_system_without_the_barrier_gets_a_full_sync_and_other_errors_stay() {
    use std::{cell::Cell, io};
    let full = Cell::new(0);
    let run = |code: Option<i32>, answer: Option<i32>| {
        super::or_full_sync(
            code.map_or(Ok(()), |code| Err(io::Error::from_raw_os_error(code))),
            || {
                full.set(full.get() + 1);
                answer.map_or(Ok(()), |code| Err(io::Error::from_raw_os_error(code)))
            },
        )
        .map_err(|error| error.raw_os_error())
    };
    assert_eq!(run(None, None), Ok(()));
    assert_eq!(full.get(), 0);
    for code in [libc::ENOTSUP, libc::EOPNOTSUPP, libc::ENOTTY, libc::EINVAL] {
        full.set(0);
        assert_eq!(run(Some(code), None), Ok(()), "{code}");
        assert_eq!(full.get(), 1, "{code}");
    }
    // The full sync's own error is the caller's.
    assert_eq!(
        run(Some(libc::ENOTSUP), Some(libc::EIO)),
        Err(Some(libc::EIO))
    );
    full.set(0);
    for code in [libc::EIO, libc::ENOSPC, libc::EBADF] {
        assert_eq!(run(Some(code), None), Err(Some(code)));
    }
    assert_eq!(full.get(), 0);
}

/// A source journal that a publication creates is recognised as new: its directory entry is
/// synced once before the answer. One that was there already needs none.
#[test]
fn only_a_new_source_file_has_its_directory_synced_before_the_answer() {
    use crate::{store::directory::TrustedDirectory, text::json::parse_json};
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let directory = TrustedDirectory::open(&root).unwrap();
    let publish = |id: &str| {
        let row = parse_json(&format!("{{\"id\":\"{id}\"}}")).unwrap();
        let probe = Probe::start(&root);
        let capture = Capture::begin();
        directory
            .publish_jsonl(|publication| Ok(publication.append("journal.jsonl", &row, 1024)?))
            .unwrap();
        capture.finish().unwrap();
        (
            probe.counts().get("full-file").copied(),
            probe.counts().get("full-directory").copied(),
        )
    };
    assert_eq!(publish("a"), (Some(1), Some(1)));
    assert_eq!(publish("b"), (Some(1), None));
}

/// Reads inside a lease check the held directory only; one that was removed or replaced is
/// refused.
#[test]
fn a_held_directory_that_was_removed_or_replaced_is_refused() {
    use crate::store::directory::TrustedDirectory;
    let root = tempfile::tempdir().unwrap();
    let path = root.path().canonicalize().unwrap().join("held");
    std::fs::create_dir(&path).unwrap();
    let directory = TrustedDirectory::open(&path).unwrap();
    directory.assert_held().unwrap();
    let refused = || matches!(directory.assert_held(), Err(StoreError::UntrustedPath));
    let moved = path.with_extension("moved");
    std::fs::rename(&path, &moved).unwrap();
    assert!(refused());
    std::fs::create_dir(&path).unwrap();
    assert!(refused());
    std::fs::remove_dir(&path).unwrap();
    std::fs::rename(&moved, &path).unwrap();
    directory.assert_held().unwrap();
    std::fs::remove_dir(&path).unwrap();
    assert!(refused());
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

/// A directory stays owed until a full sync of it succeeded: after a scope that failed or
/// never got to its end, and when a process meets files it did not create.
#[test]
fn a_directory_is_synced_until_that_succeeded_once() {
    use crate::{store::directory::TrustedDirectory, text::json::parse_json};
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    // What a process before this one left, synced or not.
    std::fs::write(root.join("journal.jsonl"), "{\"id\":\"a\"}\n").unwrap();
    let directory = TrustedDirectory::open(&root).unwrap();
    let row = parse_json("{\"id\":\"b\"}").unwrap();
    // How many full syncs of the directory a publication into `name` ends with.
    let publish = |name: &str, end: &str| {
        let probe = Probe::start(&root);
        crate::store::durability_probe::fail_full_syncs(&root, usize::from(end == "fails"));
        let capture = Capture::begin();
        let published = directory.publish_jsonl(|publication| {
            publication.append(name, &row, 1024)?;
            if end == "stops" {
                return Err(StoreError::Unavailable.into());
            }
            Ok(())
        });
        assert_eq!(published.is_err(), end == "stops");
        if end != "dies" {
            assert_eq!(capture.finish().is_err(), end == "fails");
        }
        probe.counts().get("full-directory").copied().unwrap_or(0)
    };
    assert_eq!(publish("journal.jsonl", "well"), 1);
    assert_eq!(publish("journal.jsonl", "well"), 0);
    for (n, end) in ["fails", "stops", "dies"].into_iter().enumerate() {
        let name = format!("new-{n}.jsonl");
        assert_eq!(publish(&name, end), 0, "{end}");
        assert_eq!(publish(&name, "well"), 1, "{end}");
        assert_eq!(publish(&name, "well"), 0, "{end}");
    }
}

/// What is created while a directory is being synced is not covered by that sync.
#[test]
fn an_entry_created_during_a_directory_sync_stays_owed() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let dir = File::open(&root).unwrap();
    let probe = Probe::start(&root);
    let created = root.clone();
    probe.after_sync("append-directory", move || super::entry_created(&created));
    sync_directory(&dir, &root, true, "append-directory").unwrap();
    assert!(super::entries_owed(&root));
    sync_directory(&dir, &root, false, "append-directory").unwrap();
    assert!(!super::entries_owed(&root));
}

/// The file that was synced is the one its name leads to afterwards.
#[test]
fn a_file_that_is_replaced_while_it_is_synced_is_refused() {
    use crate::store::directory::TrustedDirectory;
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let path = root.join("journal.jsonl");
    std::fs::write(&path, "{}\n").unwrap();
    let directory = TrustedDirectory::open(&root).unwrap();
    let probe = Probe::start(&path);
    let replaced = path.clone();
    probe.after_sync("append-file", move || {
        let copy = replaced.with_extension("copy");
        std::fs::copy(&replaced, &copy).unwrap();
        std::fs::rename(&copy, &replaced).unwrap();
    });
    assert!(matches!(
        directory.sync_existing_file("journal.jsonl"),
        Err(StoreError::UntrustedPath)
    ));
    directory.sync_existing_file("journal.jsonl").unwrap();
}

/// Syncing needs neither write access nor the only name of a file, but it needs the file.
#[test]
fn an_existing_file_is_synced_without_write_access() {
    use crate::store::directory::TrustedDirectory;
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let path = root.join("journal.jsonl");
    std::fs::write(&path, "{}\n").unwrap();
    std::fs::hard_link(&path, root.join("second")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o400)).unwrap();
    std::os::unix::fs::symlink(&path, root.join("link")).unwrap();
    std::fs::create_dir(root.join("folder")).unwrap();
    let directory = TrustedDirectory::open(&root).unwrap();
    let probe = Probe::start(&root);
    directory.sync_existing_file("journal.jsonl").unwrap();
    assert_eq!(probe.counts().get("append-file"), Some(&1));
    for name in ["link", "folder", "missing"] {
        assert!(directory.sync_existing_file(name).is_err(), "{name}");
    }
    assert_eq!(probe.counts().get("append-file"), Some(&1));
    // An append still refuses such a file.
    let row = crate::text::json::parse_json("{}").unwrap();
    assert!(directory
        .append_jsonl_durable("journal.jsonl", &row, 1024)
        .is_err());
}
