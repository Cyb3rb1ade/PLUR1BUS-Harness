//! The columns a table holds about where a card comes from and how private it is (RS2-3).
//!
//! The read paths decode a `MemoryRow`, which does not carry the plugin columns. This is the one place
//! that reads them back, for rows a read path already holds and the request ACL already let through.
use super::{backend_error, Store};
use crate::{
    contract::{MemoryRow, StoreError},
    store::{origin_stamp::OriginStamp, plugin_columns::OriginColumns, row, RowFilter},
};
use arrow_array::{cast::AsArray, RecordBatch};
use futures::TryStreamExt;
use lancedb::query::{ExecutableQuery, QueryBase, Select};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

/// What the origin filter reads. `sourceMemoryId` ties a shared copy to a verdict about its original.
const COLUMNS: [&str; 5] = [
    "origin",
    "sessionKey",
    "sensitivity",
    "sensitivitySource",
    "sourceMemoryId",
];
/// Which message a card holds, whole or a part of it.
const MESSAGE: [&str; 4] = [
    "sourceTurnId",
    "sourceMessageId",
    "chunkGroupId",
    "sourceMessageRole",
];
/// Identifiers per `IN` list, as for [`Store::get_many`].
const CHUNK: usize = 200;

/// `sessionKey` and `origin` of a row, NULL as `None`.
pub(crate) type ChatTexts = (Option<String>, Option<String>);

fn texts<'a>(
    batch: &'a RecordBatch,
    name: &str,
) -> Result<Box<dyn Iterator<Item = Option<&'a str>> + 'a>, StoreError> {
    let column = batch.column_by_name(name).ok_or(StoreError::Corrupt)?;
    if let Some(column) = column.as_string_opt::<i32>() {
        return Ok(Box::new(column.iter()));
    }
    let column = column.as_string_opt::<i64>().ok_or(StoreError::Corrupt)?;
    Ok(Box::new(column.iter()))
}

impl Store {
    /// The directory this table lives in; it tells the tables of one request apart.
    pub(crate) fn location(&self) -> &Path {
        &self.path
    }

    fn schema_now(&self) -> Result<arrow_schema::SchemaRef, StoreError> {
        #[cfg(test)]
        faults::check(&self.path)?;
        self.trusted()?;
        let table = self.table.clone();
        // A pooled handle keeps its open-time schema; ask for the current one (R-Ü9-5b).
        self.executor
            .run(async move { table.schema().await.map_err(backend_error) })
    }

    /// Who added the origin columns of the table as it is now.
    pub(crate) fn origin_columns_now(&self) -> Result<OriginColumns, StoreError> {
        let schema = self.schema_now()?;
        Ok(super::super::plugin_columns::origin_columns(&schema))
    }

    /// What the rows hold in `sessionKey` and `origin`, each pair once. `None` where the table does not
    /// have both as text. The two columns alone are read, so a large table takes little.
    pub(crate) fn chats_written(&self) -> Result<Option<HashSet<ChatTexts>>, StoreError> {
        const NAMES: [&str; 2] = ["sessionKey", "origin"];
        let schema = self.schema_now()?;
        let is_text = |name: &&str| {
            let field = schema.field_with_name(name);
            field.is_ok_and(|field| super::super::plugin_columns::text(field.data_type()))
        };
        if !NAMES.iter().all(is_text) {
            return Ok(None);
        }
        let mut pairs = HashSet::new();
        self.each_batch(&NAMES, "true".into(), |batch| {
            let [key, origin] = NAMES.map(|name| texts(batch, name));
            // Most rows repeat a pair, and only a new one is copied.
            let seen = key?.zip(origin?).collect::<HashSet<_>>();
            let own = |text: Option<&str>| text.map(str::to_owned);
            pairs.extend(
                seen.into_iter()
                    .map(|(key, origin)| (own(key), own(origin))),
            );
            Ok(())
        })?;
        Ok(Some(pairs))
    }

    /// The ids of the rows a filter lets through.
    pub(crate) fn ids_of(&self, filter: &RowFilter) -> Result<HashSet<String>, StoreError> {
        let mut ids = HashSet::new();
        self.each_batch(&["id"], filter.to_sql()?, |batch| {
            for id in texts(batch, "id")? {
                ids.insert(id.ok_or(StoreError::Corrupt)?.to_owned());
            }
            Ok(())
        })?;
        Ok(ids)
    }

