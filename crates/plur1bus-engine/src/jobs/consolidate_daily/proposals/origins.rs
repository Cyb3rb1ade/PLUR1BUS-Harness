//! What the columns beside the rows say about two cards: whether one chat made both, and which of them is
//! kept more private (Ü57, Ü96).
use crate::{
    contract::MemoryRow,
    recall::origin::{sensitivity::SensitivityColumns, RowOrigin},
    store::Store,
};
use serde_json::Value;
use std::collections::HashMap;

struct Beside {
    chat: RowOrigin,
    private: SensitivityColumns,
}

/// The cards of one table. A card it does not have is of an unknown chat.
#[derive(Default)]
pub(super) struct Origins {
    /// `None` for a table that cannot say of any card which chat it is from. There nobody asks.
    cards: Option<HashMap<String, Beside>>,
}

impl Origins {
    /// From rows as `store` reads them, with their ids and what it has of the columns.
    pub(super) fn new(store: &Store, rows: &[Value]) -> Self {
        let card = |row: &Value| {
            let beside = Beside {
                chat: RowOrigin::from_json_row(row),
                private: SensitivityColumns::from_json_row(row),
            };
            Some((row["id"].as_str()?.to_owned(), beside))
        };
        let tells = store.arrow_schema().index_of("sessionKey").is_ok();
        Self {
            cards: tells.then(|| rows.iter().filter_map(card).collect()),
        }
    }

    /// Whether one chat certainly made both.
    pub(super) fn same(&self, one: &MemoryRow, other: &MemoryRow) -> bool {
        self.ask(one, other, true, |one, other| {
            one.chat.same_chat(&other.chat)
        })
    }

    /// Whether two chats certainly made them.
    pub(super) fn apart(&self, one: &MemoryRow, other: &MemoryRow) -> bool {
        self.ask(one, other, false, |one, other| {
            one.chat.other_chat(&other.chat)
        })
    }

    /// Whether `kept` is kept at least as private as `gone`.
    pub(super) fn covers(&self, kept: &MemoryRow, gone: &MemoryRow) -> bool {
        self.ask(kept, gone, true, |kept, gone| {
            kept.private.covers(gone.private)
        })
    }

    /// Whether it is certain which chat made the card.
    pub(super) fn knows(&self, card: &MemoryRow) -> bool {
        self.cards.is_some() && self.same(card, card)
    }

    fn ask(
        &self,
        one: &MemoryRow,
        other: &MemoryRow,
        silent: bool,
        answer: impl Fn(&Beside, &Beside) -> bool,
    ) -> bool {
        self.cards.as_ref().map_or(silent, |cards| {
            let both = cards.get(&one.id).zip(cards.get(&other.id));
            both.is_some_and(|(one, other)| answer(one, other))
        })
    }

    /// Cards of these chats, by id. An empty chat is an unknown one.
    #[cfg(test)]
    pub(super) fn of(cards: &[(&str, &str)]) -> Self {
        let beside = |chat: &str| Beside {
            chat: RowOrigin::new(chat, ""),
            private: SensitivityColumns::default(),
        };
        let cards = cards.iter();
        Self {
            cards: Some(
                cards
                    .map(|(id, chat)| ((*id).to_owned(), beside(chat)))
                    .collect(),
            ),
        }
    }
}
