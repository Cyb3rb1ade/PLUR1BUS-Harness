//! Writing a card that is new, and reading it back.
//!
//! A capture gives each of its cards an ID of its own. No earlier row has values to keep, so none is looked
//! for, and what was written a moment ago is read from the newest fragments instead of from the whole table.
use super::{row, Store};
use crate::contract::{MemoryRow, StoreError};
use crate::store::plugin_columns;
use futures::TryStreamExt;
use std::collections::{HashMap, HashSet};

/// How many fragments may have been added after the ones that are looked for: a second turn, a counter that
/// a recall moved on.
const NEWER: usize = 4;

#[cfg(test)]
#[path = "new_cards_tests.rs"]
mod tests;
#[cfg(test)]
thread_local! {
    /// How often the newest fragments were not enough.
    static WHOLE_TABLE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Store {
    /// Insert one new card into a table with columns of a plugin. A row that has the ID after all keeps
    /// what the plugin wrote into it, as in every other write.
    pub(super) fn insert_beside_plugin_columns(
        &self,
        next: &MemoryRow,
        values: Vec<serde_json::Value>,
    ) -> Result<(), StoreError> {
        self.note_rounding(next.half_life_days.as_f64());
        let batch = row::values_to_batch(std::slice::from_ref(next), &values, self.schema.clone())?;
        let inserted = self.executor.run(plugin_columns::insert_new(
            self.table.clone(),
            self.schema.clone(),
            batch,
        ))?;
        if inserted {
            return self.maintain_lexical(Ok(()));
        }
        self.merge_rows(std::slice::from_ref(next), values, None)
    }

    /// [`Store::get_many`] for cards that were written just now: the newest fragments are read first, and
    /// the whole table only if one of the cards is not there any more.
    pub(crate) fn get_stored(
        &self,
        ids: &[&str],
    ) -> Result<HashMap<String, MemoryRow>, StoreError> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        self.trusted()?;
        let wanted: HashSet<&str> = ids.iter().copied().collect();
        let list: Vec<_> = wanted
            .iter()
            .map(|id| crate::store::filter::sql_string(id))
            .collect();
        let filter = format!("id IN ({})", list.join(", "));
        let newest = wanted.len() + NEWER;
        let handle = self.table.dataset().cloned();
        let rows = self.executor.run(async move {
            let unavailable = |_| StoreError::Unavailable;
            let handle = handle.ok_or(StoreError::Unavailable)?;
            let dataset = handle
                .get()
                .await
                .map_err(|_| StoreError::Unavailable)?
                .clone();
            let fragments = dataset.fragments();
            let from = fragments.len().saturating_sub(newest);
            let mut scan = dataset.scan();
            scan.with_fragments(fragments[from..].to_vec())
                .use_scalar_index(false)
                .filter(&filter)
                .map_err(unavailable)?;
            let stream = scan.try_into_stream().await.map_err(unavailable)?;
            let batches = stream.try_collect::<Vec<_>>().await.map_err(unavailable)?;
            row::from_batches(&batches)
        })?;
        let found: HashMap<_, _> = rows.into_iter().map(|row| (row.id.clone(), row)).collect();
        if wanted.iter().all(|id| found.contains_key(*id)) {
            return Ok(found);
        }
        #[cfg(test)]
        WHOLE_TABLE.set(WHOLE_TABLE.get() + 1);
        self.get_many(ids)
    }
}
