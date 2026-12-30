//! The model verdicts a plugin wrote beside its store, so that a move does not lose them (R-RS2-l).
//!
//! Plugin 7.29.3 `lib/sensitivity-queue.js` appends to `{baseDbPath}/_sensitivity/verdicts.jsonl` one
//! JSON object per line, `{"id":"<card id>","sensitivity":"banal|personal|confidential","at":<ms>}`,
//! and there a verdict wins over the column (`lib/recall-context.js` `effectiveSensitivity`). Here it can
//! only tighten: a `banal` line releases nothing, and of several lines about one card the most
//! restrictive counts, not the last.
//!
//! This reads text the caller supplies. The importer does not carry the file over yet (Ü82).

use super::{Level, Stored};
use serde_json::Value;
use std::collections::HashMap;
use std::fmt;

/// Imported verdicts by card id.
#[derive(Clone, Default, Eq, PartialEq)]
pub struct ImportedVerdicts {
    /// Level and whether it stands for a word that could not be read.
    by_id: HashMap<String, (Level, bool)>,
    unreadable_lines: usize,
}

impl ImportedVerdicts {
    /// From the content of a `verdicts.jsonl`. A line with a card id and a level that cannot be read
    /// makes that card confidential. A line without a readable card id can be tied to no card and is
    /// counted ([`Self::unreadable_lines`]). A line without a level says nothing.
    #[must_use]
    pub fn from_jsonl(content: &str) -> Self {
        let mut read = Self::default();
        for line in content.trim_start_matches('\u{feff}').split('\n') {
            if line.trim().is_empty() {
                continue;
            }
            let Some((id, sensitivity)) = serde_json::from_str::<Value>(line)
                .ok()
                .and_then(|row| Some((card_id(row.get("id")?)?, row.get("sensitivity").cloned())))
            else {
                read.unreadable_lines += 1;
                continue;
            };
            let stored = match &sensitivity {
                None | Some(Value::Null) => Stored::Missing,
                Some(Value::String(word)) => Level::read(word),
                Some(_) => Stored::Unreadable,
            };
            let verdict = match stored {
                Stored::Missing => continue,
                Stored::Is(level) => (level, false),
                Stored::Unreadable => (Level::Confidential, true),
            };
            let kept = read.by_id.entry(id).or_insert(verdict);
            *kept = (*kept).max(verdict);
        }
        read
    }

    /// How many lines named no card. A move should report them.
    #[must_use]
    pub fn unreadable_lines(&self) -> usize {
        self.unreadable_lines
    }

    /// Whether the file names no card at all.
    pub(in crate::recall::origin) fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }

    /// Whether a line about this id keeps the card in its chat.
    pub(in crate::recall::origin) fn objects_to(&self, id: &str) -> bool {
        self.verdict(id)
            .is_some_and(|(level, _)| level > Level::Banal)
    }

    /// Whether a line about this id calls the card confidential.
    pub(in crate::recall::origin) fn is_confidential(&self, id: &str) -> bool {
        self.verdict(id)
            .is_some_and(|(level, _)| level == Level::Confidential)
    }

    pub(super) fn verdict(&self, id: &str) -> Option<(Level, bool)> {
        self.by_id.get(id).copied()
    }
}

/// The plugin takes any truthy id as a string.
fn card_id(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if !text.is_empty() => Some(text.clone()),
        Value::Number(number) if number.as_f64() != Some(0.0) => Some(number.to_string()),
        _ => None,
    }
}

/// Counts only: nothing of the file's text reaches a log.
impl fmt::Debug for ImportedVerdicts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImportedVerdicts")
            .field("cards", &self.by_id.len())
            .field("unreadable_lines", &self.unreadable_lines)
            .finish()
    }
}
