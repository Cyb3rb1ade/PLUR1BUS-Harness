//! Build checkpoint-coupled episode plans from actual durable source rows.
use super::{
    capture_plan,
    derived_fields::{object, set, text, validate_object},
    episode_state, journal_io,
    merged::RecordKind,
    merged_order::field,
    postprocessing,
    sources::Forgotten,
    turn_batch::{self, BatchOptions},
    turns::TurnBuilder,
    watermark,
};
use crate::{
    context::RequestContext,
    contract::{Cancel, EngineError, StoreError, TurnRecord},
    store::directory::TrustedDirectory,
    text::{
        js::JsString,
        json::{write_json, TolerantJsonValue as Json},
    },
};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

#[path = "episode_plan_narrative.rs"]
mod narrative;

pub(super) fn array<'a>(value: &'a Json, name: &str) -> Result<&'a [Json], StoreError> {
    match field(value, name) {
        Some(Json::Array(v)) => Ok(v),
        _ => Err(StoreError::Corrupt),
    }
}
pub(super) fn strings(value: &[Json]) -> Result<Vec<JsString>, StoreError> {
    value
        .iter()
        .map(|v| match v {
            Json::String(s) if !s.is_empty() => Ok(s.clone()),
            _ => Err(StoreError::Corrupt),
        })
        .collect()
}
/// The IDs of these rows.
fn ids_of(rows: &[Json]) -> Result<Vec<JsString>, StoreError> {
    rows.iter().map(journal_io::id).collect()
}
pub(super) fn fingerprint(value: &Json) -> Json {
    text(&format!(
        "{:x}",
        Sha256::digest(write_json(value).as_bytes())
    ))
}
pub(super) fn sources(
    dir: &TrustedDirectory,
    cancel: &Cancel,
) -> Result<HashMap<JsString, Json>, EngineError> {
    journal_io::latest(journal_io::rows(dir, "turn-journal.jsonl", cancel)?)?
        .into_iter()
        .map(|row| Ok((journal_io::id(&row)?, row)))
        .collect()
}
fn source<'a>(
    rows: &'a HashMap<JsString, Json>,
    id: &JsString,
    ctx: &RequestContext,
) -> Result<&'a Json, StoreError> {
    let row = rows.get(id).ok_or(StoreError::Corrupt)?;
    if !journal_io::owned(row, ctx)
        || field(row, "scope") != Some(&text("agent_private"))
        || ["tombstoned", "pruned", "deleted"]
            .iter()
            .any(|s| field(row, "status") == Some(&text(s)))
        || field(row, "deleted") == Some(&Json::Bool(true))
    {
        return Err(StoreError::InvalidInput);
    }
    Ok(row)
}
pub(super) fn verify_sources(
    plan: &Json,
    dir: &TrustedDirectory,
    ctx: &RequestContext,
    cancel: &Cancel,
) -> Result<(), EngineError> {
    let rows = sources(dir, cancel)?;
    for expected in array(plan, "sources")? {
        validate_object(expected)?;
        let id = journal_io::id(expected)?;
        if field(expected, "digest") != Some(&fingerprint(source(&rows, &id, ctx)?)) {
            return Err(StoreError::InvalidInput.into());
        }
    }
    Ok(())
}
/// Whether a prepared plan tells of a message that was forgotten since.
pub(super) fn tells_forgotten(
    plan: &Json,
    dir: &TrustedDirectory,
    forgotten: &Forgotten,
    cancel: &Cancel,
) -> Result<bool, EngineError> {
    let rows = sources(dir, cancel)?;
    for source in array(plan, "sources")? {
        if is_forgotten(forgotten, rows.get(&journal_io::id(source)?)) {
            return Ok(true);
        }
    }
    Ok(false)
}
fn entry(state: &Json, key: &JsString) -> Result<Json, StoreError> {
    let Some(map) = field(state, "episodeSessions") else {
        return Ok(object(vec![]));
    };
    validate_object(map)?;
    let Json::Object(entries) = map else {
        return Err(StoreError::Corrupt);
    };
    let value = entries
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.clone())
        .unwrap_or_else(|| object(vec![]));
    validate_object(&value)?;
    Ok(value)
}
/// The messages to tell.
pub(super) enum Messages<'a> {
    /// Those that this turn brought.
    Turn(&'a TurnRecord, Option<&'a [turn_batch::MessageMetadata]>),
    /// Those of a plan that waited, which also says how far its session is with them.
    Plan(&'a Json),
}
pub(super) struct Build<'a> {
    pub messages: Messages<'a>,
    pub ctx: &'a RequestContext,
    pub dir: &'a TrustedDirectory,
    pub session: &'a JsString,
    pub now: &'a JsString,
    pub mood: &'a Json,
    pub names: &'a dyn Fn() -> Result<super::participant_names::ParticipantNames, EngineError>,
    pub narrative: Option<&'a dyn crate::contract::LlmPort>,
    pub check: &'a dyn Fn() -> Result<(), EngineError>,
    /// The deletions on record, as they are when it is called.
    pub forgotten: &'a dyn Fn() -> Result<Forgotten, EngineError>,
}
/// Whether the turn that an episode names holds a forgotten message.
pub(super) fn is_forgotten(forgotten: &Forgotten, turn: Option<&Json>) -> bool {
    turn.is_some_and(|turn| forgotten.hides(RecordKind::Turns, turn))
}
/// Whether this run brought the message (RE-D63). A host sends what was said in the run, or the
/// whole conversation: then the rows of earlier messages are there, with the run that wrote
/// them, or the cap of the journal has taken them. How many messages there were last time says
/// nothing about that.
fn is_of_run(row: Option<&Json>, turn: &TurnRecord) -> bool {
    let run = turn.run_id.as_deref().filter(|run| !run.is_empty());
    row.is_some_and(|row| run.is_none_or(|run| turn_batch::of_run(row, run)))
}
/// Those of `ids` that an episode of this person tells. The session state says so, too, but it
/// begins anew when its file is lost or the agent works in another directory. The ID of a message
/// is made with its session, so such an episode is one of the same session.
pub(super) fn in_episodes(
    episodes: &[Json],
    ids: &[JsString],
    ctx: &RequestContext,
) -> Vec<JsString> {
    let mut found = HashSet::new();
    if !ids.is_empty() {
        for episode in episodes.iter().filter(|row| journal_io::owned(row, ctx)) {
            if let Some(Json::Array(told)) = field(episode, "memoryIds") {
                found.extend(told.iter().filter_map(|id| match id {
                    Json::String(id) => Some(id),
                    _ => None,
                }));
            }
        }
    }
    let ids = ids.iter().filter(|id| found.contains(id));
    ids.cloned().collect()
}
/// How often an episode is told anew because a message in it was forgotten meanwhile.
pub(super) const ATTEMPTS: usize = 3;

