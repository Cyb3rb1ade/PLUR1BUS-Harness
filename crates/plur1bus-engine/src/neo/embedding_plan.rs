//! Bounded live queue selection. Only authorized current target text reaches the provider.
//!
//! In three steps: [`choose`] and [`plan`] run under the workspace lease, [`embed`] between
//! them without it, so nobody waits for a provider to write to the workspace.
//!
//! A deletion (`forget`) is recorded beside the cards and leaves the Neo journals alone, so the
//! record is asked too: right before a text goes out, and once more for everything that is
//! about to be published, because a deletion does not wait for the workspace lease.
use super::{
    capture_journal::CaptureJournal,
    derived_fields::{field, object, set, text},
    embedding_drain::{DrainOptions, DrainResult},
    embedding_publication::Session,
    embedding_vectors::{self, Snapshot},
    journal_io, journal_memo,
    merged::RecordKind,
    merged_order::{field as optional, string, truthy},
    ownership::Ownership,
    sources::{statement, Forgotten},
};
use crate::{
    context::RequestContext,
    contract::{deadline_now, Cancel, EmbedError, EmbedKind, EngineError, StoreError},
    embedding::EmbeddingProvider,
    store::directory::TrustedDirectory,
    text::{js::JsString, json::TolerantJsonValue as Json},
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    time::Duration,
};
pub(super) const TARGETS: [&str; 3] = [
    "memory-candidates.jsonl",
    "behavior-cards.jsonl",
    "turn-journal.jsonl",
];
/// What the journals in [`TARGETS`] hold.
const KINDS: [RecordKind; 3] = [
    RecordKind::Candidates,
    RecordKind::Behavior,
    RecordKind::Turns,
];
pub(super) const QUEUE: &str = "embedding-queue.jsonl";

/// The latest queue row of each ID, the last one written, as positions in file order.
/// RY-B4: positions instead of copied rows; every row's ID is still validated.
pub(super) fn latest_queue_positions(rows: &[Json]) -> Result<Vec<usize>, StoreError> {
    let mut latest = HashMap::new();
    for (position, row) in rows.iter().enumerate() {
        latest.insert(journal_io::id(row)?, position);
    }
    let mut positions: Vec<usize> = latest.into_values().collect();
    positions.sort_unstable();
    Ok(positions)
}
pub(super) fn private(row: &Json, ctx: &RequestContext) -> bool {
    journal_io::owned(row, ctx) && optional(row, "scope") == Some(&text("agent_private"))
}
pub(super) fn live(row: &Json, ctx: &RequestContext) -> bool {
    private(row, ctx)
        && !["tombstoned", "pruned", "deleted"]
            .iter()
            .any(|s| optional(row, "status") == Some(&text(s)))
        && optional(row, "deleted") != Some(&Json::Bool(true))
        && !optional(row, "quality")
            .is_some_and(|q| optional(q, "pruned") == Some(&Json::Bool(true)))
}
fn impact(row: &Json) -> String {
    let value = ["impact", "risk", "priority"]
        .iter()
        .filter_map(|k| optional(row, k))
        .find(|v| truthy(v))
        .map(string)
        .unwrap_or_else(|| JsString::from("low"))
        .to_utf8_lossy()
        .to_lowercase();
    if ["low", "medium", "high", "critical"].contains(&value.as_str()) {
        value
    } else {
        "low".into()
    }
}
fn target_index(row: &Json) -> Option<usize> {
    let Json::String(kind) = optional(row, "targetType")? else {
        return None;
    };
    match kind.to_utf8_lossy().as_str() {
        "memory" => Some(0),
        "behavior" => Some(1),
        "turn" => Some(2),
        _ => None,
    }
}
fn changed(file: &str, before: Json, after: Json) -> Json {
    object(vec![
        ("file", text(file)),
        ("before", before),
        ("after", after),
    ])
}
fn fresh(source: &Json, dimensions: usize, impact: &str, now: &str) -> Result<Json, StoreError> {
    let Json::Object(mut fields) = source.clone() else {
        return Err(StoreError::Corrupt);
    };
    fields.retain(|(k, _)| k != &JsString::from("embedding"));
    let mut row = Json::Object(fields);
    for (key, value) in [
        ("embeddingStatus", text("fresh")),
        ("embeddingDims", embedding_vectors::number(dimensions)),
        ("embeddingStore", text("sidecar")),
        ("embeddingImpact", text(impact)),
        ("embeddingUpdatedAt", text(now)),
    ] {
        set(&mut row, key, value)?;
    }
    Ok(row)
}
/// Whether a target holds a forgotten message, or a text that is not to be stored again.
fn forgotten(
    journal: &CaptureJournal,
    ctx: &RequestContext,
    kind: usize,
    target: &Json,
) -> Result<bool, EngineError> {
    Ok(is_forgotten(&journal.forgotten(ctx)?, ctx, kind, target))
}
pub(super) fn is_forgotten(
    record: &Forgotten,
    ctx: &RequestContext,
    kind: usize,
    target: &Json,
) -> bool {
    record.hides(KINDS[kind], target) || record.refuses(ctx.agent_id.as_str(), KINDS[kind], target)
}
/// One queue entry of a drain, as it was when it was chosen under the workspace lease.
pub(super) struct Chosen {
    item: Json,
    impact: String,
    /// The target's journal, its ID and its latest revision, or why there is none to embed.
    kind: Option<usize>,
    id: Option<JsString>,
    target: Result<Json, &'static str>,
}
enum Outcome {
    Embedded(Vec<f32>),
    /// The queue status and its reason.
    Settled(&'static str, &'static str),
}
/// A chosen entry and what became of it while the workspace lease was free.
pub(super) struct Attempt {
    chosen: Chosen,
    outcome: Outcome,
}

