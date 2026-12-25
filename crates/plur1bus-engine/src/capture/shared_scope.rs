//! Capture's read-only workspace-policy boundary; policy mutations remain with memory operations.

use crate::context::RequestContext;
use crate::contract::{EngineError, StoreError};
use crate::neo::sources::Forgotten;
use crate::ops::workspace_policy::PolicyStore;
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;

/// Why automatic capture is (not) allowed right now (RE-D156).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PolicyDecision {
    /// Capture may write for this workspace.
    Allowed,
    /// The workspace owner switched capture off: retained input is discarded, not resumed.
    Revoked,
    /// A temporary maintenance state (re-embedding switch): retained input waits.
    Maintenance,
}

/// The automatic capture policy, consulted before any capture-owned write.
pub trait CapturePolicy: Send + Sync {
    /// Return the current workspace decision; an error is a fail-closed refusal.
    fn allowed(&self, context: &RequestContext) -> Result<bool, EngineError>;

    /// Separate a revocation from maintenance. Policies without a maintenance state treat
    /// every refusal as a revocation.
    fn decision(&self, context: &RequestContext) -> Result<PolicyDecision, EngineError> {
        Ok(if self.allowed(context)? {
            PolicyDecision::Allowed
        } else {
            PolicyDecision::Revoked
        })
    }

    /// The deletions on record, for whoever uses stored messages. An unreadable record is an
    /// error. Policies without a record of deletions know of none.
    fn forgotten(&self, _context: &RequestContext) -> Result<Forgotten, EngineError> {
        Ok(Forgotten::none())
    }
}

/// Read the same `control/workspace-policy.json` state as the pinned Node guard.
pub struct WorkspaceCapturePolicy {
    base_db: PathBuf,
    maintenance: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
}

impl WorkspaceCapturePolicy {
    /// Configure read-only policy lookup without creating a state file.
    #[must_use]
    pub fn new(base_db: PathBuf) -> Self {
        Self {
            base_db,
            maintenance: None,
        }
    }

    /// Include the operation-owned re-embedding switching gate, evaluated on every call.
    #[must_use]
    pub fn with_maintenance(mut self, active: Arc<dyn Fn() -> bool + Send + Sync>) -> Self {
        self.maintenance = Some(active);
        self
    }
}

impl CapturePolicy for WorkspaceCapturePolicy {
    fn decision(&self, context: &RequestContext) -> Result<PolicyDecision, EngineError> {
        if self.maintenance.as_ref().is_some_and(|active| active()) {
            return Ok(PolicyDecision::Maintenance);
        }
        let policy = PolicyStore::new(&self.base_db).map_err(|_| StoreError::Unavailable)?;
        let decision = policy.automatic(
            &json!({
                "agentId": context.agent_id.as_str(), "workspaceIdentity": context.workspace_key
            }),
            false,
        );
        match decision["reason"].as_str() {
            _ if decision["allowed"] == true => Ok(PolicyDecision::Allowed),
            Some("workspace_disabled") => Ok(PolicyDecision::Revoked),
            Some("migration_switching") => Ok(PolicyDecision::Maintenance),
            // The caller has no workspace identity or sent an invalid one: deterministic.
            Some("workspace_identity_required" | "invalid") => Err(StoreError::InvalidInput.into()),
            // An unreadable or unwritable policy state is an operator repair: retried (and
            // counted, RE-D159), never read as a user's revocation.
            _ => Err(StoreError::Unavailable.into()),
        }
    }

    fn forgotten(&self, context: &RequestContext) -> Result<Forgotten, EngineError> {
        Ok(Forgotten::read(&self.base_db, context.agent_id.as_str())?)
    }

    /// The same decision as [`CapturePolicy::decision`]: only `Allowed` allows.
    fn allowed(&self, context: &RequestContext) -> Result<bool, EngineError> {
        Ok(self.decision(context)? == PolicyDecision::Allowed)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test assertions")]
mod tests {
    use super::*;
    use crate::contract::{testing::FakeHost, AgentContext, Principal};

    fn context(root: &std::path::Path, agent: &str) -> RequestContext {
        let host = FakeHost::new(
            root.join("state"),
            serde_json::from_value(json!({})).unwrap(),
        );
        host.set_workspace(&agent.parse().unwrap(), root.to_path_buf());
        let principal: Principal = serde_json::from_value(json!({
            "agentId": agent, "workspace": format!("workspace-dir:v1:{}", root.display()),
            "user": crate::context::harness_user_principal("owner"), "channel": "telegram",
            "accountId": "fixture", "chat": {"id": "fixture", "kind": "direct"}, "trust": "proved"
        }))
        .unwrap();
        let agent: AgentContext =
            serde_json::from_value(json!({"origin": "user", "background": false})).unwrap();
        RequestContext::build(&principal, &agent, &host).unwrap()
    }

    /// The rule of the write guard: committed, this agent, private cards, the whole text up to
    /// its normalisation. A part of a longer text is not on record.
    #[test]
    fn a_text_is_forgotten_by_the_rule_that_refuses_to_store_it_again() {
        use crate::{
            neo::merged::RecordKind,
            store::tombstone::{content_fingerprint, TombstoneRegistry},
        };
        let root = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let policy = WorkspaceCapturePolicy::new(root.path().join("db"));
        let (agent, other) = (context(root.path(), "agent"), context(root.path(), "other"));
        let text = "The harbor project ships on Friday.";
        let asked = |context: &RequestContext, text: &str| {
            let row =
                crate::text::json::parse_json(&json!({"statement":text}).to_string()).unwrap();
            let forgotten = policy.forgotten(context).unwrap();
            forgotten.refuses(context.agent_id.as_str(), RecordKind::Candidates, &row)
        };
        assert!(!asked(&agent, text));
        let record = |scope: &str, status: &str| {
            let registry = TombstoneRegistry::new(&root.path().join("db"), "agent").unwrap();
            let row = json!({"schemaVersion":1,"tombstoneId":uuid::Uuid::new_v4(),
                "memoryId":uuid::Uuid::new_v4(),"canonicalOriginId":"card","agentId":"agent","scope":scope,
                "workspaceId":"w","workspaceKey":"w","ownerUserId":"","storedBy":"agent",
                "deletedAt":"2026-12-24T10:00:00.000Z","actor":"principal:agent",
                "actorType":"human","reason":"MemoryOps.forget","sourceOp":"forget",
                "archiveRef":"","previousVersion":"","contentFingerprint":content_fingerprint(text),
                "sourceFingerprint":"","refs":{},"status":status});
            let row = crate::text::json::parse_json(&row.to_string()).unwrap();
            registry.append(&row).unwrap();
        };
        record("workspace", "committed");
        record("agent-private", "attempted");
        assert!(!asked(&agent, text));
        record("agent-private", "committed");
        assert!(asked(&agent, text));
        assert!(asked(&agent, &format!("  {text}\n")));
        assert!(!asked(&agent, &format!("{text} It carries blue buoys.")));
        assert!(!asked(&other, text));
        assert!(!asked(&agent, ""));
    }
}
