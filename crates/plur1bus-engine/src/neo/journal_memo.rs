//! RY-B4: parsed journal lines reused from a verified byte offset.
//!
//! Parsing a JSONL source is a pure function of its committed bytes, the complete
//! LF-terminated lines. The memo keeps the exact committed prefix that produced its rows.
//! It reuses those rows only when the bytes read now start with that whole prefix, and
//! parses just the complete lines after it. A torn last line is never part of a prefix.
//! A shorter, replaced or rewritten file fails the byte comparison and is parsed in full,
//! as before. Reads still go through [`super::journal_io::bytes`] with its identity and
//! size checks; the memo only saves the parse and the per-row ownership facts derived
//! from it. Nothing here is persisted: after a crash the first read parses in full.
use super::journal_io::{self, parse_rows, MAX_ROWS};
use crate::{
    context::RequestContext,
    contract::{Cancel, EngineError, StoreError},
    text::{js::JsString, json::TolerantJsonValue as Json},
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, PoisonError},
};

/// Committed source bytes held across all slots. A larger file is parsed in full every time.
pub(super) const HELD_BYTES: usize = 32 * 1024 * 1024;
const SLOTS: usize = 64;

/// A row's ID and whether [`journal_io::owned`] holds for it under one context.
pub(super) type Owned = (JsString, bool);
/// Parsed rows shared with the memo.
pub(super) type Rows = Arc<Vec<Json>>;
/// Ownership facts aligned with [`Rows`].
pub(super) type Facts = Arc<Vec<Owned>>;

struct Entry {
    prefix: Arc<Vec<u8>>,
    rows: Arc<Vec<Json>>,
    /// Facts for `rows[..facts.len()]` under the context they were computed for.
    owned: Option<(RequestContext, Arc<Vec<Owned>>)>,
    used: u64,
}

#[derive(Default)]
struct Memo {
    entries: HashMap<PathBuf, Entry>,
    clock: u64,
}

fn memo() -> &'static Mutex<Memo> {
    static MEMO: OnceLock<Mutex<Memo>> = OnceLock::new();
    MEMO.get_or_init(Mutex::default)
}

#[cfg(test)]
thread_local! {
    /// Source rows folded into the derived projections on this thread (RY-B4 tests).
    pub(super) static FOLDED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
/// Count `rows` source rows folded into a projection, for the RY-B4 tests.
pub(super) fn folded(rows: usize) {
    #[cfg(test)]
    FOLDED.with(|folded| folded.set(folded.get() + rows));
    #[cfg(not(test))]
    let _ = rows;
}

/// The committed part of `bytes`: everything up to and including the last LF.
pub(super) fn committed(bytes: &[u8]) -> &[u8] {
    &bytes[..bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1)]
}

/// A verified offset into one source: the committed bytes some derived state covered and
/// the number of rows they hold. It applies while the source still starts with them.
#[derive(Clone)]
pub(super) struct Mark {
    prefix: Arc<Vec<u8>>,
    rows: usize,
}

/// The rows [`parse_rows`] returns for `bytes`, read at `slot` (the file's path). The slot
/// only selects a candidate prefix; the byte comparison decides whether it applies.
pub(super) fn rows(
    slot: &Path,
    bytes: &[u8],
    cancel: &Cancel,
) -> Result<Arc<Vec<Json>>, EngineError> {
    with_entry(slot, bytes, cancel, |entry| Ok(entry.rows.clone()))
}

/// The rows of `bytes` and the number of them already covered by `mark`, or `None` when
/// there is no mark or the committed bytes no longer start with the marked prefix (the
/// file was truncated, rewritten or replaced). The returned mark covers all rows.
pub(super) fn since(
    slot: &Path,
    bytes: &[u8],
    mark: Option<&Mark>,
    cancel: &Cancel,
) -> Result<(Rows, Option<usize>, Mark), EngineError> {
    let committed = committed(bytes);
    let start = mark
        .filter(|m| {
            m.prefix.len() <= committed.len() && committed[..m.prefix.len()] == m.prefix[..]
        })
        .map(|m| m.rows);
    with_entry(slot, bytes, cancel, |entry| {
        Ok((
            entry.rows.clone(),
            start,
            Mark {
                prefix: entry.prefix.clone(),
                rows: entry.rows.len(),
            },
        ))
    })
}

