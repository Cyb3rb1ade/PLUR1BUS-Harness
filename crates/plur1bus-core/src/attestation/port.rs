//! An authenticated callback for one policy-checked decision. Only the legacy service
//! computes these facts, after resolving the original transport and its live operation.
use super::{process::ProcessHost, AttestAudit, AttestInput, AttestProbe, AttestationService};
use crate::native::Native;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Operation {
    action_hash: String,
    person: String,
    request_id: String,
    agent_id: String,
    scope: String,
    text: String,
    probe: bool,
}

struct Audit<'a>(&'a Native);
impl AttestAudit for Audit<'_> {
    fn record(&mut self, action: &str, fields: &Value) -> Result<(), String> {
        let action = match action {
            "attestation.requested" => "attestation.requested",
            "attestation.result" => "attestation.result",
            _ => return Err("unknown attestation event".into()),
        };
        self.0.audit_required(action, fields, || ())
    }
}

#[derive(Default)]
pub(crate) struct Port(Mutex<VecDeque<String>>);

impl Port {
    pub(crate) fn call(&self, native: &Native, method: &str, params: Value) -> Option<Value> {
        let op: Operation = serde_json::from_value(params).ok()?;
        if op.person != "local-owner"
            || op.action_hash.len() != 64
            || !op
                .action_hash
                .bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
            || !matches!(op.scope.as_str(), "once" | "session" | "task" | "always")
            || (method == "grant.create" && (op.probe || op.scope != "always"))
            || [&op.request_id, &op.agent_id, &op.text]
                .iter()
                .any(|s| s.is_empty() || s.len() > 1024 || s.chars().any(char::is_control))
        {
            return None;
        }
        let input = AttestInput {
            action_hash: op.action_hash,
            text: op.text,
            person: Some(op.person),
            request_id: Some(op.request_id),
            agent_id: Some(op.agent_id),
            scope: Some(op.scope),
            ttl_ms: None,
        };
        let host = ProcessHost;
        let spec = host.installed();
        let clock = || {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as f64
        };
        let mut nonce = || uuid::Uuid::new_v4().to_string();
        let mut audit = Audit(native);
        if op.probe {
            let unavailable = json!({"available": false, "reason": "unavailable"});
            if spec.is_none() {
                return Some(unavailable);
            }
            let facts = json!({"actionHash":input.action_hash, "requestId":input.request_id, "person":input.person, "scope":input.scope, "agentId":input.agent_id});
            return Some(
                native
                    .audit_required("attestation.requested", &facts, || {
                        match AttestationService::new(spec, &host, None, &clock, &mut nonce, None)
                            .probe()
                        {
                            AttestProbe::Available(method) => {
                                json!({"available":true, "method":method})
                            }
                            AttestProbe::Unavailable => unavailable.clone(),
                        }
                    })
                    .unwrap_or(unavailable),
            );
        }
        // Never queue a second dialog. The history is per native core, bounded by the service.
        let Ok(mut history) = self.0.try_lock() else {
            return Some(json!({"ok":false, "reason":"failed"}));
        };
        let mut service =
            AttestationService::new(spec, &host, Some(&mut audit), &clock, &mut nonce, None);
        service.swap_history(&mut history);
        let result = service.attest(&input);
        service.swap_history(&mut history);
        Some(result.json())
    }
}
