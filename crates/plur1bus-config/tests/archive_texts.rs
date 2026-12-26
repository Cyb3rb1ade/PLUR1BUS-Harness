//! What an archive has of every text in the configuration, held against the harness schema. The settings of the engine
//! have their own test (`engine_settings.rs`).
use plur1bus_config::{self as cfg, BACKUP_PLACEHOLDER};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

fn schema() -> Value {
    serde_json::from_str(cfg::SCHEMA_JSON).unwrap()
}

/// The node behind a `$ref`, with what stands beside it, and with what `x-value-schema` adds.
fn resolved(root: &Value, node: &Value) -> Value {
    let mut out = node.clone();
    while let Some(target) = out.get("$ref").and_then(Value::as_str).map(str::to_owned) {
        let mut target = root.pointer(&target[1..]).unwrap().clone();
        for (name, value) in out.as_object().unwrap() {
            if name != "$ref" {
                target[name] = value.clone();
            }
        }
        out = target;
    }
    if let Some(described) = out.get("x-value-schema").cloned() {
        let described = resolved(root, &described);
        for (name, value) in described.as_object().unwrap() {
            if name == "properties" {
                for (name, field) in value.as_object().unwrap() {
                    if out["properties"][name].is_null() {
                        out["properties"][name] = field.clone();
                    }
                }
            } else if out.get(name).is_none_or(|here| *here == json!(true)) {
                out[name] = value.clone();
            }
        }
    }
    out
}

/// A field of the harness that can hold a text.
struct Text {
    /// `*` for a name or a place in a list.
    path: String,
    /// A text that may be there.
    sample: String,
    /// It is one out of a list.
    fixed: bool,
    /// From the outside in: a name, a place in a list (`[]`), any name (`{}`).
    steps: Vec<String>,
}

fn strings(node: &Value) -> Vec<String> {
    let one = node.get("const").cloned();
    let list = node.get("enum").and_then(Value::as_array).cloned();
    let all = one.into_iter().chain(list.unwrap_or_default());
    all.filter_map(|value| value.as_str().map(str::to_owned))
        .collect()
}

