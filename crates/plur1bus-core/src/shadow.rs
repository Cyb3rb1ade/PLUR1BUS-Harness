//! Effect-free comparison of facts captured by the legacy core.
use crate::egress::{
    guard::{ResolvedAddress, Resolver},
    service::{ConfigSource, Egress, Purpose},
    HostIdna, Idna, Url,
};
use crate::policy::{
    decide::{decide, Clock, GrantSource},
    paths::{fold_for_deny, IcuNfc},
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) const METHOD: &str = "bridge.shadow.compare";

pub(crate) fn enabled() -> bool {
    std::env::var("PLUR1BUS_INTERNAL_DECISION_SHADOW").as_deref() == Ok("1")
}

struct SnapshotConfig(Value);

impl ConfigSource for SnapshotConfig {
    fn egress_config(&self) -> Value {
        self.0.clone()
    }
}

#[derive(Deserialize)]
struct Answer {
    address: String,
    family: u8,
}

#[derive(Deserialize)]
struct Resolution {
    host: String,
    answers: Option<Vec<Answer>>,
}

#[derive(Default)]
struct SnapshotResolver {
    captured: Option<Resolution>,
    missed: AtomicBool,
}

impl Resolver for SnapshotResolver {
    fn resolve(&self, host: &str) -> Result<Vec<ResolvedAddress>, Option<String>> {
        let Some(captured) = self.captured.as_ref().filter(|r| r.host == host) else {
            self.missed.store(true, Ordering::Relaxed);
            return Err(None);
        };
        let Some(answers) = &captured.answers else {
            return Err(None);
        };
        Ok(answers
            .iter()
            .map(|r| ResolvedAddress {
                address: r.address.clone(),
                family: r.family,
            })
            .collect())
    }
}

#[derive(Deserialize)]
struct Target {
    scheme: String,
    hostname: String,
    port: Option<u16>,
    credentials: bool,
}

impl From<Target> for Url {
    fn from(target: Target) -> Self {
        Self {
            scheme: target.scheme,
            hostname: target.hostname,
            port: target.port,
            username: if target.credentials {
                "present".into()
            } else {
                String::new()
            },
            password: String::new(),
        }
    }
}

#[derive(Deserialize)]
struct EgressFacts {
    config: Value,
    url: Option<Target>,
    resolution: Option<Resolution>,
    a2a: bool,
}

