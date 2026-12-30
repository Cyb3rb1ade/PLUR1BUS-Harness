//! The proof that the asking chat is the one in which the owner of an agent writes to it (RS2-5).
//!
//! A card from before session keys says only that it was made in some direct chat (`dm`). The plugin counts
//! it as one of the direct chat of the agent's owner. That takes a proof, and it is a value and never a
//! flag, a name or a text (R-RS2-i). There is one way to it, [`OwnerDirect::ask`], and all of this has to
//! hold:
//!
//! - the host proved the request, and a person writes, not a job;
//! - the chat is a direct one with a known bot account, and not the terminal, which is the main session of the
//!   host and nobody's own chat;
//! - whoever writes is the one the chat is with. The engine does not get the id of the sender. It needs none
//!   where the channel names a direct chat by the person it is with (`channels::names_person`). Discord,
//!   Slack, Matrix and e-mail name a room or a thread, which leaves open who is in it, so there is no proof
//!   there, whoever asks;
//! - the host names the owner of this very agent, and it is the person who asks.
//!
//! Everything else is a no, also a host that cannot say. The proof is bound to the chat it was made for.
//!
//! Nothing outside the origin model can build one:
//!
//! ```compile_fail,E0624
//! use plur1bus_engine::{context::RequestContext, recall::origin::{OwnerDirect, RequestChat}};
//!
//! fn forge(request: &RequestContext, asked: &RequestChat) -> Option<OwnerDirect> {
//!     OwnerDirect::ask(request, asked, || Some(request.owner_user_id.clone()))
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

use super::RequestChat;
use crate::context::{is_user_principal, RequestContext};

/// Proof that the asking chat is the agent owner's own direct chat.
#[derive(Debug)]
pub struct OwnerDirect {
    chat: RequestChat,
    /// The principal of the owner.
    person: String,
}

impl OwnerDirect {
    /// The proof for the chat of `request`. `owner` answers with the principal of the one person the host names
    /// as the owner of the agent of this request. It is asked last, and only if all the rest is proved.
    pub(super) fn ask(
        request: &RequestContext,
        chat: &RequestChat,
        owner: impl FnOnce() -> Option<String>,
    ) -> Option<Self> {
        let person = &request.owner_user_id;
        let could_be = request.trust() == "proved"
            && request.origin_wire() == "user"
            && !request.background()
            && person.starts_with("user:v2:")
            && is_user_principal(person)
            && chat.chat() == RequestChat::from_request(request).chat()
            && chat.owner_direct_eligible();
        (could_be && owner().as_ref() == Some(person)).then(|| Self {
            chat: chat.clone(),
            person: person.clone(),
        })
    }

    /// A proof as if everything had been asked, for tests of the relation alone.
    #[cfg(test)]
    pub(super) fn given(chat: &RequestChat) -> Self {
        Self {
            chat: chat.clone(),
            person: String::new(),
        }
    }

    /// Whether the proof counts in this chat for a card that names `person`. A card that names nobody may be
    /// the owner's, one that names somebody else is not.
    pub(super) fn covers(&self, chat: &RequestChat, person: &str) -> bool {
        self.chat == *chat && (person.is_empty() || person == self.person)
    }
}