/// A text of this form.
fn sample(path: &str, node: &Value) -> String {
    if let Some(first) = strings(node).into_iter().next() {
        return first;
    }
    let formed = match node["pattern"].as_str() {
        None => match node["format"].as_str() {
            None => "probe",
            Some("date-time") => "2026-01-02T03:04:05.000Z",
            Some("uri") => "https://host.example/path",
            Some("ipv4") => "192.0.2.1",
            Some("ipv6") => "2001:db8::1",
            Some(format) => panic!("{path}: no text for the format {format}"),
        },
        Some(pattern) => {
            let found = SAMPLES.iter().find(|(known, _)| *known == pattern);
            found
                .unwrap_or_else(|| panic!("{path}: no text for the pattern {pattern}"))
                .1
        }
    };
    formed.to_owned()
}
/// A text for each pattern of the schema.
const SAMPLES: &[(&str, &str)] = &[
    (
        r"^[A-Za-z0-9][A-Za-z0-9._:/@-]{0,127}$",
        "channels.probe.token",
    ),
    (r"^[a-z][a-z0-9_-]{0,63}$", "probe"),
    (r"^[a-z0-9][a-z0-9_-]{0,63}$", "probe"),
    (
        r"^SHA256:[A-Za-z0-9+/]{43}$",
        "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
    ),
    (
        r"^(?:[A-Za-z0-9_.@+\-]+|\*|\*\*)(?:/(?:[A-Za-z0-9_.@+\-]+|\*|\*\*))*$",
        "docs/**",
    ),
    (r"^[a-zA-Z0-9][a-zA-Z0-9_-]{0,63}$", "probe"),
    (
        r"^(https?|valkey|redis)://[^/@#]+(?:/[^#]*)?$",
        "https://host.example/path",
    ),
    (
        r"^sha256:[0-9a-f]{64}$",
        "sha256:0000000000000000000000000000000000000000000000000000000000000000",
    ),
    (r"^https://", "https://host.example/path"),
    (
        r"^(?:$|https://[^/?#@]+(?:/[^?#]*)?|http://(?:127\.0\.0\.1|\[::1\]|localhost)(?::[0-9]{1,5})?(?:/[^?#]*)?)$",
        "https://host.example",
    ),
    (r"^[a-zA-Z0-9_.*/-]+$", "probe.*"),
    (r"\S", "probe"),
    (
        r"^[0-9a-f]{64}$",
        "0000000000000000000000000000000000000000000000000000000000000000",
    ),
    (r"^[A-Za-z0-9._/@-]+$", "org/probe"),
    (
        r"^https?://(?:127(?:\.[0-9]{1,3}){3}|\[::1\])(?::[0-9]{1,5})?/v1/systemone$",
        "http://127.0.0.1:8080/v1/systemone",
    ),
    (r"^https?://[^/?#@\s]+/?$", "http://host.example:8080"),
    (r"^[0-9]{5,25}$", "1234567"),
    (r"^[A-Z0-9]{5,16}$", "T0123456"),
    (r"^channels\.buzz\.[a-zA-Z0-9._-]+$", "channels.buzz.probe"),
    (
        r"^(https://[^\s/]+|http://(localhost|127\.[0-9.]+|\[::1\])(:[0-9]+)?)(/[^\s]*)?$",
        "https://host.example",
    ),
    (r"^@[^:\s]+:[^\s]+$", "@probe:host.example"),
    (r"^\+[1-9][0-9]{6,14}$", "+4900000000"),
    (r"^-?[0-9]{1,20}$", "-1001234567890"),
    (r"^[A-Za-z0-9_-]{1,256}$", "probe"),
    (r"^[A-Za-z0-9_]{5,32}$", "probebot"),
    (r"^[a-z]{2,3}(-[A-Za-z0-9]+)?$", "de"),
    (r"^[A-Za-z0-9_.-]{1,64}$", "probe"),
];

fn texts() -> Vec<Text> {
    fn walk(root: &Value, node: &Value, path: &[String], steps: &[String], out: &mut Vec<Text>) {
        let node = resolved(root, node);
        let kinds = match &node["type"] {
            Value::Array(kinds) => kinds.clone(),
            kind => vec![kind.clone()],
        };
        if !strings(&node).is_empty() || kinds.contains(&json!("string")) {
            out.push(Text {
                path: path.join("."),
                sample: sample(&path.join("."), &node),
                fixed: !strings(&node).is_empty(),
                steps: steps.to_vec(),
            });
        }
        let mut child = |name: &str, step: &str, node: &Value| {
            let path = [path, &[name.to_owned()]].concat();
            let steps = [steps, &[step.to_owned()]].concat();
            walk(root, node, &path, &steps, out);
        };
        for (name, node) in node["properties"].as_object().into_iter().flatten() {
            if !(path.is_empty() && name == "engine") {
                child(name, name, node);
            }
        }
        if node["items"].is_object() {
            child("*", "[]", &node["items"]);
        }
        if node["additionalProperties"].is_object() {
            child("*", "{}", &node["additionalProperties"]);
        }
        assert!(node.get("patternProperties").is_none(), "{path:?}");
        if node["type"].is_null() {
            for way in ["oneOf", "anyOf"] {
                for branch in node[way].as_array().into_iter().flatten() {
                    walk(root, branch, path, steps, out);
                }
            }
        }
    }
    let root = schema();
    let mut out = Vec::new();
    walk(&root, &root, &[], &[], &mut out);
    out
}

