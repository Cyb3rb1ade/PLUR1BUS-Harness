//! Upkeep of the private cards that name no person.
//!
//! They are read in a few columns and changed many at a time. A table that is taken over from the Node
//! engine or the plugin holds nothing else, and with a commit for each card, as for the cards of a
//! person, one round over 50,000 of them would take months.
use super::{chat_evidence::ChatTexts, filed_rows::text, Store};
use crate::{
    capture::dynamics::compute_decayed_strength,
    contract::{MemoryRow, StoreError},
    recall::acl::AclMemory,
    store::{
        filter::{sql_string, uuid, MAX_IDS},
        plugin_columns::{lance_error, same_layout},
        row, RowFilter,
    },
    text::json::parse_json,
};
use arrow_array::{
    cast::AsArray,
    types::{Float64Type, Int64Type},
    Array, ArrayRef, Float64Array, RecordBatch, RecordBatchIterator, StringArray,
};
use arrow_schema::{DataType, Schema};
use futures::TryStreamExt;
use lance::{
    dataset::{scanner::Scanner, DeleteBuilder, MergeInsertBuilder, WhenMatched, WhenNotMatched},
    Dataset,
};
use std::{collections::HashSet, sync::Arc};

const STRENGTH: &str = "memoryStrength";
const SINCE: &str = "lastDynamicsAt";
/// What the strength follows from.
const FADING: [&str; 5] = [
    STRENGTH,
    "halfLifeDays",
    SINCE,
    "lastStrengthenedAt",
    "createdAt",
];
/// What else decides about upkeep.
const COLUMNS: [&str; 11] = [
    "id",
    "agentId",
    "storedBy",
    "ownerUserId",
    "workspaceId",
    "workspaceKey",
    "scope",
    "origin",
    "memoryClass",
    "status",
    "expiresAt",
];
/// Missing in many tables.
const CHAT: &str = "sessionKey";

/// A card without its content.
pub(crate) struct OwnerlessCard {
    /// What the read check asks for.
    pub access: AclMemory,
    /// What it says about its chat.
    pub chat: ChatTexts,
    /// More than one row has its ID, so nobody can say which one a change means.
    pub doubled: bool,
    pub expired: bool,
    /// The collector may archive it: it is neither archived nor deleted yet.
    pub collectable: bool,
    /// The strength it holds.
    pub strength: f64,
    /// The strength it has by now, where that is another one.
    pub faded: Option<f64>,
    /// When the strength it holds was written.
    pub since: f64,
    /// When it was made, 0 where nobody knows.
    pub created: f64,
}

/// The cards as one version of the table holds them. A change is a change of that version: where
/// somebody else wrote one of them meanwhile, nothing is changed and the answer is `Busy`.
pub(crate) struct OwnerlessCards {
    dataset: Arc<Dataset>,
    pub cards: Vec<OwnerlessCard>,
}

async fn narrow(
    dataset: &Dataset,
    columns: &[&str],
    filter: Option<&str>,
) -> Result<Vec<RecordBatch>, StoreError> {
    let mut scan = dataset.scan();
    scan.project(columns).map_err(|error| lance_error(&error))?;
    if let Some(filter) = filter {
        scan.filter(filter).map_err(|error| lance_error(&error))?;
    }
    collect(&scan).await
}

async fn collect(scan: &Scanner) -> Result<Vec<RecordBatch>, StoreError> {
    let batches = scan.try_into_stream().await;
    let batches = batches.map_err(|error| lance_error(&error))?.try_collect();
    batches.await.map_err(|error| lance_error(&error))
}

/// `None` for a missing column and a NULL. A count or a time is `Int64` where an older version of the
/// plugin appended its column.
fn number(batch: &RecordBatch, column: &str, row: usize) -> Option<f64> {
    let values = batch.column_by_name(column).filter(|v| v.is_valid(row))?;
    match values.data_type() {
        DataType::Float64 => Some(values.as_primitive::<Float64Type>().value(row)),
        DataType::Int64 => Some(values.as_primitive::<Int64Type>().value(row) as f64),
        _ => None,
    }
}

