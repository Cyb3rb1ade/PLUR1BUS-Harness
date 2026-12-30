//! What a stored judgment is worth (Ü92 to Ü94): a mild one lets a card go only if it was about the whole
//! text and about this text, the strictest one stays, and a damaged file of verdicts makes nothing milder.
//! Each rule has a card that stays away because of it and one that is served all the same.

use super::*;
use crate::rpc::diagnostics::reported;

/// The entries that answer with cards. Warm-up hands over texts and asks the same check.
const SERVING: [&str; 5] = ["recall", "compare", "topic", "window", "show"];
const BICYCLE: &str = "Banal bicycle note";
/// What no rule finds.
const PRIVATE: &str = "Er hat Brustkrebs";

/// A card of another direct chat that a model of the plugin called banal.
fn banal(number: u128) -> Card {
    Card(number, BICYCLE, OTHER_DIRECT, "dm", "banal", "llm")
}

/// Which of the cards the direct chat `alpha` is served, the same on every entry. Its own card always is.
fn served(fixture: &Fixture, cards: &[u128], what: &str) -> Vec<u128> {
    let mut answers = SERVING.map(|entry| {
        let served = without_read_lock(|| fixture.served(entry, &fixture.direct()));
        assert!(served.contains(&1), "{what}: {entry} {served:?}");
        let asked = cards.iter().copied();
        asked
            .filter(|card| served.contains(card))
            .collect::<Vec<_>>()
    });
    assert!(
        answers.iter().all(|answer| *answer == answers[0]),
        "{what}: {SERVING:?} {answers:?}"
    );
    std::mem::take(&mut answers[0])
}

fn verdict_file(fixture: &Fixture, content: impl AsRef<[u8]>) {
    let dir = fixture.root.join("db/_sensitivity");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("verdicts.jsonl"), content).unwrap();
}

