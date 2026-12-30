//! Which dreams told of what is forgotten, for the tombstone (`refs.neo.dreams`).
//!
//! A dream is a card like any other, and nothing in its row says what it was made of. Its
//! record in the dream journal does: a light dream names its messages, a REM dream the cards
//! of its patterns. The ID of the card follows from the record, so the tombstone can name it,
//! and whoever asks the tombstones for a card finds the dream there too.
//!
//! One forgotten source is enough, as for a pattern: a narrative cannot be cleaned in part.
//! What was made of such a dream goes with it, over any number of steps: a corrected dream, a
//! card that was merged from it, and the next REM dream that used that card.
//!
//! Light dreams did not always name their messages. One that does not can only have used those
//! of the 24 hours before it, so it goes if a forgotten one is among them. One that does also
//! says when the first of them was said: messages wait for their dream (`dream_sources.rs`).
use super::{
    forgotten_source::Turns,
    journal_io,
    merged_order::{date, field, string},
    sources::{list, name},
};
use crate::{
    contract::{Cancel, EngineError, MemoryRow, StoreError},
    jobs::{dream_diary::Told, dream_memory},
    store::{directory::TrustedDirectory, Store},
    text::json::{parse_json, TolerantJsonValue as Json},
};
use serde::Deserialize;
use serde_json::json;
use std::{
    borrow::Cow,
    collections::{BTreeSet, HashMap, HashSet},
    ops::Deref,
};

const DREAMS: &str = "dream-diary.jsonl";
/// How far back a light dream looks that does not say it, and how much later than its message a
/// card can be made.
const DAY_MS: f64 = 86_400_000.;

struct Dream {
    card: String,
    agent: String,
    owner: String,
    /// From its first message until it was made.
    time: (f64, f64),
    /// It names its messages, although not all of them are in the journal any more.
    names: bool,
}

/// The dreams of one journal, by what they were made of.
#[derive(Default)]
pub(super) struct Dreams {
    all: Vec<Dream>,
    /// Turn IDs of light dreams, card IDs of REM dreams.
    by_source: HashMap<String, Vec<usize>>,
    /// Light dreams of which not every message is known.
    loose: Vec<usize>,
}
impl Dreams {
    pub(super) fn read(turns: &Turns, cancel: &Cancel) -> Result<Self, EngineError> {
        let bytes = journal_io::bytes(&turns.dir, DREAMS, cancel)?.unwrap_or_default();
        let mut dreams = Self::default();
        if bytes.is_empty() {
            return Ok(dreams);
        }
        let there: HashSet<_> = turns.ids().collect();
        for line in lines(&bytes) {
            cancel.check()?;
            dreams.add(line, &there)?;
        }
        Ok(dreams)
    }

    fn add(&mut self, line: &[u8], there: &HashSet<&str>) -> Result<(), StoreError> {
        let mut plain = String::new();
        let record = Record::read(line, &mut plain)?;
        let Some(mode) = record.mode() else {
            return Ok(());
        };
        let card = record.card(mode)?;
        let Record {
            id: key,
            agent_id,
            owner_user_id,
            at_ms,
            source_from_ms,
            source_turn_ids,
            patterns,
            ..
        } = record;
        let sources = if mode == "light" {
            source_turn_ids.unwrap_or_default()
        } else {
            members(&key, patterns)
        };
        let at = self.all.len();
        if mode == "light"
            && (sources.is_empty() || !sources.iter().all(|id| there.contains(&**id)))
        {
            self.loose.push(at);
        }
        let (made, names) = (at_ms.unwrap_or(f64::NEG_INFINITY), !sources.is_empty());
        let day = made - DAY_MS;
        let from = source_from_ms.filter(|_| names);
        self.all.push(Dream {
            card,
            agent: agent_id.0.into_owned(),
            owner: owner_user_id.0.into_owned(),
            time: (from.map_or(day, |from| from.min(day)), made),
            names,
        });
        for source in sources {
            if let Some(dreams) = self.by_source.get_mut(&*source) {
                dreams.push(at);
            } else {
                self.by_source.insert(source.0.into_owned(), vec![at]);
            }
        }
        Ok(())
    }

