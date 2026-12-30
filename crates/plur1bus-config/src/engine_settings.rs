//! Which texts of the engine's settings a backup keeps.
//!
//! The harness schema hands `engine` through and knows few of its fields. A text it does not know is replaced in the
//! archive, because it could be a secret. The engine's own schema says what these fields are, so a value out of a fixed
//! list stays, and so do the texts of the fields named here. Every other text is replaced. `tests/engine_settings.rs`
//! fails for a field of the engine that is on none of the lists, until somebody has decided about it.
use super::looks_like_pasted_key;
use serde_json::{json, Value};
use std::sync::OnceLock;

/// Stands in an archive where a text was replaced. The Rust engine does not start with it. It matches
/// `^[A-Za-z0-9_-]{1,256}$`, the schema's pattern for a webhook secret.
pub const BACKUP_PLACEHOLDER: &str = "backup-redacted-replaced-on-restore";

const PINNED: &str = include_str!("../../plur1bus-engine/schema/engine-config.schema.json");

/// A file with settings only the native engine has.
pub struct NativeFile {
    pub name: &'static str,
    text: &'static str,
    /// Where they belong.
    place: &'static [&'static str],
    /// The file describes the setting at that place itself. Otherwise it adds its properties to those that are there.
    whole: bool,
}

pub const NATIVE: [NativeFile; 5] = [
    NativeFile {
        name: "native-neo-n1.schema.json",
        text: include_str!("../../plur1bus-engine/schema/native-neo-n1.schema.json"),
        place: &["neo"],
        whole: false,
    },
    NativeFile {
        name: "native-recall-hybrid.schema.json",
        text: include_str!("../../plur1bus-engine/schema/native-recall-hybrid.schema.json"),
        place: &["recall", "hybridEnabled"],
        whole: true,
    },
    NativeFile {
        name: "native-recall-context.schema.json",
        text: include_str!("../../plur1bus-engine/schema/native-recall-context.schema.json"),
        place: &["recall", "contextWeighting"],
        whole: true,
    },
    NativeFile {
        name: "native-recall-score.schema.json",
        text: include_str!("../../plur1bus-engine/schema/native-recall-score.schema.json"),
        place: &["recall"],
        whole: false,
    },
    NativeFile {
        name: "native-critical-push.schema.json",
        text: include_str!("../../plur1bus-engine/schema/native-critical-push.schema.json"),
        place: &["criticalPush"],
        whole: false,
    },
];

/// What a text has to look like to stay. A value of another form is replaced like an unknown one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Shape {
    /// `de`, `en-GB`
    Language,
    /// `Europe/Berlin`, `+02:00`
    TimeZone,
    /// `0 3 * * *`
    Schedule,
    /// `org/name:version`, and neither an address nor a path
    Model,
    /// `q8`, `l2`: a short word
    Label,
    /// The hash of a commit, or a plain name like `v2`
    Revision,
    /// What a local model wants in front of a text; one of [`PREFIXES`]
    Prefix,
    /// A short word, or the prefixes, the pooling and the limit of tokens as the engine writes them down
    PrefixScheme,
    /// Where the engine puts cards. It must never be replaced: they would go somewhere else.
    Place,
    /// The id of a chat, a person or an agent, as a channel or the harness gives it
    Id,
    /// The name of a secret in the secret store, never its value
    SecretName,
    /// The name or the path of a program, without arguments
    Program,
}
use Shape::{
    Id, Label, Language, Model, Place, Prefix, PrefixScheme, Program, Revision, Schedule,
    SecretName, TimeZone,
};

/// The prefixes of the models the engine knows. Another one is a text somebody wrote, and is replaced.
pub const PREFIXES: [&str; 6] = [
    "query: ",
    "passage: ",
    "Query: ",
    "Document: ",
    "task: search result | query: ",
    "title: none | text: ",
];