/// The least a value of this kind can be.
fn least(root: &Value, path: &str, node: &Value) -> Value {
    let node = resolved(root, node);
    if let Some(only) = node.get("const").or(node.get("default")) {
        return only.clone();
    }
    let kind = match &node["type"] {
        Value::Array(kinds) => kinds[0].clone(),
        kind => kind.clone(),
    };
    match kind.as_str() {
        Some("object") => filled(root, path, &node, Map::new()),
        Some("array") => {
            let count = node["minItems"].as_u64().unwrap_or(0);
            let items = (0..count).map(|_| least(root, path, &node["items"]));
            Value::Array(items.collect())
        }
        Some("integer" | "number") => node.get("minimum").cloned().unwrap_or(json!(1)),
        Some("boolean") => json!(false),
        _ => json!(sample(path, &node)),
    }
}

/// `fields` with what else has to be there.
fn filled(root: &Value, path: &str, node: &Value, mut fields: Map<String, Value>) -> Value {
    for name in node["required"].as_array().into_iter().flatten() {
        let name = name.as_str().unwrap();
        if !fields.contains_key(name) {
            let path = format!("{path}.{name}");
            let value = least(root, &path, &node["properties"][name]);
            fields.insert(name.to_owned(), value);
        }
    }
    Value::Object(fields)
}

impl Text {
    /// The part of a configuration that has `value` here, and beside it only what must be there.
    fn holding(&self, value: &Value) -> Value {
        fn build(root: &Value, node: &Value, steps: &[String], value: &Value) -> Value {
            let node = resolved(root, node);
            let Some((step, rest)) = steps.split_first() else {
                return value.clone();
            };
            let branches = ["oneOf", "anyOf"]
                .iter()
                .filter_map(|way| node[*way].as_array());
            let node = if step == "[]" && !node["items"].is_object() {
                let list = branches
                    .flatten()
                    .find(|branch| branch["items"].is_object());
                list.unwrap().clone()
            } else {
                node
            };
            match step.as_str() {
                "[]" => json!([build(root, &node["items"], rest, value)]),
                "{}" => {
                    let names = &node["propertyNames"];
                    let name = match (strings(names).into_iter().next(), names["pattern"].as_str())
                    {
                        (Some(name), _) => name,
                        (None, Some(pattern)) if pattern.starts_with("^[A-Z") => "PROBE".into(),
                        _ => "probe".into(),
                    };
                    json!({ name: build(root, &node["additionalProperties"], rest, value) })
                }
                name => {
                    let child = build(root, &node["properties"][name], rest, value);
                    filled(
                        root,
                        name,
                        &node,
                        Map::from_iter([(name.to_owned(), child)]),
                    )
                }
            }
        }
        let root = schema();
        build(&root, &root, &self.steps, value)
    }
}

/// What an archive has of `before`, and the names of what was replaced.
fn archived(before: &Value) -> (Value, Vec<String>) {
    let schema = schema();
    let (mut after, mut keys) =
        cfg::placeholder_with_schema(before, &schema, BACKUP_PLACEHOLDER).unwrap();
    cfg::keep_known_texts(before, &mut after, &mut keys);
    cfg::drop_refused_placeholders(&mut after);
    (after, keys)
}

/// Put together here, so that no text in this file looks like a key.
fn key() -> String {
    format!("sk-{}", "a1B2c3D4e5F6g7H8".repeat(2))
}

/// The value the steps of a text lead to.
fn at<'a>(config: &'a Value, steps: &[String]) -> Option<&'a Value> {
    steps
        .iter()
        .try_fold(config, |value, step| match step.as_str() {
            "[]" => value.get(0),
            "{}" => value.as_object()?.values().next(),
            name => value.get(name),
        })
}

fn is_program(path: &str) -> bool {
    cfg::PROGRAMS.iter().any(|(program, _)| *program == path)
}

/// What becomes of a text at this place.
fn decision(text: &Text) -> &'static str {
    let left = |value: &str| {
        let (after, _) = archived(&text.holding(&json!(value)));
        at(&after, &text.steps)
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    if left(&text.sample).as_deref() != Some(&text.sample) {
        return "secret";
    }
    let address = left("https://user:word@host.example/path?token=1");
    if address.is_some_and(|address| address.contains("REDACTED") && !address.contains("word")) {
        return "address";
    }
    let key = key();
    if left(&key).as_deref() == Some(&key) {
        if is_program(&text.path) {
            return "program";
        }
        "stays"
    } else {
        "name"
    }
}

