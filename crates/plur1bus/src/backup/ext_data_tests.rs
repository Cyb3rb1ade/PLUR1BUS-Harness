use super::*;
use crate::backup::archive::verify;
use crate::backup::create::{self, CreateOpts, CreateReport};
use crate::backup::restore::{restore, RestoreOpts, RestoreReport};
use crate::paths::Layout;
use std::path::PathBuf;

fn write(home: &Path, path: &str, text: &str) {
    let path = home.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn read_text(home: &Path, path: &str) -> Option<String> {
    fs::read_to_string(home.join(path)).ok()
}

fn archive(src: &Layout, out: &Path, ext_data: bool) -> Result<CreateReport, BackupError> {
    create::create_with_opts(
        src,
        out,
        &create::testkit::staged(src, b"db", false),
        CreateOpts {
            ext_data,
            ..CreateOpts::default()
        },
    )
}

fn apply(dst: &Layout, archive: &Path) -> Result<RestoreReport, BackupError> {
    fs::create_dir_all(&dst.home).unwrap();
    let opts = RestoreOpts {
        dry_run: false,
        force: false,
        fail_at: None,
        keep: None,
    };
    restore(dst, archive, &opts)
}

fn homes() -> (tempfile::TempDir, Layout, Layout, PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let (src, dst) = (d.path().join("src"), d.path().join("dst"));
    fs::create_dir_all(&src).unwrap();
    let out = d.path().join("b.tar.gz");
    (d, Layout::new(src), Layout::new(dst), out)
}

fn rows(database: &Path) -> i64 {
    let db = Connection::open(database).unwrap();
    db.query_row("SELECT count(*) FROM notes", [], |row| row.get(0))
        .unwrap()
}

/// The data move to a new computer, with empty folders and without the right to run. Format 4 says so.
#[test]
fn a_backup_brings_the_data_of_extensions() {
    let (_d, src, dst, out) = homes();
    write(&src.home, "data/ext/notes/a/b.txt", "text");
    write(&src.home, "data/ext/notes/run.sh", "#!/bin/sh\n");
    write(&src.home, "data/ext/crm/list.json", "[]");
    fs::create_dir_all(src.home.join("data/ext/notes/empty")).unwrap();
    fs::create_dir_all(src.home.join("data/ext/quiet")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let run = src.home.join("data/ext/notes/run.sh");
        fs::set_permissions(run, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let report = archive(&src, &out, true).unwrap();
    let data = &report.ext_data;
    assert_eq!(data.amount(), "2 extensions, 3 files, 16 bytes");
    assert_eq!(
        (data.state, data.lost(), data.links),
        (State::Included, 0, 0)
    );
    assert_eq!(survey(&src.home), *data);
    assert!(report.not_archived.is_empty());
    let manifest = verify(&out).unwrap();
    assert_eq!(manifest.schema, "plur1bus.backup/4");
    assert_eq!(said(&manifest), "included");
    assert!(manifest.not_archived().is_empty() && notices(&manifest).is_empty());

    apply(&dst, &out).unwrap();
    let there = |path: &str| read_text(&dst.home, path);
    assert_eq!(there("data/ext/notes/a/b.txt").as_deref(), Some("text"));
    assert_eq!(there("data/ext/crm/list.json").as_deref(), Some("[]"));
    assert!(dst.home.join("data/ext/notes/empty").is_dir());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &str| fs::metadata(dst.home.join(path)).unwrap().permissions();
        assert_eq!(mode("data/ext/notes/run.sh").mode() & 0o777, 0o600);
        assert_eq!(mode("data/ext/notes").mode() & 0o777, 0o700);
    }
}

/// Every file of an archive under its path in there, for another archive.
fn unpacked(archive: &Path) -> std::collections::HashMap<String, PathBuf> {
    let mut sources = std::collections::HashMap::new();
    let from = archive.with_file_name("from");
    crate::backup::archive::visit(archive, &mut |file, reader| {
        let path = from.join(&file.path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        io::copy(reader, &mut fs::File::create(&path).unwrap()).unwrap();
        sources.insert(file.path.clone(), path);
        Ok(())
    })
    .unwrap();
    sources
}

/// Names that one system has and another has not, by the rules alone.
#[test]
fn names_another_system_cannot_have_are_found() {
    let out = |paths: &[&str], windows, fold| -> Vec<String> {
        let found = impossible(paths.iter().copied(), Names { windows, fold });
        found.into_iter().collect()
    };
    for name in [
        "a?b",
        "a*",
        "<a",
        "a>",
        "a:b",
        "a\"b",
        "a|b",
        "a\u{1}b",
        "a.",
        "a ",
        "con",
        "NUL.txt",
        "Aux.tar.gz",
        "com1",
        "LPT9.log",
        "com\u{b9}",
        "nul .txt",
        "conout$",
    ] {
        let path = format!("data/ext/notes/{name}");
        let below = format!("{path}/file");
        assert_eq!(out(&[&path, &below], true, true), [path.clone(), below]);
        assert!(out(&[&path], false, true).is_empty(), "{name}");
    }
    for name in [
        "console",
        "com",
        "com0",
        "com10",
        "a.b c",
        ".hidden",
        "nullable.txt",
        "ä",
        "lpt",
    ] {
        let path = format!("data/ext/notes/{name}");
        assert!(out(&[&path], true, true).is_empty(), "{name}");
    }
    // The first one stays, however they are listed, and a folder takes along what lies in it.
    let twice = ["data/ext/n/same", "data/ext/n/Same", "data/ext/n/SAME/x"];
    assert_eq!(
        out(&twice, false, true),
        ["data/ext/n/Same", "data/ext/n/same"]
    );
    assert!(out(&twice, false, false).is_empty());
    let folders = [
        "data/ext/A/one",
        "data/ext/a/two",
        "data/ext/A",
        "data/ext/a",
    ];
    assert_eq!(out(&folders, true, true), ["data/ext/a", "data/ext/a/two"]);
    // Nothing but the data of extensions.
    let others = ["skills/a?b", "skills/A?b", "data/extra/a?b", "data/ext"];
    assert!(out(&others, true, true).is_empty());
}

/// An archive of another system comes back here all the same. What this one cannot have is left out and named by its
/// extension, and nothing is written over.
#[test]
fn names_of_another_system_do_not_hold_up_a_restore() {
    let (_d, src, dst, out) = homes();
    write(&src.home, "data/ext/notes/Same.txt", "first");
    archive(&src, &out, true).unwrap();
    let mut manifest = verify(&out).unwrap();
    let mut sources = unpacked(&out);
    let mut add = |path: &str, text: &str| {
        let from = out.with_file_name(format!("source-{}", text.len()));
        fs::write(&from, text).unwrap();
        let (sha256, bytes) = crate::backup::archive::hash_file(&from).unwrap();
        sources.insert(path.into(), from);
        manifest.files.push(crate::backup::manifest::FileEntry {
            path: path.into(),
            bytes,
            sha256,
            mode: None,
        });
    };
    add("data/ext/notes/same.txt", "the second");
    add("data/ext/odd/a?b", "text");
    add("data/ext/odd/good", "good text");
    let mixed = out.with_file_name("mixed.tar.gz");
    crate::backup::archive::write_archive(&mixed, &manifest, &sources).unwrap();

    fs::create_dir_all(&dst.home).unwrap();
    let names = Names::at(&dst.home);
    if cfg!(windows) {
        assert!(names.windows && names.fold);
    }
    let opts = RestoreOpts {
        dry_run: true,
        force: false,
        fail_at: None,
        keep: None,
    };
    let planned = restore(&dst, &mixed, &opts).unwrap();
    let done = apply(&dst, &mixed).unwrap();
    assert_eq!(planned.notices, done.notices);
    let text = done.notices.join("\n");
    let there = |path: &str| read_text(&dst.home, path);
    assert_eq!(there("data/ext/notes/Same.txt").as_deref(), Some("first"));
    assert_eq!(there("data/ext/odd/good").as_deref(), Some("good text"));
    let second = if names.fold { "first" } else { "the second" };
    assert_eq!(there("data/ext/notes/same.txt").as_deref(), Some(second));
    let said = match (names.windows, names.fold) {
        (true, _) => Some("the names of 2 files of extensions"),
        (false, true) => Some("the names of 1 file of extensions"),
        (false, false) => None,
    };
    match said {
        Some(said) => assert!(text.contains(said) && text.contains(": notes"), "{text}"),
        None => assert!(!text.contains("They stay in the archive"), "{text}"),
    }
    assert_eq!(text.contains("notes, odd"), names.windows);
    if !names.windows {
        assert_eq!(there("data/ext/odd/a?b").as_deref(), Some("text"));
    }
}

/// Anywhere else two such names are an error, and nothing has changed.
#[test]
fn the_same_name_twice_elsewhere_is_refused() {
    let (_d, src, dst, out) = homes();
    write(&src.home, "agents/a/Same.md", "first");
    archive(&src, &out, true).unwrap();
    let mut manifest = verify(&out).unwrap();
    let mut sources = unpacked(&out);
    let mut again = manifest.files.clone();
    again.retain(|file| file.path == "agents/a/Same.md");
    again[0].path = "agents/a/same.md".into();
    sources.insert(again[0].path.clone(), sources["agents/a/Same.md"].clone());
    manifest.files.append(&mut again);
    let mixed = out.with_file_name("mixed.tar.gz");
    crate::backup::archive::write_archive(&mixed, &manifest, &sources).unwrap();
    fs::create_dir_all(&dst.home).unwrap();
    let fold = Names::at(&dst.home).fold;
    match apply(&dst, &mixed) {
        Err(refused) => {
            assert!(fold, "{refused}");
            assert_eq!(refused.reason, "restore-failed");
            assert!(!dst.home.join("agents").exists());
        }
        Ok(_) => assert!(!fold),
    }
}

/// An archive that claims the right to run for a file of an extension does not give it.
#[cfg(unix)]
#[test]
fn an_archive_cannot_make_data_executable() {
    use std::os::unix::fs::PermissionsExt;
    let (_d, src, dst, out) = homes();
    write(&src.home, "data/ext/notes/run.sh", "x");
    write(&src.home, "skills/own/run.sh", "x");
    archive(&src, &out, true).unwrap();
    // As `create` writes it, only with other modes.
    let forged = out.with_file_name("forged.tar.gz");
    let mut manifest = verify(&out).unwrap();
    let sources = unpacked(&out);
    for file in &mut manifest.files {
        file.mode = Some(0o755);
    }
    crate::backup::archive::write_archive(&forged, &manifest, &sources).unwrap();
    apply(&dst, &forged).unwrap();
    let mode = |path: &str| fs::metadata(dst.home.join(path)).unwrap().permissions();
    assert_eq!(mode("data/ext/notes/run.sh").mode() & 0o777, 0o600);
    assert_eq!(mode("skills/own/run.sh").mode() & 0o777, 0o700);
}

/// In the same home what was there stays, whole, in the copy from before the restore.
#[test]
fn the_replaced_data_are_kept() {
    let (_d, src, _, out) = homes();
    write(&src.home, "data/ext/notes/a.txt", "then");
    archive(&src, &out, true).unwrap();
    write(&src.home, "data/ext/notes/a.txt", "now");
    write(&src.home, "data/ext/later/b.txt", "later");
    let report = apply(&src, &out).unwrap();
    assert_eq!(
        read_text(&src.home, "data/ext/notes/a.txt").as_deref(),
        Some("then")
    );
    assert!(!src.home.join("data/ext/later").exists());
    let before = PathBuf::from(report.pre_restore.unwrap());
    assert_eq!(
        read_text(&before, "data/ext/notes/a.txt").as_deref(),
        Some("now")
    );
    assert_eq!(
        read_text(&before, "data/ext/later/b.txt").as_deref(),
        Some("later")
    );
}

/// Nothing there, or not wanted: no unit, so the data of the other home stay, and format 2.
#[test]
fn an_archive_without_the_data_leaves_those_that_are_there() {
    for wanted in [true, false] {
        let (_d, src, dst, out) = homes();
        fs::create_dir_all(src.home.join("data/ext/quiet")).unwrap();
        if !wanted {
            write(&src.home, "data/ext/notes/a.txt", "text");
        }
        let report = archive(&src, &out, wanted).unwrap();
        let manifest = verify(&out).unwrap();
        assert_eq!(manifest.schema, "plur1bus.backup/2");
        assert!(!manifest.absent.iter().any(|it| it == EXT_DATA));
        let (state, word, missing): (_, _, &[&str]) = if wanted {
            (State::None, "none-recorded", &[])
        } else {
            (State::LeftOut, "left-out", &["data/ext"])
        };
        assert_eq!((report.ext_data.state, said(&manifest)), (state, word));
        assert_eq!(report.not_archived, missing);
        assert_eq!(manifest.not_archived(), missing);
        write(&dst.home, "data/ext/here/a.txt", "here");
        let restored = apply(&dst, &out).unwrap();
        assert_eq!(
            read_text(&dst.home, "data/ext/here/a.txt").as_deref(),
            Some("here")
        );
        let text = restored.notices.join("\n");
        assert_eq!(text.contains("not in the archive: data/ext"), !wanted);
    }
}

/// The default is one constant, and an archive follows it.
#[test]
fn the_default_is_in_one_place() {
    assert_eq!(CreateOpts::default().ext_data, BY_DEFAULT);
}

/// An open database with everything still in its `-wal` arrives whole, while the extension goes on writing. The files
/// beside it stay out, those that only have such a name come along.
#[test]
fn an_open_database_arrives_whole() {
    let (_d, src, dst, out) = homes();
    let dir = src.home.join("data/ext/notes");
    fs::create_dir_all(&dir).unwrap();
    let live = Connection::open(dir.join("own.data")).unwrap();
    live.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; CREATE TABLE notes (text TEXT);",
    )
    .unwrap();
    for _ in 0..50 {
        live.execute("INSERT INTO notes VALUES ('one')", [])
            .unwrap();
    }
    assert!(fs::metadata(dir.join("own.data-wal")).unwrap().len() > 0);
    write(&dir, "plain", "no database");
    write(&dir, "plain-wal", "a name");
    live.execute_batch("BEGIN; INSERT INTO notes VALUES ('not yet')")
        .unwrap();
    let report = archive(&src, &out, true).unwrap();
    live.execute_batch("COMMIT").unwrap();
    assert_eq!((report.ext_data.files, report.ext_data.lost()), (3, 0));
    let paths: Vec<_> = verify(&out).unwrap().files.into_iter().collect();
    let paths: Vec<_> = paths.iter().map(|file| file.path.as_str()).collect();
    let data: Vec<_> = paths.iter().filter(|it| it.starts_with("data")).collect();
    assert_eq!(
        data,
        [
            &"data/ext/notes/own.data",
            &"data/ext/notes/plain",
            &"data/ext/notes/plain-wal"
        ]
    );
    apply(&dst, &out).unwrap();
    assert_eq!(rows(&dst.home.join("data/ext/notes/own.data")), 50);
    assert_eq!(rows(&dir.join("own.data")), 51, "the original goes on");
}

/// Databases that nobody has open, one closed and one whose extension was killed: whole in the archive, and in the home
/// no file comes, goes or changes.
#[test]
fn a_backup_leaves_a_closed_database_alone() {
    let (_d, src, dst, out) = homes();
    let make = |dir: &str| {
        let dir = src.home.join(dir);
        fs::create_dir_all(&dir).unwrap();
        let db = Connection::open(dir.join("own.db")).unwrap();
        db.execute_batch(
            "PRAGMA journal_mode=WAL; CREATE TABLE notes (text TEXT); INSERT INTO notes VALUES ('one');",
        )
        .unwrap();
        db
    };
    drop(make("data/ext/closed"));
    let live = make("elsewhere");
    fs::create_dir_all(src.home.join("data/ext/killed")).unwrap();
    for name in ["own.db", "own.db-wal"] {
        let to = src.home.join("data/ext/killed").join(name);
        fs::copy(src.home.join("elsewhere").join(name), to).unwrap();
    }
    drop(live);
    let files = || {
        let mut files = std::collections::BTreeMap::new();
        for dir in ["closed", "killed"] {
            for entry in fs::read_dir(src.home.join("data/ext").join(dir)).unwrap() {
                let path = entry.unwrap().path();
                files.insert(path.clone(), fs::read(&path).unwrap());
            }
        }
        files
    };
    let before = files();
    assert_eq!(before.len(), 3);
    let report = archive(&src, &out, true).unwrap();
    assert_eq!((report.ext_data.files, report.ext_data.lost()), (2, 0));
    let after = files();
    let names = |files: &std::collections::BTreeMap<PathBuf, Vec<u8>>| -> Vec<_> {
        files.keys().cloned().collect()
    };
    assert_eq!(names(&after), names(&before));
    assert!(after == before, "the bytes are the same");
    apply(&dst, &out).unwrap();
    for dir in ["closed", "killed"] {
        assert_eq!(rows(&dst.home.join("data/ext").join(dir).join("own.db")), 1);
    }
}

/// A database that somebody holds for good comes along as it was before that. A damaged one is named, and holds nothing
/// else back.
#[test]
fn a_held_database_comes_along_and_a_damaged_one_is_named() {
    let (_d, src, dst, out) = homes();
    let dir = src.home.join("data/ext/held");
    fs::create_dir_all(&dir).unwrap();
    let live = Connection::open(dir.join("own.db")).unwrap();
    live.execute_batch(
        "PRAGMA cache_size=1; CREATE TABLE notes (text TEXT); INSERT INTO notes VALUES ('one'); BEGIN EXCLUSIVE;",
    )
    .unwrap();
    // More than the cache holds: some of it is in the file already, and has to go again.
    for _ in 0..200 {
        live.execute("INSERT INTO notes VALUES (hex(zeroblob(2000)))", [])
            .unwrap();
    }
    assert!(dir.join("own.db-journal").is_file());
    let damaged = "SQLite format 3\0 and no more";
    write(&src.home, "data/ext/broken/own.db", damaged);
    write(&src.home, "data/ext/good/a.txt", "text");
    let report = archive(&src, &out, true).unwrap();
    let data = &report.ext_data;
    assert_eq!((data.files, data.changing, data.unreadable), (2, 0, 1));
    let names: Vec<_> = data.incomplete.iter().map(String::as_str).collect();
    assert_eq!(names, ["broken"]);
    let manifest = verify(&out).unwrap();
    assert!(notices(&manifest)[0].contains(": broken."));
    let text = apply(&dst, &out).unwrap().notices.join("\n");
    assert!(text.contains("not complete in this archive: broken"));
    assert!(dst.home.join("data/ext/good/a.txt").is_file());
    assert!(!dst.home.join("data/ext/broken/own.db").exists());
    let held = dst.home.join("data/ext/held/own.db");
    assert_eq!(rows(&held), 1);
    let sound: String = Connection::open(held)
        .unwrap()
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(sound, "ok");
}

/// Somebody writes all the time. What only grows is taken as it was at the beginning; what is written over is left out.
#[test]
fn an_extension_that_writes_does_not_stop_a_backup() {
    let (_d, src, dst, out) = homes();
    write(&src.home, "data/ext/busy/grows.log", "begin\n");
    write(&src.home, "data/ext/busy/over.bin", "0000");
    write(&src.home, "data/ext/busy/shrinks.txt", "long enough");
    write(&src.home, "data/ext/busy/still.txt", "text");
    write(&src.home, "data/ext/busy/replaced.txt", "old");
    write(&src.home, "data/ext/calm/a.txt", "text");
    let rounds = std::cell::Cell::new(0);
    MEANWHILE.set(Some(Box::new(move |path| {
        rounds.set(rounds.get() + 1);
        match path.file_name().unwrap().to_str().unwrap() {
            "grows.log" => {
                let mut log = fs::OpenOptions::new().append(true).open(path).unwrap();
                log.write_all(b"line\n").unwrap();
            }
            "over.bin" => fs::write(path, format!("{}", 1000 + rounds.get())).unwrap(),
            "shrinks.txt" => {
                let text = fs::read_to_string(path).unwrap();
                fs::write(path, &text[..text.len() - 1]).unwrap();
            }
            // Another file under the same name, as a careful program writes.
            "replaced.txt" => {
                let new = path.with_extension("new");
                fs::write(&new, "new and longer").unwrap();
                // Windows does not replace a file that is being read.
                let _ = fs::rename(&new, path);
                let _ = fs::remove_file(&new);
            }
            _ => {}
        }
    })));
    let report = archive(&src, &out, true).unwrap();
    MEANWHILE.set(None);
    let data = &report.ext_data;
    assert_eq!((data.files, data.changing, data.unreadable), (4, 2, 0));
    let names: Vec<_> = data.incomplete.iter().map(String::as_str).collect();
    assert_eq!(names, ["busy"]);
    apply(&dst, &out).unwrap();
    let there = |name: &str| read_text(&dst.home, &format!("data/ext/busy/{name}"));
    assert_eq!(there("grows.log").as_deref(), Some("begin\n"));
    assert_eq!(there("replaced.txt").as_deref(), Some("old"));
    assert_eq!(there("still.txt").as_deref(), Some("text"));
    assert_eq!((there("over.bin"), there("shrinks.txt")), (None, None));
}

/// Links are neither followed nor taken, whatever they name, and names no other system knows are counted.
#[cfg(unix)]
#[test]
fn links_and_impossible_names_stay_out() {
    use std::os::unix::fs::symlink;
    let (d, src, _, out) = homes();
    write(d.path(), "away/secret.txt", "secret");
    write(&src.home, "data/ext/notes/a.txt", "text");
    write(&src.home, "data/ext/odd/a:b", "text");
    let notes = src.home.join("data/ext/notes");
    symlink(d.path().join("away"), notes.join("dir")).unwrap();
    symlink(d.path().join("away/secret.txt"), notes.join("file")).unwrap();
    symlink(d.path().join("away"), src.home.join("data/ext/whole")).unwrap();
    let report = archive(&src, &out, true).unwrap();
    let data = &report.ext_data;
    assert_eq!((data.files, data.links, data.unreadable), (1, 3, 1));
    let names: Vec<_> = data.incomplete.iter().map(String::as_str).collect();
    assert_eq!(names, ["notes", "odd", "whole"]);
    let manifest = verify(&out).unwrap();
    assert!(!manifest.files.iter().any(|it| it.path.contains("secret")));

    for linked in ["data", "data/ext"] {
        let (d, src, _, out) = homes();
        write(d.path(), "away/ext/notes/a.txt", "text");
        let at = src.home.join(linked);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        symlink(d.path().join("away"), &at).unwrap();
        let report = archive(&src, &out, true).unwrap();
        assert_eq!(report.ext_data.state, State::Link, "{linked}");
        assert_eq!(verify(&out).unwrap().schema, "plur1bus.backup/2");
    }
}

/// Too little room for the copies: refused before anything is written, and nothing half is left.
#[test]
fn too_little_room_is_refused() {
    let (_d, src, _, out) = homes();
    write(&src.home, "data/ext/notes/a.txt", "more than ten bytes");
    space::FREE.set(Some(10));
    let refused = archive(&src, &out, true).err().unwrap();
    assert_eq!(refused.reason, "insufficient-disk");
    assert!(refused.detail.contains("--no-extension-data"));
    assert_eq!(fs::read_dir(src.home.join("backups")).unwrap().count(), 0);
    archive(&src, &out, false).unwrap();
    space::FREE.set(None);
}

/// A name from an archive cannot dress up the notice, and format 3 has no such unit.
#[test]
fn an_archive_cannot_claim_more_than_its_format_has() {
    let (_d, src, _, out) = homes();
    write(&src.home, "data/ext/notes/a.txt", "text");
    archive(&src, &out, true).unwrap();
    let mut manifest = verify(&out).unwrap();
    manifest.skipped.push("data/ext/a\nb\u{1b}[2J".into());
    assert!(!notices(&manifest)[0].contains(['\n', '\u{1b}']));
    manifest.schema = "plur1bus.backup/3".into();
    assert_eq!(manifest.validate().unwrap_err().reason, "manifest-invalid");
    manifest.schema = "plur1bus.backup/5".into();
    let newer = manifest.validate().unwrap_err();
    assert_eq!(newer.reason, "unsupported-format");
}
