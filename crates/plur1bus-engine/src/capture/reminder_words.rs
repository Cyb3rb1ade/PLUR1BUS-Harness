//! A message cut into the words, numbers and marks that the reading of a reminder works on.
//!
//! What someone quotes is not what they ask for: a quotation, a quoted line or a piece of code is one
//! token here, and its words count for nothing.

use std::ops::Range;

use super::reminder_time::{measures, month};

/// The word of a quotation. No mark of a message reads like this.
pub(super) const QUOTED: &str = "\"\"";

/// Words separated by spaces, in the form of [`Token::word`].
pub(super) struct Words(pub(super) &'static str);

impl Words {
    pub(super) fn has(&self, word: &str) -> bool {
        self.0.split(' ').any(|known| known == word)
    }
}

/// One word, number, mark or quotation of a message.
#[derive(Clone, Debug)]
pub(super) struct Token {
    /// In lower case, umlauts as two letters, `a.m.` as `am`. A line break is `\n`.
    pub(super) word: String,
    /// Where it stands in the message, in bytes.
    pub(super) span: Range<usize>,
    /// Nothing stands between it and the token before.
    pub(super) joined: bool,
    capital: bool,
}

/// The word at a position, or an empty one past the end.
pub(super) fn word(tokens: &[Token], at: usize) -> &str {
    tokens.get(at).map_or("", |token| token.word.as_str())
}

/// Whether a token is a mark and says nothing: a comma, a dash, an emoji.
pub(super) fn mark(word: &str) -> bool {
    word != QUOTED && !word.starts_with(char::is_alphanumeric)
}

pub(super) fn tokens(message: &str) -> Vec<Token> {
    let mut found: Vec<Token> = Vec::new();
    let mut at = 0;
    while let Some(first) = message[at..].chars().next() {
        if first.is_whitespace() && first != '\n' {
            at += first.len_utf8();
            continue;
        }
        let rest = &message[at..];
        let quoted = quotation(message, at);
        let length = quoted.unwrap_or_else(|| match first {
            _ if first.is_ascii_digit() => number(rest),
            _ if first.is_alphabetic() => letters(rest),
            _ => first.len_utf8(),
        });
        let word = match quoted {
            Some(_) => QUOTED.to_owned(),
            None => fold(&rest[..length]),
        };
        found.push(Token {
            word,
            span: at..at + length,
            joined: found.last().is_some_and(|last| last.span.end == at),
            capital: first.is_uppercase(),
        });
        at += length;
    }
    found
}

/// The sentences of a message, as ranges of its tokens without the mark at the end. What follows a
/// colon at the end of a line is a list and belongs to the sentence before it.
pub(super) fn sentences(tokens: &[Token]) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let (mut start, mut list) = (0, false);
    for (at, token) in tokens.iter().enumerate() {
        let before = at.checked_sub(1).map_or("", |at| word(tokens, at));
        let ends = match token.word.as_str() {
            "\n" if word(tokens, at + 1) == "\n" => {
                list = false;
                true
            }
            "\n" if before == ":" => {
                list = true;
                false
            }
            "\n" => !list && before != ",",
            "!" | "?" | ";" | "…" => !list,
            "." => !list && full_stop(tokens, at),
            _ => false,
        };
        if ends {
            found.push(start..at);
            start = at + 1;
        }
    }
    found.push(start..tokens.len());
    found.retain(|range| !range.is_empty());
    found
}

/// Words written with a full stop, beside single letters.
const SHORT: Words = Words(
    "min mins std stdn sek sec hr hrs ca nr dr str tel evtl ggf bzw jan feb mar apr jun jul aug \
     sep sept okt oct nov dez dec mo di mi do fr sa so mon tue wed thu fri sat sun",
);

fn full_stop(tokens: &[Token], at: usize) -> bool {
    let (Some(before), Some(next)) = (
        at.checked_sub(1).and_then(|at| tokens.get(at)),
        tokens.get(at + 1),
    ) else {
        return true;
    };
    // `example.com`, and all but the last of three stops.
    if next.joined && next.word != "\n" {
        return false;
    }
    if before.word.starts_with(|c: char| c.is_ascii_digit()) {
        // "am 3. Januar", "am 3.1. um neun": the stop makes an ordinal.
        let ordinal = before.word.bytes().all(|b| b.is_ascii_digit() || b == b'.');
        return !ordinal || next.capital && month(&next.word).is_none();
    }
    !SHORT.has(&before.word) && before.word.chars().count() > 1
}

