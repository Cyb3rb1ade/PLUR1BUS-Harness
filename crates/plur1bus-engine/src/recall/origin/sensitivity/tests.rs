use super::rules::{build, classify_by_rules, classify_within, step_budget, Prepared, LEXICON};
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

fn judged(columns: SensitivityColumns, card: &Card<'_>) -> Level {
    effective(columns, card, None, None).level
}

/// Columns holding a model's verdict, the only stored `banal` that is a judgment (R-RS2-k).
fn by_model(level: &str) -> SensitivityColumns {
    SensitivityColumns::new(level, "llm")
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

/// R-RS2-r: the order is one of restriction. Unclassified is above banal and personal.
#[test]
fn levels_are_parsed_like_the_plugin_and_ordered_by_restriction() {
    assert!(Level::Banal < Level::Personal);
    assert!(Level::Personal < Level::Unclassified);
    assert!(Level::Unclassified < Level::Confidential);
    for (text, expected) in [
        ("banal", Some(Level::Banal)),
        (" Personal ", Some(Level::Personal)),
        ("CONFIDENTIAL", Some(Level::Confidential)),
        ("\u{a0}banal\u{feff}", Some(Level::Banal)),
        ("secret", None),
        ("banal personal", None),
        ("vertraulich", None),
    ] {
        match (Level::read(text), expected) {
            (Stored::Is(got), Some(expected)) => assert_eq!(got, expected, "{text:?}"),
            (Stored::Unreadable, None) => {}
            _ => panic!("{text:?}"),
        }
    }
    for blank in ["", "   ", "\u{a0}"] {
        assert!(matches!(Level::read(blank), Stored::Missing), "{blank:?}");
    }
}

// R11: the rule classifier.

#[test]
fn the_rule_tables_equal_the_tables_recorded_from_the_plugin() {
    assert!(LEXICON.is_some());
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
        if word(got.level) != sample[1].as_str().unwrap() || got.categories != categories {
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

fn word(level: Level) -> &'static str {
    match level {
        Level::Banal => "banal",
        Level::Personal => "personal",
        Level::Unclassified => "",
        Level::Confidential => "confidential",
    }
}

/// Every word alternative of every table, each with a text built from it; the expected values are the
/// plugin's (see `alternativesHeader` in the fixture).
#[test]
fn every_word_alternative_decides_like_the_plugin() {
    let recorded = recording();
    let alternatives = recorded["alternatives"].as_array().unwrap();
    assert_eq!(alternatives.len(), 295);
    let whole = recorded["wholePatterns"].as_array().unwrap();
    assert_eq!(whole.len(), 5);
    let mut differing = Vec::new();
    for entry in alternatives.iter().chain(whole) {
        let category = entry[0].as_str().unwrap();
        let index = usize::try_from(entry[1].as_u64().unwrap()).unwrap();
        let (source, _) = if category == "personal" {
            tables::PERSONAL[index]
        } else {
            tables::CONFIDENTIAL
                .iter()
                .find(|(name, _)| *name == category)
                .unwrap()
                .1[index]
        };
        assert!(source.contains(entry[2].as_str().unwrap()), "{entry}");
        let got = classify_by_rules(entry[3].as_str().unwrap());
        let categories = entry[5]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c.as_str().unwrap())
            .collect::<Vec<_>>();
        if word(got.level) != entry[4].as_str().unwrap() || got.categories != categories {
            differing.push(entry);
        }
    }
    assert!(
        differing.is_empty(),
        "{} differ, first {:?}",
        differing.len(),
        &differing[..differing.len().min(3)]
    );
    // The private key header pattern: the sample is put together here, so that no file of the repository
    // holds such a header. The plugin function answers confidential, `credentials`, for it.
    let header = classify_by_rules(concat!("-----", "BEGIN RSA PRIVATE KEY-----"));
    assert_eq!(header.level, Level::Confidential);
    assert_eq!(header.categories, ["credentials"]);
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
    let columns = by_model("banal");
    // One personal signal in each field is not two in one.
    let split = Card {
        id: "c",
        text: "Wir sind da.",
        summary: Some("Die Mutter auch."),
    };
    assert_eq!(judged(columns, &split), Level::Banal);
    // A confidential summary raises the level of the card.
    let summary = Card {
        id: "c",
        text: BANAL,
        summary: Some(CONFIDENTIAL),
    };
    assert_eq!(judged(columns, &summary), Level::Confidential);
}

// R11: the stored columns.

/// (level word, source word) and what the row then says.
#[test]
fn plugin_columns_are_read_like_the_plugin_reads_them() {
    for (level, source, expected) in [
        ("banal", "llm", Level::Banal),
        ("personal", "llm", Level::Personal),
        (" Confidential ", " LLM ", Level::Confidential),
        // R-RS27-4: the rules never judge a card harmless, not even as personal.
        ("personal", "", Level::Unclassified),
        ("personal", "rules", Level::Unclassified),
        ("banal", "rules", Level::Unclassified),
        ("confidential", "rules", Level::Confidential),
        ("", "llm", Level::Unclassified),
        ("", "", Level::Unclassified),
        ("  ", "rules", Level::Unclassified),
    ] {
        let columns = SensitivityColumns::new(level, source);
        assert_eq!(
            judged(columns, &card(BANAL)),
            expected,
            "{level:?} {source:?}"
        );
        assert!(
            !effective(columns, &card(BANAL), None, None)
                .origins()
                .unreadable
        );
    }
    let row =
        json!({ "id": "x", "text": "t", "sensitivity": "personal", "sensitivitySource": "llm" });
    assert_eq!(
        judged(SensitivityColumns::from_json_row(&row), &card(BANAL)),
        Level::Personal
    );
    for blank in [
        json!({}),
        json!({ "sensitivity": null }),
        json!({ "sensitivity": "", "sensitivitySource": null }),
    ] {
        assert_eq!(
            judged(SensitivityColumns::from_json_row(&blank), &card(BANAL)),
            Level::Unclassified,
            "{blank}"
        );
    }
}

/// R-RS2-k: rules that found nothing have not judged a card.
#[test]
fn a_banal_level_of_the_rules_is_no_judgment() {
    for source in ["", "rules", " Rules "] {
        let columns = SensitivityColumns::new("banal", source);
        let got = effective(columns, &card(BANAL), None, None);
        assert_eq!(got.level, Level::Unclassified, "{source:?}");
        assert!(!got.may_leave_chat());
    }
    let got = effective(by_model("banal"), &card(BANAL), None, None);
    assert!(got.may_leave_chat());
}

/// R-RS2-j: a level or source that is there but cannot be read is confidential.
#[test]
fn a_column_that_is_present_but_unreadable_is_confidential() {
    let columns = [
        json!({ "sensitivity": 1 }),
        json!({ "sensitivity": ["banal"] }),
        json!({ "sensitivity": "confidential", "sensitivitySource": 7 }),
        json!({ "sensitivity": "banal", "sensitivitySource": 7 }),
        json!({ "sensitivitySource": ["llm"] }),
        json!({ "sensitivity": true }),
        json!({ "sensitivity": "vertraulich" }),
        json!({ "sensitivity": "secret", "sensitivitySource": "rules" }),
        json!({ "sensitivity": "banal", "sensitivitySource": "model" }),
        json!({ "sensitivity": "", "sensitivitySource": "bogus" }),
        json!("banal"),
        json!(null),
    ];
    // A lenient Harness verdict releases none of them.
    let lenient = Known {
        id: "card-1",
        text: BANAL,
        verdict: harness("manual", &[]),
    };
    for row in columns {
        let columns = SensitivityColumns::from_json_row(&row);
        for harness in [None, Some(&lenient as &dyn SensitivitySource)] {
            let got = effective(columns, &card(BANAL), harness, None);
            assert_eq!(got.level, Level::Confidential, "{row}");
            assert!(got.origins().unreadable, "{row}");
        }
    }
}

// R11: the strictest value.

#[test]
fn the_strictest_of_column_and_current_rules_wins() {
    let by = |level: &str, text: &str| judged(by_model(level), &card(text));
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
        assert_eq!(
            judged(by_model(level), &card(CONFIDENTIAL)),
            Level::Confidential
        );
    }
    // And a model verdict above the rules stays above them.
    assert_eq!(
        judged(by_model("confidential"), &card(BANAL)),
        Level::Confidential
    );
}

