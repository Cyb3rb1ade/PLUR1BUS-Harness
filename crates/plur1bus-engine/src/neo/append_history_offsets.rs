//! RY-B4: the parsed dedupe evidence, kept between two uses.
//!
//! The memo is used only while the file on disk is exactly the serialization it was kept with.
//! Anything else takes the file as it is: another writer's evidence is the starting point.
use super::super::memo_lru::{Lru, PARSED_PER_BYTE, PROJECTION_HELD};
use super::{evidence, limits, parse, write_serialized, NAME};
use crate::{
    context::RequestContext,
    contract::{Cancel, EngineError, StoreError},
    neo::{
        journal_io,
        journal_memo::{self, Facts},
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
    /// The history's serialization, which is what the file holds.
    output: Vec<u8>,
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
    let weight = memo.output.len() * (1 + 2 * PARSED_PER_BYTE) + facts;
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

/// The history on disk, from the memo while that is still what the file holds.
fn current(dir: &TrustedDirectory, cancel: &Cancel) -> Result<Memo, EngineError> {
    let document = journal_io::bytes(dir, NAME, cancel)?;
    match take(dir) {
        Some(memo) if document.as_deref() == Some(memo.output.as_slice()) => Ok(memo),
        _ => {
            let groups = parse(document.as_deref(), cancel)?;
            Ok(Memo {
                output: document.unwrap_or_else(|| serialize(&groups)),
                positions: positions(&groups)?,
                groups: Arc::new(groups),
                facts: None,
            })
        }
    }
}

/// The history on disk with each entry's ID and ownership under `ctx`, by bucket.
pub(in crate::neo) fn read_owned(
    dir: &TrustedDirectory,
    ctx: &RequestContext,
    cancel: &Cancel,
) -> Result<(Groups, Vec<Facts>), EngineError> {
    let mut memo = current(dir, cancel)?;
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

/// Add the evidence of `removed` rows of one journal, shorten the history to its bounds and write it.
pub(super) fn append<'a>(
    dir: &TrustedDirectory,
    index: usize,
    removed: impl Iterator<Item = &'a Json>,
    now_ms: i64,
    cancel: &Cancel,
    check: &dyn Fn() -> Result<(), EngineError>,
) -> Result<(), EngineError> {
    let mut memo = current(dir, cancel)?;
    let groups = Arc::make_mut(&mut memo.groups);
    let list = groups.get_mut(index).ok_or(StoreError::InvalidInput)?;
    let known = &mut memo.positions[index];
    for row in removed {
        cancel.check()?;
        let id = journal_io::id(row)?;
        let projected = evidence(row)?;
        if let Some(position) = known.get(&id) {
            // Keep original ownership and content evidence. A revision is not a new append.
            let old = &list[*position];
            for key in ["ownerUserId", "agentId", "workspaceKey"] {
                if field(old, key) != field(&projected, key) {
                    return Err(StoreError::InvalidInput.into());
                }
            }
        } else {
            known.insert(id, list.len());
            list.push(projected);
        }
    }
    let shortened = limits::shorten(groups, now_ms);
    if shortened.any {
        memo.positions = positions(groups)?;
        memo.facts = None;
    }
    if shortened.young {
        crate::rpc::diagnostics::degraded("neo", "dedupe-history-shortened");
    }
    memo.output = serialize(&memo.groups);
    let written = write_serialized(dir, &memo.output, cancel, check);
    keep(dir, memo);
    written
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
            let groups: Vec<Vec<Json>> = (0..journal_io::FILES.len())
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
