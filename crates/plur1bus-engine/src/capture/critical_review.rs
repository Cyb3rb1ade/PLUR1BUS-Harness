//! The one rule for critical cards: which of them still need a type, which wait for their person's answer,
//! and until when. Classification, the list, the lapse, the decision and recall all ask here.
//!
//! That nobody has decided about a card is in its row and nowhere else. Until when it waits counts from its
//! classification, which [`Reviews`] knows. No job has to have run for that time to pass: from then on a
//! card nobody answered is a plain note for everybody who asks here, and `auto-accept-stale` writes that
//! into the row. Silence is never taken for a yes.
//!
//! The SQL halves only save reads. None of them leaves out a row that the rule takes.
use super::critical::TYPES;
use crate::{
    context::safe_agent_id,
    contract::{Cancel, EngineError, MemoryRow, StoreError},
    jobs::ledger::io,
    recall::lifecycle::is_recall_entry_live,
    store::{directory::TrustedDirectory, filter::sql_string, kernel_lease},
    text::js::js_to_lower_case,
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

const HOUR_MS: i64 = 3_600_000;
/// How long a critical card waits for an answer, from its classification on.
pub const ANSWER_MS: i64 = 24 * HOUR_MS;
/// The most that `criticalPush.lookbackHours` allows.
pub const MAX_LOOKBACK_HOURS: i64 = 168;
/// No card waits longer than this after it was made, whatever the kept times say: the largest window, an
/// hour for the run that gave it its type, and the day.
pub(crate) const LONGEST_MS: i64 = (MAX_LOOKBACK_HOURS + 1) * HOUR_MS + ANSWER_MS;

/// Where the times of the classifications are kept, one file per agent.
const DIRECTORY: &str = "_critical-review";
const MAX_BYTES: usize = 64 * 1024 * 1024;
/// How long a time is kept. The answer was due long before.
const KEEP_MS: i64 = 7 * 24 * HOUR_MS;
/// Beside the times of the cards: when a damaged file was replaced. The cards classified before that count
/// from then on.
const REPLACED: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// Whether a person has to confirm cards of this type.
#[must_use]
pub fn is_critical(kind: &str) -> bool {
    TYPES.contains(&kind)
}

/// A memory. Reminders have a life of their own.
fn is_memory(row: &MemoryRow) -> bool {
    matches!(row.memory_kind.as_str(), "" | "memory")
}

/// Whether nobody has decided about this critical card. A card that is archived, replaced, deleted, refuted
/// or past its own expiry is not asked about any more.
#[must_use]
pub fn is_undecided(row: &MemoryRow, now: i64) -> bool {
    is_memory(row)
        && is_critical(&row.type_)
        && !row.confirmed
        && is_recall_entry_live(row, now, None)
}

/// Whether this card still needs a type. `memory` is what every new card has and says nothing. A dream is
/// nobody's statement, and a disputed card is settled first.
#[must_use]
pub fn is_classifiable(row: &MemoryRow, now: i64) -> bool {
    is_memory(row)
        && matches!(row.type_.as_str(), "" | "memory")
        && row.origin != "dream"
        && row.memory_class != "dream"
        && !is_disputed(row)
        && is_recall_entry_live(row, now, None)
}

/// Whether the card stands against another one. It may be looked at, but nothing is made from it.
#[must_use]
pub fn is_disputed(row: &MemoryRow) -> bool {
    row.epistemic_status == "disputed"
}

/// `confirmed` is a Boolean in the tables of the engine and a number in some that a plugin made.
const CONFIRMED: &str = "CAST(confirmed AS BIGINT) = 1";

fn critical_types() -> String {
    TYPES.map(sql_string).join(", ")
}

/// SQL for a memory that nothing has taken out.
fn current_sql(now: i64) -> String {
    format!(
        "(memoryKind IS NULL OR memoryKind IN ('', 'memory')) \
         AND (status IS NULL OR status IN ('', 'active')) \
         AND (expiresAt IS NULL OR expiresAt = 0 OR expiresAt > {now}) \
         AND (epistemicStatus IS NULL OR epistemicStatus != 'invalidated')"
    )
}

/// SQL for [`is_undecided`].
pub(crate) fn undecided_sql(now: i64) -> String {
    format!(
        "type IN ({}) AND (confirmed IS NULL OR NOT ({CONFIRMED})) AND {}",
        critical_types(),
        current_sql(now)
    )
}

/// SQL for [`is_classifiable`].
pub(crate) fn classifiable_sql(now: i64) -> String {
    format!(
        "(type IS NULL OR type IN ('', 'memory')) \
         AND (origin IS NULL OR origin != 'dream') \
         AND (memoryClass IS NULL OR memoryClass != 'dream') \
         AND (epistemicStatus IS NULL OR epistemicStatus != 'disputed') \
         AND {}",
        current_sql(now)
    )
}

/// SQL that leaves out the undecided cards made so short a time ago that they wait for certain, so that they
/// take no place in a search. [`Reviews`] decides about the rest.
pub(crate) fn unless_waiting_sql(now: i64) -> String {
    format!(
        "(type IS NULL OR type NOT IN ({}) OR {CONFIRMED} OR memoryKind NOT IN ('', 'memory') \
         OR createdAt IS NULL OR createdAt <= {})",
        critical_types(),
        now.saturating_sub(ANSWER_MS)
    )
}

/// When each card of an agent was classified, by [`name`].
type Times = BTreeMap<String, i64>;

/// Until when the undecided cards of a store wait. One of these serves one run or one request: each file is
/// read once, and only when there is an undecided card.
#[derive(Clone, Debug)]
pub struct Reviews {
    base: PathBuf,
    /// `None` for a file that is there and cannot be used.
    known: Arc<Mutex<HashMap<String, Option<Arc<Times>>>>>,
}

impl Reviews {
    /// For the store base that the memory readers use. Nothing is read or made yet.
    #[must_use]
    pub fn new(base: &Path) -> Self {
        Self {
            base: base.to_owned(),
            known: Arc::default(),
        }
    }

    /// Whether the card waits for its person's answer: no automatic recall shows it, and nothing is made
    /// from it.
    #[must_use]
    pub fn is_waiting(&self, row: &MemoryRow, now: i64) -> bool {
        is_undecided(row, now) && self.answer_by(row) > now
    }

    /// Until when an answer to this undecided card counts.
    ///
    /// A card without a time counts from its making, as those do that a plugin classified. When the file
    /// cannot be used, nobody knows, and the card waits as long as it can have to.
    #[must_use]
    pub fn answer_by(&self, row: &MemoryRow) -> i64 {
        let made = row.created_at.as_f64().unwrap_or_default() as i64;
        let expires = row.expires_at.as_f64().filter(|at| *at > 0.);
        let last = made
            .saturating_add(LONGEST_MS)
            .min(expires.map_or(i64::MAX, |at| at as i64));
        let Some(times) = self.times(owner(row)) else {
            return last;
        };
        let classified = [name(row, &row.type_).as_str(), REPLACED]
            .iter()
            .filter_map(|name| times.get(*name))
            .fold(made, |latest, time| latest.max(*time));
        classified.saturating_add(ANSWER_MS).min(last)
    }

    /// Note that `rows`, cards of one agent, get the critical type `kind` now. To be called before the type
    /// is written: a card must never wait without its time. When it fails, the type is not written either.
    ///
    /// # Errors
    ///
    /// The file cannot be read or written. One that says nothing usable is replaced instead, with a report,
    /// and the time of every card it held starts again.
    pub(crate) fn begin(
        &self,
        rows: &[&MemoryRow],
        kind: &str,
        now: i64,
        cancel: &Cancel,
    ) -> Result<(), EngineError> {
        let Some(agent) = rows.first().map(|row| owner(row)) else {
            return Ok(());
        };
        let file = file_name(agent)?;
        let directory = TrustedDirectory::open(&self.base)?.create_child(DIRECTORY)?;
        let lease = kernel_lease::acquire(&directory, "critical-review", cancel, &mut || {})?;
        let before = io::read(&directory, &file, MAX_BYTES, cancel)?;
        let mut times = match before.as_deref().map(parse) {
            None => Times::new(),
            Some(Some(times)) => times,
            Some(None) => {
                crate::rpc::diagnostics::degraded("critical-review", "times-replaced");
                Times::from([(REPLACED.to_owned(), now)])
            }
        };
        times.retain(|_, time| *time > now.saturating_sub(KEEP_MS));
        times.extend(rows.iter().map(|row| (name(row, kind), now)));
        let bytes = serde_json::to_vec(&times).map_err(|_| StoreError::Corrupt)?;
        io::replace(
            &directory,
            &file,
            before.as_deref(),
            &bytes,
            MAX_BYTES,
            cancel,
            &|| Ok(lease.check(&directory)?),
        )?;
        self.known
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(agent.to_owned(), Some(Arc::new(times)));
        Ok(())
    }

    fn times(&self, agent: &str) -> Option<Arc<Times>> {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(times) = known.get(agent) {
            return times.clone();
        }
        let times = read(&self.base, agent).map(Arc::new);
        if times.is_none() {
            crate::rpc::diagnostics::degraded("critical-review", "times-unusable");
        }
        known.insert(agent.to_owned(), times.clone());
        times
    }
}

/// The agent a card belongs to, as the deletion registries take it.
fn owner(row: &MemoryRow) -> &str {
    if row.agent_id.is_empty() {
        &row.stored_by
    } else {
        &row.agent_id
    }
}

fn file_name(agent: &str) -> Result<String, StoreError> {
    safe_agent_id(agent)
        .map(|agent| format!("{agent}.json"))
        .map_err(|_| StoreError::InvalidInput)
}

/// Names this version of a card with the type its person is asked about, as the plugin does. The digest
/// says nothing about either.
fn name(row: &MemoryRow, kind: &str) -> String {
    let made = row.created_at.as_f64().unwrap_or_default().to_string();
    let named = serde_json::json!([row.id, made, kind]).to_string();
    format!("{:x}", Sha256::digest(named.as_bytes()))
}

/// `None` for a file that is there and cannot be used.
fn read(base: &Path, agent: &str) -> Option<Times> {
    let open = || {
        let file = file_name(agent)?;
        let directory = TrustedDirectory::open(base)?.open_child(DIRECTORY)?;
        io::read(&directory, &file, MAX_BYTES, &Cancel::never())
    };
    match open() {
        Ok(Some(bytes)) => parse(&bytes),
        Ok(None)
        | Err(EngineError::Store(StoreError::Io {
            kind: std::io::ErrorKind::NotFound,
        })) => Some(Times::new()),
        Err(_) => None,
    }
}

fn parse(bytes: &[u8]) -> Option<Times> {
    let hex = |name: &str| {
        name.len() == 64
            && name
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    };
    serde_json::from_slice::<Times>(bytes)
        .ok()
        .filter(|times| times.iter().all(|(name, time)| hex(name) && *time > 0))
}

/// What a card says.
pub(crate) fn content(row: &MemoryRow) -> &str {
    if row.text.is_empty() {
        &row.summary
    } else {
        &row.text
    }
}

fn normalized(content: &str) -> String {
    static NON_WORD: std::sync::OnceLock<Option<regex::Regex>> = std::sync::OnceLock::new();
    let lower = js_to_lower_case(content);
    let Some(non_word) = NON_WORD.get_or_init(|| regex::Regex::new(r"[^\p{L}\p{N}]+").ok()) else {
        return String::new();
    };
    non_word.replace_all(&lower, " ").trim().to_owned()
}

/// Each part of a message that is there as a whole too, with the ID of that whole: they get one type and one
/// answer. Both must come from one message, and only one whole may fit. Where that is not certain, a part
/// stands for itself.
pub(crate) fn whole_messages<'a>(
    rows: &'a [MemoryRow],
    cancel: &Cancel,
) -> Result<HashMap<&'a str, &'a str>, EngineError> {
    type Message<'a> = (&'a str, &'a str);
    let message = |row: &'a MemoryRow| -> Message<'a> {
        (
            row.source_turn_id.as_str(),
            row.source_message_role.as_str(),
        )
    };
    let mut groups = HashMap::<&str, Vec<&MemoryRow>>::new();
    let mut wholes = HashMap::<Message<'_>, Vec<(&str, String)>>::new();
    for row in rows {
        cancel.check()?;
        if row.source_turn_id.is_empty() {
            continue;
        }
        if row.chunk_group_id.is_empty() {
            wholes
                .entry(message(row))
                .or_default()
                .push((row.id.as_str(), normalized(content(row))));
        } else {
            groups.entry(&row.chunk_group_id).or_default().push(row);
        }
    }
    let mut covered = HashMap::new();
    for parts in groups.into_values() {
        cancel.check()?;
        let Some(first) = parts.first() else { continue };
        if parts.iter().any(|part| message(part) != message(first)) {
            continue;
        }
        let texts = parts
            .iter()
            .map(|part| normalized(content(part)))
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>();
        let mut fitting = wholes
            .get(&message(first))
            .into_iter()
            .flatten()
            .filter(|(_, whole)| {
                let found = texts.iter().filter(|text| whole.contains(text.as_str()));
                !texts.is_empty() && found.count() * 2 >= texts.len()
            });
        if let (Some((whole, _)), None) = (fitting.next(), fitting.next()) {
            covered.extend(parts.iter().map(|part| (part.id.as_str(), *whole)));
        }
    }
    Ok(covered)
}

#[cfg(test)]
#[path = "critical_review_tests.rs"]
mod tests;
