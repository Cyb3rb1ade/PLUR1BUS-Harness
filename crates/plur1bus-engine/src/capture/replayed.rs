//! What a repeated turn does with the rows of its earlier, unfinished attempt.
//!
//! Rows exactly as captured are replaced. Every other row stays as it is: somebody has
//! forgotten, archived, replaced or edited it since, or it belongs to somebody else. Its text
//! is then left out, so that the repetition neither revives nor doubles it. One message can
//! be stored in several rows; they are replaced together or not at all.
use super::{chunking::PreparedCapture, output_unicode::external, pipeline::prepare::CaptureItem};
use crate::contract::{MemoryRow, TurnRecord};
use std::collections::HashSet;

/// Whether a planned row still looks as this turn captured it, where no record holds its
/// digest any more. Strict on purpose: a row that stays loses nothing, a row that is
/// replaced loses whatever was done to it.
pub(super) fn looks_as_captured(row: &MemoryRow, turn: &TurnRecord) -> bool {
    let bindings = [
        &row.owner_user_id,
        &row.agent_id,
        &row.workspace_id,
        &row.workspace_key,
    ];
    // Without a run ID the row itself does not say which turn wrote it.
    let run = turn.run_id.as_deref().filter(|run| !run.is_empty());
    bindings.iter().all(|binding| binding.is_empty())
        && run == Some(row.source_turn_id.as_str())
        && row.stored_by == turn.agent_id.as_str()
        && row.scope == "agent-private"
        && row.status == "active"
        && row.epistemic_status != "invalidated"
        && row.updated_at == row.created_at
        && row.importance_status == "pending"
        && row.importance.as_f64() == Some(0.5)
        && turn
            .messages
            .iter()
            .any(|message| message.content.contains(&row.text))
}

/// The planned rows to replace and those that stay, from each row and whether it is as
/// captured. A row that stays keeps the other rows of its message: how the message is cut
/// into rows may come out differently this time, and a text left out below must not have
/// been removed here. The evidence quote is the beginning of the message.
pub(super) fn split(found: Vec<(MemoryRow, bool)>) -> (Vec<MemoryRow>, Vec<MemoryRow>) {
    let stays = found
        .iter()
        .filter(|(_, as_captured)| !as_captured)
        .map(|(row, _)| row.evidence_quote.clone())
        .collect::<HashSet<_>>();
    found
        .into_iter()
        .map(|(row, _)| row)
        .partition(|row| !stays.contains(&row.evidence_quote))
}

/// The texts of a turn without those the kept rows stand for. A kept row that matches none of
/// them (its text was rewritten, or the message is cut differently now) no longer tells which
/// part of its message it was; no part of that message is then written again.
pub(super) fn without_kept(
    items: Vec<PreparedCapture<CaptureItem>>,
    kept: &[MemoryRow],
) -> Vec<PreparedCapture<CaptureItem>> {
    let same_text =
        |prep: &PreparedCapture<CaptureItem>, row: &MemoryRow| external(&prep.text) == row.text;
    let same_message = |prep: &PreparedCapture<CaptureItem>, row: &MemoryRow| {
        external(&prep.item.text.utf16_slice(0, 200)) == row.evidence_quote
    };
    let unmatched = kept
        .iter()
        .filter(|row| !items.iter().any(|prep| same_text(prep, row)))
        .collect::<Vec<_>>();
    items
        .into_iter()
        .filter(|prep| {
            !kept.iter().any(|row| same_text(prep, row))
                && !unmatched.iter().any(|row| same_message(prep, row))
        })
        .collect()
}
