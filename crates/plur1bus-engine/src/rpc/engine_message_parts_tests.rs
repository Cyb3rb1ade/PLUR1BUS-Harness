//! A message that is stored whole and in parts comes up once (Ü114).

use super::*;

/// Cards of the turn `turn-1` and one of another; what is nearer to the question has the smaller `away`.
struct Said {
    number: u128,
    away: f32,
    turn: &'static str,
    group: &'static str,
    text: &'static str,
}

const LEAKS: &str = "The pump in the cellar leaks since Monday.";
const VALVE: &str = "The valve was replaced in May by the plumber.";
const MESSAGE: &str =
    "The pump in the cellar leaks since Monday.\n\nThe valve was replaced in May by the plumber.";

fn said(
    number: u128,
    away: f32,
    (turn, group): (&'static str, &'static str),
    text: &'static str,
) -> Said {
    Said {
        number,
        away,
        turn,
        group,
        text,
    }
}

/// The numbers of the cards that come up, in their order.
fn shown(config: &Value, cards: &[Said]) -> Vec<u128> {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let engine = ProcessEngine::new(host_with(root, config), Some(Seam::FlatEmbedder)).unwrap();
    let (store, row) = seeded(root, &engine);
    let rows = cards.iter().map(|said| {
        let mut card = row.clone();
        card.id = id(said.number);
        card.vector[1] += said.away;
        card.text = said.text.into();
        card.source_turn_id = said.turn.into();
        card.chunk_group_id = said.group.into();
        card
    });
    store.upsert(&rows.collect::<Vec<_>>()).unwrap();
    let result = recall(&engine, &params("synthetic project archive", "user"));
    assert_eq!(result["degraded"], Value::Null, "{result}");
    rendered(&result)
}

#[test]
fn a_message_that_is_stored_whole_and_in_parts_comes_up_once() {
    let cards = [
        // One passage fits best. The whole message stands in its place.
        said(1, 0.1, ("turn-1", "message"), LEAKS),
        said(2, 0.2, ("turn-1", ""), "What is wrong down there again?"),
        said(3, 0.4, ("turn-1", ""), MESSAGE),
        said(4, 0.5, ("turn-1", "message"), VALVE),
        // Of this message only the parts are stored.
        said(
            5,
            0.6,
            ("turn-2", "other"),
            "The gardener comes on Friday at nine.",
        ),
    ];
    assert_eq!(shown(&json!({}), &cards), [3, 2, 5]);
    // Whoever turned the comparison of cards off gets all of them.
    let all = json!({"recall":{"dedup":false}});
    assert_eq!(shown(&all, &cards), [1, 2, 3, 4, 5]);
}
