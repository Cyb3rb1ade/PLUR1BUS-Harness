//! Bounded native dedupe evidence survives live-journal caps. It grants no read/write authority.
use super::{
    derived_fields::{object, text, validate_object},
    journal_io,
    merged_order::field,
};
use crate::{
    contract::{Cancel, EngineError, StoreError},
    store::{directory::TrustedDirectory, state_file::StateFile},
    text::json::{parse_json, write_json, TolerantJsonValue as Json},
};
use std::collections::HashMap;
const NAME: &str = "native-append-history.json";

#[path = "append_history_offsets.rs"]
mod offsets;
pub(in crate::neo) use offsets::read_owned;

pub(super) fn read(dir: &TrustedDirectory, cancel: &Cancel) -> Result<Vec<Vec<Json>>, EngineError> {
    parse(journal_io::bytes(dir, NAME, cancel)?.as_deref(), cancel)
}

fn parse(bytes: Option<&[u8]>, cancel: &Cancel) -> Result<Vec<Vec<Json>>, EngineError> {
    let Some(bytes) = bytes else {
        return Ok(vec![vec![]; journal_io::FILES.len()]);
    };
    let value = parse_json(std::str::from_utf8(bytes).map_err(|_| StoreError::Corrupt)?)
        .map_err(|_| StoreError::Corrupt)?;
    validate_object(&value)?;
    if field(&value, "version") != Some(&text("1")) {
        return Err(StoreError::Corrupt.into());
    }
    let Some(Json::Array(groups)) = field(&value, "records") else {
        return Err(StoreError::Corrupt.into());
    };
    if groups.len() != journal_io::FILES.len() {
        return Err(StoreError::Corrupt.into());
    }
    let mut out = Vec::new();
    for group in groups {
        let Json::Array(rows) = group else {
            return Err(StoreError::Corrupt.into());
        };
        if rows.len() > journal_io::MAX_ROWS {
            return Err(StoreError::Unavailable.into());
        }
        for row in rows {
            cancel.check()?;
            journal_io::id(row)?;
        }
        out.push(rows.clone());
    }
    Ok(out)
}

fn evidence(row: &Json) -> Result<Json, StoreError> {
    validate_object(row)?;
    let Json::Object(fields) = row else {
        return Err(StoreError::Corrupt);
    };
    // Keep every ACL spelling, including legacy/conflicting claims. Projection cannot turn an
    // invisible source into owned evidence. No message content or embedding is copied.
    let keys = [
        "id",
        "ownerUserId",
        "ownerId",
        "agentId",
        "workspaceKey",
        "workspaceIdentity",
        "workspaceId",
        "scope",
        "visibility",
        "origin",
        "aclBindings",
        "normalizedStatement",
        // Which time of saying the same words this was (RE-D63).
        "createdAt",
        "captureContext",
    ];
    Ok(Json::Object(
        fields
            .iter()
            .filter(|(key, _)| keys.iter().any(|k| key == &(*k).into()))
            .cloned()
            .collect(),
    ))
}

/// Preserve the evidence of every current source row (RY-B4: from the verified offsets of
/// the previous call when they still apply, see `append_history_offsets.rs`).
pub(super) fn preserve(
    dir: &TrustedDirectory,
    cancel: &Cancel,
    check: &dyn Fn() -> Result<(), EngineError>,
) -> Result<(), EngineError> {
    offsets::preserve(dir, cancel, check)
}

/// [`preserve`] over the complete files, as before RY-B4.
fn preserve_full(
    dir: &TrustedDirectory,
    cancel: &Cancel,
    check: &dyn Fn() -> Result<(), EngineError>,
) -> Result<(), EngineError> {
    let history = fold_full(dir, cancel)?;
    write(dir, history, cancel, check)
}

/// The history [`preserve_full`] writes.
fn fold_full(dir: &TrustedDirectory, cancel: &Cancel) -> Result<Vec<Vec<Json>>, EngineError> {
    let mut history = read(dir, cancel)?;
    for (index, rows) in history.iter_mut().enumerate() {
        let source = journal_io::shared_rows(dir, journal_io::FILES[index], cancel)?;
        preserve_records(rows, source.iter(), cancel)?;
    }
    Ok(history)
}

/// Preserve only the exact records scheduled for removal. Foreign, retained
/// records cannot insert or change a native dedupe receipt.
pub(super) fn preserve_removed<'a>(
    dir: &TrustedDirectory,
    index: usize,
    removed: impl Iterator<Item = &'a Json>,
    cancel: &Cancel,
    check: &dyn Fn() -> Result<(), EngineError>,
) -> Result<(), EngineError> {
    let mut history = read(dir, cancel)?;
    let bucket = history.get_mut(index).ok_or(StoreError::InvalidInput)?;
    preserve_records(bucket, removed, cancel)?;
    write(dir, history, cancel, check)
}

fn preserve_records<'a>(
    rows: &mut Vec<Json>,
    source: impl Iterator<Item = &'a Json>,
    cancel: &Cancel,
) -> Result<(), EngineError> {
    let mut positions = HashMap::new();
    for (i, row) in rows.iter().enumerate() {
        positions.insert(journal_io::id(row)?, i);
    }
    for row in source {
        cancel.check()?;
        let id = journal_io::id(row)?;
        let projected = evidence(row)?;
        if let Some(position) = positions.get(&id) {
            // Keep original ownership and content evidence. A revision is not a new append.
            let old = &rows[*position];
            for key in ["ownerUserId", "agentId", "workspaceKey"] {
                if field(old, key) != field(&projected, key) {
                    return Err(StoreError::InvalidInput.into());
                }
            }
        } else {
            if rows.len() == journal_io::MAX_ROWS {
                return Err(StoreError::Unavailable.into());
            }
            positions.insert(id, rows.len());
            rows.push(projected);
        }
    }
    Ok(())
}

fn write(
    dir: &TrustedDirectory,
    history: Vec<Vec<Json>>,
    cancel: &Cancel,
    check: &dyn Fn() -> Result<(), EngineError>,
) -> Result<(), EngineError> {
    cancel.check()?;
    let value = document(history);
    if write_json(&value).len() + 1 > journal_io::MAX_BYTES {
        return Err(StoreError::Unavailable.into());
    }
    check()?;
    dir.assert_unchanged()?;
    StateFile::store(&dir.path().join(NAME), &value)?;
    check()?;
    Ok(())
}

/// [`write`] of a history already serialized by [`document`], `write_json` and a newline.
fn write_serialized(
    dir: &TrustedDirectory,
    text: &[u8],
    cancel: &Cancel,
    check: &dyn Fn() -> Result<(), EngineError>,
) -> Result<(), EngineError> {
    cancel.check()?;
    if text.len() > journal_io::MAX_BYTES {
        return Err(StoreError::Unavailable.into());
    }
    check()?;
    dir.assert_unchanged()?;
    crate::store::state_file::store_serialized(&dir.path().join(NAME), text)?;
    check()?;
    Ok(())
}

fn document(history: Vec<Vec<Json>>) -> Json {
    object(vec![
        ("version", text("1")),
        (
            "records",
            Json::Array(history.into_iter().map(Json::Array).collect()),
        ),
    ])
}
