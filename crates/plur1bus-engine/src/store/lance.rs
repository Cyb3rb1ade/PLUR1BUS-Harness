//! Synchronous store boundary over one dedicated Tokio runtime per store.
use super::{
    identity::canonical_identity,
    paths,
    plugin_columns::OriginColumns,
    row::{self, arrow_schema},
    schema_version, RowFilter, RowPatch, Scored, StoreSchemaVersion,
};
use crate::contract::{MemoryRow, StoreError, VectorSpaceIdentity};
use arrow_schema::SchemaRef;
use futures::TryStreamExt;
use lancedb::query::{ExecutableQuery, QueryBase};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;
use std::time::Duration;

/// Bounded read-only vector inspection for copied legacy tables.
#[path = "adopt_probe.rs"]
pub mod adopt_probe;

#[path = "migration_table.rs"]
pub(crate) mod migration_table;

#[cfg(test)]
#[allow(
    dead_code,
    reason = "this suite uses a subset of the shared physical fixtures"
)]
#[path = "../../tests/support/plugin_store.rs"]
mod plugin_store;

#[cfg(test)]
#[path = "plugin_7297_tests.rs"]
mod plugin_7297_tests;
#[cfg(test)]
#[path = "plugin_column_tests.rs"]
mod plugin_column_tests;

#[path = "capture_compare.rs"]
mod capture_compare;
#[path = "chat_evidence.rs"]
pub(crate) mod chat_evidence;
#[path = "daily_decay.rs"]
mod daily_decay;
#[path = "doubled.rs"]
mod doubled;
pub use doubled::duplicate_ids;
/// Bounded fragment statistics and compaction (RE-D161).
#[path = "fragment_optimize.rs"]
pub mod fragment_optimize;
#[path = "lexical.rs"]
mod lexical;
#[path = "memory_read.rs"]
mod memory_read;
#[path = "origin_step.rs"]
pub(crate) mod origin_step;
#[cfg(test)]
#[path = "origin_step_tests.rs"]
mod origin_step_tests;
#[path = "shared_store.rs"]
mod shared_store;

#[path = "filed_rows.rs"]
mod filed_rows;
pub(crate) use filed_rows::FiledRow;

/// Whether an opened handle permits mutations.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenMode {
    /// Inspect only.
    ReadOnly,
    /// Permit commits.
    ReadWrite,
}
/// The recorded vector-space identity compared with the requested one.
#[derive(Clone, Debug)]
pub enum IdentityStatus {
    /// A validated recorded identity.
    Verified,
    /// No identity table exists.
    Missing,
    /// The recorded identity differs from the request.
    Mismatch {
        /// The identity found on disk.
        found: Box<VectorSpaceIdentity>,
    },
}

/// The columns outside the `MemoryRow` that decide about a merge and that its successor keeps. An empty
/// text is an absent column, NULL or a card nothing is known about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct MergeColumns {
    pub(crate) session_key: String,
    pub(crate) addressed_to_agent: String,
    /// Read only: it belongs to the `MemoryRow` of the successor.
    pub(crate) origin: String,
    pub(crate) sensitivity: String,
    pub(crate) sensitivity_source: String,
}

/// R-Ü9-5 and R-Ü9-8: typed reason of every native read refusal and of every
/// job skipped on a store with plugin columns from 7.21.2 on, until Ü24 and Ü15.
pub(crate) const ORIGIN_UNVERIFIED: &str = "native-recall-origin-unverified";

/// Typed refusal of a merge whose sources are not certainly from one chat.
pub(crate) const MERGE_BINDING_MISMATCH: &str = "native-merge-chat-binding-mismatch";

type Work = Box<dyn FnOnce(&tokio::runtime::Runtime) + Send>;
struct Executor {
    sender: Option<mpsc::Sender<Work>>,
    thread: Option<JoinHandle<()>>,
}
impl Executor {
    fn new() -> Result<Self, StoreError> {
        let (sender, receiver) = mpsc::channel::<Work>();
        let (ready, result) = mpsc::sync_channel(1);
        let thread = std::thread::Builder::new()
            .name("engine-store".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build();
                match runtime {
                    Ok(runtime) => {
                        let _ = ready.send(Ok(()));
                        for work in receiver {
                            work(&runtime);
                        }
                    }
                    Err(error) => {
                        let _ = ready.send(Err(StoreError::Io { kind: error.kind() }));
                    }
                }
            })
            .map_err(|error| StoreError::Io { kind: error.kind() })?;
        result.recv().map_err(|_| StoreError::Unavailable)??;
        Ok(Self {
            sender: Some(sender),
            thread: Some(thread),
        })
    }
    fn run<F, T>(&self, future: F) -> Result<T, StoreError>
    where
        F: Future<Output = Result<T, StoreError>> + Send + 'static,
        T: Send + 'static,
    {
        let (sender, receiver) = mpsc::sync_channel(1);
        self.sender
            .as_ref()
            .ok_or(StoreError::Unavailable)?
            .send(Box::new(move |runtime| {
                let _ = sender.send(runtime.block_on(future));
            }))
            .map_err(|_| StoreError::Unavailable)?;
        receiver.recv().map_err(|_| StoreError::Unavailable)?
    }
}
impl Drop for Executor {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Identifiers per `IN` list of [`Store::get_many`].
const GET_MANY_CHUNK: usize = 200;

/// A physical `memories` table, its metadata and its runtime boundary.
pub struct Store {
    path: PathBuf,
    table: lancedb::Table,
    identity: Option<VectorSpaceIdentity>,
    status: IdentityStatus,
    schema_version: StoreSchemaVersion,
    schema: SchemaRef,
    identity_schema: Option<SchemaRef>,
    mode: OpenMode,
    executor: Executor,
    directory: super::directory::TrustedDirectory,
    pinned_roots: Vec<Arc<super::directory::TrustedDirectory>>,
    /// Bases whose sibling registries hold the deletions of this table. Empty for a table
    /// opened on its own, which then has only the registry beside its parent directory.
    registry_bases: Vec<PathBuf>,
    doubled: doubled::Doubled,
}
impl Store {
    /// Open an existing physical store without migrating its schema.
    pub fn open(
        path: &Path,
        mode: OpenMode,
        expected: Option<&VectorSpaceIdentity>,
    ) -> Result<Self, StoreError> {
        Self::open_with_executor(path, mode, expected, Executor::new()?, false)
    }
    /// Explicit shared writer recovery; reads never admit a partially migrated provenance schema.
    pub fn open_shared_write(path: &Path) -> Result<Self, StoreError> {
        Self::open_with_executor(path, OpenMode::ReadWrite, None, Executor::new()?, true)
    }
    fn open_with_executor(
        path: &Path,
        mode: OpenMode,
        expected: Option<&VectorSpaceIdentity>,
        executor: Executor,
        partial_sharing: bool,
    ) -> Result<Self, StoreError> {
        paths::assert_trusted_path(path)?;
        paths::assert_trusted_path(&path.join("memories.lance"))?;
        paths::assert_trusted_path(&path.join("_embedding_identity.lance"))?;
        if !path.is_dir() {
            return Err(StoreError::Unavailable);
        }
        let path = path
            .canonicalize()
            .map_err(|error| StoreError::Io { kind: error.kind() })?;
        let directory = super::directory::TrustedDirectory::open(&path)?;
        let path_text = directory
            .lance_path()
            .to_str()
            .ok_or(StoreError::InvalidInput)?
            .to_owned();
        let (table, identity, schema, identity_schema) = executor.run(async move {
            let connection = lancedb::connect(&path_text)
                .read_consistency_interval(Duration::ZERO)
                .execute()
                .await
                .map_err(backend_error)?;
            let table = connection
                .open_table("memories")
                .execute()
                .await
                .map_err(backend_error)?;
            let schema = table.schema().await.map_err(backend_error)?;
            let names = connection
                .table_names()
                .execute()
                .await
                .map_err(backend_error)?;
            let (identity, identity_schema) =
                if names.iter().any(|name| name == "_embedding_identity") {
                    let metadata = connection
                        .open_table("_embedding_identity")
                        .execute()
                        .await
                        .map_err(backend_error)?;
                    let identity_schema = metadata.schema().await.map_err(backend_error)?;
                    let batches = metadata
                        .query()
                        .limit(2)
                        .execute()
                        .await
                        .map_err(backend_error)?
                        .try_collect::<Vec<_>>()
                        .await
                        .map_err(backend_error)?;
                    let records = batches
                        .iter()
                        .map(row::json_rows)
                        .collect::<Result<Vec<_>, _>>()?
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>();
                    if records.len() != 1 {
                        return Err(StoreError::Corrupt);
                    }
                    let text = records[0]["identity"].as_str().ok_or(StoreError::Corrupt)?;
                    let identity: VectorSpaceIdentity =
                        serde_json::from_str(text).map_err(|_| StoreError::Corrupt)?;
                    let (identity, _, _) =
                        canonical_identity(&identity).map_err(|_| StoreError::Corrupt)?;
                    (Some(identity), Some(identity_schema))
                } else {
                    (None, None)
                };
            Ok((table, identity, schema, identity_schema))
        })?;
        let status = match (&identity, expected) {
            (Some(found), Some(expected))
                if super::identity::identity_id(found)?
                    != super::identity::identity_id(expected)? =>
            {
                IdentityStatus::Mismatch {
                    found: Box::new(found.clone()),
                }
            }
            (Some(_), _) => IdentityStatus::Verified,
            (None, _) => IdentityStatus::Missing,
        };
        if mode == OpenMode::ReadWrite && matches!(status, IdentityStatus::Mismatch { .. }) {
            return Err(StoreError::IdentityMismatch);
        }
        let dim = row::validate_open_schema(&schema, partial_sharing)?;
        if let Some(identity) = &identity {
            if identity.dimension.as_u64() != Some(dim as u64) {
                return Err(StoreError::Corrupt);
            }
        }
        let store = Self {
            path: path.clone(),
            table,
            identity,
            status,
            schema_version: schema_version::read(&path)?,
            schema,
            identity_schema,
            mode,
            executor,
            directory,
            pinned_roots: Vec::new(),
            registry_bases: Vec::new(),
            doubled: doubled::Doubled::default(),
        };
        if mode == OpenMode::ReadWrite && path.join("_lexical.lance").exists() {
            store.sync_lexical_index(true)?;
        }
        Ok(store)
    }

