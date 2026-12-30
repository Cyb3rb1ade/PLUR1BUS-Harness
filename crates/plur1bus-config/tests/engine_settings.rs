//! What a backup keeps of the engine's settings, held against the schema files of the engine.
use plur1bus_config::{
    self as cfg,
    engine_settings::{engine_schema, Shape, KEPT, NATIVE, REPLACED, SECRET},
    BACKUP_PLACEHOLDER,
};
use serde_json::{json, Value};

/// A field of the engine that can hold a text.
struct Text {
    /// `*` for a name or a place in a list.
    path: String,
    node: Value,
    /// From the outside in: a name, a place in a list (`[]`), any name (`{}`).
    steps: Vec<String>,
}

impl Text {
    /// The engine's settings with nothing but this value.
    fn holding(&self, value: &Value) -> Value {
        let steps = self.steps.iter().rev();
        steps.fold(value.clone(), |value, step| match step.as_str() {
            "[]" => json!([value]),
            "{}" => json!({ "any-name": value }),
            name => json!({ name: value }),
        })
    }

    fn listed_in(&self, patterns: &[&str]) -> bool {
        patterns.iter().any(|pattern| matches(pattern, &self.path))
    }

    fn fixed(&self) -> Vec<Value> {
        let one = self.node.get("const").cloned();
        let list = self.node.get("enum").and_then(Value::as_array).cloned();
        one.into_iter().chain(list.unwrap_or_default()).collect()
    }
}

fn matches(pattern: &str, path: &str) -> bool {
    let (pattern, path) = (pattern.split('.'), path.split('.'));
    pattern.clone().count() == path.clone().count()
        && pattern
            .zip(path)
            .all(|(pattern, name)| pattern == "*" || pattern == name)
}

fn texts() -> Vec<Text> {
    fn walk(node: &Value, path: &[String], steps: &[String], out: &mut Vec<Text>) {
        let node = node
            .get("$ref")
            .and_then(Value::as_str)
            .map_or(node, |target| {
                engine_schema().pointer(&target[1..]).unwrap()
            });
        for unknown in ["oneOf", "anyOf", "allOf", "patternProperties", "if"] {
            assert!(node.get(unknown).is_none(), "{path:?} uses {unknown}");
        }
        let kinds = match &node["type"] {
            Value::Array(kinds) => kinds.clone(),
            kind => vec![kind.clone()],
        };
        let fixed = ["const", "enum"].iter().any(|key| match &node[*key] {
            Value::Array(values) => values.iter().any(Value::is_string),
            value => value.is_string(),
        });
        if fixed || kinds.contains(&json!("string")) {
            out.push(Text {
                path: path.join("."),
                node: node.clone(),
                steps: steps.to_vec(),
            });
        }
        let mut child = |name: &str, step: &str, node: &Value| {
            let path = [path, &[name.to_owned()]].concat();
            walk(node, &path, &[steps, &[step.to_owned()]].concat(), out);
        };
        for (name, node) in node["properties"].as_object().into_iter().flatten() {
            child(name, name, node);
        }
        if node["items"].is_object() {
            child("*", "[]", &node["items"]);
        }
        if node["additionalProperties"].is_object() {
            child("*", "{}", &node["additionalProperties"]);
        }
    }
    let mut out = Vec::new();
    walk(engine_schema(), &[], &[], &mut out);
    out
}

/// What the archive has in the place of this value, if the harness schema alone decides.
fn by_the_harness(engine: &Value) -> Value {
    let schema: Value = serde_json::from_str(cfg::SCHEMA_JSON).unwrap();
    let config = json!({ "engine": engine });
    let (archived, _) = cfg::placeholder_with_schema(&config, &schema, BACKUP_PLACEHOLDER).unwrap();
    archived["engine"].clone()
}

/// A new field of the engine is on no list, and this test says so. Decide then: `KEPT` if its text can never tell
/// anything about a person, a computer or a key, else `REPLACED` or `SECRET`.
#[test]
fn somebody_has_decided_about_every_text_of_the_engine() {
    let kept: Vec<_> = KEPT.iter().map(|(pattern, _)| *pattern).collect();
    let texts = texts();
    assert!(texts.len() > 150, "{}", texts.len());
    let mut undecided = Vec::new();
    for text in &texts {
        let lists = [&kept[..], REPLACED, SECRET].map(|list| text.listed_in(list));
        let decided = lists.iter().filter(|listed| **listed).count();
        let probe = text.holding(&json!("probe"));
        // The harness schema knows some fields itself, and a fixed list says what may be there.
        let known = !text.fixed().is_empty() || by_the_harness(&probe) == probe;
        if decided > 1 || decided == 0 && !known {
            undecided.push((&text.path, decided));
        }
    }
    assert!(undecided.is_empty(), "{undecided:#?}");
    for pattern in kept.iter().chain(REPLACED).chain(SECRET) {
        let known = texts.iter().any(|text| matches(pattern, &text.path));
        assert!(known, "{pattern} is no field of the engine");
    }
}

