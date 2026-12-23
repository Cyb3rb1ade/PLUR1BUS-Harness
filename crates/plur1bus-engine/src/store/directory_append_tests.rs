//! Held JSONL append tests over real files, including the existing Node journal fixture.
#![allow(clippy::unwrap_used, clippy::panic, reason = "fixture assertions")]
use super::TrustedDirectory;
use crate::{contract::StoreError, text::json::parse_json};
use std::fs;

const LIMIT: usize = 1024 * 1024;
fn temp() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

#[cfg(unix)]
#[test]
fn publication_syncs_the_parent_once_after_all_source_files() {
    use crate::store::durability_probe::Probe;

    let root = temp();
    let path = root.path().canonicalize().unwrap();
    let directory = TrustedDirectory::open(&path).unwrap();
    let probe = Probe::start(&path);
    let record = parse_json("{\"id\":\"turn\"}").unwrap();
    directory
        .publish_jsonl(|publication| {
            publication.append("one.jsonl", &record, LIMIT)?;
            publication.append("two.jsonl", &record, LIMIT)?;
            assert_eq!(probe.counts().get("append-file"), Some(&2));
            assert_eq!(probe.counts().get("append-directory"), None);
            assert_eq!(probe.counts().get("trusted-directory"), None);
            Ok(())
        })
        .unwrap();
    assert_eq!(probe.counts().get("trusted-directory"), Some(&1));
    assert_eq!(probe.counts().get("append-directory"), None);
}

#[cfg(unix)]
#[test]
fn publication_refuses_a_source_replaced_before_the_parent_sync() {
    let root = temp();
    let path = root.path().canonicalize().unwrap();
    let directory = TrustedDirectory::open(&path).unwrap();
    let record = parse_json("{\"id\":\"turn\"}").unwrap();
    let result = directory.publish_jsonl(|publication| {
        publication.append("journal.jsonl", &record, LIMIT)?;
        fs::rename(path.join("journal.jsonl"), path.join("saved.jsonl")).unwrap();
        fs::write(path.join("journal.jsonl"), b"replacement\n").unwrap();
        Ok(())
    });
    assert!(matches!(
        result,
        Err(crate::contract::EngineError::Store(
            StoreError::UntrustedPath
        ))
    ));
    assert_eq!(
        fs::read(path.join("journal.jsonl")).unwrap(),
        b"replacement\n"
    );
}

/// RY-B2 handoff 4: a tail cut inside a publication pins the file like an append does.
#[cfg(unix)]
#[test]
fn publication_refuses_a_file_replaced_after_its_tail_was_cut() {
    let root = temp();
    let path = root.path().canonicalize().unwrap();
    let directory = TrustedDirectory::open(&path).unwrap();
    fs::write(path.join("journal.jsonl"), b"{\"id\":\"a\"}\n{\"id\":\"b").unwrap();
    let result = directory.publish_jsonl(|publication| {
        publication.truncate_tail("journal.jsonl", 19, 11)?;
        assert_eq!(
            fs::read(path.join("journal.jsonl")).unwrap(),
            b"{\"id\":\"a\"}\n"
        );
        fs::rename(path.join("journal.jsonl"), path.join("saved.jsonl")).unwrap();
        fs::write(path.join("journal.jsonl"), b"{\"id\":\"a\"}\n").unwrap();
        Ok(())
    });
    assert!(matches!(
        result,
        Err(crate::contract::EngineError::Store(
            StoreError::UntrustedPath
        ))
    ));
    // Without a swap the cut publication succeeds.
    fs::write(path.join("other.jsonl"), b"{\"id\":\"a\"}\n{\"id").unwrap();
    directory
        .publish_jsonl(|publication| {
            publication.truncate_tail("other.jsonl", 15, 11)?;
            Ok(())
        })
        .unwrap();
    assert_eq!(
        fs::read(path.join("other.jsonl")).unwrap(),
        b"{\"id\":\"a\"}\n"
    );
}

#[cfg(unix)]
#[test]
fn publication_does_not_acknowledge_a_file_removed_during_the_parent_sync() {
    let root = temp();
    let path = root.path().canonicalize().unwrap();
    let directory = TrustedDirectory::open(&path).unwrap();
    let target = path.join("journal.jsonl");
    let probe = crate::store::durability_probe::Probe::start(&path);
    probe.after_sync("trusted-directory", move || {
        fs::remove_file(target).unwrap()
    });
    let result = directory.publish_jsonl(|publication| {
        publication.append("journal.jsonl", &parse_json("{}").unwrap(), LIMIT)?;
        Ok(())
    });
    assert!(
        matches!(
            result,
            Err(crate::contract::EngineError::Store(StoreError::Io {
                kind: std::io::ErrorKind::NotFound
            }))
        ),
        "{result:?}"
    );
    assert_eq!(probe.counts().get("trusted-directory"), Some(&1));
}

