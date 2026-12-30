//! How a stored card's chat relates to the asking chat (R2, R9), and the plugin columns it is read from.
//!
//! Plugin 7.29.3 `originRelation` is the reference. Where the Harness answers differently it answers
//! more strictly ([`Relation::stricter`] is the one place that says what that means):
//!
//! - A request without a known chat is foreign to every card (the plugin does not filter then).
//! - Columns that contradict each other give the strictest of what either column says, at least
//!   `unknown` (R-RS2-h). The plugin's own backfill (`docs/session-key-backfill.md`) counts `dm` with a
//!   group key and `group` with a direct key as an origin conflict, while `originRelation` ignores
//!   `origin` once a key reads.
//! - An `origin` word that is neither `dm` nor `group`, a column that is not text and a key that is
//!   present but unreadable are never milder than `unknown` (R-RS2-o, R-RS2-f).
//! - A direct chat without a bot account is never the same chat (R-RS2-g).
//!
//! The owner's own direct chat is a proof, not a flag (R-RS2-i). Nothing outside the origin model
//! can build one:
//!
//! ```compile_fail,E0624
//! use plur1bus_engine::recall::origin::{OwnerDirect, RequestChat};
//!
//! fn forge(asked: &RequestChat) -> Option<OwnerDirect> {
//!     OwnerDirect::for_proved_owner(asked)
//! }
//! ```
//!
//! ```compile_fail,E0308
//! use plur1bus_engine::recall::origin::{relation, RequestChat, RowOrigin};
//!
//! fn claim(asked: &RequestChat) {
//!     relation(&RowOrigin::new("", "dm"), asked, true);
//! }
//! ```

use super::chat::{ChatKey, ChatKind, RequestChat};
use crate::text::js::{js_to_lower_case, js_trim};
use serde_json::Value;

/// How a card's chat relates to the chat of the request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Relation {
    /// The card was made in this chat.
    SameChat,
    /// A group or channel card, read in a direct chat.
    GroupInDirect,
    /// A group or channel card, read in another group or channel, or with no known chat.
    OtherGroup,
    /// A direct-chat card, read elsewhere.
    ForeignDirect,
    /// Origin missing, unreadable or contradictory. Never the same chat.
    Unknown,
}

impl Relation {
    /// The plugin's name for the relation, for traces and recorded vectors.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SameChat => "sameChat",
            Self::GroupInDirect => "groupInDirect",
            Self::OtherGroup => "otherGroup",
            Self::ForeignDirect => "foreignDirect",
            Self::Unknown => "unknown",
        }
    }

    /// Where the relation stands from mildest to strictest, after the R7 weights: same chat 1,
    /// group in direct 0.85, other group and unknown 0.5, foreign direct 0.35. `unknown` stands above
    /// `otherGroup` at equal weight because it also says that the origin is in doubt.
    fn strictness(self) -> u8 {
        match self {
            Self::SameChat => 0,
            Self::GroupInDirect => 1,
            Self::OtherGroup => 2,
            Self::Unknown => 3,
            Self::ForeignDirect => 4,
        }
    }

    /// The stricter of two answers about one card.
    #[must_use]
    pub fn stricter(self, other: Self) -> Self {
        if other.strictness() > self.strictness() {
            other
        } else {
            self
        }
    }
}

/// Proof that the asking chat is the agent owner's own direct chat (R8).
///
/// Only code of the origin model can build one, and nothing does yet: where the owner is read from is
/// open (O2, RS2-5). A proof is bound to the chat it was made for and counts for no other.
#[derive(Debug)]
pub struct OwnerDirect {
    chat: RequestChat,
}

impl OwnerDirect {
    /// The one way in. The caller has proved that the sender is the peer and the agent's owner. A chat
    /// that cannot be a person's own direct chat (group, channel, unknown, `cli`) gets no proof.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "RS2-5 calls this once the owner port (V5) exists")
    )]
    pub(super) fn for_proved_owner(request: &RequestChat) -> Option<Self> {
        request.owner_direct_eligible().then(|| Self {
            chat: request.clone(),
        })
    }
}

