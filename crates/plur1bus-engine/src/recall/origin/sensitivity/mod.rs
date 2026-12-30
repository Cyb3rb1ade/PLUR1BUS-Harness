//! Confidentiality of a memory card (RS2-2).
//!
//! Three levels, `banal`, `personal` and `confidential` (plugin 7.29.3 `lib/sensitivity.js`), plus
//! unclassified for a card nobody has judged. Four kinds of evidence meet here and the most restrictive
//! wins (owner decision D140, mixed operation):
//!
//! - the plugin columns `sensitivity` and `sensitivitySource` of the row ([`SensitivityColumns`]),
//! - the plugin's rules over the card's current text, which only raise,
//! - the Harness categories of the card, once a [`SensitivitySource`] supplies them (V7, not wired yet),
//! - the plugin's sidecar verdicts, carried over ([`ImportedVerdicts`]), which only tighten.
//!
//! From the least to the most restrictive: banal, personal, unclassified, confidential. Unclassified
//! stands above personal because the stages of the cut-out let personal cards leave their chat and
//! unclassified cards not; nothing unjudged ever adds up to banal (R-RS2-r).
//!
//! What counts as a judgment:
//!
//! - `banal` needs a model or a person. Rules that found nothing have not judged the card: that holds
//!   for a stored `banal` of the plugin's rules as for empty Harness categories of source `rule`
//!   (R-RS2-k). A stored `personal` of the rules is no judgment either, because a later stage may let
//!   personal cards leave their chat; a stored `confidential` of theirs stays (R-RS27-4).
//! - A level or a source that is there but cannot be read is confidential (R-RS2-j). An absent or blank
//!   one is no judgment.
//!
//! A caller can ask one thing, [`Assessment::may_leave_chat`], which says no whenever in doubt. The
//! levels cannot be compared from outside:
//!
//! ```compile_fail,E0603
//! use plur1bus_engine::recall::origin::sensitivity::Level;
//! ```
//!
//! ```compile_fail,E0369
//! use plur1bus_engine::recall::origin::sensitivity::Assessment;
//!
//! fn rank(left: Assessment, right: Assessment) -> bool {
//!     left < right
//! }
//! ```
//!
//! The read paths ask through [`super::OriginFilter`]; no write or job path does. A new card stores the
//! level of the rules under their own name ([`rule_word`]), which releases nothing. No card text leaves this module, not through `Debug` either. No model is called. The group model verdict
//! (R6, R12) is a later task; [`Assessment::origins`] says what it will need to know.

mod imported;
mod rules;
mod tables;

pub use imported::ImportedVerdicts;

use crate::text::js::{js_to_lower_case, js_trim};
use serde_json::Value;
use std::fmt;

/// How private a card is. Declared from the least to the most restrictive, so that the greater of two
/// is always the one to keep.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Level {
    /// May be mentioned in another chat.
    Banal,
    /// About a person's life, still harmless.
    Personal,
    /// Nobody has judged the card.
    Unclassified,
    /// Health, money, relationships, family conflicts, addresses, credentials, legal matters.
    Confidential,
}

impl Level {
    /// A stored level word: trimmed and lower-cased as `normalizeSensitivity` does it.
    fn read(text: &str) -> Stored<Self> {
        match js_to_lower_case(js_trim(text)).as_str() {
            "" => Stored::Missing,
            "banal" => Stored::Is(Self::Banal),
            "personal" => Stored::Is(Self::Personal),
            "confidential" => Stored::Is(Self::Confidential),
            _ => Stored::Unreadable,
        }
    }
}

/// A stored word as it was found.
#[derive(Clone, Copy)]
enum Stored<T> {
    Missing,
    Is(T),
    Unreadable,
}

/// Which kinds of evidence a result rests on (R-RS2-s).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Origins {
    /// Rules: the plugin's over the current text, or the Harness scanner.
    pub rules: bool,
    /// A current model verdict of the Harness about this card and text.
    pub model: bool,
    /// A person's verdict in the Harness.
    pub manual: bool,
    /// A verdict imported from the plugin's sidecar. Never a current one.
    pub imported: bool,
    /// The stored columns of the row: the plugin's rules or an earlier model.
    pub column: bool,
    /// Something was there and could not be read.
    pub unreadable: bool,
}

