//! Words of a text and how two of them are compared, shared by the anchors of a question and the windows of a card.

use crate::text::js::nfc;
use std::borrow::Cow;

/// A run of letters and digits and where it starts.
#[derive(Clone, Copy, Debug)]
pub(super) struct Word<'a> {
    pub text: &'a str,
    pub at: usize,
}

impl Word<'_> {
    pub fn end(&self) -> usize {
        self.at + self.text.len()
    }

    pub fn is_capital(&self) -> bool {
        self.text.chars().next().is_some_and(char::is_uppercase)
    }

    pub fn is_number(&self) -> bool {
        self.text.chars().all(char::is_numeric)
    }
}

pub(super) fn words(text: &str) -> Vec<Word<'_>> {
    let mut words = Vec::new();
    let mut start = None;
    for (at, letter) in text.char_indices().chain([(text.len(), ' ')]) {
        match (letter.is_alphanumeric(), start) {
            (true, None) => start = Some(at),
            (false, Some(from)) => {
                words.push(Word {
                    text: &text[from..at],
                    at: from,
                });
                start = None;
            }
            _ => {}
        }
    }
    words
}

/// As much of a text as fits into so many bytes.
pub(super) fn beginning(text: &str, bytes: usize) -> &str {
    let mut end = text.len().min(bytes);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// A mark that stands alone (a decomposed umlaut) would end a word, so such a text is composed first.
pub(super) fn composed(text: &str) -> Cow<'_, str> {
    if text.chars().any(|c| ('\u{300}'..='\u{36f}').contains(&c)) {
        Cow::Owned(nfc(text))
    } else {
        Cow::Borrowed(text)
    }
}

/// Lower case, and umlauts as they are written without them: `Müller` is `mueller`.
pub(super) fn folded(word: &str) -> impl Iterator<Item = char> + '_ {
    word.chars()
        .flat_map(char::to_lowercase)
        .flat_map(|letter| {
            let (first, second) = match letter {
                'ä' => ('a', Some('e')),
                'ö' => ('o', Some('e')),
                'ü' => ('u', Some('e')),
                'ß' => ('s', Some('s')),
                other => (other, None),
            };
            std::iter::once(first).chain(second)
        })
}

pub(super) fn fold(word: &str) -> String {
    folded(word).collect()
}

/// Whether `word` is the folded `base` in another case or number: `Evas` and `Eva`, `Server` and `Servern`.
pub(super) fn inflects(word: &str, base: &str) -> bool {
    let endings: &[&str] = if base.len() < 5 {
        &["", "s"]
    } else {
        &["", "s", "es", "n", "en", "e"]
    };
    let mut letters = folded(word);
    let mut rest = base;
    while let Some(expected) = rest.chars().next() {
        match letters.next() {
            Some(letter) if letter == expected => rest = &rest[expected.len_utf8()..],
            Some(_) => return false,
            None => return endings.contains(&rest),
        }
    }
    let tail: String = letters.collect();
    endings.contains(&tail.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_keeps_its_place_and_a_decomposed_umlaut_stays_one_word() {
        let text = "Müllers NAS (alt): 10.0.0.5 🎉ok";
        let found = words(text);
        let texts: Vec<_> = found.iter().map(|word| word.text).collect();
        assert_eq!(texts, ["Müllers", "NAS", "alt", "10", "0", "0", "5", "ok"]);
        assert!(found
            .iter()
            .all(|word| &text[word.at..word.end()] == word.text));
        let apart = "Mu\u{308}ller";
        assert_eq!(words(apart).len(), 2);
        assert_eq!(words(&composed(apart))[0].text, "Müller");
        assert!(matches!(composed("Müller"), Cow::Borrowed(_)));
        let parts = [0, 1, 2, 3, 99].map(|bytes| beginning("Mü🎉", bytes));
        assert_eq!(parts, ["", "M", "M", "Mü", "Mü🎉"]);
    }

    #[test]
    fn endings_of_a_case_or_number_do_not_make_another_word() {
        for (word, base) in [
            ("Evas", "eva"),
            ("Eva", "evas"),
            ("MÜLLER", "mueller"),
            ("Servern", "server"),
            ("Server", "servern"),
            ("Straße", "strasse"),
        ] {
            assert!(inflects(word, base), "{word} {base}");
        }
        for (word, base) in [("Evan", "eva"), ("Serverraum", "server"), ("Ev", "eva")] {
            assert!(!inflects(word, base), "{word} {base}");
        }
    }
}
