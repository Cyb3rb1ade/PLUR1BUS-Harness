//! RE-05/T3 emotion goldens are raw outputs of the pinned Node classifiers, not Rust snapshots.
#![allow(clippy::unwrap_used, clippy::expect_used)]

// Re-exports for the support modules below; as a mounted module not every one is used in every configuration.
#[allow(unused_imports)]
pub use plur1bus_engine::{contract, store, text};

use plur1bus_engine::capture::{emotion_blends, emotion_score, tier1, tier2};

use plur1bus_engine as engine;
use plur1bus_engine::{
    capture::emotion_engine::{AnalysisOptions, EmotionEngine},
    contract::Cancel,
};
use std::sync::{Arc, Mutex};
use text::js::JsString;
use text::json::{parse_json, write_json, TolerantJsonValue as Json};

#[path = "fixtures/capture/emotion_golden_support.rs"]
mod golden;
use golden::{
    array, compare_score, completion, fixture, get, js_string, run_recorded_case, string, NOW,
    TIMED_CASES,
};

#[test]
fn emotion_score_validation_rounding_vectors_and_field_order_equal_node() {
    for case in array(get(get(&fixture(), "results"), "score")) {
        let result = emotion_score::EmotionScore::from_props(get(case, "input"), NOW);
        if get(case, "ok") == &Json::Bool(false) {
            assert!(result.is_err());
        } else {
            compare_score(&result.unwrap(), get(case, "result"), "emotion score");
        }
    }
}

#[test]
fn every_curated_english_and_german_word_preserves_the_node_tier1_result() {
    for case in array(get(get(&fixture(), "results"), "tier1")) {
        let classifier = tier1::Tier1Classifier::new(get(case, "options")).unwrap();
        let result = classifier
            .classify(
                &js_string(get(case, "text")),
                &string(get(case, "source")),
                NOW,
            )
            .unwrap();
        if get(case, "result") == &Json::Null {
            assert!(result.is_none(), "{}", string(get(case, "text")));
        } else {
            let score = result.unwrap();
            compare_score(&score, get(case, "result"), "emotion classifier");
        }
    }
}

#[test]
fn tier2_density_softmax_german_markers_and_confidence_are_byte_identical() {
    for case in array(get(get(&fixture(), "results"), "tier2")) {
        let classifier = tier2::Tier2Classifier::new().unwrap();
        assert!(!classifier.model_loaded());
        let score = classifier
            .classify(
                &js_string(get(case, "text")),
                &string(get(case, "source")),
                NOW,
            )
            .unwrap();
        compare_score(&score, get(case, "result"), "emotion classifier");
    }
}

/// What has no word for a feeling is neutral: it is stored without one, and the mood stays where it
/// is, however many such messages come. Before 7.29.5 each of them moved it towards joy.
#[test]
fn a_text_without_a_feeling_has_none() {
    use plur1bus_engine::capture::{emotion_legacy as legacy, emotion_state::EmotionalState};
    let classifier = tier2::Tier2Classifier::new().unwrap();
    let score = |text: &str| {
        classifier
            .classify(&JsString::from(text), "user", NOW)
            .unwrap()
    };
    let mut state = EmotionalState::new(&Json::Null, NOW).unwrap();
    let before = write_json(&state.snapshot(NOW).unwrap());
    let plain = [
        "Der Zug nach Bern hat acht Wagen.",
        "Die Liste liegt im zweiten Ordner.",
        "The meeting starts at nine in room four.",
    ];
    for text in plain.iter().cycle().take(12) {
        let score = score(text);
        assert_eq!(score.primary_emotion, "neutral", "{text}");
        assert_eq!(score.secondary_emotion, None, "{text}");
        let felt = legacy::from_score(&score);
        assert_eq!(legacy::serialize(&felt), "", "{text}");
        state.apply_emotion(&felt, NOW).unwrap();
    }
    assert_eq!(write_json(&state.snapshot(NOW).unwrap()), before);
    // One that has a word moves it, and only this feeling is in it.
    let glad = legacy::from_score(&score("happy"));
    assert!(legacy::serialize(&glad).starts_with("joy:"));
    assert!(!legacy::serialize(&glad).contains(','));
    state.apply_emotion(&glad, NOW).unwrap();
    assert_ne!(write_json(&state.snapshot(NOW).unwrap()), before);
    let both = score("sad and happy");
    assert_eq!(both.primary_emotion, "joy");
    assert_eq!(both.secondary_emotion.as_deref(), Some("sadness"));
}

