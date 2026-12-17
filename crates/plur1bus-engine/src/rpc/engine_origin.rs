//! R-Ü9-5: temporary native read boundary until Ü24 and Ü15 evaluate origin
//! and confidentiality. Newer plugin versions add six columns to `memories`
//! that carry chat origin and addressing. The engine passes them through but
//! does not evaluate them yet, so native recall, warm-up, comparison and expand
//! refuse a request when a store it reads carries any of them. Capture,
//! counting, backup, restore, re-embedding and maintenance are not gated here.
use super::ProcessEngine;
use crate::{
    context::RequestContext,
    contract::{AgentContext, EngineError, Principal},
};
use serde_json::Value;

/// Typed refusal on the wire (`E_NOT_AVAILABLE`, see `methods.rs`).
pub(in crate::rpc) const REASON: &str = "native-recall-origin-unverified";

pub(super) fn refusal() -> EngineError {
    EngineError::NotAvailable {
        reason: REASON.into(),
    }
}

/// Refuse when a private or shared store this request can read carries one
/// of the six columns. The read-only routes never create a store. A request
/// or store failure is left to the read path, which reports it unchanged and
/// cannot read such a store either.
pub(super) fn require_verified_origin(
    engine: &ProcessEngine,
    principal: &Principal,
    agent: &AgentContext,
) -> Result<(), EngineError> {
    let Ok((context, _)) =
        RequestContext::build_with_host_path(principal, agent, engine.operations.host())
    else {
        return Ok(());
    };
    let Ok(sources) = engine.live_stores.warm_sources(&context) else {
        return Ok(());
    };
    if sources
        .iter()
        .any(|source| source.store.carries_unverified_origin())
    {
        return Err(refusal());
    }
    Ok(())
}

/// The engine serves no native expand. A direct call on such a store gets the
/// same typed refusal as recall; every other call keeps its previous answer.
pub(super) fn expand_refusal(engine: &ProcessEngine, params: &Value) -> Option<EngineError> {
    let principal = serde_json::from_value::<Principal>(params.get("p")?.clone()).ok()?;
    let agent = serde_json::from_value::<AgentContext>(params.get("a")?.clone()).ok()?;
    require_verified_origin(engine, &principal, &agent).err()
}