/// The fields whose text stays, one by one. `*` is a name or a place in a list.
pub const KEPT: &[(&str, Shape)] = &[
    ("afterthought.timezone", TimeZone),
    ("captureChunkingJev.model", Model),
    ("chatModels.*", Model),
    ("criticalPush.model", Model),
    ("dreaming.frequency", Schedule),
    ("dreaming.timezone", TimeZone),
    // These say in which vector space the cards are. With one of them missing the engine takes it for another space and
    // refuses the store, so they stay together. A change of the model writes them into the configuration.
    ("embedding.dtype", Label),
    ("embedding.local.passagePrefix", Prefix),
    ("embedding.local.queryPrefix", Prefix),
    ("embedding.local.revision", Revision),
    ("embedding.normalization", Label),
    ("embedding.prefixScheme", PrefixScheme),
    ("embedding.revision", Revision),
    ("embedding.routes.*.identity.model", Model),
    ("embedding.routes.*.namespace", Place),
    ("emotion.t3.model", Model),
    ("eveningReview.cron", Schedule),
    ("eveningReview.timezone", TimeZone),
    ("language", Language),
    ("llmRouter.agentModels.*.*", Model),
    ("llmRouter.defaultModel", Model),
    ("morningReview.cron", Schedule),
    ("morningReview.timezone", TimeZone),
    ("namespaces.activeRecallNamespaces.*", Place),
    ("namespaces.activeWriteNamespace", Place),
    ("namespaces.legacyReadOnlyNamespaces.*", Place),
    ("obsidianBridge.eveningReview.cron", Schedule),
    ("obsidianBridge.eveningReview.timezone", TimeZone),
    ("obsidianBridge.morningReview.cron", Schedule),
    ("obsidianBridge.morningReview.timezone", TimeZone),
    ("personaVoice.cron", Schedule),
    ("personaVoice.timezone", TimeZone),
    ("reembedding.activeGeneration", Place),
    ("reembedding.fingerprintId", Place),
    ("reranker.fallbackModel", Model),
    ("reranker.local.model", Model),
    ("reranker.model", Model),
    ("schicht15.model", Model),
    // Without the lists of who may do what nobody may, or everybody.
    ("security.allowedChatIds.*", Id),
    ("security.allowedUserIds.*", Id),
    ("skillMiner.cron", Schedule),
    ("skillMiner.model", Model),
    ("skillMiner.timezone", TimeZone),
    ("styleDirective.timezone", TimeZone),
    ("timezone", TimeZone),
];

/// The fields whose text is replaced although it is no secret: paths, people, chats, free text, and what nobody has
/// asked for yet.
pub const REPLACED: &[&str] = &[
    "baseDbPath",
    "embedding.instruction",
    "embedding.local.cacheDir",
    "embedding.routes.*.agentId",
    "embedding.routes.*.identity.artifacts.*.path",
    "embedding.routes.*.identity.artifacts.*.sha256",
    "embedding.routes.*.identity.dtype",
    "embedding.routes.*.identity.instruction",
    "embedding.routes.*.identity.normalization",
    "embedding.routes.*.identity.pooling",
    "embedding.routes.*.identity.prefixScheme",
    "embedding.routes.*.identity.provider",
    "embedding.routes.*.identity.revision",
    "emotion.temperaments.*.preset",
    "featuresConfirmedAt",
    "groupReasoningFilter.prefixes.*",
    "healthWatch.gatewayLogDir",
    "llmRouter.dashboardAgents.*",
    "metaCognition.llmReportMode",
    "neo.statePath",
    "neo.workspaceAliases.*",
    "neo.workspaces.*.agent",
    "neo.workspaces.*.agentId",
    "neo.workspaces.*.agent_id",
    "neo.workspaces.*.alias",
    "neo.workspaces.*.aliases.*",
    "neo.workspaces.*.dir",
    "neo.workspaces.*.id",
    "neo.workspaces.*.label",
    "neo.workspaces.*.legacyKeys.*",
    "neo.workspaces.*.path",
    "neo.workspaces.*.paths.*",
    "neo.workspaces.*.workspace",
    "neo.workspaces.*.workspaceDir",
    "neo.workspaces.*.workspaceId",
    "neo.workspaces.*.workspaceKey",
    "neo.workspaces.*.workspacePath",
    "neo.workspaces.*.workspace_id",
    "obsidianBridge.agents.include.*",
    "obsidianBridge.graphLinks.blockId",
    "obsidianBridge.graphLinks.tiers.*",
    "obsidianBridge.ignoreGlobs.*",
    "obsidianBridge.includeGlobs.*",
    "obsidianBridge.reviewRoot",
    "obsidianBridge.vaultPath",
    "obsidianBridge.workspaceRoot",
    "obsidianBridge.workspaces.*.agentId",
    "obsidianBridge.workspaces.*.agent_id",
    "obsidianBridge.workspaces.*.dir",
    "obsidianBridge.workspaces.*.id",
    "obsidianBridge.workspaces.*.ignoreGlobs.*",
    "obsidianBridge.workspaces.*.includeGlobs.*",
    "obsidianBridge.workspaces.*.label",
    "obsidianBridge.workspaces.*.path",
    "obsidianBridge.workspaces.*.workspace",
    "obsidianBridge.workspaces.*.workspaceId",
    "obsidianBridge.workspaces.*.workspace_id",
    "reactionNudge.palette",
    "reranker.fallbackCacheDir",
    "reranker.fallbackRevision",
    "reranker.local.cacheDir",
    "reranker.local.dtype",
    "reranker.local.revision",
];

