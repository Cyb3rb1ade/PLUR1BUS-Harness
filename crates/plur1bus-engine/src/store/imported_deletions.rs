//! Whether the deletion records of a plugin were taken over with its tables (RS2-11a).
//!
//! What a plugin has forgotten stands in `_tombstones`, beside its store and not in it. A store that was
//! copied without them looks like one in which nothing was ever forgotten: an agent that forgot nothing has
//! no file either, and a row that is marked as deleted proves only that a record is missing, never that all
//! are here. So the engine does not guess. Whoever takes a store over says so (RS2-11c), last of all, in
//! `<store base>/control/imported-deletions.json`:
//!
//! ```json
//! {"schemaVersion":1,"at":1796083200000,"tables":["agent-alpha",".plur1bus-shared/workspaces/w-1f"],
//!  "deletions":[{"agentId":"alpha","rows":12}],"verdictLines":3}
//! ```
//!
//! `tables` are the tables it speaks for, as directories below the root of the layout, with `/`. That is
//! the store base or, after a new embedding, the generation, so the name of a table stays.
//! `deletions` says how many deletions of each agent were added to its registry, where their rows carry
//! `"adopted":1`, and `verdictLines` how many lines `_sensitivity/verdicts.jsonl` got. The registries lie
//! beside the store and can be left behind when it is copied, so the numbers are compared with what is
//! there. The import replaces the store as a whole, `control/` with it, and so begins without the file.
//!
//! The engine only reads it. Whatever is wrong with it counts as no word.
use super::{directory::TrustedDirectory, tombstone::TombstoneRegistry, Store};
use crate::contract::StoreError;
use serde::Deserialize;
use std::{
    collections::BTreeSet,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::SystemTime,
};

/// Why recall refuses a table without it.
pub(crate) const UNVERIFIED: &str = "native-recall-deletions-unverified";
const NAME: &str = "imported-deletions.json";
const MAX_BYTES: u64 = 1024 * 1024;
const MAX_VERDICT_BYTES: u64 = 64 * 1024 * 1024;
/// Stores whose answer is remembered. A process has one.
const REMEMBERED: usize = 8;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Record {
    schema_version: u32,
    #[serde(rename = "at")]
    _at: u64,
    tables: BTreeSet<String>,
    deletions: Vec<Deletions>,
    verdict_lines: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Deletions {
    agent_id: String,
    rows: usize,
}

/// A file as it was when it was read: when it was written and how long it is.
type Stamp = Option<(SystemTime, u64)>;

/// What was found, for as long as the files stay as they were.
struct Known {
    base: PathBuf,
    files: Vec<(PathBuf, Stamp)>,
    /// None where something that was taken over is missing.
    tables: Arc<BTreeSet<String>>,
}

/// Whether the deletion records of all these tables were taken over and are still there. The one place
/// that answers it, and without a word about a table the answer is no. `base` is the configured store
/// base, `root` the root of its layout.
pub(crate) fn taken_over(base: &Path, root: &Path, stores: &[Arc<Store>]) -> bool {
    let tables = tables(base).unwrap_or_default();
    stores.iter().all(|store| {
        let Ok(place) = store.location().strip_prefix(root) else {
            return false;
        };
        let parts = place.components().map(|part| part.as_os_str().to_str());
        parts
            .collect::<Option<Vec<_>>>()
            .is_some_and(|parts| tables.contains(&parts.join("/")))
    })
}

/// The tables of the record, if all it says is there. Read anew only when one of the files has changed.
fn tables(base: &Path) -> Result<Arc<BTreeSet<String>>, StoreError> {
    static KNOWN: Mutex<Vec<Known>> = Mutex::new(Vec::new());
    let known = || KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let unchanged = |known: &&Known| {
        known.base == base && known.files.iter().all(|(path, was)| stamp(path) == *was)
    };
    if let Some(tables) = known().iter().find(unchanged).map(|it| it.tables.clone()) {
        return Ok(tables);
    }
    let found = look(base)?;
    let tables = found.tables.clone();
    let mut known = known();
    known.retain(|known| known.base != base);
    if known.len() >= REMEMBERED {
        known.remove(0);
    }
    known.push(found);
    Ok(tables)
}

/// Each stamp is taken before its file is read, so a change in between is seen the next time.
fn look(base: &Path) -> Result<Known, StoreError> {
    let path = base.join("control").join(NAME);
    let mut files = vec![(path.clone(), stamp(&path))];
    let directory = TrustedDirectory::open(base)?;
    let file = directory.open_child("control")?.open_file(NAME)?;
    of_this_user(&file)?;
    let record: Record =
        serde_json::from_str(&text(file, MAX_BYTES)?).map_err(|_| StoreError::Corrupt)?;
    if record.schema_version != 1 {
        return Err(StoreError::Corrupt);
    }
    let mut complete = true;
    for agent in &record.deletions {
        let registry = TombstoneRegistry::new(base, &agent.agent_id)?;
        files.push((registry.path().to_owned(), stamp(registry.path())));
        complete &= registry.adopted()? >= agent.rows;
    }
    if record.verdict_lines > 0 {
        let path = base.join("_sensitivity/verdicts.jsonl");
        files.push((path.clone(), stamp(&path)));
        let verdicts = directory
            .open_child("_sensitivity")?
            .open_file("verdicts.jsonl")?;
        let verdicts = text(verdicts, MAX_VERDICT_BYTES)?;
        let lines = verdicts.lines().filter(|line| !line.trim().is_empty());
        complete &= lines.count() >= record.verdict_lines;
    }
    let tables = if complete {
        record.tables
    } else {
        BTreeSet::new()
    };
    Ok(Known {
        base: base.to_owned(),
        files,
        tables: Arc::new(tables),
    })
}

fn stamp(path: &Path) -> Stamp {
    let file = std::fs::symlink_metadata(path).ok()?;
    Some((file.modified().ok()?, file.len()))
}

fn text(file: File, limit: u64) -> Result<String, StoreError> {
    let mut content = String::new();
    file.take(limit + 1).read_to_string(&mut content)?;
    if content.len() as u64 > limit {
        return Err(StoreError::Corrupt);
    }
    Ok(content)
}

/// Written by this user and open to nobody else, as the file of the workspace keys beside it.
#[cfg(unix)]
fn of_this_user(file: &File) -> Result<(), StoreError> {
    use std::os::unix::fs::MetadataExt;
    let metadata = file.metadata()?;
    // SAFETY: geteuid has no preconditions and does not fail.
    let user = unsafe { libc::geteuid() };
    if metadata.uid() != user || metadata.mode() & 0o077 != 0 {
        return Err(StoreError::UntrustedPath);
    }
    Ok(())
}
#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps, reason = "Unix checks owner and mode here")]
fn of_this_user(_: &File) -> Result<(), StoreError> {
    Ok(())
}
