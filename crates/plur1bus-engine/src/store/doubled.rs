//! IDs that more than one row has (Ü109).
//!
//! An old version of the plugin changed a card by deleting its row and adding it anew. If the answer
//! of the second step got lost, it put the old row back, and both were there. A table that is taken
//! over can hold such rows; this engine makes none. One row of each ID is the card, and every read
//! leaves the others out, so that they show no outdated text and take no place. A change of such an ID
//! is refused, because nobody can say which row it means. Forgetting is the exception: it reaches all.
use super::{backend_error, row, Store};
use crate::{
    contract::{MemoryRow, StoreError},
    recall::lifecycle::is_recall_entry_live,
    store::{filter::sql_string, OpenMode, RowFilter},
    verify::inventory,
};
use arrow_array::cast::AsArray;
use futures::TryStreamExt;
use lancedb::query::{ExecutableQuery, QueryBase, Select};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
    sync::{Arc, Mutex, OnceLock, PoisonError},
};

/// How often a read is repeated because the table changed under it.
const ATTEMPTS: usize = 8;
const ROW: &str = "_rowid";

/// What a handle knows about IDs with several rows.
#[derive(Default)]
pub(super) struct Doubled {
    /// They as they were when somebody asked first. No write of the engine adds one.
    ids: OnceLock<HashSet<String>>,
    hidden: Mutex<Option<Arc<Hidden>>>,
}

/// The rows that are left out, as of one version of the table.
struct Hidden {
    version: u64,
    /// When one of the rows that count expires, in milliseconds.
    until: f64,
    /// Lets every other row through. Empty where none is left out.
    clause: String,
}

/// Which of two rows of one ID is the card: the greater. One that can be recalled comes before one that
/// cannot, and one that is deleted comes last. Then the newer counts, by the fields and in the order in
/// which the plugin and its repair script decide. Rows without a difference there are the same card;
/// what is left only makes sure that the choice does not change with the order of the rows, and that a
/// reminder that was shown does not come up again.
fn compare(a: &MemoryRow, b: &MemoryRow, now: i64) -> Ordering {
    let standing = |row: &MemoryRow| match row.status.as_str() {
        _ if is_recall_entry_live(row, now, None) => 2,
        "deleted" => 0,
        _ => 1,
    };
    let newest = |row: &MemoryRow| {
        [
            &row.last_dynamics_at,
            &row.last_strengthened_at,
            &row.updated_at,
            &row.created_at,
            &row.retrieval_count,
        ]
        .map(|number| number.as_f64().unwrap_or_default())
    };
    let shown = |row: &MemoryRow| match row.reminder_status.as_str() {
        "presented" | "dispatched" | "acknowledged" | "cancelled" => 2,
        "pending" => 1,
        _ => 0,
    };
    let newer = newest(a)
        .iter()
        .zip(newest(b))
        .map(|(a, b)| a.total_cmp(&b))
        .find(|order| order.is_ne())
        .unwrap_or(Ordering::Equal);
    standing(a)
        .cmp(&standing(b))
        .then(newer)
        .then_with(|| shown(a).cmp(&shown(b)))
        .then_with(|| a.text.cmp(&b.text))
        .then_with(|| a.summary.cmp(&b.summary))
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn listed<'a>(ids: impl IntoIterator<Item = &'a String>) -> String {
    let ids: Vec<_> = ids.into_iter().map(|id| sql_string(id)).collect();
    ids.join(", ")
}

/// Keep `row` in `cards` if it is the one of its ID that counts.
pub(super) fn keep(cards: &mut HashMap<String, MemoryRow>, row: MemoryRow) {
    match cards.get_mut(&row.id) {
        Some(other) if compare(&row, other, now()).is_gt() => *other = row,
        Some(_) => {}
        None => {
            cards.insert(row.id.clone(), row);
        }
    }
}

/// The IDs below `root` that more than one row of a table has, each with the directory of that table: an agent
/// or a shared pool. Those that are deleted in every row are left out: nothing is left to say about them. A
/// table that was embedded anew has a copy of each, which counts once.
pub fn duplicate_ids(root: &Path) -> Result<BTreeMap<String, String>, StoreError> {
    let root = root.canonicalize().map_err(|_| StoreError::Unavailable)?;
    let mut found = BTreeMap::new();
    let agents = inventory::agent_tables(&root).into_iter();
    for table in agents.chain(inventory::shared_tables(&root)) {
        let store = Store::open(&table, OpenMode::ReadOnly, None)?;
        let ids = store.doubled_ids()?;
        if ids.is_empty() {
            continue;
        }
        let name = table.file_name().and_then(|name| name.to_str());
        let name = name.ok_or(StoreError::UntrustedPath)?;
        let there = format!(
            "id IN ({}) AND (status IS NULL OR status != 'deleted')",
            listed(ids)
        );
        store.each_batch(&["id"], there, |batch| {
            for row in row::json_rows(batch)? {
                let id = row["id"].as_str().ok_or(StoreError::Corrupt)?;
                found.insert(id.to_owned(), name.to_owned());
            }
            Ok(())
        })?;
    }
    Ok(found)
}