    /// Create a new physical agent store using the pinned Node SDK's default table options.
    pub fn create(
        path: &Path,
        identity: &VectorSpaceIdentity,
        dim: usize,
    ) -> Result<Self, StoreError> {
        Self::create_as(path, identity, dim, arrow_schema(dim)?)
    }

    /// [`Self::create`] with the columns that say where a card comes from (R-RS27-1). The pools
    /// create every table of the engine this way.
    pub fn create_own(
        path: &Path,
        identity: &VectorSpaceIdentity,
        dim: usize,
    ) -> Result<Self, StoreError> {
        Self::create_as(path, identity, dim, row::own_schema(dim)?)
    }

    fn create_as(
        path: &Path,
        identity: &VectorSpaceIdentity,
        dim: usize,
        schema: SchemaRef,
    ) -> Result<Self, StoreError> {
        let (identity, json, id) = canonical_identity(identity)?;
        if identity.dimension.as_u64() != Some(dim as u64) {
            return Err(StoreError::InvalidInput);
        }
        paths::assert_trusted_path(path)?;
        if path.join("memories.lance").exists() {
            return Err(StoreError::InvalidInput);
        }
        let base = path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .ok_or(StoreError::InvalidInput)?;
        schema_version::initialize_base(
            base,
            &chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            env!("CARGO_PKG_VERSION"),
        )?;
        paths::secure_dir(path)?;
        let directory = super::directory::TrustedDirectory::open(path)?;
        let path_text = directory
            .lance_path()
            .to_str()
            .ok_or(StoreError::InvalidInput)?
            .to_owned();
        let executor = Executor::new()?;
        executor.run(async move {
            let connection = lancedb::connect(&path_text)
                .read_consistency_interval(Duration::ZERO)
                .execute()
                .await
                .map_err(backend_error)?;
            // Node MemoryDB passes no createTable option: the identical pinned Rust backend defaults apply.
            connection
                .create_empty_table("memories", schema)
                .execute()
                .await
                .map_err(backend_error)?;
            let schema = Arc::new(arrow_schema::Schema::new(vec![
                arrow_schema::Field::new("identity", arrow_schema::DataType::Utf8, true),
                arrow_schema::Field::new("identityId", arrow_schema::DataType::Utf8, true),
            ]));
            let batch = arrow_array::RecordBatch::try_new(
                schema.clone(),
                vec![
                    Arc::new(arrow_array::StringArray::from(vec![json])),
                    Arc::new(arrow_array::StringArray::from(vec![id])),
                ],
            )
            .map_err(|_| StoreError::Corrupt)?;
            connection
                .create_table(
                    "_embedding_identity",
                    arrow_array::RecordBatchIterator::new(vec![Ok(batch)], schema),
                )
                .execute()
                .await
                .map_err(backend_error)?;
            Ok(())
        })?;
        Self::open_with_executor(path, OpenMode::ReadWrite, Some(&identity), executor, false)
    }
    /// Internal physical route binding for durable original-caller receipts.
    pub(crate) fn physical_binding(&self) -> Result<(PathBuf, (u64, u64)), StoreError> {
        self.trusted()?;
        Ok((
            self.directory.path().to_owned(),
            self.directory.identity_parts(),
        ))
    }
    /// The recorded identity, when present.
    pub fn identity(&self) -> Option<&VectorSpaceIdentity> {
        self.identity.as_ref()
    }
    /// The identity comparison performed at open.
    pub fn identity_status(&self) -> IdentityStatus {
        self.status.clone()
    }
    /// The persisted schema marker; no migration is performed.
    pub fn schema_version(&self) -> StoreSchemaVersion {
        self.schema_version
    }
    /// The memory table's exact Arrow schema.
    pub fn arrow_schema(&self) -> SchemaRef {
        self.schema.clone()
    }
    /// Neutral schemas of the memory and optional identity table.
    pub fn schema_text(&self) -> String {
        let mut text = format!("[memories]\n{}", row::schema_text(&self.schema));
        if let Some(schema) = &self.identity_schema {
            text.push_str(&format!(
                "[_embedding_identity]\n{}",
                row::schema_text(schema)
            ));
        }
        text
    }
    /// Count committed memory rows.
    pub fn count(&self, filter: &RowFilter) -> Result<usize, StoreError> {
        self.trusted()?;
        let table = self.table.clone();
        let filter = filter.to_sql()?;
        self.executor
            .run(async move { table.count_rows(Some(filter)).await.map_err(backend_error) })
    }
    /// Whether one row matches `predicate`, `None` when `left` was not enough to tell. Reads no
    /// memory content.
    pub(crate) fn any_row(
        &self,
        predicate: String,
        left: Duration,
    ) -> Result<Option<bool>, StoreError> {
        self.trusted()?;
        let table = self.table.clone();
        self.executor.run(async move {
            let search = async {
                table
                    .query()
                    .only_if(predicate)
                    .select(lancedb::query::Select::columns(&["id"]))
                    .limit(1)
                    .execute()
                    .await
                    .map_err(backend_error)?
                    .try_collect::<Vec<_>>()
                    .await
                    .map_err(backend_error)
            };
            match tokio::time::timeout(left, search).await {
                Ok(batches) => Ok(Some(batches?.iter().any(|batch| batch.num_rows() > 0))),
                Err(_) => Ok(None),
            }
        })
    }
    /// Under which workspace and by whom each live card is filed. Reads no memory content.
    pub(crate) fn filed_rows(&self) -> Result<Vec<FiledRow>, StoreError> {
        self.trusted()?;
        let table = self.table.clone();
        let columns: Vec<_> = FiledRow::COLUMNS
            .into_iter()
            .filter(|name| self.schema.field_with_name(name).is_ok())
            .collect();
        self.executor.run(async move {
            let batches = table
                .query()
                .select(lancedb::query::Select::columns(&columns))
                .execute()
                .await
                .map_err(backend_error)?
                .try_collect::<Vec<_>>()
                .await
                .map_err(backend_error)?;
            Ok(batches.iter().flat_map(FiledRow::live).collect())
        })
    }
    /// Inspect missing owner keys without reading any memory content or assigning ownership.
    pub fn count_ownerless_rows(&self) -> Result<usize, StoreError> {
        self.trusted()?;
        let table = self.table.clone();
        let has_owner = self.schema.field_with_name("ownerUserId").is_ok();
        let predicate = has_owner.then(|| "ownerUserId IS NULL OR ownerUserId = ''".to_owned());
        self.executor
            .run(async move { table.count_rows(predicate).await.map_err(backend_error) })
    }

