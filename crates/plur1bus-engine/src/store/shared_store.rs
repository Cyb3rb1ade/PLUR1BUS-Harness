//! Explicit shared-column migration and writes; ordinary MemoryRow upserts cannot erase provenance.
use super::{backend_error, Store};
use crate::{
    contract::{StoreError, VectorSpaceIdentity},
    store::{
        origin_stamp::OriginStamp,
        row,
        shared_row::{MemoryRecord, ShareMetadata, COLUMNS},
    },
};
use futures::TryStreamExt;
use lancedb::query::{ExecutableQuery, QueryBase};
use std::path::Path;
impl Store {
    /// Create a new pool and add the exact four Node provenance columns before leasing it.
    pub fn create_shared(
        path: &Path,
        identity: &VectorSpaceIdentity,
        dim: usize,
    ) -> Result<Self, StoreError> {
        let mut store = Self::create(path, identity, dim)?;
        store.ensure_shared_columns()?;
        Ok(store)
    }
    /// Migrate an exclusively owned writable handle. Read opens never migrate columns.
    pub fn ensure_shared_columns(&mut self) -> Result<(), StoreError> {
        self.writable()?;
        if COLUMNS
            .iter()
            .all(|name| self.schema.field_with_name(name).is_ok())
        {
            return Ok(());
        }
        let table = self.table.clone();
        let missing: Vec<_> = COLUMNS
            .iter()
            .copied()
            .filter(|name| self.schema.field_with_name(name).is_err())
            .collect();
        let schema = self.executor.run(async move {
            let expressions = missing
                .iter()
                .map(|name| {
                    (
                        (*name).to_owned(),
                        if *name == "shareProvenance" {
                            "'{}'"
                        } else {
                            "''"
                        }
                        .to_owned(),
                    )
                })
                .collect();
            table
                .add_columns(
                    lancedb::table::NewColumnTransform::SqlExpressions(expressions),
                    None,
                )
                .await
                .map_err(backend_error)?;
            table.schema().await.map_err(backend_error)
        })?;
        let dim = match self
            .schema
            .field_with_name("vector")
            .map_err(|_| StoreError::Corrupt)?
            .data_type()
        {
            arrow_schema::DataType::FixedSizeList(_, dim) => *dim as usize,
            _ => return Err(StoreError::Corrupt),
        };
        row::validate_schema(&schema, dim)?;
        self.schema = schema;
        Ok(())
    }
    /// Read the common fields and share provenance together from the same Lance snapshot. Of several rows
    /// with this ID it is the one [`Store::get`] gives.
    pub fn get_record(&self, id: &str) -> Result<Option<MemoryRecord>, StoreError> {
        self.trusted()?;
        let filter = format!("id = {}", crate::store::filter::sql_string(id));
        self.current(filter, |filter| {
            let table = self.table.clone();
            self.executor.run(async move {
                let batches = table
                    .query()
                    .only_if(filter)
                    .limit(1)
                    .execute()
                    .await
                    .map_err(backend_error)?
                    .try_collect::<Vec<_>>()
                    .await
                    .map_err(backend_error)?;
                for batch in batches {
                    if let Some(value) = row::json_rows(&batch)?.into_iter().next() {
                        return MemoryRecord::decode(value).map(Some);
                    }
                }
                Ok(None)
            })
        })
    }
    /// Look up at most two active copies so duplicate idempotency keys fail closed.
    pub fn shared_by_key(&self, key: &str) -> Result<Vec<MemoryRecord>, StoreError> {
        self.trusted()?;
        if self.schema.field_with_name("shareIdempotencyKey").is_err() {
            return Err(StoreError::Corrupt);
        }
        let predicate = format!(
            "shareIdempotencyKey = {} AND status = 'active'",
            crate::store::filter::sql_string(key)
        );
        self.current(predicate, |predicate| {
            let table = self.table.clone();
            self.executor.run(async move {
                let batches = table
                    .query()
                    .only_if(predicate)
                    .limit(2)
                    .execute()
                    .await
                    .map_err(backend_error)?
                    .try_collect::<Vec<_>>()
                    .await
                    .map_err(backend_error)?;
                let mut rows = Vec::new();
                for batch in batches {
                    for value in row::json_rows(&batch)? {
                        rows.push(MemoryRecord::decode(value)?);
                    }
                }
                Ok(rows)
            })
        })
    }
    /// Any live shared copy prevents rollback of its origin, regardless of deleted-row prefixes.
    /// Filter before limiting: an old tombstoned copy cannot hide a later active one.
    pub fn has_live_shared_origin(&self, id: &str, agent: &str) -> Result<bool, StoreError> {
        self.trusted()?;
        if self.schema.field_with_name("sourceMemoryId").is_err() {
            return Ok(false);
        }
        if self.schema.field_with_name("sourceAgentId").is_err() {
            return Err(StoreError::Corrupt);
        }
        let table = self.table.clone();
        let id = crate::store::filter::sql_string(id);
        let agent = crate::store::filter::sql_string(agent);
        let live = "(status = 'active' OR status = '' OR status IS NULL)";
        let predicate = format!("sourceMemoryId = {id} AND sourceAgentId = {agent} AND {live}");
        let ambiguous = format!("{live} AND (sourceMemoryId IS NULL OR sourceMemoryId = '' OR (sourceMemoryId = {id} AND (sourceAgentId IS NULL OR sourceAgentId = '')))");
        self.executor.run(async move {
            // Missing migration defaults are not proof that an original has no shared copy.
            let unknown = table
                .query()
                .only_if(ambiguous)
                .limit(1)
                .execute()
                .await
                .map_err(backend_error)?
                .try_collect::<Vec<_>>()
                .await
                .map_err(backend_error)?;
            if unknown.iter().any(|batch| batch.num_rows() > 0) {
                return Err(StoreError::Corrupt);
            }
            let rows = table
                .query()
                .only_if(predicate)
                .limit(1)
                .execute()
                .await
                .map_err(backend_error)?
                .try_collect::<Vec<_>>()
                .await
                .map_err(backend_error)?;
            Ok(rows.iter().any(|batch| batch.num_rows() > 0))
        })
    }
    /// Shared writes retain source provenance and recheck the original's tombstone registry.
    /// The registry root is the engine's configured base, never the physical shared-pool directory.
    pub fn upsert_shared(
        &self,
        rows: &[(crate::contract::MemoryRow, ShareMetadata)],
        registry_base: &Path,
    ) -> Result<(), StoreError> {
        self.upsert_copies(rows, &OriginStamp::default(), registry_base)
    }