    pub(super) const fn is_empty(&self) -> bool {
        self.all.is_empty()
    }
}

/// The whole lines. What follows the last line break is an append that was cut off.
fn lines(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    let end = bytes.iter().rposition(|byte| *byte == b'\n').unwrap_or(0);
    let lines = bytes[..end].split(|byte| *byte == b'\n');
    lines.filter(|line| !line.trim_ascii().is_empty())
}

/// What the dreams with these cards told, as their records keep it.
pub(super) fn told(
    dir: &TrustedDirectory,
    cards: &HashSet<String>,
    cancel: &Cancel,
) -> Result<Vec<Told>, EngineError> {
    let bytes = journal_io::bytes(dir, DREAMS, cancel)?.unwrap_or_default();
    let mut told = Vec::new();
    for line in lines(&bytes) {
        cancel.check()?;
        let mut plain = String::new();
        let record = Record::read(line, &mut plain)?;
        let Some(mode) = record.mode() else {
            continue;
        };
        if !cards.contains(&record.card(mode)?) {
            continue;
        }
        let line = std::str::from_utf8(line).map_err(|_| StoreError::Corrupt)?;
        let row = parse_json(line).map_err(|_| StoreError::Corrupt)?;
        // A REM dream without a narrative wrote nothing.
        if let Some(Json::String(narrative)) = field(&row, "narrative") {
            told.push(Told {
                light: mode == "light",
                run_key: record.id.0.into_owned(),
                narrative: narrative.to_utf8_lossy(),
                at_ms: record.at_ms.unwrap_or_default() as i64,
                agent: record.agent_id.0.into_owned(),
                owner: record.owner_user_id.0.into_owned(),
            });
        }
    }
    Ok(told)
}

/// Borrowed from the line, unless something in it is escaped: a path on Windows is.
#[derive(Default, Deserialize)]
struct Text<'a>(#[serde(borrow)] Cow<'a, str>);
impl Deref for Text<'_> {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}

/// What matters here of a line of the dream journal.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Record<'a> {
    #[serde(borrow)]
    id: Text<'a>,
    #[serde(borrow, rename = "type")]
    kind: Text<'a>,
    #[serde(borrow)]
    agent_id: Text<'a>,
    #[serde(borrow)]
    owner_user_id: Text<'a>,
    #[serde(borrow)]
    workspace_key: Text<'a>,
    at_ms: Option<f64>,
    source_from_ms: Option<f64>,
    #[serde(borrow)]
    source_turn_ids: Option<Vec<Text<'a>>>,
    #[serde(borrow)]
    patterns: Vec<Pattern<'a>>,
}
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Pattern<'a> {
    #[serde(borrow)]
    id: Text<'a>,
    #[serde(borrow)]
    member_ids: Vec<Text<'a>>,
}

impl<'a> Record<'a> {
    /// `forget` waits for this: the narratives, which are most of the file, are passed over.
    /// What is not plain JSON goes the long way round, as every reader of a journal does.
    fn read(line: &'a [u8], plain: &'a mut String) -> Result<Self, StoreError> {
        if let Ok(record) = serde_json::from_slice(line) {
            return Ok(record);
        }
        let line = std::str::from_utf8(line).map_err(|_| StoreError::Corrupt)?;
        let row = parse_json(line).map_err(|_| StoreError::Corrupt)?;
        *plain = plain_record(&row);
        serde_json::from_str(plain).map_err(|_| StoreError::Corrupt)
    }
    /// `None` for a record of the Node plugin, which gives its records and cards IDs of their
    /// own.
    fn mode(&self) -> Option<&'static str> {
        match &*self.kind {
            "light_dream" if self.id.starts_with("light-") => Some("light"),
            "rem_dream" if self.id.starts_with("rem-") => Some("rem"),
            _ => None,
        }
    }
    fn card(&self, mode: &str) -> Result<String, StoreError> {
        let (agent, owner) = (&self.agent_id, &self.owner_user_id);
        dream_memory::card_id(mode, &self.id, agent, owner, &self.workspace_key)
    }
}

