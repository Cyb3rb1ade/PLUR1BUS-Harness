//! What a neighbour is and where it stands, without a table.
#![allow(clippy::unwrap_used, reason = "a broken fixture stops the test")]
use super::*;
use crate::capture::row_defaults::schema_defaults;

const CHAT: &str = "chat";
const MINUTE: i64 = 60_000;
const START: i64 = 1_000 * MINUTE;

fn card(id: &str, minute: i64, text: &str) -> SessionRow {
    let mut row = schema_defaults(Vec::new());
    row.id = id.into();
    row.text = text.into();
    row.created_at = (START + minute * MINUTE).into();
    row.source_turn_id = format!("turn-{minute}");
    row.source_message_role = "user".into();
    SessionRow {
        session: CHAT.into(),
        row,
    }
}

fn part(id: &str, minute: i64, text: &str, group: &str) -> SessionRow {
    let mut card = card(id, minute, text);
    card.row.chunk_group_id = group.into();
    card
}

fn anchor(id: &str, minute: i64) -> Anchor {
    Anchor {
        place: 0,
        id: id.into(),
        session: CHAT.into(),
        created: START + minute * MINUTE,
    }
}

/// The ids before and after a card, nearest first.
fn around(mut cards: Vec<SessionRow>, id: &str, minute: i64) -> [Vec<String>; 2] {
    cards.sort_by(in_order);
    sides(&cards, &anchor(id, minute), FIRST_MS)
        .map(|side| side.iter().map(|card| card.row.id.clone()).collect())
}

#[test]
fn question_and_answer_of_one_turn_stand_in_their_order() {
    let mut cards = vec![
        card("before", 0, "x"),
        card("b-question", 1, "x"),
        card("after", 2, "x"),
    ];
    let mut answer = card("a-answer", 1, "x");
    answer.row.source_message_role = "assistant".into();
    cards.push(answer);
    assert_eq!(
        around(cards.clone(), "b-question", 1),
        [vec!["before"], vec!["a-answer", "after"]]
    );
    assert_eq!(
        around(cards, "a-answer", 1),
        [vec!["b-question", "before"], vec!["after"]]
    );
}

#[test]
fn a_message_is_one_neighbor_however_many_cards_it_has() {
    let cards = || {
        vec![
            part("1a", 1, "the first half", "g1"),
            part("1b", 1, "the second half", "g1"),
            card("2", 2, "the hit"),
            part("3a", 3, "one two", "g3"),
            part("3b", 3, "three four", "g3"),
        ]
    };
    let [before, after] = around(cards(), "2", 2);
    assert_eq!((before.len(), after.len()), (1, 1), "{before:?} {after:?}");
    // The other half of the hit's own message is no neighbour of it.
    assert_eq!(around(cards(), "1a", 1)[1], ["2", "3a"]);
    // A message that is there as a whole stands for its parts, and is no neighbour of them.
    let mut whole = card("3", 3, "one  two three four");
    whole.row.source_turn_id = "turn-3".into();
    let with = [cards(), vec![whole]].concat();
    assert_eq!(around(with.clone(), "2", 2)[1], ["3"]);
    assert_eq!(around(with, "3a", 3)[1], Vec::<String>::new());
}

#[test]
fn another_chat_and_a_far_message_are_none() {
    let mut other = card("other", 2, "x");
    other.session = "chat of somebody else".into();
    let cards = vec![
        card("hit", 1, "x"),
        other,
        card("late", 62, "x"),
        card("gone", -60, "x"),
    ];
    assert_eq!(around(cards, "hit", 1), [Vec::<String>::new(), Vec::new()]);
    // A hit that is not in the table any more has none either.
    assert_eq!(
        around(vec![card("1", 1, "x")], "hit", 1),
        [Vec::<String>::new(), Vec::new()]
    );
}

