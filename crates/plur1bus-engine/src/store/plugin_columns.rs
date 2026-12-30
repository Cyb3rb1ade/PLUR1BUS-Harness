//! Plugin columns through 7.29.7. They are outside the MemoryRow and ACL contracts.
use super::row;
use crate::contract::{MemoryRow, StoreError};
use crate::text::js::{js_to_lower_case, js_trim};
use arrow_array::RecordBatchIterator;
use arrow_schema::{DataType, Field, Schema, SchemaRef};
use futures::TryStreamExt;
use lance::dataset::{MergeInsertBuilder, WhenMatched, WhenNotMatched};
use serde_json::Value;
use std::{borrow::Cow, collections::HashMap, sync::Arc};

const CONTEXT: [&str; 4] = [
    "sessionKey",
    "embeddingTextMode",
    "sensitivity",
    "sensitivitySource",
];
const JUDGMENT: [&str; 2] = ["sensitivity", "sensitivitySource"];
const SPEAKERS: [&str; 6] = [
    "speakerName",
    "speakerId",
    "speakerKind",
    "groupTitle",
    "threadId",
    "replyToId",
];
const EXTRAS: [(&str, &str, &str); 6] = [
    ("sourceMessageId", "sourceTurnId", "sourceMessageRole"),
    ("reminderDeliveryChannel", "reminderStatus", "remindAt"),
    ("reminderQuestionText", "reminderKey", "dispatchCount"),
    ("addressedToAgent", "replyToId", "validUntil"),
    ("embeddingContextHeader", "embeddingTextMode", "sensitivity"),
    (
        "embeddingContextVersion",
        "embeddingTextMode",
        "sensitivity",
    ),
];

/// The hash of the message a card keeps only the beginning of.
const SOURCE_HASH: &str = "sourceTextHash";
/// Since 7.29.5: the receipt of the last update of the retrieval counter, and that hash. The plugin keeps both
/// nullable, so that its older versions can still append a row. A new table has them behind the counter; to an
/// older one they are appended, by either of two writers, and an upgrade can be cut off between them.
const LATE: [&str; 2] = ["retrievalOperationId", SOURCE_HASH];
/// Which copy a private card got when `migrate-legacy-shared --apply` shared it. Only that command appends it.
const SHARE_MARKER: &str = "legacyShareMigrationMarker";

/// The columns the Harness gives its own tables (R-RS27-5), and the field metadata that says it did.
const OWN: [&str; 3] = ["sessionKey", "sensitivity", "sensitivitySource"];
const OWN_MARK: (&str, &str) = ("plur1bus.origin-columns", "1");

/// Who added the columns of a table that say where a card comes from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum OriginColumns {
    /// There are none.
    Absent,
    /// The Harness: what they hold, it wrote.
    Own,
    /// A plugin, or nobody can say who.
    Plugin,
}

/// Exactly the three own columns, each with the mark, and no other plugin column. The mark alone is not
/// enough: a plugin that opens the table for writing appends the columns it misses and leaves the mark
/// in place. Every plugin version that knows `sessionKey` misses `embeddingTextMode`, and cannot write
/// a row before it is there.
pub(crate) fn origin_columns(schema: &Schema) -> OriginColumns {
    let mut own = 0;
    for field in schema
        .fields()
        .iter()
        .filter(|field| contains(field.name()))
    {
        if !is_own(field) {
            return OriginColumns::Plugin;
        }
        own += 1;
    }
    match own {
        0 => OriginColumns::Absent,
        3 => OriginColumns::Own,
        _ => OriginColumns::Plugin,
    }
}

fn is_own(field: &Field) -> bool {
    OWN.contains(&field.name().as_str())
        && field.is_nullable()
        && text(field.data_type())
        && field.metadata().get(OWN_MARK.0).map(String::as_str) == Some(OWN_MARK.1)
}

/// The own columns as they are added: nullable, so that adding them writes no row. NULL in `sessionKey`
/// therefore says that the row is older than the column; the engine itself never writes it.
pub(super) fn own_fields() -> Vec<Field> {
    OWN.map(|name| {
        let mark = HashMap::from([(OWN_MARK.0.to_owned(), OWN_MARK.1.to_owned())]);
        Field::new(name, DataType::Utf8, true).with_metadata(mark)
    })
    .to_vec()
}

