//! What stays out of a file that is read outside its chat because it is confidential (RS2-6): a dream out of
//! the diary, a card out of `KNOWLEDGE.md`.
//!
//! The read paths ask whether a card may leave its chat, and a card nobody has judged may not. Here only
//! what is known to be confidential stays out. The strictest of all that is known counts: the rules over the
//! text as it stands now, the level a row holds, and a verdict that came over from a plugin, also one about a
//! card this one was made from.

use super::{
    filter::imported_verdicts,
    sensitivity::{rule_word, ImportedVerdicts, SensitivityColumns},
};
use crate::{
    contract::StoreError,
    store::{lance::chat_evidence, Store},
};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

/// How many steps back from a card are looked at for a verdict.
const STEPS: usize = 64;

/// Whether the rules call a text confidential.
pub(crate) fn text(text: &str) -> bool {
    rule_word(text) == "confidential"
}

/// Those of these cards that are confidential, by ID, asked of every row with the ID in these tables. A card
/// without a row is one of them, because nobody can tell. `None` where the verdicts of the plugin are there
/// and cannot be read: then nobody can tell about any card.
pub(crate) fn cards(
    base: &Path,
    tables: &[&Store],
    ids: &[&str],
) -> Result<Option<HashSet<String>>, StoreError> {
    let Ok(imported) = imported_verdicts(base) else {
        crate::rpc::diagnostics::degraded("recall", "imported-verdicts-unreadable");
        return Ok(None);
    };
    let rows = versions(tables, ids)?;
    let (mut there, mut strict) = (HashSet::new(), HashSet::new());
    for row in &rows {
        let id = row["id"].as_str().ok_or(StoreError::Corrupt)?.to_owned();
        let says = |name: &str| text(row[name].as_str().unwrap_or_default());
        if SensitivityColumns::from_json_row(row).strict() || says("text") || says("summary") {
            strict.insert(id.clone());
        }
        there.insert(id);
    }
    // Without a verdict there is nothing to look for further back.
    let made_from = (!imported.is_empty()).then(|| lineage(tables, rows));
    let made_from = made_from.transpose()?;
    let confidential = ids.iter().copied().filter(|id| {
        let judged = |made_from| was_judged(id, made_from, &imported);
        !there.contains(*id) || strict.contains(*id) || made_from.as_ref().is_some_and(judged)
    });
    Ok(Some(confidential.map(str::to_owned).collect()))
}

/// Whether a verdict calls this card or anything it was made from confidential, or a version that could have
/// had one is gone.
fn was_judged(
    id: &str,
    made_from: &HashMap<String, Vec<String>>,
    imported: &ImportedVerdicts,
) -> bool {
    let (mut next, mut seen) = (vec![id], HashSet::new());
    while let Some(id) = next.pop() {
        let from = made_from.get(id);
        let Some(from) = from.filter(|_| !imported.is_confidential(id)) else {
            return true;
        };
        if seen.insert(id) {
            next.extend(from.iter().map(String::as_str));
        }
    }
    false
}

fn versions(tables: &[&Store], ids: &[&str]) -> Result<Vec<Value>, StoreError> {
    let mut rows = Vec::new();
    for table in tables {
        rows.extend(table.versions(ids)?);
    }
    Ok(rows)
}

/// What these rows were made from, and that in turn, by ID. An ID is missing if no table has it or if it lies
/// more than [`STEPS`] back.
fn lineage(
    tables: &[&Store],
    mut rows: Vec<Value>,
) -> Result<HashMap<String, Vec<String>>, StoreError> {
    let (mut known, mut asked) = (HashMap::<_, Vec<_>>::new(), HashSet::new());
    for _ in 0..STEPS {
        let mut next = Vec::new();
        for row in &rows {
            let id = row["id"].as_str().ok_or(StoreError::Corrupt)?;
            let from = chat_evidence::made_from(row).map(str::to_owned);
            let from = from.collect::<Vec<_>>();
            next.extend(
                from.iter()
                    .filter(|id| asked.insert((*id).clone()))
                    .cloned(),
            );
            known.entry(id.to_owned()).or_default().extend(from);
        }
        if next.is_empty() {
            break;
        }
        let next = next.iter().map(String::as_str).collect::<Vec<_>>();
        rows = versions(tables, &next)?;
    }
    Ok(known)
}
