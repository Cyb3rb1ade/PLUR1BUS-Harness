//! The one check that applies origin and confidentiality to rows the request ACL let through (RS2-3).
//!
//! Recall, warm-up, comparison, `memory.list` and `memory.show` all ask one [`OriginFilter`] per
//! request. It never grants anything: a caller hands over a row only after lifecycle, ACL and deletion
//! mask, and a row those refuse is neither classified nor counted (R3).
//!
//! What it decides about a card, after plugin 7.29.3 `applyContextWeighting` and the rulings of the
//! controller, the stricter answer where they differ:
//!
//! - A card of the asking chat stays as it is (R4; the weight for unaddressed group messages is RS2-8).
//! - A card of another chat stays back unless a model or a person judged it banal and neither the
//!   current rules nor an imported verdict object (R5, R11).
//! - In a group or channel that judgment must be a current one of the Harness. A stored `llm` column is
//!   an earlier model's word and does not count there (R6, O6). An asking chat that is not known may be
//!   a group, so it is held to the same.
//! - What passes is ranked down by [`weight`] and at most [`MAX_FOREIGN`] such cards stay (R7).
//!
//! Two modes, per [`Surface`]. `shadow` (the default) changes no answer and logs what `active` would
//! have done to it. `active` applies the check to tables that carry plugin columns; a native table has
//! no origin for its rows yet and stays in shadow (O1). There is no `off`.
//!
//! The read lock of R-Ü9-5 is not touched by either mode: it refuses a table with plugin columns before
//! anything here runs. Whoever removes it (RS2-11) must keep it for every surface that is not `active`,
//! and `active` is not tight enough for that yet:
//!
//! - A withheld card at the time anchor drops the window, so an answer can tell that it exists.
//! - Each table answers for itself. A copy of a withheld card in a namespace without plugin columns is
//!   served.
//! - Recall, comparison and warm-up look at a fixed number of candidates. Withheld cards that are nearer
//!   can push the cards of this chat out.
//! - An imported verdict is found for the card, its original and its direct predecessor, not further back.
//!
//! The log line holds the surface, the mode and counts. No id, no text, no chat.

use super::sensitivity::{self, Card, ImportedVerdicts, Origins, SensitivityColumns};
use super::{relation, ChatKind, Relation, RequestChat, RowOrigin};
use crate::{
    context::RequestContext,
    contract::{MemoryRow, StoreError},
    store::{directory::TrustedDirectory, Store},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    cmp::Ordering,
    collections::HashMap,
    io::Read,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, OnceLock, PoisonError},
};

/// Most cards of other chats in one answer (R7, the plugin's `maxForeignPerBlock`).
pub(crate) const MAX_FOREIGN: usize = 5;
/// The verdict file is an id and a word per line; more than this is not one.
const MAX_VERDICT_BYTES: u64 = 64 * 1024 * 1024;
/// Private wrapper field that carries a verdict from the table pipeline to the merged ranking.
const MARK: &str = "_origin";

/// How much a released card of another chat counts (R7). `unknown` takes the strictest weight, not the
/// plugin's 0.5, so that a doubt about the origin never pays.
fn weight(relation: Relation) -> f64 {
    match relation {
        Relation::SameChat => 1.0,
        Relation::GroupInDirect => 0.85,
        Relation::OtherGroup => 0.5,
        Relation::ForeignDirect | Relation::Unknown => 0.35,
    }
}

/// A read path. Comparison counts as recall: it must select what recall selects.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Surface {
    Recall,
    Warm,
    List,
    Show,
}

impl Surface {
    fn as_str(self) -> &'static str {
        match self {
            Self::Recall => "recall",
            Self::Warm => "warm",
            Self::List => "list",
            Self::Show => "show",
        }
    }
}

/// Whether a decision is applied or only counted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Mode {
    Shadow,
    Active,
}