impl Origins {
    fn union(self, other: Self) -> Self {
        Self {
            rules: self.rules || other.rules,
            model: self.model || other.model,
            manual: self.manual || other.manual,
            imported: self.imported || other.imported,
            column: self.column || other.column,
            unreadable: self.unreadable || other.unreadable,
        }
    }
}

/// What is known about how private a card is, and from where.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Assessment {
    level: Level,
    origins: Origins,
}

impl Assessment {
    /// May this card leave the chat it was made in? Only a card judged banal may. Unclassified,
    /// personal and confidential cards may not, as long as no stage of the cut-out says otherwise.
    #[must_use]
    pub fn may_leave_chat(&self) -> bool {
        self.level == Level::Banal
    }

    /// Where the result comes from.
    #[must_use]
    pub fn origins(&self) -> Origins {
        self.origins
    }

    /// The assessment of something made from both: the more restrictive of the two, so an unjudged part
    /// keeps a banal one from leaving.
    #[must_use]
    pub fn merged(self, other: Self) -> Self {
        Self {
            level: self.level.max(other.level),
            origins: self.origins.union(other.origins),
        }
    }
}

/// The `sensitivity` and `sensitivitySource` columns of one row.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SensitivityColumns {
    /// The judgment the row holds, if it holds one.
    judged: Option<Level>,
    unreadable: bool,
}

impl SensitivityColumns {
    /// From the two column texts. A level without a source came from the rules, as in the plugin's
    /// `effectiveSensitivity`. A level or a source that is neither blank nor a known word makes the row
    /// confidential.
    #[must_use]
    pub fn new(sensitivity: &str, source: &str) -> Self {
        let by_model = match js_to_lower_case(js_trim(source)).as_str() {
            "" | "rules" => false,
            "llm" => true,
            _ => return Self::unreadable(),
        };
        match Level::read(sensitivity) {
            Stored::Unreadable => Self::unreadable(),
            Stored::Missing => Self::default(),
            // The rules never judge a card harmless (R-RS27-4): what they found nothing or only
            // something personal in stays unjudged. What they called confidential stays so.
            Stored::Is(Level::Banal | Level::Personal) if !by_model => Self::default(),
            Stored::Is(level) => Self {
                judged: Some(level),
                unreadable: false,
            },
        }
    }

    /// From a row as the store reads it. An absent or null column is blank; a column that is not text,
    /// or a row that is not an object, is unreadable.
    #[must_use]
    pub fn from_json_row(row: &Value) -> Self {
        let Some(row) = row.as_object() else {
            return Self::unreadable();
        };
        let text = |name: &str| match row.get(name) {
            None | Some(Value::Null) => Some(""),
            Some(Value::String(text)) => Some(text.as_str()),
            Some(_) => None,
        };
        match (text("sensitivity"), text("sensitivitySource")) {
            (Some(sensitivity), Some(source)) => Self::new(sensitivity, source),
            _ => Self::unreadable(),
        }
    }

    /// Whether the row holds a level that something made from its card has to keep: confidential, or one
    /// that cannot be read.
    pub(crate) fn strict(self) -> bool {
        self.judged == Some(Level::Confidential)
    }

    /// Whether a card with these columns is kept at least as private as a new one with this text would be. A
    /// card nobody has judged stays in its chat, which is stricter than anything the rules say but
    /// confidential (Ü96).
    pub(crate) fn as_private_as(self, text: &str) -> bool {
        let new = match rules::classify_by_rules(text).level {
            Level::Unclassified => Level::Confidential,
            level => level,
        };
        self.judged.unwrap_or(Level::Unclassified) >= new
    }

    /// Whether a card with these columns is kept at least as private as one with those.
    pub(crate) fn covers(self, other: Self) -> bool {
        let level = |columns: Self| columns.judged.unwrap_or(Level::Unclassified);
        level(self) >= level(other)
    }

    fn unreadable() -> Self {
        Self {
            judged: Some(Level::Confidential),
            unreadable: true,
        }
    }
}

/// A card as far as this module reads it. `Debug` shows its id and the lengths of its texts only.
#[derive(Clone, Copy)]
pub struct Card<'a> {
    /// The card id.
    pub id: &'a str,
    /// The card text.
    pub text: &'a str,
    /// The card summary, if any. The rules read it as a field of its own.
    pub summary: Option<&'a str>,
}