#[test]
fn stretches_of_one_chat_that_meet_are_one() {
    let mut far = anchor("4", 500);
    far.session = "another".into();
    let hits = [anchor("1", 0), anchor("3", 121), anchor("2", 61), far];
    let read = stretches(&hits, FIRST_MS)
        .into_iter()
        .map(|read| {
            (
                read.session,
                (read.from - START) / MINUTE,
                (read.until - START) / MINUTE,
            )
        })
        .collect::<Vec<_>>();
    let expected = [("another", 440, 560), (CHAT, -60, 181)];
    assert_eq!(
        read,
        expected.map(|(chat, from, until)| (chat.to_owned(), from, until))
    );
}

const SETTINGS: Neighbors = Neighbors {
    window: 2,
    max_hits: 8,
    max_added: 12,
    limit: Duration::from_millis(400),
};

fn hit(id: &str, score: f64) -> Value {
    json!({"entry":{"id":id},"score":score})
}

fn placed(
    settings: Neighbors,
    around: &[Around],
    mut hits: Vec<Value>,
) -> (usize, Vec<(String, f64)>) {
    let placed = place(settings, &|_, _| {}, around, &mut hits);
    let number = |hit: &Value| {
        hit["rerankScore"]
            .as_f64()
            .or_else(|| hit["score"].as_f64())
    };
    let list = hits.iter().map(|hit| {
        let score = (number(hit).unwrap() * 1e4).round() / 1e4;
        (hit["entry"]["id"].as_str().unwrap().to_owned(), score)
    });
    (placed, list.collect())
}

fn rows(ids: &[&str]) -> Vec<MemoryRow> {
    ids.iter().map(|id| card(id, 0, "x").row).collect()
}

fn list(expected: &[(&str, f64)]) -> Vec<(String, f64)> {
    expected
        .iter()
        .map(|(id, score)| ((*id).to_owned(), *score))
        .collect()
}

#[test]
fn a_neighbor_stands_right_below_its_hit() {
    let around = [[rows(&["b1", "b2"]), rows(&["a1"])], Around::default()];
    let (count, now) = placed(SETTINGS, &around, vec![hit("1", 0.8), hit("2", 0.5)]);
    assert_eq!(count, 3);
    assert_eq!(
        now,
        list(&[
            ("1", 0.8),
            ("2", 0.5),
            ("b1", 0.76),
            ("a1", 0.76),
            ("b2", 0.72)
        ])
    );
    let few = Neighbors {
        max_added: 2,
        ..SETTINGS
    };
    assert_eq!(
        placed(few, &around, vec![hit("1", 0.8), hit("2", 0.5)]).0,
        2
    );
}

#[test]
fn a_listed_neighbor_moves_up_and_never_down() {
    // The third hit is the neighbour of the first, the second one stands higher than that would be.
    let around = [
        [rows(&["3"]), rows(&["2"])],
        Around::default(),
        Around::default(),
    ];
    let hits = || vec![hit("1", 0.8), hit("2", 0.79), hit("3", 0.3)];
    let (count, now) = placed(SETTINGS, &around, hits());
    assert_eq!(
        (count, now),
        (1, list(&[("1", 0.8), ("2", 0.79), ("3", 0.76)]))
    );
    // What moved up does not lift its own neighbours with its new score.
    let around = [
        [rows(&["3"]), Vec::new()],
        Around::default(),
        [rows(&["9"]), Vec::new()],
    ];
    let (_, now) = placed(SETTINGS, &around, hits());
    assert_eq!(now[3], ("9".to_owned(), 0.285));
}

#[test]
fn a_neighbor_counts_by_what_the_reranker_said_of_the_hit() {
    let ranked = |id: &str, score: f64, rerank: f64| json!({"entry":{"id":id},"score":score,"rerankScore":rerank});
    let around = [
        [rows(&["2"]), rows(&["3"])],
        Around::default(),
        Around::default(),
    ];
    // The second was judged and found worse, the third was not judged at all.
    let hits = vec![ranked("1", 0.5, 0.9), ranked("2", 0.8, 0.1), hit("3", 0.99)];
    let (count, now) = placed(SETTINGS, &around, hits);
    assert_eq!(
        (count, now),
        (2, list(&[("1", 0.9), ("2", 0.855), ("3", 0.855)]))
    );
}
