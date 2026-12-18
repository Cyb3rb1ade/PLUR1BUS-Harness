//! The chat a session key or a request names, and its comparison key (R1).
//!
//! The key follows plugin 7.29.3 `chatContextFromSessionKey` (`lib/recall-context.js`): an `agent:<id>:`
//! prefix, a trailing `:thread:…` and a trailing `:topic:…` are not part of the chat, `dm` means
//! `direct`, a direct chat belongs to one bot account (`<provider>:<account>:direct:<peer>`) and a group
//! or channel is the same for every account (`<provider>:<group|channel>:<peer>`). The whole key is
//! trimmed and lower-cased the way JavaScript does it, so a stored key and a request compare equal.
//!
//! What the Harness sends as `chat.id` is the id of the channel adapter (`packages/channels-*/src/channel.ts`).
//! It equals a plugin peer only where both are the same text. Adapters append their thread to it
//! (Telegram `<chat>:<thread>`, Slack `<channel>:<thread_ts>`, Matrix `<room>:<event>`) in a form the
//! plugin does not use, and the bot account is the adapter's bot id, not the host's account name. Such a
//! request is a different chat to this model, never the same one, so a mismatch costs availability and
//! nothing else. The Harness does not stamp `sessionKey` with a chat: its own captures carry
//! `session:<id>`, which names no chat.

use crate::context::RequestContext;
use crate::text::js::{js_to_lower_case, js_trim};

/// What a chat key names.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ChatKind {
    /// A direct chat with one peer.
    Direct,
    /// A group chat.
    Group,
    /// A channel. The plugin keeps it apart from a group of the same peer, and so does this model.
    Channel,
    /// No chat could be named: absent, unreadable, not proved.
    #[default]
    Unknown,
}

impl ChatKind {
    /// The kind word used in keys and traces.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Group => "group",
            Self::Channel => "channel",
            Self::Unknown => "unknown",
        }
    }

    fn from_word(word: &str) -> Option<Self> {
        match word {
            "direct" | "dm" => Some(Self::Direct),
            "group" => Some(Self::Group),
            "channel" => Some(Self::Channel),
            _ => None,
        }
    }
}

/// A chat, as far as it can be told: a kind and the key two chats are compared by.
///
/// An unknown chat has an empty key and is equal only to another unknown chat; relations never treat
/// that equality as "the same chat".
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ChatKey {
    kind: ChatKind,
    key: String,
}

impl ChatKey {
    /// No chat. Reads of it are foreign to every card (R-RS2-c).
    #[must_use]
    pub fn unknown() -> Self {
        Self::default()
    }

    /// The chat of a plugin session key (R1). Anything that does not name a chat gives
    /// [`Self::unknown`]: empty, no kind word, no peer, or a key of another shape.
    #[must_use]
    pub fn from_session_key(session_key: &str) -> Self {
        let lowered = js_to_lower_case(js_trim(session_key));
        let rest = strip_agent_prefix(&lowered);
        let rest = rest.rsplit_once(":thread:").map_or(rest, |(chat, _)| chat);
        let rest = strip_topic(rest);
        let parts = rest.split(':').collect::<Vec<_>>();
        let Some((at, kind)) = parts
            .iter()
            .enumerate()
            .skip(1)
            .find_map(|(at, part)| ChatKind::from_word(part).map(|kind| (at, kind)))
        else {
            return Self::unknown();
        };
        let peer = parts[at + 1..].join(":");
        let provider = parts[0];
        if provider.is_empty() || peer.is_empty() {
            return Self::unknown();
        }
        let account = if at >= 2 { parts[1] } else { "" };
        Self::compose(kind, provider, account, &peer)
    }

    /// The chat of a request, from its proved principal (R1). Only a proved principal names a chat;
    /// an inferred one, a missing channel or chat id, a kind other than `direct`, `dm`, `group`,
    /// `channel`, or a provider or account with a colon gives [`Self::unknown`].
    #[must_use]
    pub fn from_request(request: &RequestContext) -> Self {
        if request.trust() != "proved" {
            return Self::unknown();
        }
        let Some(kind) = ChatKind::from_word(request.chat_kind_wire()) else {
            return Self::unknown();
        };
        let text = |value: &str| js_to_lower_case(js_trim(value));
        let (provider, account, peer) = (
            text(request.channel()),
            text(request.account_id()),
            text(request.chat_id()),
        );
        if provider.is_empty() || peer.is_empty() || provider.contains(':') {
            return Self::unknown();
        }
        // The account is part of a direct key only; a colon in it would let a key read as another one.
        if kind == ChatKind::Direct && account.contains(':') {
            return Self::unknown();
        }
        Self::compose(kind, &provider, &account, &peer)
    }

    fn compose(kind: ChatKind, provider: &str, account: &str, peer: &str) -> Self {
        // Direct chats are per bot account. A group or channel is one chat for every account.
        let key = if kind == ChatKind::Direct {
            format!("{provider}:{account}:direct:{peer}")
        } else {
            format!("{provider}:{}:{peer}", kind.as_str())
        };
        Self { kind, key }
    }

    /// The kind of chat.
    #[must_use]
    pub fn kind(&self) -> ChatKind {
        self.kind
    }

    /// The comparison key; empty for an unknown chat.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.key
    }

    /// Whether a chat is named.
    #[must_use]
    pub fn is_known(&self) -> bool {
        self.kind != ChatKind::Unknown
    }

    /// Whether this chat may carry an owner proof at all (R8, the structural part only).
    ///
    /// True for a known direct chat that is not the shared command-line surface, which stands for the
    /// host's main session and is never a person's own chat. This is necessary and never sufficient:
    /// the sender must be proved to be the peer and the person the agent's owner (RS2-5). Nothing in
    /// a key, a name or a transport's text proves that.
    #[must_use]
    pub fn owner_direct_eligible(&self) -> bool {
        self.kind == ChatKind::Direct && !self.key.starts_with("cli:")
    }
}

/// `agent:<id>:` with a non-empty id, as the plugin's `/^agent:[^:]+:/`.
fn strip_agent_prefix(key: &str) -> &str {
    key.strip_prefix("agent:")
        .and_then(|rest| rest.split_once(':'))
        .filter(|(agent, _)| !agent.is_empty())
        .map_or(key, |(_, rest)| rest)
}

/// A final `:topic:<one segment>`, as the plugin's `/:topic:[^:]+$/`.
fn strip_topic(key: &str) -> &str {
    key.rsplit_once(":topic:")
        .filter(|(_, topic)| !topic.is_empty() && !topic.contains(':'))
        .map_or(key, |(chat, _)| chat)
}
