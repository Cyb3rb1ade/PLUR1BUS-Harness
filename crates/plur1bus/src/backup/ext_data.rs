//! `<home>/data/ext` in a backup: what the extensions keep for themselves (`ctx.dataDir`, `P1X_DATA`).
//!
//! Nobody but the extension knows the form, and nobody can get the data anywhere else. So all files are taken as they
//! are, with three exceptions. An SQLite database is copied through SQLite, because its files alone can be halves of a
//! write. Links and special files stay out. No file is executable afterwards: data are no programs.
//!
//! Extensions go on working meanwhile, and this is not worth stopping them: a file that only grows is taken as long as it
//! was at the beginning. What keeps changing otherwise, or cannot be read, is counted, named by its extension and holds
//! nothing else back.
use super::manifest::{Manifest, EXT_DATA, SQLITE_SIDECARS};
use super::media::{self, State};
use super::{space, BackupError};
use rusqlite::backup::{Backup, StepResult};
use rusqlite::{Connection, ErrorCode, OpenFlags};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// **The default**, here and nowhere else: whether an archive has these data if nobody says anything. They can hold
/// tokens that nobody recognizes, and the archive is not encrypted. Without them a move loses them.
pub const BY_DEFAULT: bool = true;

const NO_ROOM_HINT: &str =
    "Make room, or leave the data of the extensions out with --no-extension-data";
/// How long somebody else may hold a database.
const BUSY: Duration = Duration::from_secs(5);

/// What a home has, or what an archive got of it. No name of a file.
#[derive(Serialize, Debug, Clone, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ExtData {
    pub state: State,
    pub extensions: usize,
    pub files: usize,
    pub bytes: u64,
    /// Not in the archive, because they kept changing while they were copied.
    pub changing: usize,
    /// Still there, and not in the archive.
    pub unreadable: usize,
    /// Links and special files. No archive has them.
    pub links: usize,
    /// The extensions of which something is missing for one of these three reasons.
    pub incomplete: BTreeSet<String>,
}

impl ExtData {
    /// `2 extensions, 5 files, 640 bytes`.
    pub fn amount(&self) -> String {
        let s = |n: usize| if n == 1 { "" } else { "s" };
        format!(
            "{} extension{}, {} file{}, {} bytes",
            self.extensions,
            s(self.extensions),
            self.files,
            s(self.files),
            self.bytes
        )
    }

    /// Files that the archive should have and has not.
    pub fn lost(&self) -> usize {
        self.changing + self.unreadable
    }

    fn take(&mut self, extension: &str, seen: &mut BTreeSet<String>, taken: Result<u64, Lost>) {
        match taken {
            Ok(bytes) => {
                self.files += 1;
                self.bytes += bytes;
                seen.insert(extension.to_owned());
                return;
            }
            Err(Lost::Gone) => return,
            Err(Lost::Changing) => self.changing += 1,
            Err(Lost::Unreadable) => self.unreadable += 1,
            Err(Lost::Link) => self.links += 1,
        }
        self.incomplete.insert(extension.to_owned());
    }
}

/// Why a file is not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lost {
    Gone,
    Changing,
    Unreadable,
    Link,
}

impl From<io::Error> for Lost {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::NotFound => Lost::Gone,
            _ => Lost::Unreadable,
        }
    }
}

/// A place in the data: its path in the archive, where it lies, and its size if it is a file to take. A folder has none.
type See<'a> = &'a mut dyn FnMut(&str, &Path, Result<Option<u64>, Lost>) -> Result<(), BackupError>;
/// Takes such a place, and says how large the copy of a file is.
type Copy<'a> =
    &'a mut dyn FnMut(&str, &Path, Option<u64>) -> Result<Result<u64, Lost>, BackupError>;