    /// A read of a few columns that goes over the arrays instead of over one JSON object for each row.
    fn each_batch(
        &self,
        columns: &[&str],
        filter: String,
        mut read: impl FnMut(&RecordBatch) -> Result<(), StoreError>,
    ) -> Result<(), StoreError> {
        self.trusted()?;
        let (table, columns) = (self.table.clone(), Select::columns(columns));
        let batches = self.executor.run(async move {
            table
                .query()
                .select(columns)
                .only_if(filter)
                .execute()
                .await
                .map_err(backend_error)?
                .try_collect::<Vec<_>>()
                .await
                .map_err(backend_error)
        })?;
        batches.iter().try_for_each(&mut read)
    }

    /// Every row with one of these ids, in whatever state it is, reduced to id, content, predecessor and
    /// the columns of the origin check. A column the table lacks and a NULL are both absent. An id
    /// without a row is absent, a doubled one comes twice.
    pub(crate) fn versions(&self, ids: &[&str]) -> Result<Vec<Value>, StoreError> {
        let names = ["id", "text", "summary", "previousVersion"]
            .into_iter()
            .chain(["createdAt", "ownerUserId"])
            .chain(MESSAGE)
            .chain(COLUMNS);
        self.read_by("id", ids, names)
    }

    /// When each card was stored, by its id.
    pub(crate) fn stored_at(&self) -> Result<HashMap<String, i64>, StoreError> {
        let mut stored = HashMap::new();
        self.each_batch(&["id", "createdAt"], "true".into(), |batch| {
            for row in row::json_rows(batch)? {
                let (Some(id), Some(at)) = (row["id"].as_str(), row["createdAt"].as_f64()) else {
                    continue;
                };
                stored.insert(id.to_owned(), at as i64);
            }
            Ok(())
        })?;
        Ok(stored)
    }

    /// The cards that hold a part of a message, in whatever state they are, as [`Self::versions`]. `turns` and
    /// `messages` are the turns the messages were stored in and the ids their channel gave them.
    pub(crate) fn parts_of(
        &self,
        turns: &[String],
        messages: &[String],
    ) -> Result<Vec<Value>, StoreError> {
        let mut parts = Vec::new();
        for (column, ids) in [("sourceTurnId", turns), ("sourceMessageId", messages)] {
            let names = ["id", "text", "summary", "previousVersion"]
                .into_iter()
                .chain(MESSAGE)
                .chain(COLUMNS);
            let ids = ids.iter().map(String::as_str).collect::<Vec<_>>();
            parts.extend(self.read_by(column, &ids, names)?);
        }
        parts.retain(|row| !row["chunkGroupId"].as_str().unwrap_or_default().is_empty());
        Ok(parts)
    }

    /// What a copy of this card says about its chat and its level: what the card says, as the copy has
    /// the same text. A card from before the origin columns, or in a table without the engine's own,
    /// says nothing, and its copy is of an unknown chat, never an old card (R-RS27-6).
    pub(crate) fn stamp_for_copy(&self, card: &MemoryRow) -> Result<OriginStamp, StoreError> {
        if self.origin_columns_now()? != OriginColumns::Own {
            return Ok(OriginStamp::default());
        }
        let versions = self.versions(&[&card.id])?;
        let [version] = versions.as_slice() else {
            return Err(StoreError::Corrupt);
        };
        if !same_content(version, card) {
            return Err(StoreError::Busy);
        }
        let text = |name: &str| version[name].as_str().unwrap_or_default().to_owned();
        Ok(OriginStamp {
            session_key: text("sessionKey"),
            sensitivity: text("sensitivity"),
            sensitivity_source: text("sensitivitySource"),
        })
    }

    /// The shared copies of these cards in this table, as [`Self::versions`].
    pub(crate) fn copies_of(&self, originals: &[&str]) -> Result<Vec<Value>, StoreError> {
        let names = ["id", "text", "summary"].into_iter().chain(COLUMNS);
        self.read_by("sourceMemoryId", originals, names)
    }

    /// The ids each of these rows was made from: its predecessor and, for a shared copy, its original.
    pub(crate) fn made_from(&self, ids: &[&str]) -> Result<Vec<(String, Vec<String>)>, StoreError> {
        #[cfg(test)]
        faults::check_chain(&self.path)?;
        let rows = self.read_by(
            "id",
            ids,
            ["id", "previousVersion", "sourceMemoryId"].into_iter(),
        )?;
        rows.iter()
            .map(|row| {
                let id = row["id"].as_str().ok_or(StoreError::Corrupt)?;
                Ok((id.to_owned(), made_from(row).map(str::to_owned).collect()))
            })
            .collect()
    }