/// Cards that were stored before count like new ones.
#[test]
fn the_former_neutral_valence_is_no_feeling() {
    use plur1bus_engine::capture::emotion_legacy as legacy;
    let former = "joy:0.14,sadness:0.14,disgust:0.14,anger:0.14,fear:0.14,surprise:0.14";
    assert_eq!(legacy::deserialize(former), legacy::deserialize(""));
    let less = "joy:0.14,sadness:0.14";
    assert_ne!(legacy::deserialize(less), legacy::deserialize(""));
}

#[test]
fn every_blend_rule_keeps_trigger_threshold_transition_and_tie_order() {
    for case in array(get(get(&fixture(), "results"), "blends")) {
        let actual = emotion_blends::detect_blend(
            get(case, "labels"),
            &js_string(get(case, "text")),
            get(case, "context"),
        )
        .unwrap();
        assert_eq!(
            write_json(&actual.unwrap_or(Json::Null)),
            string(get(case, "line"))
        );
    }
}

#[test]
fn tier_routing_calls_exact_recorded_prompts_and_returns_node_scores_and_stats() {
    let data = fixture();
    let cases = array(get(get(&data, "results"), "engine"));
    let mut timed = 0;
    for case in cases {
        if TIMED_CASES.contains(&string(get(case, "name")).as_str()) {
            timed += 1;
        } else {
            run_recorded_case(case, None);
        }
    }
    assert_eq!(
        timed,
        TIMED_CASES.len(),
        "the two timed goldens have dedicated library tests"
    );
}

#[test]
fn emotion_context_transitions_match_node_and_never_cross_instances() {
    let mut engine = EmotionEngine::new(
        &parse_json(r#"{"tier2":{"enabled":false},"tier3":{"enabled":false}}"#).unwrap(),
        None,
        Arc::new(|| NOW),
    )
    .unwrap();
    for case in array(get(get(&fixture(), "results"), "sequence")) {
        let score = engine
            .analyze(
                &js_string(get(case, "text")),
                "user",
                AnalysisOptions {
                    force_tier: Some(1),
                    ..Default::default()
                },
                &Cancel::never(),
            )
            .unwrap();
        compare_score(&score, get(case, "result"), "emotion classifier");
    }
    let mut other = EmotionEngine::new(&Json::Null, None, Arc::new(|| NOW)).unwrap();
    let first = other
        .analyze(
            &JsString::from("happy safe finally"),
            "user",
            AnalysisOptions {
                force_tier: Some(1),
                ..Default::default()
            },
            &Cancel::never(),
        )
        .unwrap();
    assert!(first.emotional_context.is_none());
}

#[test]
fn caller_cancellation_never_turns_into_a_successful_local_fallback_or_updates_stats() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let mut engine = EmotionEngine::new(
        &Json::Null,
        Some(completion("cancel", calls.clone(), None)),
        Arc::new(|| NOW),
    )
    .unwrap();
    let before = engine.stats_json();
    let cancelled = Cancel::never();
    cancelled.cancel();
    assert!(engine
        .analyze(
            &JsString::from("plain ordinary sentence"),
            "user",
            Default::default(),
            &cancelled
        )
        .is_err());
    assert!(calls.lock().unwrap().is_empty());
    let during = Cancel::never();
    assert!(engine
        .analyze(
            &JsString::from("plain ordinary sentence"),
            "user",
            Default::default(),
            &during
        )
        .is_err());
    assert_eq!(calls.lock().unwrap().len(), 1);
    assert_eq!(engine.stats_json(), before);
    let next = engine
        .analyze(
            &JsString::from("happy joyful"),
            "user",
            AnalysisOptions {
                force_tier: Some(1),
                ..Default::default()
            },
            &Cancel::never(),
        )
        .unwrap();
    assert!(next.emotional_context.is_none());
}

