//! Which message a forgotten card came from, as its tombstone records it (`refs.neo`).
//!
//! A card and the Neo turn of its message share no key, and once the card is forgotten only
//! the fingerprint of its text is left. So `forget` looks for the turn while it still has the
//! text, and writes the turn's ID down. A turn ID is a hash over its content, so it keeps
//! naming the same message.
//!
//! The card knows the run and the role of its message and the beginning of it
//! (`evidenceQuote`, also when the card holds only a piece). That finds the message of a
//! journal without run IDs too, and of one the Node plugin wrote. A turn of somebody else, in
//! another role, or with the same beginning and another rest is not taken.
//!
//! Nothing here decides who may read a turn, and nothing of the text is written down.
use super::{
    acl,
    derived_fields::{slice, text},
    journal_io,
    merged::{optional, Layout},
    merged_order::{field, string},
};
use crate::{
    capture::pipeline::strip_media_leading,
    context::RequestContext,
    contract::{Cancel, EngineError, MemoryRow},
    store::{
        directory::TrustedDirectory,
        tombstone::{content_fingerprint, normalize_content_for_fingerprint},
    },
    text::{
        js::{js_trim, JsString},
        json::TolerantJsonValue as Json,
    },
};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    path::PathBuf,
    time::{Duration, Instant},
};

/// What a card quotes of its message at most, in UTF-16 units (`capture/pipeline_row.rs`).
const QUOTE_UNITS: usize = 200;
/// What the key of a message is taken from, short enough to be the same with and without the
/// whitespace that a turn loses at its beginning.
const KEY_UNITS: usize = 100;
/// `forget` holds the engine's mutation gate while it looks.
const TIME: Duration = Duration::from_secs(5);

/// The Neo journals below one state root.
pub(crate) struct ForgottenSources {
    root: PathBuf,
}

#[derive(Default)]
struct Found {
    turns: BTreeSet<String>,
    derived: BTreeSet<String>,
    by_run: bool,
}

/// How a card quotes its message.
struct Quote {
    /// The normalized quote; cut off a little before its end unless it is the whole message.
    text: String,
    whole: bool,
}
impl Quote {
    fn of(card: &MemoryRow) -> Option<Self> {
        let quote = JsString::from(card.evidence_quote.as_str());
        let units = quote.as_utf16_units().len();
        // One unit less than the limit: half a surrogate pair at the cut is dropped.
        let whole = units < QUOTE_UNITS - 1;
        // What a character becomes can depend on the next one, which the cut took away.
        let quote = if whole {
            quote
        } else {
            slice(&quote, units - 2)
        };
        let text = normalize_content_for_fingerprint(&quote.to_utf8_lossy());
        (!text.is_empty()).then_some(Self { text, whole })
    }
    /// Whether a normalized message may be the quoted one.
    fn fits(&self, message: &str) -> bool {
        if self.whole {
            message == self.text
        } else {
            message.starts_with(&self.text)
        }
    }
}

/// The key of a message for a turn that reaches the journal only after the card is forgotten:
/// the same for the card's quote and for the turn's content.
pub(crate) fn message_key(message: &str) -> String {
    let message = JsString::from(js_trim(strip_media_leading(js_trim(message))));
    content_fingerprint(&slice(&message, KEY_UNITS).to_utf8_lossy())
}

impl ForgottenSources {
    pub(crate) fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// `refs.neo` for a tombstone. `cards` are the forgotten card and the ones it replaced or
    /// was merged from. A journal that cannot be read does not keep anybody from forgetting:
    /// `match` is `open` then, and the search can be made up for from the card, whose text
    /// stays in its table.
    pub(crate) fn refs(&self, cards: &[MemoryRow], ctx: &RequestContext) -> Value {
        let cancel = Cancel::with_deadline(Instant::now() + TIME);
        // Writers append whole lines or replace a file as a whole; a read that such a
        // replacement hits fails once.
        let found = self
            .find(cards, ctx, &cancel)
            .or_else(|_| self.find(cards, ctx, &cancel));
        let how = match &found {
            Err(_) => "open",
            Ok(found) if found.turns.is_empty() => "none",
            Ok(found) if found.by_run => "run",
            Ok(_) => "text",
        };
        let found = found.unwrap_or_default();
        let turns: Vec<_> = found
            .turns
            .iter()
            .map(|id| json!({"id":id,"extent":"message"}))
            .collect();
        let mut sources: Vec<Value> = Vec::new();
        for card in cards.iter().filter(|card| {
            !card.source_turn_id.is_empty()
                && !card.source_message_role.is_empty()
                && !card.evidence_quote.is_empty()
        }) {
            let source = json!({"runId":card.source_turn_id,"role":card.source_message_role,
                "messageKey":message_key(&card.evidence_quote)});
            if !sources.contains(&source) {
                sources.push(source);
            }
        }
        json!({"v":1,"match":how,"turns":turns,"derived":found.derived,"sources":sources})
    }

