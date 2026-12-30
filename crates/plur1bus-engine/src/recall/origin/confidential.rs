//! What stays out of a file that is read outside its chat because it is confidential (RS2-6): a dream out of
//! the diary, a card out of `KNOWLEDGE.md`.
//!
//! The read paths ask whether a card may leave its chat, and a card nobody has judged may not. Here only
//! what is known to be confidential stays out. The strictest of all that is known counts: the rules over the
//! text as it stands now, the level a row holds, and a verdict that came over from a plugin, also one about a
//! card this one was made from.

use super::{
    filter::{verdicts, Chain, OriginFilter},
    sensitivity::{rule_word, SensitivityColumns},
};
use crate::{
    contract::StoreError,
    store::{lance::chat_evidence, Store},
};
use serde_json::Value;
use std::{collections::HashSet, path::Path};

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
    let Some(imported) = verdicts(base) else {
        return Ok(None);
    };
    let mut rows = Vec::new();
    for table in tables {
        rows.extend(table.versions(ids)?);
    }
    let strict = |row: &&Value| {
        let says = |name: &str| text(row[name].as_str().unwrap_or_default());
        SensitivityColumns::from_json_row(row).strict() || says("text") || says("summary")
    };
    let (mut confidential, mut chains) = (HashSet::new(), Vec::new());
    for (at, id) in ids.iter().enumerate() {
        let copies = rows.iter().filter(|row| row["id"] == **id);
        let copies = copies.collect::<Vec<_>>();
        if copies.is_empty() || imported.is_confidential(id) || copies.iter().any(strict) {
            confidential.insert((*id).to_owned());
        } else if !imported.is_empty() {
            let from = copies.into_iter().flat_map(chat_evidence::made_from);
            chains.push(Chain::new(at, id, from));
        }
    }
    let judged = |id: &str| imported.is_confidential(id);
    for at in OriginFilter::along(tables, chains, judged)? {
        confidential.insert(ids[at].to_owned());
    }
    Ok(Some(confidential))
}