    /// The other way round: the ids of the rows that replaced one of these or were merged from it.
    pub(crate) fn made_of(&self, ids: &[String]) -> Result<Vec<String>, StoreError> {
        let ids: Vec<_> = ids
            .iter()
            .filter(|id| super::super::filter::uuid(id))
            .collect();
        let schema = self.schema_now()?;
        let mut made = Vec::new();
        for ids in ids.chunks(CHUNK) {
            // An ID is hexadecimal: nothing in it is a quote or a wildcard.
            let clauses: Vec<_> = [("previousVersion", ""), ("mergedFrom", "%")]
                .into_iter()
                .filter(|(column, _)| schema.index_of(column).is_ok())
                .flat_map(|(column, any)| {
                    ids.iter()
                        .map(move |id| format!("{column} LIKE '{any}{id}{any}'"))
                })
                .collect();
            if clauses.is_empty() {
                continue;
            }
            let table = self.table.clone();
            let batches = self.executor.run(async move {
                table
                    .query()
                    .select(Select::columns(&["id"]))
                    .only_if(clauses.join(" OR "))
                    .execute()
                    .await
                    .map_err(backend_error)?
                    .try_collect::<Vec<_>>()
                    .await
                    .map_err(backend_error)
            })?;
            for batch in &batches {
                let rows = row::json_rows(batch)?;
                made.extend(
                    rows.iter()
                        .filter_map(|row| Some(row["id"].as_str()?.to_owned())),
                );
            }
        }
        Ok(made)
    }

    /// The active cards nearer to a text than `distance`, nearest first and at most `limit`,
    /// reduced to id, `_distance` and what says where a card comes from. One scan of the table whatever
    /// is found: whole cards cost several times as much to read.
    pub(crate) fn chats_within(
        &self,
        vector: &[f32],
        distance: f32,
        limit: usize,
    ) -> Result<Vec<Value>, StoreError> {
        self.trusted()?;
        self.validate_vector(vector)?;
        let (table, vector) = (self.table.clone(), vector.to_vec());
        self.executor.run(async move {
            let schema = table.schema().await.map_err(backend_error)?;
            let columns = ["id", "origin", "sessionKey"]
                .into_iter()
                .filter(|name| schema.index_of(name).is_ok())
                .chain(["_distance"])
                .map(str::to_owned)
                .collect::<Vec<_>>();
            let batches = table
                .vector_search(vector)
                .map_err(backend_error)?
                .distance_range(None, Some(distance))
                .select(Select::columns(&columns))
                .only_if(super::super::filter::CAPTURE_DUPLICATE_FILTER)
                .limit(limit)
                .execute()
                .await
                .map_err(backend_error)?
                .try_collect::<Vec<_>>()
                .await
                .map_err(backend_error)?;
            let mut rows = Vec::new();
            for batch in &batches {
                rows.extend(row::json_rows(batch)?);
            }
            Ok(rows)
        })
    }

    fn read_by(
        &self,
        key: &'static str,
        ids: &[&str],
        names: impl Iterator<Item = &'static str>,
    ) -> Result<Vec<Value>, StoreError> {
        let mut rows = Vec::new();
        if ids.is_empty() {
            return Ok(rows);
        }
        let schema = self.schema_now()?;
        if schema.index_of(key).is_err() {
            return Ok(rows);
        }
        let columns = names
            .filter(|name| schema.index_of(name).is_ok())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        for chunk in ids.chunks(CHUNK) {
            let list = chunk
                .iter()
                .map(|id| super::super::filter::sql_string(id))
                .collect::<Vec<_>>()
                .join(", ");
            let table = self.table.clone();
            let columns = columns.clone();
            rows.extend(self.executor.run(async move {
                let batches = table
                    .query()
                    .select(Select::columns(&columns))
                    .only_if(format!("{key} IN ({list})"))
                    .execute()
                    .await
                    .map_err(backend_error)?
                    .try_collect::<Vec<_>>()
                    .await
                    .map_err(backend_error)?;
                let mut values = Vec::new();
                for batch in &batches {
                    values.extend(row::json_rows(batch)?);
                }
                Ok(values)
            })?);
        }
        Ok(rows)
    }
}