/// The length of a quotation that begins here.
fn quotation(message: &str, at: usize) -> Option<usize> {
    let rest = &message[at..];
    let begins_line = || {
        message[..at]
            .rsplit('\n')
            .next()
            .is_none_or(|line| line.trim().is_empty())
    };
    if rest.starts_with('>') && begins_line() {
        return Some(rest.find('\n').unwrap_or(rest.len()));
    }
    if let Some(code) = rest.strip_prefix("```") {
        return Some(code.find("```").map_or(rest.len(), |end| end + 6));
    }
    let open = rest.chars().next()?;
    let (close, apostrophe) = match open {
        '„' => ("“”\"", false),
        '“' => ("”“", false),
        '"' => ("\"", false),
        '»' => ("«", false),
        '«' => ("»", false),
        '`' => ("`", false),
        '‚' => ("‘’", true),
        '‘' => ("’", true),
        '\'' if !message[..at].ends_with(char::is_alphanumeric) => ("'", true),
        _ => return None,
    };
    let inside = rest[open.len_utf8()..].split("\n\n").next()?;
    let (end, mark) = inside.char_indices().find(|(end, c)| {
        // The mark in "geht's" closes nothing.
        let within = || {
            inside[..*end].ends_with(char::is_whitespace)
                || inside[end + c.len_utf8()..].starts_with(char::is_alphanumeric)
        };
        close.contains(*c) && !(apostrophe && within())
    })?;
    Some(open.len_utf8() + end + mark.len_utf8())
}

/// `9`, `9:30`, `1,5`, `3.1.2027`, `2026-12-31`. `24-Stunden-Dienst` is one word, `10-minute` is not.
fn number(rest: &str) -> usize {
    let bytes = rest.as_bytes();
    let digit = |at: usize| bytes.get(at).is_some_and(u8::is_ascii_digit);
    let mut end = 0;
    while digit(end)
        || matches!(bytes.get(end), Some(b'.' | b':' | b',' | b'/' | b'-')) && digit(end + 1)
    {
        end += 1;
    }
    let compound = rest[end..].strip_prefix('-').map_or("", |name| {
        let length = name.find(|c: char| !c.is_alphabetic() && c != '-');
        &name[..length.unwrap_or(name.len())]
    });
    match compound.rsplit('-').next() {
        Some(last) if !last.is_empty() && !measures(&fold(last)) => end + 1 + compound.len(),
        _ => end,
    }
}

/// A word: letters with an apostrophe or a hyphen between them, or an abbreviation like `z.B.`.
fn letters(rest: &str) -> usize {
    let (mut end, mut length) = (0, 0);
    let mut chars = rest.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let letter = c.is_alphabetic() || ('\u{300}'..='\u{36f}').contains(&c);
        // "5-Minuten-Timer": the unit is a word of its own.
        let between = matches!(c, '\'' | '’' | '-')
            && chars.peek().is_some_and(|(_, next)| next.is_alphabetic())
            && !(c == '-' && measures(&fold(&rest[..at])));
        if !(letter || between) {
            break;
        }
        end = at + c.len_utf8();
        length += 1;
    }
    match &rest.as_bytes()[end..] {
        [b'.', next, after @ ..] if length == 1 && next.is_ascii_alphabetic() => {
            match after.first() {
                Some(b'.') => end + 3,
                Some(more) if more.is_ascii_alphanumeric() => end,
                _ => end + 2,
            }
        }
        _ => end,
    }
}

fn fold(raw: &str) -> String {
    let word = raw.starts_with(char::is_alphabetic);
    let mut folded = String::with_capacity(raw.len());
    for c in raw.chars().flat_map(char::to_lowercase) {
        match c {
            'ä' => folded.push_str("ae"),
            'ö' => folded.push_str("oe"),
            'ü' => folded.push_str("ue"),
            'ß' => folded.push_str("ss"),
            // An umlaut written as a letter and its dots.
            '\u{308}' => folded.push('e'),
            '’' => folded.push('\''),
            '.' if word => {}
            c => folded.push(c),
        }
    }
    folded
}