/// Every folder and file below `dir`, which is `rel` in the archive.
fn walk(dir: &Path, rel: &str, see: See) -> Result<(), BackupError> {
    let listed = fs::read_dir(dir).and_then(Iterator::collect::<io::Result<Vec<_>>>);
    let mut entries = match listed {
        Ok(entries) => entries,
        Err(e) => return see(rel, dir, Err(e.into())),
    };
    entries.sort_by_key(fs::DirEntry::file_name);
    let names: BTreeSet<_> = entries.iter().map(fs::DirEntry::file_name).collect();
    for entry in &entries {
        let path = entry.path();
        let name = entry.file_name();
        let below = format!("{rel}/{}", name.to_string_lossy());
        // Not every name can be in an archive that is the same on every system.
        let Some(name) = name.to_str().filter(|_| super::manifest::safe_rel(&below)) else {
            see(&below, &path, Err(Lost::Unreadable))?;
            continue;
        };
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e) => {
                see(&below, &path, Err(e.into()))?;
                continue;
            }
        };
        let beside = SQLITE_SIDECARS
            .iter()
            .find_map(|end| name.strip_suffix(end));
        let beside = beside.filter(|database| names.contains(std::ffi::OsStr::new(database)));
        if meta.is_dir() {
            see(&below, &path, Ok(None))?;
            walk(&path, &below, see)?;
        } else if !meta.is_file() {
            see(&below, &path, Err(Lost::Link))?;
        } else if !beside.is_some_and(|database| is_database(&dir.join(database))) {
            see(&below, &path, Ok(Some(meta.len())))?;
        }
    }
    Ok(())
}

fn is_database(path: &Path) -> bool {
    let mut head = [0; 16];
    let read = media::open(path).and_then(|mut file| file.read_exact(&mut head));
    read.is_ok() && &head == b"SQLite format 3\0"
}

/// The extension a path in the archive belongs to.
fn extension(path: &str) -> &str {
    let below = path.strip_prefix(EXT_DATA).unwrap_or(path);
    let below = below.trim_start_matches('/');
    below.split('/').next().unwrap_or(below)
}

/// Links are never followed, neither here nor in the place of `data`.
fn state(home: &Path) -> State {
    let mut at = home.to_path_buf();
    for name in EXT_DATA.split('/') {
        at.push(name);
        match fs::symlink_metadata(&at) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return State::Link,
            Err(_) => return State::None,
        }
    }
    State::Included
}

/// Looks at everything and lets `copy` say what became of each file.
fn all(home: &Path, copy: Copy) -> Result<ExtData, BackupError> {
    let mut all = ExtData {
        state: state(home),
        ..ExtData::default()
    };
    if all.state != State::Included {
        return Ok(all);
    }
    let mut seen = BTreeSet::new();
    let root = home.join("data").join("ext");
    walk(&root, EXT_DATA, &mut |rel, path, found| {
        let taken = match found {
            Ok(None) => return copy(rel, path, None).map(drop),
            Ok(size) => copy(rel, path, size)?,
            Err(lost) => Err(lost),
        };
        all.take(extension(rel), &mut seen, taken);
        Ok(())
    })?;
    all.extensions = seen.len();
    if all.files == 0 {
        // Every installation makes an empty folder. A unit with nothing in it would move the data of the other home aside.
        all.state = State::None;
    }
    Ok(all)
}

/// What there is, without writing anything: for a plan.
pub fn survey(home: &Path) -> ExtData {
    all(home, &mut |_, _, size| Ok(Ok(size.unwrap_or(0)))).unwrap_or_default()
}

/// The same for somebody who does not want them in the archive.
pub fn left_out(home: &Path) -> ExtData {
    let mut data = survey(home);
    if data.state == State::Included {
        data.state = State::LeftOut;
    }
    data
}

/// Puts the data into the staging directory `stage`. They are there afterwards only if the state is
/// [`State::Included`].
pub fn stage(home: &Path, stage: &Path) -> Result<ExtData, BackupError> {
    space::require(stage, survey(home).bytes, NO_ROOM_HINT)?;
    let data = all(home, &mut |rel, from, size| {
        let to = rel
            .split('/')
            .fold(stage.to_path_buf(), |at, name| at.join(name));
        if size.is_none() {
            fs::create_dir_all(&to)?;
            return Ok(Ok(0));
        }
        if let Some(dir) = to.parent() {
            fs::create_dir_all(dir)?;
        }
        let taken = if is_database(from) {
            copy_database(from, &to)?
        } else {
            copy_file(from, &to)?
        };
        if taken.is_err() {
            let _ = fs::remove_file(&to);
        }
        Ok(taken)
    })?;
    if data.state != State::Included {
        let _ = fs::remove_dir_all(stage.join("data"));
    }
    Ok(data)
}

