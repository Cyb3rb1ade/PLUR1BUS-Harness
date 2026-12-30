//! Replay of an exact saved vector append, followed by authorized metadata and queue revisions.
use super::{
    capture_journal::CaptureJournal,
    derived_fields::{field, set, str_field, text, validate_object},
    embedding_plan::{self, QUEUE, TARGETS},
    embedding_vectors, episode_io, journal_io,
    ownership::Ownership,
};
use crate::{
    context::RequestContext,
    contract::{Cancel, EngineError, HostError, StoreError},
    store::{atomic_write::atomic_write, directory::TrustedDirectory, state_file::StateFile},
    text::{
        js::JsString,
        json::{write_json, TolerantJsonValue as Json},
    },
};
use std::collections::{HashMap, HashSet};

pub(super) struct Session<'a> {
    pub dir: &'a TrustedDirectory,
    pub proof: &'a Ownership,
    pub name: String,
    pub ctx: &'a RequestContext,
    pub check: &'a dyn Fn() -> Result<(), EngineError>,
    pub journal: &'a CaptureJournal,
    pub now: &'a str,
    pub caller: Json,
}
fn changes(plan: &Json) -> Result<&[Json], StoreError> {
    if field(plan, "version")? != &embedding_vectors::number(1) {
        return Err(StoreError::Corrupt);
    }
    let Json::Array(changes) = field(plan, "changes")? else {
        return Err(StoreError::Corrupt);
    };
    if changes.len() > 2000 || changes.is_empty() {
        return Err(StoreError::Corrupt);
    }
    Ok(changes)
}
fn file(change: &Json) -> Result<String, StoreError> {
    let name = str_field(change, "file")?.to_utf8_lossy();
    if !TARGETS.contains(&name.as_str()) && name != QUEUE {
        return Err(StoreError::Corrupt);
    }
    Ok(name)
}
/// The latest row of each ID, borrowed: the last one for the queue, by time for targets.
fn latest<'a>(rows: &'a [Json], file: &str) -> Result<HashMap<JsString, &'a Json>, StoreError> {
    if file == QUEUE {
        embedding_plan::latest_queue_positions(rows)?
            .into_iter()
            .map(|p| Ok((journal_io::id(&rows[p])?, &rows[p])))
            .collect()
    } else {
        journal_io::latest_refs(rows)
    }
}
fn validate_change(change: &Json, ctx: &RequestContext) -> Result<(), StoreError> {
    validate_object(change)?;
    let file = file(change)?;
    let before = field(change, "before")?;
    let after = field(change, "after")?;
    validate_object(before)?;
    validate_object(after)?;
    if !embedding_plan::private(before, ctx)
        || !embedding_plan::private(after, ctx)
        || journal_io::id(before)? != journal_io::id(after)?
    {
        return Err(StoreError::Corrupt);
    }
    let allowed: &[&str] = if file == QUEUE {
        &["impact", "status", "processedAt", "reason"]
    } else {
        if !embedding_plan::live(before, ctx)
            || !embedding_plan::live(after, ctx)
            || field(after, "embeddingStatus")? != &text("fresh")
            || field(after, "embeddingStore")? != &text("sidecar")
        {
            return Err(StoreError::Corrupt);
        }
        &[
            "embedding",
            "embeddingStatus",
            "embeddingDims",
            "embeddingStore",
            "embeddingImpact",
            "embeddingUpdatedAt",
        ]
    };
    let strip = |row: &Json| -> Json {
        match row {
            Json::Object(fields) => Json::Object(
                fields
                    .iter()
                    .filter(|(k, _)| !allowed.iter().any(|a| k == &JsString::from(*a)))
                    .cloned()
                    .collect(),
            ),
            _ => Json::Null,
        }
    };
    if strip(before) != strip(after) {
        return Err(StoreError::Corrupt);
    }
    Ok(())
}
pub(super) fn preflight(
    session: &Session<'_>,
    plan: &Json,
    cancel: &Cancel,
) -> Result<(), EngineError> {
    (session.check)()?;
    let changes = changes(plan)?;
    let mut seen = HashSet::new();
    for change in changes {
        validate_change(change, session.ctx)?;
        if !seen.insert((file(change)?, journal_io::id(field(change, "before")?)?)) {
            return Err(StoreError::Corrupt.into());
        }
    }
    for name in TARGETS.into_iter().chain([QUEUE]) {
        let bytes = journal_io::bytes(session.dir, name, cancel)?.unwrap_or_default();
        // RY-B4: parsed from the verified offset of the last read; the latest rows are borrowed.
        let rows = journal_io::parse_rows_of(session.dir, name, &bytes, cancel)?;
        let mut count = rows.len();
        let current = latest(&rows, name)?;
        let mut length = bytes.len();
        for change in changes.iter().filter(|c| file(c).is_ok_and(|f| f == name)) {
            let before = field(change, "before")?;
            let after = field(change, "after")?;
            let row = *current
                .get(&journal_io::id(before)?)
                .ok_or(StoreError::Corrupt)?;
            if row != before && row != after {
                return Err(StoreError::Corrupt.into());
            }
            if row != after {
                count += 1;
                length = length
                    .checked_add(write_json(after).len() + 2)
                    .ok_or(StoreError::Corrupt)?;
            }
        }
        if count > journal_io::MAX_ROWS || length > journal_io::MAX_BYTES {
            return Err(StoreError::Corrupt.into());
        }
    }
    embedding_vectors::verify(session.dir, session.proof, field(plan, "vectors")?, cancel)?;
    embedding_vectors::verify_changes(field(plan, "vectors")?, changes)?;
    let _ = indices(session.dir, changes, cancel)?;
    Ok(())
}
pub(super) fn resume(session: &Session<'_>, cancel: &Cancel) -> Result<usize, EngineError> {
    let Some(plan) = episode_io::read(session.dir, &session.name, session.proof, cancel)? else {
        return Ok(0);
    };
    super::revision_io::guard_pending(session.dir, cancel)?;
    guard_other_pending(session.dir, &session.name, cancel)?;
    let saved_caller = field(&plan, "caller")?;
    // The writer guard reauthorizes the session at each boundary. Only an exact caller
    // match can use that guard for the plan as well; other callers are proven separately.
    let caller = (saved_caller != &session.caller)
        .then(|| super::caller::decode(saved_caller))
        .transpose()?;
    let ctx = match &caller {
        Some(caller) => session
            .journal
            .authorize_caller(caller, session.proof, cancel)?,
        None => session.ctx.clone(),
    };
    let check = || -> Result<(), EngineError> {
        (session.check)()?;
        if let Some(caller) = &caller {
            if session
                .journal
                .authorize_caller(caller, session.proof, cancel)?
                != ctx
            {
                return Err(StoreError::InvalidInput.into());
            }
        }
        Ok(())
    };
    let original = Session {
        dir: session.dir,
        proof: session.proof,
        name: session.name.clone(),
        ctx: &ctx,
        check: &check,
        journal: session.journal,
        now: session.now,
        caller: field(&plan, "caller")?.clone(),
    };
    // Once the rows with vectors are written, what is left only finishes the publication (the
    // queue, the seal, the indexes, the plan). It makes nothing readable that is not, and does
    // not need a host that has gone meanwhile.
    let finishing = || match check() {
        Err(EngineError::Host(HostError::Unavailable | HostError::Failed)) => Ok(()),
        checked => checked,
    };
    let changes = changes(&plan)?;
    let forgotten = session.journal.forgotten_of_plan(&ctx)?;
    for change in changes {
        let name = file(change)?;
        let kind = TARGETS.iter().position(|target| *target == name);
        if kind.is_some_and(|kind| {
            field(change, "before")
                .is_ok_and(|row| embedding_plan::is_forgotten(&forgotten, &ctx, kind, row))
        }) {
            // Its queue entry stays pending; the next drain settles it as deleted.
            embedding_vectors::withdraw(session.dir, field(&plan, "vectors")?, &check)?;
            check()?;
            episode_io::write(session.dir, &session.name, session.proof, Json::Null)?;
            return Ok(0);
        }
    }
    preflight(&original, &plan, cancel)?;
    embedding_vectors::publish(session.dir, field(&plan, "vectors")?, cancel, &check)?;
    let mut appended = 0;
    session.dir.publish_jsonl(|publication| {
        for name in TARGETS.into_iter().chain([QUEUE]) {
            let relevant: Vec<_> = changes
                .iter()
                .filter(|c| file(c).is_ok_and(|f| f == name))
                .collect();
            if relevant.is_empty() {
                continue;
            }
            if let Some(bytes) = journal_io::bytes(session.dir, name, cancel)? {
                let committed = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
                if committed < bytes.len() {
                    check()?;
                    session
                        .dir
                        .truncate_jsonl_tail(name, bytes.len() as u64, committed as u64)?;
                }
            }
            let rows = journal_io::shared_rows(session.dir, name, cancel)?;
            let current = latest(&rows, name)?;
            let mut needs_recovery_sync = false;
            for change in relevant {
                let after = field(change, "after")?;
                if current.get(&journal_io::id(after)?).copied() == Some(after) {
                    needs_recovery_sync = true;
                } else {
                    if name == QUEUE {
                        finishing()?;
                    } else {
                        check()?;
                    }
                    publication.append(name, after, journal_io::MAX_BYTES)?;
                    appended += 1;
                }
            }
            finishing()?;
            // Fresh appends synced the file. A visible row from an interrupted
            // publication still needs a sync before the prepared plan can be acknowledged.
            if needs_recovery_sync {
                publication.confirm_existing(name)?;
            }
        }
        finishing()
    })?;
    let (candidates, records) = indices(session.dir, &[], cancel)?;
    finishing()?;
    // RS1b (R-CAP-3): the seal goes before the derived files it describes.
    super::derived_seal::write(session.dir, cancel)?;
    finishing()?;
    session.dir.assert_unchanged()?;
    atomic_write(
        &session.dir.path().join("candidate-index.jsonl"),
        candidates.as_bytes(),
    )
    .map_err(StoreError::from)?;
    finishing()?;
    session.dir.assert_unchanged()?;
    StateFile::store(&session.dir.path().join("record-index.json"), &records)?;
    finishing()?;
    episode_io::write(session.dir, &session.name, session.proof, Json::Null)?;
    Ok(appended)
}
fn indices(
    dir: &TrustedDirectory,
    changes: &[Json],
    cancel: &Cancel,
) -> Result<(String, Json), EngineError> {
    // RY-B4: both projections advance from the verified offsets of their previous results.
    let mut extra = Vec::new();
    for change in changes {
        if file(change)? == TARGETS[0] {
            extra.push(field(change, "after")?.clone());
        }
    }
    let index = super::candidate_projection::rebuild(dir, &extra, cancel)?;
    let mut records = super::journal_index::project(dir, cancel)?;
    let mut queue = field(&records, "embeddingQueue")?.clone();
    let mut statuses = field(&queue, "statuses")?.clone();
    for change in changes {
        if file(change)? == QUEUE {
            let after = field(change, "after")?;
            let Json::Object(fields) = &mut statuses else {
                return Err(StoreError::Corrupt.into());
            };
            let id = journal_io::id(after)?;
            let status = field(after, "status")?.clone();
            if let Some((_, old)) = fields.iter_mut().find(|(k, _)| k == &id) {
                *old = status;
            } else {
                fields.push((id, status));
            }
        }
    }
    set(&mut queue, "statuses", statuses)?;
    set(&mut records, "embeddingQueue", queue)?;
    if write_json(&records).len() + 1 > journal_io::MAX_BYTES {
        return Err(StoreError::Corrupt.into());
    }
    Ok((index, records))
}

/// All callers share one physical vector file. An unfinished foreign binding must settle
/// before another append changes its frozen prefix; its metadata never grants this caller access.
pub(super) fn guard_other_pending(
    dir: &TrustedDirectory,
    own: &str,
    cancel: &Cancel,
) -> Result<(), EngineError> {
    dir.assert_unchanged()?;
    for (index, entry) in std::fs::read_dir(dir.path())
        .map_err(StoreError::from)?
        .enumerate()
    {
        cancel.check()?;
        if index >= journal_io::MAX_ROWS {
            return Err(StoreError::Unavailable.into());
        }
        let entry = entry.map_err(StoreError::from)?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| StoreError::UntrustedPath)?;
        if name == own || !name.starts_with("native-embedding-pending-") || !name.ends_with(".json")
        {
            continue;
        }
        let value = embedding_vectors::load(dir, &name, cancel)?;
        if field(&value, "plan")? != &Json::Null {
            return Err(StoreError::Busy.into());
        }
    }
    dir.assert_unchanged()?;
    Ok(())
}
