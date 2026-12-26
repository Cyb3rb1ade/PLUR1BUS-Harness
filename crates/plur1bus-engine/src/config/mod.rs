//! Engine configuration validation and explicit setup profiles at the pinned Node contract.

mod defaults;
mod native_neo;
/// Pure setup profile construction, compatibility normalization and status presentation.
pub mod profiles;
mod tier;
mod validate;

pub use crate::contract::EngineConfig;
pub(crate) use defaults::with_manifest_defaults;
pub use defaults::{effective_config, manifest_defaults};
pub use tier::{tier_of, Tier};
pub use validate::{normalize, validate};

use serde_json::{json, Value};
use std::sync::{Mutex, OnceLock, PoisonError};

// These assertions only concern embedded metadata or shapes already checked above.
// Their provenance is kept at each call; no raw configuration access uses this helper.
trait Embedded<T> {
    fn embedded(self, provenance: &str) -> T;
}

impl<T> Embedded<T> for Option<T> {
    #[allow(
        clippy::expect_used,
        reason = "checked-in metadata and established object-shape invariants"
    )]
    fn embedded(self, provenance: &str) -> T {
        self.expect(provenance)
    }
}

impl<T, E: std::fmt::Debug> Embedded<T> for Result<T, E> {
    #[allow(
        clippy::expect_used,
        reason = "checked-in metadata and established object-shape invariants"
    )]
    fn embedded(self, provenance: &str) -> T {
        self.expect(provenance)
    }
}

/// What was made of a configuration, until a host hands out another one. The whole configuration is
/// compared each time, so nobody has to say that it changed. An error is never kept: a configuration that
/// was refused is looked at again, and refused again.
pub(crate) struct Kept<T>(Mutex<Option<(Value, T)>>);

impl<T: Clone> Kept<T> {
    pub(crate) const fn new() -> Self {
        Self(Mutex::new(None))
    }

    pub(crate) fn of<E>(
        &self,
        config: Value,
        make: impl FnOnce(&Value) -> Result<T, E>,
    ) -> Result<T, E> {
        let kept = || self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((known, made)) = &*kept() {
            if *known == config {
                return Ok(made.clone());
            }
        }
        let made = make(&config)?;
        *kept() = Some((config, made.clone()));
        Ok(made)
    }
}

/// The copied host-neutral source schema, before the documented runtime compatibility overlay.
pub const SCHEMA_JSON: &str = include_str!("../../schema/engine-config.schema.json");
/// Controller-authorized native settings, separate from the copied Node contract.
pub const NATIVE_NEO_SCHEMA_JSON: &str = include_str!("../../schema/native-neo-n1.schema.json");

/// One rejected configuration value, with its path relative to the engine configuration.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ConfigError {
    /// Dotted property path, with array positions represented as `[index]`.
    pub path: String,
    /// Human-readable cause, including guidance for fields backed by the secret store.
    pub message: String,
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.path, self.message)
    }
}

impl std::error::Error for ConfigError {}

fn error(path: &str, detail: impl Into<String>) -> ConfigError {
    ConfigError {
        path: path.to_owned(),
        message: detail.into(),
    }
}

fn child_path(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_owned()
    } else {
        format!("{path}.{key}")
    }
}

fn schema() -> &'static Value {
    static SCHEMA: OnceLock<Value> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        let mut schema: Value = serde_json::from_str(SCHEMA_JSON).embedded("embedded engine schema");
        // These runtime-only fields and the changed default are pinned in schema/DRIFT.json.
        schema["properties"]["runtime"]["properties"]["traceRegistrations"] = json!({"type":"boolean", "default":false});
        schema["properties"]["runtime"]["properties"]["deferPostTurnLlm"]["default"] = json!(true);
        schema["properties"]["groupReasoningFilter"] = json!({
            "type":"object", "additionalProperties":false,
            "properties": {"enabled":{"type":"boolean","default":true},"prefixes":{"type":"array","items":{"type":"string","minLength":1}}}
        });
        native_neo::install_validation_fields(&mut schema);
        schema["properties"]["recall"]["properties"]["hybridEnabled"] = serde_json::from_str(include_str!("../../schema/native-recall-hybrid.schema.json")).embedded("native hybrid setting");
        schema["properties"]["recall"]["properties"]["contextWeighting"] = serde_json::from_str(include_str!("../../schema/native-recall-context.schema.json")).embedded("native origin check setting");
        let recall: Value = serde_json::from_str(include_str!(
            "../../schema/native-recall-score.schema.json"
        )).embedded("native recall score schema");
        for (name, field) in recall["properties"].as_object().embedded("native recall properties") {
            schema["properties"]["recall"]["properties"][name] = field.clone();
        }
        schema
    })
}

