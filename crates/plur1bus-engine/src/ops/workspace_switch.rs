//! A workspace that is switched off is off for commands too (Ü98): what a person asks for there is
//! neither read nor changed. Recall and capture ask the same policy. The switch itself can still be read
//! and set, and `state` still answers, with numbers alone.
use super::{context::error, workspace_policy::PolicyStore};
use crate::{
    context::RequestContext,
    contract::{EngineError, MemoryOpErrorCode},
};
use std::path::Path;

/// The refusal, on the wire as `E_NOT_AVAILABLE`. Capture gives the same reason.
pub(crate) const SWITCHED_OFF: &str = "workspace-policy-disabled";

/// Refuse a command in a workspace that is switched off. A policy that cannot be read is no permission.
/// The system asks for its jobs, which look at the policy themselves.
pub(super) fn refuse_switched_off(base: &Path, ctx: &RequestContext) -> Result<(), EngineError> {
    if ctx.origin_wire() == "system" {
        return Ok(());
    }
    let storage = |_| error(MemoryOpErrorCode::Storage);
    let policy = PolicyStore::new(base).map_err(storage)?;
    let on = if ctx.workspace_key.is_empty() {
        // Nobody can say which workspace this is, so it is off where any of the agent is.
        let policies = policy.list().map_err(storage)?;
        let mut policies = policies.as_array().into_iter().flatten();
        policies.all(|one| one["enabled"] == true || one["agentId"] != ctx.agent_id.as_str())
    } else {
        let policy = policy.get_effective(&ctx.policy_identity());
        policy.map_err(storage)?["enabled"] == true
    };
    if on {
        return Ok(());
    }
    Err(EngineError::NotAvailable {
        reason: SWITCHED_OFF.into(),
    })
}