/// The next episodes of a session, without forgotten messages. A message that is forgotten
/// while the provider works makes the result void: the episode is told again without it.
pub(super) fn build(
    input: &Build<'_>,
    state: &Json,
    cancel: &Cancel,
) -> Result<Option<Json>, EngineError> {
    for _ in 0..ATTEMPTS {
        if let Attempt::Done(plan) = attempt(input, state, cancel)? {
            return Ok(plan);
        }
    }
    Err(StoreError::Busy.into())
}
enum Attempt {
    Done(Option<Json>),
    /// A message of the episodes was forgotten meanwhile.
    Void,
}
/// The state keeps the beginning of every message in an open episode. No forgotten one stays
/// in what is written next, whichever session it is from.
fn drop_forgotten(
    open: &mut Json,
    rows: &HashMap<JsString, Json>,
    forgotten: &Forgotten,
) -> Result<(), StoreError> {
    let Some(Json::Array(turns)) = field(open, "turns") else {
        return Ok(());
    };
    let kept: Vec<_> = turns
        .iter()
        .filter(|turn| !journal_io::id(turn).is_ok_and(|id| is_forgotten(forgotten, rows.get(&id))))
        .cloned()
        .collect();
    if kept.len() < turns.len() {
        set(open, "turns", Json::Array(kept))?;
    }
    Ok(())
}
/// Whether the episode of this state is stored whole and only went on without it: every line is
/// this person's and names its messages, the revisions follow each other, and the line that the
/// state was written with (`revision`) is there and tells the messages that the state has `open`.
fn went_on(
    existing: &[Json],
    id: &JsString,
    revision: u64,
    open: &[JsString],
    ctx: &RequestContext,
) -> bool {
    let mut last = None;
    let mut found = false;
    for row in existing {
        if journal_io::id(row).ok().as_ref() != Some(id) {
            continue;
        }
        let (Ok(at), Ok(told)) = (
            super::episode_io::revision(row),
            array(row, "memoryIds").and_then(strings),
        ) else {
            return false;
        };
        if !is_private(row, ctx) || last.is_some_and(|last: u64| last.checked_add(1) != Some(at)) {
            return false;
        }
        last = Some(at);
        found |= at == revision && open.iter().all(|id| told.contains(id));
    }
    found && last.is_some_and(|last| last > revision)
}
fn is_private(row: &Json, ctx: &RequestContext) -> bool {
    journal_io::owned(row, ctx) && field(row, "scope") == Some(&text("agent_private"))
}
/// The messages of `turn` that this run brought, by the IDs that the capture gave them.
fn of_turn(
    input: &Build<'_>,
    turn: &TurnRecord,
    metadata: Option<&[turn_batch::MessageMetadata]>,
    rows: &HashMap<JsString, Json>,
    cancel: &Cancel,
) -> Result<Vec<JsString>, EngineError> {
    let ctx = input.ctx;
    // The capture chose the IDs with the rows in mind that a cap has taken since.
    let (history, owned) = super::append_history::read_owned(input.dir, ctx, cancel)?;
    let taken = capture_plan::Known::of([(&history[0], &owned[0]), (&[], &[])], false);
    let holder = |id: &JsString| {
        let live = |row| (turn_batch::Holder::of(journal_io::owned(row, ctx)), row);
        rows.get(id).map(live).or_else(|| taken.holder(id))
    };
    let selected = turn_batch::for_person(
        &TurnBuilder::new()?,
        &turn.messages,
        metadata,
        &BatchOptions {
            workspace_key: &JsString::from(ctx.workspace_key.as_str()),
            agent_id: &JsString::from(ctx.agent_id.as_str()),
            session_key: &JsString::from(turn.session_key.as_deref().unwrap_or("")),
            session_id: input.session,
            start_turn_index: 0.,
            created_at: input.now,
        },
        0,
        Some(&turn_batch::PersonIds {
            owner: &ctx.owner_user_id,
            run: turn.run_id.as_deref(),
            holder: &holder,
            separate: false,
        }),
        cancel,
    )?;
    let mut ids = Vec::new();
    for selected in selected {
        let id = journal_io::id(&selected)?;
        if is_of_run(rows.get(&id), turn) {
            ids.push(id);
        }
    }
    Ok(ids)
}
fn attempt(input: &Build<'_>, state: &Json, cancel: &Cancel) -> Result<Attempt, EngineError> {
    let Build {
        ref messages,
        ctx,
        dir,
        session,
        now,
        mood,
        names,
        ..
    } = *input;
    let watermark = watermark::read_session(state, session);
    let forgotten = (input.forgotten)()?;
    let rows = sources(dir, cancel)?;
    let previous = entry(state, &watermark.key)?;
    let known = field(&previous, "episodedTurnIds")
        .map(|_| strings(array(&previous, "episodedTurnIds")?))
        .transpose()?
        .unwrap_or_default();
    let mut open = field(&previous, "openEpisode")
        .filter(|v| !matches!(v, Json::Null))
        .cloned();
    let existing = journal_io::rows(dir, "episodes.jsonl", cancel)?;
    let mut withdrawn = false;
    let mut behind = false;
    if let Some(state) = open.as_mut() {
        drop_forgotten(state, &rows, &forgotten)?;
        let id = journal_io::id(state)?;
        if let Some(latest) = existing
            .iter()
            .rev()
            .find(|row| journal_io::id(row).ok().as_ref() == Some(&id))
        {
            if is_private(latest, ctx) {
                let rebuilt = field(latest, "nativeRebuildSourceHash").is_some();
                let revision = super::episode_io::revision(latest)?;
                let before = super::episode_io::revision(state)?;
                if revision > before {
                    // Maintenance changes the persisted revision independently of the turn
                    // watermark. Any other later one was told without this state, and so was one
                    // with messages that the state does not have: going on would lose them.
                    let kept = ids_of(array(state, "turns")?)?;
                    let strange = strings(array(latest, "memoryIds")?)?
                        .iter()
                        .any(|id| !kept.contains(id) && !is_forgotten(&forgotten, rows.get(id)));
                    if rebuilt && !strange {
                        set(state, "revision", Json::Number(revision.to_string()))?;
                    } else {
                        behind = went_on(&existing, &id, before, &kept, ctx);
                    }
                }
                withdrawn = rebuilt && field(latest, "deleted") == Some(&Json::Bool(true));
            }
        }
    }
    // Nothing goes on from an episode that has no message left, or that went on elsewhere.
    let open = open.as_ref().filter(|_| !withdrawn && !behind);
    let workspace = JsString::from(ctx.workspace_key.as_str());
    let agent = JsString::from(ctx.agent_id.as_str());
    let (mut new, count) = match *messages {
        Messages::Turn(turn, metadata) => (
            of_turn(input, turn, metadata, &rows, cancel)?,
            turn.messages.len() as f64,
        ),
        Messages::Plan(plan) => (
            ids_of(array(plan, "sources")?)?,
            watermark::read_session(field(plan, "next").ok_or(StoreError::Corrupt)?, session).count,
        ),
    };
    let told: HashSet<_> = known.iter().collect();
    new.retain(|id| !told.contains(id));
    let recorded = in_episodes(&existing, &new, ctx);
    // In front, where the cap cuts: they are older than what the state still knows.
    let known = postprocessing::merge_episoded_ids(&recorded, std::slice::from_ref(&known), 2000.);
    new.retain(|id| !recorded.contains(id));
    let nothing_new = new.is_empty();
    let mut required = Vec::new();
    let mut actual = Vec::new();
    for id in new {
        if is_forgotten(&forgotten, rows.get(&id)) {
            continue;
        }
        let row = source(&rows, &id, ctx)?;
        required.push(id);
        actual.push(row.clone());
    }
    if watermark.known && nothing_new {
        return Ok(Attempt::Done(None));
    }
    if let Some(open) = open {
        validate_object(open)?;
        for snapshot in array(open, "turns")? {
            let id = journal_io::id(snapshot)?;
            let row = source(&rows, &id, ctx)?;
            if episode_state::snapshot(row) != *snapshot {
                return Err(StoreError::Corrupt.into());
            }
            required.push(id);
        }
    }
    let names = names()?;
    let extracted = episode_state::extract(
        &actual,
        &episode_state::Options {
            now,
            workspace_key: &workspace,
            agent_id: &agent,
            session_key: session,
            participant_names: Some((&names.user, &names.assistant)),
            mood: Some(mood),
            open_episode: open,
            episoded_turn_ids: &known,
            max_gap_minutes: 30.,
            max_episode_turns: 50,
        },
        &mut || Ok(JsString::from(uuid::Uuid::new_v4().to_string().as_str())),
        cancel,
    )?;
    let mut episodes = array(&extracted, "episodes")?.to_vec();
    let ids = episodes
        .iter()
        .map(|row| strings(array(row, "memoryIds")?))
        .collect::<Result<Vec<_>, _>>()?;
    let selection = postprocessing::filter_already_episoded(&ids, &known);
    let ids: Vec<_> = selection.indices.iter().map(|i| ids[*i].clone()).collect();
    episodes = selection
        .indices
        .iter()
        .map(|i| episodes[*i].clone())
        .collect();
    if !narrative::enrich(input, &mut episodes, open, &rows, &names, cancel)? {
        return Ok(Attempt::Void);
    }
    for episode in &mut episodes {
        capture_plan::stamp(episode, ctx)?;
    }
    let mut predecessors = Vec::new();
    for episode in &episodes {
        let rev = super::episode_io::revision(episode)?;
        if rev == 0 {
            continue;
        }
        let id = journal_io::id(episode)?;
        let old = existing
            .iter()
            .rev()
            .find(|row| journal_io::id(row).ok().as_ref() == Some(&id))
            .ok_or(StoreError::Corrupt)?;
        if !journal_io::owned(old, ctx) || super::episode_io::revision(old)? != rev - 1 {
            return Err(StoreError::Corrupt.into());
        }
        predecessors.push(object(vec![
            ("id", Json::String(id)),
            ("digest", fingerprint(old)),
            ("revision", Json::Number((rev - 1).to_string())),
        ]));
    }
    let known = postprocessing::merge_episoded_ids(&known, &ids, 2000.);
    let next_entry = object(vec![
        (
            "openEpisode",
            field(&extracted, "openEpisode")
                .cloned()
                .ok_or(StoreError::Corrupt)?,
        ),
        (
            "episodedTurnIds",
            Json::Array(known.into_iter().map(Json::String).collect()),
        ),
    ]);
    let patch = watermark::plan_advance(
        state,
        session,
        &Json::Number(watermark.count.to_string()),
        &Json::Number(count.to_string()),
        now,
    )?
    .ok_or(StoreError::Corrupt)?;
    let mut next = state.clone();
    let Json::Object(patch) = patch else {
        return Err(StoreError::Corrupt.into());
    };
    for (key, value) in patch {
        set(&mut next, &key.to_utf8_lossy(), value)?;
    }
    let retained = match field(&next, "sessionWatermarks") {
        Some(Json::Object(v)) => v,
        _ => return Err(StoreError::Corrupt.into()),
    };
    let mut entries = match field(state, "episodeSessions") {
        Some(Json::Object(v)) => v.clone(),
        _ => vec![],
    };
    entries.retain(|(k, _)| k != &watermark.key && retained.iter().any(|(key, _)| key == k));
    for (_, entry) in &mut entries {
        if let Some(mut open @ Json::Object(_)) = field(entry, "openEpisode").cloned() {
            drop_forgotten(&mut open, &rows, &forgotten)?;
            set(entry, "openEpisode", open)?;
        }
    }
    entries.push((watermark.key, next_entry));
    set(&mut next, "episodeSessions", Json::Object(entries))?;
    required.sort_by(|a, b| a.as_utf16_units().cmp(b.as_utf16_units()));
    required.dedup();
    let now_forgotten = (input.forgotten)()?;
    if required
        .iter()
        .any(|id| is_forgotten(&now_forgotten, rows.get(id)))
    {
        return Ok(Attempt::Void);
    }
    let sources = required
        .into_iter()
        .map(|id| {
            Ok(object(vec![
                ("digest", fingerprint(source(&rows, &id, ctx)?)),
                ("id", Json::String(id)),
            ]))
        })
        .collect::<Result<Vec<_>, StoreError>>()?;
    if behind {
        crate::rpc::diagnostics::degraded("neo", "episode-state-behind");
    }
    Ok(Attempt::Done(Some(object(vec![
        ("session", Json::String(session.clone())),
        ("previous", state.clone()),
        ("next", next),
        ("sources", Json::Array(sources)),
        ("predecessors", Json::Array(predecessors)),
        ("episodes", Json::Array(episodes)),
    ]))))
}

