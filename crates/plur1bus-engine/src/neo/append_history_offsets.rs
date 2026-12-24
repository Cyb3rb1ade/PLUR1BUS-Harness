//! RY-B4: dedupe evidence advanced from verified source offsets.
//!
//! Preserving is a fold over the sources in file order: an unseen ID appends its evidence,
//! a seen one must keep its original ownership. Folding the rows after an offset onto the
//! history of the rows before it equals folding all rows onto the file that history
//! started from, and equals folding all rows again onto the history itself, since every
//! ID of those rows is already in it with the evidence it was checked against. The memo is
//! used only while the file on disk is exactly one of those two documents and every source
//! still starts with the bytes already folded. Anything else, including any error on the
//! way, takes the full path.
use super::super::memo_lru::{Lru, PARSED_PER_BYTE, PROJECTION_HELD};
use super::{evidence, parse, preserve_full, write_serialized, NAME};
use crate::{
    context::RequestContext,
    contract::{Cancel, EngineError, StoreError},
    neo::{
        journal_io::{self, FILES, MAX_ROWS},
        journal_memo::{self, Facts, Mark},
        merged_order::field,
    },
    store::directory::TrustedDirectory,
    text::{
        js::JsString,
        json::{write_json, TolerantJsonValue as Json},
    },
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock, PoisonError},
};

/// The history's buckets, shared with the memo.
pub(in crate::neo) type Groups = Arc<Vec<Vec<Json>>>;

struct Memo {
    /// The file the history started from (`None`: absent) and the history's serialization.
    input: Option<Vec<u8>>,
    output: Vec<u8>,
    /// Source offsets folded into `groups`; `None` when the history was only read.
    marks: Option<Vec<Mark>>,
    groups: Groups,
    positions: Vec<HashMap<JsString, usize>>,
    /// Ownership facts for `groups[i][..facts[i].len()]` under one context.
    facts: Option<(RequestContext, Vec<Facts>)>,
}

fn memos() -> &'static Mutex<Lru<Memo>> {
    static MEMOS: OnceLock<Mutex<Lru<Memo>>> = OnceLock::new();
    MEMOS.get_or_init(|| Mutex::new(Lru::shared(PROJECTION_HELD)))
}
fn take(dir: &TrustedDirectory) -> Option<Memo> {
    memos()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take(dir.path())
}
fn keep(dir: &TrustedDirectory, memo: Memo) {
    // Groups, positions and facts are a few times the serialized history.
    let facts: usize = memo
        .facts
        .as_ref()
        .map_or(0, |(_, facts)| facts.iter().map(|f| f.len() * 64).sum());
    let weight = memo.input.as_ref().map_or(0, Vec::len)
        + memo.output.len() * (1 + 2 * PARSED_PER_BYTE)
        + facts;
    memos().lock().unwrap_or_else(PoisonError::into_inner).put(
        dir.path().to_path_buf(),
        memo,
        weight,
    );
}
/// `write_json(document(groups))` and the final newline, without copying the groups.
fn serialize(groups: &[Vec<Json>]) -> Vec<u8> {
    let mut output = String::from("{\"version\":\"1\",\"records\":[");
    for (index, rows) in groups.iter().enumerate() {
        output.push_str(if index == 0 { "[" } else { ",[" });
        for (position, row) in rows.iter().enumerate() {
            if position > 0 {
                output.push(',');
            }
            output.push_str(&write_json(row));
        }
        output.push(']');
    }
    output.push_str("]}\n");
    debug_assert_eq!(
        output,
        format!("{}\n", write_json(&super::document(groups.to_vec())))
    );
    output.into_bytes()
}
fn positions(groups: &[Vec<Json>]) -> Result<Vec<HashMap<JsString, usize>>, StoreError> {
    groups
        .iter()
        .map(|rows| {
            let mut positions = HashMap::new();
            for (i, row) in rows.iter().enumerate() {
                positions.insert(journal_io::id(row)?, i);
            }
            Ok(positions)
        })
        .collect()
}

/// The history on disk with each entry's ID and ownership under `ctx`, by bucket.
pub(in crate::neo) fn read_owned(
    dir: &TrustedDirectory,
    ctx: &RequestContext,
    cancel: &Cancel,
) -> Result<(Groups, Vec<Facts>), EngineError> {
    let document = journal_io::bytes(dir, NAME, cancel)?;
    let mut memo = match take(dir) {
        Some(memo) if document.as_deref() == Some(memo.output.as_slice()) => memo,
        _ => {
            let groups = parse(document.as_deref(), cancel)?;
            let output = document.clone().unwrap_or_else(|| serialize(&groups));
            Memo {
                input: document,
                output,
                marks: None,
                positions: positions(&groups)?,
                groups: Arc::new(groups),
                facts: None,
            }
        }
    };
    let mut facts = match memo.facts.take() {
        Some((context, facts)) if &context == ctx => facts,
        _ => (0..memo.groups.len()).map(|_| Facts::default()).collect(),
    };
    for (group, known) in memo.groups.iter().zip(facts.iter_mut()) {
        if known.len() < group.len() {
            let more = journal_memo::facts_of(&group[known.len()..], ctx, cancel)?;
            Arc::make_mut(known).extend(more);
        }
    }
    #[cfg(debug_assertions)]
    for (group, known) in memo.groups.iter().zip(&facts) {
        assert!(
            journal_memo::facts_of(group, ctx, &Cancel::never()).is_ok_and(|full| **known == full),
            "RY-B4: memoized history facts differ from a full pass"
        );
    }
    let groups = memo.groups.clone();
    memo.facts = Some((ctx.clone(), facts.clone()));
    keep(dir, memo);
    Ok((groups, facts))
}

