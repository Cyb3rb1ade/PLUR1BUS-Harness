//! `<home>/media` in a backup: pictures and videos that were made, and attachments that came through a channel.
//!
//! Only what somebody would miss is taken: `outputs/<id>/` and `outputs/.uploads/<id>/` with the files their own
//! `manifest.json` names, the record of whose they are (`owners/<id>.json`) and `preferences.json`. The jobs (prompts and
//! copies of the reference pictures), ffmpeg's `tmp/`, the store's lock and its unfinished `.stage-*` stay out.
//!
//! **Hard links.** Media can be large, and a second copy of them on the same volume only to read it once is waste. A
//! link is safe here because the store never changes a published file in place (`packages/media/src/store.ts`): `put`,
//! `putVideo` and `putUploaded` write into `.stage-<uuid>/` with `wx` and publish the directory by one `rename`; after
//! that there are only reads and `rm`. A link whose source is removed keeps the bytes. The small records are replaced by
//! `rename` (`atomicJson`), but they are copied all the same: nothing is saved by a link.
//!
//! The core goes on working meanwhile and removes media after 30 days or on request. What goes while it is read is
//! counted as gone and is no error. What stays and cannot be read is counted as unreadable: it holds nothing else back,
//! and whoever wants to delete the original (`uninstall --purge`) has to know. No name of a medium is reported.
use super::manifest::{Manifest, MEDIA, NOT_ARCHIVED};
use super::{space, BackupError};
use serde::Serialize;
use serde_json::Value;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How long the core keeps a medium after it was made (`MEDIA_OUTPUT_RETENTION_MS`, `packages/core/src/media-output-store.ts`).
const KEPT_MS: u64 = 30 * 24 * 60 * 60 * 1000;
/// A manifest larger than this is none that the store wrote.
const MAX_MANIFEST_BYTES: u64 = 16 * 1024 * 1024;

const NO_MEDIA_HINT: &str =
    "Make room, choose another place with --out, or leave the media out with --no-media";

#[derive(Serialize, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    /// There are none.
    #[default]
    None,
    Included,
    /// There are some, and the user did not want them in the archive.
    LeftOut,
    /// `media` is a link or no directory. Links are never followed.
    Link,
}

/// What a home has, or what an archive got of it. Numbers only.
#[derive(Serialize, Debug, Clone, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Media {
    pub state: State,
    pub items: usize,
    pub bytes: u64,
    /// Removed by the core while they were read.
    pub gone: usize,
    /// Still there, and not in the archive.
    pub unreadable: usize,
}

impl Media {
    /// `3 images, videos or attachments, 640 bytes`.
    pub fn amount(&self) -> String {
        let what = if self.items == 1 {
            "image, video or attachment"
        } else {
            "images, videos or attachments"
        };
        format!("{} {what}, {} bytes", self.items, self.bytes)
    }
}

/// Why a medium is not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lost {
    Gone,
    Unreadable,
}

impl From<io::Error> for Lost {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::NotFound => Lost::Gone,
            _ => Lost::Unreadable,
        }
    }
}

/// Makes a second name for a file: [`fs::hard_link`], or what a test puts in its place.
pub type Link<'a> = &'a dyn Fn(&Path, &Path) -> io::Result<()>;

/// The size of a regular file. A link is none.
fn regular(path: &Path) -> Result<u64, Lost> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_file() {
        Ok(meta.len())
    } else {
        Err(Lost::Unreadable)
    }
}

/// The names in a real directory. Nothing there is no name; a link in its place is unreadable.
fn names(dir: &Path) -> Result<Vec<String>, Lost> {
    let listed = || -> Result<Vec<String>, Lost> {
        if !fs::symlink_metadata(dir)?.is_dir() {
            return Err(Lost::Unreadable);
        }
        let mut names = Vec::new();
        for entry in fs::read_dir(dir)? {
            names.push(entry?.file_name().to_string_lossy().into_owned());
        }
        names.sort();
        Ok(names)
    };
    match listed() {
        Err(Lost::Gone) => Ok(Vec::new()),
        other => other,
    }
}

