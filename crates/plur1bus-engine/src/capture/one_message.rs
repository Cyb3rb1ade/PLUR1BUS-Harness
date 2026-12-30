//! Which cards capture made of one message (A1).
//!
//! A long message is stored as a whole and in pieces. Every card of it carries its run, its role and its
//! beginning (`pipeline_row.rs`), a piece also the group of the pieces. Nothing says which whole a group
//! belongs to. A message no longer than that beginning is told by it alone. Of longer ones two can begin
//! alike in one run, so there the pieces have to be those of the whole.
use super::{
    chunking::{plan_chunks, ChunkLimits},
    output_unicode::external,
};
use crate::{
    contract::MemoryRow, store::tombstone::normalize_content_for_fingerprint as words,
    text::js::JsString,
};
use std::collections::{BTreeMap, HashSet};

/// What a card quotes of its message at most, in UTF-16 units (`pipeline_row.rs`).
const QUOTE_UNITS: usize = 200;

/// Whether a card says which message it is from.
pub(crate) fn has_source(card: &MemoryRow) -> bool {
    !card.source_message_role.is_empty() && !card.evidence_quote.is_empty()
}

/// Whether two cards belong to the same person of the same agent.
pub(crate) fn same_person(one: &MemoryRow, other: &MemoryRow) -> bool {
    one.agent_id == other.agent_id
        && one.stored_by == other.stored_by
        && one.owner_user_id == other.owner_user_id
}

/// Of `rows` those made of the message of `card`, itself among them, in their order and in whatever
/// state they are. None for a card that does not say where it comes from.
pub(crate) fn one_message(card: &MemoryRow, mut rows: Vec<MemoryRow>) -> Vec<MemoryRow> {
    let run = card.source_turn_id.as_str();
    rows.retain(|row| {
        has_source(card)
            && same_person(row, card)
            && row.source_turn_id == run
            && (!run.is_empty() || row.created_at == card.created_at)
            && row.source_message_role == card.source_message_role
            && row.evidence_quote == card.evidence_quote
    });
    // One unit less than the limit: half a surrogate pair at the cut is dropped.
    if card.evidence_quote.encode_utf16().count() < QUOTE_UNITS - 1 {
        return rows;
    }
    let links = links(&rows);
    let mut here = vec![false; rows.len()];
    let start = rows.iter().position(|row| row.id == card.id);
    let mut open: Vec<_> = start.into_iter().collect();
    while let Some(at) = open.pop() {
        if !std::mem::replace(&mut here[at], true) {
            open.extend(links.iter().filter(|link| link.0 == at).map(|link| link.1));
            open.extend(links.iter().filter(|link| link.1 == at).map(|link| link.0));
        }
    }
    let mut here = here.into_iter();
    rows.retain(|_| here.next() == Some(true));
    rows
}

/// Which of the rows certainly are of one message: the versions of a card, the pieces of a group, and a
/// whole with the group that holds its pieces.
fn links(rows: &[MemoryRow]) -> Vec<(usize, usize)> {
    let mut links = Vec::new();
    let mut groups = BTreeMap::<&str, Vec<usize>>::new();
    // What was said is in the oldest version. A corrected card has another text.
    let (mut wholes, mut oldest) = (Vec::new(), HashSet::new());
    for (at, row) in rows.iter().enumerate() {
        match rows.iter().position(|from| from.id == row.previous_version) {
            Some(from) => links.push((at, from)),
            None => {
                oldest.insert(at);
            }
        }
        if !row.chunk_group_id.is_empty() {
            groups.entry(&row.chunk_group_id).or_default().push(at);
        } else if oldest.contains(&at) {
            wholes.push(at);
        }
    }
    for pieces in groups.values() {
        links.extend(pieces.windows(2).map(|two| (two[0], two[1])));
        let said = pieces.iter().filter(|at| oldest.contains(at));
        let said: Vec<_> = said.map(|&at| rows[at].text.as_str()).collect();
        let of = wholes.iter().filter(|&&at| holds(&rows[at].text, &said));
        links.extend(of.map(|&whole| (whole, pieces[0])));
    }
    links
}

