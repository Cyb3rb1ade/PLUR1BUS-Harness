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
//! Adapters append their thread to it (Telegram `<chat>:<thread>`, Slack `<channel>:<thread_ts>`, Matrix
//! `<room>:<event>`) in a form the plugin does not use. The key keeps that text; which keys are one chat is
//! told by fixed rules for each channel ([`super::channels`], RS2-12a), for a stored card and for a request
//! alike. The bot account is the adapter's bot id, not the host's account name: a direct chat under such a
//! name is a different chat to this model, never the same one, so a mismatch costs availability and nothing
//! else. The `session:<id>` a Harness turn carries names no chat and is not stored; what a new card stores
//! is [`super::CardOrigin`].

use super::{
    accounts::{self, ChatAccounts},
    channels,
};
use crate::context::RequestContext;
use crate::text::js::{js_to_lower_case, js_trim};
use std::collections::BTreeSet;

/// What a chat key names.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum ChatKind {
    /// A direct chat with one peer.
    Direct,
    /// A group chat.
    Group,
    /// A channel. The plugin keeps it apart from a group of the same peer. This model does so except on
    /// channels that never give an id twice.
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
/// Two chats are the same only if kind, provider, account and peer are each equal (R-RS2-q), after the
/// rules of the channel took the thread off the peer and, where it gives no id twice, the difference
/// between a group and a channel off the kind. The key text is what was written: it is stored, and it is
/// for traces and recorded vectors. The account is part of a direct chat only. An unknown chat has no
/// parts, and relations never treat two of them as "the same chat".
#[derive(Clone, Debug, Default)]
pub struct ChatKey {
    kind: ChatKind,
    key: String,
    place: Place,
}

/// What makes a chat this one and no other. Everything that compares or sorts chats goes by it.
#[derive(Clone, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
struct Place {
    kind: ChatKind,
    provider: String,
    account: String,
    peer: String,
}

impl PartialEq for ChatKey {
    fn eq(&self, other: &Self) -> bool {
        self.place == other.place
    }
}

impl Eq for ChatKey {}

impl std::hash::Hash for ChatKey {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.place.hash(state);
    }
}

impl Ord for ChatKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.place.cmp(&other.place)
    }
}

impl PartialOrd for ChatKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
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
        let direct = kind == ChatKind::Direct;
        let chat = channels::chat_of(provider, peer);
        let place = Place {
            kind: if !direct && channels::one_id_one_chat(provider, chat) {
                ChatKind::Group
            } else {
                kind
            },
            provider: provider.to_owned(),
            account: if direct { account } else { "" }.to_owned(),
            peer: chat.to_owned(),
        };
        Self {
            kind,
            key: written(kind, provider, account, peer),
            place,
        }
    }

    /// The key of the chat itself, without the thread or topic this one was written with.
    pub(super) fn whole(&self) -> String {
        let Place {
            provider,
            account,
            peer,
            ..
        } = &self.place;
        written(self.kind, provider, account, peer)
    }

    /// Whether this is a direct chat under a name for its account, which no request of the Harness gives.
    pub(super) fn under_account_name(&self) -> bool {
        self.kind == ChatKind::Direct
            && channels::is_account_name(&self.place.provider, &self.place.account)
    }

    /// The account of a direct chat with a person on the channel whose names can stand for a bot: such a
    /// name, or the id of the bot itself.
    pub(crate) fn assignable_account(&self) -> Option<&str> {
        let Place {
            kind,
            provider,
            account,
            peer,
        } = &self.place;
        (*kind == ChatKind::Direct
            && provider == accounts::CHANNEL
            && channels::is_user(provider, peer)
            && (accounts::is_name(account) || accounts::is_bot(account)))
        .then_some(account)
    }

    /// The person of such a chat: its account and the id the channel gave the user.
    pub(super) fn assignable_user(&self) -> Option<(&str, &str)> {
        self.assignable_account()
            .map(|account| (account, self.place.peer.as_str()))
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
            && self.place.provider == other.place.provider
            && self.place.peer == other.place.peer
    }

    /// Whether this chat names a bot account. Only direct chats carry one.
    pub(super) fn has_account(&self) -> bool {
        !self.place.account.is_empty()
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
    /// The names a plugin gave the bot of this direct chat ([`Self::also_under`]).
    account_names: BTreeSet<String>,
}

impl RequestChat {
    /// The chat of a request, from its proved principal (R1). Only a proved principal names a chat.
    /// An inferred one, a missing channel or chat id, a kind other than `direct`, `dm`, `group`,
    /// `channel`, a provider with a colon, and a direct chat without an account or with a colon in it
    /// give an unknown chat, which no card is the same chat as. Only the account of a Matrix bot may have
    /// colons, because it is known how to write them.
    #[must_use]
    pub fn from_request(request: &RequestContext) -> Self {
        let unknown = Self::of(ChatKey::unknown());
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
        let account = match channels::written_account(&provider, &account) {
            Some(account) => account,
            None if kind == ChatKind::Direct => return unknown,
            None => "".into(),
        };
        Self::of(ChatKey::compose(kind, &provider, &account, &peer))
    }

    /// The chat of a key as the one that asks, for a forecast and for tests of the relation alone.
    pub(super) fn of(chat: ChatKey) -> Self {
        Self {
            chat,
            account_names: BTreeSet::new(),
        }
    }

    /// Let this chat also be the one a plugin wrote under a name for the same bot (RS2-12c). Only a
    /// direct chat of the one channel has such names.
    pub(super) fn also_under(&mut self, accounts: &ChatAccounts) {
        let place = &self.chat.place;
        if place.kind == ChatKind::Direct && place.provider == accounts::CHANNEL {
            self.account_names = accounts.names_of(&place.account);
        }
    }

    /// Whether `card` names this chat with a name of its bot. The person it is with has to be the same,
    /// and has to be given by the id the channel gives.
    pub(super) fn is_named_in(&self, card: &ChatKey) -> bool {
        self.account_names.contains(&card.place.account)
            && card.same_direct_peer(&self.chat)
            && channels::is_user(&card.place.provider, &card.place.peer)
    }

    /// A chat of this kind in which no card was made: no provider has an empty name.
    pub(super) fn elsewhere(kind: ChatKind) -> Self {
        Self::of(ChatKey::compose(kind, "", "-", "-"))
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
        self.chat.kind == ChatKind::Direct && self.chat.place.provider != "cli"
    }
}

fn written(kind: ChatKind, provider: &str, account: &str, peer: &str) -> String {
    match kind {
        ChatKind::Direct => format!("{provider}:{account}:direct:{peer}"),
        kind => format!("{provider}:{}:{peer}", kind.as_str()),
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
