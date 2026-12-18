//! Confidentiality level of a memory card (RS2-2, shadow).
//!
//! Three levels, `banal` < `personal` < `confidential` (plugin 7.29.3 `lib/sensitivity.js`), plus
//! `Unclassified` for a card nobody has judged. Three kinds of evidence meet here and the strictest wins
//! (owner decision D140, mixed operation):
//!
//! - the plugin columns `sensitivity` and `sensitivitySource` of the row ([`SensitivityColumns`]),
//! - the plugin's rules over the card's current text ([`classify_by_rules`]),
//! - the Harness categories of the card, once a [`SensitivitySource`] supplies them (V7, not wired yet).
//!   The categories `relationship`, `legal` and `confidential` of D140 count as confidential, as do the
//!   existing `health`, `financial`, `credential` and `identity`; `personal` counts as personal; a category
//!   or a source this module does not know counts as confidential, so unknown data never relaxes a level.
//!
//! The rules read the current text and can only raise a level. A card without a stored verdict stays
//! `Unclassified` unless the rules find it confidential, so reading rules at request time never makes an
//! unjudged card shareable (R5 treats `Unclassified` like `confidential` for foreign chats).
//!
//! A library with no caller on a read, write or job path: nothing filters or stores a level, and no card text
//! leaves this module. No model is called. The group model verdict (R6, R12) is a later task.

mod rules;
mod tables;

pub use rules::{classify_by_rules, lexicon_available, RuleVerdict};

use crate::text::js::{js_to_lower_case, js_trim};
use serde_json::Value;

/// How private a card is, least to most.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Level {
    /// Nobody has judged the card, or the stored value is not a level.
    #[default]
    Unclassified,
    /// May be mentioned in another chat.
    Banal,
    /// About a person's life, still harmless.
    Personal,
    /// Health, money, relationships, family conflicts, addresses, credentials, legal matters.
    Confidential,
}

impl Level {
    /// The plugin's word for the level; empty for [`Self::Unclassified`].
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unclassified => "",
            Self::Banal => "banal",
            Self::Personal => "personal",
            Self::Confidential => "confidential",
        }
    }

    /// `normalizeSensitivity`: trimmed and lower-cased, anything unknown is unclassified.
    #[must_use]
    pub fn parse(text: &str) -> Self {
        match js_to_lower_case(js_trim(text)).as_str() {
            "banal" => Self::Banal,
            "personal" => Self::Personal,
            "confidential" => Self::Confidential,
            _ => Self::Unclassified,
        }
    }
}

/// Who decided the stored level: the plugin's rules or a language model.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ColumnSource {
    /// No level stored.
    #[default]
    None,
    /// The plugin's rules at capture (also the default for a level stored without a source).
    Rules,
    /// A model verdict stored by the plugin. Not a current verdict about this card.
    Llm,
}

/// The `sensitivity` and `sensitivitySource` columns of one row.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SensitivityColumns {
    level: Level,
    source: ColumnSource,
}

impl SensitivityColumns {
    /// From the two column texts. An unknown level is unclassified and has no source; a level with an
    /// unknown or empty source came from the rules, as in `effectiveSensitivity`.
    #[must_use]
    pub fn new(sensitivity: &str, source: &str) -> Self {
        let level = Level::parse(sensitivity);
        if level == Level::Unclassified {
            return Self::default();
        }
        let source = match js_to_lower_case(js_trim(source)).as_str() {
            "llm" => ColumnSource::Llm,
            _ => ColumnSource::Rules,
        };
        Self { level, source }
    }

    /// From a row as the store reads it. An absent or null column is empty; a column that is not text, or a
    /// row that is not an object, is unclassified.
    #[must_use]
    pub fn from_json_row(row: &Value) -> Self {
        let text = |name: &str| match row.get(name) {
            None | Some(Value::Null) => Some(""),
            Some(Value::String(text)) => Some(text.as_str()),
            Some(_) => None,
        };
        match (text("sensitivity"), text("sensitivitySource")) {
            (Some(sensitivity), Some(source)) => Self::new(sensitivity, source),
            _ => Self::default(),
        }
    }

    /// The stored level.
    #[must_use]
    pub fn level(self) -> Level {
        self.level
    }

    /// Who stored it.
    #[must_use]
    pub fn source(self) -> ColumnSource {
        self.source
    }
}

/// A card as far as this module reads it.
#[derive(Clone, Copy, Debug)]
pub struct Card<'a> {
    /// The card id.
    pub id: &'a str,
    /// The card text.
    pub text: &'a str,
    /// The card summary, if any. The rules read it as a field of its own.
    pub summary: Option<&'a str>,
}

/// A verdict of the Harness `memory-sensitivity` store (`MemorySensitivityRecord` without ids and times).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HarnessVerdict {
    /// Category names as the store holds them.
    pub categories: Vec<String>,
    /// `rule`, `manual` or `model`.
    pub source: String,
}

impl HarnessVerdict {
    /// The level these categories stand for. An unknown source or category is confidential; no category from
    /// a known source is banal; only `personal` is personal.
    #[must_use]
    pub fn level(&self) -> Level {
        if !matches!(self.source.as_str(), "rule" | "manual" | "model") {
            return Level::Confidential;
        }
        if self.categories.is_empty() {
            Level::Banal
        } else if self
            .categories
            .iter()
            .all(|category| category == "personal")
        {
            Level::Personal
        } else {
            Level::Confidential
        }
    }
}

/// Where Harness verdicts come from. Not wired to a store yet (V7).
///
/// An implementation returns evidence bound to this card **and** its current text and summary, or `None`:
/// a verdict whose content hash no longer matches, or a verdict of another card, must not be returned.
pub trait SensitivitySource {
    /// The Harness verdict for exactly this card, if there is one.
    fn verdict(&self, card: &Card<'_>) -> Option<HarnessVerdict>;
}

/// The rule level of the card's fields. Each field is judged alone: a personal pattern in the text and
/// another in the summary do not add up to `personal`.
fn rule_level(card: &Card<'_>) -> Level {
    let text = classify_by_rules(card.text).level;
    let summary = card
        .summary
        .map_or(Level::Banal, |s| classify_by_rules(s).level);
    text.max(summary)
}

/// The effective level of a card: the strictest of the stored columns, the Harness verdict and, as a raise
/// only, the current rules (R11).
///
/// With no stored or Harness evidence the card is [`Level::Unclassified`], unless the rules find it
/// confidential. With evidence, the rules can raise the level but never lower it, and a stored `llm`
/// verdict never counts as lower than the rules say now.
#[must_use]
pub fn effective(
    columns: SensitivityColumns,
    card: &Card<'_>,
    harness: Option<&dyn SensitivitySource>,
) -> Level {
    let stored = columns.level();
    let judged = harness
        .and_then(|source| source.verdict(card))
        .map_or(Level::Unclassified, |verdict| verdict.level());
    let evidence = stored.max(judged);
    let rules = rule_level(card);
    if evidence == Level::Unclassified && rules != Level::Confidential {
        return Level::Unclassified;
    }
    evidence.max(rules)
}

#[cfg(test)]
#[expect(
    clippy::unwrap_used,
    reason = "vector tests stop when a recorded decision disagrees with the port"
)]
mod tests;