impl Mode {
    /// `recall.contextWeighting`: the surface's own word, else `mode`, else shadow. The configuration
    /// schema refuses other words; one that arrives anyway is read as the stricter mode.
    fn resolve(config: &Value, surface: Surface) -> Self {
        let word = [surface.as_str(), "mode"]
            .into_iter()
            .map(|key| &config[key])
            .find(|value| !value.is_null());
        match word.map(Value::as_str) {
            None | Some(Some("shadow")) => Self::Shadow,
            Some(_) => Self::Active,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Shadow => "shadow",
            Self::Active => "active",
        }
    }
}

/// What the rules say about one card.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Outcome {
    /// Made in the asking chat.
    SameChat,
    /// Of another chat, judged banal: stays, ranked down, under the cap.
    Released,
    /// Of another chat and judged personal or confidential, or not readable.
    Private,
    /// Of another chat, and nobody has judged it.
    Unjudged,
    /// Of another chat, read in a group, with no current judgment of the Harness.
    NotCurrent,
}

/// The decision about one card in one request.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Verdict {
    outcome: Outcome,
    weight: f64,
    /// Applied, not only counted.
    enforced: bool,
}

impl Verdict {
    /// Whether the read path may keep the card.
    pub(crate) fn keeps(self) -> bool {
        !self.enforced || matches!(self.outcome, Outcome::SameChat | Outcome::Released)
    }

    /// Whether the card takes one of the places for other chats.
    pub(crate) fn foreign(self) -> bool {
        self.enforced && self.outcome != Outcome::SameChat
    }
}

/// One ranked card with the score it was found with, if it was found by score.
pub(crate) struct Ranked<T> {
    pub item: T,
    pub score: Option<f64>,
    pub verdict: Verdict,
}

/// What an answer lost, or would have lost.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct Counts {
    same: usize,
    released: usize,
    downweighted: usize,
    private: usize,
    unjudged: usize,
    not_current: usize,
    capped: usize,
}

impl Counts {
    fn note(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::SameChat => self.same += 1,
            Outcome::Released => {}
            Outcome::Private => self.private += 1,
            Outcome::Unjudged => self.unjudged += 1,
            Outcome::NotCurrent => self.not_current += 1,
        }
    }
}

/// Which card in which table, with a digest of the content that was judged.
type Key = (PathBuf, String, [u8; 32]);

fn key(store: &Store, row: &MemoryRow) -> Key {
    let mut digest = Sha256::new();
    digest.update((row.text.len() as u64).to_le_bytes());
    digest.update(row.text.as_bytes());
    digest.update(row.summary.as_bytes());
    (
        store.location().to_owned(),
        row.id.clone(),
        digest.finalize().into(),
    )
}

/// The check of one request. Decisions are kept for its lifetime, so every stage of a recall sees one
/// answer per card and asks the table once.
pub struct OriginFilter {
    request: RequestChat,
    surface: Surface,
    mode: Mode,
    base: PathBuf,
    /// `None` inside: the file is there and cannot be read.
    imported: OnceLock<Option<ImportedVerdicts>>,
    known: Mutex<HashMap<Key, Verdict>>,
}

impl OriginFilter {
    /// For one request. `config` is the engine configuration as JSON, `base` the store base.
    pub(crate) fn new(
        context: &RequestContext,
        surface: Surface,
        config: &Value,
        base: &Path,
    ) -> Self {
        Self::asked_by(
            RequestChat::from_request(context),
            surface,
            Mode::resolve(&config["recall"]["contextWeighting"], surface),
            base,
        )
    }

    fn asked_by(request: RequestChat, surface: Surface, mode: Mode, base: &Path) -> Self {
        Self {
            request,
            surface,
            mode,
            base: base.to_owned(),
            imported: OnceLock::new(),
            known: Mutex::default(),
        }
    }

