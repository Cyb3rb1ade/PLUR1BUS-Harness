//! Which texts outside the engine's settings a backup keeps although the harness schema cannot tell what they are, and
//! what becomes of a placeholder with which nothing would start.
//!
//! The schema decides about every text (`placeholder_with_schema`): one it knows stays, a secret or an unknown one is
//! replaced. It knows nothing about a value it describes only as one of several kinds, and nothing about the members a
//! provider has beyond the described ones. Those named here stay all the same, in their form only. A chat id is no
//! secret: without the lists of who may write to a bot nobody can, and the archive has all the conversations anyway.
//! `tests/archive_texts.rs` fails for a field of the schema about which nobody has decided.
use super::engine_settings::{EngineSetting, Shape, BACKUP_PLACEHOLDER};
use super::{
    apply_defaults, looks_like_pasted_key, mask_url_credentials, read_unvalidated, validate,
    validator, Config,
};
use serde_json::Value;
use std::path::Path;
use Shape::{Id, Label, Model, Program, SecretName};

/// The fields whose text stays, one by one. `*` is a name or a place in a list.
pub const KEPT_BESIDE: &[(&str, Shape)] = &[
    ("channels.telegram.allowlist.*", Id),
    ("channels.telegram.userAllowlist.*", Id),
    ("mcp.servers.*.agents", Id),
    ("mcp.servers.*.agents.*", Id),
    // The schema does not describe these members of a provider. With a placeholder in one of them the core refuses it.
    ("providers.*.billingPath", Label),
    ("providers.*.defaultModel", Model),
    ("providers.*.models.*", Model),
    ("providers.*.profile.billing_path", Label),
    ("providers.*.strategy", Label),
    // The same with MCP servers somebody entered by hand. What they may start is no secret, and a restore does not take
    // it over from another computer.
    ("providers.mcp.allowedCommands.*", Program),
    ("providers.mcp.inlineCodeCommands.*", Program),
    ("providers.mcp.servers.*.scope.agentId", Id),
    ("providers.mcp.servers.*.scope.kind", Label),
    ("providers.mcp.servers.*.transport.cwd", Program),
    ("providers.mcp.servers.*.transport.fromHost.*", Id),
    ("providers.mcp.servers.*.trust", Label),
    ("providers.openaiVoice.billing_path", Label),
    ("providers.openaiVoice.kind", Label),
    ("providers.openaiVoice.region", Label),
    ("providers.openaiVoice.secretRef", SecretName),
];

/// The settings that name a program, a script or an image to start, and the setting each of them belongs to. A restore
/// takes none of them from an archive: that setting counts as it is in the home, as a whole, because the arguments and
/// the environment decide as much as the program. Marked `program` in `tests/archive-texts.txt`.
pub const PROGRAMS: &[(&str, &str)] = &[
    ("auth.openai.federated.command", "auth.openai.federated"),
    ("containers.image", "containers.image"),
    (
        "media.adapters.coreml.binary",
        "media.adapters.coreml.binary",
    ),
    (
        "providers.mcp.allowedCommands.*",
        "providers.mcp.allowedCommands",
    ),
    (
        "providers.mcp.inlineCodeCommands.*",
        "providers.mcp.inlineCodeCommands",
    ),
    (
        "providers.mcp.servers.*.transport.command",
        "providers.mcp.servers",
    ),
    // The schema does not describe this member.
    (
        "providers.openaiVoice.federated.command",
        "providers.openaiVoice.federated",
    ),
];

/// The voice catalog of a person. It stays whole, or goes whole if one of its texts looks like a secret: the core does
/// not start with half of one.
const CATALOG: &str = "voice.local.catalogOverride";
/// Its texts. It has room for others, which nobody reads; they are replaced like every unknown text.
const CATALOG_TEXTS: &[&str] = &[
    "vad",
    "models.*.id",
    "models.*.kind",
    "models.*.engine",
    "models.*.displayName",
    "models.*.language",
    "models.*.defaultSpeaker",
    "models.*.packageStatus",
    "models.*.licence.*",
    "models.*.download.*.*",
    "models.*.roles.*",
    "languages.*.name",
    "languages.*.stt.*",
    "languages.*.tts.*",
];