impl Store {
    /// The IDs that more than one row had when this handle was asked first. Only `id` is read.
    fn doubled_ids(&self) -> Result<&HashSet<String>, StoreError> {
        if let Some(ids) = self.doubled.ids.get() {
            return Ok(ids);
        }
        let (mut seen, mut others) = (HashSet::new(), HashSet::new());
        let mut doubled = HashSet::new();
        self.each_batch(&["id"], "true".into(), |batch| {
            let column = batch.column_by_name("id").ok_or(StoreError::Corrupt)?;
            let mut note = |id: Option<&str>| {
                let Some(id) = id else { return };
                // A number takes less than a text, and nearly every ID is one.
                let new = match uuid::Uuid::parse_str(id) {
                    Ok(number) => seen.insert(number.as_u128()),
                    Err(_) => others.insert(id.to_owned()),
                };
                if !new {
                    doubled.insert(id.to_owned());
                }
            };
            if let Some(ids) = column.as_string_opt::<i32>() {
                ids.iter().for_each(&mut note);
            } else {
                let ids = column.as_string_opt::<i64>().ok_or(StoreError::Corrupt)?;
                ids.iter().for_each(&mut note);
            }
            Ok(())
        })?;
        Ok(self.doubled.ids.get_or_init(|| doubled))
    }

    /// Whether more than one row has this ID now.
    pub(crate) fn is_doubled(&self, id: &str) -> Result<bool, StoreError> {
        Ok(self.doubled_ids()?.contains(id) && self.rows_with(id)? > 1)
    }

    /// Whether [`Store::get`] has to look at more than the first row it finds.
    pub(super) fn may_be_doubled(&self, id: &str) -> Result<bool, StoreError> {
        Ok(self.doubled_ids()?.contains(id))
    }

    fn rows_with(&self, id: &str) -> Result<usize, StoreError> {
        let (table, filter) = (self.table.clone(), format!("id = {}", sql_string(id)));
        self.executor
            .run(async move { table.count_rows(Some(filter)).await.map_err(backend_error) })
    }

    /// Refuse to change a card that has more than one row.
    pub(super) fn refuse_doubled(&self, id: &str) -> Result<(), StoreError> {
        if self.is_doubled(id)? {
            return Err(StoreError::DuplicateId);
        }
        Ok(())
    }