    fn known(&self) -> MutexGuard<'_, HashMap<Key, Verdict>> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Decide about rows the ACL and the deletion mask let through, in their order.
    ///
    /// # Errors
    ///
    /// In `active`, a table whose columns cannot be read. In `shadow` that is no error: nothing is
    /// applied, and the rows count as private.
    pub(crate) fn judge(
        &self,
        store: &Store,
        rows: &[&MemoryRow],
    ) -> Result<Vec<Verdict>, StoreError> {
        let keys = rows.iter().map(|row| key(store, row)).collect::<Vec<_>>();
        let open = {
            let known = self.known();
            (0..rows.len())
                .filter(|&at| !known.contains_key(&keys[at]))
                .collect::<Vec<_>>()
        };
        if !open.is_empty() {
            let asked = open.iter().map(|&at| rows[at]).collect::<Vec<_>>();
            // What cannot be read is an error in `active` and never turns into "not applied".
            let (evidence, enforced) = match (store.chat_evidence(&asked), self.mode) {
                (Ok(evidence), Mode::Active) => {
                    let enforced = evidence.is_some();
                    (evidence, enforced)
                }
                (Err(error), Mode::Active) => return Err(error),
                (Ok(evidence), Mode::Shadow) => (evidence, false),
                (Err(_), Mode::Shadow) => (Some(vec![Value::Null; asked.len()]), false),
            };
            let fresh = asked
                .iter()
                .enumerate()
                .map(|(at, row)| {
                    let columns = match &evidence {
                        Some(columns) => columns[at].clone(),
                        // A native row: only the origin word, which the row itself carries.
                        None => json!({"origin": row.origin}),
                    };
                    self.decide(row, &columns, enforced)
                })
                .collect::<Vec<_>>();
            let mut known = self.known();
            for (&at, verdict) in open.iter().zip(fresh) {
                known.insert(keys[at].clone(), verdict);
            }
        }
        let known = self.known();
        // Every key was inserted above or found before; nothing removes one.
        keys.iter()
            .map(|key| known.get(key).copied().ok_or(StoreError::Corrupt))
            .collect()
    }

    /// Whether a single card may be read here (R14): the same rules without the cap.
    pub(crate) fn keeps(&self, store: &Store, row: &MemoryRow) -> Result<bool, StoreError> {
        Ok(self.judge(store, &[row])?.iter().all(|v| v.keeps()))
    }

    fn decide(&self, row: &MemoryRow, columns: &Value, enforced: bool) -> Verdict {
        // The owner's direct chat needs a proof nobody can give yet (RS2-5).
        let relation = relation(&RowOrigin::from_json_row(columns), &self.request, None);
        Verdict {
            outcome: if relation == Relation::SameChat {
                Outcome::SameChat
            } else {
                self.release(row, columns)
            },
            weight: weight(relation),
            enforced,
        }
    }

    /// Whether a card may leave its chat for this one.
    fn release(&self, row: &MemoryRow, columns: &Value) -> Outcome {
        let card = Card {
            id: &row.id,
            text: &row.text,
            summary: (!row.summary.is_empty()).then_some(row.summary.as_str()),
        };
        let stored = SensitivityColumns::from_json_row(columns);
        // Rules and imported verdicts only tighten, so they are not asked about a card that stays anyway.
        let judged = sensitivity::judged(stored, &card, None);
        if !judged.may_leave_chat() {
            return if judged.origins() == Origins::default() {
                Outcome::Unjudged
            } else {
                Outcome::Private
            };
        }
        let current = judged.origins().model || judged.origins().manual;
        if self.request.kind() != ChatKind::Direct && !current {
            return Outcome::NotCurrent;
        }
        let Some(imported) = self.imported() else {
            return Outcome::Private;
        };
        // A shared copy and a corrected card have ids of their own; a verdict about what they were made
        // from holds for them too.
        let made_from = [
            columns["sourceMemoryId"].as_str().unwrap_or_default(),
            row.previous_version.as_str(),
        ];
        if !sensitivity::effective(stored, &card, None, Some(imported)).may_leave_chat()
            || made_from.iter().any(|id| imported.objects_to(id))
        {
            return Outcome::Private;
        }
        Outcome::Released
    }