/// The fields that hold a credential, the name of one or where it is, or an address with one in it. They are marked in the harness
/// schema, which decides what becomes of them.
pub const SECRET: &[&str] = &[
    "captureChunkingJev.apiKeyEnv",
    "criticalPush.apiKey",
    "criticalPush.apiKey.id",
    "criticalPush.apiKey.provider",
    "criticalPush.apiKeyRef",
    "criticalPush.baseUrl",
    "embedding.apiKey",
    "embedding.apiKey.id",
    "embedding.apiKey.provider",
    "embedding.apiKeyEnv",
    "embedding.apiKeyRef",
    "embedding.baseUrl",
    "embedding.fallback.apiKey",
    "embedding.fallback.apiKey.id",
    "embedding.fallback.apiKey.provider",
    "embedding.fallback.baseUrl",
    "emotion.t3.apiKey",
    "emotion.t3.apiKey.id",
    "emotion.t3.apiKey.provider",
    "emotion.t3.apiKeyRef",
    "emotion.t3.baseUrl",
    "merging.apiKey",
    "merging.apiKey.id",
    "merging.apiKey.provider",
    "merging.apiKeyRef",
    "merging.baseUrl",
    "reminders.webhookUrl",
    "reranker.apiKey",
    "reranker.apiKey.id",
    "reranker.apiKey.provider",
    "reranker.apiKeyEnv",
    "reranker.apiKeyRef",
    "reranker.baseUrl",
    "schicht15.apiKey",
    "schicht15.apiKey.id",
    "schicht15.apiKey.provider",
    "schicht15.apiKeyRef",
    "schicht15.baseUrl",
    "skillMiner.apiKey",
    "skillMiner.apiKey.id",
    "skillMiner.apiKey.provider",
    "skillMiner.apiKeyRef",
    "skillMiner.baseUrl",
];

fn parsed(text: &str) -> Value {
    serde_json::from_str(text).expect("embedded engine schema")
}

/// The schema of the engine's settings, put together from the files the engine reads.
pub fn engine_schema() -> &'static Value {
    static SCHEMA: OnceLock<Value> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        let mut schema = parsed(PINNED);
        // The one setting with a text that is in none of the files (`schema/DRIFT.json`).
        schema["properties"]["groupReasoningFilter"] = json!({"type":"object","additionalProperties":false,
            "properties":{"enabled":{"type":"boolean"},"prefixes":{"type":"array","items":{"type":"string"}}}});
        schema["properties"]["runtime"]["properties"]["traceRegistrations"] =
            json!({"type":"boolean"});
        for native in NATIVE {
            let file = parsed(native.text);
            let mut node = &mut schema;
            for name in native.place {
                node = &mut node["properties"][name];
            }
            if native.whole {
                *node = file;
            } else if let Some(fields) = file["properties"].as_object() {
                for (name, field) in fields {
                    node["properties"][name] = field.clone();
                }
            }
        }
        schema
    })
}

/// The settings in `engine` that only the Rust engine has, by their names. The Node engine refuses its whole
/// configuration while one of them is there.
pub fn only_in_rust(engine: &Value) -> Vec<String> {
    let pinned = parsed(PINNED);
    let set = |path: &[&str]| {
        let value = path.iter().try_fold(engine, |node, name| node.get(*name));
        value.is_some_and(|value| !value.is_null())
    };
    let refused = |path: &[&str]| {
        let Some((name, place)) = path.split_last() else {
            return false;
        };
        let node = place
            .iter()
            .try_fold(&pinned, |node, name| node["properties"].get(*name));
        node.is_some_and(|node| {
            node["additionalProperties"] == false && node["properties"].get(*name).is_none()
        })
    };
    let mut found = Vec::new();
    for native in NATIVE {
        let file = parsed(native.text);
        let names = match file["properties"].as_object().filter(|_| !native.whole) {
            Some(fields) => fields.keys().map(|name| Some(name.as_str())).collect(),
            None => vec![None],
        };
        for name in names {
            let path = [native.place, name.as_slice()].concat();
            if set(&path) && refused(&path) {
                found.push(path.join("."));
            }
        }
    }
    found
}

