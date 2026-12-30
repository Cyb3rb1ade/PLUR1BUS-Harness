//! Cards of one conversation are shown together, in the order in which they were said (Ü48, Ü70,
//! `recall.chronologicalGrouping`).
//!
//! What is shown is chosen by relevance before, and what does not fit is left out by relevance too: this only puts
//! the records that are left in another order. A conversation stands where the best of its cards stood. A card that
//! was said alone stays in its place, so without two cards of one conversation the block is what it was.

use super::memory_context::PromptItem;
use super::render_date::parse_timestamp;

/// A longer pause begins another conversation.
const PAUSE_MS: f64 = 3_600_000.0;

/// Told where the order is not the one by relevance.
pub(super) const NOTE: &str = concat!(
    "\nRECORD ORDER: Records written close together in time stand together, oldest first. ",
    "Position and date do not say which one is current.",
);

/// The places of `items` in the order in which they are shown, if that is not the order they have.
pub(super) fn order(items: &[PromptItem]) -> Option<Vec<usize>> {
    let mut said = items
        .iter()
        .enumerate()
        .filter_map(|(at, item)| {
            // Only a chat has conversations: an import writes a thousand cards in one hour. A card that is
            // known to be of another chat ranks below those of this one and stays there.
            let chat = item.fields["source"].as_str()?;
            let created = parse_timestamp(&item.fields["createdAt"])?;
            let here = matches!(chat, "dm" | "group") && item.fields["elsewhere"] != true;
            here.then_some((chat, created, at))
        })
        .collect::<Vec<_>>();
    // Stable, so cards of one moment stay in the order by relevance.
    said.sort_by(|a, b| a.0.cmp(b.0).then(a.1.total_cmp(&b.1)));
    let conversations = said
        .chunk_by(|a, b| a.0 == b.0 && b.1 - a.1 <= PAUSE_MS)
        .collect::<Vec<_>>();
    let mut order = Vec::with_capacity(items.len());
    for at in 0..items.len() {
        if order.contains(&at) {
            continue;
        }
        let with = |said: &&&[(&str, f64, usize)]| said.iter().any(|card| card.2 == at);
        match conversations.iter().find(with) {
            Some(conversation) => order.extend(conversation.iter().map(|card| card.2)),
            None => order.push(at),
        }
    }
    (!order.is_sorted()).then_some(order)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const MINUTE: i64 = 60_000;
    const DAY: i64 = 86_400_000;

    fn shown(cards: &[(&str, i64)]) -> Option<Vec<usize>> {
        let items = cards.iter().map(|(chat, minutes)| {
            PromptItem::from_value(&json!({"source":chat,"createdAt":DAY + minutes * MINUTE}))
        });
        order(&items.collect::<Vec<_>>())
    }

    #[test]
    fn a_conversation_stands_together_where_its_best_card_stood() {
        // The best card was said last in its conversation, the third one two days later.
        assert_eq!(
            shown(&[("dm", 50), ("dm", 2 * 1440), ("dm", 0), ("dm", 20)]),
            Some(vec![2, 3, 0, 1])
        );
        // Every pause counts, not the whole length.
        assert_eq!(
            shown(&[("dm", 100), ("dm", 50), ("dm", 0)]),
            Some(vec![2, 1, 0])
        );
        // Two conversations that take turns by relevance.
        assert_eq!(
            shown(&[("dm", 10), ("dm", 600), ("dm", 0), ("dm", 590)]),
            Some(vec![2, 0, 3, 1])
        );
    }

    #[test]
    fn what_does_not_fit_is_left_out_by_relevance() {
        use super::super::memory_context::{format, FormatOptions};
        let id = |at: usize| format!("card-{at}");
        // The best card was said last, and the next one a day later.
        let items = [40_i64, 1440, 0, 10, 20, 30].iter().enumerate();
        let items = items.map(|(at, minutes)| {
            PromptItem::from_value(&json!({"id":id(at),"source":"dm","status":"active",
                "createdAt":DAY + minutes * MINUTE,"display":"Der Zug fährt um neun. ".repeat(at + 1)}))
        });
        let items = items.collect::<Vec<_>>();
        let block = |time_groups: bool, cap: usize| {
            let mut options = FormatOptions::from_value(&json!({}), DAY as f64);
            options.time_groups = time_groups;
            options.max_total_chars = cap as f64;
            format(&items, &options).unwrap()
        };
        let whole = |text: &str| {
            let records = text.split("<memory-record").skip(1);
            let records = records.filter(|record| record.contains("</memory-record>"));
            let place = |record: &str| {
                let shown = |at: &usize| record.contains(&format!("\"{}\"", id(*at)));
                (0..items.len()).find(shown).unwrap()
            };
            records.map(place).collect::<Vec<_>>()
        };
        let mut seen = std::collections::BTreeSet::new();
        for cap in (200..4_000).step_by(37) {
            let by_relevance = block(false, cap);
            assert!(by_relevance.by_relevance.is_none());
            let by_time = block(true, cap);
            let text = by_time.text.to_utf8_lossy();
            let shown = whole(&text);
            seen.insert(shown.len());
            assert!(by_time.text.utf16_len() <= by_relevance.text.utf16_len().max(cap));
            // The best ones, however they stand.
            let mut best = shown.clone();
            best.sort_unstable();
            assert!(best.iter().copied().eq(0..shown.len()), "{cap}: {shown:?}");
            match by_time.by_relevance {
                None => assert_eq!(by_time.text, by_relevance.text, "{cap}"),
                Some(other) => {
                    assert_eq!(other.text, by_relevance.text, "{cap}");
                    assert!(
                        text.contains(NOTE) && !shown.is_sorted(),
                        "{cap}: {shown:?}"
                    );
                    assert_eq!(by_time.truncation.is_some(), shown.len() < items.len());
                }
            }
        }
        assert!(seen.contains(&items.len()) && seen.len() > 4, "{seen:?}");
        assert_eq!(
            whole(&block(true, 9_000).text.to_utf8_lossy()),
            [2, 3, 4, 5, 0, 1]
        );
    }

    #[test]
    fn the_order_stays_where_no_two_cards_belong_together_or_they_stand_so_already() {
        for cards in [
            &[][..],
            &[("dm", 5)],
            &[("dm", 200), ("dm", 100), ("dm", 0)],
            &[("dm", 0), ("dm", 10), ("dm", 500)],
            // One moment: by relevance.
            &[("dm", 7), ("dm", 7), ("dm", 7)],
            // Another chat, and what nobody said in a chat.
            &[("dm", 10), ("group", 0)],
            &[("internal", 10), ("internal", 0)],
            &[("knowledge", 10), ("cron", 0), ("dream", 5)],
        ] {
            assert_eq!(shown(cards), None, "{cards:?}");
        }
        let card = |elsewhere: bool, minutes: i64| json!({"source":"dm","createdAt":DAY + minutes * MINUTE,"elsewhere":elsewhere});
        let items = [card(false, 10), card(true, 0)].map(|card| PromptItem::from_value(&card));
        assert_eq!(order(&items), None);
        let without = json!({"source":"dm","createdAt":0});
        let items = [&without, &json!({"source":"dm"}), &without].map(PromptItem::from_value);
        assert_eq!(order(&items), None);
    }
}
