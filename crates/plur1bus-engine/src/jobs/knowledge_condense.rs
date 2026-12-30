//! Keeps what recall reads of a person's `KNOWLEDGE.md` within bounds.
//!
//! From 85 % of the capacity on a model is asked for shorter texts in place of the oldest copies, a few at
//! a time, until about 60 % are reached. The file stays as it is: the texts go beside it
//! ([`crate::ops::condensed`]), and recall shows the copies again wherever one of them does not fit.
//!
//! An answer counts as a whole or not at all. If a note is missing in it, if a text does not tell what its
//! notes tell, if it was cut off or the model declined, nothing of it is kept, and only its kind is on
//! record. One model is asked: after a failure or a timeout the notes go to no other.
use super::{
    lance_scope::LanceScope,
    llm::{CompleteFor, JobCompletion},
    registry::JobContext,
};
use crate::{
    capture::merge_safety::{extract_terms, SalientTerms},
    context::RequestContext,
    contract::{
        Cancel, EngineError, HostError, LlmParams, LlmResult, Message, MessageRole, StoreError,
    },
    ops::condensed::{Condensed, Place, Refused, Source, Text, Whole},
    recall::{
        knowledge::private_key,
        lifecycle::is_recall_entry_live,
        origin::sensitivity::{rule_word, SensitivityColumns},
        tombstone_mask::TombstoneMask,
    },
    rpc::diagnostics::degraded,
    store::Store,
    text::js::JsString,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    path::Path,
    time::{Duration, Instant},
};

const SYSTEM: &str = include_str!("prompts/templates/knowledge-condense.v1.txt");

/// What an answer of 32,000 tokens holds, less a reserve, in characters of the cards' texts. A test fills a
/// smaller file.
const CAPACITY: usize = if cfg!(test) { 10_000 } else { 50_000 };
pub(crate) const LIMIT: usize = CAPACITY / 100 * 85;
pub(crate) const GOAL: usize = CAPACITY / 100 * 60;
/// One request holds so few notes that its answer is whole and comes in time.
const NOTES: usize = 8;
const BATCH: usize = 2_000;
/// Recall shows 60 words of a section, and the mark of the quote is one of them. So a text is shown whole.
const WORDS: usize = 55;
/// Of a note longer than this too much would be missing in so few words.
const LONGEST: usize = 600;
/// How often a copy may be part of a request whose answer was not good enough.
const TIMES: u8 = 2;
const IN_A_ROW: usize = 3;
/// How long the host has for an answer, and how long it is left alone after it gave none.
const ANSWER: Duration = Duration::from_secs(30);
pub(crate) const PAUSE_MS: i64 = 3_600_000;

/// What a run did, for its ledger.
#[derive(Debug, Default)]
pub(super) struct Done {
    /// Copies a new text stands for.
    pub copies: usize,
    pub requests: usize,
    pub discarded: usize,
    /// Why it ended above the goal, or what the last answer was discarded for.
    pub reason: Option<String>,
}

pub(super) struct Condensing<'a> {
    pub scope: &'a LanceScope,
    pub base: &'a Path,
    pub completion: Option<&'a CompleteFor>,
    pub context: &'a JobContext,
    pub config: &'a Value,
    /// No model is asked after that. The next run goes on.
    pub until: Instant,
    /// Whether the job may still go on: the consent, the policy and the configuration are as they were.
    pub check: &'a dyn Fn() -> Result<(), EngineError>,
}