#[test]
fn a_card_with_no_verdict_stays_unclassified_unless_the_rules_find_it_confidential() {
    for columns in [
        SensitivityColumns::default(),
        SensitivityColumns::new("banal", "rules"),
        SensitivityColumns::from_json_row(&json!({ "sensitivity": null })),
    ] {
        assert_eq!(judged(columns, &card(BANAL)), Level::Unclassified);
        assert_eq!(judged(columns, &card(PERSONAL)), Level::Unclassified);
        assert_eq!(judged(columns, &card(CONFIDENTIAL)), Level::Confidential);
    }
}

fn level_from(verdict: &HarnessVerdict) -> Option<Level> {
    verdict.judgment().map(|(level, _)| level)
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
            level_from(&harness("rule", &[category])),
            Some(Level::Confidential),
            "{category}"
        );
    }
    assert_eq!(
        level_from(&harness("manual", &["personal"])),
        Some(Level::Personal)
    );
    assert_eq!(
        level_from(&harness("model", &["personal", "personal"])),
        Some(Level::Personal)
    );
    assert_eq!(
        level_from(&harness("model", &["personal", "legal"])),
        Some(Level::Confidential)
    );
    // Anything unknown is confidential, never relaxed.
    for unknown in ["Personal", " personal", "family", "other", ""] {
        assert_eq!(
            level_from(&harness("rule", &[unknown])),
            Some(Level::Confidential),
            "{unknown:?}"
        );
    }
    for source in ["", "llm", "Rule", "unknown"] {
        for categories in [&[][..], &["personal"][..]] {
            assert_eq!(
                level_from(&harness(source, categories)),
                Some(Level::Confidential),
                "{source:?}"
            );
        }
    }
}

