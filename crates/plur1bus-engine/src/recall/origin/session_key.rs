//! Reads a session key strictly: which part is the channel, the bot account, the kind of chat, the peer.
//!
//! ```text
//! [agent:<id>:]<channel>:[<account>:]<direct|dm|group|channel>:<peer>[:topic:<id>][:thread:<id>]
//! ```
//!
//! An account may be called `group` or `thread`, and a peer may have colons of its own. So the place of a
//! word decides what it is, never the first word that fits: `telegram:group:direct:42` is the direct chat
//! of the account `group` with `42`. The behaviour is that of plugin 7.29.7 `parseSessionRoute`
//! (`lib/chat-route.js`) for stored keys.
//!
//! Colons in a peer are read only in a form that the channel really writes ([`channels::has_own_colons`]).
//! Any other part too many may name another session of the host, such as `…:direct:42:heartbeat`, so the key
//! names no chat then. That goes for every doubt here: `None` is an unknown chat, which is the same chat as
//! no other, and a card with such a key is held back wherever the check is applied.
//!
//! Stricter than the plugin: an empty account names no chat either (R-RS2-f, R-RS2-g), and the channel is
//! never one of the words with a meaning.

use super::{channels, chat::ChatKind};
use crate::text::js::js_trim;

/// The parts of a key that names a chat.
#[derive(Debug, PartialEq)]
pub(super) struct Route<'a> {
    pub kind: ChatKind,
    pub provider: &'a str,
    /// Empty if the key has none.
    pub account: &'a str,
    /// Without a topic or thread the host wrote behind it. What an adapter of the Harness appends to the
    /// id of a chat is still there.
    pub peer: String,
}

/// The chat of a key that was trimmed and lower-cased.
pub(super) fn read(key: &str) -> Option<Route<'_>> {
    if key.chars().any(|letter| letter < ' ' || letter == '\u{7f}') {
        return None;
    }
    let mut parts = without_agent(key).split(':').collect::<Vec<_>>();
    let thread = cut_thread(&mut parts)?;
    let (marker, topic) = cut_topic(&mut parts)?;

    let provider = parts[0];
    let kind_at = |at: usize| ChatKind::from_word(parts.get(at)?);
    let behind = |at: usize| parts[at + 1..].join(":");
    let own_colons = [2, 1].into_iter().find(|&at| {
        kind_at(at).is_some_and(|kind| channels::has_own_colons(provider, kind, &behind(at)))
    });
    let at = match (own_colons, parts.len()) {
        (Some(at), _) => at,
        (None, 3) => 1,
        (None, 4) => 2,
        _ => return None,
    };
    let (kind, peer) = (kind_at(at)?, behind(at));
    let account = if at == 2 { parts[1] } else { "" };
    if parts[..at].contains(&"")
        || peer.is_empty()
        || js_trim(&peer) != peer
        || is_reserved(provider)
        || (kind == ChatKind::Direct && channels::is_group_id(provider, &peer))
        || !(marker.is_empty() || takes_topic(provider, marker, parts[at]))
    {
        return None;
    }
    let thread = match thread.split_once(':') {
        // A thread of a direct chat names its peer again.
        Some((parent, thread)) if provider == "telegram" && kind == ChatKind::Direct => {
            (parent == peer && !thread.contains(':')).then_some(thread)?
        }
        _ => &thread,
    };
    // Topic and thread are two names of one thing.
    let agree = topic.is_empty() || thread.is_empty() || topic == thread;
    agree.then_some(Route {
        kind,
        provider,
        account,
        peer,
    })
}

/// `agent:<id>:` with a non-empty id, as the plugin's `/^agent:([^:]+):(.+)$/`.
fn without_agent(key: &str) -> &str {
    key.strip_prefix("agent:")
        .and_then(|rest| rest.split_once(':'))
        .filter(|(agent, _)| !agent.is_empty())
        .map_or(key, |(_, rest)| rest)
}

/// Take `:thread:<id>` off, at the last `thread` with something behind it. An account of that name stands
/// before the kind of chat. `None` if a part of it is empty.
fn cut_thread(parts: &mut Vec<&str>) -> Option<String> {
    let has_account = parts.len() >= 4 && ChatKind::from_word(parts[2]).is_some();
    let last = (1..parts.len().saturating_sub(1))
        .rev()
        .find(|&at| parts[at] == "thread")
        .filter(|&at| at > 1 || !has_account);
    let Some(at) = last else {
        return Some(String::new());
    };
    let suffix = parts.split_off(at);
    suffix
        .iter()
        .all(|part| !part.is_empty())
        .then(|| suffix[1..].join(":"))
}

/// Take `:topic:<id>` off the end: its marker and its id, both empty if there is none. `None` for one
/// without an id.
fn cut_topic<'a>(parts: &mut Vec<&'a str>) -> Option<(&'a str, &'a str)> {
    let [_, _, _, .., marker @ ("topic" | "direct-topic"), topic] = parts.as_slice() else {
        return Some(("", ""));
    };
    let cut = (*marker, *topic);
    parts.truncate(parts.len() - 2);
    (!cut.1.is_empty()).then_some(cut)
}

/// Only these two channels have topics, and in Feishu only a group has one.
fn takes_topic(provider: &str, marker: &str, kind: &str) -> bool {
    provider == "telegram" || (provider == "feishu" && marker == "topic" && kind == "group")
}

fn is_reserved(provider: &str) -> bool {
    ChatKind::from_word(provider).is_some()
        || matches!(
            provider,
            "agent" | "supergroup" | "thread" | "topic" | "direct-topic"
        )
}