/// Sessions still acknowledge completed capture when optional Neo episodes are disabled or background-only.
pub(super) fn checkpoint_only(
    turn: &TurnRecord,
    state: &Json,
    session: &JsString,
    now: &JsString,
) -> Result<Option<Json>, EngineError> {
    let current = watermark::read_session(state, session);
    if current.known && current.count == turn.messages.len() as f64 {
        return Ok(None);
    }
    let patch = watermark::plan_advance(
        state,
        session,
        &Json::Number(current.count.to_string()),
        &Json::Number(turn.messages.len().to_string()),
        now,
    )?
    .ok_or(StoreError::Corrupt)?;
    let mut next = state.clone();
    let Json::Object(patch) = patch else {
        return Err(StoreError::Corrupt.into());
    };
    for (key, value) in patch {
        set(&mut next, &key.to_utf8_lossy(), value)?;
    }
    if let Some(map) = field(state, "episodeSessions") {
        validate_object(map)?;
        let Json::Object(mut entries) = map.clone() else {
            return Err(StoreError::Corrupt.into());
        };
        let Some(Json::Object(retained)) = field(&next, "sessionWatermarks") else {
            return Err(StoreError::Corrupt.into());
        };
        entries.retain(|(key, _)| retained.iter().any(|(k, _)| k == key));
        set(&mut next, "episodeSessions", Json::Object(entries))?;
    }
    Ok(Some(object(vec![
        ("session", Json::String(session.clone())),
        ("previous", state.clone()),
        ("next", next),
        ("sources", Json::Array(vec![])),
        ("predecessors", Json::Array(vec![])),
        ("episodes", Json::Array(vec![])),
    ])))
}