#[test]
fn every_file_with_native_settings_is_read() {
    let directory = concat!(env!("CARGO_MANIFEST_DIR"), "/../plur1bus-engine/schema");
    let mut there: Vec<_> = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.starts_with("native-"))
        .collect();
    there.sort();
    let mut read = NATIVE.map(|file| file.name);
    read.sort_unstable();
    assert_eq!(there, read);
}

/// Of a fixed list every value stays, and nothing else, whatever somebody put there.
#[test]
fn a_value_out_of_a_fixed_list_stays() {
    let mut lists = 0;
    for text in texts() {
        let values = text.fixed();
        if values.is_empty() {
            continue;
        }
        lists += 1;
        for value in values.iter().filter(|value| value.is_string()) {
            let engine = text.holding(value);
            let found = cfg::engine_texts(&engine);
            assert_eq!(found.len(), 1, "{}", text.path);
            assert!(found[0].kept, "{} {value}", text.path);
        }
        let engine = text.holding(&json!("not-one-of-them"));
        assert!(!cfg::engine_texts(&engine)[0].kept, "{}", text.path);
    }
    assert!(lists > 50, "{lists}");
}

/// A text for each form that stays, and texts in the same place that do not.
#[test]
fn a_text_stays_only_in_its_form() {
    let fingerprint = format!("embedding:v1:sha256:{}", "0123456789abcdef".repeat(4));
    let commit = "0123456789abcdef0123".repeat(2);
    // A hash of a length no revision has could be a key.
    let unknown = "0123456789abcdef".repeat(3);
    let texts = texts();
    // The same answer in every field of this form.
    let kept = |shape: Shape, value: &str| {
        let fields = KEPT.iter().filter(|(_, it)| *it == shape);
        let answers = fields.map(|(pattern, _)| {
            let text = texts.iter().find(|it| matches(pattern, &it.path));
            let engine = text.unwrap().holding(&json!(value));
            (*pattern, cfg::engine_texts(&engine)[0].kept)
        });
        let (yes, no): (Vec<_>, Vec<_>) = answers.partition(|(_, kept)| *kept);
        assert!(yes.is_empty() || no.is_empty(), "{value}: not in {no:?}");
        no.is_empty()
    };
    // Put together here, so that no text in this file looks like a key.
    let key = format!("sk-{}", "a1B2c3D4e5F6g7H8".repeat(2));
    for (shape, good, bad) in [
        (
            Shape::Language,
            vec!["de", "en-GB"],
            vec!["de; see me", "/home/somebody"],
        ),
        (
            Shape::TimeZone,
            vec!["Europe/Berlin", "+02:00", "Etc/GMT-5"],
            vec!["Europe/Berlin?token=1", "a b"],
        ),
        (
            Shape::Schedule,
            vec!["0 3 * * *", "*/15 8-18 * * MON-FRI"],
            vec!["0 3 * * * /home/somebody/run.sh.", "@reboot x"],
        ),
        (
            Shape::Model,
            vec![
                "gpt-5",
                "org/name",
                "provider/org/name:free",
                "llama3.1:8b",
                "name@2026-01-01",
            ],
            vec![
                "https://host/model",
                "http://user:word@host/model",
                "host:8080/model",
                "user:word@host",
                "/home/somebody/model",
                "~/model",
                "./model",
                "../model",
                "C:/Users/somebody/model",
                "C:\\Users\\somebody\\model",
                "home/somebody/models/one",
            ],
        ),
        (
            Shape::Label,
            vec!["q8", "float32", "l2", "none"],
            vec!["of somebody", "a/b", "-a"],
        ),
        (
            Shape::Revision,
            vec![commit.as_str(), "v2", "2026-01-01", "release_1.2"],
            vec!["refs/heads/somebody", "a b", unknown.as_str()],
        ),
        (
            Shape::Prefix,
            vec!["query: ", "query:", "title: none | text: "],
            vec!["for somebody: ", "query: somebody "],
        ),
        (
            Shape::PrefixScheme,
            vec![
                "none",
                r#"["query: ","passage: ","mean",512]"#,
                r#"["","","",null]"#,
                r#"["task: search result | query: ","title: none | text: ","mean",null]"#,
            ],
            vec![
                "for somebody",
                r#"["for somebody: ","passage: ","mean",null]"#,
                r#"["query: ","passage: ","of somebody",null]"#,
                r#"["query: ","passage: ","mean","somebody"]"#,
                r#"["query: ","passage: ","mean",null,"somebody"]"#,
            ],
        ),
        (
            Shape::Id,
            vec![
                "7001",
                "-1001234567890",
                "telegram:7001",
                "@somebody:host.example",
            ],
            vec!["a b", "/home/somebody", BACKUP_PLACEHOLDER],
        ),
        (
            Shape::Place,
            vec!["default", "name_2.0", fingerprint.as_str()],
            vec!["", "a/b", "-a", BACKUP_PLACEHOLDER],
        ),
    ] {
        for text in good {
            assert!(kept(shape, text), "{shape:?} {text}");
        }
        assert_eq!(kept(shape, ""), shape != Shape::Place, "{shape:?}");
        for text in bad.into_iter().chain([key.as_str()]) {
            assert!(!kept(shape, text), "{shape:?} {text}");
        }
    }
}