impl Condensing<'_> {
    pub(super) fn run(&self, cancel: &Cancel) -> Result<Done, EngineError> {
        let mut done = Done::default();
        let ended = self.go(&mut done, cancel);
        cancel.check()?;
        // The promotion stands, and whoever reads the file sees every copy, as before.
        let why = ended.unwrap_or_else(|_| Some("not-written".into()));
        done.reason = why.map(|why| format!("condense:{why}"));
        Ok(done)
    }

    fn go(&self, done: &mut Done, cancel: &Cancel) -> Result<Option<String>, EngineError> {
        let authority = self.context.authority()?;
        let request = authority.request();
        let host = self.scope.operations.host_handle();
        let key = private_key(request).ok_or(StoreError::InvalidInput)?;
        let mut place = match Place::open(self.base, &key, request.agent_id.as_str(), cancel) {
            Ok(Some(place)) => place,
            Ok(None) => return Ok(None),
            Err(_) => {
                cancel.check()?;
                degraded("knowledge", "condensed-unreadable");
                return Ok(Some("unreadable".into()));
            }
        };
        // Most files are far below the limit, and no card has to be read for them.
        let all = place.copies.iter().map(|copy| length(&copy.text));
        if !place.condensed.under_way && all.sum::<usize>() < LIMIT {
            return Ok(None);
        }
        let store = self.scope.stores.existing_private(request)?;
        let workspace = host.workspace_dir(&request.agent_id)?;
        let (Some(store), Some(workspace)) = (store, workspace) else {
            return Ok(None);
        };
        let now = || host.now_ms();
        let there = living(&store, self.base, request, now(), &place.copies)?;
        let secret = confidential(&store, &place.copies)?;
        let (mut in_a_row, mut last) = (0, None);
        loop {
            let read = Read::of(&place.copies, &place.condensed.texts, &there);
            let mut next = place.condensed.clone();
            let limit = if next.under_way { GOAL } else { LIMIT - 1 };
            if read.size <= limit {
                if next.under_way {
                    next.under_way = false;
                    self.keep(&mut place, next, &[], &workspace, cancel, &|| Ok(()))?;
                }
                return Ok(last);
            }
            let notes = read.next(&next.refused, &secret);
            if notes.is_empty() {
                if read.size < LIMIT {
                    return Ok(last);
                }
                degraded("knowledge", "over-capacity");
                return Ok(last.or(Some("nothing-left".into())));
            }
            if now() < next.not_before {
                return Ok(Some("waiting".into()));
            }
            let settings = &self.config["schicht15"];
            let route = JobCompletion::resolve(
                authority,
                self.completion,
                host.clone(),
                self.config,
                "schicht15",
                settings,
            );
            let Some(route) = route.filter(JobCompletion::names_one_model) else {
                degraded("knowledge", "condense-needs-one-model");
                return Ok(Some("no-single-model".into()));
            };
            if Instant::now() >= self.until {
                return Ok(last.or(Some("unfinished".into())));
            }
            (self.check)()?;
            next.under_way = true;
            next.refused.retain(|one| there.contains(&one.copy));
            let (params, room) = ask(&notes);
            let limited = cancel.limited_to(Instant::now() + ANSWER);
            done.requests += 1;
            let answer = route.complete_told(params, &limited);
            cancel.check()?;
            let (answer, stop) = match answer {
                Ok(answer) => answer,
                Err(error) => {
                    self.context.note_answer(route.route_model(), None)?;
                    degraded("knowledge", "condense-no-answer");
                    next.not_before = now().saturating_add(PAUSE_MS);
                    self.keep(&mut place, next, &[], &workspace, cancel, &|| Ok(()))?;
                    return Ok(Some(no_answer(&error, &limited).into()));
                }
            };
            let model = answer.model.as_deref().or(route.route_model());
            self.context.note_answer(model, answer.usage.as_ref())?;
            point("answered");
            let sources: Vec<_> = notes.iter().map(|note| note.source.clone()).collect();
            match judge(&answer, stop.as_deref(), room, &notes) {
                Ok(texts) => {
                    let stands = |text: &Text| text.sources.iter().all(|one| there.contains(one));
                    next.texts.retain(stands);
                    next.texts.extend(texts);
                    let unchanged = || -> Result<(), EngineError> {
                        let there = living(&store, self.base, request, now(), &notes)?;
                        let all = there.len() == notes.len();
                        all.then_some(()).ok_or(StoreError::Unavailable.into())
                    };
                    self.keep(&mut place, next, &sources, &workspace, cancel, &unchanged)?;
                    point("written");
                    done.copies += sources.len();
                    in_a_row = 0;
                }
                Err(kind) => {
                    degraded("knowledge", kind.reported());
                    done.discarded += 1;
                    in_a_row += 1;
                    last = Some(kind.told(stop.as_deref()));
                    for copy in sources {
                        refuse(&mut next.refused, copy);
                    }
                    self.keep(&mut place, next, &[], &workspace, cancel, &|| Ok(()))?;
                    if in_a_row == IN_A_ROW {
                        return Ok(last);
                    }
                }
            }
        }
    }

    /// Write it while nothing can be forgotten, corrected or promoted.
    fn keep(
        &self,
        place: &mut Place,
        next: Condensed,
        used: &[Source],
        workspace: &Path,
        cancel: &Cancel,
        unchanged: &dyn Fn() -> Result<(), EngineError>,
    ) -> Result<(), EngineError> {
        let _mutation = self.scope.operations.mutation()?;
        let by = (workspace, self.context.agent.as_str());
        place.write(next, used, by, cancel, &|| {
            (self.check)()?;
            unchanged()
        })
    }
}

