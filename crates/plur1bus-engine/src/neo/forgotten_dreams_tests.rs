#![allow(clippy::unwrap_used, reason = "isolated fixture errors are fatal")]
use super::*;
use crate::{
    capture::row_defaults::schema_defaults, store::directory::TrustedDirectory,
    text::json::parse_json,
};
use serde_json::{json, Value};
use std::fs;

const HOUR: i64 = 3_600_000;
/// When the dreams here were dreamt.
const NIGHT: i64 = 1_768_305_600_000;

fn turn(id: &str, at: i64) -> Value {
    json!({"id":id,"role":"user","content":id,"agentId":"agent","ownerUserId":"anna",
        "createdAt":at})
}
fn record(kind: &str, number: u32) -> Value {
    json!({"id":format!("{kind}-{number}"),"type":format!("{kind}_dream"),"agentId":"agent",
        "ownerUserId":"anna","workspaceKey":"garden","atMs":NIGHT})
}
fn light(number: u32, turns: &Value) -> Value {
    let mut row = record("light", number);
    row["sourceTurnIds"] = turns.clone();
    row
}
fn rem(number: u32, members: &[&str]) -> Value {
    let mut row = record("rem", number);
    row["patterns"] = json!([
        {"id":format!("rem-{number}-0"),"memberIds":members},
        {"id":"rem-999-0","memberIds":["carried"]},
    ]);
    row
}
/// The card of a record of [`record`].
fn of(kind: &str, number: u32) -> String {
    let key = format!("{kind}-{number}");
    dream_memory::card_id(kind, &key, "agent", "anna", "garden").unwrap()
}
fn card(id: &str, at: i64) -> MemoryRow {
    let mut card = schema_defaults(vec![]);
    card.id = id.into();
    card.agent_id = "agent".into();
    card.owner_user_id = "anna".into();
    card.created_at = at.into();
    card
}

struct Journal {
    _temp: tempfile::TempDir,
    turns: Turns,
    dreams: Dreams,
}
fn journal(turns: &[Value], dreams: &[Value]) -> Journal {
    let temp = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    for (name, rows) in [("turn-journal.jsonl", turns), (DREAMS, dreams)] {
        let text: String = rows.iter().map(|row| format!("{row}\n")).collect();
        fs::write(temp.path().join(name), text).unwrap();
    }
    let dir = TrustedDirectory::open(temp.path()).unwrap();
    let turns = Turns::read(dir, &Cancel::never()).unwrap();
    let dreams = Dreams::read(&turns, &Cancel::never()).unwrap();
    Journal {
        _temp: temp,
        turns,
        dreams,
    }
}
fn ids(ids: &[&str]) -> BTreeSet<String> {
    ids.iter().map(ToString::to_string).collect()
}
impl Journal {
    fn go(&self, cause: &Cause<'_>, made: &[(&str, &str)]) -> Taken {
        taken(&[&self.dreams], cause, &Cancel::never(), &|from| {
            let made = made.iter().filter(|(source, _)| {
                let source = source.to_string();
                from.contains(&source)
            });
            Ok(made.map(|(_, card)| card.to_string()).collect())
        })
        .unwrap()
    }
    /// What goes with these cards and the messages `turns`.
    fn with(&self, cards: &[MemoryRow], turns: &[&str]) -> BTreeSet<String> {
        let turns = ids(turns);
        let cause = Cause::of_cards(cards, "agent", &turns, &[&self.turns]);
        let taken = self.go(&cause, &[]);
        assert!(!taken.guessed);
        taken.cards
    }
}

#[test]
fn a_dream_goes_by_the_sources_it_names() {
    let journal = journal(
        &[turn("a", NIGHT - HOUR), turn("b", NIGHT - HOUR)],
        &[
            light(1, &json!(["a", "b"])),
            light(2, &json!(["b"])),
            rem(3, &["x", "y"]),
            rem(4, &["y"]),
        ],
    );
    let cards = [card("x", NIGHT - HOUR)];
    let expected = BTreeSet::from([of("light", 1), of("rem", 3)]);
    assert_eq!(journal.with(&cards, &["a"]), expected);
    assert!(journal.with(&[card("z", NIGHT - HOUR)], &[]).is_empty());
    // A pattern that a dream only carries forward was not told in it.
    assert!(journal.with(&[card("carried", 1)], &[]).is_empty());
}