    /// The same for copies whose originals say `stamp` about their chat and level. The key names a peer
    /// or a group and lies in a table other people read from: it is a note for the origin check and
    /// never part of an answer.
    pub(crate) fn upsert_copies(
        &self,
        rows: &[(crate::contract::MemoryRow, ShareMetadata)],
        stamp: &OriginStamp,
        registry_base: &Path,
    ) -> Result<(), StoreError> {
        self.writable()?;
        if !COLUMNS
            .iter()
            .all(|name| self.schema.field_with_name(name).is_ok())
        {
            return Err(StoreError::InvalidInput);
        }
        if rows.is_empty() {
            return Ok(());
        }
        let mut values = Vec::new();
        let mut plain = Vec::new();
        for (row, sharing) in rows {
            if !matches!(row.scope.as_str(), "workspace" | "user")
                || sharing.source_memory_id.is_empty()
                || sharing.source_agent_id.is_empty()
                || row.agent_id != sharing.source_agent_id
                || row.stored_by != sharing.source_agent_id
            {
                return Err(StoreError::InvalidInput);
            }
            self.validate_vector(&row.vector)?;
            let registry = crate::store::tombstone::TombstoneRegistry::new(
                registry_base,
                &sharing.source_agent_id,
            )
            .map_err(|error| crate::store::tombstone::unreadable(&error))?;
            if registry
                .hides(&sharing.source_memory_id)
                .map_err(|error| crate::store::tombstone::unreadable(&error))?
            {
                return Err(StoreError::TombstoneBlocked);
            }
            crate::store::tombstone::assert_card_write_allowed(registry_base, row)?;
            let mut value = serde_json::to_value(row).map_err(|_| StoreError::Corrupt)?;
            let metadata = serde_json::to_value(sharing).map_err(|_| StoreError::Corrupt)?;
            value
                .as_object_mut()
                .ok_or(StoreError::Corrupt)?
                .extend(metadata.as_object().ok_or(StoreError::Corrupt)?.clone());
            for (name, text) in stamp.columns() {
                if !text.is_empty() && self.schema.index_of(name).is_ok() {
                    value[name] = text.into();
                }
            }
            plain.push(row.clone());
            values.push(value);
        }
        self.merge_rows(&plain, values, None)
    }
}
