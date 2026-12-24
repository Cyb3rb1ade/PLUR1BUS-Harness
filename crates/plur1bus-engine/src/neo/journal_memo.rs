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
use super::memo_lru::{Lru, JOURNAL_HELD, PARSED_PER_BYTE};
use crate::{
    context::RequestContext,
    contract::{Cancel, EngineError, StoreError},
    text::{js::JsString, json::TolerantJsonValue as Json},
};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, OnceLock, PoisonError,
    },
};

/// The largest committed source a memo entry holds. A larger file is parsed in full every
/// time and gets no mark, so its projections take the full path too.
pub(super) const HELD_BYTES: usize = 32 * 1024 * 1024;

/// A row's ID and whether [`journal_io::owned`] holds for it under one context.
pub(super) type Owned = (JsString, bool);
/// Parsed rows shared with the memo.
pub(super) type Rows = Arc<Vec<Json>>;
/// Ownership facts aligned with [`Rows`].
pub(super) type Facts = Arc<Vec<Owned>>;

struct Entry {
    /// Nonzero while the entry has only grown by appends since it was parsed in full.
    generation: u64,
    prefix: Vec<u8>,
    rows: Arc<Vec<Json>>,
    /// Facts for `rows[..facts.len()]` under the context they were computed for.
    owned: Option<(RequestContext, Arc<Vec<Owned>>)>,
}
impl Entry {
    /// A cautious estimate of the heap this entry holds (review W2).
    fn weight(&self) -> usize {
        let facts = self.owned.as_ref().map_or(0, |(_, facts)| facts.len() * 64);
        self.prefix.len() * (1 + PARSED_PER_BYTE) + facts
    }
}

fn memo() -> &'static Mutex<Lru<Entry>> {
    static MEMO: OnceLock<Mutex<Lru<Entry>>> = OnceLock::new();
    MEMO.get_or_init(|| Mutex::new(Lru::shared(JOURNAL_HELD)))
}
static GENERATION: AtomicU64 = AtomicU64::new(1);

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

/// A verified offset into one source: how many committed bytes and rows some derived state
/// covered, in which generation of the memo entry. It applies while that entry, still of
/// the same generation, verifies the bytes read now: an entry grows only by appends whose
/// prefix it has compared, so its prefix then still starts with the marked bytes. A file
/// too large to hold, or an entry evicted or rebuilt since, gives no start (review W1/H2:
/// a mark holds no copy of the bytes).
#[derive(Clone)]
pub(super) struct Mark {
    generation: u64,
    length: usize,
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
    with_entry(slot, bytes, cancel, |entry| {
        // `with_entry` verified that the committed bytes start with `entry.prefix`.
        let start = mark
            .filter(|m| {
                m.generation != 0
                    && m.generation == entry.generation
                    && m.length <= entry.prefix.len()
                    && m.rows <= entry.rows.len()
            })
            .map(|m| m.rows);
        Ok((
            entry.rows.clone(),
            start,
            Mark {
                generation: entry.generation,
                length: entry.prefix.len(),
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
        // Too large to hold: parsed in full, no copy, and generation 0 gives no mark.
        forget(slot);
        let mut entry = Entry {
            generation: 0,
            prefix: Vec::new(),
            rows: Arc::new(parse_rows(committed, cancel)?),
            owned: None,
        };
        return use_entry(&mut entry);
    }
    // Take the entry out while parsing, so the lock never covers a parse. A concurrent
    // reader of the same slot parses in full meanwhile.
    let taken = memo()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take(slot);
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
                entry.prefix.extend_from_slice(&committed[start..]);
            }
            entry
        }
        _ => Entry {
            generation: GENERATION.fetch_add(1, Ordering::Relaxed),
            prefix: committed.to_vec(),
            rows: Arc::new(parse_rows(committed, cancel)?),
            owned: None,
        },
    };
    #[cfg(debug_assertions)]
    assert!(
        journal_io::parse_lines(committed, &Cancel::never()).is_ok_and(|full| *entry.rows == full),
        "RY-B4: memoized rows differ from a full parse"
    );
    let result = use_entry(&mut entry);
    let weight = entry.weight();
    memo()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .put(slot.to_path_buf(), entry, weight);
    result
}

fn forget(slot: &Path) {
    memo()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take(slot);
}

/// The estimated heap the journal memo holds now (tests).
#[cfg(test)]
pub(super) fn held() -> usize {
    memo().lock().unwrap_or_else(PoisonError::into_inner).held()
}

/// Forget the memos below `dir`, as a restarted process has none (tests).
#[cfg(test)]
pub(super) fn forget_under(dir: &Path) {
    memo()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .forget_under(dir);
}

#[cfg(test)]
#[path = "journal_memo_tests.rs"]
mod tests;
