//! RY-B4: `candidate-index.jsonl` advanced from a verified offset of the candidate journal.
//!
//! The index is the latest revision of every candidate, by time and then file order,
//! taken over the old index followed by the candidate journal, and projected without
//! vectors. That is a fold: a later row of the same ID wins when its time is not older.
//! The projection keeps every field the time is read from, and projecting a projected row
//! returns it unchanged. Folding the journal rows after an offset onto the fold of the rows
//! before it therefore equals folding the whole journal onto the index the fold started
//! from, and equals folding it again onto the index it produced. The memo is used only
//! while `candidate-index.jsonl` is exactly one of those two files and the journal still
//! starts with the bytes already folded. Anything else, including any error on the way,
//! rebuilds the index from the complete files as before.
use super::memo_lru::{Lru, PROJECTION_HELD};
use super::{
    candidate_index,
    journal_io::{self, MAX_BYTES},
    journal_memo::{self, Mark},
    merged_order,
};
use crate::{
    contract::{Cancel, EngineError, StoreError},
    store::directory::TrustedDirectory,
    text::{
        js::JsString,
        json::{write_json, TolerantJsonValue as Json},
    },
};
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

pub(super) const INDEX: &str = "candidate-index.jsonl";
const JOURNAL: &str = "memory-candidates.jsonl";

#[derive(Clone)]
enum Line {
    /// The projected line of an entry whose winning row has not changed.
    Ready(Option<String>),
    /// A newer winning row, projected when the index is written out.
    Pending(Json),
}
#[derive(Clone, Default)]
struct Fold {
    entries: Vec<(f64, Line)>,
    positions: HashMap<JsString, usize>,
}
struct Memo {
    input: Option<Vec<u8>>,
    output: Vec<u8>,
    mark: Mark,
    fold: Fold,
}

fn memos() -> &'static Mutex<Lru<Memo>> {
    static MEMOS: OnceLock<Mutex<Lru<Memo>>> = OnceLock::new();
    MEMOS.get_or_init(|| Mutex::new(Lru::shared(PROJECTION_HELD)))
}
/// Store a fold; its lines are about the size of the index, held twice (lines, output).
fn keep(dir: &TrustedDirectory, memo: Memo) {
    let weight = memo.input.as_ref().map_or(0, Vec::len) + memo.output.len() * 3;
    memos().lock().unwrap_or_else(PoisonError::into_inner).put(
        dir.path().to_path_buf(),
        memo,
        weight,
    );
}

/// The index for the current files plus `extra` candidate revisions that are not written
/// yet. Only a result without `extra` is remembered.
pub(super) fn rebuild(
    dir: &TrustedDirectory,
    extra: &[Json],
    cancel: &Cancel,
) -> Result<String, EngineError> {
    match advance(dir, extra, cancel) {
        Ok(index) => {
            #[cfg(debug_assertions)]
            assert!(
                rebuild_full(dir, extra, &Cancel::never()).is_ok_and(|full| full == index),
                "RY-B4: the advanced candidate index differs from a full rebuild"
            );
            Ok(index)
        }
        Err(_) => rebuild_full(dir, extra, cancel),
    }
}

/// The index computed from the complete files, as before RY-B4.
pub(super) fn rebuild_full(
    dir: &TrustedDirectory,
    extra: &[Json],
    cancel: &Cancel,
) -> Result<String, EngineError> {
    // RS1b (R-CAP-3): an index that may reflect lost source rows is not a starting point.
    let mut candidates = if super::derived_seal::base_trusted(dir, cancel)? {
        journal_io::rows(dir, INDEX, cancel)?
    } else {
        Vec::new()
    };
    candidates.extend(
        journal_io::shared_rows(dir, JOURNAL, cancel)?
            .iter()
            .cloned(),
    );
    candidates.extend(extra.iter().cloned());
    let mut index = String::new();
    for candidate in journal_io::latest(candidates)? {
        if let Some(row) = candidate_index::project(&candidate)? {
            index.push_str(&write_json(&row));
            index.push('\n');
            if index.len() > MAX_BYTES {
                return Err(StoreError::Corrupt.into());
            }
        }
    }
    Ok(index)
}

