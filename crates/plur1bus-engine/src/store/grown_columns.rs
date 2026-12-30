//! Baseline columns that an older plugin version appended with `addColumns` to a table it had
//! created without them. Lance takes type and nullability from the SQL literal, so such a
//! column is required, and a number appended with an integer literal is `Int64`.
//!
//! The list is read from the plugin's history (tags v1.0.0 to v7.29.3): every baseline column
//! except `id`, `text`, `vector`, `importance`, `category` and `createdAt` was appended by some
//! version, with the literal kind recorded here. Nothing else is accepted.
use crate::contract::{MemoryRow, StoreError};
use arrow_schema::{DataType, Field, Schema};
use serde_json::Value;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

/// The one `Int64` column that fractions are computed for: retrieval reinforcement multiplies
/// it. It is rounded, not refused, so that the write around it is not lost.
const HALF_LIFE: &str = "halfLifeDays";

/// Appended with an integer literal.
const INTEGER: [&str; 24] = [
    "expiresAt",
    "sourceTimestamp",
    "replayCount",
    "lastReplayed",
    "retrievalCount",
    "lastRetrievedAt",
    "halfLifeDays",
    "lastStrengthenedAt",
    "lastDynamicsAt",
    "neverForget",
    "versionNumber",
    "versionCreatedAt",
    "updatedAt",
    "remindAt",
    "remindedAt",
    "dispatchedAt",
    "acknowledgedAt",
    "cancelledAt",
    "dispatchCount",
    "lastDispatchAttemptAt",
    "nextDispatchAttemptAt",
    "epistemicStatusUpdatedAt",
    "validFrom",
    "validUntil",
];
/// Appended with a decimal literal.
const DECIMAL: [&str; 4] = [
    "emotionalIntensity",
    "memoryStrength",
    "coreMemoryScore",
    "reconsolidationConfidence",
];
/// Appended with a text literal.
const TEXT: [&str; 34] = [
    "type",
    "summary",
    "origin",
    "mergedFrom",
    "agentId",
    "storedBy",
    "sourceTurnId",
    "sourceMessageRole",
    "sourceUrl",
    "evidenceQuote",
    "scope",
    "ownerUserId",
    "emotionalValence",
    "emotionalDominant",
    "moodContextAtCapture",
    "emotionStatus",
    "importanceStatus",
    "memoryClass",
    "coreMemoryReason",
    "previousVersion",
    "supersededBy",
    "updateSource",
    "updateEvidence",
    "status",
    "workspaceId",
    "workspaceKey",
    "memoryKind",
    "reminderStatus",
    "reminderKey",
    "epistemicStatus",
    "epistemicStatusActor",
    "epistemicStatusReason",
    "previousEpistemicStatus",
    "chunkGroupId",
];
/// `false` in the memory database, `0` in the database adapter.
const CONFIRMED: &str = "confirmed";

/// Whether the history shows `field` as an appended baseline column in exactly this form.
pub(crate) fn appended(field: &Field) -> bool {
    let name = field.name().as_str();
    !field.is_nullable()
        && match field.data_type() {
            DataType::Utf8 | DataType::LargeUtf8 => TEXT.contains(&name),
            DataType::Int64 => name == CONFIRMED || INTEGER.contains(&name),
            DataType::Float64 => DECIMAL.contains(&name),
            DataType::Boolean => name == CONFIRMED,
            _ => false,
        }
}

/// Whether the table has at least one appended baseline column. The vector column and the six
/// columns no version appended are never counted.
pub(crate) fn is_grown(schema: &Schema) -> bool {
    schema.fields().iter().any(|field| appended(field))
}

/// The static name of an `Int64` baseline column.
fn integer_name(name: &str) -> Option<&'static str> {
    INTEGER
        .iter()
        .chain([&CONFIRMED])
        .copied()
        .find(|column| *column == name)
}

