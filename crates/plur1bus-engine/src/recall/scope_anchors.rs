//! Anchors of a question (Ü46, `recall.scopeDisambiguation`): a hit that names the same thing moves up a little.
//!
//! "The old server is in the basement" and "the new server is in the rack" have almost the same vector. What
//! tells the two apart stands in the question, and it is taken from there without a model:
//!
//! - an identifier (`GFH001`, `NAS`, `billing-api`, `10.0.0.5`) or a quoted term;
//! - a noun with what sets it apart (`old server`, which `der alte Server` in a card answers) or with its
//!   number (`Server 2`);
//! - a name (`Eva`, `Atlas`). A German noun with an article ("der Server") is what the question is about and
//!   not which one of them, unless the word is so long that it names one thing (`die Waschmaschine`).
//!
//! The hit with the most of them gets the whole bonus, the others their share of it. Where every hit would get the
//! same, nothing changes. Only scores change, of hits the search found and the ACL let through, before duplicates
//! are dropped and the list is cut. The weights and limits of the origin check come after it.

use super::merge::NamespaceResult;
use super::score::ScoreScale;
use super::words::{beginning, composed, fold, folded, inflects, words, Word};
use crate::text::analyzer::is_stopword;
use serde_json::{json, Value};

/// The plugin's bonus, on the scale of [`ScoreScale::Legacy`] and of the rerankers.
const BONUS: f64 = 0.06;
const MAX_BONUS: f64 = 0.25;
/// In a longer text, what stands behind this is not looked at, neither in the question nor in a card.
const QUESTION_BYTES: usize = 4_000;
const CARD_BYTES: usize = 16_000;
const MAX_ANCHORS: usize = 8;
/// From this length on a noun names one thing even with an article.
const SUBJECT_LETTERS: usize = 8;

/// What the question of one request names, and what sharing it is worth.
pub struct ScopeAnchors {
    anchors: Vec<Anchor>,
    bonus: f64,
    scale: ScoreScale,
}

impl ScopeAnchors {
    /// On unless `recall.scopeDisambiguation.enabled` is `false`. `None` where the question names nothing.
    #[must_use]
    pub fn configured(recall: &Value, question: &str, scale: ScoreScale) -> Option<Self> {
        let setting = &recall["scopeDisambiguation"];
        if setting["enabled"] == false {
            return None;
        }
        let bonus = setting["boost"]
            .as_f64()
            .filter(|bonus| (0.0..=MAX_BONUS).contains(bonus))
            .unwrap_or(BONUS);
        let anchors = anchors(question);
        (bonus > 0.0 && !anchors.is_empty()).then_some(Self {
            anchors,
            bonus,
            scale,
        })
    }

    /// Raise the hits of all tables that share an anchor. The merge puts them in their order.
    pub(crate) fn favour(&self, tables: &mut [NamespaceResult]) {
        let shared = tables
            .iter()
            .flat_map(|table| &table.memories)
            .map(|hit| self.shared(&hit["entry"]))
            .collect::<Vec<_>>();
        let most = shared.iter().copied().max().unwrap_or(0);
        if shared.iter().all(|shared| *shared == most) {
            return;
        }
        if let Some(trace) = tables.iter_mut().find_map(|table| table.trace.as_mut()) {
            let raised = shared.iter().filter(|shared| **shared > 0).count();
            let reason = format!("{raised} of {} hits share an anchor", shared.len());
            let guard = json!({"name":"scope-anchors","passed":true,"reason":reason});
            trace.guards.push(guard);
        }
        let hits = tables.iter_mut().flat_map(|table| &mut table.memories);
        for (hit, shared) in hits.zip(shared) {
            let gain = self.bonus * shared as f64 / most as f64;
            // The two scores have scales of their own.
            for (field, gain) in [
                ("score", gain * self.scale.boost_weight()),
                ("rerankScore", gain),
            ] {
                if let Some(score) = hit[field].as_f64().filter(|_| shared > 0) {
                    hit[field] = json!(score + gain);
                }
            }
        }
    }

    /// How many of the anchors a card has.
    fn shared(&self, entry: &Value) -> usize {
        let text = entry["text"].as_str().unwrap_or_default();
        let summary = entry["summary"].as_str().unwrap_or_default();
        // Mostly the summary is how the text begins.
        let own_words = !text.contains(summary.trim_end_matches('…'));
        let cards = [text, if own_words { summary } else { "" }]
            .map(|text| composed(beginning(text, CARD_BYTES)));
        let cards = cards.each_ref().map(|text| Text::new(text));
        self.anchors
            .iter()
            .filter(|anchor| cards.iter().any(|card| anchor.is_in(card)))
            .count()
    }
}