/// The schema without the marked columns, for the layout rules, which know the order of the seed row and
/// of what a plugin appends. The marked ones may stand anywhere behind the seed row.
pub(super) fn without_own(schema: &Schema) -> Result<Cow<'_, Schema>, StoreError> {
    let Some(first) = schema.fields().iter().position(|field| is_own(field)) else {
        return Ok(Cow::Borrowed(schema));
    };
    let seed_column = |field: &Arc<Field>| {
        field.is_nullable() && !contains(field.name()) && !super::grown_columns::appended(field)
    };
    if schema.fields().iter().skip(first).any(seed_column) {
        return Err(StoreError::Corrupt);
    }
    let rest = schema.fields().iter().filter(|field| !is_own(field));
    Ok(Cow::Owned(Schema::new_with_metadata(
        rest.cloned().collect::<Vec<_>>(),
        schema.metadata().clone(),
    )))
}

/// R-RS2-0 (extends R-Ü9-5): any plugin column from 7.21.2 on, the ten older
/// context and speaker columns as well as the six newer ones and the three since
/// 7.29.5, marks a table whose chat origin and confidentiality the engine does not
/// evaluate before Ü24 and Ü15. The engine never adds one of them to a table that
/// has any, and what it adds to its own tables does not count (R-RS27-5).
pub(super) fn origin_unverified(schema: &Schema) -> bool {
    origin_columns(schema) == OriginColumns::Plugin
}

pub(crate) fn contains(name: &str) -> bool {
    CONTEXT.contains(&name)
        || SPEAKERS.contains(&name)
        || EXTRAS.iter().any(|&(column, _, _)| column == name)
        || since_7295(name)
}

/// These say nothing about where the seed row ends: they can be nullable wherever they stand.
fn since_7295(name: &str) -> bool {
    LATE.contains(&name) || name == SHARE_MARKER
}

pub(super) fn default_text(name: &str) -> &'static str {
    match name {
        "embeddingTextMode" => "raw",
        SHARE_MARKER => "{}",
        _ => "",
    }
}

/// The last column of the seed row. Its columns are nullable, and what a plugin appends with a literal is
/// required.
pub(super) fn seed_end(schema: &Schema) -> Result<usize, StoreError> {
    let in_seed = |field: &Arc<Field>| field.is_nullable() && !since_7295(field.name());
    let end = schema.fields().iter().rposition(in_seed);
    end.ok_or(StoreError::Corrupt)
}

/// A fresh table infers nullable columns from its seed. A writable Node open adds
/// SQL literals as non-nullable columns, possibly to an older nullable context tail.
pub(super) fn validate_layout(schema: &Schema) -> Result<(), StoreError> {
    if super::grown_columns::is_grown(schema) {
        return validate_grown_layout(schema);
    }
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
    // Fresh nullable fields have a fixed place in the seed. Existing tables
    // append only the fields they lack, possibly after sharing columns and
    // earlier upgrades. SQL literal 0 is Int64, the seed's JS number is Float64.
    let seed_end = seed_end(schema)?;
    for (name, left, right) in EXTRAS {
        let Ok(slot) = schema.index_of(name) else {
            continue;
        };
        let field = schema.field(slot);
        let placement = if field.is_nullable() {
            field_slot(left)? < slot && slot < field_slot(right)?
        } else {
            slot > seed_end
        };
        let valid_type = if name == "embeddingContextVersion" {
            if field.is_nullable() {
                field.data_type() == &DataType::Float64
            } else {
                field.data_type() == &DataType::Int64
            }
        } else {
            text(field.data_type())
        };
        if !placement || !valid_type {
            return Err(StoreError::Corrupt);
        }
    }
    for (left, right) in [
        ("embeddingContextHeader", "embeddingContextVersion"),
        ("reminderDeliveryChannel", "reminderQuestionText"),
    ] {
        if let (Ok(a), Ok(b)) = (schema.index_of(left), schema.index_of(right)) {
            if a > b || schema.field(a).is_nullable() != schema.field(b).is_nullable() {
                return Err(StoreError::Corrupt);
            }
        }
    }
    validate_since_7295(schema, seed_end)
}

/// The columns since 7.29.5. The first two stand in the seed row together, between the retrieval counter and
/// its time, or behind that row, each on its own. The marker is only ever appended.
fn validate_since_7295(schema: &Schema, seed_end: usize) -> Result<(), StoreError> {
    let slot = |name: &str| schema.index_of(name).ok();
    let seed = ["retrievalCount", LATE[0], LATE[1], "lastRetrievedAt"].map(slot);
    let in_seed = seed.is_sorted() && seed[0].is_some() && seed[3].is_some_and(|at| at < seed_end);
    let mut late = LATE.into_iter().filter_map(slot);
    let nullable_text = |at: usize| {
        let field = schema.field(at);
        field.is_nullable() && text(field.data_type())
    };
    if !late.clone().all(nullable_text) || !(in_seed || late.all(|at| at > seed_end)) {
        return Err(StoreError::Corrupt);
    }
    // A literal makes it required. A copy that was being made got it without a value.
    match slot(SHARE_MARKER) {
        Some(at) if at < seed_end || !text(schema.field(at).data_type()) => {
            Err(StoreError::Corrupt)
        }
        _ => Ok(()),
    }
}