/// An id as the store gives it out (`safeId`), so a name can neither leave its directory nor spoil the archive.
fn is_id(name: &str) -> bool {
    (1..=100).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// A file name as the store gives it out: `0.png`, `0.poster.png`.
fn is_file_name(name: &str) -> bool {
    !name.starts_with('.')
        && (1..=100).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}

struct Medium {
    id: String,
    dir: PathBuf,
    upload: bool,
}

/// Every medium of `media`, and how many places could not be looked into.
fn list(media: &Path) -> (Vec<Medium>, usize) {
    let outputs = media.join("outputs");
    let (mut found, mut unreadable) = (Vec::new(), 0);
    for (dir, upload) in [(outputs.clone(), false), (outputs.join(".uploads"), true)] {
        let names = match names(&dir) {
            Ok(names) => names,
            Err(_) => {
                unreadable += 1;
                // Below a link lies what is not ours.
                break;
            }
        };
        for id in names {
            let dir = dir.join(&id);
            let real = fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir());
            if id.starts_with('.') || (!real && regular(&dir).is_ok()) {
                continue; // the store's own, or a stray file that is no medium
            }
            if !is_id(&id) {
                unreadable += 1;
                continue;
            }
            found.push(Medium { id, dir, upload });
        }
    }
    (found, unreadable)
}

/// The files that belong to a medium, with their sizes, `manifest.json` first.
fn files_of(dir: &Path) -> Result<Vec<(String, u64)>, Lost> {
    if !fs::symlink_metadata(dir)?.is_dir() {
        return Err(Lost::Unreadable);
    }
    let path = dir.join("manifest.json");
    let bytes = regular(&path)?;
    if bytes > MAX_MANIFEST_BYTES {
        return Err(Lost::Unreadable);
    }
    let manifest: Value =
        serde_json::from_slice(&fs::read(&path)?).map_err(|_| Lost::Unreadable)?;
    // Made: `files`, a video with its `poster`. Sent: `file`.
    let listed = match (manifest["files"].as_array(), &manifest["file"]) {
        (Some(files), _) => files.iter().flat_map(|f| [f, &f["poster"]]).collect(),
        (None, file) => vec![file],
    };
    let mut files = vec![("manifest.json".to_owned(), bytes)];
    for file in listed.into_iter().filter(|f| !f.is_null()) {
        let (Some(name), Some(bytes)) = (file["path"].as_str(), file["bytes"].as_u64()) else {
            return Err(Lost::Unreadable);
        };
        if !is_file_name(name) || regular(&dir.join(name))? != bytes {
            return Err(Lost::Unreadable);
        }
        files.push((name.to_owned(), bytes));
    }
    if files.len() < 2 {
        return Err(Lost::Unreadable);
    }
    Ok(files)
}

fn state(media: &Path) -> State {
    match fs::symlink_metadata(media) {
        Ok(m) if m.is_dir() => State::Included,
        Ok(_) => State::Link,
        Err(_) => State::None,
    }
}

/// What `media` holds, without writing anything: for a plan.
pub fn survey(media: &Path) -> Media {
    let state = state(media);
    if state != State::Included {
        return Media {
            state,
            ..Media::default()
        };
    }
    let (found, unreadable) = list(media);
    let mut all = Media {
        unreadable,
        ..Media::default()
    };
    for medium in &found {
        match files_of(&medium.dir) {
            Ok(files) => {
                all.items += 1;
                all.bytes += files.iter().map(|(_, bytes)| bytes).sum::<u64>();
            }
            Err(Lost::Gone) if fs::symlink_metadata(&medium.dir).is_err() => {}
            Err(_) => all.unreadable += 1,
        }
    }
    if all.items > 0 {
        all.state = State::Included;
    }
    all
}

/// Opens a regular file to read it, never through a link.
pub(super) fn open(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    options.open(path)
}