/// R-RS2-k: an empty scan is no verdict; an explicit empty verdict of a person or a model is banal.
#[test]
fn a_harness_scan_that_found_nothing_is_no_judgment() {
    assert_eq!(level_from(&harness("rule", &[])), None);
    assert_eq!(level_from(&harness("manual", &[])), Some(Level::Banal));
    assert_eq!(level_from(&harness("model", &[])), Some(Level::Banal));
    for (source, may_leave) in [("rule", false), ("manual", true), ("model", true)] {
        let known = Known {
            id: "card-1",
            text: BANAL,
            verdict: harness(source, &[]),
        };
        for columns in [
            SensitivityColumns::default(),
            SensitivityColumns::new("banal", "rules"),
        ] {
            let got = effective(columns, &card(BANAL), Some(&known), None);
            assert_eq!(got.may_leave_chat(), may_leave, "{source}");
        }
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
        ("personal", &[][..], Level::Banal),
        ("", &[][..], Level::Banal),
        ("", &["relationship"][..], Level::Confidential),
    ] {
        let source = known(harness("manual", source_categories));
        let columns = SensitivityColumns::new(stored, "rules");
        assert_eq!(
            effective(columns, &card(text), Some(&source), None).level,
            expected,
            "{stored:?} {source_categories:?}"
        );
    }
    // A verdict of the Harness classifies a card nobody judged before.
    let source = known(harness("model", &[]));
    assert_eq!(
        effective(
            SensitivityColumns::default(),
            &card(text),
            Some(&source),
            None
        )
        .level,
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
    let columns = by_model("banal");
    let with = |card: &Card<'_>| effective(columns, card, Some(&source), None).level;
    let other_card = Card {
        id: "card-2",
        text: BANAL,
        summary: None,
    };
    assert_eq!(with(&other_card), Level::Banal);
    let other_text = Card {
        id: "card-1",
        text: "Ein anderer Satz.",
        summary: None,
    };
    assert_eq!(with(&other_text), Level::Banal);
    assert_eq!(with(&card(BANAL)), Level::Confidential);
    assert_eq!(judged(columns, &card(BANAL)), Level::Banal);
}

// R-RS2-l: the plugin's sidecar verdicts, carried over.

/// Lines as `lib/sensitivity-queue.js` appends them.
fn line(id: &str, level: &str) -> String {
    format!(r#"{{"id":"{id}","sensitivity":"{level}","at":1766448000000}}"#)
}

fn imported(lines: &[String]) -> ImportedVerdicts {
    ImportedVerdicts::from_jsonl(&format!("{}\n", lines.join("\n")))
}

fn with_imported(columns: SensitivityColumns, verdicts: &ImportedVerdicts) -> Assessment {
    effective(columns, &card(BANAL), None, Some(verdicts))
}

#[test]
fn an_imported_verdict_only_tightens() {
    let none = SensitivityColumns::default;
    for (columns, verdict, expected) in [
        (by_model("banal"), "confidential", Level::Confidential),
        (by_model("banal"), "personal", Level::Personal),
        (by_model("banal"), "banal", Level::Banal),
        (by_model("confidential"), "banal", Level::Confidential),
        (by_model("personal"), "banal", Level::Personal),
        // An imported `banal` or `personal` never releases an unjudged card.
        (none(), "banal", Level::Unclassified),
        (none(), "personal", Level::Unclassified),
        (none(), "confidential", Level::Confidential),
    ] {
        let got = with_imported(columns, &imported(&[line("card-1", verdict)]));
        assert_eq!(got.level, expected, "{columns:?} {verdict}");
    }
    // Another card's verdict is not this card's.
    let other = imported(&[line("card-2", "confidential")]);
    assert_eq!(with_imported(by_model("banal"), &other).level, Level::Banal);
}

#[test]
fn of_several_lines_about_one_card_the_most_restrictive_counts() {
    for order in [["confidential", "banal"], ["banal", "confidential"]] {
        let verdicts = imported(&order.map(|level| line("card-1", level)));
        let got = with_imported(by_model("banal"), &verdicts);
        assert_eq!(got.level, Level::Confidential, "{order:?}");
    }
}

#[test]
fn imported_lines_that_cannot_be_read_never_release_a_card() {
    let naming_no_card = [
        "not json",
        "[1,2]",
        r#"{"sensitivity":"confidential"}"#,
        r#"{"id":"","sensitivity":"confidential"}"#,
        // The plugin takes no number for an id.
        r#"{"id":12,"sensitivity":"confidential"}"#,
    ];
    let naming_one = r#"{"id":"card-9","at":1}"#;
    let lines = [&naming_no_card[..], &[naming_one, ""]].concat();
    let verdicts = imported(&lines.into_iter().map(str::to_owned).collect::<Vec<_>>());
    assert_eq!((verdicts.unreadable_lines(), verdicts.lost_cards()), (5, 1));
    // Each of them may have been about the card.
    for line in naming_no_card {
        let got = with_imported(by_model("banal"), &imported(&[line.to_owned()]));
        assert_eq!(got.level, Level::Confidential, "{line}");
        assert!(got.origins().unreadable && got.presumed(), "{line}");
    }
    for level in [r#""secret""#, "7", r#"["banal"]"#, "true", "null", r#""""#] {
        let verdicts = imported(&[format!(r#"{{"id":"card-1","sensitivity":{level}}}"#)]);
        let got = with_imported(by_model("banal"), &verdicts);
        assert_eq!(got.level, Level::Confidential, "{level}");
        assert!(got.origins().unreadable && got.presumed(), "{level}");
    }
    // A byte order mark hides no line.
    let marked = ImportedVerdicts::from_jsonl(&format!("\u{feff}{}", line("card-1", "personal")));
    let got = with_imported(by_model("banal"), &marked);
    assert_eq!((got.level, got.presumed()), (Level::Personal, false));
}

// Ü92: how much of the text was read.

/// Ordinary words, so many UTF-16 units of them.
fn long(units: usize) -> String {
    "Heute scheint die Sonne. ".repeat(units / 25 + 1)[..units].to_owned()
}

#[test]
fn a_mild_level_in_the_row_counts_for_the_text_the_model_read() {
    let nothing = Level::Unclassified;
    for (text, level, expected) in [
        (long(2_000), "banal", Level::Banal),
        (long(2_001), "banal", nothing),
        (long(2_000), "personal", Level::Personal),
        (long(2_001), "personal", nothing),
        // Units of UTF-16, neither characters nor bytes.
        ("🌱".repeat(1_000), "banal", Level::Banal),
        ("🌱".repeat(1_000) + ".", "banal", nothing),
        // A card without its text proves nothing.
        (String::new(), "banal", nothing),
        // What is private at the start is private.
        (long(2_001), "confidential", Level::Confidential),
        (String::new(), "confidential", Level::Confidential),
    ] {
        let got = effective(by_model(level), &card(&text), None, None);
        let units = text.encode_utf16().count();
        assert_eq!(got.level, expected, "{level}, {units} units");
        assert!(!got.presumed());
        // As good as a card without a level.
        let unjudged = got.origins() == Origins::default();
        assert_eq!(unjudged, expected == nothing, "{level}, {units} units");
    }
}

#[test]
fn an_imported_mild_verdict_counts_for_the_text_the_model_read() {
    for (units, level, whole, expected) in [
        (600, "personal", false, Level::Personal),
        (601, "personal", false, Level::Unclassified),
        (601, "personal", true, Level::Personal),
        // It releases nothing, and what the row says is about the whole text.
        (601, "banal", false, Level::Banal),
        (601, "confidential", false, Level::Confidential),
    ] {
        let mut said: Value = serde_json::from_str(&line("card-1", level)).unwrap();
        if whole {
            said["full"] = json!(true);
        }
        let verdicts = imported(&[said.to_string()]);
        let got = effective(
            by_model("banal"),
            &card(&long(units)),
            None,
            Some(&verdicts),
        );
        assert_eq!(got.level, expected, "{units} {said}");
        assert!(!got.presumed());
    }
}

// Ü93: found confidential, or only suspected.

#[test]
fn a_suspicion_is_marked_and_ends_with_a_judgment_of_the_harness() {
    let lost = imported(&[r#"{"id":"card-1","sensi"#.to_owned()]);
    let nameless = imported(&["\0\0".to_owned()]);
    for (columns, verdicts) in [
        (SensitivityColumns::new("confidential", ""), None),
        (by_model("banal"), Some(&lost)),
        (by_model("banal"), Some(&nameless)),
        (SensitivityColumns::default(), Some(&lost)),
    ] {
        let ask = |source: Option<&dyn SensitivitySource>| {
            effective(columns, &card(BANAL), source, verdicts)
        };
        let told = |source: &str, categories: &[&str]| Known {
            id: "card-1",
            text: BANAL,
            verdict: harness(source, categories),
        };
        let what = format!("{columns:?} {verdicts:?}");
        let alone = ask(None);
        assert_eq!(alone.level, Level::Confidential, "{what}");
        assert!(alone.presumed() && !alone.may_leave_chat(), "{what}");
        // The rules judge nobody harmless.
        assert!(ask(Some(&told("rule", &[]))).presumed(), "{what}");
        for (source, categories, level) in [
            ("model", &[][..], Level::Banal),
            ("manual", &[][..], Level::Banal),
            ("model", &["personal"][..], Level::Personal),
            ("model", &["legal"][..], Level::Confidential),
        ] {
            let got = ask(Some(&told(source, categories)));
            assert_eq!(got.level, level, "{what} {source}");
            assert!(!got.presumed(), "{what} {source}");
        }
    }
}

/// Ü93: what somebody found confidential stays, whatever a later judgment says.
#[test]
fn a_finding_is_no_suspicion_and_stays() {
    let found = imported(&[line("card-1", "confidential")]);
    let nobody = SensitivityColumns::new("confidential", "");
    for (columns, text, verdicts) in [
        (by_model("confidential"), BANAL, None),
        (
            SensitivityColumns::new("confidential", "rules"),
            BANAL,
            None,
        ),
        (SensitivityColumns::new("secret", "llm"), BANAL, None),
        (by_model("banal"), BANAL, Some(&found)),
        (nobody, BANAL, Some(&found)),
        (nobody, CONFIDENTIAL, None),
    ] {
        let lenient = Known {
            id: "card-1",
            text,
            verdict: harness("manual", &[]),
        };
        for source in [None, Some(&lenient as &dyn SensitivitySource)] {
            let got = effective(columns, &card(text), source, verdicts);
            assert_eq!(got.level, Level::Confidential, "{columns:?} {text}");
            assert!(!got.presumed(), "{columns:?} {text}");
        }
    }
}

#[test]
fn of_a_text_made_of_two_parts_one_suspicion_is_enough() {
    let banal = effective(by_model("banal"), &card(BANAL), None, None);
    let suspected = effective(
        SensitivityColumns::new("confidential", ""),
        &card(BANAL),
        None,
        None,
    );
    let found = effective(by_model("confidential"), &card(BANAL), None, None);
    for (left, right, presumed) in [(banal, suspected, true), (found, suspected, false)] {
        for both in [left.merged(right), right.merged(left)] {
            assert_eq!(both.level, Level::Confidential);
            assert_eq!(both.presumed(), presumed);
        }
    }
}

// Ü94: what is left of a damaged file.

/// The line, and what the file then has against the card it is about and against one nobody judged.
const DAMAGED: [(&str, Option<Objection>, Option<Objection>); 18] = [
    (r#"{"id":"card-1","sensi"#, Some(Objection::Lost), None),
    (
        r#"{"id":"card-1","sensitivity":"confid"#,
        Some(Objection::Lost),
        None,
    ),
    // A verdict that stands there whole is one.
    (
        r#"{"id":"card-1","sensitivity":"confidential","a"#,
        Some(Objection::Judged),
        None,
    ),
    (r#"{"id":"card-1","sensitivity":"banal","a"#, None, None),
    // Cut off in the id: every card whose id begins like that.
    (
        r#"{"id":"card-"#,
        Some(Objection::Lost),
        Some(Objection::Lost),
    ),
    (r#"{"id":"card-1"#, Some(Objection::Lost), None),
    // Cut off before: nobody ever gave this verdict.
    (r#"{"id":""#, None, None),
    (r#"{"#, None, None),
    // The next line right behind it.
    (
        r#"{"id":"card-1","sensi{"id":"card-3","sensitivity":"banal","at":1}"#,
        Some(Objection::Lost),
        None,
    ),
    (
        r#"{"id":"card-3","sensi{"id":"card-1","sensitivity":"confidential","at":1}"#,
        Some(Objection::Judged),
        None,
    ),
    // Something that names nobody, alone or beside a card that is named.
    (
        r#"{"no":"card"#,
        Some(Objection::Suspicion),
        Some(Objection::Suspicion),
    ),
    (
        r#"{"id":"","sensi"#,
        Some(Objection::Suspicion),
        Some(Objection::Suspicion),
    ),
    (
        "{\"id\":\"card-1\",\0\0",
        Some(Objection::Lost),
        Some(Objection::Suspicion),
    ),
    (
        r#"ner-1"}{"id":"card-1","sensitivity":"banal","at":1}"#,
        None,
        Some(Objection::Suspicion),
    ),
    // A damaged byte, in the id and behind it. Both lines are still JSON.
    (
        "{\"id\":\"card-\u{fffd}\",\"sensitivity\":\"confidential\"}",
        Some(Objection::Lost),
        Some(Objection::Lost),
    ),
    (
        "{\"id\":\"card-1\",\"sensitivity\":\"banal\",\"by\":\"\u{fffd}\"}",
        None,
        Some(Objection::Suspicion),
    ),
    // As `import deletions` hands it on.
    (
        r#"{"id":"card-1","lost":true,"sensitivity":"confidential"}"#,
        Some(Objection::Lost),
        None,
    ),
    (
        r#"{"idStart":"card-1","lost":true}"#,
        Some(Objection::Lost),
        None,
    ),
];

#[test]
fn what_can_be_read_of_a_damaged_line_counts() {
    for (line, about, others) in DAMAGED {
        let file = ImportedVerdicts::from_jsonl(line);
        assert_eq!(file.objection("card-1", BANAL), about, "{line}");
        assert_eq!(file.objection("card-2", BANAL), others, "{line}");
        assert!(
            !file.is_empty() || (about, others) == (None, None),
            "{line}"
        );
    }
}

/// A later line about the card ends a loss, if it is about the whole text. An earlier one does not.
#[test]
fn a_loss_ends_with_a_later_verdict_about_the_card() {
    let lost = r#"{"id":"card-1","sensi"#;
    let start = r#"{"id":"card-1","sensitivity":"banal","at":1}"#;
    let whole = r#"{"id":"card-1","sensitivity":"banal","at":1,"full":true}"#;
    let (short, long) = (long(600), long(601));
    let loss = Some(Objection::Lost);
    for (lines, if_short, if_long) in [
        ([lost, whole], None, None),
        ([whole, lost], loss, loss),
        ([lost, start], None, loss),
        ([start, lost], loss, loss),
    ] {
        let file = ImportedVerdicts::from_jsonl(&lines.join("\n"));
        assert_eq!(file.objection("card-1", &short), if_short, "{lines:?}");
        assert_eq!(file.objection("card-1", &long), if_long, "{lines:?}");
    }
    // In one line the order of the parts counts.
    let glued = ImportedVerdicts::from_jsonl(&(start[..40].to_owned() + lost));
    assert_eq!(glued.objection("card-1", &short), loss);
}

/// Two files in which a card comes up in every order. With the lines it lacks, the one says at least what the
/// other does, what is lost in it stays lost but for a verdict of the other, and a second time nothing is
/// missing.
#[test]
fn no_file_gets_milder_by_the_lines_of_another() {
    const LINES: [&str; 7] = [
        r#"{"id":"card-1","sensitivity":"banal","at":1}"#,
        r#"{"id":"card-1","sensitivity":"personal","at":1}"#,
        r#"{"id":"card-1","sensitivity":"banal","at":1,"full":true}"#,
        r#"{"id":"card-1","sensi"#,
        r#"{"id":"card-1"#,
        r#"{"id":"card-"#,
        "\0",
    ];
    // Every file of up to so many of these lines, each as the numbers of its lines.
    let files = |most: usize| {
        let mut files = vec![Vec::new()];
        let mut longest = 0..1;
        for _ in 0..most {
            let end = files.len();
            for at in longest {
                for line in 0..LINES.len() {
                    files.push([&files[at][..], &[line]].concat());
                }
            }
            longest = end..files.len();
        }
        let read = |file: Vec<usize>| {
            let lines = file.iter().map(|line| LINES[*line]).collect::<Vec<_>>();
            (ImportedVerdicts::from_jsonl(&lines.join("\n")), file)
        };
        files.into_iter().map(read).collect::<Vec<_>>()
    };
    let texts = [long(600), long(601)];
    let new = files(3);
    for (here, known) in &files(2) {
        let before = here.missing_in(&ImportedVerdicts::default());
        for (from, news) in &new {
            let lines = [before.clone(), from.missing_in(here)].concat();
            let got = ImportedVerdicts::from_jsonl(&lines.join("\n"));
            assert_eq!(from.missing_in(&got), Vec::<String>::new(), "{lines:?}");
            for (id, text) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                let (short, text, id) = (text == 0, &texts[text], ["card-1", "card-2"][id]);
                let own = |file: &[usize]| {
                    let covers = |line: &usize| *line == 2 || (short && *line < 2);
                    id == "card-1" && file.iter().any(covers)
                };
                let [got, from, here] = [&got, from, here].map(|file| file.objection(id, text));
                let what = || format!("{id}, short: {short}, {known:?} and {news:?}: {lines:?}");
                assert!(got == from || !known.is_empty(), "{}", what());
                // That a line names nobody is no word about a card with a verdict, in whichever file.
                let suspected = from == Some(Objection::Suspicion);
                assert!(got >= from || (suspected && own(known)), "{}", what());
                assert!(got >= here || own(news), "{}", what());
            }
        }
    }
}

/// What `import deletions` writes says the same as what it read, and a second time there is nothing to add.
#[test]
fn a_file_that_is_handed_on_says_the_same() {
    let mut files = DAMAGED.map(|(line, ..)| line.to_owned()).to_vec();
    files.push(files.join("\n"));
    let start = r#"{"id":"card-1","sensitivity":"personal","at":1}"#;
    let whole = r#"{"id":"card-1","sensitivity":"banal","at":2,"full":true}"#;
    let lost = r#"{"id":"card-1","sensi"#;
    for lines in [
        vec![start],
        vec![whole],
        vec![start, whole],
        vec![lost, start],
        vec![lost, whole],
        vec![whole, lost],
        vec![start, lost],
        vec![whole, start, "\0"],
    ] {
        files.push(lines.join("\n"));
    }
    let nothing = ImportedVerdicts::default();
    for file in files {
        let read = ImportedVerdicts::from_jsonl(&file);
        let written = read.missing_in(&nothing).join("\n");
        let again = ImportedVerdicts::from_jsonl(&written);
        assert_eq!(read.missing_in(&again), Vec::<String>::new(), "{file}");
        for id in ["card-1", "card-2", "card-3"] {
            for text in [long(600), long(601)] {
                assert_eq!(
                    again.objection(id, &text),
                    read.objection(id, &text),
                    "{id}, {} units: {file} -> {written}",
                    text.len()
                );
            }
        }
        // Every line is one that other readers can read.
        for line in written.lines() {
            assert!(serde_json::from_str::<Value>(line).is_ok(), "{line}");
        }
    }
}

// R-RS2-m: the rules cost at most a linear number of steps.

/// The most matcher steps the test lets 64 KiB of text cost.
const STEP_CEILING_64K: usize = 140_000_000;

fn steps_for(text: &str) -> (Level, usize) {
    let prepared = Prepared::new(text);
    let budget = step_budget(prepared.units());
    let mut left = budget;
    let level = classify_within(LEXICON.as_ref(), &prepared, &mut left).level;
    (level, budget - left)
}

#[test]
fn a_text_that_would_take_quadratic_time_runs_out_of_steps_and_is_confidential() {
    let hostile = "A.".repeat(32 * 1024);
    assert_eq!(hostile.len(), 64 * 1024);
    assert!(step_budget(hostile.len()) <= STEP_CEILING_64K);
    let (level, steps) = steps_for(&hostile);
    assert!(steps <= STEP_CEILING_64K, "{steps}");
    assert_eq!(level, Level::Confidential);
    // The same through the entry the model uses.
    assert_eq!(level_of(&hostile), Level::Confidential);
}

#[test]
fn long_ordinary_text_stays_within_the_budget() {
    let prose =
        "Der Zug nach Norden fährt heute pünktlich um acht vom zweiten Gleis. ".repeat(1000);
    assert!(prose.len() >= 64 * 1024);
    let (level, steps) = steps_for(&prose);
    assert_eq!(level, Level::Banal);
    assert!(
        steps < step_budget(Prepared::new(&prose).units()) / 2,
        "{steps}"
    );
}

#[test]
fn the_budget_grows_linearly_with_the_text() {
    let step = step_budget(1) - step_budget(0);
    for units in [0, 1, 10, 1000, 65_536, 1_000_000] {
        assert_eq!(step_budget(units), step_budget(0) + units * step, "{units}");
    }
}

// R-RS2-n: no card text through `Debug`.

#[test]
fn debug_output_never_holds_card_text() {
    let card = Card {
        id: "card-7",
        text: "Zauberwort im Text",
        summary: Some("Zauberwort in der Zusammenfassung"),
    };
    let verdicts = ImportedVerdicts::from_jsonl(
        "{\"id\":\"card-7\",\"sensitivity\":\"Zauberwort\",\"text\":\"Zauberwort\"}\nZauberwort kaputt\n",
    );
    let assessment = effective(by_model("banal"), &card, None, Some(&verdicts));
    let shown = format!("{card:?} {card:#?} {verdicts:?} {assessment:?}");
    assert!(!shown.contains("Zauberwort"), "{shown}");
    assert!(shown.contains("card-7"));
    assert!(shown.contains(&card.text.len().to_string()));
}

// R-RS2-r: one question, and no way to add up to banal.

#[test]
fn only_a_card_judged_banal_may_leave_its_chat() {
    let banal = effective(by_model("banal"), &card(BANAL), None, None);
    let personal = effective(by_model("personal"), &card(BANAL), None, None);
    let unjudged = effective(SensitivityColumns::default(), &card(BANAL), None, None);
    let confidential = effective(by_model("confidential"), &card(BANAL), None, None);
    assert!(banal.may_leave_chat());
    for held in [personal, unjudged, confidential] {
        assert!(!held.may_leave_chat(), "{held:?}");
    }
}

#[test]
fn an_unjudged_part_and_a_banal_part_are_not_banal_together() {
    let banal = effective(by_model("banal"), &card(BANAL), None, None);
    let unjudged = effective(SensitivityColumns::default(), &card(BANAL), None, None);
    for both in [banal.merged(unjudged), unjudged.merged(banal)] {
        assert_eq!(both.level, Level::Unclassified);
        assert!(!both.may_leave_chat());
        assert!(both.origins().column);
    }
    assert!(banal.merged(banal).may_leave_chat());
}

// R-RS2-s: the result says where it comes from.

#[test]
fn the_result_carries_where_it_comes_from() {
    let origins = |columns, text: &str, source: Option<&str>, verdicts: Option<&str>| {
        let known = source.map(|source| Known {
            id: "card-1",
            text: BANAL,
            verdict: harness(source, &["legal"]),
        });
        let verdicts = verdicts.map(|level| imported(&[line("card-1", level)]));
        effective(
            columns,
            &card(text),
            known.as_ref().map(|k| k as &dyn SensitivitySource),
            verdicts.as_ref(),
        )
        .origins()
    };
    let nothing = Origins::default();
    let none = SensitivityColumns::default();
    assert_eq!(origins(none, BANAL, None, None), nothing);
    assert_eq!(origins(none, BANAL, None, Some("banal")), nothing);
    assert_eq!(
        origins(by_model("banal"), BANAL, None, None),
        Origins {
            column: true,
            ..nothing
        }
    );
    assert_eq!(
        origins(none, CONFIDENTIAL, None, None),
        Origins {
            rules: true,
            ..nothing
        }
    );
    assert_eq!(
        origins(none, BANAL, Some("model"), None),
        Origins {
            model: true,
            ..nothing
        }
    );
    assert_eq!(
        origins(none, BANAL, Some("manual"), None),
        Origins {
            manual: true,
            ..nothing
        }
    );
    assert_eq!(
        origins(none, BANAL, Some("rule"), None),
        Origins {
            rules: true,
            ..nothing
        }
    );
    assert_eq!(
        origins(none, BANAL, None, Some("confidential")),
        Origins {
            imported: true,
            ..nothing
        }
    );
    assert_eq!(
        origins(none, BANAL, Some("other"), None),
        Origins {
            unreadable: true,
            ..nothing
        }
    );
}

// H5, H10, H11 of the review.

#[test]
fn a_missing_or_broken_rule_table_is_confidential() {
    assert!(build(&[("broken", &[("(", "u")])], &[]).is_none());
    assert!(build(&[], &[("(", "u")]).is_none());
    let mut steps = step_budget(16);
    let got = classify_within(None, &Prepared::new(BANAL), &mut steps);
    assert_eq!(got.level, Level::Confidential);
}

/// The plugin's rules miss these (kept as they are, for parity). Without a model's or a person's verdict
/// such a card stays in its chat.
#[test]
fn what_the_rules_miss_does_not_leave_its_chat_without_a_verdict() {
    for text in ["Er hat Brustkrebs.", "Zwei Scheidungen.", "PIN 1234"] {
        assert_eq!(level_of(text), Level::Banal, "{text}");
        for columns in [
            SensitivityColumns::default(),
            SensitivityColumns::new("banal", "rules"),
            SensitivityColumns::new("banal", ""),
        ] {
            let got = effective(columns, &card(text), None, None);
            assert!(!got.may_leave_chat(), "{text}");
        }
        let scanned = Known {
            id: "card-1",
            text: "Er hat Brustkrebs.",
            verdict: harness("rule", &[]),
        };
        let got = effective(
            SensitivityColumns::default(),
            &card(text),
            Some(&scanned),
            None,
        );
        assert!(!got.may_leave_chat(), "{text}");
    }
}
