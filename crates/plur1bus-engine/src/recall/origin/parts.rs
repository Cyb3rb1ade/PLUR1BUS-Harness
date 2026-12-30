//! A message that is stored whole and in parts.
//!
//! Capture stores a long message twice: as one card, and in parts that are cards of their own. Each has a
//! judgment of its own, and the whole holds the text of every part. So the whole may leave its chat only if
//! each of its parts may. Otherwise another chat would read in the whole what the part does not tell it. That
//! goes for a part nobody has judged as well, however harmless the whole was found. The parts that may be read
//! stay. Nothing here lets a card out.
//!
//! A card with a `chunkGroupId` is a part. The turn it was stored in (`sourceTurnId`) says of which message,
//! and where a card has no turn, the id the channel gave the message (`sourceMessageId`, only in tables of a
//! plugin). Question and answer have one turn, so a card that names another role is part of another message.
//! Two messages of one role cannot be told apart, and a part counts for both. No text is compared: parts are
//! cut without their list marks, and a search for one in the whole could miss it.

use serde_json::Value;

/// A message, by where it was stored from and who said it.
#[derive(Clone, Debug)]
pub(super) struct Message {
    pub turn: String,
    pub id: String,
    role: String,
}

impl Message {
    /// The message this version holds as a whole. `None` for a part, and where nothing says which one it is.
    pub(super) fn whole(version: &Value) -> Option<Self> {
        let text = |column: &str| text(version, column).to_owned();
        let message = Self {
            turn: text("sourceTurnId"),
            id: text("sourceMessageId"),
            role: text("sourceMessageRole"),
        };
        let known = !message.turn.is_empty() || !message.id.is_empty();
        (known && !is_part(version)).then_some(message)
    }

    /// Whether this version was cut from the message.
    pub(super) fn has(&self, version: &Value) -> bool {
        let [turn, id, role] = ["sourceTurnId", "sourceMessageId", "sourceMessageRole"]
            .map(|name| text(version, name));
        let same_message = if self.turn.is_empty() || turn.is_empty() {
            !id.is_empty() && id == self.id
        } else {
            turn == self.turn
        };
        is_part(version)
            && same_message
            && (role == self.role || role.is_empty() || self.role.is_empty())
    }
}

fn is_part(version: &Value) -> bool {
    !text(version, "chunkGroupId").is_empty()
}

fn text<'a>(version: &'a Value, column: &str) -> &'a str {
    version[column].as_str().unwrap_or_default()
}
