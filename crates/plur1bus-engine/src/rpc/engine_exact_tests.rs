//! Ü96: without a question only the same text goes, through the methods of the process.
use super::duplicates::{count, hear, said_by, say, skipped, stored_once, telling_from, SAID};
use super::forecasts::sql;
use super::handover::core;
use super::*;

const OTHER: &str = "The baker opens at seven and sells rye bread.";

fn semantic(host: &FakeHost) {
    let mut config = serde_json::to_value(host.config()).unwrap();
    config["merging"]["policy"] = json!("semantic");
    host.set_config(serde_json::from_value(config).unwrap());
}

/// Every card is near enough here, as the fixture's vectors know no likeness of texts. That is no reason to
/// drop one.
#[test]
fn a_near_text_is_stored_and_the_same_one_is_not() {
    for wider in [false, true] {
        let scratch = scratch();
        let root = scratch.path();
        let host = core(root, "shadow");
        if wider {
            semantic(&host);
        }
        let engine = telling_from(&host, 0.2);
        assert_eq!(say(root, &engine, GROUP, "first"), stored_once());
        assert_eq!(say(root, &engine, GROUP, "again"), skipped());
        let said = |run: &str, text: &str| {
            let turn = said_by(root, GROUP, run, "user", text);
            hear(&engine, turn)
        };
        for (run, text) in [
            ("other", OTHER),
            ("number", "The orchard gate is painted in dark green 2."),
            ("denied", "The orchard gate is not painted in dark green."),
            ("time", "The orchard gate was painted in dark green."),
        ] {
            assert_eq!(said(run, text), stored_once(), "{wider} {text}");
        }
        // Only the wider rule takes the same words for the same text.
        let words = "the orchard gate, is painted in dark green";
        let expected = if wider { skipped() } else { stored_once() };
        assert_eq!(said("words", words), expected, "{wider}");
        // Nobody learns which card there is already.
        let again = said("last", SAID).to_string();
        assert_eq!(again, skipped().to_string());
    }
}

/// Lines may end as they like. The card that is there stays as it is.
#[test]
fn the_end_of_a_line_makes_no_other_text() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = telling_from(&core(root, "shadow"), 0.95);
    let said = |run: &str, text: &str| hear(&engine, said_by(root, GROUP, run, "user", text));
    let text = "The orchard gate\nis painted\nin dark green.";
    assert_eq!(said("first", text), stored_once());
    assert_eq!(said("windows", &text.replace('\n', "\r\n")), skipped());
    assert_eq!(said("old", &text.replace('\n', "\r")), skipped());
    assert_eq!(said("one line", &text.replace('\n', " ")), stored_once());
    let kept = rows(root, "agent")
        .into_iter()
        .filter(|row| row.text == text);
    assert_eq!(kept.count(), 1);
}

/// What the same text says besides itself has to be there too. A card that differs in one of these stands
/// for nothing, and the new one does from then on.
#[test]
fn a_card_that_says_less_than_the_new_one_does_not_stand_for_it() {
    let somebody = format!(
        "'{}'",
        crate::context::harness_user_principal("somebody-else")
    );
    let cases: &[(&str, &[(&str, &str)])] = &[
        ("who spoke", &[("sourceMessageRole", "'assistant'")]),
        ("nobody knows who spoke", &[("sourceMessageRole", "''")]),
        ("person", &[("ownerUserId", &somebody)]),
        ("nobody", &[("ownerUserId", "''")]),
        ("agent", &[("storedBy", "'other'")]),
        ("workspace", &[("workspaceKey", "'elsewhere'")]),
        ("scope", &[("scope", "'user'")]),
        (
            "chat",
            &[("sessionKey", "'agent:agent:telegram:default:group:-7'")],
        ),
        ("unknown chat", &[("sessionKey", "''")]),
        ("old card", &[("sessionKey", "NULL")]),
        ("origin", &[("origin", "'dm'")]),
        ("source", &[("sourceUrl", "'https://example.org/gate'")]),
        ("evidence", &[("evidenceQuote", "'Somebody said so.'")]),
        ("evidence of nothing", &[("evidenceQuote", "''")]),
        ("from when", &[("validFrom", "1768305000000")]),
        ("until when", &[("validUntil", "9768305000000")]),
        ("how long", &[("expiresAt", "9768305000000")]),
        ("disputed", &[("epistemicStatus", "'disputed'")]),
        ("believed less", &[("epistemicStatus", "'untrusted'")]),
        ("withdrawn", &[("epistemicStatus", "'invalidated'")]),
        ("replaced", &[("status", "'superseded'")]),
        ("reminder", &[("memoryKind", "'reminder'")]),
        ("dream", &[("memoryClass", "'dream'")]),
    ];
    for (case, columns) in cases {
        let scratch = scratch();
        let root = scratch.path();
        let engine = telling_from(&core(root, "shadow"), 0.95);
        assert_eq!(say(root, &engine, GROUP, "first"), stored_once());
        assert_eq!(say(root, &engine, GROUP, "again"), skipped(), "{case}");
        let id = rows(root, "agent").remove(0).id;
        sql(&root.join("db/current/agent"), &id, columns);
        assert_eq!(
            say(root, &engine, GROUP, "changed"),
            stored_once(),
            "{case}"
        );
        assert_eq!(say(root, &engine, GROUP, "once more"), skipped(), "{case}");
        assert_eq!(count(root), 2, "{case}");
    }
}