#[cfg(windows)]
#[test]
fn windows_flush_checks_the_expected_file_identity() {
    let root = temp();
    let path = root.path().canonicalize().unwrap();
    let directory = TrustedDirectory::open(&path).unwrap();
    let first = directory.create_file("first.jsonl").unwrap();
    let expected = super::regular_file_identity(&first).unwrap();
    drop(first);
    drop(directory.create_file("second.jsonl").unwrap());
    assert!(
        matches!(
            directory.flush_existing_file("second.jsonl", expected),
            Err(StoreError::UntrustedPath)
        ),
        "two distinct files must have different identities"
    );
    directory
        .flush_existing_file("first.jsonl", expected)
        .unwrap();
}

#[test]
fn durable_append_preserves_actual_node_bytes_and_closes_torn_tail() {
    let root = temp();
    let path = root.path().canonicalize().unwrap();
    let directory = TrustedDirectory::open(&path).unwrap();
    let source = include_str!("../../tests/fixtures/neo-v1/turn-journal.jsonl");
    for line in source.lines() {
        directory
            .append_jsonl_durable("journal.jsonl", &parse_json(line).unwrap(), LIMIT)
            .unwrap();
    }
    assert_eq!(
        fs::read_to_string(path.join("journal.jsonl")).unwrap(),
        source
    );
    fs::write(path.join("torn.jsonl"), b"{\"interrupted\":").unwrap();
    directory
        .append_jsonl_durable(
            "torn.jsonl",
            &parse_json("{\"id\":\"next\"}").unwrap(),
            LIMIT,
        )
        .unwrap();
    assert_eq!(
        fs::read(path.join("torn.jsonl")).unwrap(),
        b"{\"interrupted\":\n{\"id\":\"next\"}\n"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(
            fs::metadata(path.join("journal.jsonl")).unwrap().mode() & 0o777,
            0o600
        );
    }
}

#[test]
fn repair_truncates_a_torn_tail_and_then_appends_a_record() {
    let root = temp();
    let path = root.path().canonicalize().unwrap();
    let directory = TrustedDirectory::open(&path).unwrap();
    let name = "repair.jsonl";
    let committed = b"{\"id\":1}\n";
    let torn = b"{\"id\":1}\n{\"id\":";
    fs::write(path.join(name), torn).unwrap();
    directory
        .truncate_jsonl_tail(name, torn.len() as u64, committed.len() as u64)
        .unwrap();
    directory
        .append_jsonl_durable(name, &parse_json("{\"id\":2}").unwrap(), LIMIT)
        .unwrap();
    assert_eq!(
        fs::read(path.join(name)).unwrap(),
        b"{\"id\":1}\n{\"id\":2}\n"
    );
}

