//! What separates one generation from another, card by card.
//!
//! The copy of a re-embedding reads one fixed version of every table, so what is written meanwhile
//! does not disturb it. What was added, changed, forgotten or taken back since is found here by
//! comparing both sides, and carried over: while the copy runs, once more before the switch, and by
//! the process that opens the other generation first ([`super::super::activation`]), in either
//! direction. Every step can be repeated, so a cut-off one is made up for by the next comparison.
//!
//! A card whose text stayed keeps the vector of its side; only a new text needs the provider.
use super::{
    dimensions, id_filter, io, partition, row_hash, same_metadata, target_schema,
    without_context_header, BackendError, GenerationBackend,
};
use crate::{
    contract::{Cancel, StoreError},
    store::{
        lance::{migration_table::MigrationTable, OpenMode},
        lock::{JobLock, LockGuard},
        paths::assert_trusted_path,
    },
};
use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs,
    path::Path,
    time::Duration,
};

/// The name of the tables that are used while no generation is selected.
pub(crate) const LEGACY: &str = "legacy-active";
/// How many cards are carried over in one commit. Their vectors pass through JSON.
const CARRIED: usize = 100;
/// The columns that say when something was done to a card. An imported one keeps its old date and has
/// the time of the import in `sourceTimestamp`.
const TIMES: [&str; 9] = [
    "createdAt",
    "versionCreatedAt",
    "updatedAt",
    "sourceTimestamp",
    "lastRetrievedAt",
    "lastReplayed",
    "lastStrengthenedAt",
    "lastDynamicsAt",
    "epistemicStatusUpdatedAt",
];

/// What becomes of a card that the source no longer has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Gone {
    /// The target is a copy in the making, and the source is still there: the card goes.
    Remove,
    /// The target was in use itself: the card is closed as a forgotten one is, and stays on disk. What
    /// was written here since `before` (in milliseconds) stays as it is: a process that did not say so
    /// had the target in use.
    Close { before: i64 },
}

/// The vector space of a target, for tables that it does not have yet.
#[derive(Clone, Debug)]
pub(crate) struct Space {
    pub(crate) dimensions: usize,
    /// The canonical identity and its ID.
    pub(crate) identity: Option<(String, String)>,
}

/// What one table of the target lacks against one version of its source.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Difference {
    pub(crate) table: String,
    /// `None`: the source has no such table any more.
    pub(crate) version: Option<u64>,
    /// How many cards the target has once it was carried over.
    pub(crate) rows: u64,
    /// New cards and cards with another text.
    pub(crate) embed: VecDeque<String>,
    /// Cards with the same text and other fields.
    pub(crate) carry: VecDeque<String>,
    pub(crate) gone: VecDeque<String>,
}
impl Difference {
    pub(crate) fn is_empty(&self) -> bool {
        self.embed.is_empty() && self.carry.is_empty() && self.gone.is_empty()
    }
}

/// A card as far as the comparison goes. The vector and what says how it was made are left out, and
/// so are empty columns: one side may have a column that the other does not know.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Card {
    fields: String,
    text: [u8; 32],
    closed: bool,
    /// The latest of its [`TIMES`] in milliseconds; 0 where nobody knows.
    written: i64,
}