/// Where [`embed`] works without the workspace lease.
pub(super) struct Beside<'a> {
    pub dir: &'a TrustedDirectory,
    pub ctx: &'a RequestContext,
    pub proof: &'a Ownership,
    /// This drain is the only one here, and the binding and the policy still hold.
    pub check: &'a dyn Fn() -> Result<(), EngineError>,
    /// Knows the deletions on record.
    pub journal: &'a CaptureJournal,
}

/// The caller's queue as it is now: rows, and the positions of the entries it may see.
fn queue_of(
    session: &Session<'_>,
    cancel: &Cancel,
) -> Result<(std::sync::Arc<Vec<Json>>, Vec<usize>), EngineError> {
    // RY-B4: the queue and its ownership facts come from the parse memo.
    let bytes = journal_io::bytes(session.dir, QUEUE, cancel)?.unwrap_or_default();
    let (rows, owned) =
        journal_memo::owned(&session.dir.path().join(QUEUE), &bytes, session.ctx, cancel)?;
    let mut positions = latest_queue_positions(&rows)?;
    positions
        .retain(|&at| owned[at].1 && optional(&rows[at], "scope") == Some(&text("agent_private")));
    Ok((rows, positions))
}
fn is_pending(item: &Json) -> bool {
    optional(item, "status") == Some(&text("pending"))
}
/// The targets whose vector is gone although their entry is done: they were made in another vector
/// space, and the sidecar was begun anew for this one. Their entries are worked off once more. Several
/// entries of one target count once.
#[derive(Default)]
struct Lost {
    /// The records with a vector; `None` without a provider, who could not make one either.
    known: Option<HashSet<String>>,
    seen: HashSet<(usize, JsString)>,
}
impl Lost {
    fn of(vectors: Option<&Snapshot>) -> Self {
        Self {
            known: vectors.map(Snapshot::ids),
            seen: HashSet::new(),
        }
    }
    fn is(&mut self, item: &Json, target: Option<(usize, &Json)>) -> Result<bool, StoreError> {
        let (Some(known), Some((kind, target))) = (&self.known, target) else {
            return Ok(false);
        };
        let says = |row, key, value| optional(row, key) == Some(&text(value));
        let inline = optional(target, "embedding").is_some_and(|v| v != &Json::Null);
        let id = journal_io::id(target)?;
        Ok(says(item, "status", "done")
            && says(target, "embeddingStatus", "fresh")
            && says(target, "embeddingStore", "sidecar")
            && !inline
            && !known.contains(&id.to_utf8_lossy())
            && self.seen.insert((kind, id)))
    }
}
fn dimensions(provider: &dyn EmbeddingProvider) -> Result<usize, StoreError> {
    let dimension = provider.identity().dimension.as_u64();
    usize::try_from(dimension.ok_or(StoreError::InvalidInput)?)
        .map_err(|_| StoreError::InvalidInput)
}
/// The vector sidecar as it is now; refused if it belongs to another vector space, which [`choose`]
/// has begun anew by then.
fn vectors(
    session: &Session<'_>,
    provider: Option<&dyn EmbeddingProvider>,
    space: Option<&str>,
    cancel: &Cancel,
) -> Result<Option<Snapshot>, EngineError> {
    match (provider, space) {
        (Some(provider), Some(space)) => Ok(Some(Snapshot::open(
            session.dir,
            session.proof,
            space,
            dimensions(provider)?,
            cancel,
        )?)),
        (None, None) => Ok(None),
        _ => Err(StoreError::InvalidInput.into()),
    }
}