fn length(text: &str) -> usize {
    text.chars().count()
}

/// Those of these copies whose card still says the same and is this person's.
fn living(
    store: &Store,
    base: &Path,
    request: &RequestContext,
    now: i64,
    copies: &[Whole],
) -> Result<HashSet<Source>, EngineError> {
    let ids: Vec<_> = copies.iter().map(|copy| copy.source.id.as_str()).collect();
    let (cards, forgotten) = (store.get_many(&ids)?, TombstoneMask::new(base));
    let mut living = HashSet::new();
    for copy in copies {
        let Some(card) = cards.get(&copy.source.id) else {
            continue;
        };
        let theirs = card.scope == "agent-private" && LanceScope::owns_agent_row(card, request);
        let same = theirs && card.text == copy.text && is_recall_entry_live(card, now, None);
        if same && !forgotten.masks(card)? {
            living.insert(copy.source.clone());
        }
    }
    Ok(living)
}

/// The cards among them that go to no model, because they are confidential.
fn confidential(store: &Store, copies: &[Whole]) -> Result<HashSet<String>, EngineError> {
    let ids: Vec<_> = copies.iter().map(|copy| copy.source.id.as_str()).collect();
    let strict = |row: &&Value| {
        let says = |name: &str| rule_word(row[name].as_str().unwrap_or("")) == "confidential";
        SensitivityColumns::from_json_row(row).strict() || says("text") || says("summary")
    };
    let rows = store.versions(&ids)?;
    let ids = rows
        .iter()
        .filter(strict)
        .filter_map(|row| row["id"].as_str());
    Ok(ids.map(str::to_owned).collect())
}

/// What recall reads of the file: the texts that stand, and the copies no text stands for.
struct Read<'a> {
    open: Vec<&'a Whole>,
    size: usize,
}

impl<'a> Read<'a> {
    fn of(copies: &'a [Whole], texts: &[Text], living: &HashSet<Source>) -> Self {
        let there: HashSet<_> = copies
            .iter()
            .map(|copy| &copy.source)
            .filter(|one| living.contains(*one))
            .collect();
        let mut stood_for: HashSet<&Source> = HashSet::new();
        let mut size = 0;
        for text in texts {
            let stands = |one: &Source| there.contains(one) && !stood_for.contains(one);
            if text.sources.iter().all(stands) {
                stood_for.extend(&text.sources);
                size += length(&text.text);
            }
        }
        let alone =
            |copy: &&Whole| there.contains(&copy.source) && !stood_for.contains(&copy.source);
        let open: Vec<_> = copies.iter().filter(alone).collect();
        size += open.iter().map(|copy| length(&copy.text)).sum::<usize>();
        Self { open, size }
    }

    /// The oldest copies a request can hold. What was asked for in vain before comes last, and then in
    /// smaller company.
    fn next(&self, refused: &[Refused], secret: &HashSet<String>) -> Vec<Whole> {
        let times = |copy: &Whole| {
            let before = refused.iter().find(|one| one.copy == copy.source);
            before.map_or(0, |one| one.times)
        };
        let mut open = self.open.clone();
        open.retain(|copy| {
            let fits = times(copy) < TIMES && length(&copy.text) <= LONGEST;
            fits && !secret.contains(&copy.source.id)
        });
        open.sort_by_key(|copy| times(copy));
        let mut notes: Vec<Whole> = Vec::new();
        let mut size = 0;
        for copy in open {
            let company = usize::from(times(copy)) + 1;
            let other = notes.first().is_some_and(|one| times(one) != times(copy));
            let grown = size + length(&copy.text);
            if other || notes.len() == NOTES / company || grown > BATCH / company {
                break;
            }
            // A text that says next to nothing cannot be looked for in an answer.
            if Said::by(&copy.text).is_some_and(|said| said.terms.content_terms.len() > 1) {
                notes.push(copy.clone());
                size = grown;
            }
        }
        notes
    }
}