#[test]
fn bounds_and_invalid_names_do_not_create_or_modify_targets() {
    let root = temp();
    let path = root.path().canonicalize().unwrap();
    let directory = TrustedDirectory::open(&path).unwrap();
    let record = parse_json("{\"id\":\"fixture\"}").unwrap();
    for name in [
        "",
        ".",
        "..",
        "../escape",
        "nested/name",
        "back\\slash",
        "zero\0byte",
    ] {
        assert!(directory
            .append_jsonl_durable(name, &record, LIMIT)
            .is_err());
    }
    assert!(directory
        .append_jsonl_durable("oversized.jsonl", &record, 1)
        .is_err());
    assert_eq!(fs::read_dir(&path).unwrap().count(), 0);
    fs::write(path.join("existing.jsonl"), b"unchanged").unwrap();
    assert!(directory
        .append_jsonl_durable("existing.jsonl", &record, 0)
        .is_err());
    assert_eq!(fs::read(path.join("existing.jsonl")).unwrap(), b"unchanged");
}
#[test]
fn held_directory_replacement_is_refused_before_opening_a_target() {
    let root = temp();
    let path = root.path().canonicalize().unwrap();
    fs::create_dir(path.join("live")).unwrap();
    let directory = TrustedDirectory::open(&path.join("live")).unwrap();
    fs::rename(path.join("live"), path.join("old")).unwrap();
    fs::create_dir(path.join("live")).unwrap();
    assert!(directory
        .append_jsonl_durable("journal.jsonl", &parse_json("{}").unwrap(), LIMIT)
        .is_err());
    assert_eq!(fs::read_dir(path.join("live")).unwrap().count(), 0);
    assert_eq!(fs::read_dir(path.join("old")).unwrap().count(), 0);
}
#[cfg(unix)]
#[test]
fn symlinks_hardlinks_directories_and_fifos_cannot_receive_appends() {
    use std::os::unix::fs::symlink;
    let root = temp();
    let path = root.path().canonicalize().unwrap();
    let directory = TrustedDirectory::open(&path).unwrap();
    fs::write(path.join("outside"), b"unchanged").unwrap();
    symlink(path.join("outside"), path.join("link")).unwrap();
    fs::hard_link(path.join("outside"), path.join("hardlink")).unwrap();
    fs::create_dir(path.join("folder")).unwrap();
    let fifo = std::ffi::CString::new(path.join("fifo").to_str().unwrap()).unwrap();
    // SAFETY: the test owns the path and passes a live NUL-terminated name.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    for name in ["link", "hardlink", "folder", "fifo"] {
        assert!(directory
            .append_jsonl_durable(name, &parse_json("{}").unwrap(), LIMIT)
            .is_err());
    }
    assert_eq!(fs::read(path.join("outside")).unwrap(), b"unchanged");
}
#[test]
fn a_leaf_replaced_after_open_is_detected_before_the_write() {
    let root = temp();
    let path = root.path().canonicalize().unwrap();
    let directory = TrustedDirectory::open(&path).unwrap();
    let mut append = super::append::AppendFile::open(&directory, "journal.jsonl").unwrap();
    fs::rename(path.join("journal.jsonl"), path.join("old.jsonl")).unwrap();
    fs::write(path.join("journal.jsonl"), b"replacement").unwrap();
    assert!(matches!(
        append.append(b"{}"),
        Err(StoreError::UntrustedPath)
    ));
    assert_eq!(fs::read(path.join("old.jsonl")).unwrap(), b"");
    assert_eq!(
        fs::read(path.join("journal.jsonl")).unwrap(),
        b"replacement"
    );
}

#[test]
fn binary_replay_appends_only_missing_suffix_after_an_exact_prefix() {
    use crate::contract::Cancel;
    use sha2::{Digest, Sha256};
    let root = temp();
    let path = root.path().canonicalize().unwrap();
    let directory = TrustedDirectory::open(&path).unwrap();
    let prefix = [1, 2, 3, 4];
    let suffix = [5, 6, 7, 8];
    let digest: [u8; 32] = Sha256::digest(prefix).into();
    for partial in 0..=suffix.len() {
        let expected = [prefix.as_slice(), suffix.as_slice()].concat();
        fs::write(
            path.join("vectors.0.f32"),
            &expected[..prefix.len() + partial],
        )
        .unwrap();
        let appended = directory
            .append_binary_replay_durable(
                "vectors.0.f32",
                prefix.len() as u64,
                &digest,
                &suffix,
                LIMIT,
                &Cancel::never(),
            )
            .unwrap();
        assert_eq!(appended, suffix.len() - partial);
        assert_eq!(fs::read(path.join("vectors.0.f32")).unwrap(), expected);
        assert_eq!(
            directory
                .append_binary_replay_durable(
                    "vectors.0.f32",
                    prefix.len() as u64,
                    &digest,
                    &suffix,
                    LIMIT,
                    &Cancel::never()
                )
                .unwrap(),
            0
        );
    }
}
#[test]
fn binary_replay_refuses_changed_prefix_tail_bounds_and_cancel() {
    use crate::contract::Cancel;
    use sha2::{Digest, Sha256};
    let root = temp();
    let path = root.path().canonicalize().unwrap();
    let directory = TrustedDirectory::open(&path).unwrap();
    let prefix = [1, 2, 3, 4];
    let digest: [u8; 32] = Sha256::digest(prefix).into();
    for content in [
        vec![0, 2, 3, 4],
        vec![1, 2, 3, 4, 9],
        vec![1],
        vec![1, 2, 3, 4, 5, 6, 7, 8, 9],
    ] {
        fs::write(path.join("vectors.0.f32"), &content).unwrap();
        assert!(directory
            .append_binary_replay_durable(
                "vectors.0.f32",
                4,
                &digest,
                &[5, 6, 7, 8],
                LIMIT,
                &Cancel::never()
            )
            .is_err());
        assert_eq!(fs::read(path.join("vectors.0.f32")).unwrap(), content);
    }
    let cancel = Cancel::never();
    cancel.cancel();
    assert!(directory
        .append_binary_replay_durable(
            "absent",
            0,
            &Sha256::digest([]).into(),
            &[1],
            LIMIT,
            &cancel
        )
        .is_err());
    assert!(!path.join("absent").exists());
    assert!(directory
        .append_binary_replay_durable("absent", 4, &digest, &[5], 4, &Cancel::never())
        .is_err());
    assert!(!path.join("absent").exists());
}
