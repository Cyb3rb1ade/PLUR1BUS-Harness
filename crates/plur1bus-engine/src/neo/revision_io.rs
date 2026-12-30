//! Bounded C4 publication: exact pre-append fingerprints, durable appends and index refresh.
use super::{
    derived_fields::{field, object, text, validate_object},
    journal_io,
    merged::{optional, Layout},
    ownership::Ownership,
    revision_plan,
};
use crate::{
    context::RequestContext,
    contract::{Cancel, EngineError, StoreError},
    store::{atomic_write::atomic_write, directory::TrustedDirectory, state_file::StateFile},
    text::{
        js::JsString,
        json::{parse_json, write_json, TolerantJsonValue as Json},
    },
};
use sha2::{Digest, Sha256};
pub(super) const STATE: &str = "native-revision-state.json";
pub(super) const MAX_RECORD: usize = 1024 * 1024;
pub(super) const TARGETS: [&str; 2] = ["behavior-cards.jsonl", "memory-candidates.jsonl"];
const AUDIT: &str = "destructive-ops.jsonl";
const QUEUE: &str = "embedding-queue.jsonl";
/// Beside the journals: the decisions that were given up. Their audit lies in the workspace of
/// the caller, which cannot always be reached.
const WITHDRAWN: &str = "withdrawn-revisions.jsonl";
fn hash(bytes: &[u8]) -> Json {
    text(&format!("{:x}", Sha256::digest(bytes)))
}

