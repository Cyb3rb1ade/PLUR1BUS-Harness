//! What a plugin removed without a ban on its words: `_tombstones/<agent>.removals.log`, since 7.29.5.
//!
//! A line notes that a card is gone: the model forgot it, somebody deleted it in the wiki, took a shared copy
//! or an import back, or deleted a picture. A later line can take that back, and the last one about a card
//! counts. A copy that a newer one replaced is only gone together with that. The plugin reads the notes after
//! it restored a snapshot, so that nothing of it returns.
//!
//! Each note that holds becomes a record in the registry of the agent. It hides the card and is the
//! fingerprint of no text, so the words can become a card again, as in the plugin.

use super::{derived, full_lines, property, string, Json, ADOPTED};
use crate::{
    context::safe_agent_id,
    ops::memory::valid_id,
    text::json::{parse_json, write_json},
};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};

/// The end of the file's name, behind the agent.
pub(super) const SUFFIX: &str = ".removals.log";
/// How far a row of copies that replaced each other is followed, as in the plugin.
const MOST: usize = 50;

/// What the notes of one agent come to.
#[derive(Default)]
pub(super) struct Removals {
    /// Records for the registry: the cards that are gone and their earlier versions.
    pub(super) rows: Vec<Json>,
    pub(super) cards: usize,
    /// Cards that came back.
    pub(super) withdrawn: usize,
    /// Copies with a newer one in their place that is still there.
    pub(super) replaced: usize,
}

struct Note {
    row: Json,
    removed: bool,
    replaced_by: String,
}

impl Removals {
    /// The notes in a file, and how many of its lines nobody can read.
    pub(super) fn read(content: &str, agent: &str) -> (Self, usize) {
        let (mut found, mut unreadable) = (Self::default(), 0);
        let (mut order, mut last) = (Vec::new(), HashMap::new());
        for line in full_lines(content) {
            let Some((card, note)) = note(line, agent) else {
                unreadable += 1;
                continue;
            };
            if last.insert(card.clone(), note).is_none() {
                order.push(card);
            }
        }
        for card in order {
            let note = &last[&card];
            if !note.removed {
                found.withdrawn += 1;
            } else if !holds(note, &last) {
                found.replaced += 1;
            } else {
                found.cards += 1;
                found.rows.push(record(agent, &card, &note.row));
                found.rows.extend(earlier(agent, &note.row));
            }
        }
        (found, unreadable)
    }
    pub(super) fn add(&mut self, more: Self) {
        self.rows.extend(more.rows);
        self.cards += more.cards;
        self.withdrawn += more.withdrawn;
        self.replaced += more.replaced;
    }
}

/// The card of a line and what it says, if the plugin would take it for a note of this agent.
fn note(line: &str, agent: &str) -> Option<(String, Note)> {
    let row = parse_json(line).ok()?;
    let known = matches!(property(&row, "schemaVersion"),
        Some(Json::Number(version)) if version.parse::<f64>() == Ok(1.));
    let card = string(&row, "memoryId");
    let replaced_by = match property(&row, "replacedBy") {
        None | Some(Json::Null) => String::new(),
        Some(Json::String(id)) => id.to_utf8_lossy(),
        Some(_) => return None,
    };
    let removed = match string(&row, "status").as_str() {
        "removed" => true,
        "restored" => false,
        _ => return None,
    };
    let whole = known
        && string(&row, "agentId") == agent
        && safe_agent_id(agent).is_ok()
        && valid_id(&card)
        && (replaced_by.is_empty() || valid_id(&replaced_by))
        && matches!(property(&row, "previousVersions"), Some(Json::Array(_)));
    let note = Note {
        row,
        removed,
        replaced_by,
    };
    whole.then_some((card, note))
}

fn holds<'a>(mut note: &'a Note, last: &'a HashMap<String, Note>) -> bool {
    for _ in 0..=MOST {
        if !note.removed || note.replaced_by.is_empty() {
            return note.removed;
        }
        let Some(newer) = last.get(&note.replaced_by) else {
            return false;
        };
        note = newer;
    }
    false
}

fn record(agent: &str, card: &str, note: &Json) -> Json {
    let media = property(note, "media").filter(|media| matches!(media, Json::Object(_)));
    let shared = matches!(property(note, "shared"), Some(Json::Bool(true)));
    let source = string(note, "source");
    // Only a forgotten card can have been a message, and what was said and dreamt of it goes with it. The
    // original of a shared copy is still there, an import never was said, and a picture is not looked for.
    let forgotten = media.is_none() && !shared && source != "memory_unimport";
    let mut refs = if forgotten { json!({}) } else { complete() };
    if let Some(media) = media {
        refs["media"] = serde_json::from_str(&write_json(media)).unwrap_or_default();
    }
    row(agent, card, note, &["removal", agent, card], &refs)
}

/// Records for the versions a card had before and for the cards it was merged from, as far as a deletion or a
/// note names them. The plugin closes them with the card.
pub(super) fn earlier(agent: &str, deletion: &Json) -> Vec<Json> {
    let refs = property(deletion, "refs");
    let lists = [
        property(deletion, "previousVersions"),
        refs.and_then(|refs| property(refs, "previousVersions")),
    ];
    let listed = lists.into_iter().flatten().flat_map(|list| match list {
        Json::Array(ids) => ids.as_slice(),
        _ => &[],
    });
    let ids = listed.chain(property(deletion, "previousVersion"));
    let ids: BTreeSet<_> = ids
        .filter_map(|id| match id {
            Json::String(id) => Some(id.to_utf8_lossy()),
            _ => None,
        })
        .filter(|id| valid_id(id) && *id != string(deletion, "memoryId"))
        .collect();
    ids.iter()
        .map(|id| row(agent, id, deletion, &["earlier", agent, id], &complete()))
        .collect()
}

/// References in which nothing is left to be looked for (`neo/forgotten_later.rs`).
fn complete() -> Value {
    json!({"neo":{"v":1,"match":"none","turns":[],"derived":[],"sources":[],"dreams":[]}})
}

fn row(agent: &str, card: &str, of: &Json, id: &[&str], refs: &Value) -> Json {
    let at = [string(of, "at"), string(of, "deletedAt")].concat();
    let row = json!({"schemaVersion":1,"tombstoneId":derived(id),"memoryId":card,
        "canonicalOriginId":card,"agentId":agent,"scope":"agent-private","storedBy":agent,
        "deletedAt":at,"reason":string(of, "source"),"sourceOp":"removal",
        "contentFingerprint":"0".repeat(64),"refs":refs,"status":"committed",ADOPTED:1});
    parse_json(&row.to_string()).unwrap_or(Json::Null)
}