fn card(
    batch: &RecordBatch,
    row: usize,
    doubled: &HashSet<&str>,
    now: i64,
) -> Result<OwnerlessCard, StoreError> {
    let own = |column| text(batch, column, row).to_owned();
    let count = |column| number(batch, column, row).unwrap_or_default();
    let (id, now) = (text(batch, "id", row), now as f64);
    let expired = (f64::MIN_POSITIVE..now).contains(&count("expiresAt"));
    let fades = matches!(text(batch, "status", row), "" | "active")
        && count(SINCE) < now
        && count("lastStrengthenedAt") <= now
        && count("createdAt") <= now;
    let strength = if fades && !expired {
        let fields: serde_json::Map<_, _> = FADING
            .into_iter()
            .filter_map(|name| Some((name.to_owned(), number(batch, name, row)?.into())))
            .collect();
        let row = parse_json(&serde_json::Value::Object(fields).to_string());
        let row = row.map_err(|_| StoreError::Corrupt)?;
        Some(compute_decayed_strength(&row, now))
    } else {
        None
    };
    let held = number(batch, STRENGTH, row).unwrap_or(1.0);
    let text_or_null = |column: &str| {
        let values = batch.column_by_name(column)?;
        values
            .is_valid(row)
            .then(|| text(batch, column, row).to_owned())
    };
    Ok(OwnerlessCard {
        access: AclMemory {
            id: id.to_owned(),
            scope: own("scope"),
            agent_id: own("agentId"),
            stored_by: own("storedBy"),
            workspace_id: own("workspaceId"),
            workspace_key: own("workspaceKey"),
            owner_user_id: own("ownerUserId"),
            type_name: String::new(),
            dream_narrative: text(batch, "origin", row) == "dream"
                && text(batch, "memoryClass", row) == "dream",
        },
        chat: (text_or_null(CHAT), text_or_null("origin")),
        doubled: doubled.contains(id),
        expired,
        collectable: matches!(text(batch, "status", row), "" | "active" | "superseded"),
        strength: held,
        faded: strength.filter(|strength| strength.total_cmp(&held).is_ne()),
        since: count(SINCE),
        created: count("createdAt"),
    })
}

impl Store {
    /// The cards `filter` lets through, without those that are kept for good.
    pub(crate) fn ownerless_cards(
        &self,
        filter: &RowFilter,
        now: i64,
    ) -> Result<OwnerlessCards, StoreError> {
        self.writable()?;
        if now <= 0 {
            return Err(StoreError::InvalidInput);
        }
        let filter = format!(
            "{} AND COALESCE(neverForget, 0) = 0 AND (memoryClass IS NULL OR memoryClass <> 'core')",
            filter.to_sql()?
        );
        let columns: Vec<_> = COLUMNS
            .into_iter()
            .chain(FADING)
            .chain([CHAT].into_iter().filter(|name| {
                let field = self.schema.field_with_name(name);
                field.is_ok_and(|field| super::super::plugin_columns::text(field.data_type()))
            }))
            .collect();
        let (table, schema) = (self.table.clone(), self.schema.clone());
        let (dataset, found, every) = self.executor.run(async move {
            let handle = table.dataset().ok_or(StoreError::Unavailable)?;
            let current = handle.get().await.map_err(|_| StoreError::Unavailable)?;
            let dataset = Dataset::clone(&current);
            drop(current);
            same_layout(&dataset, &schema)?;
            let found = narrow(&dataset, &columns, Some(&filter)).await?;
            let every = if found.iter().all(|batch| batch.num_rows() == 0) {
                Vec::new()
            } else {
                narrow(&dataset, &["id"], None).await?
            };
            Ok((Arc::new(dataset), found, every))
        })?;
        let mut seen = HashSet::new();
        let doubled = every
            .iter()
            .flat_map(|batch| (0..batch.num_rows()).map(move |row| text(batch, "id", row)))
            .filter(|&id| !seen.insert(id))
            .collect();
        let mut cards = Vec::new();
        for batch in &found {
            for row in 0..batch.num_rows() {
                if uuid(text(batch, "id", row)) {
                    cards.push(card(batch, row, &doubled, now)?);
                }
            }
        }
        Ok(OwnerlessCards { dataset, cards })
    }

    /// Write the strengths, and `now` as the time they hold since. No other column is written.
    pub(crate) fn fade_ownerless(
        &self,
        read: &OwnerlessCards,
        strengths: &[(&str, f64)],
        now: i64,
    ) -> Result<usize, StoreError> {
        self.writable()?;
        let sound = |&(id, strength): &(&str, f64)| uuid(id) && (0.01..=1.).contains(&strength);
        if !strengths.iter().all(sound) {
            return Err(StoreError::InvalidInput);
        }
        let ids = strengths.iter().map(|card| card.0);
        let values = strengths.iter().map(|card| card.1);
        let columns: [(&str, ArrayRef); 3] = [
            ("id", Arc::new(StringArray::from_iter_values(ids))),
            (STRENGTH, Arc::new(Float64Array::from_iter_values(values))),
            (
                SINCE,
                Arc::new(Float64Array::from_value(now as f64, strengths.len())),
            ),
        ];
        self.write_ownerless(read, columns)
    }