/// Every text of the configuration is on the list `archive-texts.txt`, with what an archive has of it. A new field is
/// not, and this test says so. Decide then, add its line, and make the code do it:
///
/// - `stays`: its text is no secret. That is also true of ids of chats and people.
/// - `name`: the name of a secret, or an id. It stays unless it looks like a pasted key.
/// - `address`: a URL. It stays without what logs in.
/// - `secret`: a placeholder stands there. The schema has to say so with `x-sensitive`.
/// - `program`: the harness starts what it names: a program, a script, a library, an image. It stays in the archive, but
///   a restore does not take it over from there. `PROGRAMS` has to name it.
#[test]
fn somebody_has_decided_about_every_text() {
    let decided: BTreeMap<_, _> = include_str!("archive-texts.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| line.rsplit_once(' ').unwrap())
        .collect();
    let mut found = BTreeMap::new();
    for text in texts().iter().filter(|text| !text.fixed) {
        found.insert(text.path.clone(), decision(text));
    }
    assert!(found.len() > 150, "{}", found.len());
    let different: Vec<_> = found
        .iter()
        .filter(|(path, now)| decided.get(path.as_str()) != Some(now))
        .map(|(path, now)| format!("{path} {now}"))
        .collect();
    assert!(
        different.is_empty(),
        "not as decided:\n{}",
        different.join("\n")
    );
    for path in decided.keys() {
        assert!(
            found.contains_key(*path),
            "{path} is no text of the configuration"
        );
    }
}

/// Where the schema leaves room for members it does not describe, and what is known to be there: `=` stays, `-` is
/// replaced. A text in an undescribed member is replaced unless `KEPT_BESIDE` names it, and no test can find such a
/// member by itself. So each open place is on this list, and a new one turns the test red: look then what the code
/// reads there.
const OPEN: &[(&str, &[&str])] = &[
    ("logs.otlp", &[]),
    ("modules.*", &["- anything"]),
    ("oauth", &["- anything"]),
    (
        "providers.*",
        &[
            "= billingPath",
            "= defaultModel",
            "- federated.command",
            "= models.*",
            "= strategy",
            "- anything",
        ],
    ),
    ("providers.*.entries.*", &[]),
    ("providers.*.profile", &["= billing_path"]),
    ("providers.*.profile.redirect", &[]),
    ("providers.*.profile.refresh", &[]),
    (
        "providers.mcp",
        &["= allowedCommands.*", "= inlineCodeCommands.*"],
    ),
    (
        "providers.mcp.servers.*",
        &["= scope.agentId", "= scope.kind", "= trust"],
    ),
    (
        "providers.mcp.servers.*.transport",
        &["= cwd", "= fromHost.*"],
    ),
    ("providers.media", &[]),
    ("providers.media.adapters.*", &[]),
    ("voice.local.catalogOverride", &["= vad", "- anything"]),
];

/// A program is marked in the list of texts, or it is one of the members above.
#[test]
fn every_program_is_on_one_of_the_lists() {
    let texts = include_str!("archive-texts.txt");
    let same = |place: String, program: &str| {
        let (place, program): (Vec<_>, Vec<_>) =
            (place.split('.').collect(), program.split('.').collect());
        let mut both = place.iter().zip(&program);
        place.len() == program.len() && both.all(|(one, other)| *one == "*" || one == other)
    };
    for (program, setting) in cfg::PROGRAMS {
        let marked = texts.lines().any(|it| it == format!("{program} program"));
        let member = OPEN.iter().any(|(place, members)| {
            let mut members = members.iter();
            members.any(|member| same(format!("{place}.{}", &member[2..]), program))
        });
        assert!(marked || member, "{program}");
        assert!(program.starts_with(setting), "{program}");
    }
}

/// The objects that may have members the schema does not describe. Those it calls public stay as they are.
fn open_places() -> Vec<String> {
    fn walk(root: &Value, node: &Value, path: &[String], out: &mut Vec<String>) {
        let node = resolved(root, node);
        let object = node["type"] == "object" || node["properties"].is_object();
        let more = node.get("additionalProperties");
        if object
            && more.is_none_or(|more| *more == json!(true))
            && node["x-unknown-members"] != "public"
        {
            out.push(path.join("."));
        }
        let mut child = |name: &str, node: &Value| {
            walk(root, node, &[path, &[name.to_owned()]].concat(), out);
        };
        for (name, node) in node["properties"].as_object().into_iter().flatten() {
            if !(path.is_empty() && name == "engine") {
                child(name, node);
            }
        }
        for name in ["items", "additionalProperties"] {
            if node[name].is_object() {
                child("*", &node[name]);
            }
        }
        for way in ["oneOf", "anyOf"] {
            for branch in node[way].as_array().into_iter().flatten() {
                walk(root, branch, path, out);
            }
        }
    }
    let root = schema();
    let mut out = Vec::new();
    walk(&root, &root, &[], &mut out);
    out.sort();
    out.dedup();
    out
}

#[test]
fn every_open_place_is_known_with_what_is_in_it() {
    let known: Vec<_> = OPEN.iter().map(|(place, _)| place.to_string()).collect();
    assert_eq!(open_places(), known, "an open place nobody has looked at");
    for (place, members) in OPEN {
        for member in *members {
            let (stays, name) = member.split_at(2);
            let steps: Vec<_> = place.split('.').chain(name.split('.')).collect();
            // `*` is a place in a list below these, and any name elsewhere.
            let config =
                steps
                    .iter()
                    .enumerate()
                    .rev()
                    .fold(json!("probe"), |below, (at, step)| {
                        let list = at > 0
                            && [
                                "entries",
                                "servers",
                                "adapters",
                                "models",
                                "fromHost",
                                "allowedCommands",
                                "inlineCodeCommands",
                            ]
                            .contains(&steps[at - 1]);
                        match *step {
                            "*" if list => json!([below]),
                            "*" => json!({ "probe": below }),
                            name => json!({ name: below }),
                        }
                    });
            let (after, keys) = archived(&config);
            assert_eq!(after == config, stays == "= ", "{place} {member}: {after}");
            assert_eq!(keys.is_empty(), stays == "= ", "{place} {member}: {keys:?}");
        }
    }
}

/// Whatever is replaced, the copy is as valid as the configuration was: nothing keeps the harness from starting.
#[test]
fn no_placeholder_makes_a_configuration_invalid() {
    for text in texts() {
        for value in [
            text.sample.clone(),
            key(),
            format!("{}{}", text.sample, key()),
        ] {
            let before = text.holding(&json!(value));
            let (after, _) = archived(&before);
            let faults = |config| cfg::validate(config).err().unwrap_or_default();
            let known = faults(&before);
            for fault in faults(&after) {
                assert!(known.contains(&fault), "{}: {fault}: {after}", text.path);
            }
        }
    }
}

/// An archive of an earlier version has placeholders where ids were. The list gets shorter, the rest stays, and the
/// names say what to set again. Nobody gets in who could not before.
#[test]
fn a_file_with_old_placeholders_is_valid_without_them() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("config.json");
    let load = |config: &Value| {
        std::fs::write(&file, config.to_string()).unwrap();
        cfg::load_without_placeholders(&file)
    };
    let secret = "channels.telegram.botToken";
    let telegram = json!({"enabled": true, "tokenSecret": secret,
        "allowlist": [BACKUP_PLACEHOLDER, 7001, BACKUP_PLACEHOLDER], "userAllowlist": [BACKUP_PLACEHOLDER]});
    let old = json!({"schemaVersion": 1, "channels": {"telegram": telegram}});
    assert!(cfg::validate(&old).is_err());
    let (now, dropped) = load(&old).unwrap();
    let telegram = &now["channels"]["telegram"];
    assert_eq!(telegram["allowlist"], json!([7001]));
    assert_eq!(
        telegram["userAllowlist"],
        json!([]),
        "nobody, not everybody"
    );
    assert_eq!(telegram["tokenSecret"], secret);
    assert_eq!(
        dropped,
        [
            "channels.telegram.allowlist.0",
            "channels.telegram.allowlist.2",
            "channels.telegram.userAllowlist.0"
        ]
    );
    for name in dropped {
        let setting = cfg::archive_setting(&name).unwrap();
        assert_eq!(setting.key, name.rsplit_once('.').unwrap().0);
        assert!(setting.list);
    }

    // Any other fault is one for the person, and a valid file is left alone.
    let mut wrong = old.clone();
    wrong["core"] = json!({"nothing": 1});
    assert!(load(&wrong).is_none());
    assert!(load(&json!({"schemaVersion": 1, "nothing": BACKUP_PLACEHOLDER})).is_none());
    assert!(load(&json!({"schemaVersion": 1})).is_none());
}