/// Preserve the evidence of every current source row, from the verified offsets of the
/// previous call when they apply. Writes the history as the full path does.
pub(super) fn preserve(
    dir: &TrustedDirectory,
    cancel: &Cancel,
    check: &dyn Fn() -> Result<(), EngineError>,
) -> Result<(), EngineError> {
    let memo = match advance(dir, cancel) {
        Ok(memo) => memo,
        Err(_) => return preserve_full(dir, cancel, check),
    };
    #[cfg(debug_assertions)]
    {
        let full = super::fold_full(dir, &Cancel::never());
        assert!(
            full.as_ref().is_ok_and(|full| full == &*memo.groups),
            "RY-B4: the advanced history differs from a full fold"
        );
    }
    // `output` is exactly the text `write` would store for these groups. The memo stays
    // valid whether or not the write completes: the file is then its input or its output.
    let written = write_serialized(dir, &memo.output, cancel, check);
    keep(dir, memo);
    written
}

fn advance(dir: &TrustedDirectory, cancel: &Cancel) -> Result<Memo, EngineError> {
    if crate::neo::memo_lru::injected("append-history") {
        return Err(StoreError::Unavailable.into());
    }
    let taken = take(dir);
    let document = journal_io::bytes(dir, NAME, cancel)?;
    let applies = taken.as_ref().is_some_and(|memo| {
        document.as_deref() == Some(memo.output.as_slice()) || document == memo.input
    });
    let mut folded = Vec::with_capacity(FILES.len());
    let mut marks = Vec::with_capacity(FILES.len());
    let mut resumed = applies;
    for (index, name) in FILES.into_iter().enumerate() {
        let bytes = journal_io::bytes(dir, name, cancel)?.unwrap_or_default();
        let mark = taken
            .as_ref()
            .filter(|_| applies)
            .and_then(|memo| memo.marks.as_ref())
            .and_then(|marks| marks.get(index));
        let (rows, start, next) =
            journal_memo::since(&dir.path().join(name), &bytes, mark, cancel)?;
        resumed &= start.is_some();
        folded.push((rows, start.unwrap_or(0)));
        marks.push(next);
    }
    let (mut groups, mut positions, facts) = match taken {
        Some(memo) if resumed => (memo.groups, memo.positions, memo.facts),
        _ => {
            folded.iter_mut().for_each(|(_, start)| *start = 0);
            let groups = parse(document.as_deref(), cancel)?;
            (Arc::new(groups), Vec::new(), None)
        }
    };
    if positions.is_empty() {
        positions = self::positions(&groups)?;
    }
    journal_memo::folded(folded.iter().map(|(rows, start)| rows.len() - start).sum());
    let lists = Arc::make_mut(&mut groups);
    for (index, (rows, start)) in folded.iter().enumerate() {
        let (list, positions) = (&mut lists[index], &mut positions[index]);
        for row in &rows[*start..] {
            cancel.check()?;
            let id = journal_io::id(row)?;
            let projected = evidence(row)?;
            if let Some(position) = positions.get(&id) {
                // Keep original ownership and content evidence. A revision is not a new append.
                let old = &list[*position];
                for key in ["ownerUserId", "agentId", "workspaceKey"] {
                    if field(old, key) != field(&projected, key) {
                        return Err(StoreError::InvalidInput.into());
                    }
                }
            } else {
                if list.len() == MAX_ROWS {
                    return Err(StoreError::Unavailable.into());
                }
                positions.insert(id, list.len());
                list.push(projected);
            }
        }
    }
    let output = serialize(&groups);
    Ok(Memo {
        // The fold started from the file on disk now; until the caller replaces it with
        // `output`, a later fold may start from it again.
        input: document,
        output,
        marks: Some(marks),
        groups,
        positions,
        facts,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "test assertions")]
    use super::*;

    /// Review H1: the hand-written serialization equals `write_json(document(..))` byte for
    /// byte, with a plain `assert_eq!` that also holds in release test builds.
    #[test]
    fn the_history_serialization_equals_the_document_serialization() {
        let strings = [
            JsString::from(""),
            JsString::from("plain"),
            JsString::from("quote \" backslash \\ newline \n tab \t"),
            JsString::from("umlaut äöü, emoji \u{1F600}, control \u{0001}"),
            JsString::from_utf16_units(vec![0xD800, 0x0041, 0xDC00]),
        ];
        let mut seed = 7u64;
        let mut next = move || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as usize
        };
        for case in 0..200 {
            let groups: Vec<Vec<Json>> = (0..FILES.len())
                .map(|group| {
                    (0..(next() + case + group) % 4)
                        .map(|row| {
                            let mut fields = vec![(
                                JsString::from("id"),
                                Json::String(JsString::from(
                                    format!("{case}-{group}-{row}").as_str(),
                                )),
                            )];
                            for (k, value) in strings.iter().enumerate().take(next() % 5) {
                                fields.push((
                                    JsString::from(format!("k{k}").as_str()),
                                    match next() % 4 {
                                        0 => Json::String(value.clone()),
                                        1 => Json::Number("1.5".into()),
                                        2 => Json::Array(vec![Json::Null, Json::Bool(true)]),
                                        _ => Json::Object(vec![(value.clone(), Json::Null)]),
                                    },
                                ));
                            }
                            Json::Object(fields)
                        })
                        .collect()
                })
                .collect();
            let expected = format!("{}\n", write_json(&super::super::document(groups.clone())));
            assert_eq!(serialize(&groups), expected.into_bytes(), "case {case}");
        }
    }
}
