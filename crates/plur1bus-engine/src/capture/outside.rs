//! Whether the agent read texts from outside in a turn: pages of the web, other servers, other agents.
//!
//! What a person says in such a turn stays their card and is found like any other. It only is no evidence
//! for what the agent teaches itself, because it may repeat what the page said.
//!
//! The Core knows more (`#taintedTurns` in its tool dispatcher), but does not hand it over. Here the names
//! of the tools decide. A result the Core left out for its size, a tool the provider ran by itself and a
//! file from elsewhere are not seen, so a card without the mark is one nobody knows this about.
use crate::{contract::MemoryRow, neo::turn_batch::MessageMetadata};

/// The names under which the Core takes every result for untrusted.
const SOURCES: [&str; 3] = ["web.", "mcp.", "peer."];
/// `epistemicStatusReason` of a card from such a turn.
const MARK: &str = "texts from outside in the turn";

/// What a new card says about its turn.
pub(super) fn mark(metadata: Option<&[MessageMetadata]>) -> &'static str {
    let read = |item: &MessageMetadata| {
        let name = item.tool_name.as_deref().unwrap_or_default();
        SOURCES.iter().any(|source| name.starts_with(source))
    };
    if metadata.is_some_and(|items| items.iter().any(read)) {
        MARK
    } else {
        ""
    }
}

/// Whether nobody has checked this card since it was said in such a turn.
pub(crate) fn unchecked(row: &MemoryRow) -> bool {
    row.epistemic_status == "observed" && row.epistemic_status_reason == MARK
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_names_of_the_core_mark_a_turn() {
        let ran = |names: &[Option<&str>]| {
            let items: Vec<_> = names
                .iter()
                .map(|name| MessageMetadata {
                    tool_name: name.map(str::to_owned),
                    ..MessageMetadata::default()
                })
                .collect();
            !mark(Some(&items)).is_empty()
        };
        for name in ["web.fetch", "web.search", "mcp.server.tool", "peer.ask"] {
            assert!(ran(&[None, Some("file.read"), Some(name), None]), "{name}");
        }
        for name in ["file.read", "webhook.list", "memory.web.search", "mcp", ""] {
            assert!(!ran(&[None, Some(name), None]), "{name}");
        }
        assert!(!ran(&[None, None]));
        assert_eq!(mark(None), "");
    }

    /// A card that was confirmed later has a status of its own, and what is said about that is no mark.
    #[test]
    fn a_checked_card_counts_again() {
        let mut row = crate::capture::row_defaults::schema_defaults(vec![]);
        row.epistemic_status = "observed".into();
        assert!(!unchecked(&row));
        row.epistemic_status_reason = MARK.into();
        assert!(unchecked(&row));
        row.epistemic_status = "corroborated".into();
        assert!(!unchecked(&row));
    }
}