    /// The plugin's sidecar verdicts (R-RS2-l), read once and only when a card would otherwise leave.
    fn imported(&self) -> Option<&ImportedVerdicts> {
        self.imported
            .get_or_init(|| {
                let read = read_verdicts(&self.base, MAX_VERDICT_BYTES);
                if read.is_err() {
                    log::warn!(
                        "recall origin: imported verdicts cannot be read, no card leaves its chat"
                    );
                }
                read.ok()
            })
            .as_ref()
    }

    /// The verdict of a judged row as a wrapper field. A row this filter never saw has none, and
    /// [`Self::settle_wrappers`] treats that as the strictest case.
    pub(crate) fn mark(&self, store: &Store, row: &MemoryRow, wrapper: &mut Value) {
        if let Some(verdict) = self.known().get(&key(store, row)) {
            wrapper[MARK] = json!(verdict);
        }
    }

    /// Whether anything is applied in this request so far.
    pub(crate) fn enforces(&self) -> bool {
        self.mode == Mode::Active && self.known().values().any(|verdict| verdict.enforced)
    }

    /// The last step of an answer: weights, order and cap where the check is applied, then the log line.
    pub(crate) fn settle<T>(&self, items: Vec<Ranked<T>>) -> Vec<Ranked<T>> {
        let (kept, mut counts) = match self.mode {
            Mode::Active => rank(items, |verdict| verdict.enforced),
            Mode::Shadow => {
                let shadow = items
                    .iter()
                    .map(|item| Ranked {
                        item: (),
                        score: item.score,
                        verdict: item.verdict,
                    })
                    .collect();
                (items, rank(shadow, |_| true).1)
            }
        };
        if self.mode == Mode::Active {
            // Every withheld card once, wherever it was dropped.
            (counts.private, counts.unjudged, counts.not_current) = (0, 0, 0);
            for verdict in self.known().values().filter(|v| !v.keeps()) {
                counts.note(verdict.outcome);
            }
        }
        self.report(counts);
        kept
    }

    /// The log line of a path that has no ranking of its own.
    pub(crate) fn settle_judged(&self) {
        let mut counts = Counts::default();
        for verdict in self.known().values() {
            if self.mode == Mode::Shadow || verdict.enforced {
                counts.note(verdict.outcome);
                counts.released += usize::from(verdict.outcome == Outcome::Released);
            }
        }
        self.report(counts);
    }

    /// [`Self::settle`] over the `{entry, score, rerankScore}` wrappers of a merged recall. In `active`
    /// a wrapper without a verdict is dropped: a source of hits that went around the filter serves
    /// nothing.
    pub(crate) fn settle_wrappers(&self, wrappers: &mut Vec<Value>) {
        let mut items = Vec::with_capacity(wrappers.len());
        for mut item in std::mem::take(wrappers) {
            let mark = item.as_object_mut().and_then(|fields| fields.remove(MARK));
            let verdict = mark
                .and_then(|mark| serde_json::from_value(mark).ok())
                .unwrap_or(Verdict {
                    outcome: Outcome::Private,
                    weight: 0.0,
                    enforced: self.mode == Mode::Active,
                });
            let score = ["rerankScore", "score"]
                .iter()
                .find_map(|name| item[*name].as_f64().filter(|score| score.is_finite()));
            items.push(Ranked {
                item,
                score,
                verdict,
            });
        }
        *wrappers = self
            .settle(items)
            .into_iter()
            .map(|ranked| {
                let mut item = ranked.item;
                if ranked.verdict.foreign() {
                    // The budget and the renderer read these two; both must see the lowered score.
                    if let Some(score) = ranked.score {
                        if item["rerankScore"].is_number() {
                            item["rerankScore"] = json!(score);
                        }
                        item["score"] = json!(score);
                    }
                }
                item
            })
            .collect();
    }

    fn report(&self, counts: Counts) {
        if counts == Counts::default() {
            return;
        }
        let line = format!(
            "recall origin: surface={} mode={} chat={} same={} released={} downweighted={} private={} unjudged={} notCurrent={} capped={}",
            self.surface.as_str(),
            self.mode.as_str(),
            self.request.kind().as_str(),
            counts.same,
            counts.released,
            counts.downweighted,
            counts.private,
            counts.unjudged,
            counts.not_current,
            counts.capped,
        );
        log::info!("{line}");
        #[cfg(test)]
        reports::push(line);
    }
}

