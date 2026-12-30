//! The rows that were written with a card (A1). Capture notes the run of a message on every row it makes
//! of it, and writes them all at one moment.
use super::{backend_error, Store};
use crate::{
    contract::{MemoryRow, StoreError},
    store::{filter::sql_string, row},
};
use futures::TryStreamExt;
use lancedb::query::{ExecutableQuery, QueryBase};

impl Store {
    /// Every row of the run of `card`, in whatever state it is. A card without a run is found with what
    /// was written without one at the same moment. Which of them are of its message, the caller decides.
    pub(crate) fn rows_of_run(&self, card: &MemoryRow) -> Result<Vec<MemoryRow>, StoreError> {
        self.trusted()?;
        if self.schema.field_with_name("sourceTurnId").is_err() {
            return Ok(Vec::new());
        }
        let filter = if card.source_turn_id.is_empty() {
            let Some(written) = card.created_at.as_f64().filter(|at| *at > 0.) else {
                return Ok(Vec::new());
            };
            format!("(sourceTurnId IS NULL OR sourceTurnId = '') AND createdAt = {written}")
        } else {
            format!("sourceTurnId = {}", sql_string(&card.source_turn_id))
        };
        let table = self.table.clone();
        self.executor.run(async move {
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
        })
    }
}
