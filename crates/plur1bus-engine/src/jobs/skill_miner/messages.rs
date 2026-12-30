//! Where a card comes from, and which cards were said in one message.
//!
//! Capture stores a long message as a whole and in pieces, and one turn can leave several cards. However
//! many there are, the person said it once, so together they are one piece of evidence.
use super::evidence::root;
use crate::{
    contract::{MemoryRow, StoreError},
    recall::origin::{sensitivity::SensitivityColumns, RowOrigin},
    store::Store,
};
use std::collections::{
    hash_map::{Entry, HashMap},
    HashSet,
};

/// What the table says about a card beside the card itself. The default is a card nothing is known about.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Said {
    /// It was certainly made in a direct chat.
    pub direct: bool,
    /// It holds a level that something made from it has to keep.
    pub confidential: bool,
    /// The message, where a plugin noted it.
    pub message: String,
}

/// For each of the cards what its table says, in the order of `rows`.
pub(super) fn said(store: &Store, rows: &[MemoryRow]) -> Result<Vec<Said>, StoreError> {
    let ids: Vec<_> = rows.iter().map(|row| row.id.as_str()).collect();
    let mut known = HashMap::new();
    let mut doubled = HashSet::new();
    for version in store.said_in(&ids)? {
        let id = version["id"].as_str().ok_or(StoreError::Corrupt)?;
        let said = Said {
            direct: RowOrigin::from_json_row(&version).certainly_direct(),
            confidential: SensitivityColumns::from_json_row(&version).strict(),
            message: version["sourceMessageId"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        };
        if known.insert(id.to_owned(), said).is_some() {
            doubled.insert(id.to_owned());
        }
    }
    // Of two rows with one ID nobody knows which one was read.
    known.retain(|id, _| !doubled.contains(id));
    Ok(rows
        .iter()
        .map(|row| known.remove(&row.id).unwrap_or_default())
        .collect())
}

/// For each card the number of its message. Cards of one message have the same number, also where only a
/// third one connects them. A card that names no message stands for itself.
pub(super) fn messages(rows: &[MemoryRow], said: &[Said]) -> Vec<usize> {
    let mut parents: Vec<_> = (0..rows.len()).collect();
    let mut first = HashMap::new();
    for (index, (row, said)) in rows.iter().zip(said).enumerate() {
        for name in [
            ("message", said.message.trim()),
            ("turn", row.source_turn_id.trim()),
            ("pieces", row.chunk_group_id.trim()),
        ] {
            if name.1.is_empty() {
                continue;
            }
            match first.entry(name) {
                Entry::Vacant(entry) => {
                    entry.insert(index);
                }
                Entry::Occupied(entry) => {
                    let earlier = root(&mut parents, *entry.get());
                    let own = root(&mut parents, index);
                    parents[own] = earlier;
                }
            }
        }
    }
    (0..rows.len())
        .map(|index| root(&mut parents, index))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(message: &str, turn: &str, pieces: &str) -> (MemoryRow, Said) {
        let mut row = crate::capture::row_defaults::schema_defaults(vec![]);
        row.source_turn_id = turn.into();
        row.chunk_group_id = pieces.into();
        let said = Said {
            message: message.into(),
            ..Said::default()
        };
        (row, said)
    }

    fn numbers(cards: &[(MemoryRow, Said)]) -> Vec<usize> {
        let (rows, said): (Vec<_>, Vec<_>) = cards.iter().cloned().unzip();
        messages(&rows, &said)
    }

    /// Each of the three names is enough by itself, and a name counts among its own kind only.
    #[test]
    fn cards_of_one_message_have_one_number() {
        for (a, b, same) in [
            (card("m", "", ""), card("m", "", ""), true),
            (card("", "t", ""), card("", "t", ""), true),
            (card("", "", "p"), card("", "", "p"), true),
            (card("m", "t1", "p1"), card("m", "t2", "p2"), true),
            (card("x", "", ""), card("", "x", ""), false),
            (card("", "t1", ""), card("", "t2", ""), false),
            (card("", "", ""), card("", "", ""), false),
            (card(" ", " ", " "), card(" ", " ", " "), false),
        ] {
            let found = numbers(&[a, b]);
            assert_eq!(found[0] == found[1], same, "{found:?}");
        }
    }

    /// The whole text names the turn alone, and an old piece its pieces alone.
    #[test]
    fn a_third_card_connects_two() {
        let cards = [
            card("", "t", ""),
            card("", "", "p"),
            card("", "other", ""),
            card("", "t", "p"),
        ];
        let found = numbers(&cards);
        assert_eq!(found[0], found[1]);
        assert_eq!(found[0], found[3]);
        assert_ne!(found[0], found[2]);
    }
}