impl Store {
    /// What the open reminders without a person say about their chat, one value for each.
    pub(crate) fn unnamed_reminders(&self) -> Result<Vec<Value>, StoreError> {
        self.trusted()?;
        let table = self.table.clone();
        self.executor.run(async move {
            let schema = table.schema().await.map_err(backend_error)?;
            let has = |name: &&str| schema.index_of(name).is_ok();
            // A table without these columns is older than reminders.
            if !["memoryKind", "reminderStatus", "ownerUserId"]
                .iter()
                .all(has)
            {
                return Ok(Vec::new());
            }
            let columns = ["id", "origin", "sessionKey"].into_iter().filter(has);
            let columns = columns.map(str::to_owned).collect::<Vec<_>>();
            let batches = table
                .query()
                .select(Select::columns(&columns))
                .only_if(super::UNNAMED_REMINDER)
                .execute()
                .await
                .map_err(backend_error)?
                .try_collect::<Vec<_>>()
                .await
                .map_err(backend_error)?;
            let mut rows = Vec::new();
            for batch in &batches {
                rows.extend(row::json_rows(batch)?);
            }
            Ok(rows)
        })
    }
}

/// What a forecast reads of a card beside the columns of the origin check: whether it is alive and whose
/// it is.
const CARD: [&str; 12] = [
    "id",
    "text",
    "summary",
    "previousVersion",
    "status",
    "epistemicStatus",
    "expiresAt",
    "agentId",
    "storedBy",
    "ownerUserId",
    "workspaceId",
    "workspaceKey",
];

impl Store {
    /// Every row of the table as [`Self::versions`], with the columns that say whose card it is, whether
    /// it is alive and its scope. No vector, so a large table takes little.
    pub(crate) fn all_versions(&self) -> Result<Vec<Value>, StoreError> {
        let schema = self.schema_now()?;
        let columns = CARD
            .into_iter()
            .chain(["scope", "memoryClass"])
            .chain(MESSAGE)
            .chain(COLUMNS)
            .filter(|name| schema.index_of(name).is_ok())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let table = self.table.clone();
        self.executor.run(async move {
            let mut batches = table
                .query()
                .select(Select::columns(&columns))
                .execute()
                .await
                .map_err(backend_error)?;
            let mut rows = Vec::new();
            while let Some(batch) = batches.try_next().await.map_err(backend_error)? {
                rows.extend(row::json_rows(&batch)?);
            }
            Ok(rows)
        })
    }
}

/// The ids a version read by [`Store::versions`] was made from.
pub(crate) fn made_from(version: &Value) -> impl Iterator<Item = &str> {
    ["previousVersion", "sourceMemoryId"]
        .into_iter()
        .filter_map(|name| version[name].as_str())
        .filter(|id| !id.is_empty())
}

/// Whether a version read from a table of the Harness is older than its origin columns, so that nothing
/// says where the card comes from (R-RS27-6). What the engine writes holds a text there, an empty one
/// where the chat is not known, and keeps it through every rewrite.
pub(crate) fn before_origin(version: &Value) -> bool {
    let blank = |name: &str| version[name].as_str().is_none_or(str::is_empty);
    version["sessionKey"].is_null() && blank("sensitivity") && blank("sensitivitySource")
}

/// Whether a version read by [`Store::versions`] holds the text and summary of `row`.
pub(crate) fn same_content(version: &Value, row: &MemoryRow) -> bool {
    version["text"].as_str().unwrap_or_default() == row.text
        && version["summary"].as_str().unwrap_or_default() == row.summary
}

/// A table whose columns cannot be read, for tests. Recall asks from worker threads, so this goes by
/// the table and not by the thread.
#[cfg(test)]
pub(crate) mod faults {
    use crate::contract::StoreError;
    use std::{
        path::{Path, PathBuf},
        sync::{Mutex, PoisonError},
    };

    static UNREADABLE: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
    static BROKEN_CHAINS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

    pub(super) fn check(table: &Path) -> Result<(), StoreError> {
        find(&UNREADABLE, table)
    }

    pub(super) fn check_chain(table: &Path) -> Result<(), StoreError> {
        find(&BROKEN_CHAINS, table)
    }

    fn find(list: &Mutex<Vec<PathBuf>>, table: &Path) -> Result<(), StoreError> {
        let list = list.lock().unwrap_or_else(PoisonError::into_inner);
        if list.iter().any(|path| path == table) {
            return Err(StoreError::Unavailable);
        }
        Ok(())
    }

    /// Only the chain of versions of this table fails from now on.
    pub(crate) fn break_chains(table: PathBuf) {
        BROKEN_CHAINS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(table);
    }

    /// Fail every later question about this table. Test tables live in directories of their own.
    pub(crate) fn make_unreadable(table: &Path) {
        UNREADABLE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(table.to_owned());
    }
}
