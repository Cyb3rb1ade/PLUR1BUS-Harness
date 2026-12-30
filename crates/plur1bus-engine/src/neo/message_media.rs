//! The media that came with the message of a card (Ü103). A host puts a marker with the ID of a medium
//! before the text. The card leaves it out, the turn keeps it.
use super::{
    forgotten_source::ForgottenSources,
    merged_order::{field, string},
};
use crate::{
    capture::speaker::media_ids,
    contract::{Cancel, EngineError, MemoryRow},
};
use std::time::{Duration, Instant};

/// What is left of a message is looked for after the deletion, and the caller waits.
const TIME: Duration = Duration::from_secs(5);

impl ForgottenSources {
    /// The IDs of the media in the turns these cards came from, in the order of the journals.
    pub(crate) fn media(
        &self,
        cards: &[MemoryRow],
        agent: &str,
        workspace_key: &str,
    ) -> Result<Vec<String>, EngineError> {
        let cancel = Cancel::with_deadline(Instant::now() + TIME);
        // A read that the replacement of a journal hits fails once.
        let (found, journals) = self
            .find(cards, agent, workspace_key, &cancel)
            .or_else(|_| self.find(cards, agent, workspace_key, &cancel))?;
        let mut media = Vec::new();
        for turns in &journals {
            for (id, turn) in turns.ids().zip(turns.rows.iter()) {
                if found.turns.contains(id) {
                    let content = field(turn, "content").map(string).unwrap_or_default();
                    media.extend(media_ids(&content)?);
                }
            }
        }
        Ok(media)
    }
}
