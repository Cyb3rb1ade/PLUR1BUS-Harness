//! How a stored card's chat relates to the asking chat (R2, R9), and the plugin columns it is read from.
//!
//! Plugin 7.29.3 `originRelation` is the reference. Three answers are stricter than the plugin, as
//! rulings R-RS2-c and C5 allow, and each can only move a card away from the same chat:
//!
//! - A request without a known chat is foreign to every card (the plugin does not filter then).
//! - Columns that contradict each other, or are not text, give `unknown`. The plugin's own backfill
//!   (`docs/session-key-backfill.md`) counts `dm` with a group key and `group` with a direct key as an
//!   origin conflict, while `originRelation` ignores `origin` once a key reads.
//! - A key that is present but unreadable never takes the legacy owner shortcut.

use super::chat::{ChatKey, ChatKind};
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
}

/// The `origin` column of a plugin row.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum OriginColumn {
    /// Empty, absent, or a word other than `dm` and `group`.
    #[default]
    Missing,
    Dm,
    Group,
}

/// The provenance columns of one stored row: `sessionKey` and `origin`.
///
/// Read from what a row holds, never written. A native row has neither column filled in yet, so it
/// reads as `unknown` until the storage question (O3) is decided.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RowOrigin {
    chat: ChatKey,
    /// `sessionKey` holds text, readable or not.
    stamped: bool,
    origin: OriginColumn,
    /// A provenance column holds something other than text, or the row is not an object.
    damaged: bool,
}

impl RowOrigin {
    /// From the two column texts. An empty text is an absent column.
    #[must_use]
    pub fn new(session_key: &str, origin: &str) -> Self {
        Self {
            chat: ChatKey::from_session_key(session_key),
            stamped: !js_trim(session_key).is_empty(),
            origin: match js_to_lower_case(origin).as_str() {
                "dm" => OriginColumn::Dm,
                "group" => OriginColumn::Group,
                _ => OriginColumn::Missing,
            },
            damaged: false,
        }
    }

    /// From a row as the store reads it (a JSON object keyed by column name). A column that is
    /// absent or null is missing; one that is not text, or a row that is not an object, is damaged.
    #[must_use]
    pub fn from_json_row(row: &Value) -> Self {
        let Some(row) = row.as_object() else {
            return Self::damaged();
        };
        let column = |name: &str| match row.get(name) {
            None | Some(Value::Null) => Some(""),
            Some(Value::String(text)) => Some(text.as_str()),
            Some(_) => None,
        };
        match (column("sessionKey"), column("origin")) {
            (Some(session_key), Some(origin)) => Self::new(session_key, origin),
            _ => Self::damaged(),
        }
    }

    fn damaged() -> Self {
        Self {
            damaged: true,
            ..Self::default()
        }
    }

    /// Whether the two columns agree on direct versus group. The plugin's backfill allows `dm` with
    /// `direct` and `group` with `group` or `channel`; a missing origin contradicts nothing.
    fn contradicts(&self) -> bool {
        matches!(
            (self.chat.kind(), self.origin),
            (ChatKind::Direct, OriginColumn::Group)
                | (ChatKind::Group | ChatKind::Channel, OriginColumn::Dm)
        )
    }
}

/// The relation of a row to the chat of a request.
///
/// `owner_direct` is the result of a separate owner proof (R8, RS2-5): the request is a direct chat
/// with a proved sender who is the agent's owner. It lets a legacy `dm` row with no key count as this
/// chat and does nothing else. No caller passes `true` before that proof exists.
///
/// The answer restricts; it never grants. The request ACL decides what a request may read, and a
/// relation is only ever applied to a row the ACL has already shown.
#[must_use]
pub fn relation(row: &RowOrigin, request: &ChatKey, owner_direct: bool) -> Relation {
    if row.damaged || row.contradicts() {
        return Relation::Unknown;
    }
    let own = &row.chat;
    if own.is_known() {
        return if request.is_known() && own.as_str() == request.as_str() {
            Relation::SameChat
        } else if own.kind() == ChatKind::Direct {
            Relation::ForeignDirect
        } else if request.kind() == ChatKind::Direct {
            Relation::GroupInDirect
        } else {
            Relation::OtherGroup
        };
    }
    // No readable key: a store from before session keys, or a key of another shape.
    match (row.origin, request.kind()) {
        (OriginColumn::Dm, ChatKind::Direct) if owner_direct && !row.stamped => Relation::SameChat,
        (OriginColumn::Dm, ChatKind::Group | ChatKind::Channel) => Relation::ForeignDirect,
        (OriginColumn::Group, ChatKind::Direct) => Relation::GroupInDirect,
        _ => Relation::Unknown,
    }
}
