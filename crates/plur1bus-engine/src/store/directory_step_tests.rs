//! The directory a capture works in is exchanged between two accesses of the same step.
#![allow(clippy::unwrap_used, reason = "fixture assertions")]
use super::TrustedDirectory;
use crate::{
    contract::StoreError,
    store::{durability::Capture, durability_probe::Probe},
    text::json::parse_json,
};
use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
};

const JOURNAL: &str = "journal.jsonl";
const FIRST: &str = "{\"id\":\"first\"}\n";

/// `above/store` with a journal and a folder, and beside it the same names of somebody else.
struct Place {
    _scratch: tempfile::TempDir,
    root: PathBuf,
}
impl Place {
    fn new() -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().canonicalize().unwrap();
        for above in ["above", "foreign"] {
            fs::create_dir_all(root.join(above).join("store/child")).unwrap();
        }
        fs::write(root.join("foreign/store").join(JOURNAL), "theirs\n").unwrap();
        Self {
            _scratch: scratch,
            root,
        }
    }
    fn at(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }
    /// A capture that opened the store and made its first access.
    fn step(&self) -> (Capture, TrustedDirectory) {
        let capture = Capture::begin();
        let directory = TrustedDirectory::open_in_step(&self.at("above/store")).unwrap();
        append(&directory, "first").unwrap();
        (capture, directory)
    }
    /// Nothing was written into the foreign store or taken out of it.
    fn foreign_is_untouched(&self) {
        let store = self.at("foreign/store");
        assert_eq!(names(&store), ["child", JOURNAL]);
        assert_eq!(names(&store.join("child")), [""; 0]);
        assert_eq!(fs::read(store.join(JOURNAL)).unwrap(), b"theirs\n");
    }
}
fn names(directory: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}
fn append(directory: &TrustedDirectory, id: &str) -> Result<(), StoreError> {
    let row = parse_json(&format!("{{\"id\":\"{id}\"}}")).unwrap();
    directory.append_jsonl_durable(JOURNAL, &row, 1024)
}
/// Every kind of access that a capture makes through the held directory, and by path again.
fn accesses(directory: &TrustedDirectory) -> Vec<(&'static str, Result<(), StoreError>)> {
    let publish = directory.publish_jsonl(|publication| {
        let row = parse_json("{\"id\":\"published\"}").unwrap();
        Ok(publication.append(JOURNAL, &row, 1024)?)
    });
    let publish = publish.map_err(|error| match error {
        crate::contract::EngineError::Store(error) => error,
        _ => StoreError::Corrupt,
    });
    vec![
        ("append", append(directory, "second")),
        ("publish", publish),
        ("cut", directory.truncate_jsonl_tail(JOURNAL, 15, 0)),
        ("create a file", directory.create_file("new").map(drop)),
        ("create a folder", directory.create_child("made").map(drop)),
        ("open a folder", directory.open_child("child").map(drop)),
        ("read", directory.open_file(JOURNAL).map(drop)),
        ("look", directory.leaf(JOURNAL).map(drop)),
        ("remove", directory.remove_file(JOURNAL)),
    ]
}
fn all_refused(directory: &TrustedDirectory) {
    for (access, result) in accesses(directory) {
        assert!(
            matches!(result, Err(StoreError::UntrustedPath)),
            "{access}: {result:?}"
        );
    }
}

/// Another directory in the place of the held one: the next access is refused, whatever it is, and what
/// the capture wrote before is not acknowledged. The path opened again is that other directory, which the
/// caller tells from its own.
#[test]
fn a_directory_exchanged_between_two_accesses_refuses_the_next_one() {
    let place = Place::new();
    let (capture, directory) = place.step();
    fs::rename(place.at("above/store"), place.at("aside")).unwrap();
    fs::rename(place.at("foreign/store"), place.at("above/store")).unwrap();
    all_refused(&directory);
    let other = TrustedDirectory::open_in_step(&place.at("above/store")).unwrap();
    assert_ne!(other.identity_parts(), directory.identity_parts());
    drop(other);
    fs::rename(place.at("above/store"), place.at("foreign/store")).unwrap();
    place.foreign_is_untouched();
    assert_eq!(names(&place.at("aside")), ["child", JOURNAL]);
    assert_eq!(
        fs::read_to_string(place.at("aside").join(JOURNAL)).unwrap(),
        FIRST
    );
    assert!(capture.finish().is_err());
}

