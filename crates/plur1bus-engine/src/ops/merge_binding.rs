//! Whether two cards may become one, and what the new card keeps of them (RS2-7c).
//!
//! Only cards of one chat are merged. A chat nobody knows is never the same as another one, so two cards
//! without a chat do not merge either: in the engine's own tables that holds for every card from before
//! the origin columns (NULL). This replaces the part of R-Ü9-6 in which two empty bindings agreed
//! (R-RS27-2). It holds in every mode of the origin check, `shadow` included, because a merged text
//! cannot be taken apart again. A refusal writes nothing.
//!
//! A table without any origin column says nothing about any of its cards; merges there go on as before.
//!
//! An operation whose receipt is already there is finished, whatever the cards say by now: an open one
//! blocks every later merge, and receipts from before this rule were never asked. Its card names a chat
//! only if both sources certainly share it.
use crate::{
    context::RequestContext,
    contract::{EngineError, StoreError},
    recall::origin::{relation, sensitivity::SensitivityColumns, Relation, RequestChat, RowOrigin},
    store::{
        lance::{MergeColumns, MERGE_BINDING_MISMATCH},
        Store,
    },
};

fn refusal() -> EngineError {
    EngineError::NotAvailable {
        reason: MERGE_BINDING_MISMATCH.into(),
    }
}

fn origin(card: &MergeColumns) -> RowOrigin {
    RowOrigin::new(&card.session_key, &card.origin)
}

/// The columns of the card made from two stored ones. `None` on a table without origin columns.
pub(super) fn of_cards(
    store: &Store,
    existing: &str,
    new: &str,
    resumed: bool,
) -> Result<Option<MergeColumns>, EngineError> {
    let cards = match store.merge_columns(&[existing, new]) {
        Ok(None) => return Ok(None),
        Ok(Some(cards)) => cards,
        // One of them lies in another table, which nobody asks here. Its level is not known either.
        Err(StoreError::InvalidInput) if resumed => {
            return Ok(Some(MergeColumns {
                sensitivity: "confidential".into(),
                ..MergeColumns::default()
            }))
        }
        Err(StoreError::InvalidInput) => return Err(refusal()),
        Err(error) => return Err(error.into()),
    };
    let agreed = matches!(cards.as_slice(), [one, other]
        if one.addressed_to_agent == other.addressed_to_agent
            && origin(one).same_chat(&origin(other)));
    successor(&cards, agreed, resumed).map(Some)
}

/// The columns of the card made from a stored one and a fact of this request, which is stored with the
/// `origin` word `word`. `None` on a table without origin columns.
pub(super) fn with_fact(
    store: &Store,
    source: &str,
    request: &RequestContext,
    word: Option<&str>,
    resumed: bool,
) -> Result<Option<MergeColumns>, EngineError> {
    let cards = match store.merge_columns(&[source]) {
        Ok(None) => return Ok(None),
        Ok(Some(cards)) => cards,
        Err(StoreError::InvalidInput) => return Err(refusal()),
        Err(error) => return Err(error.into()),
    };
    let chat = RequestChat::from_request(request);
    let agreed = cards.iter().all(|card| {
        takes_fact(card, request)
            && word.is_none_or(|word| here(&RowOrigin::new(&card.session_key, word), &chat))
    });
    successor(&cards, agreed, resumed).map(Some)
}

fn here(row: &RowOrigin, chat: &RequestChat) -> bool {
    relation(row, chat, None) == Relation::SameChat
}

/// Whether a fact of this request may be folded into the card. A captured fact is addressed to nobody in
/// particular.
pub(super) fn takes_fact(card: &MergeColumns, request: &RequestContext) -> bool {
    let chat = RequestChat::from_request(request);
    card.addressed_to_agent.is_empty() && here(&origin(card), &chat)
}

fn successor(
    cards: &[MergeColumns],
    agreed: bool,
    resumed: bool,
) -> Result<MergeColumns, EngineError> {
    if !agreed && !resumed {
        return Err(refusal());
    }
    let mut next = MergeColumns::default();
    if let Some(card) = cards.first().filter(|_| agreed) {
        next.session_key.clone_from(&card.session_key);
        next.addressed_to_agent.clone_from(&card.addressed_to_agent);
    }
    // A milder level is a judgment about another text; none at all is stricter than that. What somebody
    // found confidential goes before a suspicion, which a judgment of the new card may end (Ü93).
    let strict = |certain: bool| {
        cards.iter().find(|card| {
            let level = SensitivityColumns::new(&card.sensitivity, &card.sensitivity_source);
            level.strict() && !(certain && level.presumed())
        })
    };
    if let Some(card) = strict(true).or_else(|| strict(false)) {
        next.sensitivity.clone_from(&card.sensitivity);
        next.sensitivity_source.clone_from(&card.sensitivity_source);
    }
    Ok(next)
}
