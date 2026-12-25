//! The maintenance rebuild uses the same scoped turns and workspace lease as capture.
use super::super::{
    append_cap_io,
    append_source::SourceProof,
    capture_plan,
    derived_fields::{set, text},
    episode_io, episode_plan, episodes, journal_io,
    merged::RecordKind,
    merged_order::{field, time},
    participant_names,
    sources::Forgotten,
};
use crate::{
    capture::dynamics::json_number,
    context::RequestContext,
    contract::{Cancel, EngineError, JobName, LlmPort, StoreError},
    jobs::authority::JobAuthority,
    store::directory::TrustedDirectory,
    text::{
        js::JsString,
        json::{write_json, TolerantJsonValue as Json},
    },
};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

const EPISODES: &str = "episodes.jsonl";
const EPISODE_LIMIT: usize = 2000;
const TURN_LIMIT: usize = 5000;
const DAY_MS: i64 = 86_400_000;

impl super::EpisodeStore {
    /// Rebuild recent episodes in the exact private workspace that supplied the original turns,
    /// and every episode that tells of a forgotten message, however old it is. Such an episode
    /// is made from the messages that are left and never from its old text; with none left it is
    /// withdrawn.
    pub(crate) fn rebuild_for_job(
        &self,
        authority: &JobAuthority,
        now: i64,
        narrative: Option<&dyn LlmPort>,
        cancel: &Cancel,
    ) -> Result<usize, EngineError> {
        if authority.job() != JobName::EpisodesRebuild {
            return Err(crate::jobs::authority::unbound());
        }
        let (principal, agent) = authority.caller();
        let ctx = authority.request();
        self.journal.with_operation_cleanup(
            principal,
            agent,
            ctx,
            cancel,
            &|| Ok(()),
            |dir, check| {
                let Some((proof, before)) = SourceProof::read(dir, EPISODES, cancel)? else {
                    return Ok(0);
                };
                if !before.is_empty() && !before.ends_with(b"\n") {
                    return Err(StoreError::Corrupt.into());
                }
                let rows = journal_io::parse_rows(&before, cancel)?;
                let current = latest(&rows, ctx, true, cancel)?;
                if current.is_empty() {
                    return Ok(0);
                }
                let Some((turn_proof, turn_bytes)) =
                    SourceProof::read(dir, "turn-journal.jsonl", cancel)?
                else {
                    return Ok(0);
                };
                let turns = journal_io::parse_rows(&turn_bytes, cancel)?;
                let every = latest(&turns, ctx, false, cancel)?;
                let recent = &every[..every.len().min(TURN_LIMIT)];
                let (every_id, recent_id) = (by_id(&every)?, by_id(recent)?);
                let hidden = |forgotten: &Forgotten| {
                    let rows = every.iter().copied();
                    rows.filter(|row| forgotten.hides(RecordKind::Turns, row))
                        .collect::<Vec<_>>()
                };
                let mut forgotten = self.journal.forgotten(ctx)?;
                let mut gone = hidden(&forgotten);
                let path = self
                    .host
                    .workspace_dir(&ctx.agent_id)?
                    .ok_or(StoreError::InvalidInput)?;
                let workspace = TrustedDirectory::open(Path::new(&path))?;
                check()?;
                let names = participant_names::resolve(&workspace, ctx.agent_id.as_str(), cancel)?;
                let now_iso = chrono::DateTime::from_timestamp_millis(now)
                    .ok_or(StoreError::InvalidInput)?
                    .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
                let rebuild = Rebuild {
                    names: &names,
                    now_iso: &now_iso,
                    now,
                    ctx,
                    narrative,
                };
                let mut next = before.clone();
                let mut count = 0;
                let mut ordinary = 0;
                let mut used = HashSet::new();
                for old in current {
                    cancel.check()?;
                    let mut told = None;
                    for _ in 0..episode_plan::ATTEMPTS {
                        let affected = tells_of(old, &gone, &every_id, &forgotten);
                        let new = created(old)
                            .is_some_and(|created| created >= now.saturating_sub(DAY_MS));
                        if !affected && (!new || ordinary >= EPISODE_LIMIT) {
                            break;
                        }
                        let (turns, ids) = if affected {
                            (&every[..], &every_id)
                        } else {
                            (recent, &recent_id)
                        };
                        let mut sources = episode_turns(old, turns, ids);
                        sources.retain(|row| !forgotten.hides(RecordKind::Turns, row));
                        check()?;
                        let row = if affected && sources.is_empty() {
                            Some(withdrawn(old, ctx)?)
                        } else {
                            rebuild.row(old, &sources, cancel)?
                        };
                        // The provider took its time: what it told of a message that was
                        // forgotten meanwhile is void.
                        forgotten = self.journal.forgotten(ctx)?;
                        if sources
                            .iter()
                            .any(|row| forgotten.hides(RecordKind::Turns, row))
                        {
                            gone = hidden(&forgotten);
                            continue;
                        }
                        ordinary += usize::from(!affected);
                        for row in &sources {
                            used.insert(journal_io::id(row)?);
                        }
                        told = row;
                        break;
                    }
                    let Some(row) = told else {
                        continue;
                    };
                    let encoded = write_json(&row);
                    if next.len().saturating_add(encoded.len() + 1) > journal_io::MAX_BYTES
                        || rows.len() + count >= journal_io::MAX_ROWS
                    {
                        return Err(StoreError::Unavailable.into());
                    }
                    next.extend_from_slice(encoded.as_bytes());
                    next.push(b'\n');
                    count += 1;
                }
                if count > 0 {
                    let verify = || -> Result<(), EngineError> {
                        check()?;
                        workspace.assert_unchanged()?;
                        turn_proof.verify(dir, "turn-journal.jsonl", &turn_bytes)?;
                        if journal_io::bytes(dir, "turn-journal.jsonl", cancel)?.as_deref()
                            != Some(turn_bytes.as_slice())
                        {
                            return Err(StoreError::Unavailable.into());
                        }
                        let forgotten = self.journal.forgotten(ctx)?;
                        let gone = |id| {
                            let turn = every_id.get(id).copied();
                            episode_plan::is_forgotten(&forgotten, turn)
                        };
                        if used.iter().any(gone) {
                            return Err(StoreError::Unavailable.into());
                        }
                        check()
                    };
                    proof.verify(dir, EPISODES, &before)?;
                    append_cap_io::replace_live(
                        dir,
                        EPISODES,
                        proof.identity,
                        &before,
                        &next,
                        cancel,
                        &verify,
                    )?;
                }
                Ok(count)
            },
        )
    }
}