fn card(row: &Value) -> Result<(String, Card), StoreError> {
    let id = row["id"].as_str().ok_or(StoreError::Corrupt)?.to_owned();
    let mut fields = filled(row);
    if let Some(fields) = fields.as_object_mut() {
        fields.retain(|name, _| !of_the_vector(name));
    }
    let card = Card {
        fields: row_hash(&fields).map_err(|_| StoreError::Corrupt)?,
        text: Sha256::digest(row["text"].as_str().unwrap_or_default()).into(),
        closed: is_closed(row),
        written: written(row),
    };
    Ok((id, card))
}
fn filled(row: &Value) -> Value {
    let mut row = row.clone();
    if let Some(fields) = row.as_object_mut() {
        fields.retain(|_, value| !value.is_null());
    }
    row
}
/// One card for each ID, and whether an ID came twice. Of two the `closed` one or the other is taken.
fn by_id(cards: Vec<(String, Card)>, closed: bool) -> (BTreeMap<String, Card>, bool) {
    let (mut out, mut repeated) = (BTreeMap::<String, Card>::new(), false);
    for (id, card) in cards {
        let taken = out.get(&id).map(|other| other.closed == closed);
        repeated |= taken.is_some();
        if taken != Some(true) || card.closed == closed {
            out.insert(id, card);
        }
    }
    (out, repeated)
}
#[allow(clippy::cast_possible_truncation, reason = "milliseconds since 1970")]
fn written(row: &Value) -> i64 {
    let times = TIMES.iter().filter_map(|name| row[name].as_f64());
    times.fold(0.0, f64::max) as i64
}
fn is_closed(row: &Value) -> bool {
    row["status"] == "deleted"
}
/// The columns that belong to the vector and stay with it.
fn of_the_vector(name: &str) -> bool {
    matches!(
        name,
        "vector" | "embeddingContextHeader" | "embeddingContextVersion" | "embeddingFingerprint"
    ) || name.starts_with('_')
}

/// The right to write into a target. A generation in the making is shared with other processes by a
/// lock file. The process that settles the selected generation owns the whole store already.
enum Lease {
    File(LockGuard),
    Owner,
}
impl Lease {
    fn held(&self) -> Result<(), BackendError> {
        match self {
            Self::File(lock) if !lock.heartbeat().unwrap_or(false) => Err(BackendError::Busy),
            _ => Ok(()),
        }
    }
}

impl GenerationBackend {
    fn lease(&self) -> Result<Lease, BackendError> {
        if self.owner {
            return Ok(Lease::Owner);
        }
        let parent = self.config.state_root.join("generations");
        JobLock::acquire(&parent, "reembedding-generation", Duration::from_secs(30))
            .map(Lease::File)
            .map_err(|_| BackendError::Busy)
    }

    /// The tables of one side. A directory that holds a table under no valid name is not one of them.
    fn table_ids(&self, side: Option<&str>, cancel: &Cancel) -> Result<Vec<String>, BackendError> {
        let (private, shared) = self.roots(side)?;
        let mut ids = Vec::new();
        for (name, path, is_dir) in super::entries(&private, cancel)? {
            let reserved = [".plur1bus-shared", "control", "generations"].contains(&name.as_str())
                || name.starts_with('_');
            if is_dir && !reserved && has_table(&path)? {
                ids.push(format!("{name}/memories"));
            }
        }
        for kind in ["workspaces", "users"] {
            let root = shared.join(".plur1bus-shared").join(kind);
            for (name, path, is_dir) in super::entries(&root, cancel)? {
                if is_dir && has_table(&path)? {
                    ids.push(format!("shared/{kind}/{name}/memories"));
                }
            }
        }
        ids.retain(|id| partition(id).is_ok());
        ids.sort();
        Ok(ids)
    }

