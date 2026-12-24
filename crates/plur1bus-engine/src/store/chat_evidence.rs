//! The columns a table holds about where a card comes from and how private it is (RS2-3).
//!
//! The read paths decode a `MemoryRow`, which does not carry the plugin columns. This is the one place
//! that reads them back, for rows a read path already holds and the request ACL already let through.
use super::{backend_error, Store};
use crate::{
    contract::{MemoryRow, StoreError},
    store::row,
};
use futures::TryStreamExt;
use lancedb::query::{ExecutableQuery, QueryBase, Select};
use serde_json::Value;
use std::{collections::HashMap, path::Path};

/// What the origin filter reads. `sourceMemoryId` ties a shared copy to a verdict about its original.
const COLUMNS: [&str; 5] = [
    "origin",
    "sessionKey",
    "sensitivity",
    "sensitivitySource",
    "sourceMemoryId",
];
/// Identifiers per `IN` list, as for [`Store::get_many`].
const CHUNK: usize = 200;

/// The columns the origin check reads, out of a whole row as the backend returned it.
pub(crate) fn of_row(row: &Value) -> Value {
    COLUMNS
        .into_iter()
        .filter_map(|name| Some((name.to_owned(), row.get(name)?.clone())))
        .collect::<serde_json::Map<_, _>>()
        .into()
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

    /// Whether the table as it is now carries a plugin column.
    pub(crate) fn plugin_table_now(&self) -> Result<bool, StoreError> {
        let schema = self.schema_now()?;
        Ok(super::super::plugin_columns::origin_unverified(&schema))
    }

    /// The stored origin and confidentiality columns of `rows`, in their order, or `None` when the
    /// table as it is now has no plugin column (a native store).
    ///
    /// The answer is bound to the content the caller holds: a row that is gone, doubled, or has
    /// another text or summary by now gives `Value::Null`, which the origin model reads as unreadable
    /// and therefore as the strictest case. The columns of a replaced card never speak for the old text.
    pub(crate) fn chat_evidence(
        &self,
        rows: &[&MemoryRow],
    ) -> Result<Option<Vec<Value>>, StoreError> {
        let schema = self.schema_now()?;
        if !super::super::plugin_columns::origin_unverified(&schema) {
            return Ok(None);
        }
        let ids = rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>();
        let mut found: HashMap<String, Value> = HashMap::with_capacity(rows.len());
        for value in self.versions_with(&schema, &ids)? {
            let id = value["id"].as_str().ok_or(StoreError::Corrupt)?.to_owned();
            // Two rows of one id: which of them the caller holds cannot be told.
            found
                .entry(id)
                .and_modify(|kept| *kept = Value::Null)
                .or_insert(value);
        }
        Ok(Some(
            rows.iter()
                .map(|row| {
                    found
                        .get(&row.id)
                        .filter(|value| same_content(value, row))
                        .cloned()
                        .unwrap_or(Value::Null)
                })
                .collect(),
        ))
    }

    /// The rows with these ids in whatever state they are, reduced to id, content, predecessor and the
    /// columns of the origin check. For a native table without the last ones as well. An id without a
    /// row is absent.
    pub(crate) fn versions(&self, ids: &[&str]) -> Result<Vec<Value>, StoreError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        self.versions_with(&self.schema_now()?, ids)
    }

    fn versions_with(
        &self,
        schema: &arrow_schema::SchemaRef,
        ids: &[&str],
    ) -> Result<Vec<Value>, StoreError> {
        let columns = ["id", "text", "summary", "previousVersion"]
            .into_iter()
            .chain(COLUMNS)
            .filter(|name| schema.index_of(name).is_ok())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let mut rows = Vec::new();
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
                    .only_if(format!("id IN ({list})"))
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

    pub(super) fn check(table: &Path) -> Result<(), StoreError> {
        let unreadable = UNREADABLE.lock().unwrap_or_else(PoisonError::into_inner);
        if unreadable.iter().any(|path| path == table) {
            return Err(StoreError::Unavailable);
        }
        Ok(())
    }

    /// Fail every later question about this table. Test tables live in directories of their own.
    pub(crate) fn make_unreadable(table: &Path) {
        UNREADABLE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(table.to_owned());
    }
}
