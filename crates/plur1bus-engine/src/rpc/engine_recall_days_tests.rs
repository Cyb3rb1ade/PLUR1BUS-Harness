//! "Yesterday" is the day that has just ended for the person who asks, not the one in UTC (Ü112).

use super::*;

/// Wednesday, 30 December 2026, 00:30 in Berlin. In UTC it is still the 29th.
const NOW: i64 = 1_798_587_000_000;
/// Cards of the 29th and the 28th, both of three in the afternoon in Berlin.
const TUESDAY: &str = "22222222-2222-4222-8222-222222222222";
const MONDAY: &str = "33333333-3333-4333-8333-333333333333";

/// The cards a question brings back under this configured time zone, and the temporal block beside them.
fn asked(timezone: &Value, question: &str) -> (Vec<&'static str>, String) {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let settings = json!({"timezone":timezone,"temporalContext":{"enabled":true}});
    let host = host_with(root, &settings);
    host.set_now_ms(NOW);
    let engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
    let (store, mut row) = seeded(root, &engine);
    for (id, created_at, text) in [
        (TUESDAY, 1_798_552_800_000_i64, "The team tested the pump."),
        (MONDAY, 1_798_466_400_000, "The team ordered a valve."),
    ] {
        row.id = id.into();
        row.created_at = created_at.into();
        row.text = text.into();
        store.upsert(std::slice::from_ref(&row)).unwrap();
    }
    let result = recall(&engine, &params(question, "user"));
    assert_eq!(result["degraded"], Value::Null, "{result}");
    let shown = memories(&result);
    let found = [TUESDAY, MONDAY]
        .into_iter()
        .filter(|id| shown.contains(id))
        .collect();
    let temporal = block(&result, "temporal")["text"].as_str().unwrap();
    (found, temporal.to_owned())
}

#[test]
fn yesterday_is_the_day_that_just_ended_in_the_configured_time_zone() {
    for question in [
        "Was hat das Team gestern gemacht?",
        "What did the team do yesterday?",
        "Was hat das Team am Dienstag gemacht?",
    ] {
        for name in ["Europe/Berlin", "europe/berlin"] {
            let (found, temporal) = asked(&json!(name), question);
            assert_eq!(found, [TUESDAY], "{name}: {question}");
            // The model reads the time in the zone whose days were counted.
            assert!(
                temporal.contains("Current local time: 2026-12-30 00:30 (Europe/Berlin)"),
                "{temporal}"
            );
        }
    }
    let (found, temporal) = asked(&json!("UTC"), "What did the team do yesterday?");
    assert_eq!(found, [MONDAY]);
    assert!(temporal.contains("Current local time: 2026-12-29 23:30 (UTC)"));
}

#[test]
fn without_a_usable_setting_the_days_are_those_of_this_computer() {
    let question = "What did the team do yesterday?";
    // An offset is a valid setting, but it names no zone with days of its own.
    for setting in [Value::Null, json!("+02:00")] {
        let (_, temporal) = asked(&setting, question);
        assert!(
            temporal.contains(&format!("({})", host_timezone())),
            "{temporal}"
        );
    }
    let (_, temporal) = asked(&json!("america/new_york"), question);
    assert!(temporal.contains("(America/New_York)"), "{temporal}");
}