fn egress(facts: EgressFacts) -> Option<Value> {
    let source = SnapshotConfig(facts.config);
    let resolver = SnapshotResolver {
        captured: facts.resolution,
        ..Default::default()
    };
    let parsed = facts.url.map(Url::from).filter(|url| {
        // Node already parsed the target. Recheck IDNA-shaped labels on special URLs without carrying raw userinfo,
        // paths, or the query across the bridge (K2-D4).
        !matches!(
            url.scheme.as_str(),
            "http" | "https" | "ws" | "wss" | "ftp" | "file"
        ) || !url
            .hostname
            .split('.')
            .any(|label| label.starts_with("xn--"))
            || HostIdna
                .domain_to_ascii(&url.hostname)
                .is_some_and(|ascii| !ascii.is_empty())
    });
    let purpose = if facts.a2a {
        Purpose::A2a
    } else {
        Purpose::Ordinary
    };
    let mut result = Egress::new(&source, &resolver, &HostIdna, 0)
        .decide_parsed(parsed.as_ref(), purpose)
        .json();
    if resolver.missed.load(Ordering::Relaxed) {
        return None;
    }
    result.as_object_mut()?.remove("message");
    Some(result)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PolicyFacts {
    call: Value,
    context: Value,
    grants: Vec<Value>,
    now: Option<f64>,
    max_days: Option<f64>,
}

impl Clock for PolicyFacts {
    fn now(&self) -> f64 {
        // If only the native path would ask for a clock sample we cannot compare it with a fabricated instant.
        self.now.unwrap_or(f64::NAN)
    }
}

impl GrantSource for PolicyFacts {
    fn max_grant_days(&self) -> Option<f64> {
        self.max_days
    }

    fn list(&self, person: &str, agent: &str, capability: &str) -> Vec<Value> {
        // The list is the authoritative primary port's answer to this exact query, including any malformed rows.
        if self.context["principal"]["person"] == person
            && self.context["subject"]["agentId"] == agent
            && self.call["capability"] == capability
        {
            self.grants.clone()
        } else {
            Vec::new()
        }
    }

    fn get(&self, _id: &str) -> Option<Value> {
        None
    }
}

fn policy(facts: &PolicyFacts) -> Option<Value> {
    if facts.context.get("handoff").is_some() || facts.grants.len() > 64 {
        return None;
    }
    let mut decision = decide(&facts.call, &facts.context, facts, facts).json();
    let normal: Vec<_> = facts.call["targets"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|value| fold_for_deny(value.as_str()?, &IcuNfc))
        .collect::<Option<_>>()?;
    decision["normal"] = json!(normal);
    Some(decision)
}

pub(crate) fn compare(mut sample: Value) -> Option<Value> {
    let facts = sample.get_mut("facts")?.take();
    let decision = match sample.get("kind")?.as_str()? {
        "egress" => egress(serde_json::from_value(facts).ok()?),
        "policy" => policy(&serde_json::from_value(facts).ok()?),
        _ => None,
    }?;
    Some(json!({ "revision": sample.get("revision")?.as_str()?, "decision": decision }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captured_resolver_facts_refuse_a_mixed_answer_and_never_fill_a_missing_lookup() {
        let mut sample = json!({
            "kind": "egress", "revision": "0123456789abcdef",
            "facts": {
                "config": { "allowHosts": ["*.example.test"], "allowPorts": [443], "allowLoopback": false },
                "url": { "scheme": "https", "hostname": "test.example.test.", "port": null, "credentials": false },
                "a2a": false, "resolution": { "host": "test.example.test", "answers": [
                    { "address": "8.8.8.8", "family": 4 }, { "address": "127.0.0.1", "family": 4 }
                ]}
            }
        });
        assert_eq!(
            compare(sample.clone()).unwrap(),
            json!({"revision": "0123456789abcdef", "decision": {"allowed": false, "reason": "private-address"}})
        );
        sample["facts"]["resolution"] = Value::Null;
        assert!(compare(sample).is_none());
    }

    #[test]
    fn documented_egress_refusals_at_the_shadow_boundary() {
        let models: Value =
            serde_json::from_str(include_str!("../../../fixtures/parity/egress/model.json"))
                .unwrap();
        let k2_d1 = models["policies"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["error"] == "TypeError")
            .unwrap();
        assert_eq!(
            crate::egress::model_downloads::model_download_policy(&k2_d1["config"]),
            Err("TypeError")
        );
        assert!(crate::egress::parse_url(r"custom://host:443\x").is_none());

        let facts = json!({
            "config": { "allowHosts": ["*"], "allowPorts": [443], "allowLoopback": false },
            "url": { "scheme": "https", "hostname": "xn--a.example", "port": null, "credentials": false },
            "a2a": false
        });
        let result =
            compare(json!({"kind": "egress", "revision": "0123456789abcdef", "facts": facts}))
                .unwrap();
        assert_eq!(
            result["decision"],
            json!({ "allowed": false, "reason": "invalid-url" })
        );
    }

    #[test]
    fn documented_malformed_policy_clock_facts_keep_the_native_refusal() {
        let f: Value =
            serde_json::from_str(include_str!("../../../fixtures/parity/policy/values.json"))
                .unwrap();
        let group = &f["decide"][0];
        let timestamp_values = f["values"].as_array().unwrap();
        let rows = group["rows"].as_array().unwrap();
        for (timestamp, outcome) in timestamp_values
            .iter()
            .zip(rows)
            .filter(|(timestamp, outcome)| **timestamp == "5" || outcome["divergence"] == "K2-D8")
        {
            let mut grant = group["grant"].clone();
            grant["lastJobTurnAt"] = timestamp.clone();
            let input = json!({
                "kind": "policy", "revision": "0123456789abcdef",
                "facts": { "call": group["call"], "context": group["ctx"], "grants": [grant], "now": group["now"] }
            });
            let expected =
                &group["answers"][outcome["answer"].as_u64().unwrap() as usize]["decision"];
            let mut actual = compare(input).unwrap()["decision"].clone();
            assert_eq!(
                actual.as_object_mut().unwrap().remove("normal"),
                Some(json!([]))
            );
            assert_eq!(&actual, expected);
            if outcome["divergence"] == "K2-D8" {
                assert_eq!(outcome["threw"], "TypeError");
                assert_eq!(actual["kind"], "ask");
            }
        }
    }
}
