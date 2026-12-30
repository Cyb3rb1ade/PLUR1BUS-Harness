//! Emergency append bound, separate from value-based scheduled retention.
use super::{append_cap_io as io, journal_io};
use crate::{
    contract::{Cancel, EngineError, StoreError},
    store::directory::{regular_file_identity, TrustedDirectory},
    text::json::parse_json,
};
use flate2::{write::GzEncoder, Compression};
use sha2::{Digest, Sha256};
use std::io::Write;

pub(super) const FILES: [&str; 11] = [
    "turn-journal.jsonl",
    "memory-candidates.jsonl",
    "reaction-ledger.jsonl",
    "behavior-cards.jsonl",
    "embedding-queue.jsonl",
    "dream-diary.jsonl",
    "episodes.jsonl",
    "memory-graph.jsonl",
    "pattern-analysis.jsonl",
    "retrieval-ledger.jsonl",
    "reconsolidation-events.jsonl",
];

/// [`archive`] of the oldest rows, down to `max_records`.
#[cfg(test)]
pub(super) fn compact(
    dir: &TrustedDirectory,
    name: &str,
    source: &super::append_source::SourceProof,
    max_records: usize,
    cancel: &Cancel,
    check: &dyn Fn() -> Result<(), EngineError>,
) -> Result<usize, EngineError> {
    if !(500..=journal_io::MAX_ROWS).contains(&max_records) {
        return Err(StoreError::InvalidInput.into());
    }
    let oldest = |row: usize, rows: usize| row < rows.saturating_sub(max_records);
    archive(dir, name, source, &oldest, cancel, check)
}

/// Archive the rows for which `goes` says so, given their position and the number of rows, and leave
/// the others as they are and in their order. Returns how many went.
/// Caller holds the workspace writer leases, authorizes every row that goes and has settled
/// receipts referring to it. This helper provides durable bytes, never caller authority.
/// Immutable content-addressed gzip members make a retry after archive publication idempotent.
/// Monthly value-based archives belong to the separate RY-A maintenance protocol.
pub(super) fn archive(
    dir: &TrustedDirectory,
    name: &str,
    source: &super::append_source::SourceProof,
    goes: &dyn Fn(usize, usize) -> bool,
    cancel: &Cancel,
    check: &dyn Fn() -> Result<(), EngineError>,
) -> Result<usize, EngineError> {
    check()?;
    if !FILES.contains(&name) {
        return Err(StoreError::InvalidInput.into());
    }
    let before = journal_io::bytes(dir, name, cancel)?.ok_or(StoreError::UntrustedPath)?;
    source.verify(dir, name, &before)?;
    let identity = source.identity;
    let modified = source
        .modified
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| StoreError::Corrupt)?;
    let ends = row_ends(&before, cancel)?;
    let (mut gone, mut left) = (Vec::new(), Vec::new());
    let (mut removed, mut start, mut prefix) = (0, 0, true);
    for (row, end) in ends.iter().enumerate() {
        if goes(row, ends.len()) {
            // Whether what goes is the beginning of the file, as for a single person.
            prefix &= left.is_empty();
            gone.extend_from_slice(&before[start..*end]);
            removed += 1;
        } else {
            left.extend_from_slice(&before[start..*end]);
        }
        start = *end;
    }
    left.extend_from_slice(&before[start..]);
    if removed == 0 {
        return Ok(0);
    }
    let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
    for chunk in gone.chunks(65536) {
        cancel.check()?;
        gzip.write_all(chunk).map_err(StoreError::from)?;
    }
    let compressed = gzip.finish().map_err(StoreError::from)?;
    // Compression can expand small/incompressible data. Keep the existing acquisition bound.
    if compressed.len() > journal_io::MAX_BYTES {
        return Err(StoreError::Unavailable.into());
    }
    check()?;
    source.verify(
        dir,
        name,
        &journal_io::bytes(dir, name, cancel)?.ok_or(StoreError::UntrustedPath)?,
    )?;
    let archive = dir.create_child("archives")?;
    archive.restrict_private()?;
    // Bind the occurrence, not just its payload: a later physical live generation may
    // legitimately evict identical bytes. A retry retains this inode/revision and key.
    let mut occurrence = Sha256::new();
    occurrence.update(identity.0.to_le_bytes());
    occurrence.update(identity.1.to_le_bytes());
    occurrence.update(modified.as_secs().to_le_bytes());
    occurrence.update(modified.subsec_nanos().to_le_bytes());
    occurrence.update((gone.len() as u64).to_le_bytes());
    occurrence.update(&before);
    if !prefix {
        // Two persons can take rows of the same length out of the same file.
        occurrence.update(&gone);
    }
    let archive_name = format!("{name}.cap-{:x}.gz", occurrence.finalize());
    let archive_identity =
        io::publish_archive(&archive, &archive_name, &compressed, cancel, check)?;
    // There is no destructive operation until the complete archive is synced.
    let guard = || {
        check()?;
        archive.assert_unchanged()?;
        if regular_file_identity(&archive.open_file(&archive_name)?)? != archive_identity
            || journal_io::bytes(&archive, &archive_name, cancel)?.as_deref()
                != Some(compressed.as_slice())
        {
            return Err(StoreError::UntrustedPath.into());
        }
        Ok(())
    };
    io::replace_live(dir, name, identity, &before, &left, cancel, &guard)?;
    Ok(removed)
}

/// Where each row ends. Blank lines belong to the row after them.
fn row_ends(bytes: &[u8], cancel: &Cancel) -> Result<Vec<usize>, EngineError> {
    if !bytes.is_empty() && !bytes.ends_with(b"\n") {
        return Err(StoreError::Corrupt.into());
    }
    let mut ends = Vec::new();
    let mut end = 0;
    for line in bytes.split_inclusive(|b| *b == b'\n') {
        cancel.check()?;
        end += line.len();
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let row = parse_json(std::str::from_utf8(line).map_err(|_| StoreError::Corrupt)?)
            .map_err(|_| StoreError::Corrupt)?;
        super::derived_fields::validate_object(&row)?;
        ends.push(end);
        if ends.len() > journal_io::MAX_ROWS {
            return Err(StoreError::Unavailable.into());
        }
    }
    Ok(ends)
}

#[cfg(test)]
#[path = "../../tests/support/neo_append_cap.rs"]
mod tests;
