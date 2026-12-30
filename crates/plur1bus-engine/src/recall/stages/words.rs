//! The first step of a recall whose question has no vector (Ü114).
//!
//! When the embedding model fails or does not answer in time, the cards are searched for the words of the
//! question. That needs no model and no index, not even the one of terms that `recall.hybridEnabled` keeps,
//! and it writes nothing. The rest is the ordinary recall: what the words find passes the same checks as
//! what a vector finds.

use super::{
    acl_allows, fetch, readable, reject_inactive, retain_unmasked, shorten, Hit, Rejection,
    StageError, StageInput,
};
use crate::contract::{Cancel, MemoryRow, StoreError};
use crate::recall::{acl::DenialSink, control::RecallControl, origin::Batch};
use crate::store::{RowFilter, Store};
use crate::text::{
    analyzer::{analyze_de, analyze_en},
    js::{nfkc, nfkd},
};
use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
};
use unicode_casefold::UnicodeCaseFold;

/// How many words of a question are looked for: the longest, because they say the most.
const MOST_WORDS: usize = 12;
/// The score of a card with all of them. The model sees it, and words prove less than a vector.
const ALL_WORDS: f64 = 0.6;
/// A shorter form has to be the whole word: "art" does not mean "Artikel".
const PREFIX_FROM: usize = 4;
/// A word of this length also counts inside another one: "Rechnung" in "Stromrechnung".
const INSIDE_FROM: usize = 6;

/// The cards with words of the question, the best first, past every check of the vector search.
pub(super) fn hits(
    input: &StageInput<'_>,
    acl_stage: &str,
    sink: &dyn DenialSink,
    rejections: &mut Vec<Rejection>,
    control: &mut RecallControl,
) -> Result<Vec<Hit>, StageError> {
    control.timer.start("word_search");
    let mut hits = scanned(input, &control.cancel).map_err(StageError::Store)?;
    reject_inactive(input, &mut hits, rejections);
    hits.retain(|hit| acl_allows(input, hit, acl_stage, sink, rejections));
    retain_unmasked(input, hits, rejections)
}

fn scanned(input: &StageInput<'_>, cancel: &Cancel) -> Result<Vec<Hit>, StoreError> {
    let filter = RowFilter {
        // Replaced and archived cards must not take the places of the ones that count.
        status: Some("active".into()),
        valid_at: input.clocks.valid_at,
        ..readable(input)?
    };
    let words = words_of(&shorten(input.query));
    let ranked = ranking(input.store, &filter, &words, cancel)?;
    let read = |limit: usize| -> Result<Batch<MemoryRow>, StoreError> {
        let best = ranked.iter().take(limit).map(|(id, _)| id.as_str());
        let mut rows = input.store.get_many(&best.clone().collect::<Vec<_>>())?;
        Ok(Batch {
            exhausted: ranked.len() <= limit,
            beyond: false,
            items: best.filter_map(|id| rows.remove(id)).collect(),
        })
    };
    let found = fetch(input, read, |row| Some(row))?;
    let scores = ranked
        .iter()
        .map(|(id, score)| (id.as_str(), *score))
        .collect::<HashMap<_, _>>();
    let hit = |row: MemoryRow| Hit {
        depth: None,
        id: row.id.clone(),
        score: scores.get(row.id.as_str()).copied().unwrap_or_default(),
        row: Some(row),
        source: "lexical",
    };
    Ok(found.into_iter().map(hit).collect())
}

/// The ids of the cards with words of the question and their scores, the best first and among equals the
/// newest. A word counts for more the fewer cards have it. A card with less than half of what the best one
/// has is left out. When the time is up, the cards read until then have to do.
fn ranking(
    store: &Store,
    filter: &RowFilter,
    words: &[Word],
    cancel: &Cancel,
) -> Result<Vec<(String, f64)>, StoreError> {
    if words.is_empty() {
        return Ok(Vec::new());
    }
    let mut cards = 0_u32;
    let mut with_word = vec![0_u32; words.len()];
    let mut found = Vec::new();
    store.each_text(filter, |id, created_at, texts| {
        if cancel.is_cancelled() {
            return false;
        }
        cards += 1;
        let has = words_in(texts, words);
        if has.contains(&true) {
            for (count, has) in with_word.iter_mut().zip(&has) {
                *count += u32::from(*has);
            }
            found.push((id.to_owned(), created_at, has));
        }
        true
    })?;
    let weights = with_word
        .iter()
        .map(|&with| {
            let (cards, with) = (f64::from(cards), f64::from(with));
            ((cards - with + 0.5) / (with + 0.5)).ln_1p()
        })
        .collect::<Vec<_>>();
    let all = weights.iter().sum::<f64>();
    let share = |has: Vec<bool>| {
        let own = weights.iter().zip(has).filter(|(_, has)| *has);
        own.map(|(weight, _)| weight).sum::<f64>() / all
    };
    let mut ranked = found
        .into_iter()
        .map(|(id, created_at, has)| (id, created_at, share(has)))
        .collect::<Vec<_>>();
    ranked.sort_by(|(id, at, share), (other_id, other_at, other)| {
        let newest = other_at.total_cmp(at);
        other.total_cmp(share).then(newest).then(id.cmp(other_id))
    });
    let least = ranked.first().map_or(0.0, |(_, _, best)| best / 2.0);
    Ok(ranked
        .into_iter()
        .take_while(|(_, _, share)| *share >= least)
        .map(|(id, _, share)| (id, ALL_WORDS * share))
        .collect())
}