    /// Whether an ID stands for more than one card of a table. A copy has one row for each ID, so it
    /// would lose the others.
    pub(crate) fn has_duplicates(&self, cancel: &Cancel) -> Result<bool, BackendError> {
        for table in self.table_ids(None, cancel)? {
            let id = |row: &Value| Ok(row["id"].as_str().ok_or(StoreError::Corrupt)?.to_owned());
            let ids = self
                .table(&table, None, cancel)?
                .project(None, Some(&["id"]), id, cancel)?;
            let count = ids.len();
            if ids.into_iter().collect::<BTreeSet<_>>().len() < count {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether a namespace that recall reads, and that a migration does not move, holds a table.
    pub(crate) fn has_unmoved_tables(&self, cancel: &Cancel) -> Result<bool, BackendError> {
        for root in &self.unmoved {
            for (_, path, is_dir) in super::entries(root, cancel)? {
                if is_dir && has_table(&path)? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Whether this side has any table at all.
    pub(crate) fn has_tables(&self, cancel: &Cancel) -> Result<bool, BackendError> {
        Ok(!self.table_ids(None, cancel)?.is_empty())
    }

    /// One batch of a fixed source version. [`BackendError::Drift`] when that version is gone, or
    /// the whole table.
    pub(crate) fn read_version(
        &self,
        id: &str,
        version: &str,
        offset: usize,
        limit: usize,
        cancel: &Cancel,
    ) -> Result<Vec<Value>, BackendError> {
        let (table, version) = self.at_version(id, version, cancel)?;
        Ok(table.read_at(Some(version), offset, limit, None, cancel)?)
    }

    fn at_version(
        &self,
        id: &str,
        version: &str,
        cancel: &Cancel,
    ) -> Result<(std::sync::Arc<MigrationTable>, u64), BackendError> {
        if !has_table(&self.path(id, None)?)? {
            return Err(BackendError::Drift);
        }
        let table = self.table(id, None, cancel)?;
        let version = version.parse().map_err(|_| BackendError::Drift)?;
        if !table.has_version(version, cancel)? {
            return Err(BackendError::Drift);
        }
        Ok((table, version))
    }

    /// A few cards of a source version that are not forgotten.
    pub(crate) fn sample(
        &self,
        id: &str,
        version: &str,
        cancel: &Cancel,
    ) -> Result<Vec<Value>, BackendError> {
        let (table, version) = self.at_version(id, version, cancel)?;
        let known = table.schema(cancel)?.field_with_name("status").is_ok();
        let open = known.then(|| "status IS NULL OR status != 'deleted'".to_owned());
        Ok(table.read_at(Some(version), 0, 20, open, cancel)?)
    }

    /// Those of these cards of the copied version that are still to be made: the target does not have
    /// them yet, and they were not forgotten since. A forgotten text does not go to the provider.
    pub(crate) fn outstanding(
        &self,
        target: &str,
        id: &str,
        mut rows: Vec<Value>,
        cancel: &Cancel,
    ) -> Result<Vec<Value>, BackendError> {
        let ids: Vec<_> = rows
            .iter()
            .filter_map(|row| row["id"].as_str().map(str::to_owned))
            .collect();
        let table = self.table(id, Some(target), cancel)?;
        let made = self.rows(&table, None, &ids, cancel)?;
        let source = self.table(id, None, cancel)?;
        let now = self.rows(&source, None, &ids, cancel)?;
        rows.retain(|row| {
            let id = row["id"].as_str().unwrap_or_default();
            let forgotten = !is_closed(row) && now.get(id).is_none_or(is_closed);
            !forgotten && !made.contains_key(id)
        });
        Ok(rows)
    }

    /// The vector space of a generation, as its manifest declares it.
    pub(crate) fn space(&self, target: &str) -> Result<Space, BackendError> {
        let manifest = self.manifest(target)?;
        let dimensions = super::integer(&manifest["dimensions"]).ok_or(BackendError::Invalid)?;
        let identity = manifest["identityId"].as_str().map(|id| {
            let identity = manifest["identity"].to_string();
            (identity, id.to_owned())
        });
        Ok(Space {
            dimensions: usize::try_from(dimensions).map_err(|_| BackendError::Invalid)?,
            identity,
        })
    }

    /// Compare both sides table by table and say what the target lacks. A table whose version is
    /// `known` was carried over at that version already. New tables are created in the target.
    pub(crate) fn compare(
        &self,
        target: &str,
        space: &Space,
        known: &BTreeMap<String, String>,
        gone: Gone,
        cancel: &Cancel,
    ) -> Result<Vec<Difference>, BackendError> {
        self.check(cancel)?;
        let mut found = Vec::new();
        let source_ids = self.table_ids(None, cancel)?;
        for id in &source_ids {
            let version = self.table(id, None, cancel)?.version(cancel)?;
            if known.get(id) != Some(&version.to_string()) {
                self.ensure_table(target, id, space, cancel)?;
                found.push(self.compare_table(target, id, Some(version), gone, cancel)?);
            }
        }
        for id in self.table_ids(Some(target), cancel)? {
            if source_ids.contains(&id) {
                continue;
            }
            // A generation that was in use keeps a table that the other one does not have: whoever
            // took the table away did not forget its cards one by one.
            if gone == Gone::Remove {
                let part = self.compare_table(target, &id, None, gone, cancel)?;
                if !part.gone.is_empty() || known.contains_key(&id) {
                    found.push(part);
                }
            }
        }
        Ok(found)
    }

    fn compare_table(
        &self,
        target: &str,
        id: &str,
        version: Option<u64>,
        gone: Gone,
        cancel: &Cancel,
    ) -> Result<Difference, BackendError> {
        let mut part = Difference {
            table: id.to_owned(),
            version,
            ..Difference::default()
        };
        // A copy in the making can wait until duplicates are repaired. A store that has to be opened
        // cannot: of two rows under one ID the closed one counts at the source, and here the open one.
        let strict = gone == Gone::Remove;
        let since = |card: &Card| match gone {
            Gone::Remove => false,
            Gone::Close { before } => card.written >= before,
        };
        let table = self.table(id, Some(target), cancel)?;
        let (mut ours, repeated) = by_id(table.project(None, None, card, cancel)?, false);
        if repeated && strict {
            return Err(BackendError::Drift);
        }
        if version.is_some() {
            let source = self.table(id, None, cancel)?;
            let (theirs, repeated) = by_id(source.project(version, None, card, cancel)?, true);
            if repeated && strict {
                return Err(BackendError::Duplicate);
            }
            for (id, card) in theirs {
                let own = ours.remove(&id);
                // Nobody finds a forgotten card, so none is made of one, and its text goes nowhere.
                if card.closed && own.is_none() {
                    continue;
                }
                part.rows += 1;
                match own {
                    Some(own) if own.fields == card.fields => {}
                    // A closed card is never the older one.
                    Some(own) if since(&own) && own.written >= card.written && !card.closed => {}
                    Some(own) if own.text == card.text || card.closed => part.carry.push_back(id),
                    _ => part.embed.push_back(id),
                }
            }
        }
        part.gone = ours
            .into_iter()
            .filter(|(_, card)| gone == Gone::Remove || !(card.closed || since(card)))
            .map(|(id, _)| id)
            .collect();
        Ok(part)
    }

    /// Carry over all that needs no new vector. Returns how many cards that were.
    pub(crate) fn carry_over(
        &self,
        target: &str,
        part: &mut Difference,
        gone: Gone,
        cancel: &Cancel,
    ) -> Result<u64, BackendError> {
        let mut count = 0;
        while !part.gone.is_empty() {
            let ids = head(&part.gone, CARRIED);
            let table = self.table(&part.table, Some(target), cancel)?;
            match gone {
                Gone::Remove => {
                    let _serial = self.writer.lock().map_err(|_| BackendError::Storage)?;
                    let lease = self.lease()?;
                    table.delete(id_filter(&ids)?, cancel)?;
                    lease.held()?;
                }
                Gone::Close { .. } => {
                    let mut rows: Vec<_> = self
                        .rows(&table, None, &ids, cancel)?
                        .into_values()
                        .collect();
                    for row in &mut rows {
                        row["status"] = json!("deleted");
                        if row.get("epistemicStatus").is_some() {
                            row["epistemicStatus"] = json!("invalidated");
                        }
                    }
                    self.write(&table, rows, cancel)?;
                }
            }
            part.gone.drain(..ids.len());
            count += ids.len() as u64;
        }
        while !part.carry.is_empty() {
            let ids = head(&part.carry, CARRIED);
            let table = self.table(&part.table, Some(target), cancel)?;
            let mut own = self.rows(&table, None, &ids, cancel)?;
            let mut rows = self.source_rows(part, &ids, cancel)?;
            for row in &mut rows {
                let id = row["id"].as_str().unwrap_or_default();
                let old = own.remove(id).ok_or(BackendError::Drift)?;
                let (Some(row), Value::Object(old)) = (row.as_object_mut(), old) else {
                    return Err(BackendError::Drift);
                };
                row.extend(old.into_iter().filter(|(name, _)| of_the_vector(name)));
            }
            self.write(&table, rows, cancel)?;
            part.carry.drain(..ids.len());
            count += ids.len() as u64;
        }
        Ok(count)
    }

    /// The next cards that need a vector, as they were in the compared version.
    pub(crate) fn next_batch(
        &self,
        part: &Difference,
        limit: usize,
        cancel: &Cancel,
    ) -> Result<Vec<Value>, BackendError> {
        self.source_rows(part, &head(&part.embed, limit), cancel)
    }

    /// Store the cards of [`Self::next_batch`] with the vectors of the target's model.
    pub(crate) fn put(
        &self,
        target: &str,
        part: &mut Difference,
        rows: Vec<Value>,
        vectors: Vec<Vec<f64>>,
        cancel: &Cancel,
    ) -> Result<(), BackendError> {
        let count = rows.len();
        if count == 0 || count != vectors.len() || count > part.embed.len() {
            return Err(BackendError::Invalid);
        }
        let table = self.table(&part.table, Some(target), cancel)?;
        let rows = rows
            .iter()
            .zip(vectors)
            .map(|(row, vector)| {
                let mut row = without_context_header(row);
                row["vector"] = json!(vector);
                row
            })
            .collect();
        self.write(&table, rows, cancel)?;
        part.embed.drain(..count);
        Ok(())
    }

    /// Note in the manifest which source versions the generation holds now.
    pub(crate) fn declare(
        &self,
        target: &str,
        parts: &[Difference],
        cancel: &Cancel,
    ) -> Result<(), BackendError> {
        let _serial = self.writer.lock().map_err(|_| BackendError::Storage)?;
        let lease = self.lease()?;
        let mut manifest = self.manifest(target)?;
        let tables = manifest["tables"]
            .as_object_mut()
            .ok_or(BackendError::Invalid)?;
        for part in parts {
            match part.version {
                Some(version) => {
                    let written = self
                        .table(&part.table, Some(target), cancel)?
                        .count(cancel)?;
                    tables.insert(
                        part.table.clone(),
                        json!({"sourceVersion":version.to_string(),"sourceRows":part.rows,
                            "writtenRows":written}),
                    );
                }
                None => {
                    tables.remove(&part.table);
                }
            }
        }
        self.check(cancel)?;
        lease.held()?;
        self.save(target, &manifest)
    }

    /// Rows of the source at the compared version, in the order of `ids`, one for each.
    fn source_rows(
        &self,
        part: &Difference,
        ids: &[String],
        cancel: &Cancel,
    ) -> Result<Vec<Value>, BackendError> {
        let table = self.table(&part.table, None, cancel)?;
        let mut rows = self.rows(&table, part.version, ids, cancel)?;
        ids.iter()
            .map(|id| rows.remove(id).ok_or(BackendError::Drift))
            .collect()
    }

    fn rows(
        &self,
        table: &MigrationTable,
        version: Option<u64>,
        ids: &[String],
        cancel: &Cancel,
    ) -> Result<BTreeMap<String, Value>, BackendError> {
        let mut out = BTreeMap::new();
        if ids.is_empty() {
            return Ok(out);
        }
        // Twice the IDs: duplicates are seen and not cut off.
        let limit = ids.len() * 2;
        for row in table.read_at(version, 0, limit, Some(id_filter(ids)?), cancel)? {
            let id = row["id"].as_str().ok_or(BackendError::Drift)?.to_owned();
            let older = out
                .get(&id)
                .is_some_and(|other| is_closed(other) && !is_closed(&row));
            if !older {
                out.insert(id, row);
            }
        }
        Ok(out)
    }

    /// Replace these cards in one commit and read them back.
    fn write(
        &self,
        table: &MigrationTable,
        rows: Vec<Value>,
        cancel: &Cancel,
    ) -> Result<(), BackendError> {
        self.check(cancel)?;
        let ids: Vec<String> = rows
            .iter()
            .filter_map(|row| row["id"].as_str().map(str::to_owned))
            .collect();
        {
            let _serial = self.writer.lock().map_err(|_| BackendError::Storage)?;
            let lease = self.lease()?;
            table.upsert(rows.clone(), cancel)?;
            lease.held()?;
        }
        let mut stored = self.rows(table, None, &ids, cancel)?;
        for (id, wanted) in ids.iter().zip(&rows) {
            let row = stored.remove(id).ok_or(BackendError::Drift)?;
            if !same_metadata(&filled(wanted), &filled(&row))? {
                return Err(BackendError::Drift);
            }
        }
        Ok(())
    }

    /// The target's table for a source table, with every column that the source has.
    fn ensure_table(
        &self,
        target: &str,
        id: &str,
        space: &Space,
        cancel: &Cancel,
    ) -> Result<(), BackendError> {
        let source = self.table(id, None, cancel)?.schema(cancel)?;
        let path = self.path(id, Some(target))?;
        let leaf = path.join("memories.lance");
        let _serial = self.writer.lock().map_err(|_| BackendError::Storage)?;
        let lease = self.lease()?;
        clear_unfinished(&leaf)?;
        if leaf.try_exists().map_err(io)? {
            let table = self.table(id, Some(target), cancel)?;
            let own = table.schema(cancel)?;
            if dimensions(own.as_ref())? != space.dimensions {
                return Err(BackendError::Conflict);
            }
            let missing: Vec<_> = source
                .fields()
                .iter()
                .filter(|field| own.field_with_name(field.name()).is_err())
                .cloned()
                .collect();
            if !missing.is_empty() {
                table.grow(missing, cancel)?;
            }
        } else {
            let schema = target_schema(source.as_ref(), space.dimensions)?;
            let table = self.access.create(&path, "memories", schema, cancel)?;
            self.handles
                .lock()
                .map_err(|_| BackendError::Storage)?
                .insert(path.clone(), std::sync::Arc::new(table));
        }
        if let Some((identity, key)) = &space.identity {
            self.ensure_identity(&path, identity, key, cancel)?;
        }
        lease.held()
    }

    /// The identity table beside a table of the target; one of another model is an error.
    pub(super) fn ensure_identity(
        &self,
        path: &Path,
        identity: &str,
        key: &str,
        cancel: &Cancel,
    ) -> Result<(), BackendError> {
        use arrow_schema::{DataType, Field, Schema};
        const NAME: &str = "_embedding_identity";
        let leaf = path.join("_embedding_identity.lance");
        clear_unfinished(&leaf)?;
        if leaf.try_exists().map_err(io)? {
            let table = self.access.open(path, NAME, OpenMode::ReadWrite, cancel)?;
            let rows = table.read(0, 2, None, cancel)?;
            if rows.len() == 1 && rows[0]["identityId"] == key {
                return Ok(());
            }
            if !rows.is_empty() {
                return Err(BackendError::Conflict);
            }
            // Created, and cut off before its one row.
            return Ok(table.add(vec![json!({"identity":identity,"identityId":key})], cancel)?);
        }
        let schema = Schema::new(vec![
            Field::new("identity", DataType::Utf8, false),
            Field::new("identityId", DataType::Utf8, false),
        ]);
        let table = self
            .access
            .create(path, NAME, std::sync::Arc::new(schema), cancel)?;
        Ok(table.add(vec![json!({"identity":identity,"identityId":key})], cancel)?)
    }
}

fn head(ids: &VecDeque<String>, count: usize) -> Vec<String> {
    ids.iter().take(count).cloned().collect()
}
fn has_table(path: &Path) -> Result<bool, BackendError> {
    path.join("memories.lance").try_exists().map_err(io)
}
/// Remove what a cut-off creation left behind: without a version there was never a table. One that has
/// data all the same is damaged, and stays for whoever repairs it.
pub(super) fn clear_unfinished(leaf: &Path) -> Result<(), BackendError> {
    assert_trusted_path(leaf)?;
    let names = |directory: &str| -> Result<Vec<_>, BackendError> {
        match fs::read_dir(leaf.join(directory)) {
            Ok(entries) => entries
                .map(|entry| entry.map(|entry| entry.file_name()))
                .collect::<Result<_, _>>()
                .map_err(io),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(io(error)),
        }
    };
    let committed = |name: &std::ffi::OsString| name.to_string_lossy().ends_with(".manifest");
    if !leaf.try_exists().map_err(io)? || names("_versions")?.iter().any(committed) {
        return Ok(());
    }
    if !names("data")?.is_empty() {
        return Err(BackendError::Storage);
    }
    fs::remove_dir_all(leaf).map_err(io)
}

#[cfg(test)]
#[path = "delta_tests.rs"]
mod tests;
