//! The cards of a table by the chat they were made in, for what recall adds to its hits (`recall::widen`).
//!
//! `sessionKey` is no part of a [`MemoryRow`]. It is compared letter by letter: two ways to write one chat are two
//! stretches of conversation here, which costs a neighbour and never shows a card of somebody else.
use super::{backend_error, Store};
use crate::{
    contract::{MemoryRow, StoreError},
    store::{filter::sql_string, row, RowFilter},
};
use futures::TryStreamExt;
use lancedb::query::{ExecutableQuery, QueryBase, Select};
use serde_json::json;
use std::collections::HashMap;

/// A piece of one chat, from one creation time to another, both included.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Stretch {
    pub(crate) session: String,
    pub(crate) from: i64,
    pub(crate) until: i64,
}

/// One card and the chat it names. Its vector was not read and is empty.
#[derive(Clone, Debug)]
pub(crate) struct SessionRow {
    pub(crate) session: String,
    pub(crate) row: MemoryRow,
}

impl Store {
    fn names_chats(&self) -> bool {
        self.schema.index_of("sessionKey").is_ok()
    }

    /// The stored chat of each of these cards. A card that names none is absent, as is every card of a table without
    /// the column.
    pub(crate) fn sessions_of(&self, ids: &[&str]) -> Result<HashMap<String, String>, StoreError> {
        let mut sessions = HashMap::new();
        if ids.is_empty() || !self.names_chats() {
            return Ok(sessions);
        }
        let ids = ids.iter().map(|id| sql_string(id)).collect::<Vec<_>>();
        let filter = format!(
            "id IN ({}) AND sessionKey IS NOT NULL AND sessionKey != ''",
            ids.join(", ")
        );
        self.each_batch(&["id", "sessionKey"], filter, |batch| {
            for row in row::json_rows(batch)? {
                let text = |name: &str| row[name].as_str().ok_or(StoreError::Corrupt);
                sessions.insert(text("id")?.to_owned(), text("sessionKey")?.to_owned());
            }
            Ok(())
        })?;
        Ok(sessions)
    }

    /// The live cards in these stretches, reminders left out, in no order. As many as `limit` can mean that there are
    /// more; which ones are missing nobody can say.
    pub(crate) fn cards_in(
        &self,
        stretches: &[Stretch],
        limit: usize,
    ) -> Result<Vec<SessionRow>, StoreError> {
        if stretches.is_empty() || limit == 0 || !self.names_chats() {
            return Ok(Vec::new());
        }
        let places = stretches
            .iter()
            .map(|stretch| {
                format!(
                    "(sessionKey = {} AND createdAt >= {} AND createdAt <= {})",
                    sql_string(&stretch.session),
                    stretch.from,
                    stretch.until
                )
            })
            .collect::<Vec<_>>();
        let live = RowFilter {
            status: Some("active".into()),
            memory_kind: Some("memory".into()),
            ..RowFilter::default()
        };
        let filter = format!("({}) AND {}", places.join(" OR "), live.to_sql()?);
        self.trusted()?;
        let table = self.table.clone();
        self.executor.run(async move {
            let schema = table.schema().await.map_err(backend_error)?;
            let columns = schema
                .fields()
                .iter()
                .map(|field| field.name().clone())
                .filter(|name| name != "vector")
                .collect::<Vec<_>>();
            let batches = table
                .query()
                .select(Select::columns(&columns))
                .only_if(filter)
                .limit(limit)
                .execute()
                .await
                .map_err(backend_error)?
                .try_collect::<Vec<_>>()
                .await
                .map_err(backend_error)?;
            let mut cards = Vec::new();
            for batch in &batches {
                for mut value in row::json_rows(batch)? {
                    let session = value["sessionKey"].as_str().ok_or(StoreError::Corrupt)?;
                    let session = session.to_owned();
                    value["vector"] = json!([]);
                    cards.push(SessionRow {
                        session,
                        row: row::decode_row(value)?,
                    });
                }
            }
            Ok(cards)
        })
    }
}