    /// Archive these of the cards that were read. The caller has a copy of each.
    pub(crate) fn archive_ownerless(
        &self,
        read: &OwnerlessCards,
        ids: &[&str],
    ) -> Result<usize, StoreError> {
        self.writable()?;
        let status = std::iter::repeat_n("archived", ids.len());
        let columns: [(&str, ArrayRef); 2] = [
            (
                "id",
                Arc::new(StringArray::from_iter_values(ids.iter().copied())),
            ),
            ("status", Arc::new(StringArray::from_iter_values(status))),
        ];
        self.write_ownerless(read, columns)
    }

    /// Write these columns of the cards that were read; the first says which.
    fn write_ownerless(
        &self,
        read: &OwnerlessCards,
        columns: impl IntoIterator<Item = (&'static str, ArrayRef)>,
    ) -> Result<usize, StoreError> {
        let (mut fields, mut arrays) = (Vec::new(), Vec::new());
        for (name, values) in columns {
            let field = self.schema.field_with_name(name);
            let field = field.map_err(|_| StoreError::Corrupt)?.clone();
            let values = arrow_cast::cast(&values, field.data_type());
            arrays.push(values.map_err(|_| StoreError::Corrupt)?);
            fields.push(field);
        }
        let schema = Arc::new(Schema::new(fields));
        let batch =
            RecordBatch::try_new(schema.clone(), arrays).map_err(|_| StoreError::Corrupt)?;
        let (table, dataset) = (self.table.clone(), read.dataset.clone());
        self.executor.run(async move {
            // With a part of the columns Lance writes these alone, beside the files that hold the rest.
            let job = MergeInsertBuilder::try_new(dataset, vec!["id".into()])
                .map_err(|error| lance_error(&error))?
                .when_matched(WhenMatched::UpdateAll)
                .when_not_matched(WhenNotMatched::DoNothing)
                .conflict_retries(0)
                .try_build()
                .map_err(|error| lance_error(&error))?;
            let batches = RecordBatchIterator::new([Ok(batch)], schema);
            let (next, written) = job
                .execute_reader(Box::new(batches))
                .await
                .map_err(|error| lance_error(&error))?;
            publish(&table, &next).await?;
            usize::try_from(written.num_updated_rows).map_err(|_| StoreError::Corrupt)
        })
    }

    /// The whole rows of these of the cards that were read, as they were then.
    pub(crate) fn ownerless_rows(
        &self,
        read: &OwnerlessCards,
        ids: &[&str],
    ) -> Result<Vec<MemoryRow>, StoreError> {
        self.trusted()?;
        let mut rows = Vec::with_capacity(ids.len());
        for ids in ids.chunks(MAX_IDS) {
            let (dataset, filter) = (read.dataset.clone(), listed(ids)?);
            let found = self.executor.run(async move {
                let mut scan = dataset.scan();
                scan.filter(&filter).map_err(|error| lance_error(&error))?;
                collect(&scan).await
            })?;
            rows.extend(row::from_batches(&found)?);
        }
        Ok(rows)
    }

    /// Delete these of the cards that were read.
    pub(crate) fn delete_ownerless(
        &self,
        read: &OwnerlessCards,
        ids: &[&str],
    ) -> Result<usize, StoreError> {
        self.writable()?;
        let filter = listed(ids)?;
        let (table, dataset) = (self.table.clone(), read.dataset.clone());
        self.executor.run(async move {
            let next = DeleteBuilder::new(dataset, filter)
                .conflict_retries(0)
                .execute()
                .await
                .map_err(|error| lance_error(&error))?;
            publish(&table, &next).await
        })?;
        Ok(ids.len())
    }

    /// Let the words of the table keep up, once after all of these changes: they are read as a whole for
    /// it. Until then the next search does it.
    pub(crate) fn settle_ownerless(&self) -> Result<(), StoreError> {
        self.maintain_lexical(Ok(()))
    }
}

fn listed(ids: &[&str]) -> Result<String, StoreError> {
    if !ids.iter().all(|id| uuid(id)) {
        return Err(StoreError::InvalidInput);
    }
    let ids: Vec<_> = ids.iter().map(|id| sql_string(id)).collect();
    Ok(format!("id IN ({})", ids.join(", ")))
}

/// Let the handle of the store go on from what was just committed.
async fn publish(table: &lancedb::Table, next: &Dataset) -> Result<(), StoreError> {
    let handle = table.dataset().ok_or(StoreError::Unavailable)?;
    handle.set_latest(next.clone()).await;
    Ok(())
}
