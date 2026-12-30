//! The columns that say under which workspace a card is filed and whose it is.
use arrow_array::{Array, LargeStringArray, RecordBatch, StringArray};

/// One live card, without its content.
pub(crate) struct FiledRow {
    pub id: String,
    /// `agentId`, or `storedBy` where the writer left it empty.
    pub agent: String,
    pub workspace_key: String,
    pub workspace_id: String,
    /// The person, empty where none is named.
    pub owner: String,
    pub reminder: bool,
    /// The narrative of a dream.
    pub dream: bool,
    /// What the row says about its chat, empty for nothing.
    pub session_key: String,
    pub origin: String,
}

impl FiledRow {
    pub(super) const COLUMNS: [&'static str; 11] = [
        "id",
        "agentId",
        "storedBy",
        "workspaceKey",
        "workspaceId",
        "ownerUserId",
        "memoryKind",
        "status",
        "memoryClass",
        "sessionKey",
        "origin",
    ];

    /// The rows of `batch` that are neither archived, superseded, deleted nor the seed row.
    pub(super) fn live(batch: &RecordBatch) -> Vec<Self> {
        (0..batch.num_rows())
            .filter(|&row| matches!(text(batch, "status", row), "" | "active"))
            .filter(|&row| text(batch, "id", row) != "__schema__")
            .map(|row| {
                let own = |column| text(batch, column, row).to_owned();
                let agent = own("agentId");
                Self {
                    id: own("id"),
                    agent: if agent.is_empty() {
                        own("storedBy")
                    } else {
                        agent
                    },
                    workspace_key: own("workspaceKey"),
                    workspace_id: own("workspaceId"),
                    owner: own("ownerUserId"),
                    reminder: text(batch, "memoryKind", row) == "reminder",
                    dream: text(batch, "memoryClass", row) == "dream"
                        && text(batch, "origin", row) == "dream",
                    session_key: own("sessionKey"),
                    origin: own("origin"),
                }
            })
            .collect()
    }
}

/// Empty for a missing column, a NULL and anything that is no text.
pub(super) fn text<'a>(batch: &'a RecordBatch, column: &str, row: usize) -> &'a str {
    let Some(values) = batch.column_by_name(column).filter(|c| c.is_valid(row)) else {
        return "";
    };
    if let Some(values) = values.as_any().downcast_ref::<StringArray>() {
        return values.value(row);
    }
    values
        .as_any()
        .downcast_ref::<LargeStringArray>()
        .map_or("", |values| values.value(row))
}