/// Where the schema says nothing, the core refuses a placeholder: it goes as well, and a description goes whole.
#[test]
fn a_placeholder_the_core_refuses_is_taken_out() {
    let hold = BACKUP_PLACEHOLDER;
    let mut config = json!({
        "providers": {"mine": {"defaultModel": hold, "note": hold, "models": ["org/one", hold]}},
        "voice": {"local": {"catalogOverride": {"models": {"one": {"engine": hold, "kind": hold}}}}}
    });
    let dropped = cfg::drop_refused_placeholders(&mut config);
    assert_eq!(
        dropped,
        [
            "providers.mine.defaultModel",
            "providers.mine.models.1",
            "voice.local.catalogOverride"
        ]
    );
    let mine = json!({"note": hold, "models": ["org/one"]});
    assert_eq!(
        config,
        json!({"providers": {"mine": mine}, "voice": {"local": {}}})
    );
    let whole = cfg::archive_setting("voice.local.catalogOverride.models.one.kind").unwrap();
    assert_eq!(
        (whole.key.as_str(), whole.list),
        ("voice.local.catalogOverride", false)
    );
    assert!(cfg::archive_setting("channels.telegram.webhook.secret").is_none());
    assert!(cfg::archive_setting("voice.local.catalogOverride.opaque").is_none());
}