/// What an extension does in a test whenever a file was read.
#[cfg(test)]
type Act = Box<dyn Fn(&Path)>;
#[cfg(test)]
thread_local! {
    static MEANWHILE: std::cell::RefCell<Option<Act>> = const { std::cell::RefCell::new(None) };
}

/// Copies a file as it was at one moment. The outer error is of the archive's side, the inner one of the source.
fn copy_file(from: &Path, to: &Path) -> Result<Result<u64, Lost>, BackupError> {
    for pause in [0, 50, 200] {
        std::thread::sleep(Duration::from_millis(pause));
        // The open file: another one that takes its name meanwhile does not matter.
        let opened = media::open(from).and_then(|file| Ok((file.metadata()?, file)));
        let (before, mut file) = match opened {
            Ok(opened) => opened,
            Err(e) => return Ok(Err(e.into())),
        };
        let mut copy = crate::audit::create_private(to, true)?;
        let digest = match read(&mut file, before.len(), &mut copy)? {
            Ok(digest) => digest,
            Err(lost) => return Ok(Err(lost)),
        };
        #[cfg(test)]
        MEANWHILE.with_borrow(|act| act.iter().for_each(|act| act(from)));
        let after = match file.metadata() {
            Ok(after) => after,
            Err(e) => return Ok(Err(e.into())),
        };
        let same = before.len() == after.len() && before.modified().ok() == after.modified().ok();
        // Two writes in a row can have the same time.
        let age = before.modified().ok().and_then(|at| at.elapsed().ok());
        let settled = age.is_some_and(|age| age > Duration::from_secs(2));
        if digest.is_some() && same && settled {
            return Ok(Ok(before.len()));
        }
        // It did not change or only grew if it still begins with what was copied.
        let again = file.rewind().map_err(Lost::from);
        let again = again.map(|()| read(&mut file, before.len(), &mut io::sink()));
        if let (Some(digest), Ok(again)) = (digest, again) {
            if again? == Ok(Some(digest)) {
                return Ok(Ok(before.len()));
            }
        }
    }
    Ok(Err(Lost::Changing))
}

/// `None` if there are fewer bytes than there should be.
type Digested = Result<Option<[u8; 32]>, Lost>;

/// The digest of the first `bytes` bytes, which go into `to`.
fn read(from: &mut fs::File, bytes: u64, to: &mut dyn Write) -> Result<Digested, BackupError> {
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 128 * 1024];
    let mut left = bytes;
    while left > 0 {
        let most = usize::try_from(left).map_or(buffer.len(), |left| left.min(buffer.len()));
        let n = match from.read(&mut buffer[..most]) {
            Ok(0) => return Ok(Ok(None)),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Ok(Err(e.into())),
        };
        hash.update(&buffer[..n]);
        to.write_all(&buffer[..n])?;
        left -= n as u64;
    }
    Ok(Ok(Some(hash.finalize().into())))
}

fn beside(database: &Path, end: &str) -> PathBuf {
    let mut name = database.as_os_str().to_owned();
    name.push(end);
    PathBuf::from(name)
}

/// Copies a database as it was after its last whole write, with what still lies in its `-wal`. The extension can go on
/// writing, and nothing changes in its folder: SQLite would leave a `-shm` and a `-wal` beside a database that nobody
/// has open.
fn copy_database(from: &Path, to: &Path) -> Result<Result<u64, Lost>, BackupError> {
    let open = fs::symlink_metadata(beside(from, "-shm")).is_ok();
    let ways = if open || !has_wal_mode(from) {
        [through_sqlite, as_it_lies]
    } else {
        [as_it_lies, through_sqlite]
    };
    let mut lost = Lost::Gone;
    for way in ways {
        drop(crate::audit::create_private(to, true)?);
        let copied = way(from, to);
        for end in SQLITE_SIDECARS {
            let _ = fs::remove_file(beside(to, end));
        }
        match copied? {
            Ok(()) => return Ok(Ok(fs::metadata(to)?.len())),
            Err(why) => lost = why,
        }
    }
    Ok(Err(lost))
}