    /// Read committed rows up to the requested limit.
    pub fn scan(&self, filter: &RowFilter, limit: usize) -> Result<Vec<MemoryRow>, StoreError> {
        self.scan_where(filter.to_sql()?, limit)
    }

    /// Pinned reminder-key lookup. Caller-bound capture code authenticates returned row ownership.
    pub(crate) fn capture_reminders(
        &self,
        agent: &str,
        workspaces: &[&str],
        key: &str,
    ) -> Result<Vec<MemoryRow>, StoreError> {
        use super::filter::sql_string;
        let workspaces = workspaces.iter().map(|name| sql_string(name));
        self.scan_where(format!("memoryKind = 'reminder' AND storedBy = {} AND workspaceKey IN ({}) AND reminderKey = {}",
            sql_string(agent), workspaces.collect::<Vec<_>>().join(", "), sql_string(key)), 20)
    }

    pub(crate) fn reminders_for_dispatch(
        &self,
        scope: &RowFilter,
        now: i64,
    ) -> Result<Vec<MemoryRow>, StoreError> {
        self.scan_where(format!("{} AND {}", scope.to_sql()?, reminder_due(now)), 50)
    }

    pub(crate) fn rem_candidates(
        &self,
        scope: &RowFilter,
        week: std::ops::Range<i64>,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<MemoryRow>, StoreError> {
        self.scan_page(rem_candidate_predicate(scope, week)?, offset, limit)
    }

    pub(crate) fn skill_evidence(
        &self,
        scope: &RowFilter,
        limit: usize,
    ) -> Result<Vec<MemoryRow>, StoreError> {
        self.scan_where(
            format!(
                "{} AND id != '__schema__' AND
                 (memoryClass IS NULL OR memoryClass != 'dream') AND
                 epistemicStatus IN ('observed', 'corroborated', 'trusted') AND
                 category IN ('decision', 'fact', 'strategy', 'preference', 'workspace_rule', 'user_preference')",
                scope.to_sql()?,
            ),
            limit,
        )
    }

    pub(crate) fn rem_neighbors(
        &self,
        scope: &RowFilter,
        week: std::ops::Range<i64>,
        vector: &[f32],
        limit: usize,
    ) -> Result<Vec<Scored<MemoryRow>>, StoreError> {
        self.search_where(vector, limit, rem_candidate_predicate(scope, week)?)
    }

    /// What is due of the reminders `scope` names and of those made before reminders named their person,
    /// under the key `chat` or one that goes on behind it. Whether that is a thread of the chat, the
    /// caller has to ask.
    pub(crate) fn reminders_for_recall(
        &self,
        scope: &RowFilter,
        chat: Option<&str>,
        now: i64,
    ) -> Result<Vec<MemoryRow>, StoreError> {
        let mut whose = format!("({})", scope.to_sql()?);
        if let Some(chat) = chat.filter(|_| self.schema.index_of("sessionKey").is_ok()) {
            let chat = super::filter::sql_string(chat);
            let within = format!("sessionKey = {chat} OR starts_with(sessionKey, {chat} || ':')");
            whose = format!("({whose} OR ({UNNAMED_REMINDER} AND ({within})))");
        }
        self.scan_where(
            format!(
                "{whose} AND ({} OR (reminderStatus = 'pending' AND remindAt > 0 AND remindAt <= {now}))",
                reminder_due(now)
            ),
            50,
        )
    }

    /// Note that these reminders were shown. One that changed since it was read stays as it is.
    pub(crate) fn present_reminders(
        &self,
        rows: &[&MemoryRow],
        now: i64,
    ) -> Result<usize, StoreError> {
        self.writable()?;
        if rows.is_empty() || !rows.iter().all(|row| super::filter::uuid(&row.id)) {
            return Err(StoreError::InvalidInput);
        }
        let unchanged = rows
            .iter()
            .map(|row| format!("({})", unchanged_reminder(row)));
        let patch = RowPatch {
            reminder_status: Some("presented".into()),
            reminded_at: Some(now as f64),
            ..RowPatch::default()
        };
        self.patch_where(unchanged.collect::<Vec<_>>().join(" OR "), &patch, None)
    }

    pub(crate) fn dispatch_reminder(
        &self,
        scope: &RowFilter,
        row: &MemoryRow,
        patch: &RowPatch,
        due_at: Option<i64>,
    ) -> Result<usize, StoreError> {
        self.writable()?;
        if !super::filter::uuid(&row.id) {
            return Err(StoreError::InvalidInput);
        }
        let due = due_at.map_or_else(|| "true".into(), reminder_due);
        let unchanged = unchanged_reminder(row);
        let predicate = format!("{} AND {due} AND {unchanged}", scope.to_sql()?);
        // One reminder, also where a second row says the same.
        Ok(self.patch_where(predicate, patch, Some(row))?.min(1))
    }

    /// Read the pinned bounded page of unconfirmed criticals for an exact background owner.
    pub(crate) fn stale_criticals(
        &self,
        scope: &RowFilter,
        cutoff: i64,
    ) -> Result<Vec<MemoryRow>, StoreError> {
        let open = super::grown_columns::confirmed_literal(&self.schema, false);
        self.scan_where(
            self.single(stale_critical_predicate(scope, cutoff, open)?)?,
            500,
        )
    }

    /// Expire the same row only if its live scope, type and unconfirmed status still match.
    pub(crate) fn expire_critical(
        &self,
        scope: &RowFilter,
        cutoff: i64,
        row: &MemoryRow,
    ) -> Result<usize, StoreError> {
        use super::filter::sql_string;
        self.writable()?;
        self.refuse_doubled(&row.id)?;
        let open = super::grown_columns::confirmed_literal(&self.schema, false);
        let predicate = format!(
            "{} AND id = {} AND type = {} AND agentId = {} AND storedBy = {} AND workspaceKey = {}",
            stale_critical_predicate(scope, cutoff, open)?,
            sql_string(&row.id),
            sql_string(&row.type_),
            sql_string(&row.agent_id),
            sql_string(&row.stored_by),
            sql_string(&row.workspace_key)
        );
        let table = self.table.clone();
        let confirmed = super::grown_columns::confirmed_literal(&self.schema, true);
        self.executor.run(async move {
            let result = table
                .update()
                .only_if(predicate)
                .column("confirmed", confirmed)
                .column("type", "'note'")
                .execute()
                .await
                .map_err(backend_error)?;
            usize::try_from(result.rows_updated).map_err(|_| StoreError::Corrupt)
        })
    }

    pub(crate) fn recent_unclassified(
        &self,
        scope: &RowFilter,
    ) -> Result<Vec<MemoryRow>, StoreError> {
        self.scan_where(self.single(unclassified_predicate(scope)?)?, 500)
    }

    pub(crate) fn classify_critical_row(
        &self,
        scope: &RowFilter,
        row: &MemoryRow,
        kind: &str,
    ) -> Result<usize, StoreError> {
        use super::filter::{sql_string, uuid};
        self.writable()?;
        if !uuid(&row.id)
            || (kind != "fakt"
                && kind != "note"
                && !crate::capture::critical::TYPES.contains(&kind))
        {
            return Err(StoreError::InvalidInput);
        }
        self.refuse_doubled(&row.id)?;
        let binding = [
            ("id", row.id.as_str()),
            ("agentId", row.agent_id.as_str()),
            ("storedBy", row.stored_by.as_str()),
            ("workspaceKey", row.workspace_key.as_str()),
            ("text", row.text.as_str()),
            ("summary", row.summary.as_str()),
            ("sourceMessageRole", row.source_message_role.as_str()),
        ]
        .map(|(column, value)| format!("{column} = {}", sql_string(value)))
        .join(" AND ");
        let predicate = format!(
            "{} AND {binding} AND versionNumber = {} AND updatedAt = {}",
            unclassified_predicate(scope)?,
            number(&row.version_number),
            number(&row.updated_at),
        );
        let kind = sql_string(kind);
        let table = self.table.clone();
        self.executor.run(async move {
            let result = table
                .update()
                .only_if(predicate)
                .column("type", kind)
                .execute()
                .await
                .map_err(backend_error)?;
            usize::try_from(result.rows_updated).map_err(|_| StoreError::Corrupt)
        })
    }

    pub(crate) fn pending_job_refinement(
        &self,
        scope: &RowFilter,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<MemoryRow>, StoreError> {
        self.scan_page(
            self.single(format!("{} AND {REFINE_PENDING}", scope.to_sql()?))?,
            offset,
            limit,
        )
    }

    pub(crate) fn refine_pending_row(
        &self,
        scope: &RowFilter,
        row: &MemoryRow,
        patch: &RowPatch,
    ) -> Result<usize, StoreError> {
        use super::filter::{sql_string, uuid};
        self.writable()?;
        if !uuid(&row.id) {
            return Err(StoreError::InvalidInput);
        }
        self.refuse_doubled(&row.id)?;
        let binding = [
            ("id", row.id.as_str()),
            ("agentId", row.agent_id.as_str()),
            ("storedBy", row.stored_by.as_str()),
            ("workspaceKey", row.workspace_key.as_str()),
            ("text", row.text.as_str()),
            ("category", row.category.as_str()),
            ("emotionStatus", row.emotion_status.as_str()),
            ("importanceStatus", row.importance_status.as_str()),
        ]
        .map(|(column, value)| {
            if value.is_empty() {
                format!("({column} IS NULL OR {column} = '')")
            } else {
                format!("{column} = {}", sql_string(value))
            }
        })
        .join(" AND ");
        let status = RowFilter {
            status: Some(if row.status.is_empty() {
                "active".into()
            } else {
                row.status.clone()
            }),
            ..RowFilter::default()
        }
        .to_sql()?;
        let predicate = format!(
            "{} AND {REFINE_PENDING} AND {binding} AND {status} AND versionNumber = {} AND updatedAt = {} AND importance = {}",
            scope.to_sql()?, number(&row.version_number), number(&row.updated_at), row.importance,
        );
        self.patch_where(predicate, patch, Some(row))
    }

    pub(crate) fn gc_rows(
        &self,
        scope: &RowFilter,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<MemoryRow>, StoreError> {
        self.scan_page(self.single(gc_predicate(scope)?)?, offset, limit)
    }

    pub(crate) fn archive_gc_row(
        &self,
        scope: &RowFilter,
        row: &MemoryRow,
    ) -> Result<usize, StoreError> {
        self.writable()?;
        self.refuse_doubled(&row.id)?;
        use super::filter::sql_string;
        let binding = [
            ("id", row.id.as_str()),
            ("agentId", row.agent_id.as_str()),
            ("storedBy", row.stored_by.as_str()),
            ("workspaceKey", row.workspace_key.as_str()),
            ("text", row.text.as_str()),
            ("summary", row.summary.as_str()),
        ]
        .map(|(column, value)| format!("{column} = {}", sql_string(value)))
        .join(" AND ");
        let predicate =
            format!(
            "{} AND {binding} AND versionNumber = {} AND memoryStrength = {} AND updatedAt = {}",
            gc_predicate(scope)?, number(&row.version_number), row.memory_strength,
            number(&row.updated_at)
        );
        let table = self.table.clone();
        self.maintain_lexical(self.executor.run(async move {
            let result = table
                .update()
                .only_if(predicate)
                .column("status", "'archived'")
                .execute()
                .await
                .map_err(backend_error)?;
            usize::try_from(result.rows_updated).map_err(|_| StoreError::Corrupt)
        }))
    }

    fn scan_where(&self, filter: String, limit: usize) -> Result<Vec<MemoryRow>, StoreError> {
        self.scan_page(filter, 0, limit)
    }

    fn scan_page(
        &self,
        filter: String,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<MemoryRow>, StoreError> {
        self.trusted()?;
        if limit == 0 {
            return Ok(Vec::new());
        }
        self.current(filter, |filter| {
            let table = self.table.clone();
            self.executor.run(async move {
                let batches = table
                    .query()
                    .only_if(filter)
                    .offset(offset)
                    .limit(limit)
                    .execute()
                    .await
                    .map_err(backend_error)?
                    .try_collect::<Vec<_>>()
                    .await
                    .map_err(backend_error)?;
                row::from_batches(&batches)
            })
        })
    }
    /// Read one row by its exact persisted identifier. Of several with this ID it is the one that counts
    /// (`doubled.rs`), and a deleted one only where all are deleted.
    pub fn get(&self, id: &str) -> Result<Option<MemoryRow>, StoreError> {
        self.trusted()?;
        if self.may_be_doubled(id)? {
            return Ok(self.rows_of(id)?.into_iter().next());
        }
        let table = self.table.clone();
        let filter = format!("id = {}", super::filter::sql_string(id));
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
            Ok(row::from_batches(&batches)?.into_iter().next())
        })
    }
    /// Read the rows with these exact persisted identifiers, two hundred per table pass
    /// instead of one pass each. An identifier without a row is absent from the result; the
    /// caller keeps its own order. Each row is what [`Store::get`] returns for its identifier.
    pub fn get_many(&self, ids: &[&str]) -> Result<HashMap<String, MemoryRow>, StoreError> {
        // No identifier, no read: the same as no `get` call at all.
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        self.trusted()?;
        let mut wanted: Vec<&str> = Vec::with_capacity(ids.len());
        let mut seen = HashSet::with_capacity(ids.len());
        for id in ids {
            if seen.insert(*id) {
                wanted.push(id);
            }
        }
        let mut rows = HashMap::with_capacity(wanted.len());
        for chunk in wanted.chunks(GET_MANY_CHUNK) {
            let table = self.table.clone();
            let list = chunk
                .iter()
                .map(|id| super::filter::sql_string(id))
                .collect::<Vec<_>>()
                .join(", ");
            let filter = format!("id IN ({list})");
            let found = self.executor.run(async move {
                let batches = table
                    .query()
                    .only_if(filter)
                    .execute()
                    .await
                    .map_err(backend_error)?
                    .try_collect::<Vec<_>>()
                    .await
                    .map_err(backend_error)?;
                row::from_batches(&batches)
            })?;
            for row in found {
                // The filter is exact; a row outside the asked set would be a backend fault.
                if seen.contains(row.id.as_str()) {
                    doubled::keep(&mut rows, row);
                }
            }
        }
        Ok(rows)
    }
    fn tombstone_context<'a>(&self, row: &'a MemoryRow) -> std::borrow::Cow<'a, MemoryRow> {
        if !row.agent_id.is_empty() || !row.stored_by.is_empty() {
            return std::borrow::Cow::Borrowed(row);
        }
        let mut context = row.clone();
        context.agent_id = self
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("")
            .to_owned();
        std::borrow::Cow::Owned(context)
    }
    /// The bases whose sibling registries guard this table. Deletions are recorded beside the
    /// configured base, which a namespace or a re-embedding generation separates from the table.
    fn registry_bases(&self) -> Result<Vec<&Path>, StoreError> {
        if self.registry_bases.is_empty() {
            return Ok(vec![self.path.parent().ok_or(StoreError::InvalidInput)?]);
        }
        Ok(self.registry_bases.iter().map(PathBuf::as_path).collect())
    }
    /// Ask every registry. A deletion on record outweighs one that cannot be read, so a text
    /// known to be forgotten is settled and not offered again.
    fn assert_registries(
        &self,
        check: impl Fn(&Path) -> Result<(), StoreError>,
    ) -> Result<(), StoreError> {
        let mut refused = Ok(());
        for base in self.registry_bases()? {
            match check(base) {
                Ok(()) => {}
                Err(StoreError::TombstoneBlocked) => return Err(StoreError::TombstoneBlocked),
                Err(error) => refused = refused.and(Err(error)),
            }
        }
        refused
    }
    /// Refuse a card text that any registry of this table records as forgotten.
    pub(crate) fn assert_card_write_allowed(&self, row: &MemoryRow) -> Result<(), StoreError> {
        let row = self.tombstone_context(row);
        self.assert_registries(|base| super::tombstone::assert_card_write_allowed(base, &row))
    }
    pub(crate) fn bind_registry_bases(&mut self, bases: Vec<PathBuf>) {
        self.registry_bases = bases;
    }
    pub(crate) fn bind_pool_roots(
        &mut self,
        roots: Vec<Arc<super::directory::TrustedDirectory>>,
    ) -> Result<(), StoreError> {
        for root in &roots {
            root.assert_unchanged()?;
            if !self.path.starts_with(root.path()) {
                return Err(StoreError::UntrustedPath);
            }
        }
        self.pinned_roots = roots;
        self.trusted()
    }
    fn trusted(&self) -> Result<(), StoreError> {
        for root in &self.pinned_roots {
            root.assert_unchanged()?;
        }
        self.directory.assert_unchanged()?;
        paths::assert_trusted_path(&self.path)?;
        paths::assert_trusted_path(&self.path.join("memories.lance"))
    }
    fn writable(&self) -> Result<(), StoreError> {
        self.trusted()?;
        if self.mode == OpenMode::ReadOnly {
            return Err(StoreError::ReadOnly);
        }
        let table = self.table.clone();
        let actual = self
            .executor
            .run(async move { table.schema().await.map_err(backend_error) })?;
        if actual.fields() != self.schema.fields() {
            row::validate_open_schema(&actual, true)?;
            // This handle was opened on a different physical layout. It must be
            // reopened rather than writing a batch with a stale field list.
            return Err(StoreError::Busy);
        }
        Ok(())
    }
    fn maintain_lexical<T>(&self, result: Result<T, StoreError>) -> Result<T, StoreError> {
        let value = result?;
        if self.path.join("_lexical.lance").exists() {
            self.ensure_text_index()?;
        }
        Ok(value)
    }