fn advance(dir: &TrustedDirectory, extra: &[Json], cancel: &Cancel) -> Result<String, EngineError> {
    if super::memo_lru::injected("candidate-index") {
        return Err(StoreError::Unavailable.into());
    }
    let taken = memos()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take(dir.path());
    let document = journal_io::bytes(dir, INDEX, cancel)?;
    let journal = journal_io::bytes(dir, JOURNAL, cancel)?.unwrap_or_default();
    let applies = taken.as_ref().is_some_and(|memo| {
        document.as_deref() == Some(memo.output.as_slice()) || document == memo.input
    });
    let mark = taken.as_ref().filter(|_| applies).map(|memo| &memo.mark);
    let (rows, start, next) =
        journal_memo::since(&dir.path().join(JOURNAL), &journal, mark, cancel)?;
    let (mut fold, start) = match (taken, start) {
        (Some(memo), Some(start)) if applies => (memo.fold, start),
        _ => {
            let mut fold = Fold::default();
            let trusted = super::derived_seal::base_trusted(dir, cancel)?;
            let index = match document.as_ref().filter(|_| trusted) {
                Some(bytes) => journal_io::parse_rows_of(dir, INDEX, bytes, cancel)?,
                None => Default::default(),
            };
            fold.add(index.iter(), cancel)?;
            (fold, 0)
        }
    };
    fold.add(rows[start..].iter(), cancel)?;
    if extra.is_empty() {
        let index = fold.write()?;
        if fold.complete() {
            keep(
                dir,
                Memo {
                    input: document,
                    output: index.clone().into_bytes(),
                    mark: next,
                    fold,
                },
            );
        }
        return Ok(index);
    }
    let mut pending = fold.clone();
    pending.add(extra.iter(), cancel)?;
    let index = pending.write()?;
    // The fold without the extra revisions is still valid for the files as they are.
    let written = fold.write()?;
    if fold.complete() {
        keep(
            dir,
            Memo {
                input: document,
                output: written.into_bytes(),
                mark: next,
                fold,
            },
        );
    }
    Ok(index)
}

impl Fold {
    fn add<'a>(
        &mut self,
        rows: impl Iterator<Item = &'a Json>,
        cancel: &Cancel,
    ) -> Result<(), EngineError> {
        for row in rows {
            cancel.check()?;
            journal_memo::folded(1);
            let key = journal_io::id(row)?;
            let time = merged_order::time(row, true);
            if let Some(&index) = self.positions.get(&key) {
                if time >= self.entries[index].0 {
                    self.entries[index] = (time, Line::Pending(row.clone()));
                }
            } else {
                self.positions.insert(key, self.entries.len());
                self.entries.push((time, Line::Pending(row.clone())));
            }
        }
        Ok(())
    }
    /// Project the changed entries in order, then join every line, as the full rebuild does.
    fn write(&mut self) -> Result<String, EngineError> {
        let mut index = String::new();
        for (_, line) in &mut self.entries {
            if let Line::Pending(row) = line {
                let projected = candidate_index::project(row)?.map(|row| write_json(&row));
                *line = Line::Ready(projected);
            }
            if let Line::Ready(Some(text)) = line {
                index.push_str(text);
                index.push('\n');
                if index.len() > MAX_BYTES {
                    return Err(StoreError::Corrupt.into());
                }
            }
        }
        Ok(index)
    }
    /// Every winning row has an indexed line. A row the projection leaves out would sit at
    /// another position when the index is read back, so such a fold is not remembered.
    fn complete(&self) -> bool {
        self.entries
            .iter()
            .all(|(_, line)| matches!(line, Line::Ready(Some(_))))
    }
}

/// Forget the memos below `dir`, as a restarted process has none (tests).
#[cfg(test)]
pub(super) fn forget_under(dir: &std::path::Path) {
    memos()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .forget_under(dir);
}
