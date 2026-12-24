//! What a new card holds in the plugin columns about its chat and how private it is (RS2-7a).
use serde::{Deserialize, Serialize};

/// The chat columns of one new card, next to its `MemoryRow`.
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
}

impl OriginStamp {
    /// Whether nothing is known. A plan does not record such a stamp.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// The values by column name.
    pub(crate) fn columns(&self) -> [(&'static str, &str); 3] {
        [
            ("sessionKey", &self.session_key),
            ("sensitivity", &self.sensitivity),
            ("sensitivitySource", &self.sensitivity_source),
        ]
    }

    /// The value this stamp has for a column, if it is one of its columns.
    pub(crate) fn value(&self, column: &str) -> Option<&str> {
        self.columns()
            .into_iter()
            .find_map(|(name, value)| (name == column).then_some(value))
    }
}
