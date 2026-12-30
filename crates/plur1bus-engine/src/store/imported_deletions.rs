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
//!  "deletions":[{"agentId":"alpha","rows":12}],"verdictLines":3,"cardsUntil":{"agent-alpha":1796080000000}}
//! ```
//!
//! `tables` are the tables it speaks for, as directories below the root of the layout, with `/`. That is
//! the store base or, after a new embedding, the generation, so the name of a table stays.
//! `deletions` says how many deletions of each agent were added to its registry, where their rows carry
//! `"adopted":1`, and `verdictLines` how many lines `_sensitivity/verdicts.jsonl` got. The registries lie
//! beside the store and can be left behind when it is copied, so the numbers are compared with what is
//! there. The import replaces the store as a whole, `control/` with it, and so begins without the file.
//!
//! `cardsUntil` says for a table with cards from before session keys when the newest card was stored that
//! both stores have. A card that is not newer was there before the takeover, so the Harness did not write
//! it (R-RS27-2). A table that is not named has no card of which that is known.
//!
//! The engine only reads it. Whatever is wrong with it counts as no word. `import verify` asks here as
//! well, so it cannot say yes to a store that recall refuses.
use super::{
    control_file::{self, text},
    directory::TrustedDirectory,
    tombstone::TombstoneRegistry,
    Store,
};
use crate::contract::StoreError;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::SystemTime,
};

/// Why recall refuses a table without it.
pub(crate) const UNVERIFIED: &str = "native-recall-deletions-unverified";
/// The record, in `control/` of the store.
pub(crate) const NAME: &str = "imported-deletions.json";
const MAX_BYTES: u64 = 1024 * 1024;
const MAX_VERDICT_BYTES: u64 = 64 * 1024 * 1024;
/// Stores whose answer is remembered. A process has one.
const REMEMBERED: usize = 8;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Record {
    pub(crate) schema_version: u32,
    pub(crate) at: u64,
    /// Directories of tables, as in the flat layout, with `/`.
    pub(crate) tables: BTreeSet<String>,
    pub(crate) deletions: Vec<Deletions>,
    /// How many lines the file with the verdicts has at least.
    pub(crate) verdict_lines: usize,
    /// By table: when the newest card was stored that both stores have.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) cards_until: BTreeMap<String, u64>,
}

/// How many deletions of one agent were taken over: different `tombstoneId` in rows with the mark.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Deletions {
    pub(crate) agent_id: String,
    pub(crate) rows: usize,
}

/// The record of this store, `None` without one.
pub(crate) fn record(base: &Path) -> Result<Option<Record>, StoreError> {
    let Some(content) = control_file::read(base, NAME, MAX_BYTES)? else {
        return Ok(None);
    };
    let record: Record = serde_json::from_str(&content).map_err(|_| StoreError::Corrupt)?;
    if record.schema_version != 1 {
        return Err(StoreError::Corrupt);
    }
    Ok(Some(record))
}

/// A file as it was when it was read: when it was written and how long it is.
type Stamp = Option<(SystemTime, u64)>;

/// What was found, for as long as the files stay as they were.
struct Known {
    base: PathBuf,
    files: Vec<(PathBuf, Stamp)>,
    /// None where something that was taken over is missing.
    tables: Arc<Tables>,
}

/// Each table that was taken over, and until when its cards are known to be from before that.
type Tables = BTreeMap<String, Option<u64>>;

/// Whether the deletion records of all these tables were taken over and are still there. The one place
/// that answers it, and without a word about a table the answer is `None`. `base` is the configured store
/// base, `root` the root of its layout.
///
/// The answer names the tables of which it is known until when their cards are from before the takeover.
pub(crate) fn taken_over(
    base: &Path,
    root: &Path,
    stores: &[Arc<Store>],
) -> Option<BTreeMap<PathBuf, f64>> {
    let tables = tables(base).unwrap_or_default();
    let mut cards_until = BTreeMap::new();
    for store in stores {
        let place = store.location().strip_prefix(root).ok()?;
        let parts = place.components().map(|part| part.as_os_str().to_str());
        let name = parts.collect::<Option<Vec<_>>>()?.join("/");
        if let Some(until) = tables.get(&name)? {
            cards_until.insert(store.location().to_owned(), *until as f64);
        }
    }
    Some(cards_until)
}

/// The tables of the record, if all it says is there. Read anew only when one of the files has changed.
fn tables(base: &Path) -> Result<Arc<Tables>, StoreError> {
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
    let record = record(base)?.ok_or(StoreError::Corrupt)?;
    let tables = if is_there(base, &record, &mut files)? {
        let until = |name: String| {
            let until = record.cards_until.get(&name).copied();
            (name, until)
        };
        record.tables.iter().cloned().map(until).collect()
    } else {
        Tables::new()
    };
    Ok(Known {
        base: base.to_owned(),
        files,
        tables: Arc::new(tables),
    })
}

/// Whether everything the record counts is there. `files` gets what was read for it.
fn is_there(
    base: &Path,
    record: &Record,
    files: &mut Vec<(PathBuf, Stamp)>,
) -> Result<bool, StoreError> {
    let mut complete = true;
    for agent in &record.deletions {
        let registry = TombstoneRegistry::new(base, &agent.agent_id)?;
        files.push((registry.path().to_owned(), stamp(registry.path())));
        complete &= registry.adopted()? >= agent.rows;
    }
    if record.verdict_lines > 0 {
        let path = base.join("_sensitivity/verdicts.jsonl");
        files.push((path.clone(), stamp(&path)));
        let verdicts = TrustedDirectory::open(base)?
            .open_child("_sensitivity")?
            .open_file("verdicts.jsonl")?;
        let verdicts = text(verdicts, MAX_VERDICT_BYTES)?;
        let lines = verdicts.lines().filter(|line| !line.trim().is_empty());
        complete &= lines.count() >= record.verdict_lines;
    }
    Ok(complete)
}

/// The tables the record names and whether all it counts is there; `None` without a record.
pub(crate) fn said(base: &Path) -> Result<Option<(BTreeSet<String>, bool)>, StoreError> {
    let Some(record) = record(base)? else {
        return Ok(None);
    };
    let whole = is_there(base, &record, &mut Vec::new())?;
    Ok(Some((record.tables, whole)))
}

fn stamp(path: &Path) -> Stamp {
    let file = std::fs::symlink_metadata(path).ok()?;
    Some((file.modified().ok()?, file.len()))
}