fn pointer(path: &[String]) -> String {
    let names = path.iter();
    let names = names.map(|name| name.replace('~', "~0").replace('/', "~1"));
    names.map(|name| format!("/{name}")).collect()
}

fn children(value: &Value) -> Vec<(String, &Value)> {
    match value {
        Value::Object(map) => map
            .iter()
            .map(|(name, value)| (name.clone(), value))
            .collect(),
        Value::Array(items) => {
            let items = items.iter().enumerate();
            items.map(|(at, value)| (at.to_string(), value)).collect()
        }
        _ => Vec::new(),
    }
}

/// Every place in `config` that `pattern` names.
fn places<'a>(config: &'a Value, pattern: &str) -> Vec<(Vec<String>, &'a Value)> {
    let mut found = vec![(Vec::new(), config)];
    for name in pattern.split('.') {
        found = found
            .into_iter()
            .flat_map(|(path, value)| {
                let mut below = children(value);
                below.retain(|(child, _)| name == "*" || name == child);
                below
                    .into_iter()
                    .map(move |(child, value)| ([&path[..], &[child]].concat(), value))
            })
            .collect();
    }
    found
}

/// It can be no credential.
fn harmless(value: &Value) -> bool {
    value.as_str().is_some_and(|text| {
        let hash = text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit());
        hash || !looks_like_pasted_key(value) && mask_url_credentials(text) == *text
    })
}

/// Put back into `after`, the copy for the archive, what is known here to be no secret, and take it off the `keys` of
/// what was replaced.
pub fn keep_known_texts(before: &Value, after: &mut Value, keys: &mut Vec<String>) {
    for (pattern, shape) in KEPT_BESIDE {
        for (path, value) in places(before, pattern) {
            let kept = value.as_str().filter(|text| shape.fits(text));
            if let (Some(_), Some(place)) = (kept, after.pointer_mut(&pointer(&path))) {
                *place = value.clone();
                let key = path.join(".");
                keys.retain(|replaced| *replaced != key);
            }
        }
    }
    let mut whole = true;
    let texts = CATALOG_TEXTS.iter();
    for (path, value) in texts.flat_map(|text| places(before, &format!("{CATALOG}.{text}"))) {
        let key = path.join(".");
        if !keys.contains(&key) {
            continue;
        }
        if harmless(value) {
            keys.retain(|replaced| *replaced != key);
            if let Some(place) = after.pointer_mut(&pointer(&path)) {
                *place = value.clone();
            }
        } else {
            whole = false;
        }
    }
    if !whole {
        remove(after, &split(CATALOG));
        let below = format!("{CATALOG}.");
        keys.retain(|replaced| !replaced.starts_with(&below));
        keys.push(CATALOG.to_owned());
    }
}

fn split(key: &str) -> Vec<String> {
    key.split('.').map(str::to_owned).collect()
}

fn remove(config: &mut Value, path: &[String]) {
    let Some((last, parents)) = path.split_last() else {
        return;
    };
    match config.pointer_mut(&pointer(parents)) {
        Some(Value::Object(map)) => {
            map.remove(last);
        }
        Some(Value::Array(items)) => {
            if let Some(at) = last.parse().ok().filter(|at| *at < items.len()) {
                items.remove(at);
            }
        }
        _ => {}
    }
}

/// Where a placeholder of an archive stands, in the order of the document.
pub(crate) fn placeholders(config: &Value) -> Vec<Vec<String>> {
    fn walk(value: &Value, path: &[String], out: &mut Vec<Vec<String>>) {
        if value.as_str() == Some(BACKUP_PLACEHOLDER) {
            out.push(path.to_vec());
        }
        for (name, value) in children(value) {
            walk(value, &[path, &[name]].concat(), out);
        }
    }
    let mut out = Vec::new();
    walk(config, &[], &mut out);
    out
}

