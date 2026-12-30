//! The model verdicts a plugin wrote beside its store, so that a move does not lose them (R-RS2-l).
//!
//! The plugin (`lib/sensitivity-queue.js`) appends to `{baseDbPath}/_sensitivity/verdicts.jsonl` one JSON
//! object per line, `{"id":"<card id>","sensitivity":"banal|personal|confidential","at":<ms>,"full":true}`,
//! and there a verdict wins over the column (`lib/recall-context.js` `effectiveSensitivity`). Here it can
//! only tighten: a `banal` line releases nothing, and of several lines about one card the most restrictive
//! counts, not the last.
//!
//! **How much was read (Ü92).** `full` says that the model saw the whole text. A verdict without it was
//! given after the first [`UNMARKED_TEXT`] units. Milder than confidential, it says nothing about a longer
//! text, and the card counts as one nobody judged.
//!
//! **A damaged file makes nothing milder (Ü94, as strict as plugin 7.29.5).** What can still be read of a
//! line counts: a verdict that stands in it whole, and the id of a card whose verdict does not. Such a card
//! is confidential until it is judged again, which a later line about it does. A line that names no card
//! may have been about any, so every card without a verdict of its own is held back like that. An append
//! that was cut off before the id never became a verdict.
//!
//! `plur1bus import deletions` writes the same file for the Harness. What is lost it hands on as
//! `{"id":…,"sensitivity":"confidential","lost":true}` for a card, `{"idStart":…,"lost":true}` for an id
//! that was cut off and `{"lost":true}` for a line without one. A reader that knows neither `lost` nor
//! `idStart` takes each of them for at least as strict.

use super::{saw_whole, Level, Stored};
use crate::text::js::js_trim;
use serde_json::{json, Map, Value};
use std::{collections::HashMap, fmt};

/// How much of a text the plugin's model read for a verdict without the mark, in UTF-16 units.
const UNMARKED_TEXT: usize = 600;

/// Imported verdicts by card id.
#[derive(Clone, Default, Eq, PartialEq)]
pub struct ImportedVerdicts {
    cards: HashMap<String, Said>,
    /// How ids begin at which a line was cut off, each with its place.
    cut: Vec<(String, usize)>,
    /// Lines that may have held a verdict and name no card.
    unnamed: usize,
}

/// What the lines about one card say. A place is the number of a statement in the file.
#[derive(Clone, Copy, Default, Eq, PartialEq)]
struct Said {
    /// The most restrictive level.
    level: Option<Level>,
    /// The last verdict about the whole text.
    whole: Option<usize>,
    /// The last verdict without that mark.
    unmarked: Option<usize>,
    /// The last line whose verdict about the card cannot be read.
    lost: Option<usize>,
    at: Option<u64>,
}

/// One thing a line says.
enum Statement {
    Verdict {
        id: String,
        level: Level,
        whole: bool,
        at: Option<u64>,
    },
    Lost {
        id: String,
    },
    /// The line ends inside the id.
    Cut {
        start: String,
    },
    Unnamed,
}

/// What the file says about one card with one text.
pub(super) struct Word {
    /// The most restrictive level. Unclassified stands for a mild one that was not about the whole text
    /// and still objects: a text that begins personal is not banal.
    pub(super) level: Option<Level>,
    /// A verdict about the card may be lost, and none of its own makes up for it.
    pub(super) lost: Option<Lost>,
}

/// Why a verdict may be lost.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Lost {
    /// A line names no card, and there is no verdict about this one.
    Unnamed,
    /// A line about this card cannot be read.
    Named,
}

/// What the file has against letting a card go, in rising order.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(in crate::recall::origin) enum Objection {
    /// Some line lost a verdict and names no card, so it may have been about this one.
    Suspicion,
    /// The verdict about this card is lost.
    Lost,
    /// A model judged it personal or confidential.
    Judged,
}

impl ImportedVerdicts {
    /// From the content of a `verdicts.jsonl`.
    #[must_use]
    pub fn from_jsonl(content: &str) -> Self {
        let mut read = Self::default();
        let lines = content.trim_start_matches('\u{feff}').split('\n');
        let lines = lines.filter(|line| !line.trim().is_empty());
        for (place, statement) in lines.flat_map(statements).enumerate() {
            read.hear(statement, place);
        }
        read
    }

