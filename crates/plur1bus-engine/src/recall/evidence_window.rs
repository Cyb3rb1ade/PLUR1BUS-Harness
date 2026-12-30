//! What the reranker reads of a long card (Ü47): the part of its text that the question is about, in whole sentences.
//!
//! The summary of a card is how its text begins. Where the answer stands further down, a reranker that reads the
//! summary judges the card by the wrong part. From the fourth card on it gets at most [`MAX_UNITS`] of the text
//! itself instead, word for word. The first three stay as they are; the prompt shows them in full. What the prompt
//! shows does not change.

use super::candidate::RecallCandidate;
use super::words::{beginning, composed, fold, folded, words};
use crate::text::analyzer::is_stopword;
use crate::text::js::{is_js_whitespace, js_trim, utf16_len};
use std::cell::OnceCell;
use unicode_segmentation::UnicodeSegmentation;

/// The cards in front of this place go to the reranker as they always did.
const FIRST_PLACE: usize = 3;
/// A shorter text goes there as it always did, too.
const SHORT_UNITS: usize = 400;
/// In UTF-16 units, as every other limit of recall.
const MAX_UNITS: usize = 1_400;
/// What stands behind this in a text is not looked at.
const TEXT_BYTES: usize = 64_000;
/// Of a sentence that is too long itself, this much in front of the first word that matters.
const LEAD_UNITS: usize = 200;

/// Cuts the documents of one rerank request.
pub(crate) struct EvidenceWindows<'a> {
    question: &'a str,
    terms: OnceCell<Vec<String>>,
}

impl<'a> EvidenceWindows<'a> {
    pub(crate) fn new(question: &'a str) -> Self {
        Self {
            question,
            terms: OnceCell::new(),
        }
    }

    pub(crate) fn candidates(&self, rows: &[RecallCandidate], summary_words: usize) -> Vec<String> {
        let document = |(place, row): (usize, &RecallCandidate)| {
            self.document(place, &row.text, row.document(summary_words))
        };
        rows.iter().enumerate().map(document).collect()
    }

    /// What the reranker reads of the card at `place`: `usual`, or a part of the text that shows more.
    pub(crate) fn document(&self, place: usize, text: &str, usual: String) -> String {
        let text = js_trim(text);
        let (units, shown) = (utf16_len(text), utf16_len(&usual));
        let more = units > shown && units > SHORT_UNITS;
        if place < FIRST_PLACE || !(more || shown > MAX_UNITS) {
            return usual;
        }
        let terms = self.terms.get_or_init(|| terms(self.question));
        let part = beginning(if more { text } else { &usual }, TEXT_BYTES);
        let part = window(part, terms);
        if part.is_empty() {
            return usual;
        }
        part.to_owned()
    }
}

/// The words of the question that a sentence can answer.
fn terms(question: &str) -> Vec<String> {
    let question = composed(question);
    let mut terms = Vec::new();
    for word in words(&question) {
        let known = word.text.chars().count() < 3 && !word.is_number();
        if known || is_stopword(&word.text.to_lowercase()) {
            continue;
        }
        let word = fold(word.text);
        if !terms.contains(&word) {
            terms.push(word);
        }
    }
    terms
}

/// How well a word answers a term: the same one, or one that begins or ends with it (`Serverschrank`, `server`).
fn answers(word: &str, term: &str) -> f64 {
    if word == term {
        return 1.0;
    }
    let (short, long) = if word.len() < term.len() {
        (word, term)
    } else {
        (term, word)
    };
    let part = short.len() >= 4 && 2 * short.len() >= long.len();
    if part && (long.starts_with(short) || long.ends_with(short)) {
        0.5
    } else {
        0.0
    }
}

struct Sentence {
    from: usize,
    to: usize,
    /// Where it begins and ends in UTF-16 units.
    units: (usize, usize),
    /// How well it answers each term.
    answers: Vec<f64>,
}

