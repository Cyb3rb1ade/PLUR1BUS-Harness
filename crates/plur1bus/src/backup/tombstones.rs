//! The records of what was forgotten or taken back, in a backup and in a restore (`forgotten.rs` has the rules for their
//! lines).
//!
//! `create` copies the registries beside the store. A restore adds to the ones of the home what the archive knows and
//! replaces nothing. A registry that cannot be read refuses both, before anything changed: going on would bring back what
//! its unreadable part names, and the engine does not start with it either.
//!
//! Inside the store there can be further ones, from when one of its directories was the configured store itself. They
//! come and go with the store, so what the home's own say is added to the staged copy before that is swapped in.
use super::forgotten::{record_of, Record, What, DIR};
use super::manifest::REGISTRY;
use super::BackupError;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

fn damaged(what: impl std::fmt::Display) -> BackupError {
    BackupError::new(
        "tombstones-damaged",
        format!("{what}: it says what was forgotten, and without it that would come back; nothing was changed"),
    )
}

/// The registry `shown` of `agent`, unless it is damaged.
pub fn read(bytes: &[u8], agent: &str, what: What, shown: &str) -> Result<Record, BackupError> {
    Record::read(bytes, agent, what)
        .map_err(|line| damaged(format!("line {line} of {shown} cannot be read")))
}

struct Live {
    path: PathBuf,
    bytes: Vec<u8>,
    record: Record,
}

fn read_file(path: PathBuf, agent: &str, what: What) -> Result<Live, BackupError> {
    let bytes = fs::read(&path)?;
    let record = read(&bytes, agent, what, &path.display().to_string())?;
    Ok(Live {
        path,
        bytes,
        record,
    })
}