    /// Lookup a complete memory ID, source URL or source turn in the current time window.
    pub fn exact_recall(
        &self,
        query: &str,
        scope: &RowFilter,
        limit: usize,
    ) -> Result<Vec<MemoryRow>, StoreError> {
        let query = query.trim();
        if query.is_empty() || query.len() > 4096 || limit == 0 {
            return Ok(Vec::new());
        }
        let literal = super::filter::sql_string(query);
        let terms = ["id", "sourceUrl", "sourceTurnId", "reminderKey"]
            .into_iter()
            .filter(|column| self.schema.field_with_name(column).is_ok())
            .map(|column| format!("{column} = {literal}"))
            .collect::<Vec<_>>()
            .join(" OR ");
        self.scan_where(format!("({}) AND ({terms})", scope.to_sql()?), limit)
    }

    /// Search using Lance's default metric and safely rendered predicates.
    pub fn search(
        &self,
        vector: &[f32],
        limit: usize,
        filter: &RowFilter,
    ) -> Result<Vec<Scored<MemoryRow>>, StoreError> {
        self.search_where(vector, limit, filter.to_sql()?)
    }
    fn search_where(
        &self,
        vector: &[f32],
        limit: usize,
        filter: String,
    ) -> Result<Vec<Scored<MemoryRow>>, StoreError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        self.trusted()?;
        self.validate_vector(vector)?;
        self.current(filter, |filter| {
            let table = self.table.clone();
            let vector = vector.to_vec();
            self.executor.run(async move {
                let batches = table
                    .vector_search(vector)
                    .map_err(backend_error)?
                    .only_if(filter)
                    .limit(limit)
                    .execute()
                    .await
                    .map_err(backend_error)?
                    .try_collect::<Vec<_>>()
                    .await
                    .map_err(backend_error)?;
                let mut rows = Vec::new();
                for batch in batches {
                    for mut value in row::json_rows(&batch)? {
                        let distance = value
                            .as_object_mut()
                            .and_then(|row| row.remove("_distance"))
                            .and_then(|value| value.as_f64())
                            .ok_or(StoreError::Corrupt)?
                            as f32;
                        rows.push(Scored {
                            row: row::decode_row(value)?,
                            distance,
                        });
                    }
                }
                Ok(rows)
            })
        })
    }
    fn validate_vector(&self, vector: &[f32]) -> Result<(), StoreError> {
        let dim = match self
            .schema
            .field_with_name("vector")
            .map_err(|_| StoreError::Corrupt)?
            .data_type()
        {
            arrow_schema::DataType::FixedSizeList(_, dim) => *dim as usize,
            _ => return Err(StoreError::Corrupt),
        };
        if vector.len() != dim || vector.iter().any(|value| !value.is_finite()) {
            return Err(StoreError::InvalidInput);
        }
        Ok(())
    }
    /// Any column a plugin adds to `memories` beyond the engine's own contract. A table
    /// without one is written exactly as before (R-Ü9-1 leaves such stores unchanged).
    pub(super) fn has_plugin_columns(&self) -> bool {
        self.schema
            .fields()
            .iter()
            .any(|field| super::plugin_columns::contains(field.name()))
    }
    /// A text or summary patch of a table with plugin columns runs on a checked
    /// snapshot; every other patch, and every table without plugin columns, takes
    /// the backend's own update with its default conflict retries.
    pub(super) fn snapshot_bound_content(&self, patch: &RowPatch) -> bool {
        (patch.text.is_some() || patch.summary.is_some()) && self.has_plugin_columns()
    }
    /// Who added the origin columns, as far as this handle knows.
    pub(super) fn origin_columns(&self) -> OriginColumns {
        super::plugin_columns::origin_columns(&self.schema)
    }

