//! Manifest-compatible materialization of effective engine configuration.

use super::Embedded;
use super::{normalize, resolved_schema, schema, validate::REVIEWS, ConfigError};
use serde_json::{Map, Value};

/// Validate raw input, normalize review aliases and materialize the Node manifest defaults.
pub fn effective_config(raw: &Value) -> Result<Value, Vec<ConfigError>> {
    let normalized = normalize(raw)?;
    Ok(materialize(schema(), Some(&normalized)).embedded("root object is supplied"))
}

/// The same materialization for a configuration the host already answers, which a running
/// engine reads without refusing it. A raw input that does not validate keeps its own values
/// and still gets every default beside them: no unnamed switch turns on because another is wrong.
///
/// The answer is a valid input again, since most readers materialize what they get once more. So a review stays only in
/// `obsidianBridge`: that place has its defaults, the old one at the top has none, and the two would contradict each other.
pub(crate) fn with_manifest_defaults(raw: &Value) -> Value {
    let normalized = normalize(raw).ok();
    let supplied = normalized.as_ref().unwrap_or(raw);
    let mut effective = materialize(schema(), Some(supplied)).embedded("root object is supplied");
    if let (Some(_), Some(properties)) = (&normalized, effective.as_object_mut()) {
        for review in REVIEWS {
            properties.remove(review);
        }
    }
    // The retired field has a manifest default and no place in the engine's type (`validate`).
    if let Some(properties) = effective.as_object_mut() {
        properties.remove("forgetThreshold");
    }
    effective
}

/// Return a private manifest-default configuration; changing it cannot alter later results.
pub fn manifest_defaults() -> Value {
    effective_config(&Value::Object(Map::new())).embedded("manifest defaults are valid")
}