/// A table with appended baseline columns has no fixed neighbours for the plugin columns. The
/// nullable ones are from its seed row, the required ones were appended; each keeps its type and
/// the plugin's order within its group.
fn validate_grown_layout(schema: &Schema) -> Result<(), StoreError> {
    let seed_end = seed_end(schema)?;
    for group in [&SPEAKERS[..], &CONTEXT[..]] {
        let slots = group
            .iter()
            .filter_map(|name| schema.index_of(name).ok())
            .collect::<Vec<_>>();
        if !slots.windows(2).all(|pair| pair[0] < pair[1]) {
            return Err(StoreError::Corrupt);
        }
    }
    for (slot, field) in schema.fields().iter().enumerate() {
        let name = field.name().as_str();
        if !contains(name) {
            continue;
        }
        let valid_type = if name == "embeddingContextVersion" {
            field.data_type()
                == if field.is_nullable() {
                    &DataType::Float64
                } else {
                    &DataType::Int64
                }
        } else {
            text(field.data_type())
        };
        if !valid_type || (!field.is_nullable() && slot < seed_end) {
            return Err(StoreError::Corrupt);
        }
    }
    validate_since_7295(schema, seed_end)
}

pub(super) fn text(data_type: &DataType) -> bool {
    matches!(data_type, DataType::Utf8 | DataType::LargeUtf8)
}

/// Only internally generated column names reach this predicate.
pub(super) fn default_predicate(name: &str) -> Option<String> {
    if !contains(name) {
        return None;
    }
    if LATE.contains(&name) {
        // On a card that is older than the column it is NULL, which says the same.
        return Some(format!("({name} IS NULL OR {name} = '')"));
    }
    let value = if name == "embeddingContextVersion" {
        "0".to_owned()
    } else {
        super::filter::sql_string(default_text(name))
    };
    Some(format!("{name} = {value}"))
}

fn same_layout(current: &lance::Dataset, opened: &Schema) -> Result<(), StoreError> {
    let actual = Schema::from(current.schema());
    row::validate_open_schema(&actual, false)?;
    if actual.fields() != opened.fields() {
        return Err(StoreError::Busy);
    }
    Ok(())
}

// Bind both the filter and the column set to a single version. An automatic
// retry could pick up a new column without guarding its value.
/// Conflicting commits retried on a fresh snapshot, as many as Lance retries by default.
const PATCH_ATTEMPTS: usize = 10;

pub(super) async fn patch_content(
    table: lancedb::Table,
    schema: SchemaRef,
    predicate: String,
    values: Vec<(String, String)>,
    // The new text and summary, as far as the patch has them.
    content: (Option<String>, Option<String>),
) -> Result<usize, StoreError> {
    let handle = table.dataset().ok_or(StoreError::Unavailable)?;
    let mut current = handle
        .get_mut()
        .await
        .map_err(|_| StoreError::Unavailable)?;
    // A concurrent metadata edit can conflict even when the content is
    // unchanged. Recheck the schema and keep the original content predicate
    // on every fresh snapshot. A different body must never be rebound here.
    for attempt in 0..PATCH_ATTEMPTS {
        if attempt != 0 {
            current
                .checkout_latest()
                .await
                .map_err(|e| lance_error(&e))?;
        }
        same_layout(&current, &schema)?;
        let mut values = values.clone();
        values.extend(outdated_judgment(&current, &predicate, &content).await?);
        let mut builder = lance::dataset::UpdateBuilder::new(Arc::new(current.clone()))
            .conflict_retries(0)
            .update_where(&predicate)
            .map_err(|e| lance_error(&e))?;
        for (name, value) in &values {
            builder = builder.set(name, value).map_err(|e| lance_error(&e))?;
        }
        match builder
            .build()
            .map_err(|e| lance_error(&e))?
            .execute()
            .await
            .map_err(|e| lance_error(&e))
        {
            Ok(result) => {
                *current = result.new_dataset.as_ref().clone();
                return usize::try_from(result.rows_updated).map_err(|_| StoreError::Corrupt);
            }
            Err(StoreError::Busy) => continue,
            Err(error) => return Err(error),
        }
    }
    Err(StoreError::Busy)
}