/// The `origin` column of a plugin row.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum OriginColumn {
    /// Empty or absent.
    #[default]
    Missing,
    Dm,
    Group,
    /// Something is there and it is neither word: other text, or not text at all.
    Unreadable,
}

/// The provenance columns of one stored row: `sessionKey` and `origin`.
///
/// Read from what a row holds. A row of a table without plugin columns has no `sessionKey`, so it reads
/// as `unknown`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RowOrigin {
    chat: ChatKey,
    /// `sessionKey` holds something, readable or not.
    stamped: bool,
    origin: OriginColumn,
}

impl RowOrigin {
    /// From the two column texts. A blank text is an absent column.
    #[must_use]
    pub fn new(session_key: &str, origin: &str) -> Self {
        Self {
            chat: ChatKey::from_session_key(session_key),
            stamped: !js_trim(session_key).is_empty(),
            origin: match js_to_lower_case(js_trim(origin)).as_str() {
                "" => OriginColumn::Missing,
                "dm" => OriginColumn::Dm,
                "group" => OriginColumn::Group,
                _ => OriginColumn::Unreadable,
            },
        }
    }

    /// From a row as the store reads it (a JSON object keyed by column name). A column that is absent
    /// or null is missing; one that is not text is unreadable, and so are both of a row that is not an
    /// object. What the other column says still counts.
    #[must_use]
    pub fn from_json_row(row: &Value) -> Self {
        let Some(row) = row.as_object() else {
            return Self {
                chat: ChatKey::unknown(),
                stamped: true,
                origin: OriginColumn::Unreadable,
            };
        };
        let column = |name: &str| match row.get(name) {
            None | Some(Value::Null) => Some(""),
            Some(Value::String(text)) => Some(text.as_str()),
            Some(_) => None,
        };
        let (session_key, origin) = (column("sessionKey"), column("origin"));
        let mut read = Self::new(session_key.unwrap_or(""), origin.unwrap_or(""));
        if session_key.is_none() {
            read.stamped = true;
        }
        if origin.is_none() {
            read.origin = OriginColumn::Unreadable;
        }
        read
    }

    /// Whether both rows were certainly made in one chat, as strict as [`relation`]: a chat that is not
    /// known, contradicted or without its bot account is the same as no other.
    pub(crate) fn same_chat(&self, other: &Self) -> bool {
        self.certain() && other.certain() && one_chat(&self.chat, &other.chat)
    }

    /// The chat the row was certainly made in.
    pub(super) fn certain_chat(&self) -> Option<&ChatKey> {
        self.certain().then_some(&self.chat)
    }

    /// Whether it is certain which chat the row was made in.
    fn certain(&self) -> bool {
        self.chat.is_known()
            && !self.contradicts()
            && self.origin != OriginColumn::Unreadable
            && (self.chat.kind() != ChatKind::Direct || self.chat.has_account())
    }

    /// Whether the row was certainly made in a direct chat, which one person has with the agent.
    pub(crate) fn certainly_direct(&self) -> bool {
        self.certain() && self.chat.kind() == ChatKind::Direct
    }

    /// Whether the row says that it was made in a group or a channel. A key that can be read decides.
    pub(crate) fn in_group(&self) -> bool {
        match self.chat.kind() {
            ChatKind::Group | ChatKind::Channel => true,
            ChatKind::Direct => false,
            ChatKind::Unknown => self.origin == OriginColumn::Group,
        }
    }

    /// Whether it certainly was, and in which one.
    pub(crate) fn certainly_in_group(&self) -> bool {
        self.certain() && self.in_group()
    }