/// What the model gets: the texts of the cards as data. And how many tokens its answer may have.
fn ask(notes: &[Whole]) -> (LlmParams, u64) {
    let size = notes.iter().map(|note| length(&note.text)).sum::<usize>();
    let room = tokens(size, notes.len());
    let notes = notes.iter().enumerate();
    let notes: Vec<_> = notes
        .map(|(at, note)| json!({"note":at + 1,"text":note.text}))
        .collect();
    let notes = json!({"characters":size * 6 / 10,"notes":notes}).to_string();
    let message = |role, content| Message { role, content };
    let params = LlmParams {
        messages: vec![
            message(MessageRole::System, SYSTEM.trim_end().to_owned()),
            message(MessageRole::User, notes),
        ],
        model: None,
        temperature: serde_json::Number::from_f64(0.),
        max_tokens: Some(room.into()),
    };
    (params, room)
}

/// A token holds 1.9 characters of German text with umlauts and punctuation, as measured. There is room
/// for all of the notes, so an answer that shortened nothing is told from one that was cut off.
fn tokens(size: usize, notes: usize) -> u64 {
    const RESERVE: usize = 300;
    let characters = size + notes * 40;
    ((characters * 115).div_ceil(190) + RESERVE) as u64
}

/// Why an answer is not kept.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Refusal,
    Length,
    Unreadable,
    NoteMissing,
    FactMissing,
    FactAdded,
    TooLong,
    NotShorter,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Refusal => "refusal",
            Self::Length => "length",
            Self::Unreadable => "unreadable-answer",
            Self::NoteMissing => "note-missing",
            Self::FactMissing => "fact-missing",
            Self::FactAdded => "fact-added",
            Self::TooLong => "too-long",
            Self::NotShorter => "not-shorter",
        }
    }

    fn reported(self) -> &'static str {
        match self {
            Self::Refusal => "condense-refused",
            _ => "condense-discarded",
        }
    }

    /// For the ledger, with the reason the route gave for the end of the answer. Never a word of it.
    fn told(self, stop: Option<&str>) -> String {
        let plain = |byte: u8| byte.is_ascii_lowercase() || byte == b'_' || byte == b'-';
        match stop {
            None | Some("stop" | "end_turn") => self.as_str().to_owned(),
            Some(stop) if stop.len() <= 32 && stop.bytes().all(plain) => {
                format!("{}:{stop}", self.as_str())
            }
            Some(_) => format!("{}:unknown", self.as_str()),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    texts: Vec<Piece>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Piece {
    notes: Vec<usize>,
    text: String,
}

/// The texts of an answer, if it is whole and each of them tells what its notes tell.
fn judge(
    answer: &LlmResult,
    stop: Option<&str>,
    room: u64,
    notes: &[Whole],
) -> Result<Vec<Text>, Kind> {
    if matches!(stop, Some("refusal" | "content_filter")) {
        return Err(Kind::Refusal);
    }
    // Not every route says why an answer ended. One that used up its room was cut off.
    let usage = answer.usage.as_ref();
    let used = usage.and_then(|usage| usage.output_tokens.as_ref()?.as_u64());
    let full = used.is_some_and(|used| used.saturating_mul(100) >= room * 98);
    if full || matches!(stop, Some("length" | "max_tokens")) {
        return Err(Kind::Length);
    }
    let text = unfenced(&answer.text);
    let Ok(Answer { texts }) = serde_json::from_str::<Answer>(text) else {
        return Err(if declines(text) {
            Kind::Refusal
        } else {
            Kind::Unreadable
        });
    };
    let mut seen = vec![false; notes.len()];
    for at in texts.iter().flat_map(|piece| &piece.notes) {
        match at.checked_sub(1).and_then(|at| seen.get_mut(at)) {
            Some(seen) if !*seen => *seen = true,
            _ => return Err(Kind::NoteMissing),
        }
    }
    if seen.contains(&false) {
        return Err(Kind::NoteMissing);
    }
    let made = texts.iter().map(|piece| {
        let used: Vec<_> = piece.notes.iter().map(|at| &notes[at - 1]).collect();
        made_of(&piece.text, &used)
    });
    let made: Vec<_> = made.collect::<Result<_, _>>()?;
    let before = notes.iter().map(|note| length(&note.text)).sum::<usize>();
    let after = made.iter().map(|text| length(&text.text)).sum::<usize>();
    if after * 100 > before * 90 {
        return Err(Kind::NotShorter);
    }
    Ok(made)
}

/// One text of an answer, if everything these notes tell is in it and nothing they do not.
fn made_of(text: &str, notes: &[&Whole]) -> Result<Text, Kind> {
    let words: Vec<_> = text.split_whitespace().collect();
    let newest = notes.iter().map(|note| &note.date).max();
    let Some(date) = newest.filter(|_| !words.is_empty()) else {
        return Err(Kind::Unreadable);
    };
    let text = words.join(" ");
    if declines(&text) && !notes.iter().any(|note| declines(&note.text)) {
        return Err(Kind::Refusal);
    }
    if words.len() > WORDS {
        return Err(Kind::TooLong);
    }
    let said = Said::by(&text).ok_or(Kind::Unreadable)?;
    let (mut numbers, mut denials) = (HashSet::new(), 0);
    for note in notes {
        let note = Said::by(&note.text).ok_or(Kind::Unreadable)?;
        if !said.tells(&note) {
            return Err(Kind::FactMissing);
        }
        denials += note.denials;
        numbers.extend(note.numbers);
    }
    if !said.numbers.is_subset(&numbers) || said.denials > denials {
        return Err(Kind::FactAdded);
    }
    Ok(Text {
        date: date.clone(),
        text,
        sources: notes.iter().map(|note| note.source.clone()).collect(),
    })
}

/// What can be looked for in another wording.
struct Said {
    terms: SalientTerms,
    numbers: HashSet<String>,
    /// How often it says that something is not so.
    denials: usize,
}

impl Said {
    fn by(text: &str) -> Option<Self> {
        let terms = extract_terms(&JsString::from(text)).ok()?;
        Some(Self {
            terms,
            numbers: numbers(text),
            denials: denials(text),
        })
    }

    /// Every number, every "not", every product and an "earlier" of a note have to be there, and two of
    /// three of its words: a shorter wording leaves some of them out.
    fn tells(&self, note: &Self) -> bool {
        let products = |of: &SalientTerms| [of.technologies.clone(), of.databases.clone()].concat();
        let (mine, theirs) = (&self.terms, &note.terms);
        let mut words = theirs.content_terms.clone();
        words.retain(|word| mine.content_terms.contains(word));
        let named = products(mine);
        note.numbers.is_subset(&self.numbers)
            && products(theirs).iter().all(|one| named.contains(one))
            && self.denials >= note.denials
            && (mine.has_temporal_marker || !theirs.has_temporal_marker)
            && words.len() * 3 >= theirs.content_terms.len() * 2
    }
}

fn denials(text: &str) -> usize {
    const WRITTEN: [&str; 22] = [
        "nicht", "nichts", "kein", "keine", "keinen", "keinem", "keiner", "keines", "nie",
        "niemals", "niemand", "ohne", "weder", "no", "not", "none", "nothing", "nobody", "never",
        "neither", "without", "cannot",
    ];
    let words = text.split_whitespace().map(|word| {
        let word = word.trim_matches(|c: char| !c.is_alphanumeric());
        word.to_lowercase().replace('\u{2019}', "'")
    });
    let denies = |word: &String| WRITTEN.contains(&word.as_str()) || word.ends_with("n't");
    words.filter(denies).count()
}

/// Every run of digits, and the numbers up to twelve that are written out.
fn numbers(text: &str) -> HashSet<String> {
    const WRITTEN: [[&str; 11]; 2] = [
        [
            "zwei", "drei", "vier", "fünf", "sechs", "sieben", "acht", "neun", "zehn", "elf",
            "zwölf",
        ],
        [
            "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven",
            "twelve",
        ],
    ];
    let digits = text.split(|c: char| !c.is_numeric());
    let digits = digits.filter(|run| !run.is_empty()).map(str::to_owned);
    let words = text.split(|c: char| !c.is_alphabetic()).filter_map(|word| {
        let word = word.to_lowercase();
        let at = WRITTEN
            .iter()
            .find_map(|all| all.iter().position(|one| *one == word));
        at.map(|at| (at + 2).to_string())
    });
    digits.chain(words).collect()
}

/// Without the fence some models put around everything.
fn unfenced(text: &str) -> &str {
    let text = text.trim();
    let inner = text
        .strip_prefix("```")
        .and_then(|text| text.strip_suffix("```"));
    let inner = inner.and_then(|text| text.split_once('\n'));
    inner.map_or(text, |(_, inner)| inner.trim())
}

/// How somebody begins who declines or asks back.
fn declines(text: &str) -> bool {
    const OPENINGS: [&str; 20] = [
        "i can't",
        "i cannot",
        "i can not",
        "i won't",
        "i'm sorry",
        "i am sorry",
        "i'm unable",
        "i am unable",
        "i'm not able",
        "i am not able",
        "i apologize",
        "i apologise",
        "sorry",
        "unfortunately",
        "ich kann",
        "ich darf",
        "ich bin nicht in der lage",
        "leider",
        "entschuldigung",
        "es tut mir leid",
    ];
    let start = text.trim_start_matches(|c: char| !c.is_alphanumeric());
    let start: String = start.chars().take(40).collect();
    let start = start.to_lowercase().replace('\u{2019}', "'");
    OPENINGS.iter().any(|opening| {
        let rest = start.strip_prefix(opening);
        rest.is_some_and(|rest| !rest.starts_with(char::is_alphanumeric))
    })
}

/// Why there is no answer. The notes go to no other model whatever it was.
fn no_answer(error: &HostError, limited: &Cancel) -> &'static str {
    match error {
        _ if limited.is_cancelled() => "timeout",
        HostError::Denied => "denied",
        HostError::Unavailable => "unavailable",
        HostError::InvalidResponse => "invalid-response",
        HostError::Cancelled(_) => "cancelled",
        HostError::Failed => "failed",
    }
}

fn refuse(refused: &mut Vec<Refused>, copy: Source) {
    match refused.iter_mut().find(|one| one.copy == copy) {
        Some(before) => before.times = before.times.saturating_add(1),
        None => refused.push(Refused { copy, times: 1 }),
    }
}

/// Where a test ends the process.
fn point(at: &str) {
    #[cfg(test)]
    if std::env::var("PLUR1BUS_RX_CONDENSE_CRASH").is_ok_and(|wanted| wanted == at) {
        std::process::abort();
    }
    let _ = at;
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "synthetic fixture failures are fatal")]
mod tests {
    use super::*;
    use crate::contract::LlmResultUsage;

