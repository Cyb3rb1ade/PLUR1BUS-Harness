//! What a new card holds in the plugin columns about its chat and how private it is (RS2-7a).
use serde::{Deserialize, Serialize};

const SOURCE_HASH: &str = "sourceTextHash";

/// The opaque columns of one new card, next to its `MemoryRow`: where it was made and what of.
///
/// An empty value is what the store writes without a stamp. A plan keeps the stamp as the table took
/// it, so that a later comparison expects the stored row and not what could be computed by then.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct OriginStamp {
    /// `sessionKey`: the chat the card was made in.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) session_key: String,
    /// `sensitivity`: a level.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) sensitivity: String,
    /// `sensitivitySource`: who gave the level.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) sensitivity_source: String,
    /// `sourceTextHash`: the hash of the whole message, on a card that does not hold all of it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) source_text_hash: String,
}

impl OriginStamp {
    /// Whether nothing is known. A plan does not record such a stamp.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// The values by column name.
    pub(crate) fn columns(&self) -> [(&'static str, &str); 4] {
        [
            ("sessionKey", &self.session_key),
            ("sensitivity", &self.sensitivity),
            ("sensitivitySource", &self.sensitivity_source),
            (SOURCE_HASH, &self.source_text_hash),
        ]
    }

    /// The value this stamp has for a column, if it is one of its columns. Most cards hold all of their
    /// message, and what they have for the hash is what any card has.
    pub(crate) fn value(&self, column: &str) -> Option<&str> {
        self.columns()
            .into_iter()
            .filter(|(name, value)| *name != SOURCE_HASH || !value.is_empty())
            .find_map(|(name, value)| (name == column).then_some(value))
    }
}
