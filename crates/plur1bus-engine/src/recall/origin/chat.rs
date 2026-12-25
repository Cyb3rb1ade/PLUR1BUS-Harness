//! The chat a session key or a request names, and its parts (R1).
//!
//! The key follows plugin 7.29.3 `chatContextFromSessionKey` (`lib/recall-context.js`): an `agent:<id>:`
//! prefix, a trailing `:thread:…` and a trailing `:topic:…` are not part of the chat, `dm` means
//! `direct`, a direct chat belongs to one bot account (`<provider>:<account>:direct:<peer>`) and a group
//! or channel is the same for every account (`<provider>:<group|channel>:<peer>`). The whole key is
//! trimmed and lower-cased the way JavaScript does it, so a stored key and a request compare equal.
//!
//! One thing is stricter than the plugin, which reads only the second segment before the kind word:
//! a key with more than one segment between the provider and the kind word, or with an empty one,
//! names no chat (R-RS2-f). Nothing before the kind word is dropped silently.
//!
//! A card's chat ([`ChatKey`]) and the asking chat ([`RequestChat`]) are different types (R-RS2-p). The
//! first is read from stored text. The second is built only from the request context the host proved,
//! so no free text can stand in for it.
//!
//! ```compile_fail,E0308
//! use plur1bus_engine::recall::origin::{relation, ChatKey, RowOrigin};
//!
//! let claimed = ChatKey::from_session_key("agent:main:telegram:bot:direct:alpha");
//! relation(&RowOrigin::new("", "dm"), &claimed, None);
//! ```
//!
//! The same call with the request type compiles:
//!
//! ```no_run
//! use plur1bus_engine::recall::origin::{relation, RequestChat, RowOrigin};
//!
//! fn ask(asked: &RequestChat) {
//!     relation(&RowOrigin::new("", "dm"), asked, None);
//! }
//! ```
//!
//! What the Harness sends as `chat.id` is the id of the channel adapter (`packages/channels-*/src/channel.ts`).
//! It equals a plugin peer only where both are the same text. Adapters append their thread to it
//! (Telegram `<chat>:<thread>`, Slack `<channel>:<thread_ts>`, Matrix `<room>:<event>`) in a form the
//! plugin does not use, and the bot account is the adapter's bot id, not the host's account name. Such a
//! request is a different chat to this model, never the same one, so a mismatch costs availability and
//! nothing else. The `session:<id>` a Harness turn carries names no chat and is not stored; what a new
//! card stores is [`super::CardOrigin`].

use crate::context::RequestContext;
use crate::text::js::{js_to_lower_case, js_trim};

/// What a chat key names.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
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

    /// The kind of chat a request proves, also where the chat itself cannot be named.
    pub(super) fn proved(request: &RequestContext) -> Self {
        if request.trust() != "proved" {
            return Self::Unknown;
        }
        Self::from_word(request.chat_kind_wire()).unwrap_or_default()
    }
}

/// The chat a stored card names, as far as it can be told.
///
/// Two chats are the same only if kind, provider, account and peer are each equal (R-RS2-q); the key
/// text is for traces and recorded vectors. The account is part of a direct chat only. An unknown chat
/// has no parts, and relations never treat two of them as "the same chat".
#[derive(Clone, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ChatKey {
    kind: ChatKind,
    provider: String,
    account: String,
    peer: String,
    key: String,
}

impl ChatKey {
    /// No chat.
    #[must_use]
    pub fn unknown() -> Self {
        Self::default()
    }