fn resolved(node: &'static Value) -> &'static Value {
    node.get("$ref")
        .and_then(Value::as_str)
        .and_then(|target| engine_schema().pointer(target.strip_prefix('#')?))
        .unwrap_or(node)
}

/// A field of the engine: where it is in the schema, and what may be in it.
#[derive(Clone, Debug)]
struct Field {
    /// Its names, `*` for a name or a place in a list.
    path: Vec<String>,
    node: &'static Value,
    /// How many names come before the first list on the way.
    before_list: Option<usize>,
}

impl Field {
    fn root() -> Self {
        Field {
            path: Vec::new(),
            node: engine_schema(),
            before_list: None,
        }
    }

    fn child(&self, name: &str) -> Option<Self> {
        let known = self.node.get("properties").and_then(|all| all.get(name));
        let listed = self
            .node
            .get("items")
            .filter(|_| known.is_none() && name.parse::<usize>().is_ok());
        let (named, child) = if let Some(child) = known {
            (name, child)
        } else {
            let any = self.node.get("additionalProperties");
            ("*", listed.or(any.filter(|any| any.is_object()))?)
        };
        let mut path = self.path.clone();
        path.push(named.to_owned());
        Some(Field {
            path,
            node: resolved(child),
            before_list: self.before_list.or(listed.map(|_| self.path.len())),
        })
    }

    fn is(&self, pattern: &str) -> bool {
        let mut names = pattern.split('.');
        let same = self
            .path
            .iter()
            .all(|here| names.next().is_some_and(|name| name == "*" || name == here));
        same && names.next().is_none()
    }

    /// The fixed list of values, if there is one.
    fn values(&self) -> Option<Vec<&'static Value>> {
        let one = self.node.get("const").map(|value| vec![value]);
        let list = self.node.get("enum").and_then(Value::as_array);
        one.or_else(|| list.map(|values| values.iter().collect()))
    }

    fn shape(&self) -> Option<Shape> {
        let kept = KEPT.iter().find(|(pattern, _)| self.is(pattern));
        kept.map(|(_, shape)| *shape)
    }

    fn keeps(&self, text: &str) -> bool {
        // There is nothing in it to replace.
        if text.is_empty() {
            return self.shape() != Some(Place);
        }
        self.values().map_or_else(
            || self.shape().is_some_and(|shape| shape.fits(text)),
            |values| values.iter().any(|value| *value == text),
        )
    }
}

impl Shape {
    pub(crate) fn fits(self, text: &str) -> bool {
        // A hash looks like a key, and so can a list of prefixes.
        let known = match self {
            Place => is_fingerprint(text),
            Revision => matches!(text.len(), 40 | 64) && is_hex(text),
            Prefix => is_prefix(text),
            PrefixScheme => is_prefix_scheme(text),
            _ => false,
        };
        if known {
            return true;
        }
        let all = |extra: &str| {
            text.chars()
                .all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
        };
        let size = |most: usize| (1..=most).contains(&text.len());
        let word = text.starts_with(|c: char| c.is_ascii_alphanumeric());
        let formed = match self {
            Language => size(35) && all("-_"),
            TimeZone => size(64) && all("/_+-:"),
            Schedule => size(128) && all("*/,-#? "),
            Model => is_model(text),
            Label | PrefixScheme => size(32) && all("_-") && word,
            Revision => size(64) && all("._-") && word,
            Prefix => false,
            Place => size(64) && all("._-") && word && text != BACKUP_PLACEHOLDER,
            Id => size(128) && all("._:@#+!-") && text != BACKUP_PLACEHOLDER,
            SecretName => size(128) && all("._:/@-") && word && text != BACKUP_PLACEHOLDER,
            Program => {
                let plain = !text.chars().any(char::is_control);
                size(1024) && plain && text != BACKUP_PLACEHOLDER
            }
        };
        formed && !looks_like_pasted_key(&Value::String(text.to_owned()))
    }
}

fn is_fingerprint(text: &str) -> bool {
    let hash = text.strip_prefix("embedding:v1:sha256:");
    hash.is_some_and(|hash| hash.len() == 64 && is_hex(hash))
}

