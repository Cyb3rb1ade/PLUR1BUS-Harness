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
//!
//! Tombstones without these references get them later, see [`super::forgotten_later`].
use super::{
    acl,
    derived_fields::slice,
    forgotten_dreams::{made_in, taken, told, Cause, Dreams},
    journal_io,
    merged::{optional, Layout},
    merged_order::{field, string},
};
use crate::{
    capture::pipeline::strip_media_leading,
    contract::{Cancel, EngineError, HostServices, MemoryRow, StoreError},
    jobs::dream_diary::{self, TakenOut},
    store::{
        directory::TrustedDirectory,
        tombstone::{content_fingerprint, normalize_content_for_fingerprint},
        Store,
    },
    text::{
        js::{js_trim, JsString},
        json::TolerantJsonValue as Json,
    },
};
use serde_json::{json, Value};
use std::{
    cell::OnceCell,
    collections::{BTreeSet, HashSet},
    fs,
    path::PathBuf,
    sync::Arc,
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
    pub(super) root: PathBuf,
}

#[derive(Default)]
pub(super) struct Found {
    pub(super) turns: BTreeSet<String>,
    pub(super) derived: BTreeSet<String>,
    pub(super) by_run: bool,
    /// The dreams that go with them; `None` if they were not looked for.
    pub(super) dreams: Option<BTreeSet<String>>,
}
impl Found {
    pub(super) fn how(&self) -> &'static str {
        if self.turns.is_empty() {
            "none"
        } else if self.by_run {
            "run"
        } else {
            "text"
        }
    }
    pub(super) fn refs(&self, how: &str, sources: &Value) -> Value {
        let turns: Vec<_> = self
            .turns
            .iter()
            .map(|id| json!({"id":id,"extent":"message"}))
            .collect();
        let mut refs =
            json!({"v":1,"match":how,"turns":turns,"derived":self.derived,"sources":sources});
        if let Some(dreams) = &self.dreams {
            refs["dreams"] = json!(dreams);
        }
        refs
    }
}

/// The turn journal of one directory. What is compared of a turn is worked out once, however
/// many cards are looked for.
pub(super) struct Turns {
    pub(super) dir: TrustedDirectory,
    pub(super) rows: Arc<Vec<Json>>,
    said: Vec<Said>,
}
struct Said {
    id: String,
    /// Agent and person; `None` for a row that contradicts itself.
    of: Option<(String, String)>,
    role: String,
    run: String,
    /// The normalized message without its media marker, and as it is where that differs.
    texts: OnceCell<Vec<String>>,
}
impl Turns {
    pub(super) fn read(dir: TrustedDirectory, cancel: &Cancel) -> Result<Self, EngineError> {
        let rows = journal_io::shared_rows(&dir, journal_io::FILES[0], cancel)?;
        let said = rows
            .iter()
            .map(|turn| Said {
                id: name(turn, "id"),
                of: acl::owner(turn).ok(),
                role: name(turn, "role"),
                run: field(turn, "captureContext")
                    .map(|context| name(context, "runId"))
                    .unwrap_or_default(),
                texts: OnceCell::new(),
            })
            .collect();
        Ok(Self { dir, rows, said })
    }
    pub(super) fn ids(&self) -> impl Iterator<Item = &str> {
        self.said.iter().map(|turn| turn.id.as_str())
    }
    fn texts(&self, at: usize) -> &[String] {
        self.said[at].texts.get_or_init(|| {
            let content = name(&self.rows[at], "content");
            let marked = strip_media_leading(&content);
            let mut texts = vec![normalize_content_for_fingerprint(marked)];
            if marked != content {
                texts.push(normalize_content_for_fingerprint(&content));
            }
            texts
        })
    }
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
    /// stays in its table. The same goes for the dreams: without `dreams` they are looked for
    /// later. `store` is the table of the cards.
    pub(crate) fn refs(
        &self,
        cards: &[MemoryRow],
        agent: &str,
        workspace_key: &str,
        store: &Store,
    ) -> Value {
        let cancel = Cancel::with_deadline(Instant::now() + TIME);
        // Writers append whole lines or replace a file as a whole; a read that such a
        // replacement hits fails once.
        let found = self
            .find(cards, agent, workspace_key, &cancel)
            .or_else(|_| self.find(cards, agent, workspace_key, &cancel));
        let Ok((mut found, journals)) = found else {
            return Found::default().refs("open", &sources(cards));
        };
        let dreams = || dreams(&journals, &found, cards, agent, store, &cancel);
        let dreams = dreams().or_else(|_| dreams()).ok();
        found.dreams = dreams;
        found.refs(found.how(), &sources(cards))
    }

    /// Take what the dreams with these cards told out of the diaries. Their records keep it.
    pub(crate) fn clear_diaries(
        &self,
        host: &dyn HostServices,
        cards: &HashSet<String>,
        cancel: &Cancel,
    ) -> Result<TakenOut, EngineError> {
        let root = optional(TrustedDirectory::open(&self.root))?
            .map(|root| optional(root.open_child("workspaces")))
            .transpose()?
            .flatten();
        let Some(workspaces) = root.filter(|_| !cards.is_empty()) else {
            return Ok(TakenOut::default());
        };
        let (mut dreams, mut unread) = (Vec::new(), None);
        for entry in fs::read_dir(workspaces.path()).map_err(StoreError::from)? {
            let entry = entry.map_err(StoreError::from)?;
            if let (Ok(name), true) = (entry.file_name().into_string(), entry.path().is_dir()) {
                let read = workspaces.open_child(&name).map_err(EngineError::from);
                match read.and_then(|dir| told(&dir, cards, cancel)) {
                    Ok(mut more) => dreams.append(&mut more),
                    // The others do not wait for this one.
                    Err(error) => unread = Some(error),
                }
            }
        }
        let done = dream_diary::take_out(host, &dreams, cancel)?;
        unread.map_or(Ok(done), Err)
    }