#[test]
fn a_replaced_setting_says_how_to_set_it_again() {
    let mode = cfg::engine_setting("engine.recall.contextWeighting.mode").unwrap();
    assert_eq!(mode.key, "engine.recall.contextWeighting.mode");
    assert_eq!(mode.values, ["shadow", "active"]);
    assert!(!mode.list && !mode.place);
    let namespace = cfg::engine_setting("engine.namespaces.activeWriteNamespace").unwrap();
    assert!(namespace.place && namespace.values.is_empty());
    let list = cfg::engine_setting("engine.namespaces.activeRecallNamespaces.1").unwrap();
    assert_eq!(list.key, "engine.namespaces.activeRecallNamespaces");
    assert!(list.list && list.place);
    for none in [
        "engine.embedding.apiKey",
        "engine.reranker.baseUrl",
        "engine.unknown",
        "providers.one.apiKey",
        "engine",
    ] {
        assert_eq!(cfg::engine_setting(none), None, "{none}");
    }
}

#[test]
fn the_placeholder_is_found_wherever_it_is() {
    assert_eq!(cfg::placeholder_key(&json!({"language":"de"})), None);
    for (engine, key) in [
        (json!({"language":BACKUP_PLACEHOLDER}), "engine.language"),
        (
            json!({"namespaces":{"activeRecallNamespaces":["a",BACKUP_PLACEHOLDER]}}),
            "engine.namespaces.activeRecallNamespaces.1",
        ),
        (
            json!({"nobody":{"knows~this/name":BACKUP_PLACEHOLDER}}),
            "engine.nobody.knows~this/name",
        ),
    ] {
        assert_eq!(cfg::placeholder_key(&engine).as_deref(), Some(key));
    }
    let within = json!({"language":format!("{BACKUP_PLACEHOLDER}-2")});
    assert_eq!(cfg::placeholder_key(&within), None);
}

/// A copy may lose validity where something was replaced, and nowhere else.
#[test]
fn what_nobody_replaced_has_to_stay_valid() {
    let before = json!({"schemaVersion":1,"engine":{"language":"de","neo":{"mode":"augment"}}});
    let mut after = before.clone();
    after["engine"]["neo"]["mode"] = json!(BACKUP_PLACEHOLDER);
    let key = "engine.neo.mode".to_owned();
    let broken = |after: &Value, keys: &[String]| cfg::broken_beside(&before, after, keys);
    assert_eq!(broken(&before, &[]), None);
    assert_eq!(broken(&after, &[]), Some(key.clone()));
    assert_eq!(broken(&after, std::slice::from_ref(&key)), None);
    after["schemaVersion"] = json!("one");
    assert_eq!(broken(&after, &[key]), Some("schemaVersion".into()));
    // What was wrong before is not the fault of the copy.
    let wrong = json!({"schemaVersion":1,"engine":{"neo":{"mode":"never"}}});
    let mut copy = wrong.clone();
    copy["engine"]["neo"]["mode"] = json!(BACKUP_PLACEHOLDER);
    assert_eq!(cfg::broken_beside(&wrong, &copy, &[]), None);
}

