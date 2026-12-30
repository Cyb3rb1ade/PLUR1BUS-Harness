//! `recall.temporalSoftBoost`: what it is worth to a card to be of the period a question names (Ü48).
//!
//! A question that names a period leaves out every card from outside of it, as soon as one from inside was found. Often
//! the period belongs to what happens and not to when somebody spoke of it: "When do the doors open on Friday?" With
//! this switch nothing is left out for that reason. The cards of the period get a fixed amount on top of their score
//! instead, so they win where the others fit about as well.
//!
//! It brings no card that the search had not found and checked.

use crate::{
    contract::MemoryRow,
    recall::{lifecycle::epoch, temporal::Temporal},
};

/// Whether a card was made in this period, or says that it holds in it.
pub(crate) fn belongs(card: &MemoryRow, period: &Temporal) -> bool {
    let Temporal::Range { from, to } = *period else {
        return false;
    };
    let created = epoch(&card.created_at);
    let (since, until) = (epoch(&card.valid_from), epoch(&card.valid_until));
    let made_in = created >= from && created <= to;
    let holds_in = (since > 0 || until > 0) && since <= to && (until == 0 || until > from);
    made_in || holds_in
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::row_defaults::schema_defaults;

    fn card(created: i64, since: i64, until: i64) -> MemoryRow {
        let mut card = schema_defaults(Vec::new());
        card.created_at = created.into();
        card.valid_from = since.into();
        card.valid_until = until.into();
        card
    }

    #[test]
    fn made_in_it_or_holding_in_it() {
        let period = Temporal::Range { from: 100, to: 200 };
        for (created, since, until, expected) in [
            (100, 0, 0, true),
            (200, 0, 0, true),
            (99, 0, 0, false),
            (201, 0, 0, false),
            (50, 150, 0, true),
            (50, 201, 0, false),
            (50, 10, 101, true),
            (50, 10, 100, false),
            (50, 0, 150, true),
        ] {
            let card = card(created, since, until);
            assert_eq!(
                belongs(&card, &period),
                expected,
                "{created} {since} {until}"
            );
        }
        let anchor = Temporal::Anchor {
            reference_query: "the walk".into(),
        };
        assert!(!belongs(&card(150, 0, 0), &anchor));
    }
}