/// Which of the words a card has, in its text or its summary.
fn words_in([text, summary]: [&str; 2], words: &[Word]) -> Vec<bool> {
    let mut has = vec![false; words.len()];
    // A short card is its own summary.
    let summary = Some(summary).filter(|summary| *summary != text);
    for text in std::iter::once(text).chain(summary) {
        let text = folded(text);
        for token in tokens(&text) {
            for (has, word) in has.iter_mut().zip(words) {
                *has = *has || word.is(token);
            }
        }
    }
    has
}

/// One word of the question in the forms a card can have it in.
struct Word {
    /// The word and its stems.
    forms: Vec<String>,
    /// The word itself, when it is long enough to be meant inside another one.
    inside: Option<String>,
}

impl Word {
    fn is(&self, word: &str) -> bool {
        self.forms.iter().any(|form| {
            word.starts_with(form.as_str())
                && (word.len() == form.len() || form.chars().count() >= PREFIX_FROM)
        }) || self
            .inside
            .as_ref()
            .is_some_and(|whole| word.len() > whole.len() && word.contains(whole.as_str()))
    }
}

/// The words of a question that are worth looking for, the longest first.
fn words_of(question: &str) -> Vec<Word> {
    let question = nfkc(question);
    let mut seen = HashSet::new();
    let mut words = tokens(&question)
        .filter_map(|token| {
            let (german, english) = (analyze_de(token), analyze_en(token));
            // A filler of one language would find every card in that language.
            let filler = german.is_empty() || english.is_empty();
            let whole = folded(token);
            let length = whole.chars().count();
            if filler || length < 2 || !seen.insert(whole.clone()) {
                return None;
            }
            let stems = german.iter().chain(&english).map(|stem| folded(stem));
            let forms = stems.chain([whole.clone()]).collect::<HashSet<_>>();
            let word = Word {
                forms: forms.into_iter().collect(),
                inside: (length >= INSIDE_FROM).then_some(whole),
            };
            Some((length, word))
        })
        .collect::<Vec<_>>();
    words.sort_by_key(|(length, _)| Reverse(*length));
    words.truncate(MOST_WORDS);
    words.into_iter().map(|(_, word)| word).collect()
}

/// Lower case and without accents: "Häuser" is "hauser", "Straße" is "strasse".
fn folded(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    nfkd(text)
        .chars()
        .filter(|c| !matches!(c, '\u{300}'..='\u{36f}'))
        .case_fold()
        .collect()
}

fn tokens(text: &str) -> impl Iterator<Item = &str> {
    let words = text.split(|c: char| !c.is_alphanumeric());
    words.filter(|word| !word.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether a question finds a card, as the scan decides it.
    fn finds(question: &str, card: &str) -> bool {
        words_in([card, ""], &words_of(question)).contains(&true)
    }

    #[test]
    fn a_word_is_found_in_its_other_forms() {
        for (question, card) in [
            ("Wo stehen die Häuser?", "Das Haus am See wird verkauft."),
            ("Was war mit dem Haus?", "Die HÄUSER am See."),
            ("Welche Straße?", "Die Strasse ist gesperrt."),
            (
                "Wann kommt die Rechnung?",
                "Stromrechnung bis Freitag bezahlen.",
            ),
            ("Which archives?", "The archive is in the cellar."),
            ("How happy was she?", "She was happily surprised."),
            ("Wer ist Eva?", "Eva kommt am Montag."),
            ("Was steht in RX-480?", "Die RX 480 ist defekt."),
            ("Was war 2026 geplant?", "Umzug im Mai 2026"),
            ("Où est le café?", "Le cafe ouvre à neuf heures."),
        ] {
            assert!(finds(question, card), "{question} / {card}");
        }
    }

    #[test]
    fn what_only_looks_like_the_word_is_not_found() {
        for (question, card) in [
            ("Welche Art?", "Der Artikel ist fertig."),
            ("Wer ist Eva?", "Evakuierung am Montag."),
            ("Die Reise", "Der Preis ist gestiegen."),
            // Only fillers, of either language.
            (
                "Was hat er denn da gemacht?",
                "Was hat das denn mit mir zu tun?",
            ),
            ("What did you have?", "What did we do about that?"),
            ("Und?", "Und dann?"),
            ("", "Irgendwas"),
        ] {
            assert!(!finds(question, card), "{question} / {card}");
        }
    }

    #[test]
    fn a_long_message_is_searched_for_its_longest_words() {
        let message = (0..40).map(|n| format!("wort{}{n:02} ", "x".repeat(n)));
        let words = words_of(&message.collect::<String>());
        assert_eq!(words.len(), MOST_WORDS);
        assert!(words[0].is(&format!("wort{}39", "x".repeat(39))));
        assert!(!words.iter().any(|word| word.is("wort00")));
    }
}