/// Under the workspace lease: the entries this drain works on, in queue order, and how many
/// pending ones the caller has. A drain that looks `again` leaves the deferred ones alone:
/// it has just tried them.
pub(super) fn choose(
    session: &Session<'_>,
    provider: Option<&dyn EmbeddingProvider>,
    space: Option<&str>,
    options: &DrainOptions,
    again: bool,
    cancel: &Cancel,
) -> Result<(Vec<Chosen>, usize), EngineError> {
    (session.check)()?;
    let (rows, queue) = queue_of(session, cancel)?;
    // The vectors of another model are begun anew before any text goes out.
    if let (Some(provider), Some(space)) = (provider, space) {
        let (dir, proof, width) = (session.dir, session.proof, dimensions(provider)?);
        embedding_vectors::renew(dir, proof, space, width, cancel, session.check)?;
    }
    let mut lost = Lost::of(vectors(session, provider, space, cancel)?.as_ref());
    let target_rows = TARGETS
        .iter()
        .map(|file| journal_io::shared_rows(session.dir, file, cancel))
        .collect::<Result<Vec<_>, _>>()?;
    let targets = target_rows
        .iter()
        .map(|rows| journal_io::latest_refs(rows))
        .collect::<Result<Vec<_>, _>>()?;
    let limit = options.limit();
    let mut chosen = Vec::new();
    let mut remade = 0;
    for item in queue.iter().map(|&at| &rows[at]) {
        cancel.check()?;
        let impact = impact(item);
        let status = optional(item, "status").map(string).unwrap_or_default();
        let kind = target_index(item);
        let id = match optional(item, "targetId") {
            Some(Json::String(id)) => Some(id.clone()),
            _ => None,
        };
        let target = kind
            .zip(id.as_ref())
            .and_then(|(kind, id)| Some((kind, *targets[kind].get(id)?)))
            .filter(|(_, target)| live(target, session.ctx));
        let remake = lost.is(item, target)?;
        remade += usize::from(remake);
        if chosen.len() >= limit
            || !options.impact.accepts(&impact)
            || (!status.is_empty()
                && status != JsString::from("pending")
                && !(status == JsString::from("deferred") && provider.is_some() && !again)
                && !remake)
        {
            continue;
        }
        let target = match target {
            None => Err("missing_target"),
            Some((kind, target)) if forgotten(session.journal, session.ctx, kind, target)? => {
                Err("deleted_target")
            }
            Some((_, target)) => Ok(target.clone()),
        };
        chosen.push(Chosen {
            item: item.clone(),
            impact,
            kind,
            id,
            target,
        });
    }
    let pending = queue.iter().filter(|&&at| is_pending(&rows[at])).count();
    Ok((chosen, pending + remade))
}

/// Whether the row that carries this ID now is still exactly `before`. A row of somebody
/// else under the ID is no change but a corrupt journal.
fn unchanged(now: Option<&Json>, before: &Json, ctx: &RequestContext) -> Result<bool, StoreError> {
    match now {
        Some(now) if !private(now, ctx) => Err(StoreError::Corrupt),
        now => Ok(now == Some(before)),
    }
}

/// [`statement`] for the embedding trait, which accepts UTF-8; native captured text is UTF-8.
/// Refuse a lossy source conversion rather than embedding different text than the stored one.
fn content(target: &Json) -> Result<String, StoreError> {
    let original = statement(RecordKind::Candidates, target);
    let content = original.to_utf8_lossy();
    if JsString::from(content.as_str()) != original {
        return Err(StoreError::InvalidInput);
    }
    Ok(content)
}

/// What a drain embeds before it publishes, at most: this many entries, or what it is done
/// with after this long. A publication that fails costs no more than that. Every publication
/// reads the vectors and journals of the workspace anew and syncs what it writes, so much
/// smaller parts would spend a long drain on publishing.
pub(super) const PART_ITEMS: usize = 50;
const PART_TIME: Duration = Duration::from_secs(10);

