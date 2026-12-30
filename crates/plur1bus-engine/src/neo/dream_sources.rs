//! S2b source binding for a deferred Light Dream.
//!
//! Every message belongs to one light dream. The record of that dream names it and is written in
//! one line with the dream: a message without a record has no dream yet, and one with a record is
//! never told again. So it does not matter whether the journal was cut since, its row was written
//! anew, the person talks elsewhere now or the process has ended in between.
use super::{
    acl,
    capture_journal::CaptureJournal,
    derived_fields::text,
    journal_io,
    merged::RecordKind,
    merged_order::{date, field, string},
    sources::{list, Raw, Sources},
};
use crate::{
    context::RequestContext,
    contract::{Cancel, EngineError, JobName, StoreError},
    jobs::authority::JobAuthority,
    store::directory::TrustedDirectory,
    text::{
        js::JsString,
        json::{parse_json, write_json, TolerantJsonValue as Json},
    },
};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

const DREAMS: &str = "dream-diary.jsonl";
const PATTERNS: &str = "pattern-analysis.jsonl";
/// The messages of one dream.
const MAX_TURNS: usize = 20;
/// So long a message waits for its dream, while the engine is off or the model does not answer.
const MAX_AGE_MS: f64 = 7. * 86_400_000.;

/// Messages of one conversation that have no dream yet.
pub(crate) struct LightSource {
    pub(crate) key: String,
    pub(crate) turns: Vec<(&'static str, JsString)>,
    /// The IDs of `turns`, for the record of the dream.
    pub(crate) turn_ids: Vec<String>,
    /// When the first of them was said.
    pub(crate) from_ms: i64,
}

/// What there is to do for the light dreams of a person.
#[derive(Default)]
pub(crate) struct LightWork {
    /// The records of dreams that a run wrote and did not finish.
    pub(crate) written: Vec<serde_json::Value>,
    /// Such records that tell of a message that was forgotten since. The dream is lost, and its
    /// other messages are open again.
    pub(crate) lost: Vec<serde_json::Value>,
    /// The messages without a dream, the oldest first.
    pub(crate) open: Vec<LightSource>,
    /// Messages have had their dream.
    pub(crate) told: bool,
    /// Messages were given up.
    pub(crate) given_up: bool,
}

/// `settled` knows the dreams that are finished and the messages that were given up, by their key.
pub(crate) fn light(
    journal: &CaptureJournal,
    authority: &JobAuthority,
    now: i64,
    cancel: &Cancel,
    check: &dyn Fn() -> Result<(), EngineError>,
    settled: &dyn Fn(&str) -> Result<bool, EngineError>,
) -> Result<LightWork, EngineError> {
    if authority.job() != JobName::LightDream {
        return Err(crate::jobs::authority::unbound());
    }
    let (principal, agent) = authority.caller();
    let ctx = authority.request();
    journal.with_sources(principal, agent, ctx, cancel, check, |sources, _| {
        let since = now as f64 - MAX_AGE_MS;
        let dir = sources.raw(Raw::Publication);
        let (mut work, mut told) = (LightWork::default(), HashSet::new());
        for row in journal_io::rows(dir, DREAMS, cancel)? {
            if field(&row, "type") != Some(&text("light_dream")) || !private(&row, ctx) {
                continue;
            }
            let key = journal_io::id(&row)?.to_utf8_lossy();
            let recent = field(&row, "atMs").is_some_and(|at| date(at) >= since);
            if recent && key.starts_with("light-") && !settled(&key)? {
                let record = decode(&row)?;
                if !stands(sources, &record)? {
                    work.lost.push(record);
                    continue;
                }
                work.written.push(record);
            }
            told.extend(list(&row, "sourceTurnIds").iter().map(string));
        }
        if !work.written.is_empty() {
            dir.sync_file_durable(DREAMS)?;
        }
        let rows = journal_io::latest(sources.rows(RecordKind::Turns)?)?;
        let mut turns = Vec::new();
        for turn in rows.iter().filter_map(Turn::of) {
            cancel.check()?;
            if turn.at < since || turn.at > now as f64 {
                continue;
            }
            if told.contains(turn.id) {
                work.told = true;
            } else {
                turns.push(turn);
            }
        }
        turns.sort_by(|a, b| a.at.total_cmp(&b.at));
        let mut talks: Vec<Vec<Turn<'_>>> = Vec::new();
        let mut places = HashMap::new();
        for turn in turns {
            let place = *places.entry(turn.talk).or_insert(talks.len());
            match talks.get_mut(place) {
                Some(talk) => talk.push(turn),
                None => talks.push(vec![turn]),
            }
        }
        for part in talks.iter().flat_map(|talk| talk.chunks(MAX_TURNS)) {
            // What only the agent said is no conversation.
            if !part.iter().any(|turn| turn.role == "user") {
                continue;
            }
            let source = LightSource::of(part, ctx);
            if settled(&source.key)? {
                work.given_up = true;
            } else {
                work.open.push(source);
            }
        }
        work.open.sort_by_key(|source| source.from_ms);
        Ok(work)
    })
}

/// A message that may be told.
struct Turn<'a> {
    at: f64,
    id: &'a JsString,
    /// The session, and the chat as the host proved it.
    talk: (&'a JsString, Option<&'a JsString>),
    role: &'static str,
    content: &'a JsString,
}
impl<'a> Turn<'a> {
    fn of(row: &'a Json) -> Option<Self> {
        let nested = |outer, inner| field(row, outer).and_then(|value| field(value, inner));
        if nested("quality", "promptInjectionSuspected") == Some(&Json::Bool(true))
            || nested("visibility", "recallable") == Some(&Json::Bool(false))
        {
            return None;
        }
        let filled = |value: Option<&'a Json>| match value {
            Some(Json::String(value)) if !value.is_empty() => Some(value),
            _ => None,
        };
        let at = date(field(row, "createdAt")?);
        let role = match field(row, "role")? {
            role if role == &text("user") => "user",
            role if role == &text("assistant") => "assistant",
            _ => return None,
        };
        at.is_finite().then_some(Self {
            at,
            id: filled(field(row, "id"))?,
            talk: (
                filled(field(row, "sessionId"))?,
                filled(nested("captureContext", "chatKey")),
            ),
            role,
            content: filled(field(row, "content"))?,
        })
    }
}