/// Two bytes of the header say it.
fn has_wal_mode(database: &Path) -> bool {
    let mut head = [0; 20];
    let read = media::open(database).and_then(|mut file| file.read_exact(&mut head));
    read.is_ok() && head[18] == 2
}

/// Whose fault it is that a database cannot be copied.
fn fault(from: &Path, e: &rusqlite::Error) -> Result<Lost, BackupError> {
    match e.sqlite_error_code() {
        Some(ErrorCode::DiskFull) => Err(BackupError::new(
            "insufficient-disk",
            format!("no room for a copy of a database; nothing was changed. {NO_ROOM_HINT}"),
        )),
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => Ok(Lost::Changing),
        _ if fs::symlink_metadata(from).is_err() => Ok(Lost::Gone),
        _ => Ok(Lost::Unreadable),
    }
}

/// With the locks of SQLite, for a database in use.
fn through_sqlite(from: &Path, to: &Path) -> Result<Result<(), Lost>, BackupError> {
    let copied = (|| -> rusqlite::Result<bool> {
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let source = Connection::open_with_flags(from, flags)?;
        source.busy_timeout(BUSY)?;
        let mut copy = Connection::open(to)?;
        let backup = Backup::new(&source, &mut copy)?;
        let until = Instant::now() + BUSY;
        loop {
            // All at once: page by page it would begin again after every write.
            match backup.step(-1)? {
                StepResult::Done => return Ok(true),
                StepResult::Busy | StepResult::Locked if Instant::now() >= until => {
                    return Ok(false)
                }
                _ => std::thread::sleep(Duration::from_millis(50)),
            }
        }
    })();
    match copied {
        Ok(true) => Ok(Ok(())),
        Ok(false) => Ok(Err(Lost::Changing)),
        Err(e) => fault(from, &e).map(Err),
    }
}

/// The files of a database while none of them changes. That is what a killed extension would leave behind, and SQLite
/// repairs it in the copy.
fn as_it_lies(from: &Path, to: &Path) -> Result<Result<(), Lost>, BackupError> {
    const PARTS: [&str; 3] = ["", "-wal", "-journal"];
    let now = || {
        PARTS.map(|end| {
            let meta = fs::symlink_metadata(beside(from, end)).ok()?;
            Some((meta.len(), meta.modified().ok()))
        })
    };
    let mut lost = Lost::Changing;
    for pause in [0, 50, 200] {
        std::thread::sleep(Duration::from_millis(pause));
        let before = now();
        let mut whole = true;
        for (end, part) in PARTS.iter().zip(&before) {
            let copy = beside(to, end);
            if part.is_none() {
                let _ = fs::remove_file(&copy);
            } else if let Err(why) = copy_file(&beside(from, end), &copy)? {
                lost = why;
                whole = false;
            }
        }
        if !whole || now() != before {
            continue;
        }
        let repaired = (|| -> rusqlite::Result<()> {
            let copy = Connection::open(to)?;
            copy.query_row("SELECT count(*) FROM sqlite_schema", [], |_| Ok(()))?;
            copy.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
        })();
        return match repaired {
            Ok(()) => Ok(Ok(())),
            Err(e) => fault(from, &e).map(Err),
        };
    }
    Ok(Err(lost))
}

/// What an archive says about these data, in the words of `--json`.
pub fn said(manifest: &Manifest) -> &'static str {
    if manifest.units.iter().any(|unit| unit.target == EXT_DATA) {
        "included"
    } else if manifest.skipped.iter().any(|place| place == EXT_DATA) {
        "left-out"
    } else {
        "none-recorded"
    }
}

/// What a file system does with names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Names {
    /// Only those that Windows allows.
    pub windows: bool,
    /// `A` and `a` are the same.
    pub fold: bool,
}

impl Names {
    /// Those of the volume of `home`.
    pub fn at(home: &Path) -> Self {
        let usual = cfg!(any(windows, target_os = "macos"));
        Names {
            windows: cfg!(windows),
            fold: folds(home).unwrap_or(usual),
        }
    }
}