/// Embed the next part of the chosen entries while the workspace lease is free: captures,
/// corrections and deletions go on meanwhile. Nothing is written. Whatever ends the drain's
/// embedding empties `rest`.
///
/// Every text is compared with its journal and with the deletions on record right before it
/// goes out, so what was deleted or corrected since is left out. The journals are read
/// beside their writers: they grow by whole lines or are replaced as a whole, and a read
/// that such a replacement hits ends the embedding. [`plan`] looks at everything again under
/// the lease.
pub(super) fn embed(
    rest: &mut VecDeque<Chosen>,
    beside: &Beside<'_>,
    provider: Option<&dyn EmbeddingProvider>,
    embedding: &Cancel,
    cancel: &Cancel,
) -> Result<Vec<Attempt>, EngineError> {
    let Beside { dir, ctx, .. } = *beside;
    let mut attempts = Vec::new();
    let end = deadline_now() + PART_TIME;
    while attempts.len() < PART_ITEMS && (attempts.is_empty() || deadline_now() < end) {
        let Some(chosen) = rest.pop_front() else {
            break;
        };
        cancel.check()?;
        // Out of time: what is done so far is published, the rest stays pending.
        if embedding.is_cancelled() {
            rest.clear();
            break;
        }
        let known = chosen
            .kind
            .zip(chosen.id.as_ref().filter(|id| !id.is_empty()));
        let outcome = match (known, &chosen.target, provider) {
            (None, _, _) => Outcome::Settled("skipped", "unsupported_target"),
            (Some(_), Err(reason), _) => Outcome::Settled("skipped", reason),
            (Some(_), Ok(_), None) => Outcome::Settled("deferred", "embedder_unavailable"),
            (Some((kind, id)), Ok(target), Some(provider)) => {
                (beside.check)()?;
                let read = |file| journal_io::shared_rows(dir, file, cancel);
                let (Ok(targets), Ok(queue)) = (read(TARGETS[kind]), read(QUEUE)) else {
                    cancel.check()?;
                    log::info!(
                        "neo: a journal was replaced beside an embedding drain, which looks again"
                    );
                    rest.clear();
                    break;
                };
                let item = latest_queue_positions(&queue)?
                    .into_iter()
                    .map(|at| &queue[at])
                    .find(|row| journal_io::id(row).ok() == journal_io::id(&chosen.item).ok());
                if !unchanged(journal_io::latest_of(&targets, id)?, target, ctx)?
                    || !unchanged(item, &chosen.item, ctx)?
                {
                    continue;
                }
                let content = content(target)?;
                // The last word before the text leaves: the reads above took their time.
                (beside.check)()?;
                if forgotten(beside.journal, ctx, kind, target)? {
                    Outcome::Settled("skipped", "deleted_target")
                } else {
                    #[cfg(test)]
                    crate::embedding::seam::EmbedHook::run(
                        std::slice::from_ref(&content),
                        crate::embedding::seam::Handed::Drain,
                        embedding,
                    );
                    let response = provider.embed(&[content], EmbedKind::Passage, embedding);
                    cancel.check()?;
                    (beside.check)()?;
                    match response {
                        // Cut off by the time limit, whatever the provider calls it: that says
                        // nothing about this text. A vector that came back all the same is used.
                        Err(_) if embedding.is_cancelled() => {
                            rest.clear();
                            break;
                        }
                        Err(EmbedError::Cancelled(error)) => return Err(error.into()),
                        Err(EmbedError::InvalidVector) => {
                            Outcome::Settled("deferred", "invalid_embedding")
                        }
                        Err(_) => Outcome::Settled("deferred", "embedder_failed"),
                        Ok(mut response)
                            if response.len() == 1
                                && !response[0].is_empty()
                                && Some(response[0].len()) == dimensions(provider).ok()
                                && response[0].iter().all(|value| value.is_finite()) =>
                        {
                            Outcome::Embedded(response.swap_remove(0))
                        }
                        Ok(_) => Outcome::Settled("deferred", "invalid_embedding"),
                    }
                }
            }
        };
        attempts.push(Attempt { chosen, outcome });
    }
    Ok(attempts)
}