    /// Every row of an ID, first the one that counts.
    pub(crate) fn rows_of(&self, id: &str) -> Result<Vec<MemoryRow>, StoreError> {
        self.trusted()?;
        let (table, filter) = (self.table.clone(), format!("id = {}", sql_string(id)));
        let mut rows = self.executor.run(async move {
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
        let now = now();
        rows.sort_by(|a, b| compare(b, a, now));
        Ok(rows)
    }

    /// `read` with a predicate that leaves the rows out that do not count. Compacting gives rows other
    /// numbers, so a table that changed meanwhile is read again.
    pub(super) fn current<T>(
        &self,
        filter: String,
        read: impl Fn(String) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        for _ in 0..ATTEMPTS {
            let Some(hidden) = self.hidden()? else {
                return read(filter);
            };
            let found = read(format!("({filter}) AND {}", hidden.clause))?;
            if self.version()? == hidden.version {
                return Ok(found);
            }
        }
        Err(StoreError::Busy)
    }

    /// `filter` without the IDs that more than one row has: what a maintenance run may change.
    pub(super) fn single(&self, filter: String) -> Result<String, StoreError> {
        let ids = self.doubled_ids()?;
        if ids.is_empty() {
            return Ok(filter);
        }
        Ok(format!("({filter}) AND id NOT IN ({})", listed(ids)))
    }

    /// [`Store::scan`] without the IDs that more than one row has.
    pub(crate) fn scan_single(
        &self,
        filter: &RowFilter,
        limit: usize,
    ) -> Result<Vec<MemoryRow>, StoreError> {
        self.scan_where(self.single(filter.to_sql()?)?, limit)
    }

    /// How many IDs a maintenance run with this filter leaves alone.
    pub(crate) fn count_doubled(&self, filter: &RowFilter) -> Result<usize, StoreError> {
        let ids = self.doubled_ids()?;
        if ids.is_empty() {
            return Ok(0);
        }
        let mut found = HashMap::<String, usize>::new();
        let filter = format!("({}) AND id IN ({})", filter.to_sql()?, listed(ids));
        self.each_batch(&["id"], filter, |batch| {
            for row in row::json_rows(batch)? {
                let id = row["id"].as_str().ok_or(StoreError::Corrupt)?;
                *found.entry(id.to_owned()).or_default() += 1;
            }
            Ok(())
        })?;
        let mut doubled = 0;
        for (id, rows) in found {
            // The other row can lie outside the filter.
            doubled += usize::from(rows > 1 || self.rows_with(&id)? > 1);
        }
        Ok(doubled)
    }

    fn version(&self) -> Result<u64, StoreError> {
        let table = self.table.clone();
        self.executor
            .run(async move { table.version().await.map_err(backend_error) })
    }

    /// [`Self::current`] for a read of all rows that is not repeated.
    pub(super) fn every_current(&self) -> Result<String, StoreError> {
        Ok(self
            .hidden()?
            .map_or_else(|| "true".to_owned(), |hidden| hidden.clause.clone()))
    }

    /// What every read leaves out, `None` where that is nothing.
    fn hidden(&self) -> Result<Option<Arc<Hidden>>, StoreError> {
        if self.doubled_ids()?.is_empty() {
            return Ok(None);
        }
        let known = || {
            let hidden = self.doubled.hidden.lock();
            hidden.unwrap_or_else(PoisonError::into_inner)
        };
        let (version, now) = (self.version()?, now());
        let last = known().clone();
        let last = last.filter(|last| last.version == version && last.until > now as f64);
        let hidden = match last {
            Some(last) => last,
            None => {
                let hidden = Arc::new(self.find_hidden(version, now)?);
                *known() = Some(hidden.clone());
                hidden
            }
        };
        Ok(Some(hidden).filter(|hidden| !hidden.clause.is_empty()))
    }

    fn find_hidden(&self, version: u64, now: i64) -> Result<Hidden, StoreError> {
        const DECIDING: [&str; 12] = [
            "id",
            "text",
            "summary",
            "status",
            "epistemicStatus",
            "expiresAt",
            "lastDynamicsAt",
            "lastStrengthenedAt",
            "updatedAt",
            "createdAt",
            "retrievalCount",
            "reminderStatus",
        ];
        let columns: Vec<_> = DECIDING
            .into_iter()
            .filter(|name| self.schema.index_of(name).is_ok())
            .collect();
        let filter = format!("id IN ({})", listed(self.doubled_ids()?));
        let table = self.table.clone();
        let rows = self.executor.run(async move {
            let batches = table
                .query()
                .select(Select::columns(&columns))
                .with_row_id()
                .only_if(filter)
                .execute()
                .await
                .map_err(backend_error)?
                .try_collect::<Vec<_>>()
                .await
                .map_err(backend_error)?;
            let mut rows = Vec::new();
            for batch in &batches {
                for mut value in row::json_rows(batch)? {
                    let fields = value.as_object_mut().ok_or(StoreError::Corrupt)?;
                    let number = fields.remove(ROW).and_then(|number| number.as_u64());
                    // It decides nothing, so it is not read, and no card is without one.
                    fields.insert("vector".into(), serde_json::json!([]));
                    rows.push((number.ok_or(StoreError::Corrupt)?, row::decode_row(value)?));
                }
            }
            Ok(rows)
        })?;
        let mut until = f64::INFINITY;
        let mut cards = HashMap::<String, (u64, MemoryRow)>::new();
        let mut hidden = Vec::new();
        for (number, row) in rows {
            let expires = row.expires_at.as_f64().unwrap_or_default();
            if expires > now as f64 {
                until = until.min(expires);
            }
            let Some(card) = cards.get_mut(&row.id) else {
                cards.insert(row.id.clone(), (number, row));
                continue;
            };
            if compare(&row, &card.1, now).is_gt() {
                hidden.push(card.0);
                *card = (number, row);
            } else {
                hidden.push(number);
            }
        }
        let numbers: Vec<_> = hidden.iter().map(u64::to_string).collect();
        let clause = if numbers.is_empty() {
            String::new()
        } else {
            // With the IDs beside them the numbers can only leave out a row of one of these cards.
            let ids = listed(self.doubled_ids()?);
            format!("NOT ({ROW} IN ({}) AND id IN ({ids}))", numbers.join(", "))
        };
        Ok(Hidden {
            version,
            until,
            clause,
        })
    }
}