/// A message can wait for days until it is dreamt, and the journal can be cut after that. When only
/// the card is known, the dream goes by the time of its first message, not by a day.
#[test]
fn a_light_dream_that_waited_goes_by_its_first_message() {
    let mut waited = light(1, &json!(["gone"]));
    waited["sourceFromMs"] = json!(NIGHT - 72 * HOUR);
    let journal = journal(&[], &[waited, light(2, &json!(["gone, too"]))]);
    let with = |hours: i64| journal.with(&[card("x", NIGHT - hours * HOUR)], &[]);
    assert_eq!(with(73), BTreeSet::new());
    assert_eq!(with(72), BTreeSet::from([of("light", 1)]));
    let both = BTreeSet::from([of("light", 1), of("light", 2)]);
    assert_eq!(with(24), both);
}

/// A light dream that does not name its messages used those of the 24 hours before it. It goes if
/// a forgotten one is among these, whoever else's dream stays.
#[test]
fn a_light_dream_without_names_goes_by_its_time() {
    let unnamed = record("light", 1);
    let mut of_ben = record("light", 2);
    of_ben["ownerUserId"] = json!("ben");
    let mut of_other = record("light", 3);
    of_other["agentId"] = json!("other");
    let all = [unnamed, of_ben, of_other];
    let mine = BTreeSet::from([of("light", 1)]);
    for (hours, goes) in [(0, true), (24, true), (25, false), (-1, false)] {
        let journal = journal(&[turn("a", NIGHT - hours * HOUR)], &all);
        let expected = if goes { mine.clone() } else { BTreeSet::new() };
        // The card says another time, which does not count.
        let far = [card("x", NIGHT - 900 * HOUR)];
        assert_eq!(journal.with(&far, &["a"]), expected, "{hours}");
    }
    // Only the card knows a time: it is made up to a day after its message.
    let journal = journal(&[], &all);
    for (hours, goes) in [
        (0, true),
        (24, true),
        (25, false),
        (-24, true),
        (-25, false),
    ] {
        let expected = if goes { mine.clone() } else { BTreeSet::new() };
        let mut near = card("x", NIGHT - hours * HOUR);
        assert_eq!(journal.with(&[near.clone()], &[]), expected, "{hours}");
        // When the message was said counts before when the card was made.
        near.source_timestamp = near.created_at;
        near.created_at = 1.into();
        assert_eq!(journal.with(&[near], &[]), expected, "{hours}");
    }
    // A forgotten dream was no message.
    let mut dream = card("x", NIGHT);
    dream.memory_class = "dream".into();
    assert!(journal.with(&[dream], &[]).is_empty());
}

/// Its messages are partly in the archive. If the forgotten one is not known, it can be one
/// of these; if it is known, the names say everything.
#[test]
fn a_light_dream_with_archived_messages_goes_by_its_time_too() {
    let journal = journal(
        &[turn("a", NIGHT - HOUR), turn("b", NIGHT - HOUR)],
        &[light(1, &json!(["a", "gone"])), light(2, &json!(["a"]))],
    );
    let near = [card("x", NIGHT - HOUR)];
    assert_eq!(journal.with(&near, &[]), BTreeSet::from([of("light", 1)]));
    assert!(journal.with(&near, &["b"]).is_empty());
}

/// The card is gone and nothing says when its message was: every such dream before the
/// deletion goes, and that is told.
#[test]
fn without_any_time_the_earlier_dreams_go() {
    let mut later = record("light", 2);
    later["atMs"] = json!(NIGHT + 3 * HOUR);
    let journal = journal(&[], &[record("light", 1), later, rem(3, &["y"])]);
    let row = |more: &Value| {
        let mut row = json!({"memoryId":"x","ownerUserId":"anna",
            "deletedAt":"2026-01-13T13:00:00.000Z"});
        let more = more.as_object().unwrap().clone();
        row.as_object_mut().unwrap().extend(more);
        parse_json(&row.to_string()).unwrap()
    };
    let none = BTreeSet::new();
    let go = |row| {
        let cause = Cause::of_tombstone(&row, "agent", &none, &[&journal.turns]);
        journal.go(&cause, &[])
    };
    let taken = go(row(&json!({})));
    assert_eq!(taken.cards, BTreeSet::from([of("light", 1)]));
    assert!(taken.guessed);
    assert_eq!(go(row(&json!({"ownerUserId":"ben"}))), Taken::default());
    // The deletion of a dream is about no message.
    assert_eq!(go(row(&json!({"memoryClass":"dream"}))), Taken::default());
}