    fn find(
        &self,
        cards: &[MemoryRow],
        ctx: &RequestContext,
        cancel: &Cancel,
    ) -> Result<Found, EngineError> {
        let mut found = Found::default();
        let Some(root) = optional(TrustedDirectory::open(&self.root))? else {
            return Ok(found);
        };
        let Some(workspaces) = optional(root.open_child("workspaces"))? else {
            return Ok(found);
        };
        let keys: BTreeSet<_> = cards
            .iter()
            .map(|card| {
                if card.workspace_key.is_empty() {
                    ctx.workspace_key.as_str()
                } else {
                    card.workspace_key.as_str()
                }
            })
            .collect();
        for key in keys {
            let layout = Layout::for_key(key);
            for name in std::iter::once(layout.canonical).chain(layout.legacy) {
                if let Some(dir) = optional(workspaces.open_child(&name))? {
                    search(&dir, cards, ctx, &mut found, cancel)?;
                }
            }
        }
        root.assert_unchanged()?;
        Ok(found)
    }
}

/// A row of the card's agent that is the card owner's or nobody's in particular.
fn of_owner(row: &Json, card: &MemoryRow, ctx: &RequestContext) -> bool {
    acl::bindings(row, ctx).is_ok_and(|binding| {
        binding.agent_id == ctx.agent_id.as_str()
            && (binding.owner_user_id.is_empty() || binding.owner_user_id == card.owner_user_id)
    })
}

fn name(row: &Json, key: &str) -> String {
    field(row, key)
        .map(string)
        .unwrap_or_default()
        .to_utf8_lossy()
}

fn search(
    dir: &TrustedDirectory,
    cards: &[MemoryRow],
    ctx: &RequestContext,
    found: &mut Found,
    cancel: &Cancel,
) -> Result<(), EngineError> {
    let turns = journal_io::shared_rows(dir, journal_io::FILES[0], cancel)?;
    let mut here = BTreeSet::new();
    for card in cards {
        let Some(quote) = Quote::of(card) else {
            continue;
        };
        let role = text(&card.source_message_role);
        let forgotten = normalize_content_for_fingerprint(&card.text);
        // Turns that hold the card's text, and those of its run that merely begin alike: a
        // corrected card has another text than its message.
        let (mut holding, mut alike) = (Vec::new(), Vec::new());
        for turn in turns.iter() {
            cancel.check()?;
            if field(turn, "role") != Some(&role) || !of_owner(turn, card, ctx) {
                continue;
            }
            let content = name(turn, "content");
            let message = [strip_media_leading(&content), &content]
                .into_iter()
                .map(normalize_content_for_fingerprint)
                .find(|message| quote.fits(message));
            let Some(message) = message else {
                continue;
            };
            let same_run = !card.source_turn_id.is_empty()
                && field(turn, "captureContext").map(|context| name(context, "runId"))
                    == Some(card.source_turn_id.clone());
            let turn = (name(turn, "id"), same_run);
            if quote.whole || message.contains(&forgotten) {
                holding.push(turn);
            } else if same_run {
                alike.push(turn);
            }
        }
        let chosen = if holding.is_empty() { alike } else { holding };
        for (id, same_run) in chosen {
            found.by_run |= same_run;
            here.insert(id);
        }
    }
    if here.is_empty() {
        return Ok(());
    }
    // A behavior card names only the reaction it came from, not the turn.
    let reactions: BTreeSet<_> = journal_io::shared_rows(dir, journal_io::FILES[2], cancel)?
        .iter()
        .filter(|row| here.contains(&name(row, "turnId")))
        .map(|row| name(row, "id"))
        .collect();
    if !reactions.is_empty() {
        for row in journal_io::shared_rows(dir, journal_io::FILES[3], cancel)?.iter() {
            cancel.check()?;
            let Some(Json::Array(signals)) = field(row, "sourceSignals") else {
                continue;
            };
            if signals
                .iter()
                .any(|signal| reactions.contains(&string(signal).to_utf8_lossy()))
            {
                found.derived.insert(name(row, "id"));
            }
        }
    }
    found.turns.extend(here);
    dir.assert_unchanged()?;
    Ok(())
}