/// Lower a score by a weight below one. A negative score (cosine, some rerankers) times a small weight
/// would rise, so its distance from zero grows instead.
fn lowered(score: f64, weight: f64) -> f64 {
    if score < 0.0 {
        score * (2.0 - weight)
    } else {
        score * weight
    }
}

/// Weight, order and cap of one source, for a caller that merges several and calls
/// [`OriginFilter::settle`] at the end. The input scores are the found ones, not lowered ones.
pub(crate) fn places<T>(items: &[Ranked<T>]) -> Vec<usize> {
    let numbered = items
        .iter()
        .enumerate()
        .map(|(at, item)| Ranked {
            item: at,
            score: item.score,
            verdict: item.verdict,
        })
        .collect();
    rank(numbered, |verdict| verdict.enforced)
        .0
        .into_iter()
        .map(|item| item.item)
        .collect()
}

/// Weight, order and cap (R7). `applies` says for which cards; the others keep score and place among
/// equals and take no place of the cap. This is where a withheld card leaves a list or a merged recall.
/// A list in which the check applies to no card comes back as it was.
fn rank<T>(items: Vec<Ranked<T>>, applies: impl Fn(Verdict) -> bool) -> (Vec<Ranked<T>>, Counts) {
    let mut counts = Counts::default();
    if !items.iter().any(|item| applies(item.verdict)) {
        return (items, counts);
    }
    let mut weighed = Vec::with_capacity(items.len());
    for mut item in items {
        if applies(item.verdict) {
            counts.note(item.verdict.outcome);
            match item.verdict.outcome {
                Outcome::SameChat => {}
                Outcome::Released => {
                    counts.downweighted += 1;
                    item.score = item.score.map(|score| lowered(score, item.verdict.weight));
                }
                _ => continue,
            }
        }
        weighed.push(item);
    }
    let score = |item: &Ranked<T>| item.score.unwrap_or(f64::NEG_INFINITY);
    // Stable: equal scores keep their order.
    weighed.sort_by(|a, b| score(b).partial_cmp(&score(a)).unwrap_or(Ordering::Equal));
    weighed.retain(|item| {
        if !applies(item.verdict) || item.verdict.outcome != Outcome::Released {
            return true;
        }
        if counts.released == MAX_FOREIGN {
            counts.capped += 1;
            return false;
        }
        counts.released += 1;
        true
    });
    (weighed, counts)
}

/// `{base}/_sensitivity/verdicts.jsonl`. No such file is no verdict; every other failure is an error.
fn read_verdicts(base: &Path, limit: u64) -> Result<ImportedVerdicts, StoreError> {
    let open = || {
        TrustedDirectory::open(base)?
            .open_child("_sensitivity")?
            .open_file("verdicts.jsonl")
    };
    let file = match open() {
        Ok(file) => file,
        Err(StoreError::Io {
            kind: std::io::ErrorKind::NotFound,
        }) => return Ok(ImportedVerdicts::default()),
        Err(error) => return Err(error),
    };
    let mut content = String::new();
    file.take(limit + 1).read_to_string(&mut content)?;
    if content.len() as u64 > limit {
        return Err(StoreError::Corrupt);
    }
    let read = ImportedVerdicts::from_jsonl(&content);
    if read.unreadable_lines() != 0 {
        log::warn!(
            "recall origin: {} imported verdict lines name no card",
            read.unreadable_lines()
        );
    }
    Ok(read)
}

/// The log lines of this thread, for tests of what a request reports.
#[cfg(test)]
pub(crate) mod reports {
    use std::cell::RefCell;

    thread_local! {
        static LINES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) fn push(line: String) {
        LINES.with_borrow_mut(|lines| lines.push(line));
    }

    pub(crate) fn take() -> Vec<String> {
        LINES.take()
    }
}

#[cfg(test)]
#[path = "filter_tests.rs"]
mod tests;
