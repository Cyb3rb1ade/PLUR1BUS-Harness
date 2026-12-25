//! Bounded, versioned user turns for native jobs with explicit owner authority.
//!
//! The turns are those of one person from all their chats. Only the voice profile, which recall
//! speaks, is limited to direct chats. What `proactive-check`, `feedback-report` and `meta-reflect`
//! make of them mixes chats, and it lies in files that no chat reads. Whoever delivers it to a chat
//! needs the origin check first (RS2-7e): `captureContext` names the chat of each turn.
use super::{
    capture_journal::CaptureJournal,
    derived_fields::text,
    journal_io,
    merged::RecordKind,
    merged_order::{date, field},
    sources::Sources,
};
use crate::{
    contract::{Cancel, EngineError, JobName},
    jobs::authority::JobAuthority,
    text::{
        js::{js_trim, utf16_slice, JsString},
        json::{write_json, TolerantJsonValue as Json},
    },
};
use sha2::{Digest, Sha256};

#[derive(PartialEq)]
pub(crate) struct ConversationTurn {
    pub id: JsString,
    pub timestamp: i64,
    pub content: String,
    pub session: JsString,
    pub role: &'static str,
    pub revision: [u8; 32],
}

pub(crate) fn with_conversation_turns<T>(
    journal: &CaptureJournal,
    authority: &JobAuthority,
    now: i64,
    cancel: &Cancel,
    check: &dyn Fn() -> Result<(), EngineError>,
    action: impl FnOnce(
        Vec<ConversationTurn>,
        &Sources<'_>,
        &dyn Fn() -> Result<(), EngineError>,
    ) -> Result<T, EngineError>,
) -> Result<T, EngineError> {
    let user_only = match authority.job() {
        JobName::ProactiveCheck => true,
        JobName::FeedbackReport
        | JobName::PersonaEvolve
        | JobName::MetaReflect
        | JobName::Afterthought => false,
        _ => return Err(crate::jobs::authority::unbound()),
    };
    let (principal, agent) = authority.caller();
    let ctx = authority.request();
    journal.with_sources(principal, agent, ctx, cancel, check, |sources, check| {
        let rows = sources.rows(RecordKind::Turns)?;
        let mut turns = Vec::new();
        for (index, row) in journal_io::latest(rows)?.into_iter().enumerate() {
            cancel.check()?;
            let role = match field(&row, "role") {
                Some(role) if role == &text("user") => "user",
                Some(role) if !user_only && role == &text("assistant") => "assistant",
                _ => continue,
            };
            let capture = field(&row, "captureContext");
            if (capture.is_some() || !user_only) && !foreground(capture) {
                continue;
            }
            // What the voice learns is spoken in every direct chat of the person.
            if authority.job() == JobName::PersonaEvolve && !direct(capture) {
                continue;
            }
            if field(&row, "quality").and_then(|v| field(v, "promptInjectionSuspected"))
                == Some(&Json::Bool(true))
                || field(&row, "visibility").and_then(|v| field(v, "recallable"))
                    == Some(&Json::Bool(false))
            {
                continue;
            }
            let Some(timestamp) = field(&row, "createdAt").map(date) else {
                continue;
            };
            if !timestamp.is_finite()
                || timestamp > now as f64
                || timestamp < now.saturating_sub(30 * 86_400_000) as f64
            {
                continue;
            }
            let Some(Json::String(content)) = field(&row, "content") else {
                continue;
            };
            let cap = if user_only { 2400 } else { 32_000 };
            let content = utf16_slice(js_trim(&content.to_utf8_lossy()), 0, cap).to_utf8_lossy();
            if content.is_empty() {
                continue;
            }
            let session = match field(&row, "sessionId") {
                Some(Json::String(session)) if !session.is_empty() => session.clone(),
                _ if user_only => JsString::default(),
                _ => continue,
            };
            turns.push((
                index,
                ConversationTurn {
                    id: journal_io::id(&row)?,
                    timestamp: timestamp as i64,
                    content,
                    session,
                    role,
                    revision: Sha256::digest(write_json(&row).as_bytes()).into(),
                },
            ));
        }
        turns.sort_by_key(|(index, turn)| std::cmp::Reverse((turn.timestamp, *index)));
        action(
            turns.into_iter().take(500).map(|(_, turn)| turn).collect(),
            sources,
            check,
        )
    })
}

fn foreground(context: Option<&Json>) -> bool {
    context.is_some_and(|context| {
        field(context, "origin") == Some(&text("user"))
            && field(context, "background") == Some(&Json::Bool(false))
    })
}

/// Said in a direct chat. A row that names no chat, as all from before RS2-7e, may come from a group.
fn direct(context: Option<&Json>) -> bool {
    context.is_some_and(|context| field(context, "chatKind") == Some(&text("direct")))
}

pub(crate) fn private_candidates(sources: &Sources<'_>) -> Result<Vec<Json>, EngineError> {
    let mut latest = journal_io::latest(sources.rows(RecordKind::Candidates)?)?;
    latest.sort_by(|a, b| {
        super::merged_order::time(b, true).total_cmp(&super::merged_order::time(a, true))
    });
    latest.truncate(1000);
    Ok(latest)
}