    /// Whether the two columns disagree on direct versus group. The plugin's backfill allows `dm` with
    /// `direct` and `group` with `group` or `channel`; a missing origin contradicts nothing.
    fn contradicts(&self) -> bool {
        matches!(
            (self.chat.kind(), self.origin),
            (ChatKind::Direct, OriginColumn::Group)
                | (ChatKind::Group | ChatKind::Channel, OriginColumn::Dm)
        )
    }
}

/// Whether two known chats are one. Every rule asks here: what a chat reads and changes ([`relation`]),
/// which proposals it knows, which texts are stored twice ([`elsewhere`]) and which cards may become one
/// ([`RowOrigin::same_chat`]).
///
/// Open with the owner: whether the direct chats of one person, such as the terminal and Telegram, are
/// one chat. Until that is decided they are two, also for two agents of the same person. The answer
/// changes this function. The keys do not name the person, so a yes has to bring the proof of that along.
fn one_chat(own: &ChatKey, other: &ChatKey) -> bool {
    own == other
}

/// Whether a card was certainly made in another chat than the one that asks, for storing a text
/// (RS2-7d). An unknown chat never is another one. What is one chat, [`asked_from`] decides.
pub(crate) fn elsewhere(row: &RowOrigin, request: &RequestChat) -> bool {
    row.certain() && request.is_known() && !asked_from(&row.chat, request)
}

/// Whether the request is asked from the chat of a card: [`one_chat`], or the same direct chat under a
/// name a person has said stands for this bot (RS2-12c). Two cards are never compared by such names.
fn asked_from(card: &ChatKey, request: &RequestChat) -> bool {
    one_chat(card, request.chat()) || request.is_named_in(card)
}

/// What a readable key says on its own (R2).
fn by_key(own: &ChatKey, request: &RequestChat) -> Relation {
    let asked = request.chat();
    if own.kind() == ChatKind::Direct {
        // Whose chat it is cannot be told when either side has no account (R-RS2-g).
        if own.same_direct_peer(asked) && !(own.has_account() && asked.has_account()) {
            Relation::Unknown
        } else if asked_from(own, request) {
            Relation::SameChat
        } else {
            Relation::ForeignDirect
        }
    } else if asked_from(own, request) {
        Relation::SameChat
    } else if asked.kind() == ChatKind::Direct {
        Relation::GroupInDirect
    } else {
        Relation::OtherGroup
    }
}

/// What the `origin` column says on its own, without an owner proof (R9).
fn by_origin(origin: OriginColumn, asked: ChatKind) -> Relation {
    match (origin, asked) {
        (OriginColumn::Dm, ChatKind::Group | ChatKind::Channel) => Relation::ForeignDirect,
        (OriginColumn::Group, ChatKind::Direct) => Relation::GroupInDirect,
        _ => Relation::Unknown,
    }
}

/// The relation of a row to the chat of a request.
///
/// `owner` is the result of a separate owner proof (R8, RS2-5). It lets a legacy `dm` row with no key
/// count as this chat and does nothing else.
///
/// The answer restricts; it never grants. The request ACL decides what a request may read, and a
/// relation is only ever applied to a row the ACL has already shown.
#[must_use]
pub fn relation(row: &RowOrigin, request: &RequestChat, owner: Option<&OwnerDirect>) -> Relation {
    let asked = request.chat();
    let column = by_origin(row.origin, asked.kind());
    if row.chat.is_known() {
        let key = by_key(&row.chat, request);
        return if row.contradicts() {
            key.stricter(column).stricter(Relation::Unknown)
        } else if row.origin == OriginColumn::Unreadable {
            key.stricter(Relation::Unknown)
        } else {
            key
        };
    }
    // A key that is there but cannot be read is a doubt of its own.
    if row.stamped {
        return column.stricter(Relation::Unknown);
    }
    // No key at all: a store from before session keys.
    let proved = owner.is_some_and(|proof| proof.chat == *request);
    if proved && row.origin == OriginColumn::Dm && asked.kind() == ChatKind::Direct {
        Relation::SameChat
    } else {
        column
    }
}
