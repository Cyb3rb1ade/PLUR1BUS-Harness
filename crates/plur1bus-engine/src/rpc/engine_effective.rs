//! The configuration the engine's consumers decide on.
//!
//! A host answers what its configuration file names. The pin materializes the manifest
//! defaults before anything reads a switch (`resolveEffectiveConfig`), so a reader that
//! tests `!= false` sees the default there. The engine's composition wraps the host once,
//! and the jobs and recall read through it; the host's own answer stays available to the
//! parts that must tell a named setting from a default.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::Value;

use crate::contract::{
    AgentId, Cancel, EgressGate, EngineConfig, HostError, HostServices, JournalBacklog, LlmPort,
    PlatformCapabilities, SecretPort,
};

/// A host whose `config()` carries the manifest defaults; everything else is the host's own.
pub(super) struct EffectiveHost {
    inner: Arc<dyn HostServices>,
    /// The last raw answer and its materialization: validation runs once per change.
    seen: Mutex<Option<(Value, EngineConfig)>>,
}

impl EffectiveHost {
    pub(super) fn new(inner: Arc<dyn HostServices>) -> Self {
        Self {
            inner,
            seen: Mutex::new(None),
        }
    }
}

/// The materialized configuration as the engine's type. Without it the engine decides on the
/// host's own answer, so switches the operator left unnamed are not at their defaults.
fn typed(materialized: Value) -> Option<EngineConfig> {
    let effective = serde_json::from_value(materialized).ok();
    if effective.is_none() {
        crate::rpc::diagnostics::degraded("configuration", "manifest-defaults-not-applied");
    }
    effective
}

impl HostServices for EffectiveHost {
    fn state_dir(&self) -> &Path {
        self.inner.state_dir()
    }
    fn config(&self) -> EngineConfig {
        let own = self.inner.config();
        let Ok(raw) = serde_json::to_value(&own) else {
            return own;
        };
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((last, effective)) = seen.as_ref() {
            if *last == raw {
                return effective.clone();
            }
        }
        let Some(effective) = typed(crate::config::with_manifest_defaults(&raw)) else {
            return own;
        };
        *seen = Some((raw, effective.clone()));
        effective
    }
    fn store_base(&self) -> Option<PathBuf> {
        self.inner.store_base()
    }
    fn workspace_dir(&self, agent: &AgentId) -> Result<Option<PathBuf>, HostError> {
        self.inner.workspace_dir(agent)
    }
    fn llm(&self) -> Option<&dyn LlmPort> {
        self.inner.llm()
    }
    fn secrets(&self) -> Option<&dyn SecretPort> {
        self.inner.secrets()
    }
    fn egress(&self) -> &dyn EgressGate {
        self.inner.egress()
    }
    fn emit(&self, event: &str, payload: Value) {
        self.inner.emit(event, payload);
    }
    fn now_ms(&self) -> i64 {
        self.inner.now_ms()
    }
    fn platform(&self) -> &PlatformCapabilities {
        self.inner.platform()
    }
    fn agent_owner(&self, agent: &AgentId, cancel: &Cancel) -> Option<String> {
        self.inner.agent_owner(agent, cancel)
    }
    fn journal_backlog(&self) -> Option<JournalBacklog> {
        self.inner.journal_backlog()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rpc::diagnostics::reported;
    use serde_json::json;

    #[test]
    fn defaults_that_cannot_be_applied_are_reported() {
        reported::take();
        assert!(typed(crate::config::with_manifest_defaults(&json!({}))).is_some());
        assert!(reported::take().is_empty());
        assert!(typed(json!("not a configuration")).is_none());
        assert_eq!(
            reported::take(),
            [("configuration", "manifest-defaults-not-applied")]
        );
    }
}