    pub(super) fn find(
        &self,
        cards: &[MemoryRow],
        agent: &str,
        workspace_key: &str,
        cancel: &Cancel,
    ) -> Result<(Found, Vec<Turns>), EngineError> {
        let (mut found, mut journals) = (Found::default(), Vec::new());
        let Some(root) = optional(TrustedDirectory::open(&self.root))? else {
            return Ok((found, journals));
        };
        let Some(workspaces) = optional(root.open_child("workspaces"))? else {
            return Ok((found, journals));
        };
        let keys: BTreeSet<_> = cards
            .iter()
            .map(|card| {
                if card.workspace_key.is_empty() {
                    workspace_key
                } else {
                    card.workspace_key.as_str()
                }
            })
            .collect();
        for key in keys {
            let layout = Layout::for_key(key);
            for name in std::iter::once(layout.canonical).chain(layout.legacy) {
                if let Some(dir) = optional(workspaces.open_child(&name))? {
                    let turns = Turns::read(dir, cancel)?;
                    search(&turns, cards, agent, &mut found, cancel)?;
                    journals.push(turns);
                }
            }
        }
        root.assert_unchanged()?;
        Ok((found, journals))
    }
}

/// The dreams that told of these cards or their messages.
fn dreams(
    journals: &[Turns],
    found: &Found,
    cards: &[MemoryRow],
    agent: &str,
    store: &Store,
    cancel: &Cancel,
) -> Result<BTreeSet<String>, EngineError> {
    let turns: Vec<_> = journals.iter().collect();
    let read = |turns: &&Turns| Dreams::read(turns, cancel);
    let dreams = turns.iter().map(read).collect::<Result<Vec<_>, _>>()?;
    let cause = Cause::of_cards(cards, agent, &found.turns, &turns);
    let dreams: Vec<_> = dreams.iter().collect();
    Ok(taken(&dreams, &cause, cancel, &made_in(Some(store)))?.cards)
}

/// How to recognize the messages of these cards when they reach a journal later.
pub(super) fn sources(cards: &[MemoryRow]) -> Value {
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
    sources.into()
}

fn name(row: &Json, key: &str) -> String {
    field(row, key)
        .map(string)
        .unwrap_or_default()
        .to_utf8_lossy()
}

/// The normalized text of a card. The Node plugin (from 7.29) begins that of a group card with
/// who said it where (`Anna in „Garden“: `), which is not in the message.
fn texts(card: &MemoryRow) -> Vec<String> {
    const HEAD: usize = 300;
    let mut texts = vec![card.text.as_str()];
    if card.origin == "group" {
        let body = card
            .text
            .split_once(": ")
            .filter(|(head, body)| head.ends_with('“') && head.len() <= HEAD && !body.is_empty());
        texts.extend(body.map(|(_, body)| body));
    }
    let texts = texts.into_iter();
    texts.map(normalize_content_for_fingerprint).collect()
}

/// The turns of these cards, and what was derived from them.
pub(super) fn search(
    turns: &Turns,
    cards: &[MemoryRow],
    agent: &str,
    found: &mut Found,
    cancel: &Cancel,
) -> Result<(), EngineError> {
    let mut here = BTreeSet::new();
    for card in cards {
        let Some(quote) = Quote::of(card) else {
            continue;
        };
        let forgotten = texts(card);
        // Turns that hold the card's text, and those of its run that merely begin alike: a
        // corrected card has another text than its message.
        let (mut holding, mut alike) = (Vec::new(), Vec::new());
        for (at, turn) in turns.said.iter().enumerate() {
            cancel.check()?;
            // A row of the card's agent that is the card owner's or nobody's in particular.
            let of_owner = turn.of.as_ref().is_some_and(|(by, owner)| {
                by == agent && (owner.is_empty() || *owner == card.owner_user_id)
            });
            if !of_owner || turn.role != card.source_message_role {
                continue;
            }
            let mut texts = turns.texts(at).iter();
            let Some(message) = texts.find(|message| quote.fits(message)) else {
                continue;
            };
            let same_run = !card.source_turn_id.is_empty() && turn.run == card.source_turn_id;
            if quote.whole || forgotten.iter().any(|text| message.contains(text)) {
                holding.push((&turn.id, same_run));
            } else if same_run {
                alike.push((&turn.id, same_run));
            }
        }
        let chosen = if holding.is_empty() { alike } else { holding };
        for (id, same_run) in chosen {
            found.by_run |= same_run;
            here.insert(id.clone());
        }
    }
    add(&turns.dir, here, found, cancel)
}

/// Add the turns of one journal, with the behavior cards of theirs.
pub(super) fn add(
    dir: &TrustedDirectory,
    here: BTreeSet<String>,
    found: &mut Found,
    cancel: &Cancel,
) -> Result<(), EngineError> {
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