/// A link in the place of the held directory, or of the one above it, to somebody else's: refused as
/// well. A link that leads back to the held directory redirects nothing: the capture goes on into its
/// own directory, and is not acknowledged as long as the link is there.
#[test]
fn a_link_slipped_in_between_two_accesses_redirects_none() {
    let place = Place::new();
    let (capture, directory) = place.step();
    for (path, target) in [("above/store", "foreign/store"), ("above", "foreign")] {
        fs::rename(place.at(path), place.at("aside")).unwrap();
        symlink(place.at(target), place.at(path)).unwrap();
        all_refused(&directory);
        assert!(TrustedDirectory::open_in_step(&place.at("above/store")).is_err());
        fs::remove_file(place.at(path)).unwrap();
        fs::rename(place.at("aside"), place.at(path)).unwrap();
        place.foreign_is_untouched();
        assert_eq!(names(&place.at("above/store")), ["child", JOURNAL]);
    }
    append(&directory, "back").unwrap();
    capture.finish().unwrap();

    let (capture, directory) = place.step();
    fs::rename(place.at("above"), place.at("aside")).unwrap();
    symlink(place.at("aside"), place.at("above")).unwrap();
    append(&directory, "through").unwrap();
    assert!(matches!(
        directory.remove_file(JOURNAL),
        Err(StoreError::UntrustedPath)
    ));
    let written = fs::read_to_string(place.at("aside/store").join(JOURNAL)).unwrap();
    assert!(written.ends_with("{\"id\":\"through\"}\n"), "{written}");
    place.foreign_is_untouched();
    assert!(capture.finish().is_err());
    assert!(append(&directory, "after").is_err());
}

/// The directory above is renamed: the path leads nowhere, or to a new directory of the same name. Both
/// refuse the next access, and once it is back the capture goes on.
#[test]
fn a_parent_renamed_between_two_accesses_refuses_the_next_one() {
    let place = Place::new();
    let (capture, directory) = place.step();
    fs::rename(place.at("above"), place.at("aside")).unwrap();
    all_refused(&directory);
    fs::create_dir_all(place.at("above/store/child")).unwrap();
    fs::write(place.at("above/store").join(JOURNAL), "new\n").unwrap();
    all_refused(&directory);
    assert_eq!(names(&place.at("above/store")), ["child", JOURNAL]);
    assert_eq!(
        fs::read(place.at("above/store").join(JOURNAL)).unwrap(),
        b"new\n"
    );
    assert_eq!(names(&place.at("aside/store")), ["child", JOURNAL]);
    assert_eq!(
        fs::read_to_string(place.at("aside/store").join(JOURNAL)).unwrap(),
        FIRST
    );
    fs::remove_dir_all(place.at("above")).unwrap();
    fs::rename(place.at("aside"), place.at("above")).unwrap();
    append(&directory, "second").unwrap();
    capture.finish().unwrap();
}

/// The path to a directory is walked when a capture opens it for the first time, and before it answers.
/// Outside a capture, and in what runs with full syncs inside of one, every access walks it.
#[test]
fn a_capture_walks_to_its_directory_when_it_opens_it_and_before_it_answers() {
    let place = Place::new();
    let store = place.at("above/store");
    let probe = Probe::start(&store);
    let walks = |work: &mut dyn FnMut()| {
        let before = probe.walks();
        work();
        probe.walks() - before
    };
    let mut held = None;
    let mut open = || held = Some(TrustedDirectory::open_in_step(&store).unwrap());
    let opening = walks(&mut open);
    assert!(opening > 0);
    assert_eq!(walks(&mut open), opening);
    let capture = Capture::begin();
    assert_eq!(walks(&mut open), opening);
    assert_eq!(walks(&mut open), 0);
    let directory = TrustedDirectory::open_in_step(&store).unwrap();
    let mut write = || {
        append(&directory, "row").unwrap();
        directory.create_child("child").unwrap();
    };
    assert_eq!(walks(&mut write), 0);
    let full = walks(&mut || crate::store::durability::undeferred(&mut write));
    assert!(full > 4, "{full}");
    let mut capture = Some(capture);
    assert_eq!(walks(&mut || capture.take().unwrap().finish().unwrap()), 1);
    assert!(walks(&mut write) >= full);
}