/// How a card has to write a word of the question.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Case {
    Any,
    /// With a capital letter, or in a card that has none.
    Name,
    /// With a capital letter: the question was typed without, so only the card shows that it is a name.
    Shown,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Anchor {
    Term {
        parts: Vec<String>,
        /// With its marks, where numbers are in it: `10.0.0.5` is not `100.0.5`.
        whole: Option<String>,
        /// As it is written: `IT` is not `it`.
        exact: Option<String>,
    },
    Kind {
        quality: String,
        noun: String,
    },
    Word {
        word: String,
        case: Case,
    },
}

impl Anchor {
    fn is_in(&self, card: &Text<'_>) -> bool {
        (0..card.words.len()).any(|at| match self {
            Self::Word { word, case } => {
                let there = &card.words[at];
                let shown = match case {
                    Case::Any => true,
                    Case::Name => there.is_capital() || card.no_capitals,
                    Case::Shown => there.is_capital(),
                };
                shown && inflects(there.text, word)
            }
            Self::Kind { quality, noun } => {
                inflects(card.words[at].text, noun) && card.has_quality(at, quality)
            }
            Self::Term {
                parts,
                whole,
                exact,
            } => {
                let word = card.words[at].text;
                if let Some(exact) = exact {
                    return word == exact;
                }
                if let [part] = parts.as_slice() {
                    return inflects(word, part);
                }
                // `billingApi` and `billing-api`
                if folded(word).eq(parts.iter().flat_map(|part| part.chars())) {
                    return true;
                }
                let Some(there) = card.words.get(at..at + parts.len()) else {
                    return false;
                };
                if let Some(whole) = whole {
                    let end = there[parts.len() - 1].end();
                    return folded(&card.text[there[0].at..end]).eq(whole.chars());
                }
                there
                    .iter()
                    .zip(parts)
                    .all(|(word, part)| inflects(word.text, part))
                    && (at..at + parts.len() - 1)
                        .all(|at| card.gap(at).is_some_and(|gap| gap.chars().count() <= 2))
            }
        })
    }
}

struct Text<'a> {
    text: &'a str,
    words: Vec<Word<'a>>,
    /// But for the first letter of a sentence, as chats are often typed.
    no_capitals: bool,
}

impl<'a> Text<'a> {
    fn new(text: &'a str) -> Self {
        let mut read = Self {
            text,
            words: words(text),
            no_capitals: false,
        };
        read.no_capitals = !(0..read.words.len()).any(|at| {
            let first = usize::from(read.begins_sentence(at));
            let mut letters = read.words[at].text.chars().skip(first);
            letters.any(char::is_uppercase)
        });
        read
    }