/// Dream, merged card, REM dream, corrected dream, and back to the first card: each once.
#[test]
fn what_was_made_of_a_dream_goes_over_any_number_of_steps() {
    let journal = journal(
        &[],
        &[rem(1, &["x"]), rem(2, &["merged"]), rem(3, &["other"])],
    );
    let (first, second) = (of("rem", 1), of("rem", 2));
    let made = [
        (first.as_str(), "merged"),
        ("merged", "again"),
        ("again", "merged"),
        (second.as_str(), "corrected"),
        ("corrected", first.as_str()),
        ("corrected", "x"),
    ];
    let none = BTreeSet::new();
    let cards = [card("x", 1)];
    let cause = Cause::of_cards(&cards, "agent", &none, &[&journal.turns]);
    let expected = ids(&[&first, &second, "merged", "again", "corrected"]);
    assert_eq!(journal.go(&cause, &made).cards, expected);
}

/// The short way reads plain lines only. The long one finds the same, and a line that was cut
/// off is no record yet.
#[test]
fn a_record_is_read_whatever_its_notation() {
    let mut row = light(1, &json!(["a"]));
    row["narrative"] = json!("Glas \u{1f319}");
    row["sourceFromMs"] = json!(NIGHT - 72 * HOUR);
    let plain = row.to_string();
    let same = [
        plain.replace("light-1", "light\\u002d1"),
        plain.replace("Glas", "\\ud83c Glas"),
        plain.replace("\"atMs\"", "\"patterns\":null,\"atMs\""),
        format!("\n  {plain}  "),
    ];
    let temp = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    for line in same.iter().chain([&plain]) {
        fs::write(temp.path().join(DREAMS), format!("{line}\n{{\"id\":")).unwrap();
        let dir = TrustedDirectory::open(temp.path()).unwrap();
        let turns = Turns::read(dir, &Cancel::never()).unwrap();
        let dreams = Dreams::read(&turns, &Cancel::never()).unwrap();
        assert_eq!(dreams.all.len(), 1, "{line}");
        assert_eq!(dreams.all[0].card, of("light", 1), "{line}");
        let time = ((NIGHT - 72 * HOUR) as f64, NIGHT as f64);
        assert_eq!(dreams.all[0].time, time, "{line}");
        assert!(dreams.by_source.contains_key("a"), "{line}");
        // A whole line that is no record: nobody knows what it was.
        fs::write(temp.path().join(DREAMS), "{\"id\":\n").unwrap();
        assert!(Dreams::read(&turns, &Cancel::never()).is_err());
    }
}

/// On Windows every key of a workspace has characters that JSON escapes.
#[test]
fn a_workspace_can_have_any_path() {
    let key = r#"workspace-dir:v1:\\?\C:\Users\Zoë "the first"\garden"#;
    let mut row = light(1, &json!(["a"]));
    row["workspaceKey"] = json!(key);
    let journal = journal(&[turn("a", NIGHT - HOUR)], &[row]);
    let card = dream_memory::card_id("light", "light-1", "agent", "anna", key).unwrap();
    assert_eq!(journal.with(&[], &["a"]), BTreeSet::from([card]));
}

/// The Node plugin gives its records and cards IDs of their own.
#[test]
fn records_of_the_node_plugin_name_no_card() {
    let mut row = light(1, &json!(["a"]));
    row["id"] = json!("5b1f0c1e-0000-4000-8000-000000000000");
    let journal = journal(&[turn("a", NIGHT - HOUR)], &[row]);
    assert!(journal.dreams.is_empty());
    assert!(journal.with(&[card("x", NIGHT)], &["a"]).is_empty());
}
