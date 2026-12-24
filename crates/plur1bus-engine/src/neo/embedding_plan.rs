//! Bounded live queue selection. Only authorized current target text reaches the provider.
//!
//! A deletion (`forget`) is recorded beside the cards and leaves the Neo journals alone, so the
//! record is asked too: right before a text goes out, and once more for everything that is
//! about to be published, because a deletion does not wait for the workspace lease.
use super::{
    derived_fields::{field, object, set, text},
    embedding_drain::{DrainOptions, DrainResult},
    embedding_publication::Session,
    embedding_vectors::{self, Snapshot},
    journal_io, journal_memo,
    merged_order::{field as optional, string, truthy},
};
use crate::{
    context::RequestContext,
    contract::{Cancel, EmbedError, EmbedKind, EngineError, StoreError},
    embedding::EmbeddingProvider,
    text::{js::JsString, json::TolerantJsonValue as Json},
};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
};
pub(super) const TARGETS: [&str; 3] = [
    "memory-candidates.jsonl",
    "behavior-cards.jsonl",
    "turn-journal.jsonl",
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
/// The text of a target.
fn statement(target: &Json) -> JsString {
    ["statement", "content"]
        .iter()
        .filter_map(|key| optional(target, key))
        .find(|value| truthy(value))
        .map(string)
        .unwrap_or_default()
}
/// Whether the text of a target is on record as deleted.
fn forgotten(session: &Session<'_>, target: &Json) -> Result<bool, EngineError> {
    let text = statement(target).to_utf8_lossy();
    session.journal.forgotten(session.ctx, &text)
}
pub(super) fn build(
    session: &Session<'_>,
    provider: Option<&dyn EmbeddingProvider>,
    space: Option<&str>,
    options: &DrainOptions,
    embedding: &Cancel,
    cancel: &Cancel,
) -> Result<(Option<Json>, DrainResult), EngineError> {
    (session.check)()?;
    // RY-B4: the queue and its targets come from the parse memo and are borrowed; a row is
    // copied only when it changes. The queue's ownership facts are carried forward too.
    let queue_bytes = journal_io::bytes(session.dir, QUEUE, cancel)?.unwrap_or_default();
    let (queue_rows, queue_owned) = journal_memo::owned(
        &session.dir.path().join(QUEUE),
        &queue_bytes,
        session.ctx,
        cancel,
    )?;
    let queue = latest_queue_positions(&queue_rows)?;
    let private_at = |position: usize| {
        queue_owned[position].1
            && optional(&queue_rows[position], "scope") == Some(&text("agent_private"))
    };
    let target_rows = TARGETS
        .iter()
        .map(|file| journal_io::shared_rows(session.dir, file, cancel))
        .collect::<Result<Vec<_>, _>>()?;
    let mut targets = Vec::new();
    for rows in &target_rows {
        targets.push(
            journal_io::latest_refs(rows)?
                .into_iter()
                .map(|(id, row)| (id, Cow::Borrowed(row)))
                .collect::<HashMap<_, _>>(),
        );
    }
    let mut vectors = match (provider, space) {
        (Some(p), Some(space)) => Some(Snapshot::open(
            session.dir,
            session.proof,
            space,
            usize::try_from(
                p.identity()
                    .dimension
                    .as_u64()
                    .ok_or(StoreError::InvalidInput)?,
            )
            .map_err(|_| StoreError::InvalidInput)?,
            cancel,
        )?),
        (None, None) => None,
        _ => return Err(StoreError::InvalidInput.into()),
    };
    let limit = if options.max_items == 0 {
        100
    } else {
        options.max_items
    };
    let mut attempts = 0;
    let mut result = DrainResult::default();
    let mut updates: [Vec<Json>; 3] = std::array::from_fn(|_| vec![]);
    let mut vector_groups: [Vec<(JsString, Vec<f32>)>; 3] = std::array::from_fn(|_| vec![]);
    let mut queue_updates: Vec<(usize, Json)> = Vec::new();
    let mut embedded = Vec::new();
    let mut seen_targets = HashSet::new();
    let mut processed = HashSet::new();
    for &position in &queue {
        cancel.check()?;
        // Out of time: what is done so far is published, the rest stays pending.
        if embedding.is_cancelled() {
            break;
        }
        let item = &queue_rows[position];
        if !private_at(position) {
            continue;
        }
        let impact = impact(item);
        let status = optional(item, "status").map(string).unwrap_or_default();
        if attempts >= limit
            || !options.impact.accepts(&impact)
            || (!status.is_empty()
                && status != JsString::from("pending")
                && !(status == JsString::from("deferred") && provider.is_some()))
        {
            continue;
        }
        attempts += 1;
        let kind = target_index(item);
        let id = optional(item, "targetId").and_then(|v| {
            if let Json::String(v) = v {
                Some(v.clone())
            } else {
                None
            }
        });
        let target = kind
            .zip(id.as_ref())
            .and_then(|(k, id)| targets[k].get(id))
            .cloned();
        let mut output = None;
        let (next, reason) = if kind.is_none() || id.as_ref().is_none_or(JsString::is_empty) {
            ("skipped", "unsupported_target")
        } else if target.as_ref().is_none_or(|t| !live(t, session.ctx)) {
            ("skipped", "missing_target")
        } else if let (Some(p), Some(target)) = (provider, target.as_ref()) {
            (session.check)()?;
            // Re-read the exact queued source immediately before disclosure. A custom provider
            // or external editor may have changed a later target since this batch was selected.
            let k = kind.ok_or(StoreError::Corrupt)?;
            let target_id = id.as_ref().ok_or(StoreError::Corrupt)?;
            let baseline = updates[k]
                .iter()
                .find(|v| {
                    field(v, "before").and_then(journal_io::id).ok().as_ref() == Some(target_id)
                })
                .map(|v| field(v, "before"))
                .transpose()?
                .unwrap_or(&**target);
            // RY-B4: only this target's latest revision is compared; the other rows are
            // still read in full and their IDs validated, without copying them.
            let current = journal_io::shared_rows(session.dir, TARGETS[k], cancel)?;
            if !journal_io::latest_of(&current, target_id)?
                .is_some_and(|v| v == baseline && live(v, session.ctx))
            {
                return Err(StoreError::Corrupt.into());
            }
            let current_queue = journal_io::shared_rows(session.dir, QUEUE, cancel)?;
            if !latest_queue_positions(&current_queue)?
                .into_iter()
                .any(|p| {
                    let v = &current_queue[p];
                    v == item && private(v, session.ctx)
                })
            {
                return Err(StoreError::Corrupt.into());
            }
            // The embedding trait accepts UTF-8; native captured text is UTF-8. Refuse a lossy
            // source conversion rather than embedding different text than the stored target.
            let original = statement(target);
            let content = original.to_utf8_lossy();
            if JsString::from(content.as_str()) != original {
                return Err(StoreError::InvalidInput.into());
            }
            // The last word before the text leaves: the reads above took their time.
            (session.check)()?;
            if forgotten(session, target)? {
                ("skipped", "deleted_target")
            } else {
                #[cfg(test)]
                crate::embedding::seam::EmbedHook::run(
                    std::slice::from_ref(&content),
                    crate::embedding::seam::Handed::Drain,
                    embedding,
                );
                let response = p.embed(&[content], EmbedKind::Passage, embedding);
                cancel.check()?;
                (session.check)()?;
                match response {
                    // Cut off by the time limit, whatever the provider calls it: that says
                    // nothing about this text. A vector that came back all the same is used.
                    Err(_) if embedding.is_cancelled() => break,
                    Err(EmbedError::Cancelled(error)) => return Err(error.into()),
                    Err(EmbedError::InvalidVector) => ("deferred", "invalid_embedding"),
                    Err(_) => ("deferred", "embedder_failed"),
                    Ok(mut response)
                        if response.len() == 1
                            && !response[0].is_empty()
                            && Some(response[0].len() as u64)
                                == p.identity().dimension.as_u64()
                            && response[0].iter().all(|v| v.is_finite()) =>
                    {
                        output = response.pop();
                        ("done", "low_impact_auto_processed")
                    }
                    Ok(_) => ("deferred", "invalid_embedding"),
                }
            }
        } else {
            ("deferred", "embedder_unavailable")
        };
        if let (Some(vector), Some(source), Some(kind), Some(id)) = (output, target, kind, id) {
            let after = fresh(&source, vector.len(), &impact, session.now)?;
            // Multiple impact entries for the same target preserve all vector appends, but one
            // final metadata revision suffices. Its before-state remains the original source.
            embedded.push((position, kind, id.clone()));
            if seen_targets.insert((kind, id.clone())) {
                updates[kind].push(changed(TARGETS[kind], source.into_owned(), after.clone()));
            } else {
                let update = updates[kind]
                    .iter_mut()
                    .find(|v| field(v, "after").and_then(journal_io::id).ok() == Some(id.clone()))
                    .ok_or(StoreError::Corrupt)?;
                set(update, "after", after.clone())?;
            }
            targets[kind].insert(id.clone(), Cow::Owned(after));
            vector_groups[kind].push((id, vector));
        }
        let before = item.clone();
        let mut item = item.clone();
        for (key, value) in [
            ("impact", text(&impact)),
            ("status", text(next)),
            ("processedAt", text(session.now)),
            ("reason", text(reason)),
        ] {
            set(&mut item, key, value)?;
        }
        queue_updates.push((position, changed(QUEUE, before, item)));
        // Its status is now one of done, deferred or skipped, never pending.
        processed.insert(position);
        match next {
            "done" => result.processed += 1,
            "deferred" => result.deferred += 1,
            _ => result.skipped += 1,
        }
    }
    // Deleted while the provider worked: no vector and no word about the entry. The next
    // drain finds the text on record and settles the entry without handing it out.
    let mut gone = HashSet::new();
    for (position, kind, id) in embedded {
        let target = targets[kind].get(&id).ok_or(StoreError::Corrupt)?;
        if forgotten(session, target)? {
            processed.remove(&position);
            queue_updates.retain(|(of, _)| *of != position);
            result.processed -= 1;
            gone.insert((kind, id));
        }
    }
    for (kind, id) in &gone {
        vector_groups[*kind].retain(|(of, _)| of != id);
        updates[*kind].retain(|update| {
            field(update, "before")
                .and_then(journal_io::id)
                .ok()
                .as_ref()
                != Some(id)
        });
    }
    result.pending = queue
        .iter()
        .filter(|&&position| {
            !processed.contains(&position)
                && private_at(position)
                && optional(&queue_rows[position], "status") == Some(&text("pending"))
        })
        .count();
    if queue_updates.is_empty() {
        return Ok((None, result));
    }
    if let Some(vectors) = vectors.as_mut() {
        for group in vector_groups {
            for (id, vector) in group {
                vectors.push(&id, &vector)?;
            }
        }
    }
    let vector_plan = vectors
        .map(Snapshot::freeze)
        .transpose()?
        .unwrap_or(Json::Null);
    let queue_updates = queue_updates.into_iter().map(|(_, update)| update);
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
