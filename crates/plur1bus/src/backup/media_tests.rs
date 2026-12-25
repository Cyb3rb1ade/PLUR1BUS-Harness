use super::*;
use crate::backup::archive::verify;
use crate::backup::create::{self, CreateOpts, CreateReport};
use crate::backup::restore::{restore, RestoreOpts, RestoreReport};
use crate::paths::Layout;
use std::cell::RefCell;

const DAY_MS: u64 = 24 * 60 * 60 * 1000;

fn write(home: &Path, path: &str, text: &str) {
    let path = home.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn read(home: &Path, path: &str) -> Option<String> {
    fs::read_to_string(home.join(path)).ok()
}

/// A picture that was made.
fn made(home: &Path, id: &str, picture: &str) {
    let manifest = format!(
        r#"{{"id":"{id}","prompt":"a forest","files":[{{"path":"0.png","bytes":{}}}]}}"#,
        picture.len()
    );
    write(home, &format!("media/outputs/{id}/0.png"), picture);
    write(
        home,
        &format!("media/outputs/{id}/manifest.json"),
        &manifest,
    );
    write(
        home,
        &format!("media/owners/{id}.json"),
        r#"{"agentId":"a"}"#,
    );
}

/// An attachment that came through a channel.
fn sent(home: &Path, id: &str, data: &str) {
    let manifest = format!(
        r#"{{"id":"{id}","file":{{"path":"0.ogg","bytes":{}}}}}"#,
        data.len()
    );
    let dir = format!("media/outputs/.uploads/{id}");
    write(home, &format!("{dir}/0.ogg"), data);
    write(home, &format!("{dir}/manifest.json"), &manifest);
    write(
        home,
        &format!("media/outputs/.upload-index/{id}.json"),
        "{}",
    );
    write(
        home,
        &format!("media/owners/{id}.json"),
        r#"{"agentId":"a"}"#,
    );
}

fn archive(src: &Layout, out: &Path, no_media: bool) -> Result<CreateReport, BackupError> {
    create::create_with_opts(
        src,
        out,
        &create::testkit::staged(src, b"db", false),
        CreateOpts {
            no_media,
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

/// Every file below `dir`, relative.
fn files(dir: &Path) -> Vec<String> {
    fn go(base: &Path, dir: &Path, all: &mut Vec<String>) {
        for e in fs::read_dir(dir).into_iter().flatten() {
            let path = e.unwrap().path();
            if fs::symlink_metadata(&path).unwrap().is_dir() {
                go(base, &path, all);
            } else {
                let rel = path.strip_prefix(base).unwrap();
                all.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let mut all = Vec::new();
    go(dir, dir, &mut all);
    all.sort();
    all
}

/// Media move to a new computer with the record of whose they are. What nobody misses stays behind.
#[test]
fn a_backup_brings_the_media_and_their_owners() {
    let (_d, src, dst, out) = homes();
    made(&src.home, "pic", "picture");
    sent(&src.home, "voice", "attachment");
    write(&src.home, "media/preferences.json", "{}");
    for left in [
        "media/jobs/pic.json",
        "media/tmp/frame.png",
        "media/outputs/.lock/x",
        "media/outputs/.stage-1/0.png",
        "media/outputs/pic/notes.txt",
        "media/owners/removed-long-ago.json",
        "media/owners/pic.json.1.tmp",
    ] {
        write(&src.home, left, "left");
    }
    let report = archive(&src, &out, false).unwrap();
    assert_eq!(report.media.state, State::Included);
    assert_eq!(
        (
            report.media.items,
            report.media.gone,
            report.media.unreadable
        ),
        (2, 0, 0)
    );
    assert_eq!(survey(&src.home.join("media")), report.media);
    let manifest = verify(&out).unwrap();
    assert_eq!(manifest.schema, "plur1bus.backup/3");
    assert_eq!(said(&manifest), "included");

    apply(&dst, &out).unwrap();
    assert_eq!(
        files(&dst.home.join("media")),
        [
            "outputs/.upload-index/voice.json",
            "outputs/.uploads/voice/0.ogg",
            "outputs/.uploads/voice/manifest.json",
            "outputs/pic/0.png",
            "outputs/pic/manifest.json",
            "owners/pic.json",
            "owners/voice.json",
            "preferences.json",
        ]
    );
    assert_eq!(
        read(&dst.home, "media/outputs/pic/0.png").as_deref(),
        Some("picture")
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for path in ["media", "media/outputs/pic", "media/outputs/pic/0.png"] {
            let mode = fs::metadata(dst.home.join(path)).unwrap().permissions();
            assert_eq!(mode.mode() & 0o077, 0, "{path}");
        }
    }
}

/// The media that are there are replaced as a whole, jobs included: a job without its owner breaks the list of jobs.
#[test]
fn the_replaced_media_are_kept() {
    let (_d, src, dst, out) = homes();
    made(&src.home, "pic", "picture");
    archive(&src, &out, false).unwrap();
    made(&dst.home, "later", "later");
    write(&dst.home, "media/jobs/later.json", "{}");
    let report = apply(&dst, &out).unwrap();
    assert!(files(&dst.home.join("media"))
        .iter()
        .all(|f| f.contains("pic")));
    let pre = PathBuf::from(report.pre_restore.unwrap());
    assert_eq!(files(&pre.join("media")).len(), 4);
}

/// Nothing there, or not wanted: format 2, which earlier versions read, and the media of the other home stay. The
/// archive says which of the two it was.
#[test]
fn an_archive_without_media_leaves_those_that_are_there() {
    for no_media in [false, true] {
        let (_d, src, dst, out) = homes();
        if no_media {
            made(&src.home, "pic", "picture");
        } else {
            write(&src.home, "media/jobs/pic.json", "{}");
            write(&src.home, "media/preferences.json", "{}");
        }
        let report = archive(&src, &out, no_media).unwrap();
        let manifest = verify(&out).unwrap();
        assert_eq!(manifest.schema, "plur1bus.backup/2");
        assert!(!manifest.units.iter().any(|u| u.target == MEDIA));
        assert!(!manifest.absent.iter().any(|a| a == MEDIA));
        let (state, word, notice) = if no_media {
            (State::LeftOut, "left-out", "without the media")
        } else {
            (State::None, "none-recorded", "there are no media")
        };
        assert_eq!((report.media.state, said(&manifest)), (state, word));
        assert_eq!(report.media.items, usize::from(no_media));

        made(&dst.home, "here", "here");
        let before = files(&dst.home.join("media"));
        let restored = apply(&dst, &out).unwrap();
        assert_eq!(files(&dst.home.join("media")), before);
        assert!(restored.removed.is_empty());
        assert!(
            restored.notices[0].contains(notice),
            "{:?}",
            restored.notices
        );
    }
}

/// The places no archive has are named if they hold something, in the report, in the archive and by a restore.
#[test]
fn what_no_archive_has_is_named() {
    let (_d, src, dst, out) = homes();
    fs::create_dir_all(src.home.join("data/ext/quiet")).unwrap();
    write(&src.home, "mcp/crm/1.0.0/x", "x");
    let report = archive(&src, &out, false).unwrap();
    assert_eq!(report.not_archived, ["mcp"]);
    assert!(report.skipped.is_empty());
    assert_eq!(verify(&out).unwrap().not_archived(), ["mcp"]);
    let said = apply(&dst, &out).unwrap().notices.join("\n");
    assert!(said.contains("not in the archive: mcp") && said.contains("again"));
    assert!(!said.contains("crm"));

    write(&src.home, "data/ext/quiet/notes.db", "x");
    fs::remove_file(&out).unwrap();
    archive(&src, &out, false).unwrap();
    assert_eq!(verify(&out).unwrap().not_archived(), ["data/ext", "mcp"]);
}

#[test]
fn a_restore_says_that_old_media_will_not_last() {
    let (_d, src, _, out) = homes();
    made(&src.home, "pic", "picture");
    archive(&src, &out, false).unwrap();
    let manifest = verify(&out).unwrap();
    let after = |days| notices(&manifest, manifest.created_at_ms + days * DAY_MS);
    assert!(after(29).is_empty());
    assert!(after(30)[0].contains("30 days"));
}

fn hard(from: &Path, to: &Path) -> io::Result<()> {
    fs::hard_link(from, to)
}

/// The staged files are the same files, so media need no room twice; where there are no links, they are copied. Neither
/// touches the original.
#[test]
fn media_are_linked_and_copied_where_that_is_refused() {
    let refuse = |_: &Path, _: &Path| Err(io::Error::from(io::ErrorKind::CrossesDevices));
    let links: [(Link, bool); 2] = [(&hard, true), (&refuse, false)];
    for (link, same) in links {
        let d = tempfile::tempdir().unwrap();
        made(d.path(), "pic", "picture");
        sent(d.path(), "voice", "attachment");
        let (live, to) = (d.path().join("media"), d.path().join("stage"));
        let before = files(&live);
        let media = stage(&live, &to, link).unwrap();
        assert_eq!((media.items, media.unreadable), (2, 0));
        for path in ["outputs/pic/0.png", "outputs/.uploads/voice/0.ogg"] {
            assert_eq!(read(&live, path), read(&to, path));
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                let ino = |p: PathBuf| fs::metadata(p).unwrap().ino();
                assert_eq!(ino(live.join(path)) == ino(to.join(path)), same, "{path}");
            }
        }
        // The records are replaced while the core works, so they are always copies.
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let owner = fs::metadata(live.join("owners/pic.json")).unwrap();
            assert_eq!(owner.nlink(), 1);
        }
        let _ = same;
        fs::remove_dir_all(&to).unwrap();
        assert_eq!(files(&live), before);
        assert_eq!(read(&live, "outputs/pic/0.png").as_deref(), Some("picture"));
    }
}

/// The core removes a medium while it is read. That is no error, and no half of it is in the archive.
#[test]
fn a_medium_that_goes_meanwhile_is_counted_as_gone() {
    let d = tempfile::tempdir().unwrap();
    for id in ["a", "b", "c"] {
        made(d.path(), id, "picture");
    }
    let live = d.path().join("media");
    let calls = RefCell::new(0);
    let link = |from: &Path, to: &Path| {
        *calls.borrow_mut() += 1;
        // The second file of `b`: its first is staged already.
        if from.ends_with("b/0.png") {
            fs::remove_dir_all(from.parent().unwrap())?;
        }
        fs::hard_link(from, to)
    };
    let to = d.path().join("stage");
    let media = stage(&live, &to, &link).unwrap();
    assert_eq!((media.items, media.gone, media.unreadable), (2, 1, 0));
    assert_eq!(*calls.borrow(), 6);
    assert!(!to.join("outputs/b").exists() && !to.join("owners/b.json").exists());
}

/// Damaged media, and everything that is a link: not in the archive, counted, and nothing else is held back.
#[test]
fn what_cannot_be_read_is_counted_and_holds_nothing_else_back() {
    type Damage = fn(&Path);
    let damages: &[(&str, Damage)] = &[
        ("no manifest", |dir| {
            fs::remove_file(dir.join("manifest.json")).unwrap()
        }),
        ("no picture", |dir| {
            fs::remove_file(dir.join("0.png")).unwrap()
        }),
        ("another size", |dir| {
            fs::write(dir.join("0.png"), "longer than it was").unwrap()
        }),
        ("no JSON", |dir| {
            fs::write(dir.join("manifest.json"), "{").unwrap()
        }),
        ("no files", |dir| {
            fs::write(dir.join("manifest.json"), r#"{"files":[]}"#).unwrap()
        }),
        ("a file outside", |dir| {
            fs::write(dir.join("../outside"), "secret").unwrap();
            fs::write(
                dir.join("manifest.json"),
                r#"{"files":[{"path":"../outside","bytes":6}]}"#,
            )
            .unwrap()
        }),
        #[cfg(unix)]
        ("a linked picture", |dir| {
            fs::write(dir.join("../outside"), "picture").unwrap();
            fs::remove_file(dir.join("0.png")).unwrap();
            std::os::unix::fs::symlink("../outside", dir.join("0.png")).unwrap()
        }),
        #[cfg(unix)]
        ("a linked directory", |dir| {
            let away = dir.parent().unwrap().join(".away");
            fs::rename(dir, &away).unwrap();
            std::os::unix::fs::symlink(&away, dir).unwrap()
        }),
    ];
    for (what, damage) in damages {
        let (_d, src, _, out) = homes();
        made(&src.home, "good", "picture");
        made(&src.home, "bad", "picture");
        damage(&src.home.join("media/outputs/bad"));
        let report = archive(&src, &out, false).unwrap();
        assert_eq!(
            (
                report.media.items,
                report.media.gone,
                report.media.unreadable
            ),
            (1, 0, 1),
            "{what}"
        );
        assert_eq!(survey(&src.home.join("media")).unreadable, 1, "{what}");
        let manifest = verify(&out).unwrap();
        assert!(
            !manifest
                .files
                .iter()
                .any(|f| f.path.contains("bad") || f.path.contains("outside")),
            "{what}"
        );
        assert!(manifest
            .files
            .iter()
            .any(|f| f.path == "media/outputs/good/0.png"));
    }
}

/// A link in the place of `media` or of a directory in it is never followed.
#[cfg(unix)]
#[test]
fn linked_directories_are_not_followed() {
    use std::os::unix::fs::symlink;
    for (linked, state) in [
        ("media", State::Link),
        ("media/outputs", State::None),
        ("media/outputs/.uploads", State::Included),
        ("media/owners", State::Included),
    ] {
        let (d, src, dst, out) = homes();
        made(&src.home, "pic", "picture");
        sent(&src.home, "voice", "attachment");
        let (path, away) = (src.home.join(linked), d.path().join("away"));
        fs::rename(&path, &away).unwrap();
        symlink(&away, &path).unwrap();
        let report = archive(&src, &out, false).unwrap();
        assert_eq!(report.media.state, state, "{linked}");
        assert_eq!(
            report.media.unreadable,
            usize::from(state != State::Link),
            "{linked}"
        );
        // Where the media of the other home are a link, the link is moved aside and what it names stays.
        fs::create_dir_all(&dst.home).unwrap();
        let theirs = d.path().join("theirs");
        write(&theirs, "x", "x");
        symlink(&theirs, dst.home.join("media")).unwrap();
        apply(&dst, &out).unwrap();
        assert_eq!(files(&theirs), ["x"]);
    }
}

/// Too little room: refused before anything is written there, and nothing half is left.
#[test]
fn too_little_room_is_refused_and_leaves_nothing() {
    let (d, src, dst, out) = homes();
    made(&src.home, "pic", "picture");
    let room = |bytes| space::FREE.set(bytes);
    room(Some(10));
    let refused = archive(&src, &out, false).err().unwrap();
    assert_eq!(refused.reason, "insufficient-disk");
    assert!(refused.detail.contains("--no-media"));
    assert_eq!(refused.code().0, "E_STORAGE");
    assert!(files(&src.home.join("backups")).is_empty());
    assert_eq!(fs::read_dir(src.home.join("backups")).unwrap().count(), 0);
    assert_eq!(fs::read_dir(d.path()).unwrap().count(), 1);
    // Without the media there is room enough.
    archive(&src, &out, true).unwrap();
    fs::remove_file(&out).unwrap();
    // Where nothing can be linked, the staging directory needs the room as well.
    let refuse = |_: &Path, _: &Path| Err(io::Error::from(io::ErrorKind::Unsupported));
    room(Some(3));
    let staged = stage(&src.home.join("media"), &d.path().join("stage"), &refuse);
    assert_eq!(staged.unwrap_err().reason, "insufficient-disk");

    room(None);
    archive(&src, &out, false).unwrap();
    made(&dst.home, "here", "here");
    let before = files(&dst.home.join("media"));
    room(Some(20));
    assert_eq!(apply(&dst, &out).unwrap_err().reason, "insufficient-disk");
    assert_eq!(files(&dst.home.join("media")), before);
    assert!(!fs::read_dir(&dst.home).unwrap().any(|e| e
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with(".restore-")));
    room(None);
    apply(&dst, &out).unwrap();
}
