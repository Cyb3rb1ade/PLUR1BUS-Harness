//! Whether a text still says what two others said (Ü97).
//!
//! `merge_safety` holds the guards of the pin: a merged text keeps the numbers, names and content words of
//! both sources. They take a text for a set of words and leave out signs and small words. To them "Anna
//! helps Karl" is "Karl helps Anna", 5 mg are 5 g, and "uses" is "likes". Here a text is read word for word
//! and in its order, in German and in English. This comes on top: nothing passes that the pin refuses. What
//! is refused costs a second memory and nothing else, so every doubt refuses.

use super::merge_safety;
use crate::{contract::EngineError, text::js::JsString};
use std::collections::BTreeSet;
use words::{sentences, Kind, Sentence, Word};

mod words;

/// How many words may stand between two words of a sentence that is taken over: "the dog and the".
const BETWEEN: usize = 4;
/// A longer text is not compared. It stays a memory of its own.
const LONGEST: usize = 32 * 1024;

/// Whether two texts say the same in the same words. Only case, spaces and stops may differ.
pub(crate) fn duplicate(one: &str, other: &str) -> Result<bool, EngineError> {
    if one.len().max(other.len()) > LONGEST {
        return Ok(false);
    }
    let same = said(one);
    Ok(!same.0.is_empty()
        && same == said(other)
        && merge_safety::safe_duplicate(&JsString::from(one), &JsString::from(other))?)
}

/// The words of a text, and behind how many of them it asks something: a question is no statement.
fn said(text: &str) -> (Vec<Word>, Vec<usize>) {
    let (mut words, mut asked) = (Vec::new(), Vec::new());
    for sentence in sentences(text) {
        words.extend(sentence.words);
        asked.extend(sentence.question.then_some(words.len()));
    }
    (words, asked)
}

/// Whether `merged` still says everything both texts say.
pub(crate) fn merged(one: &str, other: &str, merged: &str) -> Result<bool, EngineError> {
    if one.len().max(other.len()).max(merged.len()) > LONGEST {
        return Ok(false);
    }
    let (first, second, whole) = (sentences(one), sentences(other), sentences(merged));
    let of = |text: &[Sentence]| {
        let all = text.iter().flat_map(|sentence| sentence.words.clone());
        all.collect::<Vec<_>>()
    };
    let (sources, new) = ([of(&first), of(&second)].concat(), of(&whole));
    // Every word that is added to "never" or "only" takes something from it.
    let absolute = |word: &Word| word.kind == Kind::Absolute;
    if sources.iter().chain(&new).any(absolute) {
        return Ok(false);
    }
    // No name, number or sign that neither of them has.
    let known = |word: &Word| word.may_be_added() || sources.contains(word);
    let (Some(one_in), Some(other_in)) = (hosts(&first, &whole), hosts(&second, &whole)) else {
        return Ok(false);
    };
    let hosted = |at: usize| one_in.contains(&at) || other_in.contains(&at);
    Ok(new.iter().all(known)
        && (0..whole.len()).all(hosted)
        && merge_safety::preserves_facts(
            &JsString::from(one),
            &JsString::from(other),
            &JsString::from(merged),
        )?)
}

/// Whether `merged` has every number, sign, path, address and label of both texts and no other. A text that
/// settles a contradiction gives one of two statements up on purpose, so this is all that can be asked of it.
pub(crate) fn keeps_exact(one: &str, other: &str, merged: &str) -> bool {
    let exact = |texts: &[&str]| {
        let sentences = texts.iter().flat_map(|text| sentences(text));
        let words = sentences.flat_map(|sentence| sentence.words);
        let exact = words.filter(|word| word.kind == Kind::Exact);
        exact.map(|word| word.text).collect::<BTreeSet<_>>()
    };
    exact(&[one, other]) == exact(&[merged])
}

/// Which sentences of `whole` say those of `text`. They stay together and in their order.
fn hosts(text: &[Sentence], whole: &[Sentence]) -> Option<Vec<usize>> {
    // A "she" or a "there" means what stood before it. Such a text is taken as it is, and one that begins
    // that way does not come behind another.
    let refers = text.iter().any(Sentence::refers);
    let says = |at: usize, sentence: &Sentence| {
        whole.get(at).is_some_and(|host| match refers {
            true => host == sentence,
            false => host.says(sentence),
        })
    };
    let (first, rest) = text.split_first()?;
    let starts = if first.refers() { 1 } else { whole.len() };
    let mut starts = (0..starts).filter(|start| says(*start, first));
    starts.find_map(|start| {
        let mut at = vec![start];
        for sentence in rest {
            let last = *at.last()?;
            at.push((last..=last + 1).find(|next| says(*next, sentence))?);
        }
        Some(at)
    })
}

impl Sentence {
    fn refers(&self) -> bool {
        self.words.iter().any(|word| word.back)
    }

    /// Whether this sentence says `other`: with its words from the start and in their order, and with
    /// nothing in or behind it that could make something else of it.
    fn says(&self, other: &Self) -> bool {
        if self.question != other.question || !self.has_marks_of(other) {
            return false;
        }
        // Where the words taken over so far can end.
        let mut ends = BTreeSet::from([0]);
        for (at, word) in other.words.iter().enumerate() {
            let between = if at == 0 { 0 } else { BETWEEN };
            let mut next = BTreeSet::new();
            for end in ends {
                for to in (end..self.words.len()).take(between + 1) {
                    if self.words[to] == *word && lists_another(&self.words[end..to]) {
                        next.insert(to + 1);
                    }
                }
            }
            ends = next;
        }
        ends.into_iter().any(|end| self.goes_on(end))
    }

    /// Whether what follows from `end` on is a phrase of its own. "A dog" is not said by "a dog house", and
    /// "ruft Anna" not by "ruft Anna an".
    fn goes_on(&self, end: usize) -> bool {
        let taken = end.checked_sub(1).and_then(|last| self.words.get(last));
        match self.words.get(end..).unwrap_or_default() {
            [] => true,
            [_] => false,
            [first, second, ..] => {
                first.connects()
                    && !second.is_and()
                    && !self.words.last().is_some_and(Word::connects)
                    && taken.is_some_and(|word| word.kind != Kind::Exact)
            }
        }
    }

    /// Whether this sentence has the marks of `other` and no more. One with a number, a sign or a path takes
    /// no further one.
    fn has_marks_of(&self, other: &Self) -> bool {
        let of = |sentence: &Self, kind: Kind| {
            let words = sentence.words.iter().filter(|word| word.kind == kind);
            let mut texts = words.map(|word| word.text.clone()).collect::<Vec<_>>();
            texts.sort_unstable();
            texts
        };
        let exact = of(other, Kind::Exact);
        of(self, Kind::Mark) == of(other, Kind::Mark)
            && (exact.is_empty() || of(self, Kind::Exact) == exact)
    }
}

/// Whether nothing stands between two words but another one of a list: "a dog and a cat" says "a cat". Which
/// other words would do no harm ("small") and which would ("stolen", "less") nobody can list.
fn lists_another(words: &[Word]) -> bool {
    let of = |kind: Kind| words.iter().filter(|word| word.kind == kind).count();
    let one = of(Kind::Plain) == 1 && of(Kind::Small) + 1 == words.len();
    words.is_empty() || (one && words.iter().any(Word::is_and))
}

impl Word {
    fn may_be_added(&self) -> bool {
        self.kind == Kind::Small || (self.kind == Kind::Plain && !self.capital)
    }
}

#[cfg(test)]
#[expect(
    clippy::unwrap_used,
    reason = "a rule that cannot answer stops the test"
)]
mod tests;