fn is_hex(text: &str) -> bool {
    text.bytes()
        .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// Also without the space at its end, as a fingerprint has it.
fn is_prefix(text: &str) -> bool {
    let mut known = PREFIXES.iter();
    known.any(|prefix| text == *prefix || text == prefix.trim_end())
}

/// `["query: ","passage: ","mean",512]`
fn is_prefix_scheme(text: &str) -> bool {
    let Ok(Value::Array(parts)) = serde_json::from_str(text) else {
        return false;
    };
    let [query, passage, pooling, limit] = &parts[..] else {
        return false;
    };
    let prefix = |part: &Value| {
        part.as_str()
            .is_some_and(|text| text.is_empty() || is_prefix(text))
    };
    let pooling = pooling
        .as_str()
        .is_some_and(|text| text.is_empty() || Label.fits(text));
    prefix(query) && prefix(passage) && pooling && (limit.is_null() || limit.is_u64())
}

/// The name of a model: `name`, `org/name` or `provider/org/name`, perhaps with a version. An address and a path are
/// none, because they can name a computer or a person.
fn is_model(text: &str) -> bool {
    let parts: Vec<_> = text.split('/').collect();
    let named = |part: &&str| {
        part.starts_with(|c: char| c.is_ascii_alphanumeric())
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "._:+@-".contains(c))
    };
    // `C:/…`, `host:8080/…` and `user:word@host`.
    let address = parts[0].split_once(':').is_some_and(|(_, after)| {
        let port = after.bytes().all(|byte| byte.is_ascii_digit());
        after.contains('@') || (port && parts.len() > 1)
    });
    text.len() <= 256 && parts.len() <= 3 && parts.iter().all(named) && !address
}

/// A text in the engine's settings of a configuration.
#[derive(Clone, Debug)]
pub struct EngineText {
    /// Its names and places, without `engine` in front.
    pub path: Vec<String>,
    /// The same as one name, with `engine.` in front: as the metadata of an archive names it.
    pub key: String,
    /// It stays as it is.
    pub kept: bool,
    /// It says where the engine puts cards, so an archive without it would be a trap.
    pub place: bool,
}

impl EngineText {
    fn json_pointer(&self) -> String {
        let names = self.path.iter();
        let names = names.map(|name| name.replace('~', "~0").replace('/', "~1"));
        names.map(|name| format!("/{name}")).collect()
    }

    /// The text at its place in `engine`.
    pub fn of<'a>(&self, engine: &'a Value) -> Option<&'a str> {
        engine.pointer(&self.json_pointer())?.as_str()
    }

    /// Put `text` at its place in `engine`, where there is one.
    pub fn put(&self, engine: &mut Value, text: &str) {
        if let Some(place) = engine.pointer_mut(&self.json_pointer()) {
            *place = Value::String(text.to_owned());
        }
    }
}

/// Every text in `engine`, the engine's part of a configuration.
pub fn engine_texts(engine: &Value) -> Vec<EngineText> {
    fn walk(value: &Value, field: Option<&Field>, path: &[String], out: &mut Vec<EngineText>) {
        let children: Vec<(String, &Value)> = match value {
            Value::Object(map) => map
                .iter()
                .map(|(name, value)| (name.clone(), value))
                .collect(),
            Value::Array(items) => {
                let items = items.iter().enumerate();
                items.map(|(at, value)| (at.to_string(), value)).collect()
            }
            Value::String(text) => {
                out.push(EngineText {
                    path: path.to_vec(),
                    key: format!("engine.{}", path.join(".")),
                    kept: field.is_some_and(|field| field.keeps(text)),
                    place: field.is_some_and(|field| field.shape() == Some(Place)),
                });
                return;
            }
            _ => return,
        };
        for (name, value) in children {
            let field = field.and_then(|field| field.child(&name));
            walk(value, field.as_ref(), &[path, &[name]].concat(), out);
        }
    }
    let mut texts = Vec::new();
    walk(engine, Some(&Field::root()), &[], &mut texts);
    texts
}

/// A setting that was replaced and is no secret: how to set it again.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EngineSetting {
    /// What `config set` takes.
    pub key: String,
    /// The fixed list of values; empty if any text may be there.
    pub values: Vec<String>,
    /// The setting is a list, and has to be given as a whole.
    pub list: bool,
    /// It says where the engine puts cards.
    pub place: bool,
}