/// The cards of the patterns that this dream found. The record also holds patterns of earlier
/// weeks, which it only carries forward.
fn members<'a>(key: &str, patterns: Vec<Pattern<'a>>) -> Vec<Text<'a>> {
    let own = |id: &str| {
        let rest = id.strip_prefix(key);
        rest.is_some_and(|rest| rest.starts_with('-'))
    };
    let patterns = patterns.into_iter().filter(|pattern| own(&pattern.id));
    patterns.flat_map(|pattern| pattern.member_ids).collect()
}

/// A record that [`Record`] does not read as it stands, with nothing in it that it cannot.
fn plain_record(row: &Json) -> String {
    let texts = |row: &Json, key: &str| -> Vec<String> {
        let texts = list(row, key).iter();
        texts.map(|value| string(value).to_utf8_lossy()).collect()
    };
    let patterns: Vec<_> = list(row, "patterns")
        .iter()
        .map(|pattern| json!({"id":name(pattern, "id"),"memberIds":texts(pattern, "memberIds")}))
        .collect();
    let time = |key: &str| field(row, key).map(date).filter(|at| at.is_finite());
    json!({"id":name(row, "id"),"type":name(row, "type"),"agentId":name(row, "agentId"),
        "ownerUserId":name(row, "ownerUserId"),"workspaceKey":name(row, "workspaceKey"),
        "atMs":time("atMs"),"sourceFromMs":time("sourceFromMs"),"sourceTurnIds":texts(row, "sourceTurnIds"),"patterns":patterns})
    .to_string()
}

/// When the forgotten messages were said.
enum When {
    Messages(Vec<f64>),
    /// The message is not known, but a card is made within a day after it.
    Cards(Vec<f64>),
    /// Nothing is known but that it was before this.
    Before(f64),
}
impl When {
    fn may_be_in(&self, dream: &Dream) -> bool {
        let (from, made) = dream.time;
        match self {
            Self::Messages(times) => times.iter().any(|at| (from..=made).contains(at)),
            Self::Cards(times) => times.iter().any(|at| (from..=made + DAY_MS).contains(at)),
            Self::Before(at) => made <= *at,
        }
    }
}

/// What is forgotten, as far as it matters to a dream.
pub(super) struct Cause<'a> {
    agent: &'a str,
    owner: String,
    cards: HashSet<String>,
    /// Those of `cards` that are dreams themselves.
    dreams: Vec<String>,
    turns: &'a BTreeSet<String>,
    when: When,
}
impl<'a> Cause<'a> {
    /// `cards` are the forgotten card and the ones it replaced or was merged from.
    pub(super) fn of_cards(
        cards: &[MemoryRow],
        agent: &'a str,
        turns: &'a BTreeSet<String>,
        journals: &[&Turns],
    ) -> Self {
        let is_dream = |card: &MemoryRow| card.memory_class == "dream";
        let said = said(journals, turns);
        let when = if said.is_empty() {
            let cards = cards.iter().filter(|card| !is_dream(card));
            When::Cards(cards.map(made_at).collect())
        } else {
            When::Messages(said)
        };
        Self {
            agent,
            owner: cards
                .first()
                .map(|card| card.owner_user_id.clone())
                .unwrap_or_default(),
            cards: cards.iter().map(|card| card.id.clone()).collect(),
            dreams: cards
                .iter()
                .filter(|card| is_dream(card))
                .map(|card| card.id.clone())
                .collect(),
            turns,
            when,
        }
    }
    /// The card is not in its table any more.
    pub(super) fn of_tombstone(
        row: &Json,
        agent: &'a str,
        turns: &'a BTreeSet<String>,
        journals: &[&Turns],
    ) -> Self {
        let card = name(row, "memoryId");
        let dream = name(row, "memoryClass") == "dream";
        let said = said(journals, turns);
        let when = if !said.is_empty() {
            When::Messages(said)
        } else if dream {
            When::Cards(Vec::new())
        } else {
            let at = field(row, "deletedAt").map_or(f64::INFINITY, date);
            When::Before(if at.is_finite() { at } else { f64::INFINITY })
        };
        Self {
            agent,
            owner: name(row, "ownerUserId"),
            cards: HashSet::from([card.clone()]),
            dreams: if dream { vec![card] } else { Vec::new() },
            turns,
            when,
        }
    }
}

