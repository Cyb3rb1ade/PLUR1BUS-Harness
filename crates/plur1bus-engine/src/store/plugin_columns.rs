//! Opaque columns written by the 7.21.11 Plugin. They are outside the MemoryRow and ACL contracts.
use super::row;
use crate::contract::{MemoryRow, StoreError};
use arrow_array::RecordBatchIterator;
use arrow_schema::{DataType, Schema, SchemaRef};
use futures::TryStreamExt;
use lance::dataset::{MergeInsertBuilder, WhenMatched, WhenNotMatched};
use serde_json::Value;
use std::{collections::HashMap, sync::Arc};

const CONTEXT: [&str; 4] = [
    "sessionKey",
    "embeddingTextMode",
    "sensitivity",
    "sensitivitySource",
];
const SPEAKERS: [&str; 6] = [
    "speakerName",
    "speakerId",
    "speakerKind",
    "groupTitle",
    "threadId",
    "replyToId",
];

pub(super) fn contains(name: &str) -> bool {
    CONTEXT.contains(&name) || SPEAKERS.contains(&name)
}

pub(super) fn default_text(name: &str) -> &'static str {
    if name == "embeddingTextMode" {
        "raw"
    } else {
        ""
    }
}

/// A fresh table infers nullable columns from its seed. A writable Node open adds
/// SQL literals as non-nullable columns, possibly to an older nullable context tail.
pub(super) fn validate_layout(schema: &Schema) -> Result<(), StoreError> {
    let field_slot = |name| schema.index_of(name).map_err(|_| StoreError::Corrupt);
    let valid_from = field_slot("validFrom")?;
    let valid_until = field_slot("validUntil")?;
    let base_end = field_slot("chunkGroupId")?;
    let speaker_slots = SPEAKERS
        .iter()
        .filter_map(|name| schema.index_of(name).ok())
        .collect::<Vec<_>>();
    let context_slots = CONTEXT
        .iter()
        .filter_map(|name| schema.index_of(name).ok())
        .collect::<Vec<_>>();
    let fresh = speaker_slots
        .first()
        .is_some_and(|slot| *slot < valid_until);
    let ordered = |slots: &[usize]| slots.windows(2).all(|pair| pair[0] < pair[1]);
    if !ordered(&speaker_slots) || !ordered(&context_slots) {
        return Err(StoreError::Corrupt);
    }
    for &slot in &context_slots {
        let field = schema.field(slot);
        if slot <= base_end || (fresh && !field.is_nullable()) || !text(field.data_type()) {
            return Err(StoreError::Corrupt);
        }
    }
    for &slot in &speaker_slots {
        let field = schema.field(slot);
        let placement = if fresh {
            valid_from < slot && slot < valid_until && field.is_nullable()
        } else {
            slot > context_slots.last().copied().unwrap_or(base_end) && !field.is_nullable()
        };
        if !placement || !text(field.data_type()) {
            return Err(StoreError::Corrupt);
        }
    }
    Ok(())
}

pub(super) fn text(data_type: &DataType) -> bool {
    matches!(data_type, DataType::Utf8 | DataType::LargeUtf8)
}

pub(super) async fn merge_preserving(
    table: lancedb::Table,
    schema: SchemaRef,
    rows: Vec<MemoryRow>,
    values: Vec<Value>,
) -> Result<(), StoreError> {
    let columns = schema
        .fields()
        .iter()
        .filter_map(|field| contains(field.name()).then_some(field.name().as_str()))
        .collect::<Vec<_>>();
    let handle = table.dataset().ok_or(StoreError::Unavailable)?;
    // Read opaque values and merge against the same snapshot. A retry in Lance would
    // reuse the old input batch, so retry here and read the values again after contention.
    for _ in 0..3 {
        let mut current = handle
            .get_mut()
            .await
            .map_err(|_| StoreError::Unavailable)?;
        let actual = Schema::from(current.schema());
        row::validate_open_schema(&actual, false)?;
        if actual.fields() != schema.fields() {
            return Err(StoreError::Busy);
        }
        let values = with_existing(&current, &rows, values.clone(), &columns).await?;
        let batch = row::values_to_batch(&rows, &values, schema.clone())?;
        let mut merge = MergeInsertBuilder::try_new(Arc::new(current.clone()), vec!["id".into()])
            .map_err(|error| lance_error(&error))?;
        let job = merge
            .when_matched(WhenMatched::UpdateAll)
            .when_not_matched(WhenNotMatched::InsertAll)
            .conflict_retries(0)
            .try_build()
            .map_err(|error| lance_error(&error))?;
        let batches = RecordBatchIterator::new([Ok(batch)], schema.clone());
        match job
            .execute_reader(Box::new(batches))
            .await
            .map_err(|error| lance_error(&error))
        {
            Ok((next, _)) => {
                *current = next.as_ref().clone();
                return Ok(());
            }
            Err(StoreError::Busy) => continue,
            Err(error) => return Err(error),
        }
    }
    Err(StoreError::Busy)
}

async fn with_existing(
    dataset: &lance::Dataset,
    rows: &[MemoryRow],
    mut values: Vec<Value>,
    columns: &[&str],
) -> Result<Vec<Value>, StoreError> {
    let projection = std::iter::once("id")
        .chain(columns.iter().copied())
        .collect::<Vec<_>>();
    let mut existing = HashMap::new();
    for group in rows.chunks(128) {
        let ids = group
            .iter()
            .map(|row| super::filter::sql_string(&row.id))
            .collect::<Vec<_>>()
            .join(", ");
        let mut scan = dataset.scan();
        scan.project(&projection)
            .map_err(|error| lance_error(&error))?;
        scan.filter(&format!("id IN ({ids})"))
            .map_err(|error| lance_error(&error))?;
        let mut stream = scan
            .try_into_stream()
            .await
            .map_err(|error| lance_error(&error))?;
        while let Some(batch) = stream
            .try_next()
            .await
            .map_err(|error| lance_error(&error))?
        {
            for value in row::json_rows(&batch)? {
                let id = value["id"].as_str().ok_or(StoreError::Corrupt)?.to_owned();
                if existing.insert(id, value).is_some() {
                    return Err(StoreError::Corrupt);
                }
            }
        }
    }
    for (row, value) in rows.iter().zip(&mut values) {
        if let Some(previous) = existing.get(&row.id) {
            let object = value.as_object_mut().ok_or(StoreError::Corrupt)?;
            for &name in columns {
                // Arrow JSON omits NULL. Preserve it as NULL on an existing row,
                // while leaving absent fields on new rows to the pinned defaults.
                object.insert(name.to_owned(), previous[name].clone());
            }
        }
    }
    Ok(values)
}

fn lance_error(error: &lance::Error) -> StoreError {
    match error {
        lance::Error::CommitConflict { .. }
        | lance::Error::RetryableCommitConflict { .. }
        | lance::Error::TooMuchWriteContention { .. } => StoreError::Busy,
        _ => StoreError::Unavailable,
    }
}