impl fmt::Debug for Card<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Card")
            .field("id", &self.id)
            .field("text_bytes", &self.text.len())
            .field("summary_bytes", &self.summary.map(str::len))
            .finish()
    }
}

/// A verdict of the Harness `memory-sensitivity` store (`MemorySensitivityRecord` without ids and times).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HarnessVerdict {
    /// Category names as the store holds them.
    pub categories: Vec<String>,
    /// `rule`, `manual` or `model`.
    pub source: String,
}

/// The categories of the Harness store and of D140.
const HARNESS_CATEGORIES: [&str; 8] = [
    "health",
    "financial",
    "credential",
    "identity",
    "personal",
    "relationship",
    "legal",
    "confidential",
];

impl HarnessVerdict {
    /// The judgment this verdict is, with where it comes from. `None` for a scan that found nothing.
    fn judgment(&self) -> Option<(Level, Origins)> {
        let mut origins = Origins::default();
        match self.source.as_str() {
            "rule" => origins.rules = true,
            "model" => origins.model = true,
            "manual" => origins.manual = true,
            _ => origins.unreadable = true,
        }
        origins.unreadable |= self
            .categories
            .iter()
            .any(|category| !HARNESS_CATEGORIES.contains(&category.as_str()));
        let level = if origins.unreadable {
            Level::Confidential
        } else if self.categories.is_empty() {
            if origins.rules {
                return None;
            }
            Level::Banal
        } else if self
            .categories
            .iter()
            .all(|category| category == "personal")
        {
            Level::Personal
        } else {
            Level::Confidential
        };
        Some((level, origins))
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
    let text = rules::classify_by_rules(card.text).level;
    let summary = card
        .summary
        .map_or(Level::Banal, |s| rules::classify_by_rules(s).level);
    text.max(summary)
}

/// The level of the plugin's rules for a card text as the `sensitivity` column holds it.
pub(super) fn rule_word(text: &str) -> &'static str {
    match rules::classify_by_rules(text).level {
        Level::Banal => "banal",
        Level::Personal => "personal",
        // The rules leave nothing unclassified; doubt is confidential.
        Level::Unclassified | Level::Confidential => "confidential",
    }
}

/// What a model or a person said about a card: the most restrictive of the stored columns and the
/// Harness verdict, or unclassified if neither is a judgment. Rules and imported verdicts are not asked,
/// and as both only raise a level, a card that may not leave its chat by this answer may not leave it
/// by [`effective`] either. A caller can stop here and spare the text from the rules.
#[must_use]
pub fn judged(
    columns: SensitivityColumns,
    card: &Card<'_>,
    harness: Option<&dyn SensitivitySource>,
) -> Assessment {
    let mut origins = Origins {
        column: columns.judged.is_some(),
        unreadable: columns.unreadable,
        ..Origins::default()
    };
    let mut judged = columns.judged;
    let current = harness
        .and_then(|source| source.verdict(card))
        .and_then(|verdict| verdict.judgment());
    if let Some((level, from)) = current {
        judged = judged.max(Some(level));
        origins = origins.union(from);
    }
    Assessment {
        level: judged.unwrap_or(Level::Unclassified),
        origins,
    }
}

/// How private a card is: [`judged`], raised by the current rules and by an imported verdict, never
/// lowered by either (R11, R-RS2-l).
#[must_use]
pub fn effective(
    columns: SensitivityColumns,
    card: &Card<'_>,
    harness: Option<&dyn SensitivitySource>,
    imported: Option<&ImportedVerdicts>,
) -> Assessment {
    let Assessment {
        mut level,
        mut origins,
    } = judged(columns, card, harness);
    let rules = rule_level(card);
    if rules > Level::Banal {
        origins.rules = true;
        level = level.max(rules);
    }
    if let Some((verdict, unreadable)) = imported.and_then(|all| all.verdict(card.id)) {
        if verdict > Level::Banal {
            origins.imported = true;
            origins.unreadable |= unreadable;
            level = level.max(verdict);
        }
    }
    Assessment { level, origins }
}

#[cfg(test)]
#[expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "vector tests stop when a recorded decision disagrees with the port"
)]
mod tests;