fn made_at(card: &MemoryRow) -> f64 {
    let source = card.source_timestamp.as_f64().filter(|at| *at > 0.);
    source
        .or_else(|| card.created_at.as_f64())
        .unwrap_or_default()
}

/// When these turns were said, as far as they are in a journal.
fn said(journals: &[&Turns], ids: &BTreeSet<String>) -> Vec<f64> {
    if ids.is_empty() {
        return Vec::new();
    }
    let rows = journals.iter().flat_map(|turns| turns.rows.iter());
    rows.filter(|row| ids.contains(&name(row, "id")))
        .filter_map(|row| field(row, "createdAt").map(date))
        .filter(|at| at.is_finite())
        .collect()
}

/// The dreams that go, with what was made of them.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Taken {
    pub(super) cards: BTreeSet<String>,
    /// Some only because nobody knows when the message was said.
    pub(super) guessed: bool,
}

/// Names the cards that were corrected or merged from the given ones.
type MadeOf<'a> = dyn Fn(&[String]) -> Result<Vec<String>, StoreError> + 'a;

pub(super) fn taken(
    journals: &[&Dreams],
    cause: &Cause<'_>,
    cancel: &Cancel,
    made: &MadeOf<'_>,
) -> Result<Taken, EngineError> {
    let of = |id: &String| {
        let mut found = Vec::new();
        for dreams in journals {
            let dreams_of = dreams.by_source.get(id).into_iter().flatten();
            found.extend(dreams_of.map(|at| dreams.all[*at].card.clone()));
        }
        found
    };
    let mut result = Taken::default();
    let mut next: Vec<String> = cause.cards.iter().chain(cause.turns).flat_map(of).collect();
    for dreams in journals {
        for dream in dreams.loose.iter().map(|at| &dreams.all[*at]) {
            // Of the messages it names the forgotten ones are known.
            let named = dream.names && !cause.turns.is_empty();
            if !named
                && dream.agent == cause.agent
                && (cause.owner.is_empty() || dream.owner == cause.owner)
                && cause.when.may_be_in(dream)
            {
                result.guessed |= matches!(cause.when, When::Before(_));
                next.push(dream.card.clone());
            }
        }
    }
    next.extend(cause.dreams.iter().cloned());
    // Each card once: two cards can name each other.
    let mut seen = HashSet::new();
    loop {
        cancel.check()?;
        next.retain(|id| seen.insert(id.clone()));
        if next.is_empty() {
            break;
        }
        let from = std::mem::take(&mut next);
        next.extend(from.iter().flat_map(of));
        next.extend(made(&from)?);
        let others = from.into_iter().filter(|id| !cause.cards.contains(id));
        result.cards.extend(others);
    }
    Ok(result)
}

/// The cards of this table that were corrected or merged from the given ones.
pub(super) fn made_in<'a>(
    store: Option<&'a Store>,
) -> impl Fn(&[String]) -> Result<Vec<String>, StoreError> + 'a {
    move |ids| store.map_or(Ok(Vec::new()), |store| store.made_of(ids))
}

#[cfg(test)]
#[path = "forgotten_dreams_tests.rs"]
mod tests;
