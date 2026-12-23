//! The rule classifier of plugin 7.29.3 `classifySensitivityByRules`: regular expressions over the text, no
//! model, no network, deterministic.
//!
//! The text is NFC-normalized first. `regress` has ECMAScript syntax and ASCII word boundaries. Under the
//! plugin's `/iu` flags, JavaScript also lets the long s (U+017F) count as the word character `s` for `\b` and
//! `\w` (the Kelvin sign is already `K` after NFC); the case-sensitive `/u` patterns do not. So the `/iu`
//! patterns see the text with the long s folded and the `/u` patterns see it as it is.
//!
//! `regress` backtracks, and some patterns are quadratic on some texts (a long run of `A.A.A.` for the
//! address pattern). The classifier therefore spends at most [`step_budget`] matcher steps on one text,
//! a bound that grows linearly with its length (R-RS2-m). A text that runs out is confidential. Within
//! the budget the answer is the plugin's.

use super::{tables, Level};
use crate::text::js::nfc;
use regress::Regex;
use std::sync::LazyLock;

/// Steps every text may cost, however short.
const BASE_STEPS: usize = 100_000;
/// Further steps per UTF-16 code unit of the text. Ordinary long text was measured at 50 to 830 steps per
/// unit over all patterns.
const STEPS_PER_UNIT: usize = 2_000;

/// The matcher steps all patterns together may spend on a text of `units` UTF-16 code units.
pub(super) fn step_budget(units: usize) -> usize {
    BASE_STEPS.saturating_add(units.saturating_mul(STEPS_PER_UNIT))
}

/// What the rules decided about one text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct RuleVerdict {
    /// `banal`, `personal` or `confidential`; never unclassified.
    pub(super) level: Level,
    /// The confidential categories that matched, in the plugin's order and under the plugin's names
    /// (`health`, `finance`, `relationship`, `family`, `credentials`, `address`, `legal`).
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "compared with the plugin's recorded categories in tests"
        )
    )]
    pub(super) categories: Vec<&'static str>,
}

struct Compiled {
    regex: Regex,
    fold_long_s: bool,
}

pub(super) struct Lexicon {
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

/// `None` if any entry does not compile.
pub(super) fn build(
    confidential: &[(&'static str, &[tables::Pattern])],
    personal: &[tables::Pattern],
) -> Option<Lexicon> {
    Some(Lexicon {
        confidential: confidential
            .iter()
            .map(|&(category, patterns)| Some((category, compile(patterns)?)))
            .collect::<Option<_>>()?,
        personal: compile(personal)?,
    })
}

/// `None` only if a table entry stopped compiling; the classifier then fails closed.
pub(super) static LEXICON: LazyLock<Option<Lexicon>> =
    LazyLock::new(|| build(&tables::CONFIDENTIAL, &tables::PERSONAL));

/// A text as the patterns read it.
pub(super) struct Prepared {
    plain: Vec<u16>,
    folded: Vec<u16>,
}

impl Prepared {
    pub(super) fn new(text: &str) -> Self {
        let plain = nfc(text).encode_utf16().collect::<Vec<_>>();
        let folded = plain
            .iter()
            .map(|&unit| if unit == 0x17f { u16::from(b's') } else { unit })
            .collect();
        Self { plain, folded }
    }

    pub(super) fn units(&self) -> usize {
        self.plain.len()
    }
}

/// Classify a text by the plugin's rules: any confidential category makes it `confidential`; otherwise two or
/// more distinct personal patterns make it `personal`; otherwise it is `banal`.
///
/// Without a usable rule table, or when the step budget runs out, the answer is `confidential`: a text
/// nobody could read to the end is not shown elsewhere.
pub(super) fn classify_by_rules(text: &str) -> RuleVerdict {
    let text = Prepared::new(text);
    let mut steps_left = step_budget(text.units());
    classify_within(LEXICON.as_ref(), &text, &mut steps_left)
}

/// The classifier with its table and its remaining steps given.
pub(super) fn classify_within(
    lexicon: Option<&Lexicon>,
    text: &Prepared,
    steps_left: &mut usize,
) -> RuleVerdict {
    let Some(lexicon) = lexicon else {
        return RuleVerdict {
            level: Level::Confidential,
            categories: Vec::new(),
        };
    };
    let mut exhausted = false;
    let mut matches = |pattern: &Compiled| {
        if exhausted {
            return false;
        }
        let input = if pattern.fold_long_s {
            &text.folded
        } else {
            &text.plain
        };
        pattern
            .regex
            .test_utf16_with_budget(input, 0, steps_left)
            .unwrap_or_else(|_| {
                exhausted = true;
                false
            })
    };
    let mut categories = Vec::new();
    for (category, patterns) in &lexicon.confidential {
        if patterns.iter().any(&mut matches) {
            categories.push(*category);
        }
    }
    let personal = categories.is_empty()
        && lexicon
            .personal
            .iter()
            .filter(|pattern| matches(pattern))
            .nth(1)
            .is_some();
    let level = if exhausted || !categories.is_empty() {
        Level::Confidential
    } else if personal {
        Level::Personal
    } else {
        Level::Banal
    };
    RuleVerdict { level, categories }
}