    fn hear(&mut self, statement: Statement, place: usize) {
        match statement {
            Statement::Verdict {
                id,
                level,
                whole,
                at,
            } => {
                let said = self.cards.entry(id).or_default();
                said.level = said.level.max(Some(level));
                said.at = said.at.max(at);
                if whole {
                    said.whole = Some(place);
                } else {
                    said.unmarked = Some(place);
                }
            }
            Statement::Lost { id } => self.cards.entry(id).or_default().lost = Some(place),
            Statement::Cut { start } => self.cut.push((start, place)),
            Statement::Unnamed => self.unnamed += 1,
        }
    }

    /// How many lines may have held a verdict and name no card. While there is one, no card without a
    /// verdict of its own may leave its chat.
    #[must_use]
    pub fn unreadable_lines(&self) -> usize {
        self.unnamed
    }

    /// How many cards the file names whose verdict is lost, ids that were cut off included.
    pub(crate) fn lost_cards(&self) -> usize {
        let open = |said: &&Said| said.lost > said.whole;
        self.cards.values().filter(open).count() + self.cut.len()
    }

    /// How many cards have a verdict here.
    pub(crate) fn judged_cards(&self) -> usize {
        let judged = |said: &&Said| said.level.is_some();
        self.cards.values().filter(judged).count()
    }

    /// Whether the file says nothing at all.
    pub(in crate::recall::origin) fn is_empty(&self) -> bool {
        self.cards.is_empty() && self.cut.is_empty() && self.unnamed == 0
    }

    /// What the file says about the card with this id, if its text is `text`.
    pub(super) fn word(&self, id: &str, text: &str) -> Word {
        let said = self.cards.get(id).copied().unwrap_or_default();
        let judged = if saw_whole(text, UNMARKED_TEXT) {
            said.whole.max(said.unmarked)
        } else {
            said.whole
        };
        let level = match said.level {
            Some(Level::Banal) if judged.is_none() => None,
            Some(Level::Personal) if judged.is_none() => Some(Level::Unclassified),
            level => level,
        };
        let cut = self.cut.iter().filter(|(start, _)| id.starts_with(start));
        let lost = cut.map(|(_, place)| *place).chain(said.lost).max();
        let lost = if lost > judged {
            Some(Lost::Named)
        } else {
            (self.unnamed > 0 && judged.is_none()).then_some(Lost::Unnamed)
        };
        Word { level, lost }
    }

    /// What the file has against letting a card with this text go, or something made from the card.
    pub(in crate::recall::origin) fn objection(&self, id: &str, text: &str) -> Option<Objection> {
        let word = self.word(id, text);
        if word.level > Some(Level::Banal) {
            return Some(Objection::Judged);
        }
        word.lost.map(|lost| match lost {
            Lost::Unnamed => Objection::Suspicion,
            Lost::Named => Objection::Lost,
        })
    }

    /// The lines another file lacks to say at least what this one says, in the order of this one, because
    /// a later verdict makes up for a loss. What the other file has stays, so nothing gets milder by them.
    pub(crate) fn missing_in(&self, there: &Self) -> Vec<String> {
        let mut lines = Vec::new();
        for (id, said) in &self.cards {
            let known = there.cards.get(id).copied().unwrap_or_default();
            let more = said.level > known.level
                || (said.whole.is_some() && known.whole.is_none() && known.level != CERTAIN);
            if let Some(level) = said.level.filter(|_| more) {
                let mut line = json!({"id":id,"sensitivity":level.word(),"at":said.at});
                // Somebody read the whole text and found at most this level in it.
                if said.whole.is_some() {
                    line["full"] = json!(true);
                }
                lines.push((said.whole.or(said.unmarked), line));
            }
            if said.lost > said.whole && known.lost.is_none() {
                let level = Level::Confidential.word();
                let line = json!({"id":id,"sensitivity":level,"lost":true});
                lines.push((said.lost, line));
            }
        }
        for (start, place) in &self.cut {
            if !there.cut.iter().any(|(known, _)| known == start) {
                lines.push((Some(*place), json!({"idStart":start,"lost":true})));
            }
        }
        lines.sort_by_key(|(place, _)| *place);
        let unnamed = self.unnamed.saturating_sub(there.unnamed);
        let unnamed = std::iter::repeat_n(json!({"lost":true}), unnamed);
        let lines = lines.into_iter().map(|(_, line)| line).chain(unnamed);
        lines.map(|line| line.to_string()).collect()
    }
}