/// At most [`MAX_UNITS`] of a text: the run of whole sentences that answers most of the terms, the rare ones
/// first. It begins with a sentence that answers one, because what belongs to it mostly follows.
fn window<'a>(text: &'a str, terms: &[String]) -> &'a str {
    let sentences = sentences(text, terms);
    let Some(end) = sentences.len().checked_sub(1) else {
        return "";
    };
    let fits =
        |first: usize, last: usize| sentences[last].units.1 - sentences[first].units.0 <= MAX_UNITS;
    let rare = (0..terms.len())
        .map(|term| {
            let with = |sentence: &&Sentence| sentence.answers[term] > 0.0;
            1.0 / sentences.iter().filter(with).count().max(1) as f64
        })
        .collect::<Vec<_>>();
    let mut best = (0.0, 0, None);
    for first in 0..sentences.len() {
        if sentences[first].answers.iter().all(|there| *there == 0.0) {
            continue;
        }
        let mut last = first;
        while last < end && fits(first, last + 1) {
            last += 1;
        }
        let worth: f64 = (0..terms.len())
            .map(|term| {
                let run = sentences[first..=last].iter();
                rare[term] * run.map(|there| there.answers[term]).fold(0.0, f64::max)
            })
            .sum();
        if worth > best.0 {
            best = (worth, first, Some(last));
        }
    }
    let (_, mut first, last) = best;
    let last = last.unwrap_or_else(|| {
        let mut last = 0;
        while last < end && fits(0, last + 1) {
            last += 1;
        }
        last
    });
    while first > 0 && fits(first - 1, last) {
        first -= 1;
    }
    let part = &text[sentences[first].from..sentences[last].to];
    if fits(first, last) {
        part
    } else {
        piece(part, terms)
    }
}

fn sentences(text: &str, terms: &[String]) -> Vec<Sentence> {
    let mut found: Vec<Sentence> = Vec::new();
    let mut goes_on = false;
    let mut units = 0;
    for (at, part) in text.split_sentence_bound_indices() {
        let words = js_trim(part);
        let before = &part[..part.len() - part.trim_start_matches(is_js_whitespace).len()];
        let begins = units + utf16_len(before);
        let ends = begins + utf16_len(words);
        units += utf16_len(part);
        if words.is_empty() {
            continue;
        }
        let from = at + before.len();
        let to = from + words.len();
        match found.last_mut() {
            Some(last) if goes_on => {
                last.to = to;
                last.units.1 = ends;
            }
            _ => found.push(Sentence {
                from,
                to,
                units: (begins, ends),
                answers: Vec::new(),
            }),
        }
        goes_on = !part.ends_with(['\n', '\r']) && ends_in_abbreviation(words);
    }
    let mut word = String::new();
    for sentence in &mut found {
        let mut answered = vec![0.0; terms.len()];
        for there in words(&composed(&text[sentence.from..sentence.to])) {
            word.clear();
            word.extend(folded(there.text));
            for (answered, term) in answered.iter_mut().zip(terms) {
                *answered = f64::max(*answered, answers(&word, term));
            }
        }
        sentence.answers = answered;
    }
    found
}

/// The rules of Unicode end a sentence in "am 3. Mai", "Dr. Weber" and "z. B. so".
fn ends_in_abbreviation(sentence: &str) -> bool {
    let Some(word) = sentence.strip_suffix('.') else {
        return false;
    };
    let word = word
        .rsplit([' ', '\u{a0}', '\n', '(', '.'])
        .next()
        .unwrap_or_default();
    let letters = word.chars().count();
    letters == 1
        || letters == 2 && word.chars().all(char::is_numeric)
        || ABBREVIATIONS.contains(&word.to_lowercase().as_str())
}

const ABBREVIATIONS: [&str; 20] = [
    "dr", "prof", "hr", "fr", "nr", "str", "st", "ca", "bzw", "ggf", "evtl", "inkl", "vgl", "tel",
    "mr", "mrs", "ms", "no", "vs", "approx",
];

/// At most [`MAX_UNITS`] of a sentence that is longer: from a little in front of the first word that matters, between
/// two words, and never within what is one character to a reader.
fn piece<'a>(sentence: &'a str, terms: &[String]) -> &'a str {
    let matters = words(sentence)
        .iter()
        .find(|word| {
            let there = fold(word.text);
            terms.iter().any(|term| answers(&there, term) > 0.0)
        })
        .map_or(0, |word| word.at);
    let mut from = 0;
    let mut lead = utf16_len(&sentence[..matters]);
    if lead > LEAD_UNITS {
        from = matters;
        for (at, space) in sentence[..matters].match_indices(is_js_whitespace) {
            lead = utf16_len(&sentence[at..matters]);
            if lead <= LEAD_UNITS {
                from = at + space.len();
                break;
            }
        }
    }
    let rest = &sentence[from..];
    let mut units = 0;
    let (mut end, mut between) = (0, 0);
    for (at, letter) in rest.grapheme_indices(true) {
        if letter.starts_with(is_js_whitespace) {
            between = at;
        }
        units += utf16_len(letter);
        if units > MAX_UNITS {
            break;
        }
        end = at + letter.len();
    }
    // One long run without a space is cut where it is.
    let whole = end == rest.len() || between * 2 < end;
    js_trim(&rest[..if whole { end } else { between }])
}

#[cfg(test)]
#[path = "evidence_window_tests.rs"]
mod tests;