/// The core does not start with half a voice catalog. What nobody reads in it is replaced as everywhere.
#[test]
fn a_voice_catalog_stays_whole_or_goes_whole() {
    let model = |url: &str| {
        json!({"kind": "tts", "engine": "vits", "displayName": "One voice, my own",
            "licence": {"id": "MIT", "name": "MIT", "commercial": true, "status": "confirmed"},
            "download": [{"url": url, "sha256": "0a".repeat(32), "path": "one.onnx"}], "roles": {"model": "one.onnx"}})
    };
    let config = |url: &str| {
        json!({"voice": {"local": {"enabled": true, "catalogOverride": {"opaque": "whatever", "models": {"one": model(url)},
            "languages": {"de": {"name": "Deutsch", "stt": {"fast": "two"}, "tts": {"fast": "one"}}}}}}})
    };
    let before = config("https://host.example/one.onnx");
    let (after, keys) = archived(&before);
    let mut expected = before.clone();
    expected["voice"]["local"]["catalogOverride"]["opaque"] = json!(BACKUP_PLACEHOLDER);
    assert_eq!(after, expected);
    assert_eq!(keys, ["voice.local.catalogOverride.opaque"]);

    let (after, keys) = archived(&config("https://host.example/one.onnx?token=1"));
    assert_eq!(after, json!({"voice": {"local": {"enabled": true}}}));
    assert_eq!(keys, ["voice.local.catalogOverride"]);
}
