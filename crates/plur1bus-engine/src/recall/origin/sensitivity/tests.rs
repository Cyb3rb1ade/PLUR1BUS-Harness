use super::*;
use serde_json::json;

fn recording() -> Value {
    serde_json::from_str(include_str!(
        "../../../../tests/fixtures/recall/sensitivity-rules.json"
    ))
    .unwrap()
}

fn card(text: &str) -> Card<'_> {
    Card {
        id: "card-1",
        text,
        summary: None,
    }
}

fn level_of(text: &str) -> Level {
    classify_by_rules(text).level
}

/// A Harness store stand-in that knows one verdict for one card and one text.
struct Known {
    id: &'static str,
    text: &'static str,
    verdict: HarnessVerdict,
}

impl SensitivitySource for Known {
    fn verdict(&self, card: &Card<'_>) -> Option<HarnessVerdict> {
        (card.id == self.id && card.text == self.text).then(|| self.verdict.clone())
    }
}

fn harness(source: &str, categories: &[&str]) -> HarnessVerdict {
    HarnessVerdict {
        categories: categories.iter().map(|c| (*c).to_owned()).collect(),
        source: source.to_owned(),
    }
}

const BANAL: &str = "Der Zug fährt um acht.";
const CONFIDENTIAL: &str = "Mein Hausarzt hat eine Diagnose gestellt.";
const PERSONAL: &str = "Ich habe meine Mutter besucht.";

// R11: levels.

#[test]
fn levels_are_ordered_and_parsed_like_the_plugin() {
    assert!(Level::Unclassified < Level::Banal);
    assert!(Level::Banal < Level::Personal);
    assert!(Level::Personal < Level::Confidential);
    for (text, expected) in [
        ("banal", Level::Banal),
        (" Personal ", Level::Personal),
        ("CONFIDENTIAL", Level::Confidential),
        ("\u{a0}banal\u{feff}", Level::Banal),
        ("", Level::Unclassified),
        ("secret", Level::Unclassified),
        ("banal personal", Level::Unclassified),
        ("vertraulich", Level::Unclassified),
    ] {
        assert_eq!(Level::parse(text), expected, "{text:?}");
    }
    for level in [Level::Banal, Level::Personal, Level::Confidential] {
        assert_eq!(Level::parse(level.as_str()), level);
    }
    assert_eq!(Level::Unclassified.as_str(), "");
}

// R11: the rule classifier.

#[test]
fn the_rule_tables_equal_the_tables_recorded_from_the_plugin() {
    assert!(lexicon_available());
    let recorded = recording();
    let confidential = recorded["confidential"].as_array().unwrap();
    assert_eq!(confidential.len(), tables::CONFIDENTIAL.len());
    for (entry, (label, patterns)) in confidential.iter().zip(tables::CONFIDENTIAL) {
        assert_eq!(entry[0], label);
        let expected = entry[1].as_array().unwrap();
        assert_eq!(expected.len(), patterns.len(), "{label}");
        for (item, (source, flags)) in expected.iter().zip(patterns) {
            assert_eq!(item[0], *source, "{label}");
            assert_eq!(item[1], *flags, "{label}");
        }
    }
    let personal = recorded["personal"].as_array().unwrap();
    assert_eq!(personal.len(), tables::PERSONAL.len());
    for (item, (source, flags)) in personal.iter().zip(tables::PERSONAL) {
        assert_eq!(
            (item[0].as_str().unwrap(), item[1].as_str().unwrap()),
            (source, flags)
        );
    }
}

#[test]
fn the_rules_decide_like_the_plugin_on_the_recorded_texts() {
    let recorded = recording();
    let samples = recorded["samples"].as_array().unwrap();
    assert_eq!(samples.len(), 600);
    let mut differing = Vec::new();
    for (index, sample) in samples.iter().enumerate() {
        let got = classify_by_rules(sample[0].as_str().unwrap());
        let categories = sample[2]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c.as_str().unwrap())
            .collect::<Vec<_>>();
        if got.level.as_str() != sample[1].as_str().unwrap() || got.categories != categories {
            differing.push((index, sample[0].clone()));
        }
    }
    assert!(
        differing.is_empty(),
        "{} differ, first {:?}",
        differing.len(),
        &differing[..differing.len().min(3)]
    );
}

#[test]
fn each_confidential_category_is_found() {
    let key = format!("ghp_{}", "a".repeat(20));
    for (text, category) in [
        ("Die Diagnose kam gestern.", "health"),
        ("Mein Gehalt reicht nicht.", "finance"),
        ("IBAN DE89 3704 0044 0532 0130 00 bitte merken", "finance"),
        ("Nach der Trennung zog sie aus.", "relationship"),
        ("Es gab Streit mit meiner Mutter.", "family"),
        ("Das Passwort ist hunter2hunter2", "credentials"),
        (key.as_str(), "credentials"),
        ("Er wohnt Musterstraße 12 in der Stadt.", "address"),
        ("Der Anwalt schrieb zurück.", "legal"),
    ] {
        let got = classify_by_rules(text);
        assert_eq!(got.level, Level::Confidential, "{text}");
        assert!(
            got.categories.contains(&category),
            "{text}: {:?}",
            got.categories
        );
    }
}