fn private(row: &Json, ctx: &RequestContext) -> bool {
    journal_io::owned(row, ctx) && field(row, "scope") == Some(&text("agent_private"))
}

fn live(row: &Json) -> bool {
    field(row, "deleted") != Some(&Json::Bool(true))
        && !["pruned", "tombstoned", "deleted"]
            .iter()
            .any(|status| field(row, "status") == Some(&text(status)))
}

fn latest<'a>(
    rows: &'a [Json],
    ctx: &RequestContext,
    revisions: bool,
    cancel: &Cancel,
) -> Result<Vec<&'a Json>, EngineError> {
    let mut private_rows = HashMap::new();
    let mut foreign_ids = HashSet::new();
    for (position, row) in rows.iter().enumerate() {
        cancel.check()?;
        let id = journal_io::id(row)?;
        if !private(row, ctx) {
            foreign_ids.insert(id);
            continue;
        }
        let revision = if revisions {
            episode_io::revision(row)?
        } else {
            0
        };
        let stamp = (revision, time(row, true), position);
        let slot = private_rows.entry(id).or_insert((stamp, row));
        if stamp > slot.0 {
            *slot = (stamp, row);
        }
    }
    let mut selected: Vec<_> = private_rows
        .into_iter()
        .filter_map(|(id, (stamp, row))| {
            (!foreign_ids.contains(&id) && live(row)).then_some((stamp.1, stamp.2, row))
        })
        .collect();
    selected.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    Ok(selected.into_iter().map(|(_, _, row)| row).collect())
}

fn timestamp(row: &Json, key: &str) -> Option<i64> {
    field(row, key).and_then(|value| episodes::time(value).ok())
}

fn created(row: &Json) -> Option<i64> {
    timestamp(row, "createdAt").or_else(|| timestamp(row, "startTime"))
}

fn by_id<'a>(rows: &[&'a Json]) -> Result<HashMap<JsString, &'a Json>, StoreError> {
    let rows = rows.iter().copied();
    rows.map(|row| Ok((journal_io::id(row)?, row))).collect()
}

fn told_ids(old: &Json) -> impl Iterator<Item = &JsString> {
    let ids = match field(old, "memoryIds") {
        Some(Json::Array(ids)) => ids.as_slice(),
        _ => &[],
    };
    ids.iter().filter_map(|id| match id {
        Json::String(id) => Some(id),
        _ => None,
    })
}

/// Whether an episode tells of a forgotten message: by the turns it names, or, where it names
/// none that is known, by its time.
fn tells_of(
    old: &Json,
    gone: &[&Json],
    by_id: &HashMap<JsString, &Json>,
    forgotten: &Forgotten,
) -> bool {
    let known = || told_ids(old).filter_map(|id| by_id.get(id).copied());
    forgotten.hides(RecordKind::Episodes, old)
        || known().any(|turn| episode_plan::is_forgotten(forgotten, Some(turn)))
        || (known().next().is_none() && !episode_turns(old, gone, by_id).is_empty())
}

