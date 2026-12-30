//! Messages that a host offers again from the history of a chat (Ü113).
//!
//! A turn can begin with what was said before, and an earlier turn has stored that. As long as its cards
//! are live, [`super::known_text`] leaves it out. Cards that were forgotten, corrected or archived since
//! are not live, and a long message may be summarized in other words each time: it would come back as a
//! new card. So a message from before the last one of the person is left out if a card of it is there, in
//! whatever state.
//!
//! It is the same message only in the same chat, in the same role and from the same person. What is said
//! now is never looked up, because somebody can say the same thing again and mean it. In doubt a message
//! is stored: a card too many can be forgotten, a message that is lost cannot be found.
use super::{
    chunking::PreparedCapture,
    output_unicode::external,
    pipeline::{prepare::CaptureItem, strip_media_leading},
};
use crate::{
    context::RequestContext,
    contract::{Message, MessageRole, StoreError, TurnRecord},
    neo::turn_batch::MessageMetadata,
    recall::origin::{relation, Relation, RequestChat, RowOrigin},
    store::Store,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashSet;

/// How much later than its card a message can be dated: a host may date it once more when it writes it down.
const SKEW_MS: i64 = 5_000;
/// What a card quotes of its message, in UTF-16 units (`pipeline_row.rs`).
const QUOTE_UNITS: usize = 200;

/// The hash of a whole message that its card has as `sourceTextHash`, where the card does not hold all of it.
pub(super) fn text_hash(message: &CaptureItem) -> String {
    format!("{:x}", Sha256::digest(external(&message.text).as_bytes()))
}

/// A message from the history, and the texts its cards were made with.
struct Told {
    message: CaptureItem,
    /// When it was said last; `None` where the host does not say it.
    at_ms: Option<i64>,
    texts: HashSet<String>,
    /// Whether a card of it has its hash.
    whole: bool,
}

/// The messages of a turn that come from the history.
#[derive(Default)]
pub(super) struct History(Vec<Told>);

impl History {
    /// Those of `messages` that were said before the last message of the person, each time they occur.
    pub(super) fn of(
        turn: &TurnRecord,
        metadata: Option<&[MessageMetadata]>,
        messages: &[CaptureItem],
    ) -> Self {
        let of_person = |message: &Message| message.role == MessageRole::User;
        let last = turn.messages.iter().rposition(of_person);
        let last = last.unwrap_or_default();
        let told = messages.iter().filter_map(|message| {
            let text = external(&message.text);
            let mut at_ms = None;
            for (at, said) in turn.messages.iter().enumerate() {
                if said.role.to_string() != message.role
                    || strip_media_leading(&said.content) != text
                {
                    continue;
                }
                if at >= last {
                    return None;
                }
                let said_at = metadata.and_then(|metadata| metadata.get(at)?.timestamp_ms);
                at_ms = at_ms.max(said_at);
            }
            Some(Told {
                message: message.clone(),
                at_ms,
                texts: HashSet::new(),
                whole: false,
            })
        });
        Self(told.collect())
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Look for the cards of these messages in the table of the agent.
    pub(super) fn look_up(
        mut self,
        store: &Store,
        request: &RequestContext,
    ) -> Result<Self, StoreError> {
        let quotes: Vec<_> = self.0.iter().map(|told| quotes(&told.message)).collect();
        let asked: Vec<_> = quotes.iter().flatten().map(String::as_str).collect();
        let chat = RequestChat::from_request(request);
        for card in store.quoting(&asked)? {
            let text = |name: &str| card[name].as_str().unwrap_or_default();
            let origin = RowOrigin::from_json_row(&card);
            // A plugin does not name the person, but a direct chat has only one.
            let owner = text("ownerUserId");
            let theirs =
                owner == request.owner_user_id || (owner.is_empty() && origin.certainly_direct());
            if !theirs || relation(&origin, &chat, None) != Relation::SameChat {
                continue;
            }
            for (told, quotes) in self.0.iter_mut().zip(&quotes) {
                let made_after = told.at_ms.is_none_or(|at| made_at(&card) + SKEW_MS >= at);
                if made_after
                    && told.message.role == text("sourceMessageRole")
                    && quotes.iter().any(|quote| quote == text("evidenceQuote"))
                {
                    let hash = text("sourceTextHash");
                    told.whole |= !hash.is_empty() && hash == text_hash(&told.message);
                    told.texts.insert(text("text").to_owned());
                }
            }
        }
        Ok(self)
    }

    /// Whether a card has the hash of this message, whatever it says itself.
    pub(super) fn knows(&self, message: &CaptureItem) -> bool {
        self.told(message).is_some_and(|told| told.whole)
    }

    /// Whether a card was made with this text of this message.
    pub(super) fn has(&self, piece: &PreparedCapture<CaptureItem>) -> bool {
        self.told(&piece.item)
            .is_some_and(|told| told.texts.contains(&external(&piece.text)))
    }

    fn told(&self, message: &CaptureItem) -> Option<&Told> {
        self.0
            .iter()
            .find(|told| told.message.role == message.role && told.message.text == message.text)
    }
}

fn made_at(card: &Value) -> i64 {
    let at = card["createdAt"].as_f64().filter(|at| at.is_finite());
    at.map_or(i64::MIN / 2, |at| at as i64)
}

/// How a card can quote a message: without the half of a character at the cut, or with what an earlier plugin
/// wrote for it.
fn quotes(message: &CaptureItem) -> Vec<String> {
    let start = message.text.utf16_slice(0, QUOTE_UNITS);
    let mut quotes = vec![external(&start)];
    let with_half = String::from_utf16_lossy(start.as_utf16_units());
    if quotes[0] != with_half {
        quotes.push(with_half);
    }
    quotes
}