/// The setting with this key, unless it is a secret or none of the engine's.
pub fn engine_setting(key: &str) -> Option<EngineSetting> {
    let names: Vec<_> = key.strip_prefix("engine.")?.split('.').collect();
    let mut field = Field::root();
    for name in &names {
        field = field.child(name)?;
    }
    if SECRET.iter().any(|pattern| field.is(pattern)) {
        return None;
    }
    let shown = |value: &Value| {
        let text = value.as_str().map(str::to_owned);
        text.unwrap_or_else(|| value.to_string())
    };
    let whole = field.before_list.unwrap_or(names.len());
    Some(EngineSetting {
        key: format!("engine.{}", names[..whole].join(".")),
        values: field
            .values()
            .unwrap_or_default()
            .into_iter()
            .map(shown)
            .collect(),
        list: field.before_list.is_some(),
        place: field.shape() == Some(Place),
    })
}

/// The first setting in `engine` that still has the placeholder of an archive.
pub fn placeholder_key(engine: &Value) -> Option<String> {
    let mut texts = engine_texts(engine).into_iter();
    texts
        .find(|text| text.of(engine) == Some(BACKUP_PLACEHOLDER))
        .map(|text| text.key)
}

/// Where `after` is not valid any more although `before` was there, and none of the `replaced` keys explains it.
pub fn broken_beside(before: &Value, after: &Value, replaced: &[String]) -> Option<String> {
    static ENGINE: OnceLock<jsonschema::Validator> = OnceLock::new();
    let engine = ENGINE.get_or_init(|| {
        jsonschema::options()
            .with_draft(jsonschema::Draft::Draft202012)
            .build(engine_schema())
            .expect("engine schema compiles")
    });
    let all = |config: &Value| {
        let mut all = faults(super::validator(), config, "");
        if let Some(settings) = config.get("engine") {
            all.extend(faults(engine, settings, "engine"));
        }
        all
    };
    let known = all(before);
    all(after).into_iter().find(|at| {
        let below = |key: &String| {
            let rest = key.strip_prefix(at.as_str());
            at.is_empty() || rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
        };
        !known.contains(at) && !replaced.iter().any(below)
    })
}

/// The names of what `validator` refuses in `value`.
fn faults(validator: &jsonschema::Validator, value: &Value, prefix: &str) -> Vec<String> {
    let name = |path: String| {
        let names = path.split('/').skip(1);
        let names = names.map(|name| name.replace("~1", "/").replace("~0", "~"));
        let front = Some(prefix.to_owned()).filter(|prefix| !prefix.is_empty());
        front.into_iter().chain(names).collect::<Vec<_>>().join(".")
    };
    validator
        .iter_errors(value)
        .map(|error| name(error.instance_path.to_string()))
        .collect()
}

const CONTEXT_WEIGHTING: &str = "engine.recall.contextWeighting";

/// What is wrong with the changes to `engine.recall.contextWeighting`. The harness schema hands it through and the
/// engine does not start with a value it does not know, without saying which. Only what the changes set is looked at:
/// one placeholder after another can be replaced.
pub fn context_weighting_faults(after: &Value, changes: &[(String, Value)]) -> Vec<String> {
    let below = format!("{CONTEXT_WEIGHTING}.");
    let mut set = Vec::new();
    for (key, _) in changes {
        if let Some(name) = key.strip_prefix(&below) {
            set.push(name.split('.').next().unwrap_or_default().to_owned());
        } else if below.starts_with(&format!("{key}.")) {
            match super::get(after, Some(CONTEXT_WEIGHTING)) {
                Some(Value::Object(map)) => set.extend(map.keys().cloned()),
                Some(_) => return vec![format!("{CONTEXT_WEIGHTING} must be an object")],
                None => {}
            }
        }
    }
    set.sort_unstable();
    set.dedup();
    let known = &engine_schema()["properties"]["recall"]["properties"]["contextWeighting"];
    let known = known["properties"].as_object().into_iter().flatten();
    let known: Vec<_> = known.map(|(name, _)| name.as_str()).collect();
    let mut faults = Vec::new();
    for name in set {
        let key = format!("{below}{name}");
        let Some(setting) = engine_setting(&key) else {
            let known = known.join(", ");
            faults.push(format!(
                "{key} is no setting of the engine; there are {known}"
            ));
            continue;
        };
        let value = &after["engine"]["recall"]["contextWeighting"][&name];
        let text = value.as_str().unwrap_or_default();
        if !setting.values.iter().any(|allowed| allowed == text) {
            let allowed = setting.values.join(", ");
            faults.push(format!("{key} must be one of {allowed}, not {value}"));
        } else if text == "imported" && after["engine"]["implementation"] != "rust" {
            faults.push(format!(
                "{key}: only the Rust engine has \"imported\", and the Node engine does not start with it. Choose the Rust engine first: plur1bus config set engine.implementation rust --yes"
            ));
        }
    }
    faults
}