/// What makes a card more than the new one is no reason to store it twice.
#[test]
fn a_card_that_says_more_stands_for_the_new_one() {
    let cases: &[(&str, &[(&str, &str)])] = &[
        ("important", &[("importance", "0.99"), ("neverForget", "1")]),
        ("core", &[("memoryClass", "'core'")]),
        ("critical", &[("type", "'person'"), ("confirmed", "true")]),
        ("believed more", &[("epistemicStatus", "'trusted'")]),
        (
            "judged",
            &[
                ("sensitivity", "'confidential'"),
                ("sensitivitySource", "'llm'"),
            ],
        ),
        (
            "harmless",
            &[("sensitivity", "'banal'"), ("sensitivitySource", "'llm'")],
        ),
    ];
    for (case, columns) in cases {
        let scratch = scratch();
        let root = scratch.path();
        let engine = telling_from(&core(root, "shadow"), 0.95);
        assert_eq!(say(root, &engine, GROUP, "first"), stored_once());
        let id = rows(root, "agent").remove(0).id;
        sql(&root.join("db/current/agent"), &id, columns);
        assert_eq!(say(root, &engine, GROUP, "again"), skipped(), "{case}");
    }
}

/// The card that stays may not be kept less private than the new one would be.
#[test]
fn a_card_that_may_leave_its_chat_does_not_stand_for_one_that_may_not() {
    const PRIVATE: &str = "Die Diagnose kommt am Montag per Post.";
    for (sensitivity, source, expected) in [
        ("'confidential'", "'rules'", skipped()),
        ("'banal'", "'llm'", stored_once()),
        ("'personal'", "'llm'", stored_once()),
        ("''", "''", stored_once()),
        ("'unheard of'", "''", skipped()),
    ] {
        let scratch = scratch();
        let root = scratch.path();
        let engine = telling_from(&core(root, "shadow"), 0.95);
        let said = |run: &str| hear(&engine, said_by(root, GROUP, run, "user", PRIVATE));
        assert_eq!(said("first"), stored_once());
        let id = rows(root, "agent").remove(0).id;
        let columns = [("sensitivity", sensitivity), ("sensitivitySource", source)];
        sql(&root.join("db/current/agent"), &id, &columns);
        assert_eq!(said("again"), expected, "{sensitivity} {source}");
    }
}

/// Who said it counts within one turn as well: what the assistant repeats is a card of its own, whoever was
/// first.
#[test]
fn in_one_turn_both_keep_what_they_said() {
    for roles in [["user", "assistant"], ["assistant", "user"]] {
        let scratch = scratch();
        let root = scratch.path();
        let engine = telling_from(&core(root, "shadow"), 0.95);
        let turn = |run: &str| {
            let said = roles.map(|role| json!({"role":role,"content":SAID}));
            GROUP.turn(root, run, &json!([said[0], said[1], said[0]]))
        };
        let both = json!({"stored":2,"skipped":0});
        assert_eq!(hear(&engine, turn("first")), both, "{roles:?}");
        let mut said_by = rows(root, "agent")
            .into_iter()
            .map(|row| row.source_message_role)
            .collect::<Vec<_>>();
        said_by.sort();
        assert_eq!(said_by, ["assistant", "user"], "{roles:?}");
        let none = json!({"stored":0,"skipped":2});
        assert_eq!(hear(&engine, turn("again")), none, "{roles:?}");
    }
}

/// Whoever says the same in a group says it for himself, under either rule.
#[test]
fn two_people_in_one_group_keep_the_same_sentence() {
    for wider in [false, true] {
        let scratch = scratch();
        let root = scratch.path();
        let host = core(root, "shadow");
        if wider {
            semantic(&host);
        }
        let engine = telling_from(&host, 0.95);
        let said = |run: &str, person: &str| {
            let mut turn = said_by(root, GROUP, run, "user", SAID);
            turn["principal"]["user"] = json!(crate::context::harness_user_principal(person));
            hear(&engine, turn)
        };
        assert_eq!(said("anna", "anna"), stored_once(), "{wider}");
        assert_eq!(said("bernd", "bernd"), stored_once(), "{wider}");
        for person in ["anna", "bernd"] {
            assert_eq!(said(&format!("{person}-2"), person), skipped(), "{wider}");
        }
    }
}

/// A table that cannot get the columns says of no card where it comes from, and the new card could not say it
/// there either. So the same text of the same person is stored once.
#[test]
fn a_table_without_chats_keeps_the_same_sentence_once() {
    use crate::store::lance::origin_step::refusal;
    let scratch = scratch();
    let root = scratch.path();
    let engine = telling_from(&core(root, "shadow"), 0.95);
    super::duplicates::plant(root, &engine, false, |row| row.text = OTHER.into());
    let table = root.join("db/current/agent");
    refusal::begin(&table);
    assert_eq!(say(root, &engine, GROUP, "first"), stored_once());
    assert_eq!(say(root, &engine, GROUP, "again"), skipped());
    let mut turn = said_by(root, GROUP, "somebody", "user", SAID);
    turn["principal"]["user"] = json!(crate::context::harness_user_principal("somebody-else"));
    assert_eq!(hear(&engine, turn), stored_once());
    let store = Store::open(&table, OpenMode::ReadOnly, None).unwrap();
    assert!(store.arrow_schema().index_of("sessionKey").is_err());
    refusal::end(&table);
}