pub(super) fn strict(
    dir: &TrustedDirectory,
    name: &str,
    cancel: &Cancel,
) -> Result<Vec<Json>, EngineError> {
    if journal_io::bytes(dir, name, cancel)?.is_some_and(|b| !b.is_empty() && !b.ends_with(b"\n")) {
        return Err(StoreError::Corrupt.into());
    }
    journal_io::rows(dir, name, cancel)
}
pub(super) fn current(
    dir: &TrustedDirectory,
    proof: &Ownership,
    ctx: &RequestContext,
    id: &JsString,
    cancel: &Cancel,
) -> Result<(String, Json), EngineError> {
    let root = TrustedDirectory::open(std::path::Path::new(proof.neo_root()))?;
    let parent = root.open_child("workspaces")?;
    let legacy = Layout::for_key(&ctx.workspace_key)
        .legacy
        .map(|name| optional(parent.open_child(&name)))
        .transpose()?
        .flatten();
    for (index, file) in TARGETS.into_iter().enumerate() {
        let mut rows = if let Some(legacy) = &legacy {
            strict(legacy, file, cancel)?
        } else {
            vec![]
        };
        // Only complete source rows may participate in recovery. The one exact planned partial
        // tail is verified separately before any mutation; it is never treated as a revision.
        rows.extend(journal_io::rows(dir, file, cancel)?);
        let latest = journal_io::latest(rows)?;
        if let Some(row) = latest
            .into_iter()
            .find(|row| journal_io::id(row).ok().as_ref() == Some(id))
        {
            if let Some(legacy) = &legacy {
                legacy.assert_unchanged()?;
            }
            root.assert_unchanged()?;
            parent.assert_unchanged()?;
            return Ok((
                if index == 0 { "behavior" } else { "candidates" }.into(),
                row,
            ));
        }
    }
    Err(StoreError::InvalidInput.into())
}
pub(super) fn state(dir: &TrustedDirectory, cancel: &Cancel) -> Result<Option<Json>, EngineError> {
    Ok(state_with_size(dir, cancel)?.map(|(value, _)| value))
}
pub(super) fn state_with_size(
    dir: &TrustedDirectory,
    cancel: &Cancel,
) -> Result<Option<(Json, usize)>, EngineError> {
    let Some(file) = optional(dir.open_file(STATE))? else {
        return Ok(None);
    };
    super::vectors::ordinary(&file)?;
    if file.metadata().map_err(StoreError::from)?.len() > (8 * MAX_RECORD) as u64 {
        return Err(StoreError::Corrupt.into());
    }
    let Some(bytes) = journal_io::bytes(dir, STATE, cancel)? else {
        return Ok(None);
    };
    if bytes.len() > 8 * MAX_RECORD {
        return Err(StoreError::Corrupt.into());
    }
    let value = parse_json(std::str::from_utf8(&bytes).map_err(|_| StoreError::Corrupt)?)
        .map_err(|_| StoreError::Corrupt)?;
    validate_object(&value)?;
    Ok(Some((value, bytes.len())))
}
/// The prepared revision that is not finished, if there is one.
pub(super) fn unfinished(
    dir: &TrustedDirectory,
    cancel: &Cancel,
) -> Result<Option<Json>, EngineError> {
    match state(dir, cancel)? {
        Some(value) if !super::derived_fields::bool_field(&value, "complete")? => Ok(Some(value)),
        _ => Ok(None),
    }
}
/// Follow-up work must not observe a prepared but unaudited human revision as ready.
pub(super) fn guard_pending(dir: &TrustedDirectory, cancel: &Cancel) -> Result<(), EngineError> {
    crate::ops::durable_merge_state::guard_pending(dir, cancel)?;
    crate::ops::normal_insert_state::guard_pending(dir, cancel)?;
    crate::ops::normal_duplicate_state::guard_pending(dir, cancel)?;
    crate::ops::interference_state::guard_pending(dir, cancel)?;
    crate::ops::conflict_application_state::guard_pending(dir, cancel)?;
    if unfinished(dir, cancel)?.is_some() {
        return Err(StoreError::Busy.into());
    }
    Ok(())
}
pub(super) fn save(dir: &TrustedDirectory, value: &Json) -> Result<(), EngineError> {
    if write_json(value).len() + 1 > 8 * MAX_RECORD {
        return Err(StoreError::InvalidInput.into());
    }
    dir.assert_unchanged()?;
    StateFile::store(&dir.path().join(STATE), value)?;
    dir.assert_unchanged()?;
    Ok(())
}
pub(super) fn append_plan(
    dir: &TrustedDirectory,
    file: &str,
    row: Json,
    cancel: &Cancel,
) -> Result<Json, EngineError> {
    let rows = planned(dir, file, cancel)?;
    let bytes = journal_io::bytes(dir, file, cancel)?.unwrap_or_default();
    let added = if row == Json::Null {
        0
    } else {
        closing(&bytes).len() + write_json(&row).len() + 1
    };
    if added + 1 > MAX_RECORD
        || bytes.len() + added > journal_io::MAX_BYTES
        || rows + usize::from(added > 0) > journal_io::MAX_ROWS
    {
        return Err(StoreError::InvalidInput.into());
    }
    Ok(object(vec![
        ("file", text(file)),
        ("length", Json::Number(bytes.len().to_string())),
        ("prefix", hash(&bytes)),
        ("row", row),
    ]))
}
fn appends(state: &Json) -> Result<&[Json], StoreError> {
    let Json::Array(appends) = field(state, "appends")? else {
        return Err(StoreError::Corrupt);
    };
    if appends.len() != 3 {
        return Err(StoreError::Corrupt);
    }
    Ok(appends)
}
fn destination<'a>(
    dir: &'a TrustedDirectory,
    audit: &'a TrustedDirectory,
    state: &Json,
    index: usize,
) -> Result<(&'a TrustedDirectory, &'static str), StoreError> {
    match index {
        0 => Ok((dir, revision_plan::target(state)?)),
        1 => Ok((audit, AUDIT)),
        2 => Ok((dir, QUEUE)),
        _ => Err(StoreError::Corrupt),
    }
}
struct Progress {
    length: usize,
    prefix: usize,
    complete: bool,
}
fn inspect(
    dir: &TrustedDirectory,
    file: &str,
    append: &Json,
    cancel: &Cancel,
) -> Result<Progress, EngineError> {
    validate_object(append)?;
    if field(append, "file")? != &text(file) {
        return Err(StoreError::Corrupt.into());
    }
    let Json::Number(length) = field(append, "length")? else {
        return Err(StoreError::Corrupt.into());
    };
    let prefix: usize = length.parse().map_err(|_| StoreError::Corrupt)?;
    let bytes = journal_io::bytes(dir, file, cancel)?.unwrap_or_default();
    if prefix > bytes.len() || hash(&bytes[..prefix]) != *field(append, "prefix")? {
        return Err(StoreError::Corrupt.into());
    }
    let (closing, row) = (closing(&bytes[..prefix]), field(append, "row")?);
    if row == &Json::Null {
        let _ = strict(dir, file, cancel)?;
        return Ok(Progress {
            length: prefix,
            prefix,
            complete: true,
        });
    }
    validate_object(row)?;
    let line = format!("{closing}{}\n", write_json(row));
    if line.len() + 1 > MAX_RECORD || prefix + line.len() > journal_io::MAX_BYTES {
        return Err(StoreError::Corrupt.into());
    }
    let suffix = &bytes[prefix..];
    let complete = suffix.starts_with(line.as_bytes());
    if !complete && !line.as_bytes().starts_with(suffix) {
        return Err(StoreError::Corrupt.into());
    }
    if complete {
        let _ = planned(dir, file, cancel)?;
    }
    Ok(Progress {
        length: bytes.len(),
        // What closed the line before is no part of the entry that may have to go again.
        prefix: bytes.len().min(prefix + closing.len()),
        complete,
    })
}
pub(super) fn preflight(
    dir: &TrustedDirectory,
    audit: &TrustedDirectory,
    state: &Json,
    cancel: &Cancel,
) -> Result<(), EngineError> {
    for (i, append) in appends(state)?.iter().enumerate() {
        let (directory, file) = destination(dir, audit, state, i)?;
        let _ = inspect(directory, file, append, cancel)?;
    }
    // Validate index destinations and all input journals before publication, without mutating.
    let extra = (revision_plan::target(state)? == TARGETS[1])
        .then(|| field(&appends(state)?[0], "row"))
        .transpose()?;
    let _ = candidate_projection(dir, extra, cancel)?;
    let _ = super::journal_index::project(dir, cancel)?;
    Ok(())
}
pub(super) fn publish(
    dir: &TrustedDirectory,
    audit: &TrustedDirectory,
    state: &Json,
    index: usize,
    cancel: &Cancel,
    check: &dyn Fn() -> Result<(), EngineError>,
) -> Result<(), EngineError> {
    let append = &appends(state)?[index];
    let (directory, file) = destination(dir, audit, state, index)?;
    let progress = inspect(directory, file, append, cancel)?;
    if field(append, "row")? == &Json::Null {
        return Ok(());
    }
    if !progress.complete {
        check()?;
        if progress.length != progress.prefix {
            directory.truncate_jsonl_tail(file, progress.length as u64, progress.prefix as u64)?;
        }
        check()?;
        directory.append_jsonl_durable(file, field(append, "row")?, MAX_RECORD)?;
    }
    check()?;
    directory.sync_file_durable(file)?;
    Ok(())
}
fn candidate_projection(
    dir: &TrustedDirectory,
    extra: Option<&Json>,
    cancel: &Cancel,
) -> Result<String, EngineError> {
    let mut candidates = strict(dir, "candidate-index.jsonl", cancel)?;
    candidates.extend(if extra.is_some() {
        // Preflight already proved that any partial tail is this exact prepared append.
        journal_io::rows(dir, TARGETS[1], cancel)?
    } else {
        strict(dir, TARGETS[1], cancel)?
    });
    candidates.extend(extra.cloned());
    let candidates = journal_io::latest(candidates)?;
    if candidates.len() > journal_io::MAX_ROWS {
        return Err(StoreError::Unavailable.into());
    }
    let mut output = String::new();
    for row in candidates {
        if let Some(row) = super::candidate_index::project(&row)? {
            output.push_str(&write_json(&row));
            output.push('\n');
            if output.len() > journal_io::MAX_BYTES {
                return Err(StoreError::Corrupt.into());
            }
        }
    }
    Ok(output)
}
pub(super) fn indices(
    dir: &TrustedDirectory,
    cancel: &Cancel,
    check: &dyn Fn() -> Result<(), EngineError>,
) -> Result<(), EngineError> {
    let output = candidate_projection(dir, None, cancel)?;
    let records = super::journal_index::project(dir, cancel)?;
    if write_json(&records).len() + 1 > journal_io::MAX_BYTES {
        return Err(StoreError::Corrupt.into());
    }
    check()?;
    atomic_write(&dir.path().join("candidate-index.jsonl"), output.as_bytes())
        .map_err(StoreError::from)?;
    check()?;
    StateFile::store(&dir.path().join("record-index.json"), &records)?;
    dir.assert_unchanged()?;
    Ok(())
}