/// Under the workspace lease again: a plan of every attempt whose queue entry and target are
/// still exactly what was chosen. Whatever changed since keeps its present state, and a
/// later drain works on that.
pub(super) fn plan(
    session: &Session<'_>,
    attempts: Vec<Attempt>,
    provider: Option<&dyn EmbeddingProvider>,
    space: Option<&str>,
    cancel: &Cancel,
) -> Result<(Option<Json>, DrainResult), EngineError> {
    (session.check)()?;
    let (rows, queue) = queue_of(session, cancel)?;
    let entries = latest_queue_positions(&rows)?
        .into_iter()
        .map(|at| Ok((journal_io::id(&rows[at])?, &rows[at])))
        .collect::<Result<HashMap<_, _>, StoreError>>()?;
    let target_rows = TARGETS
        .iter()
        .map(|file| journal_io::shared_rows(session.dir, file, cancel))
        .collect::<Result<Vec<_>, _>>()?;
    let targets = target_rows
        .iter()
        .map(|rows| journal_io::latest_refs(rows))
        .collect::<Result<Vec<_>, _>>()?;
    let mut vectors = vectors(session, provider, space, cancel)?;
    let mut lost = Lost::of(vectors.as_ref());
    let mut result = DrainResult::default();
    let mut updates: [Vec<Json>; 3] = std::array::from_fn(|_| vec![]);
    let mut vector_groups: [Vec<(JsString, Vec<f32>)>; 3] = std::array::from_fn(|_| vec![]);
    let mut queue_updates = Vec::new();
    let mut processed = HashSet::new();
    for Attempt { chosen, outcome } in attempts {
        cancel.check()?;
        let entry = journal_io::id(&chosen.item)?;
        if !unchanged(entries.get(&entry).copied(), &chosen.item, session.ctx)? {
            continue;
        }
        let now = chosen
            .kind
            .zip(chosen.id.as_ref())
            .and_then(|(kind, id)| targets[kind].get(id).copied());
        let (next, reason) = match (outcome, &chosen.target, chosen.kind, chosen.id) {
            (Outcome::Embedded(vector), Ok(target), Some(kind), Some(id)) => {
                if !unchanged(now, target, session.ctx)?
                    || forgotten(session.journal, session.ctx, kind, target)?
                {
                    continue;
                }
                let after = fresh(target, vector.len(), &chosen.impact, session.now)?;
                // Multiple impact entries for the same target preserve all vector appends, but
                // one final metadata revision suffices. Its before-state remains the source.
                let known = updates[kind].iter_mut().find(|update| {
                    field(update, "before")
                        .and_then(journal_io::id)
                        .ok()
                        .as_ref()
                        == Some(&id)
                });
                match known {
                    Some(update) => set(update, "after", after)?,
                    None => updates[kind].push(changed(TARGETS[kind], target.clone(), after)),
                }
                vector_groups[kind].push((id, vector));
                ("done", "low_impact_auto_processed")
            }
            (Outcome::Embedded(_), ..) => return Err(StoreError::Corrupt.into()),
            (Outcome::Settled(status, reason), ..) => {
                // The target is there by now: the entry is not settled as skipped.
                if let ("skipped", Some(now), Some(kind)) = (status, now, chosen.kind) {
                    if live(now, session.ctx)
                        && !forgotten(session.journal, session.ctx, kind, now)?
                    {
                        continue;
                    }
                }
                (status, reason)
            }
        };
        let mut item = chosen.item.clone();
        for (key, value) in [
            ("impact", text(&chosen.impact)),
            ("status", text(next)),
            ("processedAt", text(session.now)),
            ("reason", text(reason)),
        ] {
            set(&mut item, key, value)?;
        }
        queue_updates.push(changed(QUEUE, chosen.item, item));
        // Its status is now one of done, deferred or skipped, never pending.
        processed.insert(entry);
        match next {
            "done" => result.processed += 1,
            "deferred" => result.deferred += 1,
            _ => result.skipped += 1,
        }
    }
    for item in queue.iter().map(|&at| &rows[at]) {
        let target = target_index(item).and_then(|kind| {
            let Some(Json::String(id)) = optional(item, "targetId") else {
                return None;
            };
            Some((kind, *targets[kind].get(id)?)).filter(|(_, row)| live(row, session.ctx))
        });
        let waits = is_pending(item) || lost.is(item, target)?;
        if waits && !processed.contains(&journal_io::id(item)?) {
            result.pending += 1;
        }
    }
    if queue_updates.is_empty() {
        return Ok((None, result));
    }
    if let Some(vectors) = vectors.as_mut() {
        for (id, vector) in vector_groups.into_iter().flatten() {
            vectors.push(&id, &vector)?;
        }
    }
    let vector_plan = vectors
        .map(Snapshot::freeze)
        .transpose()?
        .unwrap_or(Json::Null);
    let changes = updates.into_iter().flatten().chain(queue_updates).collect();
    let plan = object(vec![
        ("version", embedding_vectors::number(1)),
        ("caller", session.caller.clone()),
        ("changes", Json::Array(changes)),
        ("vectors", vector_plan),
    ]);
    super::embedding_publication::preflight(session, &plan, cancel)?;
    Ok((Some(plan), result))
}
