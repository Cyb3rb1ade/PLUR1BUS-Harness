//! The rule classifier of plugin 7.29.3 `classifySensitivityByRules`: regular expressions over the text, no
//! model, no network, deterministic.
//!
//! The text is NFC-normalized first. `regress` has ECMAScript syntax and ASCII word boundaries. Under the
//! plugin's `/iu` flags, JavaScript also lets the long s (U+017F) count as the word character `s` for `\b` and
//! `\w` (the Kelvin sign is already `K` after NFC); the case-sensitive `/u` patterns do not. So the `/iu`
//! patterns see the text with the long s folded and the `/u` patterns see it as it is.

use super::{tables, Level};
use crate::text::js::nfc;
use regress::Regex;
use std::sync::LazyLock;

/// What the rules decided about one text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RuleVerdict {
    /// `banal`, `personal` or `confidential`; never unclassified.
    pub level: Level,
    /// The confidential categories that matched, in the plugin's order and under the plugin's names
    /// (`health`, `finance`, `relationship`, `family`, `credentials`, `address`, `legal`).
    pub categories: Vec<&'static str>,
}

struct Compiled {
    regex: Regex,
    fold_long_s: bool,
}

struct Lexicon {
    confidential: Vec<(&'static str, Vec<Compiled>)>,
    personal: Vec<Compiled>,
}

fn compile(patterns: &[tables::Pattern]) -> Option<Vec<Compiled>> {
    patterns
        .iter()
        .map(|&(source, flags)| {
            Regex::with_flags(source, flags).ok().map(|regex| Compiled {
                regex,
                fold_long_s: flags == "iu",
            })
        })
        .collect()
}

fn build() -> Option<Lexicon> {
    let mut confidential = Vec::with_capacity(tables::CONFIDENTIAL.len());
    for (category, patterns) in tables::CONFIDENTIAL {
        confidential.push((category, compile(patterns)?));
    }
    Some(Lexicon {
        confidential,
        personal: compile(&tables::PERSONAL)?,
    })
}

/// `None` only if a table entry stopped compiling; a test covers that, and the classifier then fails closed.
static LEXICON: LazyLock<Option<Lexicon>> = LazyLock::new(build);

/// Whether the rule tables compiled. A test asserts it; the classifier answers `confidential` when it is false.
#[must_use]
pub fn lexicon_available() -> bool {
    LEXICON.is_some()
}

/// Classify a text by the plugin's rules: any confidential category makes it `confidential`; otherwise two or
/// more distinct personal patterns make it `personal`; otherwise it is `banal`.
///
/// Without a usable rule table the answer is `confidential` with no category: a text nobody could read is not
/// shown elsewhere.
#[must_use]
pub fn classify_by_rules(text: &str) -> RuleVerdict {
    let Some(lexicon) = LEXICON.as_ref() else {
        return RuleVerdict {
            level: Level::Confidential,
            categories: Vec::new(),
        };
    };
    let normalized = nfc(text);
    let folded = normalized.replace('\u{17f}', "s");
    let matches = |pattern: &Compiled| {
        let input = if pattern.fold_long_s {
            &folded
        } else {
            &normalized
        };
        pattern.regex.find(input).is_some()
    };
    let categories = lexicon
        .confidential
        .iter()
        .filter(|(_, patterns)| patterns.iter().any(matches))
        .map(|(category, _)| *category)
        .collect::<Vec<_>>();
    let level = if !categories.is_empty() {
        Level::Confidential
    } else if lexicon
        .personal
        .iter()
        .filter(|pattern| matches(pattern))
        .nth(1)
        .is_some()
    {
        Level::Personal
    } else {
        Level::Banal
    };
    RuleVerdict { level, categories }
}