#[test]
fn a_text_with_no_category_and_few_personal_signals_is_not_confidential() {
    assert_eq!(level_of(BANAL), Level::Banal);
    assert_eq!(level_of(""), Level::Banal);
    assert_eq!(level_of("ich"), Level::Banal);
    assert_eq!(level_of(PERSONAL), Level::Personal);
    assert_eq!(level_of("my family is at home"), Level::Personal);
    assert_eq!(level_of(CONFIDENTIAL), Level::Confidential);
}

#[test]
fn text_is_normalized_and_word_boundaries_follow_the_flags() {
    // A decomposed letter is the same text after NFC.
    assert_eq!(
        level_of("Meine Hausa\u{308}rztin sagte es."),
        Level::Confidential
    );
    assert_eq!(level_of("Meine Hausärztin sagte es."), Level::Confidential);
    // `\b` is ASCII-only in JavaScript: no boundary between a space and `Ä`, so a word that starts
    // with it has no match there. The plugin result is the same.
    assert_eq!(level_of("Die Ärztin sagte es."), Level::Banal);
    // The long s is a word character under /iu, so these are not word starts or ends there.
    assert_eq!(level_of("\u{17f}Diagnose"), Level::Banal);
    assert_eq!(level_of("Diagno\u{17f}e"), Level::Confidential);
    // The Kelvin sign is K after NFC: no boundary between a digit and the letter.
    assert_eq!(level_of("Fiktivweg 0\u{212a}"), Level::Banal);
    // The case-sensitive address pattern does not fold the long s.
    assert_eq!(level_of("Fiktivweg 0\u{17f}"), Level::Confidential);
}

#[test]
fn text_and_summary_are_judged_one_at_a_time() {
    let columns = SensitivityColumns::new("banal", "rules");
    // One personal signal in each field is not two in one.
    let split = Card {
        id: "c",
        text: "Wir sind da.",
        summary: Some("Die Mutter auch."),
    };
    assert_eq!(effective(columns, &split, None), Level::Banal);
    // A confidential summary raises the level of the card.
    let summary = Card {
        id: "c",
        text: BANAL,
        summary: Some(CONFIDENTIAL),
    };
    assert_eq!(effective(columns, &summary, None), Level::Confidential);
}

// R11: the stored columns.

#[test]
fn plugin_columns_are_read_like_the_plugin_reads_them() {
    for (level, source, expected_level, expected_source) in [
        ("banal", "rules", Level::Banal, ColumnSource::Rules),
        ("personal", "llm", Level::Personal, ColumnSource::Llm),
        (
            " Confidential ",
            " LLM ",
            Level::Confidential,
            ColumnSource::Llm,
        ),
        ("banal", "", Level::Banal, ColumnSource::Rules),
        ("banal", "model", Level::Banal, ColumnSource::Rules),
        ("", "llm", Level::Unclassified, ColumnSource::None),
        ("secret", "rules", Level::Unclassified, ColumnSource::None),
    ] {
        let got = SensitivityColumns::new(level, source);
        assert_eq!(
            (got.level(), got.source()),
            (expected_level, expected_source),
            "{level:?} {source:?}"
        );
    }
    let row =
        json!({ "id": "x", "text": "t", "sensitivity": "personal", "sensitivitySource": "llm" });
    assert_eq!(
        SensitivityColumns::from_json_row(&row).level(),
        Level::Personal
    );
    assert_eq!(
        SensitivityColumns::from_json_row(&json!({})).level(),
        Level::Unclassified
    );
    assert_eq!(
        SensitivityColumns::from_json_row(&json!({ "sensitivity": null })).level(),
        Level::Unclassified
    );
}

#[test]
fn a_column_that_is_not_text_is_unclassified() {
    for row in [
        json!({ "sensitivity": 1 }),
        json!({ "sensitivity": ["banal"] }),
        json!({ "sensitivity": "banal", "sensitivitySource": 7 }),
        json!({ "sensitivity": true }),
        json!("banal"),
        json!(null),
    ] {
        assert_eq!(
            SensitivityColumns::from_json_row(&row).level(),
            Level::Unclassified,
            "{row}"
        );
    }
}

// R11: the strictest value.

