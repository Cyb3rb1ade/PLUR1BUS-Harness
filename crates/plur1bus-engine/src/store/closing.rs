//! What decides whether a card is to be closed (`ops/catch_up.rs`), without its vector, and the closing.
use super::{backend_error, Store};
use crate::{
    contract::StoreError,
    store::{
        filter::{sql_string, uuid},
        row::{self, RowPatch},
    },
};
use futures::TryStreamExt;
use lancedb::query::{ExecutableQuery, QueryBase, Select};
use serde_json::Value;

/// Identifiers per `IN` list.
const CHUNK: usize = 200;
/// Every column read here. A table that lacks some of them is read as if they were empty.
const COLUMNS: [&str; 16] = [
    "id",
    "status",
    "text",
    "summary",
    "agentId",
    "storedBy",
    "scope",
    "ownerUserId",
    "workspaceId",
    "workspaceKey",
    "createdAt",
    "versionCreatedAt",
    "previousVersion",
    "mergedFrom",
    "sourceMemoryId",
    "sourceAgentId",
];

/// One card as far as it matters here.
#[derive(Clone, Debug)]
pub(crate) struct Closable {
    pub(crate) id: String,
    status: String,
    /// The text, or the summary where there is none.
    pub(crate) text: String,
    pub(crate) scope: String,
    pub(crate) owner: String,
    pub(crate) workspace: String,
    /// When this version of the card was written, in milliseconds; 0 where nobody knows.
    pub(crate) written_at: i64,
    /// The cards it replaced or was merged from.
    pub(crate) earlier: Vec<String>,
    /// Of a copy: the agent that shared it, and the card it was made of.
    pub(crate) source: Option<(String, String)>,
}

impl Closable {
    pub(crate) fn is_live(&self) -> bool {
        self.status.is_empty() || self.status == "active"
    }
    pub(crate) fn is_deleted(&self) -> bool {
        self.status == "deleted"
    }
    fn read(row: &Value) -> Self {
        let text = |key: &str| row[key].as_str().unwrap_or_default().to_owned();
        let time = |key: &str| {
            let time = row[key].as_f64();
            #[allow(clippy::cast_possible_truncation, reason = "milliseconds since 1970")]
            let time = time.filter(|time| time.is_finite()).map(|time| time as i64);
            time.unwrap_or_default()
        };
        let first = |keys: [&str; 2]| {
            let mut values = keys.map(text).into_iter();
            values.find(|value| !value.is_empty()).unwrap_or_default()
        };
        let merged: Vec<Value> = serde_json::from_str(&text("mergedFrom")).unwrap_or_default();
        let earlier = merged
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .chain([text("previousVersion")]);
        let source = ["sourceAgentId", "sourceMemoryId"].map(|key| text(key).trim().to_owned());
        let [agent, card] = source;
        Self {
            id: text("id"),
            status: text("status"),
            text: first(["text", "summary"]),
            scope: text("scope"),
            owner: text("ownerUserId"),
            workspace: first(["workspaceId", "workspaceKey"]),
            written_at: time("createdAt").max(time("versionCreatedAt")),
            earlier: earlier.filter(|id| uuid(id)).collect(),
            source: (!agent.is_empty() && !card.is_empty()).then_some((agent, card)),
        }
    }
}

impl Store {
    /// Every card of the table, whatever its status.
    pub(crate) fn closable(&self) -> Result<Vec<Closable>, StoreError> {
        self.trusted()?;
        let table = self.table.clone();
        let columns: Vec<_> = COLUMNS
            .into_iter()
            .filter(|name| self.schema.field_with_name(name).is_ok())
            .collect();
        self.executor.run(async move {
            let mut batches = table
                .query()
                .select(Select::columns(&columns))
                .execute()
                .await
                .map_err(backend_error)?;
            let mut cards = Vec::new();
            while let Some(batch) = batches.try_next().await.map_err(backend_error)? {
                cards.extend(row::json_rows(&batch)?.iter().map(Closable::read));
            }
            Ok(cards)
        })
    }

    /// Mark these cards as deleted. Their text and vector stay as they are.
    pub(crate) fn close(&self, ids: &[String]) -> Result<(), StoreError> {
        if ids.is_empty() {
            return Ok(());
        }
        self.writable()?;
        let patch = RowPatch {
            status: Some("deleted".into()),
            epistemic_status: Some("invalidated".into()),
            ..RowPatch::default()
        };
        for part in ids.chunks(CHUNK) {
            let list: Vec<_> = part.iter().map(|id| sql_string(id)).collect();
            let written = self.patch_where(format!("id IN ({})", list.join(", ")), &patch, None)?;
            if written < part.len() {
                // Somebody else changed the table meanwhile.
                return Err(StoreError::Busy);
            }
        }
        Ok(())
    }
}