/// Whether `dir` is there under its name in the other case as well. `None` if that says nothing.
fn folds(dir: &Path) -> Option<bool> {
    let name = dir.file_name()?.to_str()?;
    let other: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_lowercase() {
                c.to_ascii_uppercase()
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect();
    let here = fs::metadata(dir).ok().filter(|_| other != name)?;
    let there = fs::metadata(dir.with_file_name(other)).ok();
    #[cfg(unix)]
    let there = there.filter(|there| {
        use std::os::unix::fs::MetadataExt;
        (there.dev(), there.ino()) == (here.dev(), here.ino())
    });
    #[cfg(not(unix))]
    let _ = here;
    Some(there.is_some())
}

/// Whether Windows can have a file or a folder of this name.
fn windows_allows(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    let stem = stem.to_uppercase();
    let numbered = ["COM", "LPT"].iter().any(|device| {
        let mut rest = stem.strip_prefix(device).unwrap_or_default().chars();
        let number = rest.next();
        number.is_some_and(|c| "123456789\u{b9}\u{b2}\u{b3}".contains(c)) && rest.next().is_none()
    });
    let device = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str());
    let forbidden = |c: char| c < ' ' || "<>:\"/\\|?*".contains(c);
    !name.contains(forbidden) && !name.ends_with(['.', ' ']) && !numbered && !device
}

/// The files and folders of extensions among `paths` that this file system cannot have beside the others. Of two that
/// differ only in case the first one stays, whatever the order of `paths`. One such name must not hold up a restore.
pub fn impossible<'a>(paths: impl Iterator<Item = &'a str>, names: Names) -> BTreeSet<String> {
    let below = |path: &&str| Path::new(path).starts_with(EXT_DATA) && *path != EXT_DATA;
    let paths: BTreeSet<_> = paths.filter(below).collect();
    let mut spelled = std::collections::BTreeMap::new();
    let mut out = BTreeSet::new();
    for path in paths {
        let own = &path[EXT_DATA.len() + 1..];
        let mut fits = !names.windows || own.split('/').all(windows_allows);
        if fits && names.fold {
            // Folders count as well: what lies in `a` cannot lie beside what lies in `A`.
            let ends = own.match_indices('/').map(|(at, _)| at).chain([own.len()]);
            let parts: Vec<_> = ends.map(|end| &own[..end]).collect();
            fits = parts.iter().all(|part| {
                let known = spelled.get(&part.to_lowercase());
                known.is_none_or(|known| known == part)
            });
            if fits {
                spelled.extend(parts.iter().map(|part| (part.to_lowercase(), *part)));
            }
        }
        if !fits {
            out.insert(path.to_owned());
        }
    }
    out
}

/// What a restore says about the files it left out.
pub fn left_behind(files: &BTreeSet<String>) -> Option<String> {
    let names: BTreeSet<_> = files.iter().map(|path| extension(path)).collect();
    let names: Vec<_> = names.into_iter().map(super::approved::shown).collect();
    let what = if files.len() == 1 { "file" } else { "files" };
    (!files.is_empty()).then(|| {
        format!(
            "This computer cannot have the names of {} {what} of extensions, or not beside others that differ only in upper and lower case. They stay in the archive: {}",
            files.len(),
            names.join(", ")
        )
    })
}

/// How an archive names an extension whose data it has only in part.
pub fn skipped(extension: &str) -> String {
    format!("{EXT_DATA}/{extension}")
}

/// What somebody should know who relies on this archive.
pub fn notices(manifest: &Manifest) -> Vec<String> {
    let names = manifest.skipped.iter();
    let names = names.filter_map(|place| place.strip_prefix(EXT_DATA)?.strip_prefix('/'));
    let names: Vec<_> = names.map(super::approved::shown).collect();
    if names.is_empty() {
        return Vec::new();
    }
    vec![format!(
        "the own data of these extensions are not complete in this archive: {}. Links and files that kept changing or could not be read are missing",
        names.join(", ")
    )]
}

#[cfg(test)]
#[path = "ext_data_tests.rs"]
mod tests;