    /// What stands between this word and the next one.
    fn gap(&self, at: usize) -> Option<&'a str> {
        let next = self.words.get(at + 1)?;
        Some(&self.text[self.words[at].end()..next.at])
    }

    /// Whether a phrase ends behind this word. The point in `2. Stock` does not end one.
    fn ends_phrase(&self, at: usize) -> bool {
        self.gap(at)
            .is_none_or(|gap| gap.contains(['.', '!', '?', ';', ':', '\n']))
            && self.ordinal_before(at + 1).is_none()
    }

    fn begins_sentence(&self, at: usize) -> bool {
        at.checked_sub(1)
            .is_none_or(|before| self.ends_phrase(before))
    }

    /// Whether the noun has a German article, also with adjectives between: "der Server", "mein neuer Server".
    fn has_article(&self, at: usize) -> bool {
        for before in (at.saturating_sub(3)..at).rev() {
            let word = &self.words[before];
            if self.ends_phrase(before) {
                return false;
            }
            if german_article(word.text) {
                return true;
            }
            if word.is_capital() || !is_adjective(word.text) {
                return false;
            }
        }
        false
    }

    /// Whether a long English word closes a phrase with an article: "the broken dishwasher".
    fn is_english_subject(&self, at: usize) -> bool {
        let goes_on = |at: usize| {
            let plain = self.gap(at).is_some_and(|gap| gap == " ");
            plain && !is_stop(self.words[at + 1].text)
        };
        !goes_on(at)
            && (at.saturating_sub(3)..at)
                .rev()
                .take_while(|before| self.gap(*before) == Some(" "))
                .map(|before| self.words[before].text)
                .find(|word| is_stop(word))
                .is_some_and(english_article)
    }

    /// The noun that a quality at this place belongs to. "The old and the new server" has one for both.
    fn noun_after(&self, at: usize) -> Option<usize> {
        let (_, german) = quality(self.words[at].text)?;
        let mut found = None;
        for next in at + 1..self.words.len().min(at + 7) {
            let word = self.words[next];
            if self.ends_phrase(next - 1) {
                break;
            }
            if is_conjunction(word.text) || quality(word.text).is_some() {
                continue;
            }
            if german_article(word.text) || english_article(word.text) {
                if found.is_some() {
                    break;
                }
                continue;
            }
            if word.is_capital() {
                return Some(next);
            }
            if is_stop(word.text) {
                break;
            }
            found.get_or_insert(next);
            // "der alte kaputte Server"
            if !(german && is_adjective(word.text)) {
                break;
            }
        }
        found
    }

    /// What stands right behind a noun and tells it apart: `Server 2`, `Version 13.1`, `Plan B`, `Server (alt)`.
    fn behind(&self, at: usize) -> Option<String> {
        let mut next = at + 1;
        let mut gap = self.gap(at)?;
        if NUMBER_WORDS.contains(&fold(self.words[next].text).as_str()) {
            gap = self.gap(next)?.trim_start_matches('.');
            next += 1;
        }
        if gap.len() > 2 || !gap.chars().all(|c| matches!(c, ' ' | '-' | '#' | '(')) {
            return None;
        }
        let word = self.words[next];
        if word.is_number() {
            let mut last = next;
            while self.gap(last) == Some(".") && self.words[last + 1].is_number() {
                last += 1;
            }
            // "for Eva 3 days" is no Eva 3.
            let counts = self.words.get(last + 1);
            let counts = counts.is_some_and(|word| listed(TIMES, word.text));
            return (!counts).then(|| self.text[word.at..self.words[last].end()].to_owned());
        }
        if word.text.len() == 1 && word.is_capital() && word.text != "I" {
            return Some(word.text.to_lowercase());
        }
        let bare = fold(word.text);
        let bare = [("old", ["alt", "old"]), ("new", ["neu", "new"])]
            .into_iter()
            .find(|(_, words)| words.contains(&bare.as_str()));
        bare.map(|(quality, _)| quality.to_owned())
    }

    /// Whether the noun at this place has a quality, in front of it or behind.
    fn has_quality(&self, at: usize, wanted: &str) -> bool {
        self.behind(at).as_deref() == Some(wanted)
            || self.ordinal_before(at) == Some(wanted)
            || (at.saturating_sub(6)..at).any(|before| {
                quality(self.words[before].text).is_some_and(|(there, _)| there == wanted)
                    && self.noun_after(before) == Some(at)
            })
    }

    /// `2. Stock`
    fn ordinal_before(&self, at: usize) -> Option<&'a str> {
        let before = at.checked_sub(1)?;
        let number = self.words[before];
        (number.is_number() && self.gap(before) == Some(". ")).then_some(number.text)
    }

    fn quoted(&self, used: &mut [bool], found: &mut Vec<Anchor>) {
        let mut rest = 0;
        while let Some((at, open)) = self.text[rest..]
            .char_indices()
            .find(|(_, letter)| QUOTES.iter().any(|(open, _)| open == letter))
        {
            let from = rest + at + open.len_utf8();
            rest = from;
            let close = QUOTES.iter().filter(|(mark, _)| *mark == open);
            let close = close.filter_map(|(_, close)| self.text[from..].find(*close));
            let Some(end) = close.min().filter(|end| (2..=80).contains(end)) else {
                continue;
            };
            let within = |at: &usize| (from..from + end).contains(&self.words[*at].at);
            let places = (0..self.words.len()).filter(within).collect::<Vec<_>>();
            if let (Some(first), Some(last)) = (places.first(), places.last()) {
                if first < last || self.words[*first].text.chars().count() > 2 {
                    push(found, self.term(*first, *last));
                    used[*first..=*last].fill(true);
                }
            }
            // On behind the closing mark, which may open the next one in another language.
            let close = self.text[from + end..].chars().next();
            rest = from + end + close.map_or(0, char::len_utf8);
        }
    }

    fn term(&self, first: usize, last: usize) -> Anchor {
        let there = &self.words[first..=last];
        let whole = &self.text[there[0].at..self.words[last].end()];
        Anchor::Term {
            parts: there.iter().map(|word| fold(word.text)).collect(),
            whole: (first < last && there.iter().any(Word::is_number)).then(|| fold(whole)),
            exact: None,
        }
    }

    fn identifiers(&self, used: &mut [bool], found: &mut Vec<Anchor>) {
        let loud = !self.text.chars().any(char::is_lowercase);
        let mut first = 0;
        while first < self.words.len() {
            let mut last = first;
            while self
                .gap(last)
                .is_some_and(|gap| gap.len() == 1 && gap.contains(['-', '_', '.', '/', '\\', '@']))
            {
                last += 1;
            }
            if !used[first..=last].contains(&true) {
                if let Some(anchor) = self.identifier(first, last, loud) {
                    push(found, anchor);
                    used[first..=last].fill(true);
                }
            }
            first = last + 1;
        }
    }

    fn identifier(&self, first: usize, last: usize, loud: bool) -> Option<Anchor> {
        let there = &self.words[first..=last];
        let whole = &self.text[there[0].at..self.words[last].end()];
        let letters = whole.chars().filter(|c| c.is_alphabetic()).count();
        let numbered = whole.chars().any(char::is_numeric);
        if letters == 0 {
            // An address. A date, a time or a version has fewer parts.
            let address = there.len() >= 4 && whole.matches('.').count() == there.len() - 1;
            return address.then(|| self.term(first, last));
        }
        // `5GB`, `2nd`, `2026-12-30T10`
        if whole.starts_with(char::is_numeric) && (first == last || letters < 2) {
            return None;
        }
        if first < last {
            let abbreviation = there.iter().all(|word| word.text.chars().count() == 1);
            // "und/oder", "Montag/Dienstag"
            let choice = there.len() == 2 && !numbered && whole.contains('/');
            let known: String = there.iter().flat_map(|word| folded(word.text)).collect();
            let generic = GENERIC.contains(&known.as_str());
            return (!abbreviation && !choice && !generic).then(|| self.term(first, last));
        }
        if numbered {
            return Some(self.term(first, last));
        }
        // `PCs`, but not `KIS`
        let known = fold(whole.strip_suffix('s').unwrap_or(whole));
        let inner = whole.chars().skip(1).any(char::is_uppercase);
        if loud || !inner || GENERIC.contains(&known.as_str()) {
            return None;
        }
        // An abbreviation of two or three letters is often a word in small ones.
        let short = letters <= 3 && !whole.chars().any(char::is_lowercase);
        Some(Anchor::Term {
            parts: vec![fold(whole)],
            whole: None,
            exact: short.then(|| whole.to_owned()),
        })
    }

    fn kinds(&self, used: &mut [bool], found: &mut Vec<Anchor>) {
        for at in 0..self.words.len() {
            let word = self.words[at];
            let mut note = |noun: usize, quality: &str| {
                let there = self.words[noun].text;
                if !listed(TIMES, there) {
                    let (quality, noun) = (quality.to_owned(), fold(there));
                    push(found, Anchor::Kind { quality, noun });
                }
            };
            if let Some((said, _)) = quality(word.text) {
                if let Some(noun) = self.noun_after(at) {
                    note(noun, said);
                    // The noun alone would be shared by the other ones too.
                    used[at] = true;
                    used[noun] = true;
                }
                continue;
            }
            if word.is_number() || word.text.chars().count() < 2 || is_stop(word.text) {
                continue;
            }
            // `USB-C` is one term already.
            let within = used[at] && used.get(at + 1) == Some(&true);
            if let Some(said) = self.behind(at).filter(|_| !within) {
                note(at, &said);
            }
            if let Some(number) = self.ordinal_before(at).filter(|_| word.is_capital()) {
                note(at, number);
            }
        }
    }

    fn names(&self, used: &[bool], found: &mut Vec<Anchor>) {
        for at in (0..self.words.len()).filter(|at| !used[*at]) {
            let word = self.words[at];
            let letters = word.text.chars().count();
            if letters < 3
                || word.text.chars().any(char::is_numeric)
                || is_stop(word.text)
                || listed(GENERIC, word.text)
                || listed(TIMES, word.text)
            {
                continue;
            }
            let long = letters >= SUBJECT_LETTERS;
            let case = if long && !word.is_capital() && self.is_english_subject(at) {
                Case::Any
            } else if !long && self.has_article(at) {
                continue;
            } else if self.no_capitals {
                Case::Shown
            } else if !word.is_capital() {
                continue;
            } else if long && !self.begins_sentence(at) {
                Case::Any
            } else {
                // The first word of a question is mostly no name.
                Case::Name
            };
            let word = fold(word.text);
            push(found, Anchor::Word { word, case });
        }
    }
}