/// The level that needs no mark.
const CERTAIN: Option<Level> = Some(Level::Confidential);

/// What one line says. Nothing, if it was cut off before it named a card.
fn statements(line: &str) -> Vec<Statement> {
    match serde_json::from_str::<Value>(line) {
        Ok(Value::Object(row)) => vec![whole_line(&row)],
        Ok(_) => vec![Statement::Unnamed],
        Err(_) => salvaged(line),
    }
}

fn whole_line(row: &Map<String, Value>) -> Statement {
    let text = |name: &str| row.get(name).and_then(Value::as_str);
    let lost = row.get("lost") == Some(&Value::Bool(true));
    let Some(id) = text("id").filter(|id| !js_trim(id).is_empty()) else {
        return match text("idStart") {
            Some(start) if lost && !start.is_empty() => Statement::Cut {
                start: start.to_owned(),
            },
            _ => Statement::Unnamed,
        };
    };
    let id = id.to_owned();
    match text("sensitivity").map(Level::read) {
        Some(Stored::Is(level)) if !lost => Statement::Verdict {
            id,
            level,
            whole: row.get("full") == Some(&Value::Bool(true)),
            at: row.get("at").and_then(Value::as_u64),
        },
        _ => Statement::Lost { id },
    }
}

/// What can still be read of a line that is no JSON: an append that was cut off, often with the next one
/// right behind it, or damaged bytes. A mark behind the level is not believed here.
fn salvaged(line: &str) -> Vec<Statement> {
    let damaged = |c: char| c < ' ' || c == '\u{fffd}';
    let mut parts = line.split('{');
    let outside = parts.next().is_some_and(|text| !text.trim().is_empty());
    let mut unnamed = outside || line.contains(damaged);
    let mut found = Vec::new();
    for part in parts {
        let Some((id, closed, rest)) = property(part, "id") else {
            unnamed |= !"\"id\":\"".starts_with(part);
            continue;
        };
        if js_trim(id).is_empty() {
            unnamed |= closed;
            continue;
        }
        let id = id.to_owned();
        if !closed {
            found.push(Statement::Cut { start: id });
            continue;
        }
        let level = rest.trim_start().strip_prefix(',');
        let level = level.and_then(|rest| property(rest, "sensitivity"));
        found.push(match level {
            Some((word, true, _)) => match Level::read(word) {
                Stored::Is(level) => Statement::Verdict {
                    id,
                    level,
                    whole: false,
                    at: None,
                },
                _ => Statement::Lost { id },
            },
            _ => Statement::Lost { id },
        });
    }
    if unnamed {
        found.push(Statement::Unnamed);
    }
    found
}

/// The property a text begins with, if it is `"<name>":"…`: its value as far as it can be read, whether
/// the quote behind it is there, and what follows.
fn property<'a>(text: &'a str, name: &str) -> Option<(&'a str, bool, &'a str)> {
    let text = text.trim_start().strip_prefix('"')?.strip_prefix(name)?;
    let text = text.strip_prefix('"')?.trim_start().strip_prefix(':')?;
    let text = text.trim_start().strip_prefix('"')?;
    let end = text.find(|c: char| c == '"' || c < ' ' || c == '\u{fffd}');
    let (value, rest) = text.split_at(end.unwrap_or(text.len()));
    let behind = rest.strip_prefix('"');
    Some((value, behind.is_some(), behind.unwrap_or_default()))
}

/// Counts only: nothing of the file's text reaches a log.
impl fmt::Debug for ImportedVerdicts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImportedVerdicts")
            .field("cards", &self.cards.len())
            .field("lost_cards", &self.lost_cards())
            .field("unreadable_lines", &self.unnamed)
            .finish()
    }
}