/// Copies exactly `bytes` bytes into a new private file. The outer error is of the archive's side (no room, say), the
/// inner one of the source.
fn copy(from: &Path, to: &Path, bytes: u64) -> Result<Result<(), Lost>, BackupError> {
    let mut source = match open(from) {
        Ok(file) => file,
        Err(e) => return Ok(Err(e.into())),
    };
    let mut copy = crate::audit::create_private(to, true)?;
    let mut buffer = vec![0; 128 * 1024];
    let mut copied = 0_u64;
    loop {
        let n = match source.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Ok(Err(e.into())),
        };
        copy.write_all(&buffer[..n])?;
        copied += n as u64;
    }
    Ok(if copied == bytes {
        Ok(())
    } else {
        Err(Lost::Unreadable)
    })
}

/// A second name for the file, or a copy where there can be none: another file system, one without links, no right to.
fn link_or_copy(
    from: &Path,
    to: &Path,
    bytes: u64,
    link: Link,
) -> Result<Result<(), Lost>, BackupError> {
    if link(from, to).is_ok() {
        // The name could have been given to something else since it was looked at.
        return Ok(match regular(to) {
            Ok(linked) if linked == bytes => Ok(()),
            _ => Err(Lost::Unreadable),
        });
    }
    match regular(from) {
        Ok(_) => {}
        Err(lost) => return Ok(Err(lost)),
    }
    if let Some(dir) = to.parent() {
        space::require(dir, bytes, NO_MEDIA_HINT)?;
    }
    copy(from, to, bytes)
}

/// All of a medium or nothing of it.
fn take(from: &Path, to: &Path, link: Link) -> Result<Result<u64, Lost>, BackupError> {
    let files = match files_of(from) {
        Ok(files) => files,
        Err(lost) => return Ok(Err(lost)),
    };
    fs::create_dir_all(to)?;
    for (name, bytes) in &files {
        if let Err(lost) = link_or_copy(&from.join(name), &to.join(name), *bytes, link)? {
            fs::remove_dir_all(to)?;
            return Ok(Err(lost));
        }
    }
    Ok(Ok(files.iter().map(|(_, bytes)| bytes).sum()))
}

/// One of the small records beside the media.
fn note(media: &Path, to: &Path, path: &str) -> Result<Result<(), Lost>, BackupError> {
    let (from, to) = (media.join(path), to.join(path));
    let bytes = match regular(&from) {
        Ok(bytes) => bytes,
        Err(lost) => return Ok(Err(lost)),
    };
    if let Some(dir) = to.parent() {
        fs::create_dir_all(dir)?;
    }
    let copied = copy(&from, &to, bytes)?;
    if copied.is_err() {
        let _ = fs::remove_file(&to);
    }
    Ok(copied)
}

/// Puts what `media` holds into the staging directory `to`. `to` is there afterwards only if the state is
/// [`State::Included`].
pub fn stage(media: &Path, to: &Path, link: Link) -> Result<Media, BackupError> {
    let state = state(media);
    if state != State::Included {
        return Ok(Media {
            state,
            ..Media::default()
        });
    }
    let (found, unreadable) = list(media);
    let mut all = Media {
        unreadable,
        ..Media::default()
    };
    let mut taken = Vec::new();
    let mut half = Vec::new();
    for medium in found {
        let below = if medium.upload {
            "outputs/.uploads"
        } else {
            "outputs"
        };
        match take(&medium.dir, &to.join(below).join(&medium.id), link)? {
            Ok(bytes) => {
                all.items += 1;
                all.bytes += bytes;
                taken.push(medium);
            }
            Err(Lost::Gone) => half.push(medium.dir),
            Err(Lost::Unreadable) => all.unreadable += 1,
        }
    }
    // After the media: a new one gets its owner last, and one that is removed loses it first.
    let owners = !matches!(names(&media.join("owners")), Err(Lost::Unreadable));
    if !owners && !taken.is_empty() {
        all.unreadable += 1;
    }
    for medium in &taken {
        if medium.upload {
            // Only counts bytes, and the store makes a missing one again.
            let _ = note(
                media,
                to,
                &format!("outputs/.upload-index/{}.json", medium.id),
            )?;
        }
        if owners {
            let owner = note(media, to, &format!("owners/{}.json", medium.id))?;
            all.unreadable += usize::from(owner == Err(Lost::Unreadable));
        }
    }
    if taken.is_empty() {
        // A unit without media would move those of the other home aside.
        let _ = fs::remove_dir_all(to);
    } else {
        all.state = State::Included;
        let preferences = note(media, to, "preferences.json")?;
        all.unreadable += usize::from(preferences == Err(Lost::Unreadable));
    }
    let (gone, damaged) = settle(half);
    all.gone += gone;
    all.unreadable += damaged;
    Ok(all)
}

