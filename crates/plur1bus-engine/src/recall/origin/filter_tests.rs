//! The decision and the ranking alone, against the recorded answers of the plugin and the rulings.
//! What the read paths do with them is tested through the entries in `rpc/engine_origin_tests.rs`.
#![allow(clippy::unwrap_used, reason = "isolated fixture errors are fatal")]

use super::super::chat::ChatKey;
use super::*;

const DIRECT: &str = "agent:main:telegram:default:direct:alpha";

fn fixtures() -> Value {
    serde_json::from_str(include_str!(
        "../../../tests/fixtures/recall/chat-origin.json"
    ))
    .unwrap()
}

fn s(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn row(id: &str, text: &str) -> MemoryRow {
    let schema: Value =
        serde_json::from_str(include_str!("../../../schema/engine-contract.schema.json")).unwrap();
    let mut fields = serde_json::Map::new();
    for (name, definition) in schema["$defs"]["MemoryRow"]["properties"]
        .as_object()
        .unwrap()
    {
        let value = match definition["type"].as_str().unwrap() {
            "string" => json!(""),
            "number" => json!(0),
            "boolean" => json!(false),
            "array" => json!([]),
            _ => Value::Null,
        };
        fields.insert(name.clone(), value);
    }
    let mut row: MemoryRow = serde_json::from_value(Value::Object(fields)).unwrap();
    row.id = id.into();
    row.text = text.into();
    row
}

fn filter(session_key: &str, mode: Mode) -> OriginFilter {
    let mut filter = OriginFilter::asked_by(
        RequestChat::of(ChatKey::from_session_key(session_key)),
        Surface::Recall,
        mode,
        Path::new("unused"),
    );
    // As with no sidecar file.
    filter.imported = OnceLock::from(Some(ImportedVerdicts::default()));
    filter
}

fn decide(asked: &str, columns: &Value) -> Verdict {
    filter(asked, Mode::Active).decide(&row("card", "Die Bank ist blau."), columns, true)
}

/// The plugin's 168 recorded single decisions: chat kinds, origins, levels and sources. The filter never
/// keeps what the plugin removes, and every card it removes on top is one of three named kinds.
#[test]
fn recorded_single_decisions_are_never_milder_than_the_plugin() {
    let f = fixtures();
    let cases = f["singles"].as_array().unwrap();
    assert_eq!(cases.len(), 168);
    let (mut equal, mut stricter) = (0, 0);
    for case in cases {
        let candidate = &f["candidates"][s(&case["name"])];
        let chat = s(&case["chat"]);
        let columns = json!({"sessionKey":candidate[0],"origin":candidate[1],
            "sensitivity":case["level"],"sensitivitySource":case["source"]});
        let verdict = decide(s(&f["sessions"][chat]), &columns);
        let plugin = case["ranked"].as_array().unwrap().first();
        if verdict.keeps() == plugin.is_some() {
            equal += 1;
            if let Some(ranked) = plugin {
                let recorded = ranked[2].as_f64().unwrap();
                // The one weight that differs: a doubt about the origin does not pay.
                let expected = if ranked[1] == "unknown" {
                    0.35
                } else {
                    recorded
                };
                assert_eq!(verdict.weight, expected, "{case}");
                assert!(verdict.weight <= recorded, "{case}");
            }
            continue;
        }
        assert!(!verdict.keeps(), "milder than the plugin: {case}");
        let by_rules = case["level"] == "banal" && case["source"] == "rules";
        let personal = case["level"] == "personal";
        let old_model = chat != "direct" && case["source"] == "llm";
        assert!(by_rules || personal || old_model, "{case}");
        stricter += 1;
    }
    assert_eq!((equal, stricter), (119, 49));
}

const RECORDED_DIRECT: &str = "agent:fixture:telegram:fixture:direct:alpha";

/// The recorded rankings with the plugin's cap of five, cut to the asked length as the plugin's caller
/// cuts them.
#[test]
fn recorded_rankings_keep_order_and_cap() {
    let f = fixtures();
    let mut compared = 0;
    for case in f["rankings"]["cases"].as_array().unwrap() {
        let options = &case["options"];
        if options["maxForeignPerBlock"]
            .as_u64()
            .is_some_and(|cap| cap != MAX_FOREIGN as u64)
        {
            continue;
        }
        let pool = f["rankings"]["pools"][s(&case["pool"])].as_array().unwrap();
        let asked = filter(RECORDED_DIRECT, Mode::Active);
        let mut wrappers = pool
            .iter()
            .map(|item| {
                let verdict = asked.decide(
                    &row(s(&item["entry"]["id"]), "Die Bank ist blau."),
                    &item["entry"],
                    true,
                );
                let mut item = item.clone();
                // The plugin prefers a score it weighted before; the native merge has no such field.
                if let Some(base) = item["weightedScore"].as_f64() {
                    item["rerankScore"] = json!(base);
                }
                item[MARK] = json!(verdict);
                item
            })
            .collect::<Vec<_>>();
        asked.settle_wrappers(&mut wrappers);
        assert!(wrappers.iter().all(|item| item.get(MARK).is_none()));
        let limit = usize::try_from(options["limit"].as_u64().unwrap()).unwrap();
        let got = wrappers
            .iter()
            .map(|item| s(&item["entry"]["id"]))
            .take(limit)
            .collect::<Vec<_>>();
        let recorded = case["ranked"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| s(&item[0]))
            .take(limit)
            .collect::<Vec<_>>();
        assert_eq!(got, recorded, "{case}");
        compared += 1;
    }
    assert_eq!(compared, 12);
}

#[test]
fn an_unknown_origin_weighs_as_little_as_a_foreign_direct_chat() {
    for (relation, expected) in [
        (Relation::SameChat, 1.0),
        (Relation::GroupInDirect, 0.85),
        (Relation::OtherGroup, 0.5),
        (Relation::ForeignDirect, 0.35),
        (Relation::Unknown, 0.35),
    ] {
        assert_eq!(weight(relation), expected, "{relation:?}");
    }
    // A legacy row without any origin, judged banal by a model.
    let verdict = decide(
        DIRECT,
        &json!({"sensitivity":"banal","sensitivitySource":"llm"}),
    );
    assert!(verdict.keeps());
    assert_eq!(verdict.weight, 0.35);
}

/// R6, O6 and O7: only a current judgment counts outside a direct chat, and there is none yet.
#[test]
fn a_stored_model_word_does_not_count_outside_a_direct_chat() {
    let columns = json!({"sessionKey":"agent:main:telegram:default:group:tree","origin":"group",
        "sensitivity":"banal","sensitivitySource":"llm"});
    assert_eq!(decide(DIRECT, &columns).outcome, Outcome::Released);
    for asked in [
        "agent:main:telegram:default:group:garden",
        "agent:main:telegram:default:channel:garden",
        "",
    ] {
        let verdict = decide(asked, &columns);
        assert_eq!(verdict.outcome, Outcome::NotCurrent, "{asked:?}");
        assert!(!verdict.keeps());
    }
}

#[test]
fn a_row_that_cannot_be_read_back_is_private() {
    for asked in [DIRECT, "agent:main:telegram:default:group:garden", ""] {
        let verdict = decide(asked, &Value::Null);
        assert_eq!(verdict.outcome, Outcome::Private);
        assert!(!verdict.keeps());
    }
}

/// A shared copy has an id of its own; the plugin's verdict names the original.
#[test]
fn a_verdict_about_the_original_holds_for_a_shared_copy() {
    let columns = |source: &str| {
        json!({"sessionKey":"agent:main:telegram:default:group:tree","origin":"group",
            "sensitivity":"banal","sensitivitySource":"llm","sourceMemoryId":source})
    };
    let mut asked = filter(DIRECT, Mode::Active);
    let verdicts = ImportedVerdicts::from_jsonl(r#"{"id":"original","sensitivity":"personal"}"#);
    asked.imported = OnceLock::from(Some(verdicts));
    let outcome = |source| {
        asked
            .decide(&row("copy", "Die Bank ist blau."), &columns(source), true)
            .outcome
    };
    assert_eq!(outcome("original"), Outcome::Private);
    assert_eq!(outcome("another"), Outcome::Released);
}

/// Of two answers about one card the stricter outcome counts, and the lower weight where they agree.
#[test]
fn the_stricter_answer_wins_in_either_order() {
    let verdict = |outcome, weight| Verdict {
        outcome,
        weight,
        enforced: true,
    };
    let rising = [
        verdict(Outcome::SameChat, 1.),
        verdict(Outcome::SameChat, UNADDRESSED),
        verdict(Outcome::Released, 0.85),
        verdict(Outcome::Released, 0.35),
        verdict(Outcome::Unjudged, 0.85),
        verdict(Outcome::Private, 1.),
    ];
    for (at, milder) in rising.iter().enumerate() {
        for stricter in &rising[at..] {
            assert_eq!(milder.stricter(*stricter), *stricter);
            assert_eq!(stricter.stricter(*milder), *stricter);
        }
    }
}

fn ranked(number: usize, score: f64, outcome: Outcome) -> Ranked<usize> {
    let weight = if outcome == Outcome::SameChat {
        1.
    } else {
        0.35
    };
    Ranked {
        item: number,
        score: Some(score),
        verdict: Verdict {
            outcome,
            weight,
            enforced: true,
        },
    }
}

/// R4 against what the plugin recorded: a message that was not said to the assistant counts 0.8, in its own
/// chat and on top of the weight of another one. Only the word `false` says so, only in a group or a channel,
/// and never about what the assistant said.
#[test]
fn what_was_not_said_to_the_assistant_counts_less_as_recorded() {
    let f = fixtures();
    let (mut compared, mut less) = (0, 0);
    for case in f["boundaries"].as_array().unwrap() {
        let entry = &case["entry"];
        // The others are about something else, or about a weight that was configured.
        if entry["sourceMessageRole"].is_null() {
            continue;
        }
        let mut card = row(s(&entry["id"]), "Die Bank ist blau.");
        card.source_message_role = s(&entry["sourceMessageRole"]).into();
        let asked = filter(s(&f["sessions"][s(&case["chat"])]), Mode::Active);
        let recorded = &case["ranked"][0];
        let plugin = match s(&recorded[1]) {
            "sameChat" => 1.,
            "groupInDirect" => 0.85,
            "otherGroup" | "unknown" => 0.5,
            other => {
                assert_eq!(other, "foreignDirect", "{case}");
                0.35
            }
        };
        let factor = recorded[2].as_f64().unwrap() / plugin;
        let expected = weight(asked.relation_of(entry)) * factor;
        let found = asked.decide(&card, entry, true).weight;
        assert!((found - expected).abs() < 1e-9, "{found} {expected} {case}");
        compared += 1;
        less += usize::from(factor < 0.9);
    }
    assert_eq!((compared, less), (22, 8));
}

/// In the asking chat it changes score and order like any other weight, and nothing else: the card stays, and
/// it takes none of the places for other chats.
#[test]
fn an_unaddressed_message_of_the_asking_chat_is_lowered_and_stays() {
    let item = |number: usize, score: f64, weight: f64| {
        let mut item = ranked(number, score, Outcome::SameChat);
        item.verdict.weight = weight;
        item
    };
    let items = || {
        vec![
            item(0, 1.0, UNADDRESSED),
            item(1, 0.9, 1.),
            item(2, -0.1, UNADDRESSED),
            item(3, -0.11, 1.),
        ]
    };
    let order = |mode| {
        let kept = filter(DIRECT, mode).settle(items());
        kept.iter().map(|item| item.item).collect::<Vec<_>>()
    };
    assert_eq!(order(Mode::Active), [1, 0, 3, 2]);
    assert_eq!(order(Mode::Shadow), [0, 1, 2, 3]);
    let many = (0..2 * MAX_FOREIGN)
        .map(|number| item(number, 1.0, UNADDRESSED))
        .collect();
    let kept = filter(DIRECT, Mode::Active).settle(many);
    assert_eq!(kept.len(), 2 * MAX_FOREIGN);

    let verdict = |weight| item(0, 0., weight).verdict;
    let mut wrappers = vec![
        json!({"entry":{"id":"a"},"score":0.5,"rerankScore":1.0,"_origin":verdict(UNADDRESSED)}),
        json!({"entry":{"id":"b"},"score":0.5,"rerankScore":0.7,"_origin":verdict(1.)}),
    ];
    filter(DIRECT, Mode::Active).settle_wrappers(&mut wrappers);
    assert_eq!(
        wrappers,
        [
            json!({"entry":{"id":"a"},"score":UNADDRESSED,"rerankScore":UNADDRESSED}),
            json!({"entry":{"id":"b"},"score":0.5,"rerankScore":0.7}),
        ]
    );
}

/// Cosine and some rerankers score below zero. A weight must not lift such a card.
#[test]
fn a_negative_score_is_lowered_as_well() {
    let items = vec![
        ranked(0, -0.4, Outcome::Released),
        ranked(1, -0.3, Outcome::Released),
        ranked(2, -0.2, Outcome::SameChat),
        ranked(3, -0.35, Outcome::SameChat),
    ];
    let kept = filter(DIRECT, Mode::Active).settle(items);
    let order = kept.iter().map(|item| item.item).collect::<Vec<_>>();
    assert_eq!(order, [2, 3, 1, 0]);
}

/// A later arm that adds hits behind the filter's back serves nothing in `active`.
#[test]
fn a_wrapper_the_filter_never_saw_is_dropped_in_active_only() {
    let wrappers = || vec![json!({"entry":{"id":"arm"},"score":1.0})];
    let mut active = wrappers();
    filter(DIRECT, Mode::Active).settle_wrappers(&mut active);
    assert!(active.is_empty());
    let mut shadow = wrappers();
    filter(DIRECT, Mode::Shadow).settle_wrappers(&mut shadow);
    assert_eq!(shadow, wrappers());
}

#[test]
fn the_mode_is_shadow_unless_the_configuration_says_active() {
    for (config, surface, expected) in [
        (Value::Null, Surface::Recall, Mode::Shadow),
        (json!({}), Surface::List, Mode::Shadow),
        (json!({"mode":"active"}), Surface::Show, Mode::Active),
        (
            json!({"mode":"active","warm":"shadow"}),
            Surface::Warm,
            Mode::Shadow,
        ),
        (
            json!({"mode":"shadow","list":"active"}),
            Surface::List,
            Mode::Active,
        ),
        (
            json!({"mode":"shadow","list":"active"}),
            Surface::Show,
            Mode::Shadow,
        ),
        // A word of recall alone, and `shadow` until a plugin's table is asked for.
        (
            json!({"mode":"active","recall":"imported"}),
            Surface::Recall,
            Mode::Shadow,
        ),
        (
            json!({"mode":"active","recall":"imported"}),
            Surface::List,
            Mode::Active,
        ),
        // What the schema refuses is read as the stricter mode, never as "do nothing".
        (json!({"mode":"off"}), Surface::Recall, Mode::Active),
        (json!({"mode":false}), Surface::Recall, Mode::Active),
    ] {
        assert_eq!(Mode::resolve(&config, surface), expected, "{config}");
    }
}

/// The short way out before the rules gives the same answer as the full assessment.
#[test]
fn sparing_the_rules_never_changes_an_answer() {
    let recorded: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/recall/sensitivity-rules.json"
    ))
    .unwrap();
    let samples = recorded["samples"].as_array().unwrap();
    assert_eq!(samples.len(), 600);
    let blank = row("card", "");
    let asked = filter(DIRECT, Mode::Active);
    let mut released = 0;
    for sample in samples {
        let mut card = blank.clone();
        card.text = s(&sample[0]).to_owned();
        for (level, source) in [
            ("", ""),
            ("banal", "llm"),
            ("banal", "rules"),
            ("personal", "llm"),
            ("other", ""),
        ] {
            let columns = json!({"sensitivity":level,"sensitivitySource":source});
            let full = sensitivity::effective(
                SensitivityColumns::from_json_row(&columns),
                &Card {
                    id: &card.id,
                    text: &card.text,
                    summary: None,
                },
                None,
                None,
            );
            let verdict = asked.decide(&card, &columns, true);
            assert_eq!(verdict.keeps(), full.may_leave_chat(), "{level} {source}");
            released += usize::from(verdict.keeps());
        }
    }
    assert!(released > 0 && released < 600, "{released}");
}