/// The rows of `bytes` with each row's ID and [`journal_io::owned`] under `ctx`, in file
/// order. The first row without a usable ID fails with [`StoreError::Corrupt`].
pub(super) fn owned(
    slot: &Path,
    bytes: &[u8],
    ctx: &RequestContext,
    cancel: &Cancel,
) -> Result<(Rows, Facts), EngineError> {
    with_entry(slot, bytes, cancel, |entry| {
        let mut facts = match entry.owned.take() {
            Some((context, facts)) if &context == ctx && facts.len() <= entry.rows.len() => facts,
            _ => Arc::new(Vec::new()),
        };
        if facts.len() < entry.rows.len() {
            let more = facts_of(&entry.rows[facts.len()..], ctx, cancel)?;
            Arc::make_mut(&mut facts).extend(more);
        }
        #[cfg(debug_assertions)]
        assert!(
            facts_of(&entry.rows, ctx, &Cancel::never()).is_ok_and(|full| *facts == full),
            "RY-B4: memoized ownership facts differ from a full pass"
        );
        entry.owned = Some((ctx.clone(), facts.clone()));
        Ok((entry.rows.clone(), facts))
    })
}

/// The ownership facts of `rows`, computed in full.
pub(super) fn facts_of(
    rows: &[Json],
    ctx: &RequestContext,
    cancel: &Cancel,
) -> Result<Vec<Owned>, EngineError> {
    rows.iter()
        .map(|row| {
            cancel.check()?;
            let owned = journal_io::owned(row, ctx);
            Ok((journal_io::id(row)?, owned))
        })
        .collect()
}

fn with_entry<T>(
    slot: &Path,
    bytes: &[u8],
    cancel: &Cancel,
    use_entry: impl FnOnce(&mut Entry) -> Result<T, EngineError>,
) -> Result<T, EngineError> {
    let committed = committed(bytes);
    if committed.len() > HELD_BYTES {
        forget(slot);
        let mut entry = Entry {
            prefix: Arc::new(committed.to_vec()),
            rows: Arc::new(parse_rows(committed, cancel)?),
            owned: None,
            used: 0,
        };
        return use_entry(&mut entry);
    }
    // Take the entry out while parsing, so the lock never covers a parse. A concurrent
    // reader of the same slot parses in full meanwhile.
    let taken = memo()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entries
        .remove(slot);
    let mut entry = match taken {
        Some(mut entry)
            if entry.prefix.len() <= committed.len()
                && committed[..entry.prefix.len()] == entry.prefix[..] =>
        {
            if entry.prefix.len() < committed.len() {
                let start = entry.prefix.len();
                let tail = parse_rows(&committed[start..], cancel)?;
                // The full parse refuses more than MAX_ROWS rows; so does the sum.
                if entry.rows.len() + tail.len() > MAX_ROWS {
                    return Err(StoreError::Corrupt.into());
                }
                Arc::make_mut(&mut entry.rows).extend(tail);
                Arc::make_mut(&mut entry.prefix).extend_from_slice(&committed[start..]);
            }
            entry
        }
        _ => Entry {
            prefix: Arc::new(committed.to_vec()),
            rows: Arc::new(parse_rows(committed, cancel)?),
            owned: None,
            used: 0,
        },
    };
    #[cfg(debug_assertions)]
    assert!(
        journal_io::parse_lines(committed, &Cancel::never()).is_ok_and(|full| *entry.rows == full),
        "RY-B4: memoized rows differ from a full parse"
    );
    let result = use_entry(&mut entry);
    let mut memo = memo().lock().unwrap_or_else(PoisonError::into_inner);
    memo.clock += 1;
    entry.used = memo.clock;
    let used = entry.used;
    memo.entries.insert(slot.to_path_buf(), entry);
    // Least recently used slots go first; the one just stored stays.
    loop {
        let held: usize = memo.entries.values().map(|e| e.prefix.len()).sum();
        if held <= HELD_BYTES && memo.entries.len() <= SLOTS {
            break;
        }
        let Some(oldest) = memo
            .entries
            .iter()
            .filter(|(_, e)| e.used != used)
            .min_by_key(|(_, e)| e.used)
            .map(|(k, _)| k.clone())
        else {
            break;
        };
        memo.entries.remove(&oldest);
    }
    result
}

fn forget(slot: &Path) {
    memo()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entries
        .remove(slot);
}

/// Forget every memo, as a restarted process has none (tests).
#[cfg(test)]
pub(super) fn forget_all() {
    memo()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entries
        .clear();
}

#[cfg(test)]
#[path = "journal_memo_tests.rs"]
mod tests;