    fn note(at: usize, text: &str) -> Whole {
        Whole {
            source: Source {
                id: at.to_string(),
                copy: format!("copy {at}"),
            },
            date: format!("2026-01-1{at}"),
            text: text.into(),
        }
    }

    fn notes(texts: &[&str]) -> Vec<Whole> {
        let texts = texts.iter().enumerate();
        texts.map(|(at, text)| note(at + 1, text)).collect()
    }

    fn answer(text: &str) -> LlmResult {
        LlmResult {
            text: text.into(),
            model: None,
            usage: None,
        }
    }

    fn judged(notes: &[Whole], text: &str) -> Result<Vec<Text>, Kind> {
        judge(&answer(text), None, 1_000, notes)
    }

    /// An answer that gives the only note this wording.
    fn worded(note: &str, wording: &str) -> Result<Vec<Text>, Kind> {
        let text = json!({"texts":[{"notes":[1],"text":wording}]}).to_string();
        judged(&notes(&[note]), &text)
    }

    #[test]
    fn a_text_stands_for_its_notes_and_has_the_newest_day_of_them() {
        let notes = notes(&[
            "The user said that the larch by the gate was planted in 1987, back in the day.",
            "The user mentioned that the bench by the gate is painted red these days.",
            "It was said that the larch by the gate, planted in 1987, is a very tall tree.",
        ]);
        let text = r#"{"texts":[
            {"notes":[3,1],"text":"User said: larch by the gate, planted 1987,\n very tall tree, back day."},
            {"notes":[2],"text":"User mentioned: bench by gate painted red."}
        ]}"#;
        for text in [text.to_owned(), format!("```json\n{text}\n```\n")] {
            let made = judged(&notes, &text).unwrap();
            let of = |at: usize| notes[at - 1].source.clone();
            assert_eq!(made.len(), 2);
            assert_eq!(made[0].sources, [of(3), of(1)]);
            assert_eq!(made[0].date, "2026-01-13");
            let one = "User said: larch by the gate, planted 1987, very tall tree, back day.";
            assert_eq!(made[0].text, one);
            assert_eq!(made[1].sources, [of(2)]);
        }
    }

    #[test]
    fn an_answer_counts_only_if_every_note_is_in_it_once() {
        let notes = notes(&[
            "The larch by the northern gate is the tallest tree of the garden.",
            "The bench by the southern gate is the oldest seat of the garden.",
        ]);
        let first = "Larch by northern gate: tallest tree of garden.";
        let second = "Bench by southern gate: oldest seat of garden.";
        let of = |pieces: Value| judged(&notes, &json!({"texts":pieces}).to_string());
        assert!(of(json!([{"notes":[1],"text":first},{"notes":[2],"text":second}])).is_ok());
        for pieces in [
            json!([]),
            json!([{"notes":[1],"text":first}]),
            json!([{"notes":[1],"text":first},{"notes":[1],"text":first},{"notes":[2],"text":second}]),
            json!([{"notes":[1],"text":first},{"notes":[2,3],"text":second}]),
            json!([{"notes":[0,1],"text":first},{"notes":[2],"text":second}]),
        ] {
            assert_eq!(of(pieces.clone()), Err(Kind::NoteMissing), "{pieces}");
        }
        // Named but not told, or told under another number.
        for pieces in [
            json!([{"notes":[1,2],"text":first}]),
            json!([{"notes":[1],"text":second},{"notes":[2],"text":first}]),
        ] {
            assert_eq!(of(pieces.clone()), Err(Kind::FactMissing), "{pieces}");
        }
    }

    #[test]
    fn a_wording_neither_loses_nor_adds_a_fact() {
        let missing = Err(Kind::FactMissing);
        let added = Err(Kind::FactAdded);
        for (note, wording, expected) in [
            (
                "Der Nutzer isst laut eigener Aussage keinen Fisch.",
                "Nutzer isst laut Aussage Fisch.",
                &missing,
            ),
            (
                "Der Nutzer isst laut eigener Aussage gern Fisch.",
                "Nutzer isst laut Aussage keinen Fisch.",
                &added,
            ),
            (
                "The user really doesn\u{2019}t like olives at all.",
                "User likes olives at all, really.",
                &missing,
            ),
            (
                "The user drinks no coffee and no tea in the evening.",
                "User drinks no coffee, tea evening.",
                &missing,
            ),
            (
                "Die Garage ist 90km vom Haus der Familie entfernt.",
                "Garage vom Haus der Familie entfernt.",
                &missing,
            ),
            (
                "Der Nutzer hat nach eigenen Angaben drei Katzen.",
                "Nutzer hat nach eigenen Angaben Katzen.",
                &missing,
            ),
            (
                "Der Nutzer hat nach eigenen Angaben einige Katzen.",
                "Nutzer hat nach Angaben 3 Katzen, eigenen.",
                &added,
            ),
            (
                "Die Rechnung vom 13.01.2026 ist bereits bezahlt.",
                "Rechnung vom 13.01.2025 ist bezahlt.",
                &missing,
            ),
            (
                "Der Nutzer wohnte fr\u{fc}her in einem Haus am Hafen.",
                "Nutzer wohnte in Haus am Hafen.",
                &missing,
            ),
            (
                "The service stores its data in Postgres, not elsewhere.",
                "Service stores data, not elsewhere.",
                &missing,
            ),
        ] {
            assert_eq!(&worded(note, wording), expected, "{note} / {wording}");
        }
        for (note, wording) in [
            (
                "Der Nutzer hat nach eigenen Angaben drei Katzen.",
                "Nutzer hat 3 Katzen (eigenen Angaben).",
            ),
            (
                "Der Nutzer isst laut eigener Aussage keinen Fisch.",
                "Nutzer isst laut Aussage keinen Fisch.",
            ),
        ] {
            assert!(worded(note, wording).is_ok(), "{note} / {wording}");
        }
    }

    #[test]
    fn a_text_is_shorter_and_fits_what_recall_shows_of_it() {
        let quote = format!("> {}", ["larch"; WORDS].join(" "));
        let shown = crate::text::legacy::text_utils::generate_summary(&quote, 60);
        assert_eq!(shown, quote);
        let note = "The larch by the northern gate is the tallest tree of the garden.";
        assert_eq!(worded(note, note), Err(Kind::NotShorter));
        let long = ["larch northern gate tallest tree garden"; 11].join(" ");
        assert_eq!(worded(note, &long), Err(Kind::TooLong));
        assert_eq!(worded(note, " \n"), Err(Kind::Unreadable));
    }

    #[test]
    fn a_model_that_declines_or_was_cut_off_is_told_from_one_that_answered() {
        let notes = notes(&["The larch by the northern gate is the tallest tree of the garden."]);
        let good =
            r#"{"texts":[{"notes":[1],"text":"Larch by northern gate: tallest tree, garden."}]}"#;
        assert!(judged(&notes, good).is_ok());
        for text in [
            "I'm sorry, but I can\u{2019}t help with that.",
            "**Leider** kann ich diese Notizen nicht zusammenfassen.",
            r#"{"texts":[{"notes":[1],"text":"I cannot shorten this note."}]}"#,
        ] {
            assert_eq!(judged(&notes, text), Err(Kind::Refusal), "{text}");
        }
        for text in ["", "{}", "Larch by the gate.", &good[..60]] {
            assert_eq!(judged(&notes, text), Err(Kind::Unreadable), "{text}");
        }
        for (stop, kind) in [
            ("refusal", Kind::Refusal),
            ("content_filter", Kind::Refusal),
            ("length", Kind::Length),
            ("max_tokens", Kind::Length),
        ] {
            assert_eq!(
                judge(&answer(good), Some(stop), 1_000, &notes),
                Err(kind),
                "{stop}"
            );
        }
        let used = |tokens: u64| {
            let mut answer = answer(good);
            answer.usage = Some(LlmResultUsage {
                input_tokens: None,
                output_tokens: Some(tokens.into()),
            });
            judge(&answer, Some("stop"), 1_000, &notes)
        };
        assert!(used(979).is_ok());
        assert_eq!(used(980), Err(Kind::Length));
        // A note may begin like that itself.
        let shy = "Leider ist die alte L\u{e4}rche am n\u{f6}rdlichen Tor im Herbst umgefallen.";
        let told = "Leider alte L\u{e4}rche am n\u{f6}rdlichen Tor im Herbst umgefallen.";
        assert!(worded(shy, told).is_ok());
    }

    #[test]
    fn the_ledger_gets_the_kind_and_the_end_of_an_answer_and_no_word_of_it() {
        assert_eq!(Kind::Length.told(Some("max_tokens")), "length:max_tokens");
        assert_eq!(Kind::NoteMissing.told(Some("stop")), "note-missing");
        assert_eq!(Kind::NoteMissing.told(None), "note-missing");
        for stop in ["The larch", "larch!", &"x".repeat(33)] {
            assert_eq!(
                Kind::Unreadable.told(Some(stop)),
                "unreadable-answer:unknown"
            );
        }
    }

    #[test]
    fn an_answer_has_room_for_all_of_its_notes() {
        assert_eq!(tokens(0, 0), 300);
        // 1.9 characters for a token, and a reserve of 15 percent.
        assert_eq!(tokens(1_900, 0), 1_150 + 300);
        assert!(tokens(BATCH, NOTES) > tokens(BATCH, 1));
        let notes = notes(&["The larch.", "The bench."]);
        let (params, room) = ask(&notes);
        assert_eq!(params.max_tokens.unwrap().as_u64(), Some(room));
        assert_eq!(room, tokens(20, 2));
        let asked: Value = serde_json::from_str(&params.messages[1].content).unwrap();
        assert_eq!(asked["characters"], 12);
        assert_eq!(asked["notes"][1], json!({"note":2,"text":"The bench."}));
    }

    #[test]
    fn what_was_refused_comes_last_and_then_not_at_all() {
        let mut texts = vec!["The larch by the gate is the tallest tree of the garden."; 20];
        texts[1] = "Yes.";
        let long = "larch ".repeat(120);
        texts[2] = &long;
        let copies = notes(&texts);
        let living: HashSet<_> = copies.iter().map(|copy| copy.source.clone()).collect();
        let read = Read::of(&copies, &[], &living);
        let secret = HashSet::from(["4".to_owned()]);
        let asked = |refused: &[Refused]| {
            let notes = read.next(refused, &secret);
            notes
                .iter()
                .map(|note| note.source.id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(asked(&[]), ["1", "5", "6", "7", "8", "9", "10", "11"]);
        let refused = |ids: &[usize], times| {
            let all = ids.iter().map(|id| Refused {
                copy: copies[id - 1].source.clone(),
                times,
            });
            all.collect::<Vec<_>>()
        };
        let first = refused(&[1, 5, 6, 7, 8, 9, 10, 11], 1);
        assert_eq!(
            asked(&first),
            ["12", "13", "14", "15", "16", "17", "18", "19"]
        );
        let every: Vec<_> = (1..=20).collect();
        assert_eq!(asked(&refused(&every, 1)), ["1", "5", "6", "7"]);
        assert!(asked(&refused(&every, 2)).is_empty());
    }
}
