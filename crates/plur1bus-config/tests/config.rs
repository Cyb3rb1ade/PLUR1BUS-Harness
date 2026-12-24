use plur1bus_config::{
    defaults, filter_config_by_tier, filter_schema_by_tier, load, remove_stale_temps,
    restart_class_name, restart_class_of, revision, serialize, set, set_many, tier_of, validate,
    write_atomic, ConfigError, RestartClass, Tier,
};
use serde_json::{json, Value};
use std::fs;

fn ts_defaults() -> Value {
    serde_json::from_str(
        &fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../packages/config-schema/fixtures/defaults.json"
        ))
        .unwrap(),
    )
    .unwrap()
}

fn ts_restart_plan_cases() -> Value {
    serde_json::from_str(
        &fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../packages/config-schema/fixtures/restart-plan-cases.json"
        ))
        .unwrap(),
    )
    .unwrap()
}

fn ts_tier_cases() -> Value {
    serde_json::from_str(
        &fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../packages/config-schema/fixtures/tier-cases.json"
        ))
        .unwrap(),
    )
    .unwrap()
}

#[test]
fn defaults_equal_the_typescript_fixture() {
    assert_eq!(defaults(), ts_defaults());
}

#[test]
fn load_creates_defaults_and_rejects_invalid() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("config.json");
    let l = load(&p).unwrap();
    assert!(l.created);
    assert_eq!(l.config, defaults());
    fs::write(
        &p,
        r#"{ "schemaVersion": 1, "core": { "logLevel": "loud" } }"#,
    )
    .unwrap();
    match load(&p) {
        Err(ConfigError::Invalid(errs)) => {
            assert!(errs.iter().any(|e| e.contains("logLevel")), "{errs:?}")
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        fs::read_to_string(&p).unwrap(),
        r#"{ "schemaVersion": 1, "core": { "logLevel": "loud" } }"#,
        "invalid file untouched"
    );
}

#[test]
fn restart_classes_match_the_schema() {
    assert_eq!(restart_class_of("core.logLevel"), RestartClass::Live);
    assert_eq!(restart_class_of("agents.bernd"), RestartClass::Live);
    assert_eq!(
        restart_class_of("engine.recallMinScore"),
        RestartClass::Core
    );
    assert_eq!(restart_class_of("embedding.useClass"), RestartClass::Core);
    assert_eq!(
        restart_class_of("core.recall.softBudgetMs"),
        RestartClass::Core
    );
    assert_eq!(restart_class_of("core.recall.capChars"), RestartClass::Core);
    assert_eq!(
        restart_class_of("core.recall.hardBudgetMs"),
        RestartClass::Live
    );
}

#[test]
fn model_roles_accept_summarize_and_still_reject_unknown_roles() {
    // The summarize role is read by the core's compaction; the Rust side must accept the same configuration.
    let c = defaults();
    let plan = set(&c, "modelRoles.summarize", json!("cheap")).unwrap();
    assert_eq!(plan.after["modelRoles"]["summarize"], "cheap");
    assert!(!plan.restart.core);
    assert!(validate(&plan.after).is_ok());
    assert!(set(&c, "modelRoles.summarise", json!("cheap")).is_err());
}

#[test]
fn set_produces_a_plan_and_refuses_bad_values() {
    let c = defaults();
    let plan = set(&c, "core.recall.softBudgetMs", json!(250)).unwrap();
    assert_eq!(plan.changed, vec!["core.recall.softBudgetMs"]);
    assert!(plan.restart.live.is_empty());
    assert!(plan.restart.core);
    assert_eq!(plan.after["core"]["recall"]["softBudgetMs"], 250);
    match set(&c, "core.recall.softBudgetMs", json!("abc")) {
        Err(ConfigError::Invalid(e)) => {
            assert!(e
                .iter()
                .any(|s| s.contains("softBudgetMs") || s.contains("integer")))
        }
        o => panic!("{o:?}"),
    }
    match set(&c, "nope.key", json!(1)) {
        Err(ConfigError::Invalid(_)) | Err(ConfigError::UnknownKey(_)) => {}
        o => panic!("{o:?}"),
    }
    let core_plan = set(&c, "engine.recallMinScore", json!(0.5)).unwrap();
    assert!(core_plan.restart.core);
    let agent_plan = set(
        &c,
        "agents.bernd",
        json!({ "createdAt": "2026-09-24T00:00:00Z" }),
    )
    .unwrap();
    assert_eq!(agent_plan.restart.live, vec!["agents.bernd"]);
}