fn materialize(node: &Value, supplied: Option<&Value>) -> Option<Value> {
    let node = resolved_schema(node);
    let value = supplied.or_else(|| node.get("default"));
    let supports_object = node.get("type").is_some_and(|kind| {
        kind == "object"
            || kind
                .as_array()
                .is_some_and(|types| types.iter().any(|kind| kind == "object"))
    });
    let properties = node.get("properties").and_then(Value::as_object);
    if value.is_none() && supports_object {
        if let Some(properties) = properties {
            let mut output = Map::new();
            for (key, child) in properties {
                if let Some(value) = materialize(child, None) {
                    output.insert(key.clone(), value);
                }
            }
            return (!output.is_empty()).then_some(Value::Object(output));
        }
    }
    let value = value?;
    if let (Some(object), Some(properties)) = (value.as_object(), properties) {
        let mut output = object.clone();
        for (key, child) in properties {
            if let Some(value) = materialize(child, output.get(key)) {
                output.insert(key.clone(), value);
            }
        }
        return Some(Value::Object(output));
    }
    if let (Some(array), Some(items)) = (value.as_array(), node.get("items")) {
        return Some(Value::Array(
            array
                .iter()
                .map(|value| materialize(items, Some(value)).embedded("supplied array value"))
                .collect(),
        ));
    }
    Some(value.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// One of these fits every text that has a form of its own.
    const TEXTS: [&str; 8] = [
        "text",
        "Europe/Berlin",
        "provider/name",
        "ALPHA",
        "0 3 * * *",
        "https://host.example.test/v1",
        "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        "embedding:v1:sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    ];

    /// Values of this node which name one setting each, and what they cannot do without.
    fn values(node: &Value, path: &str, out: &mut Vec<(String, Value)>) {
        let node = &resolved_schema(node);
        let mut own = |values: Vec<Value>| {
            out.extend(values.into_iter().map(|value| (path.to_owned(), value)));
        };
        if let Some(fixed) = node.get("enum").and_then(Value::as_array) {
            return own(fixed.clone());
        }
        if let Some(fixed) = node.get("const") {
            return own(vec![fixed.clone()]);
        }
        let kind = |kind: &str| node["type"].to_string().contains(&format!("\"{kind}\""));
        if kind("null") {
            own(vec![Value::Null]);
        }
        if kind("boolean") {
            own(vec![json!(true), json!(false)]);
        }
        if kind("string") {
            let form = node.get("pattern").and_then(Value::as_str);
            let form = form.map(|form| regex::Regex::new(form).embedded("config pattern"));
            let fits = |text: &&&str| form.as_ref().is_none_or(|form| form.is_match(text));
            own(TEXTS.iter().filter(fits).map(|text| json!(text)).collect());
        }
        if kind("number") || kind("integer") {
            let limits = ["default", "minimum", "maximum"];
            let limits = limits.iter().filter_map(|key| node.get(*key).cloned());
            own(limits.chain([json!(1), json!(0.5), json!(100)]).collect());
        }
        if let Some(items) = node.get("items").filter(|_| kind("array")) {
            let mut inner = Vec::new();
            values(items, &format!("{path}.0"), &mut inner);
            out.extend(
                inner
                    .into_iter()
                    .map(|(path, value)| (path, json!([value]))),
            );
        }
        let mut inner = Vec::new();
        for (name, field) in node["properties"].as_object().into_iter().flatten() {
            let mut fields = Vec::new();
            values(field, &format!("{path}.{name}"), &mut fields);
            inner.extend(
                fields
                    .into_iter()
                    .map(|(path, value)| (path, name.clone(), value)),
            );
        }
        if node["additionalProperties"].is_object() {
            let mut fields = Vec::new();
            values(
                &node["additionalProperties"],
                &format!("{path}.any"),
                &mut fields,
            );
            inner.extend(
                fields
                    .into_iter()
                    .map(|(path, value)| (path, "any".into(), value)),
            );
        }
        let required: Vec<_> = node["required"].as_array().into_iter().flatten().collect();
        for (path, name, value) in &inner {
            // What else has to be there, in every form it can have.
            let others: Vec<_> = required.iter().filter(|key| **key != name).collect();
            let choices = |key: &Value| -> Vec<&Value> {
                let of = inner.iter().filter(|(_, name, _)| key == name);
                of.map(|(_, _, value)| value).collect()
            };
            let most = others
                .iter()
                .map(|key| choices(key).len())
                .max()
                .unwrap_or(1);
            for at in 0..most {
                let mut object = Map::from_iter([(name.clone(), value.clone())]);
                for key in &others {
                    let choices = choices(key);
                    let choice = choices[at.min(choices.len() - 1)].clone();
                    let name = key.as_str().embedded("name of a required field");
                    object.insert(name.to_owned(), choice);
                }
                out.push((path.clone(), Value::Object(object)));
            }
        }
    }

    /// What the engine hands to its readers is materialized once more by most of them. A setting that made it an invalid
    /// input would stop captures, jobs and recall while the engine looks healthy.
    #[test]
    fn whatever_one_setting_says_the_answer_with_defaults_is_valid_input_again() {
        let mut all = Vec::new();
        values(schema(), "", &mut all);
        let mut checked = std::collections::BTreeMap::new();
        for (path, raw) in &all {
            let done = checked.entry(path).or_insert(false);
            // One valid value is enough: which one it is makes no difference here.
            if *done || normalize(raw).is_err() {
                continue;
            }
            *done = true;
            let again = effective_config(&with_manifest_defaults(raw));
            assert!(again.is_ok(), "{path}: {again:?}");
        }
        assert!(checked.len() > 350, "{}", checked.len());
        let never: Vec<_> = checked.iter().filter(|(_, done)| !**done).collect();
        assert!(never.is_empty(), "no valid value for {never:?}");
    }

    #[test]
    fn a_review_named_in_part_keeps_its_values_and_gets_the_other_defaults() {
        let defaults = manifest_defaults();
        for review in REVIEWS {
            let part = json!({"cron":"0 3 * * *","enabled":true});
            let mut wanted = defaults["obsidianBridge"][review].clone();
            wanted["cron"] = part["cron"].clone();
            wanted["enabled"] = json!(true);
            for raw in [
                json!({review: part}),
                json!({"obsidianBridge":{review: part}}),
                json!({review: part, "obsidianBridge":{review: part}}),
            ] {
                let answer = with_manifest_defaults(&raw);
                assert_eq!(answer["obsidianBridge"][review], wanted, "{raw}");
                assert!(answer.get(review).is_none(), "{raw}");
                assert_eq!(with_manifest_defaults(&answer), answer, "{raw}");
            }
        }
        // Two places that contradict each other stay refused.
        let two = json!({"morningReview":{"cron":"0 3 * * *"},"obsidianBridge":{"morningReview":{"cron":"0 4 * * *"}}});
        assert!(normalize(&two).is_err());
        assert!(effective_config(&with_manifest_defaults(&two)).is_err());
    }
}