fn kind(path: &Path) -> io::Result<Option<fs::FileType>> {
    match fs::symlink_metadata(path) {
        Ok(m) => Ok(Some(m.file_type())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// The registries of one directory. The engine follows no links there, so neither does this.
fn registries(dir: &Path) -> Result<Vec<Live>, BackupError> {
    match kind(dir)? {
        None => return Ok(Vec::new()),
        Some(kind) if kind.is_dir() => {}
        Some(_) => return Err(damaged(format!("{} is no directory", dir.display()))),
    }
    let mut found = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some((agent, what)) = name.to_str().and_then(record_of) else {
            continue; // a lock, a line that was set aside, or what a file manager leaves
        };
        if !entry.file_type()?.is_file() {
            return Err(damaged(format!("{} is no file", entry.path().display())));
        }
        found.push(read_file(entry.path(), agent, what)?);
    }
    found.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(found)
}

/// The registry directories inside a store. Tables hold none.
fn inside(dir: &Path, found: &mut Vec<PathBuf>) -> io::Result<()> {
    if !kind(dir)?.is_some_and(|kind| kind.is_dir()) || dir.join("_versions").is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.file_name().is_some_and(|name| name == DIR) {
            found.push(path);
        } else {
            inside(&path, found)?;
        }
    }
    Ok(())
}

fn below(home: &Path, target: &str) -> PathBuf {
    target.split('/').fold(home.to_path_buf(), |p, s| p.join(s))
}

/// Where the registries of a home lie: beside its store, and inside.
fn places(home: &Path, store_target: &str) -> io::Result<(PathBuf, PathBuf, Vec<PathBuf>)> {
    let store = below(home, store_target);
    let mut older = Vec::new();
    inside(&store, &mut older)?;
    Ok((store.with_file_name(DIR), store, older))
}

/// Refuses a home with a damaged registry. Returns whether it has one beside its store.
pub fn check(home: &Path, store_target: &str) -> Result<bool, BackupError> {
    let (beside, _, older) = places(home, store_target)?;
    for dir in older {
        registries(&dir)?;
    }
    Ok(!registries(&beside)?.is_empty())
}

/// How long `create` waits for a deletion that has begun, once: between its two lines the engine changes one row.
const SETTLE: Duration = Duration::from_secs(1);

/// Copies the registries of `dir` to `to`, without a last line whose writing was interrupted. Returns whether one of
/// them says what was taken back.
pub fn stage(dir: &Path, to: &Path) -> Result<bool, BackupError> {
    fs::create_dir_all(to)?;
    let mut all = registries(dir)?;
    if all.iter().any(|it| it.record.is_open()) {
        // The store was copied before. An attempt without its end would come to nothing where it is restored.
        std::thread::sleep(SETTLE);
        all = registries(dir)?;
    }
    for live in &all {
        let name = live.path.file_name().unwrap_or_default();
        let mut file = crate::audit::create_private(&to.join(name), true)?;
        file.write_all(&live.bytes[..live.record.whole])?;
        file.sync_all()?;
    }
    Ok(all.iter().any(|it| it.record.what() == What::TakenBack))
}

/// What a restore writes, and how to take it back.
pub struct Merge {
    scratch: PathBuf,
    files: Vec<(PathBuf, Vec<u8>)>,
    /// The file and its earlier content, if there was one.
    written: Vec<(PathBuf, Option<PathBuf>)>,
    made: Option<PathBuf>,
}

/// `bytes` with these lines added. A last line whose writing was interrupted is left out.
fn with(live: Option<&Live>, lines: &[String]) -> Vec<u8> {
    let mut bytes = live
        .map_or(&[][..], |it| &it.bytes[..it.record.whole])
        .to_vec();
    if !bytes.is_empty() && !bytes.ends_with(b"\n") {
        bytes.push(b'\n');
    }
    for line in lines {
        bytes.extend_from_slice(line.as_bytes());
        bytes.push(b'\n');
    }
    bytes
}

/// Works out what the archive that was extracted to `staging` adds to the registries of `home`. Changes only `staging`.
pub fn merge(home: &Path, store_target: &str, staging: &Path) -> Result<Merge, BackupError> {
    let (beside, store, older) = places(home, store_target)?;
    let mut merge = Merge {
        scratch: staging.join(".tombstones"),
        files: Vec::new(),
        written: Vec::new(),
        made: None,
    };
    let here = registries(&beside)?;
    for theirs in registries(&staging.join(REGISTRY))? {
        let name = theirs.path.file_name().unwrap_or_default();
        let path = beside.join(name);
        let live = here.iter().find(|it| it.path == path);
        let Some(live) = live else {
            merge.files.push((path, with(Some(&theirs), &[])));
            continue;
        };
        let lines = live.record.missing(&theirs.record);
        if lines.is_empty() {
            continue;
        }
        let torn = &live.bytes[live.record.whole..];
        if !torn.is_empty() {
            // Set aside where the engine does it with the next line it writes.
            let aside = path.with_extension("corrupt.log");
            let mut bytes = match kind(&aside)? {
                Some(_) => fs::read(&aside)?,
                None => Vec::new(),
            };
            bytes.extend_from_slice(torn);
            bytes.push(b'\n');
            merge.files.push((aside, bytes));
        }
        merge.files.push((path, with(Some(live), &lines)));
    }
    for dir in older {
        let inside = dir.strip_prefix(&store).unwrap_or(&dir);
        let staged = staging.join("store").join(inside);
        if !staged.parent().is_some_and(Path::is_dir) {
            continue; // the tables it spoke for are not in the backup
        }
        for live in registries(&dir)? {
            let path = staged.join(live.path.file_name().unwrap_or_default());
            let record = path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(record_of);
            let bytes = match (kind(&path)?, record) {
                (Some(_), Some((agent, what))) => {
                    let theirs = read_file(path.clone(), agent, what)?;
                    with(Some(&live), &live.record.missing(&theirs.record))
                }
                _ => with(Some(&live), &[]),
            };
            fs::create_dir_all(&staged)?;
            let _ = fs::remove_file(&path);
            create(&path, &bytes)?;
        }
    }
    Ok(merge)
}

fn create(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = crate::audit::create_private(path, true)?;
    file.write_all(bytes)?;
    file.sync_all()
}

impl Merge {
    /// Puts each file in the place of the earlier one at once: whenever this process dies, one of the two is there.
    pub fn write(&mut self) -> io::Result<()> {
        if self.files.is_empty() {
            return Ok(());
        }
        fs::create_dir_all(&self.scratch)?;
        for (n, (path, bytes)) in self.files.iter().enumerate() {
            let (new, old) = (
                self.scratch.join(format!("{n}.new")),
                self.scratch.join(format!("{n}.old")),
            );
            create(&new, bytes)?;
            let earlier = kind(path)?.is_some();
            if earlier {
                fs::copy(path, &old)?;
            } else if let Some(dir) = path.parent().filter(|dir| !dir.exists()) {
                super::restore::create_private_dirs(dir)?;
                self.made = Some(dir.to_owned());
            }
            fs::rename(&new, path)?;
            self.written.push((path.clone(), earlier.then_some(old)));
        }
        Ok(())
    }

    /// Everything as it was before [`Self::write`].
    pub fn undo(&mut self) -> io::Result<()> {
        while let Some((path, earlier)) = self.written.pop() {
            match earlier {
                Some(old) => fs::rename(old, &path)?,
                None => fs::remove_file(&path)?,
            }
        }
        match self.made.take() {
            Some(dir) => fs::remove_dir(dir),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
#[path = "tombstones_tests.rs"]
mod tests;
