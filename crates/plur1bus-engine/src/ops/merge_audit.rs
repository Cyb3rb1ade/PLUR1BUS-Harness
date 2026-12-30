//! The line of an accepted merge in the audit of destructive operations (Ü60): who, where, which cards and
//! how it ended. No text of a card and no word of a model is in it.
use super::conflict_file as io;
use crate::{
    contract::{Cancel, EngineError, MemoryRow, StoreError},
    store::directory::TrustedDirectory,
};
use serde_json::Value;

const LOG: &str = "destructive-ops.jsonl";

/// Who is named for a card: the person it belongs to, or its agent where no person is proved.
pub(super) fn actor(row: &MemoryRow, agent: &str) -> String {
    match row.owner_user_id.as_str() {
        "" => format!("principal:{agent}"),
        owner => owner.to_owned(),
    }
}

/// Look at the audit before anything is changed. Once `written`, the line is there exactly once; before,
/// there is room for it. `ours` tells whether a line with the key of `event` is the one of this merge.
pub(super) fn check(
    dir: &TrustedDirectory,
    event: &Value,
    ours: &dyn Fn(&Value) -> bool,
    written: bool,
    cancel: &Cancel,
) -> Result<(), EngineError> {
    let key = &event["idempotencyKey"];
    let bytes = io::read(dir, LOG, io::MAX_BYTES, cancel)?.unwrap_or_default();
    let rows = io::records(&bytes)?;
    let mut matches = 0;
    for (line, _) in &rows {
        if &line["idempotencyKey"] == key {
            if !ours(line) {
                return Err(StoreError::Corrupt.into());
            }
            matches += 1;
        }
    }
    if matches > 1 || (written && matches != 1) {
        return Err(StoreError::Corrupt.into());
    }
    let line = serde_json::to_vec(event).map_err(|_| StoreError::Corrupt)?;
    let bytes = bytes.len() + line.len() + 1;
    if matches == 0 && (rows.len() >= io::MAX_ROWS || bytes > io::MAX_BYTES) {
        return Err(StoreError::Unavailable.into());
    }
    Ok(())
}

/// Write the line, once.
pub(super) fn publish(
    dir: &TrustedDirectory,
    event: &Value,
    ours: &dyn Fn(&Value) -> bool,
    cancel: &Cancel,
    check: &dyn Fn() -> Result<(), EngineError>,
) -> Result<(), EngineError> {
    let key = &event["idempotencyKey"];
    let old = io::read(dir, LOG, io::MAX_BYTES, cancel)?;
    let rows = io::records(old.as_deref().unwrap_or_default())?;
    let matching = rows
        .iter()
        .filter(|(line, _)| &line["idempotencyKey"] == key)
        .collect::<Vec<_>>();
    if !matching.is_empty() {
        if matching.len() != 1 || !ours(&matching[0].0) {
            return Err(StoreError::Corrupt.into());
        }
        return Ok(());
    }
    let mut bytes = old.clone().unwrap_or_default();
    bytes.extend(serde_json::to_vec(event).map_err(|_| StoreError::Corrupt)?);
    bytes.push(b'\n');
    if rows.len() >= io::MAX_ROWS || bytes.len() > io::MAX_BYTES {
        return Err(StoreError::Unavailable.into());
    }
    io::replace(dir, LOG, old.as_deref(), &bytes, cancel, check)
}