    /// True when the table carries a plugin column from 7.21.2 on (R-Ü9-5,
    /// R-RS2-0) that the Harness did not add itself. Native content reads
    /// refuse such a store until Ü24 and Ü15.
    pub fn carries_unverified_origin(&self) -> bool {
        super::plugin_columns::origin_unverified(&self.schema)
    }

    /// R-Ü9-5b: the same check against the table as it is now. A pooled handle
    /// keeps the schema it was opened with, so a table that gained the columns
    /// after the open (a restore or a copy put in place, a plugin writer) is
    /// only seen by re-reading the latest version. A failure to read it is an
    /// error, never an answer: the lock does not open because it could not look.
    pub fn origin_unverified_now(&self) -> Result<bool, StoreError> {
        #[cfg(test)]
        if read_lock_lifted() {
            return Ok(false);
        }
        if self.carries_unverified_origin() {
            return Ok(true);
        }
        self.trusted()?;
        let table = self.table.clone();
        let schema = self
            .executor
            .run(async move { table.schema().await.map_err(backend_error) })?;
        Ok(super::plugin_columns::origin_unverified(&schema))
    }

    /// What a merge asks about each requested row, in request order. `None` on a table without any
    /// origin column. A missing row is `InvalidInput`.
    pub(crate) fn merge_columns(
        &self,
        ids: &[&str],
    ) -> Result<Option<Vec<MergeColumns>>, StoreError> {
        self.trusted()?;
        if self.origin_columns() == OriginColumns::Absent {
            return Ok(None);
        }
        let columns = [
            "id",
            "sessionKey",
            "addressedToAgent",
            "origin",
            "sensitivity",
            "sensitivitySource",
        ]
        .into_iter()
        .filter(|name| self.schema.index_of(name).is_ok())
        .map(str::to_owned)
        .collect::<Vec<_>>();
        let list = ids
            .iter()
            .map(|id| super::filter::sql_string(id))
            .collect::<Vec<_>>()
            .join(", ");
        let table = self.table.clone();
        let found = self.executor.run(async move {
            let batches = table
                .query()
                .select(lancedb::query::Select::columns(&columns))
                .only_if(format!("id IN ({list})"))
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
        })?;
        let text = |row: &serde_json::Value, name: &str| {
            row.get(name)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        ids.iter()
            .map(|id| {
                let mut matching = found.iter().filter(|row| row["id"] == *id);
                let row = matching.next().ok_or(StoreError::InvalidInput)?;
                if matching.next().is_some() {
                    return Err(StoreError::DuplicateId);
                }
                Ok(MergeColumns {
                    session_key: text(row, "sessionKey"),
                    addressed_to_agent: text(row, "addressedToAgent"),
                    origin: text(row, "origin"),
                    sensitivity: text(row, "sensitivity"),
                    sensitivity_source: text(row, "sensitivitySource"),
                })
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some)
    }

    /// Insert a merge successor with these columns. Every other opaque column takes its default, as
    /// for any new native row.
    pub(crate) fn upsert_bound(
        &self,
        next: &MemoryRow,
        kept: &MergeColumns,
    ) -> Result<(), StoreError> {
        self.upsert_with(
            next,
            &[
                ("sessionKey", &kept.session_key),
                ("addressedToAgent", &kept.addressed_to_agent),
                ("sensitivity", &kept.sensitivity),
                ("sensitivitySource", &kept.sensitivity_source),
            ],
        )
    }

    /// Insert a new card with the chat it was made in (RS2-7a), as far as the table has columns
    /// for it. Every other opaque column takes its default.
    pub(crate) fn upsert_stamped(
        &self,
        row: &MemoryRow,
        stamp: &super::origin_stamp::OriginStamp,
    ) -> Result<(), StoreError> {
        let columns = stamp.columns();
        if self.origin_columns() != OriginColumns::Own {
            return self.upsert_with(row, &columns);
        }
        // A new card in a table of the Harness has no earlier row to take values from, so none is read.
        let values = self.values_with(row, &columns)?;
        self.insert_new(row, &values)
    }

    fn upsert_with(&self, next: &MemoryRow, columns: &[(&str, &str)]) -> Result<(), StoreError> {
        let values = self.values_with(next, columns)?;
        self.merge_rows(std::slice::from_ref(next), values, None)
    }

    /// Check a card for writing and give its values, with `columns` as far as the table has them.
    fn values_with(
        &self,
        next: &MemoryRow,
        columns: &[(&str, &str)],
    ) -> Result<Vec<serde_json::Value>, StoreError> {
        self.writable()?;
        self.assert_card_write_allowed(next)?;
        self.validate_vector(&next.vector)?;
        let mut values = row::row_values(std::slice::from_ref(next))?;
        let object = values
            .first_mut()
            .and_then(serde_json::Value::as_object_mut)
            .ok_or(StoreError::Corrupt)?;
        for &(name, value) in columns {
            if self.schema.index_of(name).is_ok() {
                object.insert(name.to_owned(), value.into());
            }
        }
        Ok(values)
    }

    fn insert_new(&self, row: &MemoryRow, values: &[serde_json::Value]) -> Result<(), StoreError> {
        self.refuse_doubled(&row.id)?;
        self.note_rounding(row.half_life_days.as_f64());
        let batch = row::values_to_batch(std::slice::from_ref(row), values, self.schema.clone())?;
        self.merge_batch(batch)
    }

    /// The row as this table will hold it, which is what a later comparison has to expect.
    pub(crate) fn fitted(&self, row: MemoryRow) -> Result<MemoryRow, StoreError> {
        self.note_rounding(row.half_life_days.as_f64());
        super::grown_columns::fitted(&self.schema, row)
    }

    fn note_rounding(&self, half_lives: impl IntoIterator<Item = f64>) {
        super::grown_columns::note_rounding(&self.path, &self.schema, half_lives);
    }

    /// Merge rows on their ID; success is returned only after Lance commits.
    pub fn upsert(&self, rows: &[MemoryRow]) -> Result<(), StoreError> {
        self.upsert_checked(rows, None)
    }

    fn upsert_checked(
        &self,
        rows: &[MemoryRow],
        predecessor: Option<&MemoryRow>,
    ) -> Result<(), StoreError> {
        self.writable()?;
        if rows.is_empty() {
            return Ok(());
        }
        for row in rows {
            self.assert_card_write_allowed(row)?;
            self.validate_vector(&row.vector)?;
        }
        self.merge_rows(rows, row::row_values(rows)?, predecessor)
    }

    pub(crate) fn upsert_successor(
        &self,
        old: &MemoryRow,
        next: &MemoryRow,
    ) -> Result<(), StoreError> {
        // Only the versioning paths supply an authorized source snapshot.
        // A row's previousVersion field alone never authorizes a transfer.
        // Values stay within one unchanged binding: same scope, owner, writer
        // and workspace. User and workspace cards in the agent's own store
        // are corrected like private ones (R-Ü9-1).
        self.refuse_doubled(&old.id)?;
        if !self
            .schema
            .fields()
            .iter()
            .any(|field| super::plugin_columns::contains(field.name()))
        {
            return self.upsert(std::slice::from_ref(next));
        }
        if old.id == next.id
            || next.previous_version != old.id
            || next.scope != old.scope
            || next.agent_id != old.agent_id
            || next.stored_by != old.stored_by
            || next.workspace_id != old.workspace_id
            || next.workspace_key != old.workspace_key
            || next.owner_user_id != old.owner_user_id
            || self.schema.index_of("shareIdempotencyKey").is_ok()
        {
            return Err(StoreError::InvalidInput);
        }
        self.upsert_checked(std::slice::from_ref(next), Some(old))
    }

    fn merge_rows(
        &self,
        rows: &[MemoryRow],
        values: Vec<serde_json::Value>,
        predecessor: Option<&MemoryRow>,
    ) -> Result<(), StoreError> {
        let mut ids = HashSet::with_capacity(rows.len());
        for row in rows {
            self.refuse_doubled(&row.id)?;
            // Two new rows with one ID would both be inserted.
            if !ids.insert(row.id.as_str()) {
                return Err(StoreError::InvalidInput);
            }
        }
        self.note_rounding(rows.iter().filter_map(|row| row.half_life_days.as_f64()));
        let table = self.table.clone();
        let schema = self.schema.clone();
        if schema
            .fields()
            .iter()
            .any(|field| super::plugin_columns::contains(field.name()))
        {
            return self.maintain_lexical(self.executor.run(
                super::plugin_columns::merge_preserving(
                    table,
                    schema,
                    rows.to_vec(),
                    values,
                    predecessor.cloned(),
                ),
            ));
        }
        self.merge_batch(row::values_to_batch(rows, &values, schema)?)
    }

    fn merge_batch(&self, batch: arrow_array::RecordBatch) -> Result<(), StoreError> {
        let table = self.table.clone();
        let schema = self.schema.clone();
        self.maintain_lexical(self.executor.run(async move {
            let batches = arrow_array::RecordBatchIterator::new(vec![Ok(batch)], schema);
            let mut merge = table.merge_insert(&["id"]);
            // Lance plans the two together without reading the whole table. An insert alone does not.
            merge
                .when_matched_update_all(None)
                .when_not_matched_insert_all();
            merge
                .execute(Box::new(batches))
                .await
                .map_err(backend_error)?;
            Ok(())
        }))
    }
    /// Patch selected columns without dropping the row's other persisted values.
    ///
    /// # Errors
    ///
    /// [`StoreError::DuplicateId`] where more than one row has this ID, unless the patch marks the card as
    /// deleted: that reaches every row.
    pub fn patch(&self, id: &str, patch: &RowPatch) -> Result<(), StoreError> {
        self.writable()?;
        if patch.status.as_deref() != Some("deleted") {
            self.refuse_doubled(id)?;
        }
        let content = patch.text.is_some() || patch.summary.is_some();
        let previous = if content { self.get(id)? } else { None };
        if let Some(existing) = previous.as_ref() {
            let existing = self.tombstone_context(existing);
            self.assert_registries(|base| {
                super::tombstone::assert_patch_write_allowed(base, &existing, patch)
            })?;
        }
        if let Some(vector) = &patch.vector {
            self.validate_vector(vector)?;
        }
        let linked = content && self.schema.index_of("sourceMessageId").is_ok();
        if linked && previous.is_none() {
            return Ok(());
        }
        let written = self.patch_where(
            format!("id = {}", super::filter::sql_string(id)),
            patch,
            previous.as_ref(),
        )?;
        if linked && written == 0 {
            return Err(StoreError::Busy);
        }
        Ok(())
    }

    fn patch_where(
        &self,
        mut predicate: String,
        patch: &RowPatch,
        previous: Option<&MemoryRow>,
    ) -> Result<usize, StoreError> {
        self.note_rounding(patch.half_life_days);
        let values = serde_json::to_value(patch).map_err(|_| StoreError::InvalidInput)?;
        let mut values = values
            .as_object()
            .ok_or(StoreError::InvalidInput)?
            .iter()
            .map(|(column, value)| {
                let literal =
                    match super::grown_columns::patch_literal(&self.schema, column, value)? {
                        Some(literal) => literal,
                        None => update_literal(value)?,
                    };
                Ok((column.clone(), literal))
            })
            .collect::<Result<Vec<_>, StoreError>>()?;
        if values.is_empty() {
            return Ok(0);
        }
        if self.schema.index_of("sourceMessageId").is_ok()
            && (patch.text.is_some() || patch.summary.is_some())
        {
            let old = previous.ok_or(StoreError::InvalidInput)?;
            // Lance applies column expressions in unspecified order. Compare
            // against the old content in the filter and write only literals.
            // A concurrent rewrite fails the predicate before either change.
            predicate = format!(
                "({predicate}) AND COALESCE(text, '') = {} AND COALESCE(summary, '') = {}",
                super::filter::sql_string(&old.text),
                super::filter::sql_string(&old.summary),
            );
            if patch.text.as_ref().is_some_and(|text| text != &old.text)
                || patch
                    .summary
                    .as_ref()
                    .is_some_and(|summary| summary != &old.summary)
            {
                values.push(("sourceMessageId".to_owned(), "''".to_owned()));
            }
        }
        // R-Ü9-7: a new vector, or a text rewrite that implies one, is computed
        // without a context header.
        let text_changed = patch
            .text
            .as_ref()
            .is_some_and(|text| previous.is_none_or(|old| &old.text != text));
        if patch.vector.is_some() || text_changed {
            values.extend(super::plugin_columns::clear_context_header(&self.schema));
        }
        if text_changed {
            values.extend(super::plugin_columns::clear_source_hash(&self.schema));
        }
        if self.snapshot_bound_content(patch) {
            return self.maintain_lexical(self.executor.run(super::plugin_columns::patch_content(
                self.table.clone(),
                self.schema.clone(),
                predicate,
                values,
                (patch.text.clone(), patch.summary.clone()),
            )));
        }
        let table = self.table.clone();
        self.maintain_lexical(self.executor.run(async move {
            let mut update = table.update().only_if(predicate);
            for (column, value) in values {
                update = update.column(column, value);
            }
            let result = update.execute().await.map_err(backend_error)?;
            usize::try_from(result.rows_updated).map_err(|_| StoreError::Corrupt)
        }))
    }

    /// Delete these IDs and report how many committed rows matched. As Node's `MemoryDB.delete`
    /// throws for an ID that is not a UUID, any such ID refuses the call before anything is
    /// deleted. Every ID is deleted, in lists of at most 100 like Node's SQL helper renders. Each
    /// count is taken just before its delete, so a concurrent writer can make it differ.
    pub fn delete(&self, ids: &[&str]) -> Result<usize, StoreError> {
        self.writable()?;
        if !ids.iter().all(|id| super::filter::uuid(id)) {
            return Err(StoreError::InvalidInput);
        }
        let filters = ids
            .chunks(super::filter::MAX_IDS)
            .map(|chunk| {
                RowFilter {
                    ids: Some(chunk.iter().map(|id| (*id).to_owned()).collect()),
                    ..Default::default()
                }
                .to_sql()
            })
            .collect::<Result<Vec<_>, _>>()?;
        let table = self.table.clone();
        self.maintain_lexical(self.executor.run(async move {
            let mut deleted = 0;
            for filter in filters {
                deleted += table
                    .count_rows(Some(filter.clone()))
                    .await
                    .map_err(backend_error)?;
                table.delete(&filter).await.map_err(backend_error)?;
            }
            Ok(deleted)
        }))
    }

    /// Purge only expired rows in the physical agent table with the exact proved background owner.
    pub(crate) fn purge_job_expired(
        &self,
        request: &crate::context::RequestContext,
        now: i64,
    ) -> Result<usize, StoreError> {
        use super::filter::sql_string;
        let owner = sql_string(&request.owner_user_id);
        let workspace = sql_string(&request.workspace_key);
        let agent = sql_string(request.agent_id.as_str());
        self.purge_expired_where(now, &format!(
            "(scope IN ('agent-private', 'workspace', 'user', '') OR scope IS NULL) \
             AND agentId = {agent} AND storedBy = {agent} \
             AND ownerUserId = {owner} AND workspaceId = {workspace} AND workspaceKey = {workspace} \
             AND (memoryKind = 'memory' OR memoryKind IS NULL OR memoryKind = '')"
        ))
    }

    /// Remove expired non-core rows that are not marked never-forget, as Node does.
    pub fn purge_expired(&self, now: i64) -> Result<usize, StoreError> {
        self.purge_expired_where(now, "true")
    }
    fn purge_expired_where(&self, now: i64, scope: &str) -> Result<usize, StoreError> {
        self.writable()?;
        if !(0..=1_000_000_000_000_000).contains(&now) {
            return Err(StoreError::InvalidInput);
        }
        let filter = format!(
            "({scope}) AND expiresAt > 0 AND expiresAt < {now} AND (neverForget IS NULL OR neverForget = 0) \
             AND (memoryClass IS NULL OR memoryClass != 'core')"
        );
        let table = self.table.clone();
        self.maintain_lexical(self.executor.run(async move {
            let count = table
                .count_rows(Some(filter.clone()))
                .await
                .map_err(backend_error)?;
            table.delete(&filter).await.map_err(backend_error)?;
            Ok(count)
        }))
    }
    /// Share the pin's five-minute purge throttle across handles for the same physical database.
    pub fn purge_expired_throttled(&self, now: i64) -> Result<usize, StoreError> {
        self.writable()?;
        const PURGE_THROTTLE_MS: i64 = 300_000;
        static LAST: std::sync::OnceLock<
            std::sync::Mutex<std::collections::BTreeMap<PathBuf, i64>>,
        > = std::sync::OnceLock::new();
        {
            let mut last = LAST
                .get_or_init(Default::default)
                .lock()
                .map_err(|_| StoreError::Unavailable)?;
            if last
                .get(&self.path)
                .is_some_and(|last| *last != 0 && now - *last < PURGE_THROTTLE_MS)
            {
                return Ok(0);
            }
            last.insert(self.path.clone(), now);
        }
        self.purge_expired(now)
    }
}
#[cfg(test)]
thread_local! {
    static READ_LOCK_LIFTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
#[cfg(test)]
fn read_lock_lifted() -> bool {
    READ_LOCK_LIFTED.get()
}
/// Run one request on this thread as it will run once the read lock of R-Ü9-5 is gone (RS2-11), so
/// that the origin check behind it is tested through the real entries. Tests only: no build that ships
/// has a way to lift the lock.
#[cfg(test)]
pub(crate) fn without_read_lock<T>(run: impl FnOnce() -> T) -> T {
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            READ_LOCK_LIFTED.set(false);
        }
    }
    let _restore = Restore;
    READ_LOCK_LIFTED.set(true);
    run()
}

fn backend_error(_: lancedb::Error) -> StoreError {
    StoreError::Unavailable
}

fn gc_predicate(scope: &RowFilter) -> Result<String, StoreError> {
    Ok(format!(
        "{} AND (status IS NULL OR status IN ('', 'active', 'superseded')) \
         AND (neverForget IS NULL OR neverForget != 1) \
         AND (memoryClass IS NULL OR memoryClass != 'core')",
        scope.to_sql()?
    ))
}

const REFINE_PENDING: &str = "(emotionStatus = 'pending_t3' OR importanceStatus = 'pending')";

/// An open reminder that does not say whose it is, as Node and earlier versions made them.
pub(crate) const UNNAMED_REMINDER: &str = "memoryKind = 'reminder' AND
    (ownerUserId IS NULL OR ownerUserId = '') AND (status = 'active' OR status IS NULL) AND
    (reminderStatus IS NULL OR
      reminderStatus NOT IN ('presented', 'dispatched', 'acknowledged', 'cancelled'))";

/// That a reminder still is as it was read.
fn unchanged_reminder(row: &MemoryRow) -> String {
    let texts = [
        ("id", row.id.as_str()),
        ("storedBy", row.stored_by.as_str()),
        ("workspaceKey", row.workspace_key.as_str()),
        ("text", row.text.as_str()),
        ("reminderStatus", row.reminder_status.as_str()),
    ]
    .map(|(column, value)| format!("{column} = {}", super::filter::sql_string(value)))
    .join(" AND ");
    format!(
        "{texts} AND remindAt = {} AND COALESCE(dispatchCount, 0) = {} AND versionNumber = {} AND updatedAt = {}",
        number(&row.remind_at),
        number(&row.dispatch_count),
        number(&row.version_number),
        number(&row.updated_at),
    )
}

fn reminder_due(now: i64) -> String {
    format!(
        "remindAt > 0 AND remindAt <= {now} AND
        (reminderStatus IN ('scheduled', 'due') OR
          (reminderStatus = 'failed' AND nextDispatchAttemptAt > 0 AND nextDispatchAttemptAt <= {now}))"
    )
}

fn rem_candidate_predicate(
    scope: &RowFilter,
    week: std::ops::Range<i64>,
) -> Result<String, StoreError> {
    let std::ops::Range { start, end } = week;
    Ok(format!(
        "{} AND id != '__schema__' AND
        ((sourceTimestamp > 0 AND sourceTimestamp >= {start} AND sourceTimestamp < {end}) OR
         ((sourceTimestamp = 0 OR sourceTimestamp IS NULL) AND createdAt >= {start} AND createdAt < {end})) AND
        (memoryClass IS NULL OR memoryClass != 'dream') AND
        (epistemicStatus IS NULL OR epistemicStatus != 'invalidated')",
        scope.to_sql()?
    ))
}

fn unclassified_predicate(scope: &RowFilter) -> Result<String, StoreError> {
    Ok(format!(
        "{} AND (type IS NULL OR type = '' OR type = 'memory') \
         AND (origin IS NULL OR origin != 'dream') \
         AND (memoryClass IS NULL OR memoryClass != 'dream') \
         AND (epistemicStatus IS NULL OR lower(trim(epistemicStatus)) != 'invalidated')",
        scope.to_sql()?,
    ))
}

fn stale_critical_predicate(
    scope: &RowFilter,
    cutoff: i64,
    unconfirmed: &str,
) -> Result<String, StoreError> {
    let kinds = crate::capture::critical::TYPES
        .iter()
        .map(|kind| super::filter::sql_string(kind))
        .collect::<Vec<_>>()
        .join(", ");
    Ok(format!(
        "{} AND createdAt <= {} AND type IN ({}) \
         AND (confirmed IS NULL OR confirmed = {}) \
         AND (epistemicStatus IS NULL OR lower(trim(epistemicStatus)) != 'invalidated')",
        scope.to_sql()?,
        cutoff,
        kinds,
        unconfirmed
    ))
}

use super::grown_columns::sql_number as number;

fn update_literal(value: &serde_json::Value) -> Result<String, StoreError> {
    match value {
        serde_json::Value::String(value) => Ok(super::filter::sql_string(value)),
        serde_json::Value::Bool(value) => Ok(if *value { "TRUE" } else { "FALSE" }.into()),
        serde_json::Value::Number(value) => Ok(value.to_string()),
        serde_json::Value::Array(values) => Ok(format!(
            "[{}]",
            values
                .iter()
                .map(update_literal)
                .collect::<Result<Vec<_>, _>>()?
                .join(", ")
        )),
        _ => Err(StoreError::InvalidInput),
    }
}

#[path = "normal_candidates.rs"]
mod normal_candidates;