/// The whole number `value` stands for in the `Int64` column `name`. A fraction in
/// `halfLifeDays` is rounded to the nearest day, at least one; this is the only place that
/// rounds. In every other column a fraction is refused by name and never cut off.
pub(super) fn integer(name: &str, value: &Value) -> Result<i64, StoreError> {
    let column = integer_name(name).ok_or(StoreError::Corrupt)?;
    if let Some(flag) = value.as_bool().filter(|_| column == CONFIRMED) {
        return Ok(i64::from(flag));
    }
    if let Some(whole) = value.as_i64() {
        return Ok(whole);
    }
    let number = value.as_f64().ok_or(StoreError::Corrupt)?;
    // Above 2^53 a float no longer stands for one whole number.
    const EXACT: f64 = 9_007_199_254_740_992.;
    if number.abs() > EXACT {
        return Err(StoreError::InvalidInput);
    }
    let number = match number.fract() == 0. {
        true => number,
        false if column == HALF_LIFE => number.round().max(1.),
        false => return Err(StoreError::FractionalValue { column }),
    };
    #[allow(clippy::cast_possible_truncation, reason = "whole and within 2^53")]
    Ok(number as i64)
}

/// The literal that compares a stored number: a whole number without a decimal point. Lance
/// refuses a decimal literal against an `Int64` column, and takes a whole one for `Float64`.
pub(super) fn sql_number(number: &serde_json::Number) -> String {
    // `f64` displays a whole value without a point.
    number
        .as_f64()
        .map_or_else(|| number.to_string(), |value| value.to_string())
}

/// The update literal for a patch of `column`, where the column's storage asks for another one
/// than the patched value would give. Lance would cut a fraction off without a word.
pub(super) fn patch_literal(
    schema: &Schema,
    column: &str,
    value: &Value,
) -> Result<Option<String>, StoreError> {
    match schema.field_with_name(column) {
        Ok(field) if field.data_type() == &DataType::Int64 && integer_name(column).is_some() => {
            Ok(Some(integer(column, value)?.to_string()))
        }
        _ => Ok(None),
    }
}

fn half_life_is_integer(schema: &Schema) -> bool {
    schema
        .field_with_name(HALF_LIFE)
        .is_ok_and(|field| field.data_type() == &DataType::Int64)
}

/// `row` with the half-life this table will hold, for whoever compares it with a stored row.
pub(super) fn fitted(schema: &Schema, mut row: MemoryRow) -> Result<MemoryRow, StoreError> {
    if half_life_is_integer(schema) {
        let days = integer(HALF_LIFE, &Value::Number(row.half_life_days.clone()))?;
        #[allow(clippy::cast_precision_loss, reason = "within 2^53")]
        let days = serde_json::Number::from_f64(days as f64);
        row.half_life_days = days.ok_or(StoreError::InvalidInput)?;
    }
    Ok(row)
}

/// Say once per table and process that half-lives are rounded there. The line names neither
/// the table nor a value. Returns whether it was written.
pub(super) fn note_rounding(
    table: &Path,
    schema: &Schema,
    half_lives: impl IntoIterator<Item = f64>,
) -> bool {
    static NOTED: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);
    if !half_life_is_integer(schema) || !half_lives.into_iter().any(|days| days.fract() != 0.) {
        return false;
    }
    let first = NOTED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashSet::new)
        .insert(table.to_path_buf());
    if first {
        log::info!("store: halfLifeDays is rounded to whole days on a grown table");
    }
    first
}

/// Whether the current plugin appends this baseline column to a table that lacks it.
pub(crate) fn appendable(name: &str) -> bool {
    name == CONFIRMED
        || [&INTEGER[..], &DECIMAL[..], &TEXT[..]]
            .iter()
            .any(|list| list.contains(&name))
}

/// The literal for `confirmed`, which is a number where the database adapter added it.
pub(super) fn confirmed_literal(schema: &Schema, confirmed: bool) -> &'static str {
    let number = schema
        .field_with_name(CONFIRMED)
        .is_ok_and(|field| field.data_type() == &DataType::Int64);
    match (number, confirmed) {
        (true, true) => "1",
        (true, false) => "0",
        (false, true) => "true",
        (false, false) => "false",
    }
}

#[cfg(test)]
#[path = "grown_column_tests.rs"]
pub(super) mod tests;