fn push(found: &mut Vec<Anchor>, anchor: Anchor) {
    if !found.contains(&anchor) {
        found.push(anchor);
    }
}

/// The surest first, so that a long text loses names and not identifiers.
fn anchors(question: &str) -> Vec<Anchor> {
    let question = composed(beginning(question, QUESTION_BYTES));
    let text = Text::new(&question);
    let mut used = vec![false; text.words.len()];
    let mut found = Vec::new();
    text.quoted(&mut used, &mut found);
    text.identifiers(&mut used, &mut found);
    text.kinds(&mut used, &mut found);
    text.names(&used, &mut found);
    found.truncate(MAX_ANCHORS);
    found
}

fn is_stop(word: &str) -> bool {
    is_stopword(&word.to_lowercase())
}

/// Written small and with the ending of a German adjective.
fn is_adjective(word: &str) -> bool {
    let endings = ["e", "en", "er", "es", "em"];
    word.chars().count() > 3
        && endings.iter().any(|ending| word.ends_with(ending))
        && !is_stop(word)
}

fn german_article(word: &str) -> bool {
    let word = fold(word);
    word.chars().all(char::is_numeric)
        || GERMAN_ARTICLES.contains(&word.as_str())
        || ARTICLE_STEMS.iter().any(|stem| {
            word.strip_prefix(stem)
                .is_some_and(|ending| ["", "e", "en", "er", "es", "em"].contains(&ending))
        })
}

