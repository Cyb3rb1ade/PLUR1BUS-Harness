//! `recall.lexicalArm.germanVariants`: other forms of the German words of a question, and compounds taken apart and put
//! together (Ü48).
//!
//! The word index holds Snowball stems (`text::analyzer`), so "Häuser" finds "Haus" without this. The stemmer does not
//! bring "gebucht", "Buchung" and "buchen" together, and for the index "Fahrradreparatur" is one word that has nothing
//! to do with "die Reparatur des Fahrrads". Both are looked for here, by rules and without a dictionary. A rule that
//! makes a word nobody uses costs nothing, because no card has it. The parts of a compound count only together: "Fahrrad"
//! alone is another question than "Fahrradreparatur".
//!
//! Nothing here changes the index or what the question itself finds. What the rules find is a list of its own.

use crate::text::analyzer::{analyze_de, german_stem, german_words, reads_english};
use std::collections::{BTreeSet, HashSet};

/// How many words of a question are looked at. A pasted document is no question.
const MAX_WORDS: usize = 24;
/// A shorter word is not taken for a compound, and no shorter piece for a part of one.
const COMPOUND: usize = 9;
const PART: usize = 4;
/// How far apart two words may stand that could be one compound: "Reparatur des alten Fahrrads".
const REACH: usize = 3;
/// What German puts between the parts of a compound.
const LINKS: [&str; 7] = ["", "s", "es", "n", "en", "er", "e"];
/// Verb prefixes that stand in front of the "ge" of a participle: "abgeholt".
const SEPARABLE: [&str; 16] = [
    "ab", "an", "auf", "aus", "bei", "ein", "fest", "her", "hin", "los", "mit", "nach", "vor",
    "weg", "zu", "zuruck",
];
/// Verb prefixes that take the place of the "ge": "bestellt", "verkauft".
const FIXED: [&str; 9] = [
    "be", "emp", "ent", "er", "miss", "uber", "unter", "ver", "zer",
];
/// Ends in "-ung" and comes from no verb. Without its ending it is another common word.
const NO_VERB: [&str; 1] = ["zeitung"];

/// What to look for besides the words of a question.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Variants {
    /// Index terms of which one is enough.
    any: BTreeSet<String>,
    /// The two parts of a compound. A card needs both.
    both: BTreeSet<(String, String)>,
}

impl Variants {
    /// `None` for a question that reads English, and for one whose words have no other form.
    pub(crate) fn of(query: &str) -> Option<Self> {
        if reads_english(query) {
            return None;
        }
        let mut words = german_words(query);
        words.truncate(MAX_WORDS);
        let mut variants = Self::default();
        for (_, word) in &words {
            variants.any.extend(relatives(word));
            variants.both.extend(parts(word));
        }
        for (at, (place, word)) in words.iter().enumerate() {
            let near = words[at + 1..]
                .iter()
                .take_while(|(other, _)| other - place <= REACH);
            for (_, other) in near {
                variants.any.extend(joined(word, other));
                variants.any.extend(joined(other, word));
            }
        }
        let asked = analyze_de(query).into_iter().collect::<HashSet<_>>();
        variants.any.retain(|term| !asked.contains(term));
        (!variants.any.is_empty() || !variants.both.is_empty()).then_some(variants)
    }

    /// Every term the index is asked for.
    pub(crate) fn terms(&self) -> Vec<String> {
        let parts = self.both.iter().flat_map(|(left, right)| [left, right]);
        let terms = self.any.iter().chain(parts).cloned();
        terms.collect::<BTreeSet<_>>().into_iter().collect()
    }

    /// Whether a card has one of the variants. The index also names cards with one part of a compound.
    pub(crate) fn fit(&self, text: &str) -> bool {
        let terms = analyze_de(text).into_iter().collect::<HashSet<_>>();
        self.any.iter().any(|term| terms.contains(term))
            || self
                .both
                .iter()
                .any(|(left, right)| terms.contains(left) && terms.contains(right))
    }
}

/// Words made from the same verb, as the index holds them.
fn relatives(word: &str) -> BTreeSet<String> {
    let mut terms = BTreeSet::new();
    for base in bases(word) {
        let (prefix, verb) = SEPARABLE
            .iter()
            .find_map(|prefix| {
                let verb = base.strip_prefix(prefix)?;
                (long(verb) >= 3).then_some((*prefix, verb))
            })
            .unwrap_or(("", &base));
        let mut forms = vec![
            format!("{base}en"),
            format!("{base}t"),
            format!("{base}ung"),
            format!("ge{base}t"),
            format!("ge{base}en"),
        ];
        if !prefix.is_empty() {
            forms.push(format!("{prefix}ge{verb}t"));
            forms.push(format!("{prefix}ge{verb}en"));
        }
        if base.ends_with('i') {
            // "repari" is what the stemmer leaves of "reparieren".
            forms.extend([format!("{base}ert"), format!("{base}erung")]);
        }
        terms.extend(forms.iter().map(|form| german_stem(form)));
    }
    terms
}

