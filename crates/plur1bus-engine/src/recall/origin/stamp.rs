//! What a new card stores about where it was made (RS2-7a).
//!
//! Everything comes from the proved request. The session key a caller sends with a turn is free text
//! and is not read. An inferred request names no chat: its cards get no origin at all, which the read
//! check answers with `unknown`.
//!
//! The stored key is checked by reading it back: only a key that [`relation`] calls the same chat is
//! written. A peer that ends in `:thread:…` or `:topic:…`, for example, would read as another chat, so
//! its cards keep the kind of chat and no key.

use super::{
    chat::{ChatKey, ChatKind, RequestChat},
    relation::{relation, Relation, RowOrigin},
    sensitivity,
};
use crate::{
    context::RequestContext,
    store::{origin_stamp::OriginStamp, Store},
    text::js::js_to_lower_case,
};

/// Where the cards of one request come from. Built only from the proved request context.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CardOrigin {
    kind: ChatKind,
    session_key: String,
}

impl CardOrigin {
    /// The origin of every card this request makes.
    #[must_use]
    pub fn of(request: &RequestContext) -> Self {
        let kind = ChatKind::proved(request);
        let chat = RequestChat::from_request(request);
        // As the host writes it: with the agent in front, which every reader strips.
        let agent = js_to_lower_case(request.agent_id.as_str());
        let key = format!("agent:{agent}:{}", chat.as_str());
        let read = RowOrigin::new(&key, origin_word(kind));
        let session_key = match relation(&read, &chat, None) {
            Relation::SameChat => key,
            _ => String::new(),
        };
        Self { kind, session_key }
    }

    /// The `origin` column: `dm`, `group` for a group or a channel, empty for an unproved request.
    #[must_use]
    pub fn word(&self) -> &'static str {
        origin_word(self.kind)
    }

    /// The kind of chat for a row that is no card. `None` when the host proved none.
    pub(crate) fn chat_kind(&self) -> Option<&'static str> {
        (self.kind != ChatKind::Unknown).then(|| self.kind.as_str())
    }

    /// The key of the chat as its cards store it; empty where the chat is not known.
    pub(crate) fn session_key(&self) -> &str {
        &self.session_key
    }

    /// The key as it is stored for the chat itself, without a thread. `None` where the chat is not known.
    pub(crate) fn whole_chat(&self) -> Option<String> {
        let chat = ChatKey::from_session_key(&self.session_key);
        let agent = self.session_key.strip_suffix(chat.as_str())?;
        chat.is_known().then(|| format!("{agent}{}", chat.whole()))
    }

    /// The other columns for a card with this text, as far as the table has them.
    ///
    /// The level is that of the plugin's rules and stored under their name, as the plugin does at its
    /// own capture. No card may leave its chat on their word.
    pub(crate) fn stamp(&self, store: &Store, text: &str) -> OriginStamp {
        let schema = store.arrow_schema();
        let has = |name: &str| schema.index_of(name).is_ok();
        let mut stamp = OriginStamp::default();
        if self.kind == ChatKind::Unknown {
            return stamp;
        }
        if has("sessionKey") {
            stamp.session_key.clone_from(&self.session_key);
        }
        if has("sensitivity") {
            stamp.sensitivity = sensitivity::rule_word(text).into();
        }
        if has("sensitivitySource") {
            stamp.sensitivity_source = "rules".into();
        }
        stamp
    }
}

fn origin_word(kind: ChatKind) -> &'static str {
    match kind {
        ChatKind::Direct => "dm",
        ChatKind::Group | ChatKind::Channel => "group",
        ChatKind::Unknown => "",
    }
}