fn english_article(word: &str) -> bool {
    ENGLISH_ARTICLES.contains(&fold(word).as_str())
}

fn is_conjunction(word: &str) -> bool {
    ["und", "oder", "and", "or", "vs", "versus"].contains(&fold(word).as_str())
}

/// What a word says about a noun, in one word for both languages, and whether it is a German one.
fn quality(word: &str) -> Option<(&'static str, bool)> {
    // Most words of a card are none of these.
    if word.len() < 3 || word.len() > 20 {
        return None;
    }
    let word = fold(word);
    QUALITIES.iter().find_map(|(quality, german, english)| {
        let inflected = german.iter().any(|stem| {
            word.strip_prefix(stem)
                .is_some_and(|ending| ["e", "en", "er", "es", "em"].contains(&ending))
        });
        (inflected || english.contains(&word.as_str())).then_some((*quality, inflected))
    })
}

fn listed(list: &[&str], word: &str) -> bool {
    list.iter().any(|known| inflects(word, known))
}

const QUOTES: [(char, char); 7] = [
    ('„', '“'),
    ('„', '”'),
    ('“', '”'),
    ('"', '"'),
    ('`', '`'),
    ('«', '»'),
    ('»', '«'),
];

const NUMBER_WORDS: [&str; 4] = ["nr", "nummer", "number", "no"];

/// One word for both languages, German stems that take an ending, English words.
#[rustfmt::skip]
const QUALITIES: &[(&str, &[&str], &[&str])] = &[
    ("old", &["alt", "aelter", "aeltest", "ehemalig", "frueher", "bisherig", "vorherig", "vorig"],
        &["old", "older", "oldest", "former", "previous"]),
    ("new", &["neu", "neuer", "neuest", "neust"], &["new", "newer", "newest"]),
    ("current", &["aktuell", "jetzig", "derzeitig"], &["current"]),
    ("big", &["gross", "groesser", "groesst"], &["big", "bigger", "biggest", "large", "larger", "largest"]),
    ("small", &["klein", "kleiner", "kleinst"], &["small", "smaller", "smallest", "little"]),
    ("left", &["link"], &["left"]),
    ("right", &["recht"], &["right"]),
    ("upper", &["ober", "oberst"], &["upper", "top"]),
    ("lower", &["unter", "unterst"], &["lower", "bottom"]),
    ("front", &["vorder"], &["front"]),
    ("rear", &["hinter"], &["rear"]),
    ("private", &["privat"], &["private", "personal"]),
    ("work", &["dienstlich", "beruflich", "geschaeftlich"], &["work", "business"]),
    ("local", &["lokal"], &["local"]),
    ("internal", &["intern"], &["internal"]),
    ("external", &["extern"], &["external"]),
    ("red", &["rot"], &["red"]),
    ("blue", &["blau"], &["blue"]),
    ("green", &["gruen"], &["green"]),
    ("yellow", &["gelb"], &["yellow"]),
    ("black", &["schwarz"], &["black"]),
    ("white", &["weiss"], &["white"]),
    ("grey", &["grau"], &["grey", "gray"]),
    ("brown", &["braun"], &["brown"]),
    ("1", &["erst"], &["first"]),
    ("2", &["zweit"], &["second"]),
    ("3", &["dritt"], &["third"]),
    ("4", &["viert"], &["fourth"]),
];