/// Of the media that lacked a file, how many are gone and how many are damaged: whoever removes one takes away its files
/// before its directory, so a moment decides.
fn settle(mut half: Vec<PathBuf>) -> (usize, usize) {
    let all = half.len();
    for pause in [0, 50, 200, 750] {
        std::thread::sleep(Duration::from_millis(pause));
        half.retain(|dir| fs::symlink_metadata(dir).is_ok());
        if half.is_empty() {
            break;
        }
    }
    (all - half.len(), half.len())
}

/// Refuses before the archive is begun if its volume cannot even hold the media. They are compressed already, so they
/// need the room they have. How small the rest gets is known only afterwards; if it does not fit, the write fails, and
/// the unfinished archive goes.
pub fn require_room(out: &Path, media: &Media) -> Result<(), BackupError> {
    if media.state != State::Included {
        return Ok(());
    }
    let dir = match out.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    space::require(dir, media.bytes, NO_MEDIA_HINT)
}

/// Which of [`NOT_ARCHIVED`] this home has something in.
pub fn not_archived(home: &Path) -> Vec<&'static str> {
    fn holds(path: &Path) -> bool {
        match fs::symlink_metadata(path) {
            Ok(m) if m.is_dir() => match fs::read_dir(path) {
                Ok(mut dir) => dir.any(|e| e.map_or(true, |e| holds(&e.path()))),
                Err(_) => true,
            },
            Ok(_) => true,
            Err(_) => false,
        }
    }
    NOT_ARCHIVED
        .iter()
        .copied()
        .filter(|name| holds(&name.split('/').fold(home.to_path_buf(), |p, s| p.join(s))))
        .collect()
}

/// What an archive says about media, in the words of `--json`.
pub fn said(manifest: &Manifest) -> &'static str {
    if manifest.units.iter().any(|u| u.target == MEDIA) {
        "included"
    } else if manifest.skipped.iter().any(|s| s == MEDIA) {
        "left-out"
    } else {
        "none-recorded"
    }
}

/// What somebody should know who relies on this archive: what is not in it, and what will not last.
pub fn notices(manifest: &Manifest, now_ms: u64) -> Vec<String> {
    let mut notices = Vec::new();
    match said(manifest) {
        "included" => {
            if now_ms.saturating_sub(manifest.created_at_ms) >= KEPT_MS {
                notices.push("the media in this archive are more than 30 days old: the core removes them when it starts after a restore, unless you copy them elsewhere first".to_owned());
            }
        }
        "left-out" => notices.push(
            "this archive was made without the media of its home: images, videos and attachments are not in it. A restore leaves those that are there"
                .to_owned(),
        ),
        _ => notices.push(
            "there are no media in this archive: its home had none, or an earlier version made it, which saves neither media nor data/ext and mcp and does not say so. A restore leaves those that are there"
                .to_owned(),
        ),
    }
    let missing = manifest.not_archived();
    if !missing.is_empty() {
        notices.push(not_archived_notice(&missing));
    }
    notices
}

/// The sentence about the places no archive has.
pub fn not_archived_notice(places: &[&str]) -> String {
    let mut text = format!("not in the archive: {}", places.join(", "));
    if places.contains(&"data/ext") {
        text.push_str(". Copy data/ext, the own data of your extensions, yourself, or make a backup that has them");
    }
    if places.contains(&"mcp") {
        text.push_str(". Install MCP packages again on a new computer");
    }
    text
}

#[cfg(test)]
#[path = "media_tests.rs"]
mod tests;
