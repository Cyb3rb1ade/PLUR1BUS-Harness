//! Bounded native dedupe evidence survives live-journal caps. It grants no read/write authority.
use super::{
    derived_fields::{object, text, validate_object},
    journal_io,
    merged_order::field,
};
use crate::{
    contract::{Cancel, EngineError, StoreError},
    store::directory::TrustedDirectory,
    text::json::{parse_json, TolerantJsonValue as Json},
};
const NAME: &str = "native-append-history.json";
/// The list of [`journal_io::FILES`] that keeps no evidence.
const QUEUE: usize = 4;

#[path = "append_history_limits.rs"]
mod limits;
#[path = "append_history_offsets.rs"]
mod offsets;
pub(in crate::neo) use offsets::read_owned;

#[cfg(test)]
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

/// Preserve the evidence of exactly the records scheduled for removal. Foreign, retained
/// records cannot insert or change a native dedupe receipt.
///
/// The evidence has an end ([`limits::shorten`]). The queue has none at all: the ID of an entry
/// is made of its target, and a capture asks for it only after the target was found to be new.
pub(super) fn preserve_removed<'a>(
    dir: &TrustedDirectory,
    index: usize,
    removed: impl Iterator<Item = &'a Json>,
    now_ms: i64,
    cancel: &Cancel,
    check: &dyn Fn() -> Result<(), EngineError>,
) -> Result<(), EngineError> {
    if index == QUEUE {
        return Ok(());
    }
    offsets::append(dir, index, removed, now_ms, cancel, check)
}

/// Write a history already serialized by [`document`], `write_json` and a newline.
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

/// What a serialized history means; the hand-written serialization is checked against it.
fn document(history: Vec<Vec<Json>>) -> Json {
    object(vec![
        ("version", text("1")),
        (
            "records",
            Json::Array(history.into_iter().map(Json::Array).collect()),
        ),
    ])
}