impl LightSource {
    fn of(turns: &[Turn<'_>], ctx: &RequestContext) -> Self {
        let turn_ids: Vec<_> = turns.iter().map(|turn| turn.id.to_utf8_lossy()).collect();
        // Only the IDs: a row that is written anew holds the same message.
        let mut digest = Sha256::new();
        let binding = [
            ctx.agent_id.as_str(),
            &ctx.owner_user_id,
            &ctx.workspace_key,
        ];
        for part in binding
            .into_iter()
            .chain(turn_ids.iter().map(String::as_str))
        {
            digest.update((part.len() as u64).to_le_bytes());
            digest.update(part.as_bytes());
        }
        Self {
            key: format!("light-{:x}", digest.finalize()),
            turns: turns
                .iter()
                .map(|turn| (turn.role, turn.content.utf16_slice(0, 300)))
                .collect(),
            turn_ids,
            from_ms: turns.first().map_or(0, |turn| turn.at as i64),
        }
    }
}

/// Publish a light dream while the journal is held, so that no deletion comes in between; a new
/// one is written into it first. If a message in it is forgotten nothing is told.
pub(crate) fn with_light<T>(
    journal: &CaptureJournal,
    authority: &JobAuthority,
    record: &serde_json::Value,
    new: bool,
    cancel: &Cancel,
    check: &dyn Fn() -> Result<(), EngineError>,
    publish: impl FnOnce() -> Result<T, EngineError>,
) -> Result<T, EngineError> {
    if authority.job() != JobName::LightDream {
        return Err(crate::jobs::authority::unbound());
    }
    let (principal, agent) = authority.caller();
    let ctx = authority.request();
    journal.with_sources(principal, agent, ctx, cancel, check, |sources, check| {
        if !stands(sources, record)? {
            return Err(StoreError::Unavailable.into());
        }
        if new {
            let row = parse_json(&record.to_string()).map_err(|_| StoreError::Corrupt)?;
            if !private(&row, ctx) {
                return Err(StoreError::InvalidInput.into());
            }
            let dir = sources.raw(Raw::Publication);
            let bytes = journal_io::bytes(dir, DREAMS, cancel)?.unwrap_or_default();
            for other in journal_io::parse_rows(&bytes, cancel)? {
                if field(&other, "id") == field(&row, "id") {
                    return Err(StoreError::Corrupt.into());
                }
            }
            let committed = bytes
                .iter()
                .rposition(|byte| *byte == b'\n')
                .map_or(0, |index| index + 1);
            check()?;
            if committed < bytes.len() {
                dir.truncate_jsonl_tail(DREAMS, bytes.len() as u64, committed as u64)?;
            }
            dir.append_jsonl_durable(DREAMS, &row, 32 * 1024)?;
        }
        check()?;
        publish()
    })
}

/// Whether every message that a light dream names may still be told to its person.
pub(crate) fn light_stands(
    journal: &CaptureJournal,
    authority: &JobAuthority,
    record: &serde_json::Value,
    cancel: &Cancel,
    check: &dyn Fn() -> Result<(), EngineError>,
) -> Result<bool, EngineError> {
    let (principal, agent) = authority.caller();
    let ctx = authority.request();
    journal.with_sources(principal, agent, ctx, cancel, check, |sources, _| {
        stands(sources, record)
    })
}

fn stands(sources: &Sources<'_>, record: &serde_json::Value) -> Result<bool, EngineError> {
    let named = record["sourceTurnIds"].as_array().into_iter().flatten();
    let mut named: HashSet<_> = named
        .filter_map(|id| id.as_str().map(JsString::from))
        .collect();
    for row in journal_io::latest(sources.rows(RecordKind::Turns)?)? {
        if named.remove(&journal_io::id(&row)?) && Turn::of(&row).is_none() {
            return Ok(false);
        }
    }
    // The others are forgotten, or the journal was cut since.
    Ok(named.is_empty() || !sources.forgot(&named)?)
}

pub(crate) fn with_rem_store<T>(
    journal: &CaptureJournal,
    authority: &JobAuthority,
    cancel: &Cancel,
    check: &dyn Fn() -> Result<(), EngineError>,
    action: impl FnOnce(&RemStore<'_>) -> Result<T, EngineError>,
) -> Result<T, EngineError> {
    if authority.job() != JobName::RemDream {
        return Err(crate::jobs::authority::unbound());
    }
    let (principal, agent) = authority.caller();
    let ctx = authority.request();
    journal.with_sources(principal, agent, ctx, cancel, check, |sources, check| {
        action(&RemStore {
            dir: sources.raw(Raw::Publication),
            ctx,
            cancel,
            check,
        })
    })
}

pub(crate) struct RemStore<'a> {
    dir: &'a TrustedDirectory,
    ctx: &'a RequestContext,
    cancel: &'a Cancel,
    check: &'a dyn Fn() -> Result<(), EngineError>,
}

impl RemStore<'_> {
    pub(crate) fn result(&self, key: &str) -> Result<Option<serde_json::Value>, EngineError> {
        let mut result = None;
        for row in journal_io::rows(self.dir, DREAMS, self.cancel)? {
            if field(&row, "id") == Some(&text(key)) {
                if !private(&row, self.ctx) || result.is_some() {
                    return Err(StoreError::Corrupt.into());
                }
                self.dir.sync_file_durable(DREAMS)?;
                result = Some(decode(&row)?);
            }
        }
        Ok(result)
    }