    /// The chat of a plugin session key (R1). Anything that does not name a chat gives
    /// [`Self::unknown`]: empty, no kind word, no peer, or a segment that has no planned place.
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
        // `<provider>:<kind>` or `<provider>:<account>:<kind>`, nothing else (R-RS2-f).
        let account = match parts[1..at] {
            [] => "",
            [account] if !account.is_empty() => account,
            _ => return Self::unknown(),
        };
        if provider.is_empty() || peer.is_empty() {
            return Self::unknown();
        }
        Self::compose(kind, provider, account, &peer)
    }

    fn compose(kind: ChatKind, provider: &str, account: &str, peer: &str) -> Self {
        // Direct chats are per bot account. A group or channel is one chat for every account.
        let (account, key) = if kind == ChatKind::Direct {
            (account, format!("{provider}:{account}:direct:{peer}"))
        } else {
            ("", format!("{provider}:{}:{peer}", kind.as_str()))
        };
        Self {
            kind,
            provider: provider.to_owned(),
            account: account.to_owned(),
            peer: peer.to_owned(),
            key,
        }
    }

    /// The kind of chat.
    #[must_use]
    pub fn kind(&self) -> ChatKind {
        self.kind
    }

    /// The key text; empty for an unknown chat. Never compare chats by it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.key
    }

    /// Whether a chat is named.
    #[must_use]
    pub fn is_known(&self) -> bool {
        self.kind != ChatKind::Unknown
    }

    /// Whether both are direct chats of one peer at one provider, so only the account can tell them apart.
    pub(super) fn same_direct_peer(&self, other: &Self) -> bool {
        self.kind == ChatKind::Direct
            && other.kind == ChatKind::Direct
            && self.provider == other.provider
            && self.peer == other.peer
    }

    /// Whether this chat names a bot account. Only direct chats carry one.
    pub(super) fn has_account(&self) -> bool {
        !self.account.is_empty()
    }
}

/// The chat of the request that is asking. Built only from the proved request context.
///
/// ```compile_fail,E0599
/// use plur1bus_engine::recall::origin::RequestChat;
///
/// let claimed = RequestChat::from_session_key("agent:main:telegram:bot:direct:alpha");
/// ```
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RequestChat {
    chat: ChatKey,
}

impl RequestChat {
    /// The chat of a request, from its proved principal (R1). Only a proved principal names a chat.
    /// An inferred one, a missing channel or chat id, a kind other than `direct`, `dm`, `group`,
    /// `channel`, a provider with a colon, and a direct chat without an account or with a colon in it
    /// give an unknown chat, which no card is the same chat as.
    #[must_use]
    pub fn from_request(request: &RequestContext) -> Self {
        let unknown = Self {
            chat: ChatKey::unknown(),
        };
        let kind = ChatKind::proved(request);
        if kind == ChatKind::Unknown {
            return unknown;
        }
        let text = |value: &str| js_to_lower_case(js_trim(value));
        let (provider, account, peer) = (
            text(request.channel()),
            text(request.account_id()),
            text(request.chat_id()),
        );
        if provider.is_empty() || peer.is_empty() || provider.contains(':') {
            return unknown;
        }
        // The account is part of a direct chat only: without one it is not known whose chat this is
        // (R-RS2-g), and a colon in it would let a key read as another one.
        if kind == ChatKind::Direct && (account.is_empty() || account.contains(':')) {
            return unknown;
        }
        Self {
            chat: ChatKey::compose(kind, &provider, &account, &peer),
        }
    }

    /// The chat of a key as the one that asks, for a forecast and for tests of the relation alone.
    pub(super) fn of(chat: ChatKey) -> Self {
        Self { chat }
    }

    /// A chat of this kind in which no card was made: no provider has an empty name.
    pub(super) fn elsewhere(kind: ChatKind) -> Self {
        Self {
            chat: ChatKey::compose(kind, "", "-", "-"),
        }
    }

    pub(super) fn chat(&self) -> &ChatKey {
        &self.chat
    }

    /// The kind of chat.
    #[must_use]
    pub fn kind(&self) -> ChatKind {
        self.chat.kind
    }

    /// The key text; empty for an unknown chat.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.chat.key
    }

    /// Whether a chat is named.
    #[must_use]
    pub fn is_known(&self) -> bool {
        self.chat.is_known()
    }

    /// Whether this chat may carry an owner proof at all (R8, the structural part only).
    ///
    /// True for a known direct chat that is not the shared command-line surface, which stands for the
    /// host's main session and is never a person's own chat. This is necessary and never sufficient:
    /// the sender must be proved to be the peer and the person the agent's owner (RS2-5). Nothing in
    /// a key, a name or a transport's text proves that.
    #[must_use]
    pub fn owner_direct_eligible(&self) -> bool {
        self.chat.kind == ChatKind::Direct && self.chat.provider != "cli"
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