#[test]
fn the_strictest_of_column_and_current_rules_wins() {
    let by = |level: &str, text: &str| {
        effective(SensitivityColumns::new(level, "rules"), &card(text), None)
    };
    assert_eq!(by("banal", CONFIDENTIAL), Level::Confidential);
    assert_eq!(by("personal", CONFIDENTIAL), Level::Confidential);
    assert_eq!(by("confidential", BANAL), Level::Confidential);
    assert_eq!(by("confidential", PERSONAL), Level::Confidential);
    assert_eq!(by("banal", PERSONAL), Level::Personal);
    assert_eq!(by("personal", BANAL), Level::Personal);
    assert_eq!(by("banal", BANAL), Level::Banal);
}

#[test]
fn a_stored_model_verdict_never_lowers_the_current_rule_level() {
    for level in ["banal", "personal"] {
        let columns = SensitivityColumns::new(level, "llm");
        assert_eq!(columns.source(), ColumnSource::Llm);
        assert_eq!(
            effective(columns, &card(CONFIDENTIAL), None),
            Level::Confidential
        );
    }
    // And a model verdict above the rules stays above them.
    let columns = SensitivityColumns::new("confidential", "llm");
    assert_eq!(effective(columns, &card(BANAL), None), Level::Confidential);
}

#[test]
fn a_card_with_no_verdict_stays_unclassified_unless_the_rules_find_it_confidential() {
    for columns in [
        SensitivityColumns::default(),
        SensitivityColumns::new("secret", "rules"),
        SensitivityColumns::from_json_row(&json!({ "sensitivity": 5 })),
    ] {
        assert_eq!(effective(columns, &card(BANAL), None), Level::Unclassified);
        assert_eq!(
            effective(columns, &card(PERSONAL), None),
            Level::Unclassified
        );
        assert_eq!(
            effective(columns, &card(CONFIDENTIAL), None),
            Level::Confidential
        );
    }
}

#[test]
fn harness_categories_map_to_levels_and_the_strictest_wins() {
    for category in [
        "health",
        "financial",
        "credential",
        "identity",
        "relationship",
        "legal",
        "confidential",
    ] {
        assert_eq!(
            harness("rule", &[category]).level(),
            Level::Confidential,
            "{category}"
        );
    }
    assert_eq!(harness("manual", &["personal"]).level(), Level::Personal);
    assert_eq!(
        harness("model", &["personal", "personal"]).level(),
        Level::Personal
    );
    assert_eq!(
        harness("model", &["personal", "legal"]).level(),
        Level::Confidential
    );
    assert_eq!(harness("rule", &[]).level(), Level::Banal);
    // Anything unknown is confidential, never relaxed.
    for unknown in ["Personal", " personal", "family", "other", ""] {
        assert_eq!(
            harness("rule", &[unknown]).level(),
            Level::Confidential,
            "{unknown:?}"
        );
    }
    for source in ["", "llm", "Rule", "unknown"] {
        assert_eq!(
            harness(source, &[]).level(),
            Level::Confidential,
            "{source:?}"
        );
        assert_eq!(
            harness(source, &["personal"]).level(),
            Level::Confidential,
            "{source:?}"
        );
    }
}

#[test]
fn a_harness_verdict_raises_a_level_and_never_lowers_one() {
    let text = BANAL;
    let known = |verdict| Known {
        id: "card-1",
        text,
        verdict,
    };
    for (stored, source_categories, expected) in [
        ("banal", &["legal"][..], Level::Confidential),
        ("banal", &["personal"][..], Level::Personal),
        ("confidential", &[][..], Level::Confidential),
        ("personal", &[][..], Level::Personal),
        ("", &[][..], Level::Banal),
        ("", &["relationship"][..], Level::Confidential),
    ] {
        let source = known(harness("manual", source_categories));
        let columns = SensitivityColumns::new(stored, "rules");
        assert_eq!(
            effective(columns, &card(text), Some(&source)),
            expected,
            "{stored:?} {source_categories:?}"
        );
    }
    // A verdict of the Harness classifies a card nobody judged before.
    let source = known(harness("model", &[]));
    assert_eq!(
        effective(SensitivityColumns::default(), &card(text), Some(&source)),
        Level::Banal
    );
}

#[test]
fn a_harness_verdict_for_another_card_or_another_text_is_not_used() {
    let source = Known {
        id: "card-1",
        text: BANAL,
        verdict: harness("manual", &["legal"]),
    };
    let columns = SensitivityColumns::new("banal", "rules");
    let other_card = Card {
        id: "card-2",
        text: BANAL,
        summary: None,
    };
    assert_eq!(effective(columns, &other_card, Some(&source)), Level::Banal);
    let other_text = Card {
        id: "card-1",
        text: "Ein anderer Satz.",
        summary: None,
    };
    assert_eq!(effective(columns, &other_text, Some(&source)), Level::Banal);
    assert_eq!(
        effective(columns, &card(BANAL), Some(&source)),
        Level::Confidential
    );
    assert_eq!(effective(columns, &card(BANAL), None), Level::Banal);
}