fn resolved_schema(node: &Value) -> Value {
    if let Some(reference) = node.get("$ref").and_then(Value::as_str) {
        let mut resolved = schema()
            .pointer(
                reference
                    .strip_prefix('#')
                    .embedded("local schema reference"),
            )
            .embedded("embedded schema reference resolves")
            .clone();
        for (key, value) in node.as_object().embedded("schema object") {
            if key != "$ref" {
                resolved[key] = value.clone();
            }
        }
        resolved
    } else {
        node.clone()
    }
}

fn get_path<'a>(value: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter()
        .try_fold(value, |node, part| node.as_object()?.get(*part))
}

fn set_path(value: &mut Value, path: &[&str], next: Value) {
    let Some((last, parents)) = path.split_last() else {
        *value = next;
        return;
    };
    let mut current = value;
    for part in parents {
        if !current.is_object() {
            *current = json!({});
        }
        let child = current
            .as_object_mut()
            .embedded("object")
            .entry(*part)
            .or_insert_with(|| json!({}));
        if !child.is_object() {
            *child = json!({});
        }
        current = child;
    }
    if !current.is_object() {
        *current = json!({});
    }
    current[*last] = next;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// Where a text can be, and the fixed list of values if there is one.
    fn texts(root: &Value, node: &Value, path: &str, out: &mut BTreeMap<String, Value>) {
        let target = node.get("$ref").and_then(Value::as_str);
        let node = target.map_or(node, |target| {
            root.pointer(&target[1..]).embedded("reference")
        });
        let listed = |key: &str| {
            node.get(key)
                .filter(|value| value.to_string().contains('"'))
        };
        let fixed = listed("enum").or_else(|| listed("const"));
        if fixed.is_some() || node["type"].to_string().contains("\"string\"") {
            out.insert(path.to_owned(), fixed.cloned().unwrap_or_default());
        }
        if let Some(fields) = node.get("properties").and_then(Value::as_object) {
            for (name, node) in fields {
                texts(root, node, &format!("{path}.{name}"), out);
            }
        }
        for key in ["items", "additionalProperties"] {
            if let Some(node) = node.get(key).filter(|node| node.is_object()) {
                texts(root, node, &format!("{path}.*"), out);
            }
        }
    }

    /// What says in which vector space the cards are comes back from a backup, for every model the engine knows, in the
    /// words the engine writes into the configuration when it changes the model.
    #[test]
    fn a_backup_keeps_the_vector_space_of_every_known_model() {
        let kept = |embedding: Value| {
            let texts = plur1bus_config::engine_texts(&json!({ "embedding": embedding }));
            let lost = texts.into_iter().filter(|text| !text.kept);
            let lost: Vec<_> = lost.map(|text| text.key).collect();
            assert!(lost.is_empty(), "{lost:?} {embedding}");
        };
        let models = crate::embedding::artifacts::catalogue().iter();
        let models: Vec<_> = models.filter(|model| model.role == "embedding").collect();
        assert!(models.len() > 3, "{}", models.len());
        for model in models {
            let query = model.query_prefix.as_deref().unwrap_or("query: ");
            let passage = model.passage_prefix.as_deref().unwrap_or("passage: ");
            let dtype = model.dtype.as_deref().unwrap_or("q8");
            let local = json!({"revision":model.revision,"dtype":dtype,"queryPrefix":query,"passagePrefix":passage});
            kept(json!({ "local": local }));
            let scheme = json!([query, passage, "mean", 512]).to_string();
            kept(
                json!({"revision":model.revision,"dtype":"float32","normalization":"l2","prefixScheme":scheme}),
            );
        }
    }

    /// Each part alone makes another space. So a backup that lost one never looks like the space the cards are in.
    #[test]
    fn every_part_of_the_vector_space_counts() {
        use crate::embedding::{
            fingerprint::fingerprint_id, normalize::normalize_embedding_config,
        };
        let whole = json!({"provider":"openai-compatible","model":"org/name","dimensions":8,"revision":"v2",
            "baseUrl":"https://host.example.test/v1","dtype":"float32","normalization":"l2","prefixScheme":"none",
            "instruction":"search"});
        let space = |config: &Value| {
            fingerprint_id(&normalize_embedding_config(config).embedded("valid settings"))
        };
        for part in [
            "revision",
            "dtype",
            "normalization",
            "prefixScheme",
            "instruction",
        ] {
            let mut other = whole.clone();
            other[part] = json!(plur1bus_config::BACKUP_PLACEHOLDER);
            assert_ne!(space(&other), space(&whole), "{part}");
            let fields = other.as_object_mut().embedded("an object");
            fields.remove(part);
            assert_ne!(space(&other), space(&whole), "{part}");
        }
    }

    /// The configuration crate reads the same files to tell which texts a backup keeps, and may not know less.
    #[test]
    fn a_backup_knows_every_text_of_the_engine() {
        let all = |schema: &Value| {
            let mut all = BTreeMap::new();
            texts(schema, schema, "", &mut all);
            all
        };
        let own = all(schema());
        assert!(own.len() > 150, "{}", own.len());
        assert_eq!(all(plur1bus_config::engine_settings::engine_schema()), own);
    }
}