/// Whether `pattern` names the place of `names`.
fn named(pattern: &str, names: &[String]) -> bool {
    let parts: Vec<_> = pattern.split('.').collect();
    let mut both = parts.iter().zip(names);
    names.len() == parts.len() && both.all(|(part, name)| *part == "*" || part == name)
}

/// Whether it is the voice catalog, or one of its texts.
fn of_the_catalog(names: &[String]) -> bool {
    let catalog = split(CATALOG);
    let below = names.strip_prefix(&catalog[..]);
    below.is_some_and(|below| {
        below.is_empty() || CATALOG_TEXTS.iter().any(|text| named(text, below))
    })
}

/// The settings to take out of `config` because of a placeholder: where the schema refuses it, where it makes a list a
/// wrong one, and where a text named here was, which the core refuses instead.
pub(crate) fn refused_placeholders(config: &Value) -> Vec<Vec<String>> {
    let found = placeholders(config);
    if found.is_empty() {
        return found;
    }
    let mut filled = config.clone();
    apply_defaults(&mut filled);
    let faults: Vec<_> = validator()
        .iter_errors(&filled)
        .map(|error| error.instance_path.to_string())
        .collect();
    let whole = |path: Vec<String>| {
        if of_the_catalog(&path) {
            split(CATALOG)
        } else {
            path
        }
    };
    let refused = |path: &Vec<String>| {
        if of_the_catalog(path) || KEPT_BESIDE.iter().any(|(it, _)| named(it, path)) {
            return true;
        }
        let list = pointer(&path[..path.len().saturating_sub(1)]);
        let listed = config.pointer(&list).is_some_and(Value::is_array);
        let at = pointer(path);
        faults
            .iter()
            .any(|fault| *fault == at || listed && *fault == list)
    };
    let mut found: Vec<_> = found.into_iter().map(whole).collect();
    found.dedup();
    found.into_iter().filter(refused).collect()
}

/// Take out the placeholders with which nothing would start. A list gets shorter by
/// them, any other setting gets its default. Returns their names.
pub fn drop_refused_placeholders(config: &mut Value) -> Vec<String> {
    let mut dropped = Vec::new();
    loop {
        let refused = refused_placeholders(config);
        if refused.is_empty() {
            dropped.sort();
            return dropped;
        }
        // From the end, so that the places in a list stay right.
        for path in refused.iter().rev() {
            remove(config, path);
            dropped.push(path.join("."));
        }
    }
}

/// A configuration file that is not valid, but is without the placeholders of an earlier version's archive: what it is
/// then, and what was taken out. `None` for every other file.
pub fn load_without_placeholders(path: &Path) -> Option<(Config, Vec<String>)> {
    let mut config = read_unvalidated(path).ok()?;
    if validate(&config).is_ok() {
        return None;
    }
    let dropped = drop_refused_placeholders(&mut config);
    apply_defaults(&mut config);
    (!dropped.is_empty() && validate(&config).is_ok()).then_some((config, dropped))
}

/// How to set again what an archive does not have, unless it is a secret or nobody knows it: a setting of the engine or
/// one of those named here.
pub fn archive_setting(key: &str) -> Option<EngineSetting> {
    if key.starts_with("engine.") {
        return super::engine_setting(key);
    }
    let path = split(key);
    let (count, list) = if of_the_catalog(&path) {
        (split(CATALOG).len(), false)
    } else {
        let mut kept = KEPT_BESIDE.iter();
        let (pattern, _) = kept.find(|(pattern, _)| named(pattern, &path))?;
        let list = pattern.ends_with(".*");
        (path.len() - usize::from(list), list)
    };
    Some(EngineSetting {
        key: path[..count].join("."),
        values: Vec::new(),
        list,
        place: false,
    })
}