#[test]
fn repeated_capture_parents_do_not_hide_a_credential_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.json");
    let raw = r#"{"schemaVersion":1,"engine":{"captureChunkingJev":{"apiKey":null}},"engine":{}}"#;
    fs::write(&path, raw).unwrap();
    for result in [
        plur1bus_config::parse(raw),
        plur1bus_config::read(&path),
        plur1bus_config::read_for_lookup(&path, &[]),
        load(&path).map(|l| l.config),
    ] {
        assert!(
            matches!(result, Err(ConfigError::Invalid(errors)) if errors == ["/engine/captureChunkingJev/apiKey"])
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), raw);
    }
    assert!(plur1bus_config::parse(r#"{"schemaVersion":1,"engine":{},"engine":{}}"#).is_ok());
}

#[test]
fn capture_credential_schema_accepts_the_reference_and_rejects_the_inline_field() {
    let mut config = defaults();
    config["engine"]["captureChunkingJev"] = json!({ "apiKeyEnv": "CAPTURE_REFERENCE" });
    validate(&config).unwrap();
    config["engine"]["captureChunkingJev"]["apiKey"] = Value::Null;
    let errors = plur1bus_config::schema_errors(&config);
    assert!(errors
        .iter()
        .any(|e| e.starts_with("/engine/captureChunkingJev/apiKey ")));
}

#[test]
fn capture_credential_is_rejected_before_an_earlier_unrelated_unknown_key() {
    let changes = [
        ("core.logLevel.unexpected".to_owned(), Value::Null),
        ("engine.captureChunkingJev.apiKey".to_owned(), Value::Null),
    ];
    assert!(
        matches!(set_many(&defaults(), &changes), Err(ConfigError::Invalid(errors)) if errors == ["/engine/captureChunkingJev/apiKey"])
    );
}

#[test]
fn capture_credential_change_never_echoes_a_descendant_of_a_null_parent() {
    let mut current = defaults();
    current["engine"]["captureChunkingJev"] = Value::Null;
    let field = "/engine/captureChunkingJev/apiKey";
    for key in [
        "engine.captureChunkingJev.apiKey.child",
        "engine.captureChunkingJev.apiKey",
    ] {
        let result = set_many(&current, &[(key.into(), Value::Null)]);
        assert!(matches!(result, Err(ConfigError::Invalid(errors)) if errors == [field]));
    }
    let ordinary = set_many(
        &current,
        &[("engine.captureChunkingJev.apiKeyEnv".into(), Value::Null)],
    );
    assert!(matches!(ordinary, Err(ConfigError::UnknownKey(_))));
    for (key, value) in [
        ("engine", json!({"captureChunkingJev":{"apiKey":null}})),
        ("engine.captureChunkingJev", json!({"apiKey":null})),
        ("engine.captureChunkingJev.apiKey", Value::Null),
        ("engine.captureChunkingJev.apiKey.child", Value::Null),
    ] {
        assert_eq!(
            plur1bus_config::inline_capture_change_path(key, &value),
            Some(field)
        );
    }
    for key in [
        "engine.captureChunkingJev.apiKeyEnv",
        "other.captureChunkingJev.apiKey",
    ] {
        assert_eq!(
            plur1bus_config::inline_capture_change_path(key, &Value::Null),
            None
        );
    }
}

#[test]
fn capture_parent_probe_is_scoped_to_one_json_value_at_the_requested_depth() {
    use plur1bus_config::{inline_capture_parent_path, INLINE_CAPTURE_PATH};
    let nested = "engine.captureChunkingJev";
    for (key, raw) in [
        (
            "engine",
            r#"{"captureChunkingJev":{"apiKey":null},"captureChunkingJev":{}}"#,
        ),
        (nested, r#"{"other":1e410,"api\u004bey":false}"#),
        (nested, r#"{"other":{"apiKey":null},"apiKey":1e410}"#),
    ] {
        assert_eq!(
            inline_capture_parent_path(key, raw),
            Some(INLINE_CAPTURE_PATH)
        );
    }
    for (key, raw) in [
        ("engine", r#"{"apiKey":null}"#),
        (
            "engine",
            r#"{"other":{"captureChunkingJev":{"apiKey":null}}}"#,
        ),
        ("engine.other", r#"{"apiKey":null}"#),
        ("other.captureChunkingJev", r#"{"apiKey":null}"#),
        ("engine.captureChunkingJev.apiKeyEnv", r#"{"apiKey":null}"#),
        (nested, r#"{"apiKeyEnv":"REFERENCE","other":1e410}"#),
        (nested, r#"{"captureChunkingJev":{"apiKey":null}}"#),
        (nested, r#"[{"apiKey":null}]"#),
        (nested, r#""{\"apiKey\":null}""#),
        (nested, r#"{"apiKey":null},{}"#),
        (nested, "ordinary text"),
    ] {
        assert_eq!(inline_capture_parent_path(key, raw), None);
    }
}

#[test]
fn capture_credential_errors_are_path_only_for_files_and_atomic_changes() {
    let path = "/engine/captureChunkingJev/apiKey";
    let config = defaults();
    for value in [
        Value::Null,
        json!(false),
        json!(0),
        json!(""),
        json!({"nested": []}),
    ] {
        let mut bad = config.clone();
        bad["engine"]["captureChunkingJev"] = json!({"apiKey": value});
        assert_eq!(validate(&bad).unwrap_err(), [path]);
        let error = plur1bus_config::parse(&bad.to_string()).unwrap_err();
        assert!(matches!(error, ConfigError::Invalid(errors) if errors == [path]));
        let changes = [
            ("core.logLevel".into(), json!("debug")),
            ("engine.captureChunkingJev.apiKey".into(), value),
        ];
        let error = set_many(&config, &changes).unwrap_err();
        assert!(matches!(error, ConfigError::Invalid(errors) if errors == [path]));
        assert_eq!(config, defaults());
    }
}

#[test]
fn write_atomic_round_trips_and_validate_reports_paths() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("config.json");
    write_atomic(&p, &defaults()).unwrap();
    assert_eq!(load(&p).unwrap().config, defaults());
    assert!(validate(&json!({ "schemaVersion": 1, "bogus": 1 })).is_err());
}

/// R10 parity fix round 1: TS compares values via `JSON.stringify`, so `1` and `1.0` are equal
/// (JS has one numeric type). serde_json's derived `PartialEq` treats `Number::from(400)` and
/// `Number::from_f64(400.0)` as different, so a value that only changes numeric *representation*
/// (not numeric *value*) must not be reported as a change. This is a dedicated Rust-only unit test
/// rather than a JSON fixture case because JS/JSON cannot express `400.0` distinctly from `400` —
/// `JSON.stringify(400.0) === "400"` — so the TS side has no way to author this case at all.
#[test]
fn numeric_representation_only_is_not_a_change() {
    let before = json!({ "core": { "recall": { "softBudgetMs": 400 } } });
    let after = json!({ "core": { "recall": { "softBudgetMs": 400.0 } } });
    let plan = plur1bus_config::restart_plan(&before, &after);
    assert_eq!(
        plan.changed,
        Vec::<String>::new(),
        "400 vs 400.0 must not be reported as a change"
    );
    assert!(!plan.restart.core);
    assert!(plan.restart.live.is_empty());

    // A real numeric change (int vs int) must still be detected regardless of representation.
    let after2 = json!({ "core": { "recall": { "softBudgetMs": 401.0 } } });
    let plan2 = plur1bus_config::restart_plan(&before, &after2);
    assert_eq!(plan2.changed, vec!["core.recall.softBudgetMs"]);

    // Large integers must compare exactly (no f64 precision loss): 2^53 + 1 is not representable
    // exactly as f64, so an as_f64()-only comparison would wrongly call this unchanged.
    let big_before = json!({ "n": 9_007_199_254_740_993_i64 });
    let big_after = json!({ "n": 9_007_199_254_740_992_i64 });
    let big_plan = plur1bus_config::restart_plan(&big_before, &big_after);
    assert_eq!(
        big_plan.changed,
        vec!["n"],
        "large integers must compare exactly, not via f64"
    );
}

/// R10 parity: the Rust restart plan must equal the TS `restartPlan` result for every
/// committed case (live leaf, core-class, add/remove/rename an open-map entry, add to an
/// empty open map, two changes of different classes at once).
#[test]
fn restart_plan_matches_the_typescript_fixture_cases() {
    let cases = ts_restart_plan_cases();
    let cases = cases.as_array().expect("array of cases");
    assert!(
        cases.len() >= 7,
        "expected at least 7 cases, got {}",
        cases.len()
    );
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let before = case["before"].clone();
        let after = case["after"].clone();
        let expected = &case["expected"];
        let plan = plur1bus_config::restart_plan(&before, &after);
        assert_eq!(
            json!(plan.changed),
            expected["changed"],
            "case {name}: changed mismatch"
        );
        assert_eq!(
            plan.restart.live,
            expected["restart"]["live"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect::<Vec<_>>(),
            "case {name}: restart.live mismatch"
        );
        assert_eq!(
            plan.restart.core,
            expected["restart"]["core"].as_bool().unwrap(),
            "case {name}: restart.core mismatch"
        );
        assert_eq!(
            plan.restart.modules,
            expected["restart"]["modules"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect::<Vec<_>>(),
            "case {name}: restart.modules mismatch"
        );
    }
}

#[test]
fn date_time_format_matches_the_typescript_validator() {
    let cases: Value = serde_json::from_str(
        &fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../packages/config-schema/fixtures/format-cases.json"
        ))
        .unwrap(),
    )
    .unwrap();
    let cases = cases.as_array().unwrap();
    assert!(cases.len() >= 20);
    for c in cases {
        let name = c["name"].as_str().unwrap();
        let valid = c["valid"].as_bool().unwrap();
        assert_eq!(validate(&c["config"]).is_ok(), valid, "{name}");
    }
}

#[test]
fn the_recall_budget_rule_matches_the_typescript_validator() {
    let cases: Value = serde_json::from_str(
        &fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../packages/config-schema/fixtures/cross-field-cases.json"
        ))
        .unwrap(),
    )
    .unwrap();
    let cases = cases.as_array().unwrap();
    assert!(cases.len() >= 10);
    for c in cases {
        let name = c["name"].as_str().unwrap();
        let valid = c["valid"].as_bool().unwrap();
        // The cases are minimal files; `parse` fills the schema defaults first, as the core's validation does.
        assert_eq!(
            plur1bus_config::parse(&c["config"].to_string()).is_ok(),
            valid,
            "{name}"
        );
    }
}

#[test]
fn the_engine_store_path_rule_matches_the_typescript_validator() {
    let cases: Value = serde_json::from_str(
        &fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../packages/config-schema/fixtures/engine-path-cases.json"
        ))
        .unwrap(),
    )
    .unwrap();
    let cases = cases.as_array().unwrap();
    assert!(cases.len() >= 20);
    assert!(cases.iter().any(|c| c["valid"] == true) && cases.iter().any(|c| c["valid"] == false));
    for c in cases {
        let name = c["name"].as_str().unwrap();
        let valid = c["valid"].as_bool().unwrap();
        // The cases are minimal files; `parse` fills the schema defaults first, as the core's validation does.
        assert_eq!(
            plur1bus_config::parse(&c["config"].to_string()).is_ok(),
            valid,
            "{name}"
        );
    }
    // `config set` goes through the same rule.
    assert!(set(
        &defaults(),
        "engine.baseDbPathOverride",
        json!("/srv/p1b/lancedb")
    )
    .is_ok());
    assert!(set(&defaults(), "engine.baseDbPathOverride", json!("")).is_ok());
    assert!(matches!(
        set(&defaults(), "engine.baseDbPathOverride", json!("lancedb")),
        Err(ConfigError::Invalid(_))
    ));
}

#[test]
fn set_rejects_a_created_at_that_is_not_a_date_time() {
    match set(
        &defaults(),
        "agents.bernd",
        json!({ "createdAt": "yesterday" }),
    ) {
        Err(ConfigError::Invalid(errs)) => {
            assert!(errs.iter().any(|e| e.contains("createdAt")), "{errs:?}")
        }
        other => panic!("expected Invalid, got {other:?}"),
    }
    assert!(set(
        &defaults(),
        "agents.bernd",
        json!({ "createdAt": "2026-09-24T00:00:00Z" })
    )
    .is_ok());
}

#[test]
fn tier_cases_match_the_typescript_fixture() {
    let fixture = ts_tier_cases();
    for case in fixture["cases"].as_array().unwrap() {
        let key = case["key"].as_str().unwrap();
        let expected = match case["tier"].as_str().unwrap() {
            "basic" => Tier::Basic,
            "advanced" => Tier::Advanced,
            other => panic!("unknown tier {other}"),
        };
        assert_eq!(tier_of(key), expected, "{key}");
    }
}

#[test]
fn filtered_schemas_match_the_typescript_fixture() {
    let fixture = ts_tier_cases();
    let schema: Value = serde_json::from_str(plur1bus_config::SCHEMA_JSON).unwrap();
    assert_eq!(
        filter_schema_by_tier(&schema, Tier::Basic),
        fixture["filtered"]["basic"]
    );
    assert_eq!(
        filter_schema_by_tier(&schema, Tier::Advanced),
        fixture["filtered"]["advanced"]
    );
}

#[test]
fn filter_config_by_tier_matches_ts_semantics() {
    let d = defaults();
    let advanced = filter_config_by_tier(&d, Tier::Advanced);
    assert!(advanced.get("agents").is_none());
    let basic = filter_config_by_tier(&d, Tier::Basic);
    assert!(basic.get("core").is_none());
    assert!(basic.get("agents").is_some());
}

#[test]
fn revision_is_independent_of_key_order() {
    let a: Value = serde_json::from_str(
        r#"{"schemaVersion":1,"core":{"logLevel":"info","shutdownBudgetMs":30000}}"#,
    )
    .unwrap();
    let b: Value = serde_json::from_str(
        r#"{"core":{"shutdownBudgetMs":30000,"logLevel":"info"},"schemaVersion":1}"#,
    )
    .unwrap();
    let r = revision(&a);
    assert_eq!(r, revision(&b));
    assert_eq!(r.len(), 16);
    assert!(
        r.bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
        "{r}"
    );
    let c: Value = serde_json::from_str(
        r#"{"schemaVersion":1,"core":{"logLevel":"debug","shutdownBudgetMs":30000}}"#,
    )
    .unwrap();
    assert_ne!(r, revision(&c));
    // What write_atomic writes is exactly `serialize` (the supervisor hashes it to recognise its own writes).
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("config.json");
    write_atomic(&p, &a).unwrap();
    assert_eq!(fs::read_to_string(&p).unwrap(), serialize(&a));
}

#[test]
fn set_many_applies_all_changes_or_none() {
    let c = defaults();
    let plan = set_many(
        &c,
        &[
            ("core.logLevel".to_string(), json!("debug")),
            ("engine.recallMinScore".to_string(), json!(0.5)),
        ],
    )
    .unwrap();
    assert_eq!(plan.changed, vec!["core.logLevel", "engine.recallMinScore"]);
    assert_eq!(plan.restart.live, vec!["core.logLevel"]);
    assert!(plan.restart.core);
    assert_eq!(plan.after["core"]["logLevel"], "debug");
    assert_eq!(plan.before, c);
    // One bad change refuses the whole batch; the input is untouched.
    match set_many(
        &c,
        &[
            ("core.logLevel".to_string(), json!("debug")),
            ("core.recall.softBudgetMs".to_string(), json!("abc")),
        ],
    ) {
        Err(ConfigError::Invalid(e)) => {
            assert!(e.iter().any(|s| s.contains("softBudgetMs")), "{e:?}")
        }
        o => panic!("{o:?}"),
    }
    assert_eq!(c, defaults());
    // A later change to the same key wins; an empty batch changes nothing.
    let plan = set_many(
        &c,
        &[
            ("core.logLevel".to_string(), json!("debug")),
            ("core.logLevel".to_string(), json!("warn")),
        ],
    )
    .unwrap();
    assert_eq!(plan.after["core"]["logLevel"], "warn");
    assert!(set_many(&c, &[]).unwrap().changed.is_empty());
    // `set` is `set_many` with one change.
    let one = set(&c, "core.logLevel", json!("debug")).unwrap();
    assert_eq!(
        one.after,
        set_many(&c, &[("core.logLevel".into(), json!("debug"))])
            .unwrap()
            .after
    );
}

#[test]
fn restart_class_names_carry_the_module() {
    assert_eq!(restart_class_name("core.logLevel"), "live");
    assert_eq!(restart_class_name("engine.recallMinScore"), "core");
    assert_eq!(restart_class_name("agents.bernd"), "live");
}

#[test]
fn write_atomic_is_private_reports_the_final_stamp_and_stale_temps_are_removed() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("config.json");
    // A temp a crashed writer left behind (another pid), and one with this process's own name.
    let stale = dir.path().join("config.json.tmp-999999");
    fs::write(&stale, "{").unwrap();
    let meta = write_atomic(&p, &defaults()).unwrap();
    let now = fs::metadata(&p).unwrap();
    assert_eq!(meta.len(), now.len());
    assert_eq!(meta.modified().unwrap(), now.modified().unwrap());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(now.permissions().mode() & 0o777, 0o600);
    }
    assert!(!dir
        .path()
        .join(format!("config.json.tmp-{}", std::process::id()))
        .exists());
    assert_eq!(
        remove_stale_temps(&p),
        vec!["config.json.tmp-999999".to_string()]
    );
    assert!(!stale.exists() && p.exists());
    assert!(remove_stale_temps(&p).is_empty());
}

#[test]
fn extension_keys_have_restart_classes_tiers_and_defaults() {
    assert_eq!(restart_class_of("extensions.trashDays"), RestartClass::Live);
    assert_eq!(
        restart_class_of("extensions.allowUnsigned"),
        RestartClass::Live
    );
    assert_eq!(
        restart_class_of("extensions.limits.packageBytes"),
        RestartClass::Live
    );
    assert_eq!(
        restart_class_of("agents.bernd.skills.blocked"),
        RestartClass::Live
    );
    assert_eq!(tier_of("agents.bernd.skills.blocked"), Tier::Advanced);
    assert_eq!(tier_of("extensions.trashDays"), Tier::Advanced);
    let d = defaults();
    assert_eq!(d["extensions"]["allowUnsigned"], true);
    assert_eq!(d["extensions"]["trashDays"], 14);
    assert_eq!(d["extensions"]["limits"]["packageBytes"], 268435456);
    assert_eq!(d["extensions"]["limits"]["skillBytes"], 16777216);
}

#[test]
fn extension_and_agent_skills_values_are_validated() {
    let mut c = defaults();
    c["agents"]["bernd"] =
        json!({ "skills": { "blocked": ["demo-skill"], "pinned": [], "applyAt": "next-session" } });
    assert!(validate(&c).is_ok());
    c["agents"]["bernd"]["skills"]["applyAt"] = json!("never");
    assert!(validate(&c).is_err());
    let mut c = defaults();
    c["extensions"]["trashDays"] = json!(0);
    assert!(validate(&c).is_err());
    c["extensions"]["trashDays"] = json!(366);
    assert!(validate(&c).is_err());
    let mut c = defaults();
    c["extensions"]["limits"]["packageBytes"] = json!(1048575);
    assert!(validate(&c).is_err());
    let mut c = defaults();
    c["extensions"]["bogus"] = json!(1);
    assert!(validate(&c).is_err());
}

#[test]
fn model_profiles_are_settable_live_and_validated_like_the_ts_side() {
    let c = defaults();
    assert_eq!(c["modelProfiles"], json!({}));
    let profile = json!({ "strategy": "moa", "aggregator": "a/x",
        "candidates": [{ "model": "a/x" }, { "model": "b/y", "weight": 2 }],
        "params": { "temperature": 0.7, "maxTokens": 1024 }, "cache": { "hint": "prefer" } });
    let plan = set(&c, "modelProfiles.panel", profile).unwrap();
    assert_eq!(plan.after["modelProfiles"]["panel"]["strategy"], "moa");
    assert_eq!(
        restart_class_name("modelProfiles.panel.params.temperature"),
        "live"
    );
    for bad in [
        json!({ "candidates": [] }),
        json!({ "strategy": "moa", "candidates": [{ "model": "a/x" }] }),
        json!({ "candidates": [{ "model": "a/x" }], "aggregator": "a/x" }),
        json!({ "candidates": [{ "model": "a/x", "weight": 0 }] }),
        json!({ "candidates": [{ "model": "a/x" }], "bogus": 1 }),
    ] {
        assert!(matches!(
            set(&c, "modelProfiles.p", bad),
            Err(ConfigError::Invalid(_))
        ));
    }
}