    /// The latest week that a REM dream of this person tells of.
    pub(crate) fn last_week(&self) -> Result<Option<String>, EngineError> {
        let mut last = None;
        for row in journal_io::rows(self.dir, DREAMS, self.cancel)? {
            let own = journal_io::id(&row)?.to_utf8_lossy().starts_with("rem-");
            if let (true, Some(Json::String(week))) = (own, field(&row, "weekOf")) {
                if private(&row, self.ctx) {
                    last = last.max(Some(week.to_utf8_lossy()));
                }
            }
        }
        Ok(last)
    }

    pub(crate) fn patterns(&self) -> Result<Vec<serde_json::Value>, EngineError> {
        let rows = journal_io::rows(self.dir, PATTERNS, self.cancel)?;
        rows.iter()
            .rev()
            .filter(|row| private(row, self.ctx))
            .take(500)
            .map(decode)
            .collect::<Result<Vec<_>, _>>()
            .map(|mut values| {
                values.reverse();
                values
            })
    }

    pub(crate) fn publish_dream(&self, value: &serde_json::Value) -> Result<(), EngineError> {
        self.append(DREAMS, std::slice::from_ref(value))
    }

    pub(crate) fn publish_patterns(&self, rows: &[serde_json::Value]) -> Result<(), EngineError> {
        self.append(PATTERNS, rows)
    }

    fn append(&self, file: &str, values: &[serde_json::Value]) -> Result<(), EngineError> {
        if values.is_empty() {
            return Ok(());
        }
        let bytes = journal_io::bytes(self.dir, file, self.cancel)?.unwrap_or_default();
        let previous = journal_io::parse_rows(&bytes, self.cancel)?;
        let committed = bytes
            .iter()
            .rposition(|byte| *byte == b'\n')
            .map_or(0, |index| index + 1);
        if committed < bytes.len() {
            (self.check)()?;
            self.dir
                .truncate_jsonl_tail(file, bytes.len() as u64, committed as u64)?;
        }
        let mut seen = HashMap::new();
        for row in &previous {
            self.cancel.check()?;
            if let (Some(Json::String(id)), Some(Json::String(run))) =
                (field(row, "id"), field(row, "publicationRun"))
            {
                if seen.insert((id.clone(), run.clone()), row).is_some() {
                    return Err(StoreError::Corrupt.into());
                }
            }
        }
        for value in values {
            let row = parse_json(&value.to_string()).map_err(|_| StoreError::Corrupt)?;
            let id = journal_io::id(&row)?;
            let Some(Json::String(run)) = field(&row, "publicationRun") else {
                return Err(StoreError::Corrupt.into());
            };
            if !private(&row, self.ctx) {
                return Err(StoreError::InvalidInput.into());
            }
            (self.check)()?;
            if let Some(old) = seen.get(&(id, run.clone())) {
                if decode(old)? != *value {
                    return Err(StoreError::Corrupt.into());
                }
                self.dir.sync_file_durable(file)?;
                continue;
            }
            self.dir.append_jsonl_durable(file, &row, 512 * 1024)?;
        }
        (self.check)()
    }
}

fn decode(row: &Json) -> Result<serde_json::Value, EngineError> {
    serde_json::from_str(&write_json(row)).map_err(|_| StoreError::Corrupt.into())
}

pub(super) fn private(row: &Json, ctx: &RequestContext) -> bool {
    journal_io::owned(row, ctx)
        && field(row, "scope") == Some(&text("agent_private"))
        && acl::bindings(row, ctx).is_ok_and(|binding| binding.scope == "agent_private")
}
