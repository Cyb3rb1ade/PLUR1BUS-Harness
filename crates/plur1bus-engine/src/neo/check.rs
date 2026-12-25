//! The state of Neo for `1staid check`: whether the roots still have their IDs, and what became of
//! decisions that were cut off. Files only; it may run beside an engine, and it names no path.
use super::{
    merged::optional, merged_order::field, revision_io, root_adoption::NeoFiles, sources::name,
};
use crate::{
    contract::{Cancel, StoreError},
    store::{directory::TrustedDirectory, root_id},
};
use serde_json::{json, Value};
use std::path::Path;

/// How long a decision that was given up is told.
const TOLD_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// The state of the Neo root at `neo` and of the open captures below the store base.
///
/// # Errors
///
/// A directory cannot be listed.
pub fn check(base: &Path, neo: &Path, now_ms: i64) -> Result<Value, StoreError> {
    let captures = optional(TrustedDirectory::open(base))?
        .and_then(|base| crate::capture::admission_fault(&base));
    let Some(root) = optional(TrustedDirectory::open(neo))? else {
        return Ok(json!({"root":null,"captures":captures,"cutOff":0,"givenUp":0}));
    };
    let (mut cut_off, mut given_up) = (0u64, 0u64);
    if let Some(parent) = optional(root.open_child("workspaces"))? {
        for entry in std::fs::read_dir(parent.path())? {
            let Ok(name_of) = entry?.file_name().into_string() else {
                continue;
            };
            let Ok(directory) = parent.open_child(&name_of) else {
                continue;
            };
            let cancel = Cancel::never();
            cut_off += u64::from(matches!(
                revision_io::unfinished(&directory, &cancel),
                Ok(Some(_))
            ));
            let notes = revision_io::withdrawn(&directory, &cancel).unwrap_or_default();
            let recent = notes.iter().filter(|note| {
                field(note, "timestamp").is_some()
                    && chrono::DateTime::parse_from_rfc3339(&name(note, "timestamp"))
                        .is_ok_and(|at| now_ms.saturating_sub(at.timestamp_millis()) <= TOLD_MS)
            });
            given_up += recent.count() as u64;
        }
    }
    let root = root_id::fault(&root, &NeoFiles);
    Ok(json!({"root":root,"captures":captures,"cutOff":cut_off,"givenUp":given_up}))
}