/// Give up a prepared revision. Whatever it already wrote stays, and the audit says what is
/// true: a decision that was entered and never carried out gets a second entry that withdraws
/// it, one that was carried out keeps its entry or gets it now. A note beside the journals says
/// it, too: without `audit`, which lies in the workspace of the caller, nothing else does. Can
/// be done again.
pub(super) fn withdraw(
    dir: &TrustedDirectory,
    audit: Option<&TrustedDirectory>,
    state: &Json,
    now: &str,
    cancel: &Cancel,
) -> Result<(), EngineError> {
    let plan = || -> Result<_, StoreError> {
        let appends = appends(state)?;
        let target = revision_plan::target(state)?;
        Ok((
            target,
            field(&appends[0], "row")?,
            field(&appends[1], "row")?,
        ))
    };
    let operation = field(state, "operation").unwrap_or(&Json::Null);
    let withdrawn = |entry: &Json| -> Result<Json, StoreError> {
        let mut entry = entry.clone();
        super::derived_fields::set(&mut entry, "timestamp", text(now))?;
        super::derived_fields::set(&mut entry, "outcome", text("withdrawn"))?;
        Ok(entry)
    };
    let missing = |rows: &[Json]| {
        let is = |row: &Json, key: &str, value: &Json| field(row, key) == Ok(value);
        !rows
            .iter()
            .any(|row| is(row, "operationId", operation) && is(row, "outcome", &text("withdrawn")))
    };
    let (revised, entry) = match plan() {
        Ok((target, revision, entry)) => (
            whole_rows(dir, target, cancel)?.contains(revision),
            Some(entry),
        ),
        // Nothing is ever written from a plan that is none.
        Err(_) => (false, None),
    };
    if let (Some(audit), Some(entry)) = (audit, entry) {
        let rows = audit_rows(audit, cancel)?;
        let entered = rows.contains(entry);
        if revised && !entered {
            audit.append_jsonl_durable(AUDIT, entry, MAX_RECORD)?;
        } else if !revised && entered && missing(&rows) {
            audit.append_jsonl_durable(AUDIT, &withdrawn(entry)?, MAX_RECORD)?;
        }
    }
    if !revised && missing(&whole_rows(dir, WITHDRAWN, cancel)?) {
        let note = withdrawn(&object(vec![("operationId", operation.clone())]))?;
        dir.append_jsonl_durable(WITHDRAWN, &note, MAX_RECORD)?;
    }
    dir.remove_file(STATE)?;
    Ok(())
}
/// The notes about decisions that were given up. Only looks.
pub(super) fn withdrawn(dir: &TrustedDirectory, cancel: &Cancel) -> Result<Vec<Json>, EngineError> {
    journal_io::rows(dir, WITHDRAWN, cancel)
}
/// The entries of the deletion log. It lies in the workspace, where each writer closes a line that
/// another one left unfinished and goes on. So what cannot be read there is no entry, and it stops
/// nobody; nothing of it is taken away.
fn audit_rows(dir: &TrustedDirectory, cancel: &Cancel) -> Result<Vec<Json>, EngineError> {
    let bytes = journal_io::bytes(dir, AUDIT, cancel)?.unwrap_or_default();
    let mut rows = Vec::new();
    for line in bytes.split(|byte| *byte == b'\n') {
        cancel.check()?;
        let row = std::str::from_utf8(line).ok().map(parse_json);
        let row = row.and_then(Result::ok);
        rows.extend(row.filter(|row| validate_object(row).is_ok()));
    }
    Ok(rows)
}
/// How many entries a file of the plan holds.
fn planned(dir: &TrustedDirectory, file: &str, cancel: &Cancel) -> Result<usize, EngineError> {
    Ok(if file == AUDIT {
        audit_rows(dir, cancel)?.len()
    } else {
        strict(dir, file, cancel)?.len()
    })
}
/// What [`TrustedDirectory::append_jsonl_durable`] puts before a line behind these bytes.
fn closing(bytes: &[u8]) -> &'static str {
    if bytes.is_empty() || bytes.ends_with(b"\n") {
        ""
    } else {
        "\n"
    }
}
/// The complete rows of a journal. A torn last line, which its writer never finished, goes.
pub(super) fn whole_rows(
    dir: &TrustedDirectory,
    file: &str,
    cancel: &Cancel,
) -> Result<Vec<Json>, EngineError> {
    let bytes = journal_io::bytes(dir, file, cancel)?.unwrap_or_default();
    let whole = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
    if whole < bytes.len() {
        dir.truncate_jsonl_tail(file, bytes.len() as u64, whole as u64)?;
    }
    journal_io::parse_rows(&bytes[..whole], cancel)
}