/// The harness schema hands this setting through, and the engine does not start with a value it does not know.
#[test]
fn a_value_the_engine_does_not_know_cannot_be_set() {
    let base = |engine: &str| {
        let mut config = cfg::defaults();
        config["engine"]["implementation"] = json!(engine);
        config
    };
    let set = |engine: &str, key: &str, value: Value| {
        let outcome = cfg::set(&base(engine), key, value);
        outcome.map(drop).map_err(|error| error.to_string())
    };
    let recall = "engine.recall.contextWeighting.recall";
    assert_eq!(set("rust", recall, json!("imported")), Ok(()));
    for engine in ["node", "rust"] {
        assert_eq!(set(engine, recall, json!("shadow")), Ok(()));
    }
    let refused = |engine: &str, key: &str, value: Value, said: &[&str]| {
        let error = set(engine, key, value).unwrap_err();
        for said in said {
            assert!(error.contains(said), "{error}");
        }
    };
    let values = "must be one of shadow, active, imported, not";
    refused(
        "rust",
        recall,
        json!("improted"),
        &[recall, values, "improted"],
    );
    refused("rust", recall, json!(true), &[values]);
    let all = "engine.recall.contextWeighting";
    refused("rust", all, json!("active"), &["must be an object"]);
    refused(
        "rust",
        all,
        json!({"list": "imported"}),
        &["shadow, active, not"],
    );
    refused(
        "rust",
        "engine.recall.contextWeighting.lits",
        json!("active"),
        &["there are", "list"],
    );
    refused(
        "rust",
        "engine.recall",
        json!({"contextWeighting": {"mode": "on"}}),
        &["mode must be"],
    );
    let node = [
        "only the Rust engine",
        "plur1bus config set engine.implementation rust",
    ];
    refused("node", recall, json!("imported"), &node);
    refused("node", all, json!({"recall": "imported"}), &node);

    // One placeholder after another can be replaced, and other changes are not held up.
    let mut old = base("rust");
    let hold = cfg::BACKUP_PLACEHOLDER;
    old["engine"]["recall"] = json!({"contextWeighting": {"mode": hold, "recall": hold}});
    assert!(cfg::set(&old, recall, json!("active")).is_ok());
    assert!(cfg::set(&old, "engine.language", json!("de")).is_ok());
}

/// The Rust engine alone has this setting, and a word it does not know keeps every text. So both are said here.
#[test]
fn the_merging_policy_is_checked_where_it_is_set() {
    const POLICY: &str = "engine.merging.policy";
    let set = |engine: &str, key: &str, value: Value| {
        let mut config = cfg::defaults();
        config["engine"]["implementation"] = json!(engine);
        let outcome = cfg::set(&config, key, value);
        outcome.map(drop).map_err(|error| error.to_string())
    };
    for value in ["exact", "semantic"] {
        assert_eq!(set("rust", POLICY, json!(value)), Ok(()));
        let refused = set("node", POLICY, json!(value)).unwrap_err();
        assert!(refused.contains("only the Rust engine"), "{refused}");
        assert!(refused.contains("engine.implementation rust"), "{refused}");
    }
    let whole = |policy: Value| json!({"enabled":true,"policy":policy});
    assert_eq!(
        set("rust", "engine.merging", whole(json!("semantic"))),
        Ok(())
    );
    for (key, value) in [
        (POLICY, json!("Semantic")),
        (POLICY, json!(true)),
        (POLICY, json!({"exact":true})),
        ("engine.merging", whole(json!("both"))),
        (
            "engine",
            json!({"implementation":"rust","merging":{"policy":""}}),
        ),
        ("engine.merging.policy.mode", json!("exact")),
    ] {
        let refused = set("rust", key, value).unwrap_err();
        let said = "engine.merging.policy must be one of exact, semantic, not";
        assert!(refused.contains(said), "{refused}");
    }
    // Nobody asks about it who changes something else.
    let mut old = cfg::defaults();
    old["engine"]["implementation"] = json!("rust");
    old["engine"]["merging"] = json!({"policy":cfg::BACKUP_PLACEHOLDER});
    assert!(cfg::set(&old, "engine.language", json!("de")).is_ok());
    assert!(cfg::set(&old, POLICY, json!("exact")).is_ok());
}
