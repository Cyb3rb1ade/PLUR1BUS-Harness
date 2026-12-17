//! RS1b (R-CAP-2, R-CAP-3): derived files never run ahead of their sources unnoticed.
//!
//! `record-index.json` and `candidate-index.jsonl` are folds over the source journals and
//! are replaced without a full sync. Before they are replaced, this seal records, for each
//! source journal, the committed length the new versions reflect and a digest of the last
//! line at that length. The writes are ordered, so a derived file on disk implies its seal.
//! On the first projection in a process the seal is checked against the sources. If a
//! source no longer holds its sealed last line (lost bytes after a power loss on a device
//! that did not keep the order, or an edit that removed it), the derived files may reflect
//! rows the source no longer has: they are then rebuilt from the sources alone. That can
//! drop entries the index kept for rows capped long ago (R-CAP-2 allows a derived file to
//! lack them), but it never keeps an entry for a row the source does not hold.
use super::{
    derived_fields::{object, text},
    journal_io::{self, FILES},
    journal_memo,
    merged_order::field,
};
use crate::{
    contract::{Cancel, EngineError},
    store::{directory::TrustedDirectory, state_file::StateFile},
    text::json::{parse_json, TolerantJsonValue as Json},
};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Mutex, OnceLock, PoisonError},
};

pub(super) const NAME: &str = "native-derived-seal.json";
const WORKSPACES: usize = 64;

/// Per process and workspace: whether the derived files may be the starting point.
fn checked() -> &'static Mutex<HashMap<PathBuf, bool>> {
    static CHECKED: OnceLock<Mutex<HashMap<PathBuf, bool>>> = OnceLock::new();
    CHECKED.get_or_init(Mutex::default)
}
fn remember(dir: &TrustedDirectory, trusted: bool) {
    let mut checked = checked().lock().unwrap_or_else(PoisonError::into_inner);
    if checked.len() >= WORKSPACES {
        checked.clear();
    }
    checked.insert(dir.path().to_path_buf(), trusted);
}

fn last_line(committed: &[u8]) -> &[u8] {
    let body = &committed[..committed.len().saturating_sub(1)];
    let start = body.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
    &committed[start..]
}
fn digest(line: &[u8]) -> String {
    format!("{:x}", Sha256::digest(line))
}

/// Seal the current source bytes. Call under the writer lease, after the sources and
/// before the derived files that reflect them are written.
pub(super) fn write(dir: &TrustedDirectory, cancel: &Cancel) -> Result<(), EngineError> {
    let mut sources = Vec::new();
    for name in FILES {
        let bytes = journal_io::bytes(dir, name, cancel)?.unwrap_or_default();
        let committed = journal_memo::committed(&bytes);
        let tail = last_line(committed);
        sources.push(object(vec![
            ("name", text(name)),
            ("length", Json::Number(committed.len().to_string())),
            ("tailLength", Json::Number(tail.len().to_string())),
            ("tail", text(&digest(tail))),
        ]));
    }
    let seal = object(vec![
        ("version", Json::Number("1".into())),
        ("sources", Json::Array(sources)),
    ]);
    dir.assert_unchanged()?;
    StateFile::store(&dir.path().join(NAME), &seal)?;
    remember(dir, true);
    Ok(())
}

/// Whether the derived files on disk may be folded forward. Checked once per process and
/// workspace; a seal written by this process makes them trusted again.
pub(super) fn base_trusted(dir: &TrustedDirectory, cancel: &Cancel) -> Result<bool, EngineError> {
    if let Some(trusted) = checked()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(dir.path())
    {
        return Ok(*trusted);
    }
    let trusted = verify(dir, cancel)?;
    if !trusted {
        log::warn!("neo: a derived index reflected source rows that are gone; rebuilding it");
    }
    remember(dir, trusted);
    Ok(trusted)
}

fn verify(dir: &TrustedDirectory, cancel: &Cancel) -> Result<bool, EngineError> {
    let Some(bytes) = journal_io::bytes(dir, NAME, cancel)? else {
        return Ok(true);
    };
    let Ok(seal) = std::str::from_utf8(&bytes)
        .map_err(|_| ())
        .and_then(|text| parse_json(text).map_err(|_| ()))
    else {
        return Ok(false);
    };
    let Some(Json::Array(sources)) = field(&seal, "sources") else {
        return Ok(false);
    };
    for source in sources {
        let number = |key: &str| match field(source, key) {
            Some(Json::Number(n)) => n.parse::<usize>().ok(),
            _ => None,
        };
        let (Some(Json::String(name)), Some(length), Some(tail_length), Some(Json::String(tail))) = (
            field(source, "name"),
            number("length"),
            number("tailLength"),
            field(source, "tail"),
        ) else {
            return Ok(false);
        };
        let name = name.to_utf8_lossy();
        if !FILES.contains(&name.as_str()) {
            return Ok(false);
        }
        if length == 0 {
            continue;
        }
        let tail = tail.to_utf8_lossy();
        let bytes = journal_io::bytes(dir, &name, cancel)?.unwrap_or_default();
        let committed = journal_memo::committed(&bytes);
        // The sealed last line where it was, or anywhere (a cap removes rows before it).
        let in_place = length <= committed.len()
            && tail_length <= length
            && digest(&committed[length - tail_length..length]) == tail;
        if !in_place
            && !committed
                .split_inclusive(|b| *b == b'\n')
                .any(|line| line.len() == tail_length && digest(line) == tail)
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Forget this process's verdicts, as a restart does (tests).
#[cfg(test)]
pub(super) fn forget(dir: &std::path::Path) {
    checked()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(dir);
}