/// A line as the plugin writes it since its model reads the whole text.
fn whole(number: u128, level: &str) -> String {
    let id = id(number);
    format!(r#"{{"id":"{id}","sensitivity":"{level}","at":1,"full":true}}"#) + "\n"
}

/// Ü92: for the judgment in a row the plugin's model read the first 2,000 UTF-16 units. Milder than
/// confidential, it says nothing about a longer text.
#[test]
fn a_judgment_about_the_start_of_a_text_lets_no_card_go() {
    let garden = |units: usize| "Garten und Beete ".repeat(200)[..units].to_owned();
    let texts = [
        (2, garden(2_000)),
        (3, garden(2_001)),
        (4, "🌱".repeat(1_000)),
        (5, "🌱".repeat(1_000) + "."),
        (6, garden(2_001)),
    ];
    let cards = [
        CASES[0],
        banal(2),
        banal(3),
        banal(4),
        banal(5),
        Card(6, BICYCLE, OTHER_DIRECT, "dm", "confidential", "llm"),
    ];
    let fixture = plugin_with(&weighting("active"), &cards, &|number, row| {
        if let Some((_, text)) = texts.iter().find(|(card, _)| *card == number) {
            row.text.clone_from(text);
            // What a recall shows of a long card.
            row.summary = "Garten".into();
        }
    });
    assert_eq!(served(&fixture, &[2, 3, 4, 5, 6], "long text"), [2, 4]);
}

/// Ü93: a second, milder judgment of the same text lifts no stricter one, also not on a new version.
#[test]
fn a_stricter_judgment_of_an_earlier_version_stays() {
    for (level, source, readable) in [
        ("banal", "llm", true),
        ("banal", "rules", true),
        ("", "", true),
        ("personal", "llm", false),
        ("confidential", "llm", false),
        ("confidential", "rules", false),
        ("confidential", "", false),
        ("secret", "llm", false),
    ] {
        let earlier = Card(2, BICYCLE, OTHER_DIRECT, "dm", level, source);
        let cards = [CASES[0], earlier, banal(3)];
        let fixture = plugin_with(&weighting("active"), &cards, &|number, row| match number {
            2 => row.status = "superseded".into(),
            3 => row.previous_version = id(2),
            _ => {}
        });
        let what = format!("{level}/{source}");
        assert_eq!(served(&fixture, &[3], &what) == [3], readable, "{what}");
    }
}

/// A plugin before 7.29.5 copied the judgment of the old text onto a corrected card, and older ones onto a
/// merged one too. The word of a model counts only where the text can be seen to be the same all the way
/// back.
#[test]
fn a_judgment_goes_with_its_text_and_not_with_the_card() {
    type Edit<'a> = &'a dyn Fn(u128, &mut MemoryRow);
    let follows = |number: u128, before: u128| {
        move |at: u128, row: &mut MemoryRow| {
            if at == number {
                row.previous_version = id(before);
            }
        }
    };
    let merged = |list: String| {
        move |at: u128, row: &mut MemoryRow| {
            if at == 4 {
                row.merged_from.clone_from(&list);
            }
        }
    };
    let of_two = || merged(json!([id(2), "valid-time:0:0"]).to_string());
    let changed = |edit: Edit<'_>, at: u128, row: &mut MemoryRow| {
        edit(at, row);
        if at == 2 {
            row.text = PRIVATE.into();
        }
    };
    let ways: [(&str, Edit<'_>, bool); 12] = [
        ("no earlier version", &|_, _| {}, true),
        ("the same text", &follows(4, 2), true),
        (
            "another text",
            &|at, row| changed(&follows(4, 2), at, row),
            false,
        ),
        (
            "another summary",
            &|at, row| {
                follows(4, 2)(at, row);
                if at == 2 {
                    row.summary = PRIVATE.into();
                }
            },
            false,
        ),
        (
            "another text two versions ago",
            &|at, row| {
                follows(4, 3)(at, row);
                changed(&follows(3, 2), at, row);
            },
            false,
        ),
        ("the earlier version is gone", &follows(4, 77), false),
        (
            "a later version that names no earlier one",
            &|at, row| {
                if at == 4 {
                    row.version_number = 2.into();
                }
            },
            false,
        ),
        ("merged from the same text", &of_two(), true),
        (
            "merged from another text",
            &|at, row| changed(&of_two(), at, row),
            false,
        ),
        (
            "merged from a card that is gone",
            &merged(json!([id(77)]).to_string()),
            false,
        ),
        (
            "a list of merged cards that cannot be read",
            &merged("[\"cut off".into()),
            false,
        ),
        (
            "a list that names no card",
            &merged(json!(["valid-time:0:0"]).to_string()),
            true,
        ),
    ];
    let cards = [CASES[0], banal(2), banal(3), banal(4)];
    for (what, edit, readable) in ways {
        let fixture = plugin_with(&weighting("active"), &cards, &|at, row| {
            if at == 2 || at == 3 {
                row.status = "superseded".into();
            }
            edit(at, row);
        });
        assert_eq!(served(&fixture, &[4], what) == [4], readable, "{what}");
        // The forecast before the switch asks the same.
        let base = fixture.root.join("db");
        let said = crate::recall::origin::forecast(&base, 1_768_305_600_000).unwrap();
        let read_in = &said["cards"]["readIn"];
        assert_eq!(read_in["everyDirectChat"], u8::from(readable), "{what}");
    }
}

/// A shared copy keeps the number of the version it was made from, but not the predecessor. Who cannot see
/// the original of a later version cannot tell whether the judgment came along from another text.
#[test]
fn a_copy_of_a_later_version_needs_its_original() {
    for (version, original, readable) in [(1, 77, true), (2, 77, false), (2, 2, true)] {
        let cards = [CASES[0], banal(2), banal(3), banal(4)];
        let fixture = plugin_with(&weighting("active"), &cards, &|number, row| match number {
            2 => {
                row.status = "superseded".into();
                row.version_number = 2.into();
                row.previous_version = id(4);
            }
            3 => row.version_number = version.into(),
            4 => row.status = "superseded".into(),
            _ => {}
        });
        append_plugin_values(
            &fixture.root.join("db/current/agent"),
            &[
                ("sourceMemoryId", "''"),
                ("sourceAgentId", "'agent'"),
                ("shareIdempotencyKey", "''"),
                ("shareProvenance", "''"),
            ],
        );
        sql_update(&fixture, 3, "sourceMemoryId", &id(original));
        let what = format!("version {version} of {original}");
        assert_eq!(served(&fixture, &[3], &what) == [3], readable, "{what}");
    }
}

/// Ü93: what is said about a shared copy counts for every version with its text, however many versions ago
/// the copy was made.
#[test]
fn a_judgment_of_a_shared_copy_reaches_every_version_of_its_text() {
    for (original, level, text, readable) in [
        (2, "banal", BICYCLE, true),
        (2, "personal", BICYCLE, false),
        (3, "personal", BICYCLE, false),
        (4, "personal", BICYCLE, false),
        (2, "personal", "Banal bicycle notes", true),
        (77, "personal", BICYCLE, true),
    ] {
        let copy = Card(5, text, OTHER_DIRECT, "dm", level, "llm");
        let cards = [CASES[0], banal(2), banal(3), banal(4), copy];
        let fixture = plugin_with(&weighting("active"), &cards, &|number, row| match number {
            2 | 5 => row.status = "superseded".into(),
            3 => {
                row.status = "superseded".into();
                row.previous_version = id(2);
            }
            4 => row.previous_version = id(3),
            _ => {}
        });
        append_plugin_values(
            &fixture.root.join("db/current/agent"),
            &[
                ("sourceMemoryId", "''"),
                ("sourceAgentId", "'agent'"),
                ("shareIdempotencyKey", "''"),
                ("shareProvenance", "''"),
            ],
        );
        sql_update(&fixture, 5, "sourceMemoryId", &id(original));
        let what = format!("{level} copy of {original}: {text}");
        assert_eq!(served(&fixture, &[4], &what) == [4], readable, "{what}");
    }
}

/// Ü93: a verdict of the file about a card counts for what it was merged into, and one about a shared copy
/// for the original, which has the same text.
#[test]
fn a_verdict_reaches_merged_cards_and_the_original_of_a_copy() {
    let cards = [CASES[0], banal(2), banal(3)];
    let fixture = plugin_with(&weighting("active"), &cards, &|number, row| match number {
        2 => row.status = "superseded".into(),
        3 => row.merged_from = json!([id(2)]).to_string(),
        _ => {}
    });
    for (about, readable) in [(2, false), (500, true)] {
        verdict_file(&fixture, &whole(about, "confidential"));
        assert_eq!(served(&fixture, &[3], "merged") == [3], readable, "{about}");
    }

    let fixture = native(&weighting("active"), &[CASES[0], banal(2)], &|_, _| {});
    let pools = share_with_both(&fixture, 2);
    for table in pools.iter().chain([&fixture.root.join("db/current/agent")]) {
        judged_columns(table, "banal");
    }
    sql_update(&fixture, 1, "sessionKey", OWN);
    let pool = Store::open(&pools[0], OpenMode::ReadOnly, None).unwrap();
    let copy = pool.copies_of(&[&id(2)]).unwrap()[0]["id"].clone();
    for (about, readable) in [(copy, false), (json!(id(500)), true)] {
        let line = json!({"id":about,"sensitivity":"confidential","at":1});
        verdict_file(&fixture, &line.to_string());
        for entry in ["recall", "compare", "show"] {
            let served = without_read_lock(|| fixture.served(entry, &fixture.direct()));
            assert!(served.contains(&1), "{entry}: {served:?}");
            assert_eq!(served.contains(&2), readable, "{entry}: {about}");
        }
    }
}

/// Ü94: a damaged line costs its own verdict, and nothing it hides lets a card go. What names a card holds
/// back that card alone. What names none holds back every card without a verdict of its own.
#[test]
fn a_damaged_line_of_the_verdict_file_makes_nothing_milder() {
    let named = id(31);
    let line = |text: &str| text.to_owned() + "\n";
    let torn = |rest: &str| format!(r#"{{"id":"{named}""#) + rest + "\n";
    let all: &[u128] = &[2, 3, 31];
    let without_31: &[u128] = &[2, 3];
    let judged: &[u128] = &[3];
    let fixture = plugin(
        &weighting("active"),
        &[CASES[0], banal(2), banal(3), banal(31)],
    );
    for (what, damage, expected) in [
        ("nothing", String::new(), all),
        ("damaged bytes", line("\0\0\0\0"), judged),
        ("no JSON", line("not a line of this file"), judged),
        ("a list", line("[1,2]"), judged),
        ("no id", line(r#"{"sensitivity":"confidential"}"#), judged),
        (
            "a blank id",
            line(r#"{"id":" ","sensitivity":"banal"}"#),
            judged,
        ),
        ("cut off behind the id", torn(r#","sensi"#), without_31),
        (
            "cut off in the level",
            torn(r#","sensitivity":"confid"#),
            without_31,
        ),
        ("no level", torn(r#","at":1}"#), without_31),
        (
            "an unknown level",
            torn(r#","sensitivity":"secret"}"#),
            without_31,
        ),
        (
            "the next line right behind it",
            format!(r#"{{"id":"{named}","sensi"#) + &whole(3, "banal"),
            without_31,
        ),
        (
            "cut off in the id",
            line(&format!(r#"{{"id":"{}"#, &named[..35])),
            without_31,
        ),
        ("cut off before the id", line(r#"{"id"#), all),
        (
            "judged again behind it",
            torn(r#","sensi"#) + &whole(31, "banal"),
            all,
        ),
        (
            "judged before it",
            whole(31, "banal") + &torn(r#","sensi"#),
            without_31,
        ),
    ] {
        verdict_file(&fixture, &(whole(3, "banal") + &damage));
        reported::take();
        assert_eq!(served(&fixture, &[2, 3, 31], what), expected, "{what}");
        // Only what concerns every card is worth a record of its own in the log.
        let trouble = reported::take();
        let damaged = trouble.contains(&("recall", "imported-verdicts-damaged"));
        assert_eq!(damaged, expected == judged, "{what}: {trouble:?}");
    }
    // A damaged byte costs its line, not the file. This one is the last of the id.
    let bytes = [
        whole(3, "banal").as_bytes(),
        format!(r#"{{"id":"{}"#, &named[..35]).as_bytes(),
        &b"\xff\",\"sensitivity\":\"confidential\",\"at\":1}\n"[..],
    ]
    .concat();
    verdict_file(&fixture, bytes);
    assert_eq!(served(&fixture, &[2, 3, 31], "a byte"), judged);
    // Suspected is counted apart from found.
    for (content, counted) in [
        (
            "\0\n".to_owned(),
            " private=0 unjudged=0 notCurrent=0 presumed=3 ",
        ),
        (
            whole(2, "confidential") + &torn(""),
            " private=1 unjudged=0 notCurrent=0 presumed=1 ",
        ),
    ] {
        verdict_file(&fixture, &content);
        reports::take();
        without_read_lock(|| fixture.served("recall", &fixture.direct()));
        let lines = reports::take();
        assert!(lines[0].contains(counted), "{lines:?}");
    }
    // The default changes no answer, whatever is lost.
    let fixture = plugin(&weighting("shadow"), &[CASES[0], banal(2)]);
    verdict_file(&fixture, "\0\0\0\0\n");
    assert_eq!(served(&fixture, &[2], "shadow"), [2]);
}

/// Without the mark a verdict of the file was given after 600 UTF-16 units. About a longer text it is no
/// verdict of the card, so it does not free it from a line that names nobody.
#[test]
fn a_verdict_without_the_mark_counts_for_a_short_text_only() {
    for (units, full, readable) in [(600, false, true), (601, false, false), (601, true, true)] {
        let text = "Garten und Beete ".repeat(40)[..units].to_owned();
        let cards = [CASES[0], banal(2)];
        let fixture = plugin_with(&weighting("active"), &cards, &|number, row| {
            if number == 2 {
                row.text.clone_from(&text);
            }
        });
        let mut line = json!({"id":id(2),"sensitivity":"banal","at":1});
        if full {
            line["full"] = json!(true);
        }
        verdict_file(&fixture, &format!("{line}\n\0\0\n"));
        let what = format!("{units} units, full: {full}");
        assert_eq!(served(&fixture, &[2], &what) == [2], readable, "{what}");
    }
}