/// The last revision of an episode that has no message left: none of its old text.
fn withdrawn(old: &Json, ctx: &RequestContext) -> Result<Json, EngineError> {
    let mut row = Json::Object(Vec::new());
    for key in ["id", "startTime", "endTime", "createdAt", "location"] {
        if let Some(value) = field(old, key) {
            set(&mut row, key, value.clone())?;
        }
    }
    for key in ["title", "summary", "turningPoint"] {
        set(&mut row, key, text(""))?;
    }
    for key in [
        "memoryIds",
        "topics",
        "participants",
        "mentioned",
        "voiceSpeakers",
    ] {
        set(&mut row, key, Json::Array(Vec::new()))?;
    }
    set(&mut row, "turnCount", json_number(0.))?;
    set(&mut row, "status", text("tombstoned"))?;
    set(&mut row, "deleted", Json::Bool(true))?;
    set(&mut row, "revision", next_revision(old)?)?;
    set(&mut row, "rebuilt", Json::Bool(true))?;
    let hash = episode_plan::fingerprint(&text("episode-withdrawn-v1"));
    set(&mut row, "nativeRebuildSourceHash", hash)?;
    capture_plan::stamp(&mut row, ctx)?;
    Ok(row)
}

fn next_revision(old: &Json) -> Result<Json, StoreError> {
    let revision = episode_io::revision(old)?
        .checked_add(1)
        .filter(|revision| *revision <= 9_007_199_254_740_991)
        .ok_or(StoreError::Corrupt)?;
    Ok(Json::Number(revision.to_string()))
}

fn episode_turns<'a>(
    old: &Json,
    turns: &[&'a Json],
    by_id: &HashMap<JsString, &'a Json>,
) -> Vec<&'a Json> {
    let mut rows: Vec<_> = told_ids(old)
        .filter_map(|id| by_id.get(id).copied())
        .collect();
    if rows.is_empty() {
        if let (Some(start), Some(end)) = (timestamp(old, "startTime"), timestamp(old, "endTime")) {
            let from = start.saturating_sub(2000);
            let to = end.saturating_add(2000);
            if from < to {
                rows.extend(turns.iter().copied().filter(|row| {
                    matches!(field(row, "role"), Some(role) if role == &text("user") || role == &text("assistant"))
                        && timestamp(row, "createdAt").is_some_and(|at| (from..=to).contains(&at))
                }));
            }
        }
    }
    rows.sort_by_key(|row| timestamp(row, "createdAt").unwrap_or(0));
    rows
}

struct Rebuild<'a> {
    names: &'a participant_names::ParticipantNames,
    now_iso: &'a str,
    now: i64,
    ctx: &'a RequestContext,
    narrative: Option<&'a dyn LlmPort>,
}

impl Rebuild<'_> {
    fn row(
        &self,
        old: &Json,
        sources: &[&Json],
        cancel: &Cancel,
    ) -> Result<Option<Json>, EngineError> {
        let Self {
            names,
            now_iso,
            now,
            ctx,
            narrative,
        } = *self;
        if sources.is_empty() {
            return Ok(None);
        }
        let sources: Vec<_> = sources.iter().copied().cloned().collect();
        let fingerprint = episode_plan::fingerprint(&Json::Array(vec![
            text("episode-rebuild-v1"),
            Json::Bool(narrative.is_some()),
            Json::String(names.user.clone()),
            Json::String(names.assistant.clone()),
            Json::Array(sources.iter().map(episode_plan::fingerprint).collect()),
        ]));
        if field(old, "nativeRebuildSourceHash") == Some(&fingerprint) {
            return Ok(None);
        }
        let mut row = episodes::create(
            &sources,
            &episodes::BuildOptions {
                id: &journal_io::id(old)?,
                now: &now_iso.into(),
                workspace_key: &ctx.workspace_key.as_str().into(),
                agent_id: &ctx.agent_id.as_str().into(),
                session_key: &JsString::default(),
                participant_names: Some((&names.user, &names.assistant)),
                mood: None,
            },
            cancel,
        )?
        .ok_or(StoreError::InvalidInput)?;
        for key in [
            "createdAt",
            "location",
            "importance",
            "replayCount",
            "lastReplayed",
            "visibility",
        ] {
            if let Some(value) = field(old, key) {
                set(&mut row, key, value.clone())?;
            }
        }
        set(&mut row, "revision", next_revision(old)?)?;
        set(&mut row, "rebuilt", Json::Bool(true))?;
        set(&mut row, "nativeRebuildSourceHash", fingerprint)?;
        if narrative.is_some() && sources.len() >= 2 {
            row = super::super::narrative::enrich(
                &row,
                &sources,
                Some((&names.user, &names.assistant)),
                narrative,
                cancel,
            )?;
        }
        let vividness = episodes::vividness(&row, now)?;
        set(&mut row, "vividness", json_number(vividness))?;
        capture_plan::stamp(&mut row, ctx)?;
        Ok(Some(row))
    }
}
