//! What the engine says of its own accord beside the memories, and to whom.
//!
//! The echo of a dream and the word about a mined skill are for one person about their agent. They come up
//! only while that person writes in a direct chat: not in a group, not for a speaker nobody can name and not
//! in a run nobody reads. An overlay, what the engine reads into a card, is a text made from the cards that
//! set it off. It follows recall: it belongs to its person, and where the origin check is applied it stays in
//! the chat it was made in and is held back as soon as one of these cards is. How confidential it is does not
//! have to be asked, because no level lets it out of its chat.
//!
//! [`gate`] is asked right before the block is rendered, so whoever puts something in cannot forget it. And
//! what was put in was not said yet: the block of the memories is cut from its end, where the word about a
//! skill stands. Only [`said`] tells what is in the text for the prompt.
use super::{
    origin::{ChatKind, OriginFilter, RequestChat},
    render::RenderRequest,
};
use crate::{context::RequestContext, text::js::JsString};
use serde_json::Value;

/// A remark that is made once, so that somebody has to note that it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Remark {
    /// The echo of a dream.
    DreamEcho,
    /// The word about a mined skill.
    Skill,
}

/// Whether a person the host proved writes in a direct chat.
pub(crate) fn may_hear(context: &RequestContext) -> bool {
    let person = !context.owner_user_id.is_empty() && !context.workspace_key.is_empty();
    let writes = context.origin_wire() == "user" && !context.background();
    person && writes && RequestChat::from_request(context).kind() == ChatKind::Direct
}

/// Take out what this request may not hear.
pub(crate) fn gate(
    render: &mut RenderRequest,
    context: &RequestContext,
    origin: Option<&OriginFilter>,
) {
    if !may_hear(context) {
        render.additions.dream_echo = JsString::default();
        render.additions.skill_nudge = JsString::default();
    }
    let origin = origin.filter(|origin| origin.is_active());
    render
        .overlays
        .retain(|overlay| follows(overlay, context, origin));
}

/// Whether an overlay may be read where its cards may. `origin` is the check, where it is applied.
fn follows(overlay: &Value, context: &RequestContext, origin: Option<&OriginFilter>) -> bool {
    let theirs = !context.owner_user_id.is_empty()
        && overlay["ownerUserId"] == context.owner_user_id
        && overlay["agentId"] == context.agent_id.as_str();
    let Some(origin) = origin.filter(|_| theirs) else {
        return theirs;
    };
    let cards: Vec<_> = overlay["provenance"]["triggerMemoryIds"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|id| id.as_str().unwrap_or_default())
        .collect();
    let here = overlay["sessionKey"]
        .as_str()
        .is_some_and(|key| origin.made_here(key));
    here && origin.keeps_all(&cards, context).unwrap_or(false)
}

/// The remarks that stand whole in the text for the prompt.
pub(super) fn said(request: &RenderRequest, text: &JsString) -> Vec<Remark> {
    let remarks = [
        (Remark::DreamEcho, &request.additions.dream_echo),
        (Remark::Skill, &request.additions.skill_nudge),
    ];
    let contains = |part: &JsString| {
        let part = part.as_utf16_units();
        let mut places = text.as_utf16_units().windows(part.len().max(1));
        !part.is_empty() && places.any(|place| place == part)
    };
    remarks
        .into_iter()
        .filter(|(_, words)| contains(words))
        .map(|(remark, _)| remark)
        .collect()
}