/// The budget and the renderer read `rerankScore` and `score`; the lowered value stands in both.
#[test]
fn a_lowered_score_reaches_both_fields() {
    let asked = filter(DIRECT, Mode::Active);
    let columns = json!({"sessionKey":"agent:main:telegram:default:group:tree","origin":"group",
        "sensitivity":"banal","sensitivitySource":"llm"});
    let verdict = asked.decide(&row("card", "Die Bank ist blau."), &columns, true);
    let mut wrappers = vec![
        json!({"entry":{"id":"a"},"score":0.4,"rerankScore":0.8,"_origin":verdict}),
        json!({"entry":{"id":"b"},"score":0.6,"_origin":verdict}),
    ];
    asked.settle_wrappers(&mut wrappers);
    assert_eq!(
        wrappers,
        [
            json!({"entry":{"id":"a"},"score":0.8 * 0.85,"rerankScore":0.8 * 0.85}),
            json!({"entry":{"id":"b"},"score":0.6 * 0.85}),
        ]
    );
}

/// A verdict file beyond the limit is no verdict file, and a missing one is no verdict.
#[test]
fn an_oversized_verdict_file_cannot_be_read() {
    let scratch = tempfile::tempdir().unwrap();
    let base = scratch.path().canonicalize().unwrap();
    assert!(read_verdicts(&base, 10).unwrap() == ImportedVerdicts::default());
    std::fs::create_dir(base.join("_sensitivity")).unwrap();
    let line = r#"{"id":"card","sensitivity":"confidential"}"#;
    std::fs::write(base.join("_sensitivity/verdicts.jsonl"), line).unwrap();
    let limit = line.len() as u64;
    assert!(read_verdicts(&base, limit).unwrap().objects_to("card"));
    assert!(read_verdicts(&base, limit - 1).is_err());
}
