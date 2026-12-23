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

impl Store {
    /// The directory this table lives in; it tells the tables of one request apart.
    pub(crate) fn location(&self) -> &Path {
        &self.path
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
        #[cfg(test)]
        faults::check(&self.path)?;
        self.trusted()?;
        let table = self.table.clone();
        // A pooled handle keeps its open-time schema; ask for the current one (R-Ü9-5b).
        let schema = self
            .executor
            .run(async move { table.schema().await.map_err(backend_error) })?;
        if !super::super::plugin_columns::origin_unverified(&schema) {
            return Ok(None);
        }
        let columns = ["id", "text", "summary"]
            .into_iter()
            .chain(COLUMNS)
            .filter(|name| schema.index_of(name).is_ok())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let mut found: HashMap<String, Value> = HashMap::with_capacity(rows.len());
        for chunk in rows.chunks(CHUNK) {
            let list = chunk
                .iter()
                .map(|row| super::super::filter::sql_string(&row.id))
                .collect::<Vec<_>>()
                .join(", ");
            let table = self.table.clone();
            let columns = columns.clone();
            let values = self.executor.run(async move {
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
            })?;
            for value in values {
                let id = value["id"].as_str().ok_or(StoreError::Corrupt)?.to_owned();
                // Two rows of one id: which of them the caller holds cannot be told.
                found
                    .entry(id)
                    .and_modify(|kept| *kept = Value::Null)
                    .or_insert(value);
            }
        }
        Ok(Some(
            rows.iter()
                .map(|row| {
                    found
                        .get(&row.id)
                        .filter(|value| {
                            value["text"].as_str().unwrap_or_default() == row.text
                                && value["summary"].as_str().unwrap_or_default() == row.summary
                        })
                        .cloned()
                        .unwrap_or(Value::Null)
                })
                .collect(),
        ))
    }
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