#[rustfmt::skip]
const GERMAN_ARTICLES: &[&str] = &[
    "der", "die", "das", "den", "dem", "des", "im", "am", "zum", "zur", "beim", "vom", "ins", "ans", "aufs", "fuers",
    "alle", "allen", "beide", "beiden", "viele", "vielen", "einige", "einigen", "mehrere", "mehreren",
    "zwei", "drei", "vier", "fuenf", "sechs", "sieben", "acht", "neun", "zehn",
];
const ARTICLE_STEMS: &[&str] = &[
    "ein", "kein", "mein", "dein", "sein", "ihr", "unser", "euer", "eur", "dies", "jen", "jed",
    "welch", "manch", "solch",
];
#[rustfmt::skip]
const ENGLISH_ARTICLES: &[&str] = &[
    "the", "a", "an", "my", "your", "his", "her", "its", "our", "their", "this", "that", "these", "those", "which",
];

/// Nouns that name no particular thing, and question words the stop words do not have.
#[rustfmt::skip]
const GENERIC: &[&str] = &[
    "stand", "status", "wert", "value", "name", "typ", "type", "user", "nutzer", "gruppe", "group", "chat", "thread",
    "info", "information", "daten", "data", "text", "datei", "file", "liste", "list", "frage", "question",
    "antwort", "answer", "ding", "thing", "sache", "thema", "topic", "problem", "idee", "idea", "beispiel",
    "example", "projekt", "project", "geraet", "device", "person", "leute", "people", "firma", "company", "gmbh",
    "herr", "frau", "doktor", "kollege", "kollegin", "colleague", "hallo", "hello", "danke", "thanks", "bitte",
    "please", "email", "mail", "notiz", "note", "erinnerung", "memory", "termin", "link", "detail", "uebersicht",
    "zusammenfassung", "summary", "wer", "wem", "wen", "wessen", "wann", "warum", "wieso", "weshalb", "wohin",
    "woher", "womit", "wofuer", "gibt", "kannst", "kennst", "weisst", "erinnerst", "mag", "sag", "zeig", "such",
    "tell", "show", "find", "give", "does", "did", "can", "ip", "ok", "pc", "tv", "id", "pin", "url", "usb", "lan",
    "wlan", "gb", "mb", "tb", "ram", "cpu", "ssd", "pdf", "ki", "ai", "it", "eu", "usa", "am", "pm", "faq", "asap",
    "todo",
];

/// With these a number or an order is a time or an amount: "3 days", "the first time".
#[rustfmt::skip]
const TIMES: &[&str] = &[
    "tag", "woche", "monat", "jahr", "quartal", "uhr", "zeit", "mal", "minute", "stunde", "sekunde", "morgen",
    "abend", "nacht", "mittag", "vormittag", "nachmittag", "wochenende", "heute", "gestern", "datum", "day", "week",
    "month", "year", "quarter", "time", "hour", "second", "morning", "evening", "night", "weekend", "date", "today",
    "yesterday", "tomorrow", "euro", "prozent", "percent", "grad", "montag", "dienstag", "mittwoch", "donnerstag",
    "freitag", "samstag", "sonntag", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday",
    "januar", "februar", "maerz", "april", "mai", "juni", "juli", "august", "september", "oktober", "november",
    "dezember", "january", "february", "march", "may", "june", "july", "october", "december",
];

#[cfg(test)]
#[path = "scope_anchors_tests.rs"]
mod tests;