/// Whether these are pieces of this message, as capture cuts it. One cut by other rules, as another
/// version of the plugin did, still has its words.
fn holds(whole: &str, pieces: &[&str]) -> bool {
    let cut = plan_chunks(&JsString::from(whole), ChunkLimits::default());
    let cut: HashSet<_> = cut.parts.iter().map(external).collect();
    let said = words(whole);
    let mut pieces = pieces.iter();
    pieces.len() > 0 && pieces.all(|piece| cut.contains(*piece) || said.contains(&words(piece)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::row_defaults::schema_defaults;

    const RUN: &str = "run-a";

    fn row(id: &str, text: &str, message: &str) -> MemoryRow {
        let mut row = schema_defaults(Vec::new());
        row.id = id.into();
        row.text = text.into();
        row.agent_id = "agent".into();
        row.stored_by = "agent".into();
        row.owner_user_id = "person".into();
        row.source_turn_id = RUN.into();
        row.source_message_role = "user".into();
        row.evidence_quote = external(&JsString::from(message).utf16_slice(0, QUOTE_UNITS));
        row.created_at = 1_000.into();
        row
    }
    /// The cards of a message as capture makes them: `<name>` and `<name>-0`, `<name>-1`, …
    fn stored(name: &str, message: &str) -> Vec<MemoryRow> {
        let plan = plan_chunks(&JsString::from(message), ChunkLimits::default());
        let mut rows = vec![row(name, message, message)];
        for (at, part) in plan
            .parts
            .iter()
            .enumerate()
            .filter(|_| plan.parts.len() > 1)
        {
            let mut piece = row(&format!("{name}-{at}"), &external(part), message);
            piece.chunk_group_id = format!("group-{name}");
            rows.push(piece);
        }
        rows
    }
    /// Two of them begin alike for longer than a card quotes.
    fn long(subject: &str) -> String {
        let line = |n: usize| {
            let what = if n < 6 { "shared preface" } else { subject };
            format!(
                "{n}. Fact number {n} of the {what} says the label is {}.",
                n * 7
            )
        };
        (1..=24).map(line).collect::<Vec<_>>().join("\n")
    }
    fn found(card: &str, rows: &[MemoryRow]) -> Vec<String> {
        let card = rows.iter().find(|row| row.id == card);
        let found = card.map(|card| one_message(card, rows.to_vec()));
        found.into_iter().flatten().map(|row| row.id).collect()
    }
    fn ids(rows: &[MemoryRow]) -> Vec<String> {
        rows.iter().map(|row| row.id.clone()).collect()
    }

    #[test]
    fn two_long_messages_of_one_run_that_begin_alike_stay_apart() {
        let (harbor, orchard) = (stored("a", &long("harbor")), stored("b", &long("orchard")));
        assert_eq!(harbor[0].evidence_quote, orchard[0].evidence_quote);
        // More than twenty lines are stored in twenty pieces at most, two lines in one of them.
        assert_eq!(harbor.len(), 13);
        let both = [harbor.clone(), orchard.clone()].concat();
        for (message, name) in [(&harbor, "a"), (&orchard, "b")] {
            for card in message {
                assert_eq!(found(&card.id, &both), ids(message), "{name}");
            }
        }
    }

    #[test]
    fn a_short_message_is_told_by_its_beginning_alone() {
        let message = "The gate is green. The key is under the pot. The dog is kind. Ring twice.";
        let mut rows = stored("a", message);
        let mut reply = row(
            "reply",
            "The gate is green, I noted it.",
            "The gate is green, I noted it.",
        );
        reply.source_message_role = "assistant".into();
        let mut other_person = row("other", message, message);
        other_person.owner_user_id = "somebody else".into();
        let mut other_run = row("later", message, message);
        other_run.source_turn_id = "run-b".into();
        let message = ids(&rows);
        rows.extend([reply, other_person, other_run]);
        assert_eq!(found("a", &rows), message);
        assert_eq!(found("reply", &rows), ["reply"]);
    }

    /// Without a run the moment tells it, and only among cards without one.
    #[test]
    fn a_card_without_a_run_goes_by_the_moment_it_was_written() {
        let message =
            "The gate is green.\n\nThe key is under the pot.\n\nThe dog is kind.\n\nRing twice.";
        let mut rows = stored("a", message);
        rows.extend(stored("b", message));
        for row in &mut rows {
            row.source_turn_id = String::new();
            if row.id.starts_with('b') {
                row.created_at = 2_000.into();
            }
        }
        assert!(rows.len() > 4);
        let first: Vec<_> = ids(&rows)
            .into_iter()
            .filter(|id| id.starts_with('a'))
            .collect();
        assert_eq!(found("a-1", &rows), first);
    }

    #[test]
    fn a_corrected_card_stays_with_its_message() {
        let message = stored("a", &long("harbor"));
        for corrected in ["a", "a-3"] {
            let mut rows = message.clone();
            let mut newer = rows.iter().find(|row| row.id == corrected).cloned();
            for row in newer.iter_mut() {
                row.id = "newer".into();
                row.previous_version = corrected.into();
                row.text = "Something else altogether.".into();
            }
            rows.extend(newer);
            rows.extend(stored("b", &long("orchard")));
            let mut all = ids(&message);
            all.push("newer".into());
            assert_eq!(found("newer", &rows), all, "{corrected}");
            assert_eq!(found("a-1", &rows), all, "{corrected}");
        }
    }

    #[test]
    fn a_card_that_does_not_say_where_it_is_from_has_no_message() {
        let mut rows = stored("a", "The gate is green.");
        rows[0].evidence_quote = String::new();
        rows.push(rows[0].clone());
        assert!(found("a", &rows).is_empty());
    }
}