/// What the stems of a verb, its participle and the noun in "-ung" have in common.
fn bases(word: &str) -> BTreeSet<String> {
    let stem = german_stem(word);
    let mut bases = BTreeSet::from([stem.clone()]);
    let verb = |middle: &str| (long(middle) >= 3).then(|| german_stem(&format!("{middle}en")));
    for form in [word, stem.as_str()] {
        // "gekauft", "gefahren", "abgeholt"
        for prefix in std::iter::once("").chain(SEPARABLE) {
            let middle = form
                .strip_prefix(prefix)
                .and_then(|rest| rest.strip_prefix("ge"))
                .and_then(|rest| rest.strip_suffix('t').or_else(|| rest.strip_suffix("en")));
            if let Some(verb) = middle.and_then(verb) {
                bases.insert(format!("{prefix}{verb}"));
            }
        }
        // "repariert", "bestellt"
        if form.ends_with("iert") || FIXED.iter().any(|prefix| form.starts_with(prefix)) {
            bases.extend(form.strip_suffix('t').and_then(verb));
        }
        // "Buchung"
        if let Some(middle) = form
            .strip_suffix("ung")
            .filter(|_| !NO_VERB.contains(&form))
        {
            bases.extend(
                Some(middle)
                    .filter(|rest| long(rest) >= PART)
                    .and_then(verb),
            );
        }
    }
    bases.retain(|base| long(base) >= 3);
    bases
}

/// Every way to cut a long word in two.
fn parts(word: &str) -> BTreeSet<(String, String)> {
    let letters = word.char_indices().map(|(at, _)| at).collect::<Vec<_>>();
    if letters.len() < COMPOUND {
        return BTreeSet::new();
    }
    (PART..=letters.len() - PART)
        .map(|cut| word.split_at(letters[cut]))
        .filter(|(left, right)| spoken(left) && spoken(right))
        .map(|(left, right)| (german_stem(left), german_stem(right)))
        .filter(|(left, right)| long(left) >= 3 && long(right) >= 3 && left != right)
        .collect()
}

/// Two words as one, with each thing that can stand between them.
fn joined(first: &str, second: &str) -> Vec<String> {
    if long(first) < 3 || long(second) < 3 {
        return Vec::new();
    }
    let stem = german_stem(first);
    LINKS
        .iter()
        .map(|link| format!("{stem}{link}{second}"))
        .chain([format!("{first}{second}")])
        .map(|word| german_stem(&word))
        .collect()
}

fn spoken(part: &str) -> bool {
    part.contains(['a', 'e', 'i', 'o', 'u', 'y'])
}

fn long(word: &str) -> usize {
    word.chars().count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finds(question: &str, card: &str) -> bool {
        Variants::of(question).is_some_and(|variants| variants.fit(card))
    }

    #[test]
    fn a_compound_and_its_parts_find_each_other() {
        for (question, card) in [
            (
                "Was kostet die Fahrradreparatur?",
                "Die Reparatur vom Fahrrad kostet nicht viel.",
            ),
            (
                "Was kostet die Reparatur des Fahrrads?",
                "Fahrradreparatur am Dienstag abholen",
            ),
            (
                "Wo liegt der Arbeitsvertrag?",
                "Der Vertrag für die Arbeit liegt im Ordner.",
            ),
            (
                "Wo liegt der Vertrag für die Arbeit?",
                "Arbeitsvertrag im blauen Ordner",
            ),
            (
                "Welche Sonnenbrille?",
                "Die Brille gegen die Sonne ist kaputt.",
            ),
        ] {
            assert!(finds(question, card), "{question} / {card}");
        }
    }

    #[test]
    fn one_part_alone_is_another_question() {
        for card in [
            "Das Fahrrad steht im Keller.",
            "Die Reparatur der Heizung ist fertig.",
            "Nichts davon.",
        ] {
            assert!(!finds("Was kostet die Fahrradreparatur?", card), "{card}");
        }
    }

    #[test]
    fn a_verb_its_participle_and_its_noun_find_each_other() {
        for (question, card) in [
            ("Hast du den Flug gebucht?", "Buchung für Montag bestätigt"),
            ("Wann war die Buchung?", "Am Montag das Zimmer gebucht"),
            ("Wer wollte das Zimmer buchen?", "Anna hat es gebucht."),
            ("Wer hat das Auto repariert?", "Tom kann es reparieren."),
            ("Wer soll das Auto reparieren?", "Tom hat es repariert."),
            ("Wer hat das Paket abgeholt?", "Tom will es abholen."),
            ("Wer soll das Paket abholen?", "Tom hat es abgeholt."),
            ("Hast du Schrauben gekauft?", "Schrauben kaufen"),
            ("Hast du das Regal bestellt?", "Regal bestellen"),
        ] {
            assert!(finds(question, card), "{question} / {card}");
        }
    }

    #[test]
    fn a_question_that_reads_english_has_no_german_variants() {
        assert_eq!(
            Variants::of("What did they say about the something repair?"),
            None
        );
        assert_eq!(Variants::of(""), None);
    }

    #[test]
    fn a_newspaper_is_not_about_time() {
        assert!(!finds("Wo ist die Zeitung?", "Keine Zeit am Freitag"));
    }

    #[test]
    fn a_pasted_document_stays_bounded() {
        let long = "Wohnungsbaugenossenschaftsvorsitzender Sommerfest ".repeat(400);
        let Some(variants) = Variants::of(&long) else {
            unreachable!("long words have parts")
        };
        assert!(variants.terms().len() < 1_500, "{}", variants.terms().len());
    }
}