pub(super) async fn delete_capture(
    table: lancedb::Table,
    schema: SchemaRef,
    predicate: String,
) -> Result<(), StoreError> {
    let handle = table.dataset().ok_or(StoreError::Unavailable)?;
    let mut current = handle
        .get_mut()
        .await
        .map_err(|_| StoreError::Unavailable)?;
    same_layout(&current, &schema)?;
    let next = lance::dataset::DeleteBuilder::new(Arc::new(current.clone()), predicate)
        .conflict_retries(0)
        .execute()
        .await
        .map_err(|e| lance_error(&e))?;
    *current = next.as_ref().clone();
    Ok(())
}

pub(super) async fn merge_preserving(
    table: lancedb::Table,
    schema: SchemaRef,
    rows: Vec<MemoryRow>,
    values: Vec<Value>,
    predecessor: Option<MemoryRow>,
) -> Result<(), StoreError> {
    let columns = schema
        .fields()
        .iter()
        .filter_map(|field| contains(field.name()).then_some(field.name().as_str()))
        .collect::<Vec<_>>();
    let handle = table.dataset().ok_or(StoreError::Unavailable)?;
    // Read opaque values and merge against the same snapshot. A retry in Lance would
    // reuse the old input batch, so retry here and read the values again after contention.
    for _ in 0..PATCH_ATTEMPTS {
        let mut current = handle
            .get_mut()
            .await
            .map_err(|_| StoreError::Unavailable)?;
        same_layout(&current, &schema)?;
        let values = with_existing(
            &current,
            &rows,
            values.clone(),
            &columns,
            predecessor.as_ref(),
        )
        .await?;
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
    predecessor: Option<&MemoryRow>,
) -> Result<Vec<Value>, StoreError> {
    let links = columns.contains(&"sourceMessageId");
    let context = columns.contains(&"embeddingContextHeader");
    let judged = JUDGMENT.iter().any(|name| columns.contains(name));
    let hashed = columns.contains(&SOURCE_HASH);
    let projection = std::iter::once("id")
        .chain(
            ["text", "summary"]
                .into_iter()
                .filter(|_| links || context || judged || hashed),
        )
        .chain(std::iter::once("vector").filter(|_| context))
        .chain(columns.iter().copied())
        .collect::<Vec<_>>();
    let mut existing = HashMap::new();
    for group in rows.chunks(128) {
        let ids = group
            .iter()
            .chain(predecessor)
            .map(|row| super::filter::sql_string(&row.id))
            .collect::<Vec<_>>()
            .join(", ");
        let mut scan = dataset.scan();
        if predecessor.is_none() {
            scan.project(&projection)
                .map_err(|error| lance_error(&error))?;
        }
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
    if let Some(old) = predecessor {
        // Never copy a stale or foreign row, or overwrite an occupied target.
        // Both reads and the guarded merge use this same Lance snapshot.
        let [next] = rows else {
            return Err(StoreError::InvalidInput);
        };
        let source = existing.remove(&old.id).ok_or(StoreError::Busy)?;
        let actual = row::decode_row(source.clone())?;
        if !existing.is_empty()
            || row::row_values(&[actual])? != row::row_values(std::slice::from_ref(old))?
        {
            return Err(StoreError::Busy);
        }
        existing.insert(next.id.clone(), source);
    }
    for (row, value) in rows.iter().zip(&mut values) {
        if let Some(previous) = existing.get(&row.id) {
            let object = value.as_object_mut().ok_or(StoreError::Corrupt)?;
            // Compare the same Lance snapshot we are merging. Never carry a
            // direct message reference across a rewrite of its content.
            let reworded = previous["text"].as_str().unwrap_or_default() != row.text;
            let rewritten =
                reworded || previous["summary"].as_str().unwrap_or_default() != row.summary;
            // A judgment is about the content it was made for.
            let unjudged = rewritten && !strict_by_hand(previous);
            // R-Ü9-7: a vector this engine computed (re-embedding, a text
            // change) has no context header, so the row stops claiming one.
            let revectored =
                context && (reworded || !same_vector(&previous["vector"], &row.vector));
            for &name in columns {
                // Arrow JSON omits NULL. Preserve it as NULL on an existing row,
                // while leaving absent fields on new rows to the pinned defaults.
                let retained = match name {
                    "sourceMessageId" if rewritten => Value::from(""),
                    SOURCE_HASH if reworded => Value::from(""),
                    // A receipt and a marker are about the row they stand in. A new version is another.
                    _ if predecessor.is_some() && since_7295(name) && name != SOURCE_HASH => {
                        Value::from(default_text(name))
                    }
                    _ if unjudged && JUDGMENT.contains(&name) => Value::from(""),
                    "embeddingContextHeader" if revectored => Value::from(""),
                    "embeddingContextVersion" if revectored => Value::from(0),
                    _ => previous[name].clone(),
                };
                object.insert(name.to_owned(), retained);
            }
        }
    }
    Ok(values)
}

/// Whether the row holds a level that keeps it in its chat and that no rule and no model set: a person
/// did, or nobody can say who. Such a level outlives a rewrite. The plugin writes only `rules` and `llm`,
/// and its own new version of a card (`lib/safe-update.js` `buildUpdateEntry`) holds no level at all.
fn strict_by_hand(row: &Value) -> bool {
    let word = |name: &str| js_to_lower_case(js_trim(row[name].as_str().unwrap_or_default()));
    match word("sensitivity").as_str() {
        "" | "banal" => false,
        "personal" | "confidential" => {
            !matches!(word("sensitivitySource").as_str(), "rules" | "llm")
        }
        _ => true,
    }
}

/// The literals that clear the judgment of the row a patch rewrites, read from the snapshot it writes.
async fn outdated_judgment(
    current: &lance::Dataset,
    predicate: &str,
    (text, summary): &(Option<String>, Option<String>),
) -> Result<Vec<(String, String)>, StoreError> {
    let schema = Schema::from(current.schema());
    let judgment = JUDGMENT
        .into_iter()
        .filter(|name| schema.index_of(name).is_ok())
        .collect::<Vec<_>>();
    if judgment.is_empty() || (text.is_none() && summary.is_none()) {
        return Ok(Vec::new());
    }
    let projection = [&["text", "summary"], judgment.as_slice()].concat();
    let mut scan = current.scan();
    scan.project(&projection).map_err(|e| lance_error(&e))?;
    scan.filter(predicate).map_err(|e| lance_error(&e))?;
    let batches = scan
        .try_into_stream()
        .await
        .map_err(|e| lance_error(&e))?
        .try_collect::<Vec<_>>()
        .await
        .map_err(|e| lance_error(&e))?;
    let mut rows = Vec::new();
    for batch in &batches {
        rows.extend(row::json_rows(batch)?);
    }
    let rewritten = |row: &Value| {
        [("text", text), ("summary", summary)]
            .into_iter()
            .any(|(name, new)| {
                new.as_ref()
                    .is_some_and(|new| row[name].as_str().unwrap_or_default() != new)
            })
    };
    match rows.as_slice() {
        [row] if rewritten(row) && !strict_by_hand(row) => Ok(judgment
            .into_iter()
            .map(|name| (name.to_owned(), "''".to_owned()))
            .collect()),
        [] | [_] => Ok(Vec::new()),
        // One patch cannot answer for two rows of one id.
        _ => Err(StoreError::Corrupt),
    }
}

fn same_vector(stored: &Value, vector: &[f32]) -> bool {
    stored.as_array().is_some_and(|items| {
        items.len() == vector.len()
            && items
                .iter()
                .zip(vector)
                .all(|(item, value)| item.as_f64().is_some_and(|v| v as f32 == *value))
    })
}

/// The patch literal for a new text, which is not the message the hash was taken of.
pub(super) fn clear_source_hash(schema: &Schema) -> Option<(String, String)> {
    let there = schema.index_of(SOURCE_HASH).is_ok();
    there.then(|| (SOURCE_HASH.to_owned(), "''".to_owned()))
}

/// R-Ü9-7: patch literals that clear the context header of a row whose vector
/// or text this engine rewrites, for the columns the table carries.
pub(super) fn clear_context_header(schema: &Schema) -> Vec<(String, String)> {
    [
        ("embeddingContextHeader", "''"),
        ("embeddingContextVersion", "0"),
    ]
    .into_iter()
    .filter(|(name, _)| schema.index_of(name).is_ok())
    .map(|(name, value)| (name.to_owned(), value.to_owned()))
    .collect()
}

fn lance_error(error: &lance::Error) -> StoreError {
    match error {
        lance::Error::CommitConflict { .. }
        | lance::Error::RetryableCommitConflict { .. }
        | lance::Error::TooMuchWriteContention { .. } => StoreError::Busy,
        _ => StoreError::Unavailable,
    }
}