#[test]
fn legacy_projection_and_compact_emotion_columns_equal_actual_node_bytes() {
    use plur1bus_engine::capture::emotion_legacy as legacy;
    let classifier = tier1::Tier1Classifier::new(&Json::Null).unwrap();
    for case in array(get(get(&fixture(), "results"), "legacy")) {
        let value = legacy::infer_sync(&classifier, &js_string(get(case, "text")), NOW).unwrap();
        assert_eq!(write_json(&value), string(get(case, "line")));
        let compact = legacy::serialize(&value);
        assert_eq!(compact, string(get(case, "serialized")));
        assert_eq!(
            write_json(&legacy::deserialize(&compact)),
            string(get(case, "deserializedLine"))
        );
    }
}

#[test]
fn compact_emotion_binary64_rounding_and_decimal_prefix_parsing_match_node() {
    use plur1bus_engine::capture::emotion_legacy as legacy;
    let cases = parse_json(include_str!("fixtures/capture/golden/emotion-format.json")).unwrap();
    for case in array(get(&cases, "serialization")) {
        assert_eq!(
            legacy::serialize(get(case, "input")),
            string(get(case, "output"))
        );
    }
    for case in array(get(&cases, "parsing")) {
        assert_eq!(
            write_json(&legacy::deserialize(&string(get(case, "input")))),
            string(get(case, "line"))
        );
    }
}

#[test]
fn rolling_mood_decay_restart_history_boost_and_display_match_actual_node_bytes() {
    use plur1bus_engine::capture::emotion_state::{
        format_mood_file, format_mood_line, EmotionalState,
    };
    for case in array(get(get(&fixture(), "results"), "state")) {
        let mut now = NOW;
        let mut state = EmotionalState::new(get(case, "options"), now).unwrap();
        for step in array(get(case, "steps")) {
            let elapsed = write_json(get(step, "elapsed")).parse::<i64>().unwrap_or(0);
            now += elapsed;
            match string(get(step, "op")).as_str() {
                "initial" => {}
                "apply" => state.apply_emotion(get(step, "input"), now).unwrap(),
                "decay" => state.decay(now).unwrap(),
                "messages" => {
                    let messages: Vec<contract::Message> =
                        serde_json::from_str(&write_json(get(step, "input"))).unwrap();
                    state.update_messages(&messages, now).unwrap();
                }
                "recalled" => state.update_recalled(get(step, "input"), now).unwrap(),
                "hydrate" => {
                    state = EmotionalState::new(get(case, "options"), now - elapsed).unwrap();
                    let record = parse_json(&string(get(step, "recordLine"))).unwrap();
                    assert_eq!(
                        Json::Bool(state.hydrate_once(Some(&record), now).unwrap()),
                        *get(step, "hydrated")
                    );
                    assert_eq!(
                        Json::Bool(state.hydrate_once(Some(&record), now).unwrap()),
                        *get(step, "secondHydrate")
                    );
                }
                _ => unreachable!(),
            }
            let state_json = state.serialize_state(now).unwrap();
            assert_eq!(
                write_json(&state_json),
                string(get(step, "stateLine")),
                "{}",
                string(get(step, "op"))
            );
            let mood = state.describe(now).unwrap();
            assert_eq!(
                write_json(&mood),
                string(get(step, "moodLine")),
                "{}",
                string(get(step, "op"))
            );
            if get(step, "snapshotLine") != &Json::Null {
                assert_eq!(
                    write_json(&state.snapshot(now).unwrap()),
                    string(get(step, "snapshotLine"))
                );
            }
            if get(step, "moodText") != &Json::Null {
                assert_eq!(
                    format_mood_file(&mood, "alpha", now).unwrap(),
                    string(get(step, "moodText"))
                );
            }
            if get(step, "moodPrompt") != &Json::Null {
                assert_eq!(format_mood_line(&mood), string(get(step, "moodPrompt")));
            }
            if get(step, "compatibility") != &Json::Null {
                assert_eq!(
                    state.compatibility(get(step, "input"), now).unwrap(),
                    write_json(get(step, "compatibility"))
                        .parse::<f64>()
                        .unwrap()
                );
                assert_eq!(
                    state.recall_boost(get(step, "input"), 0.8, now).unwrap(),
                    write_json(get(step, "boost")).parse::<f64>().unwrap()
                );
            }
        }
    }
}
