//! R-Ü9-5 and R-Ü9-5a: temporary native read boundary until Ü24 and Ü15
//! evaluate origin and confidentiality. Newer plugin versions add six columns
//! to `memories` that carry chat origin and addressing. The engine passes them
//! through but does not evaluate them yet, so every native entry that returns
//! card text, summaries or excerpts refuses a request when a store it reads
//! carries any of them: recall, warm-up, comparison, expand, `memory.list`,
//! `memory.show`, `memory.proposals.list` and `memory.curation.list`.
//! Capture, counting, status, backup, restore, re-embedding and maintenance
//! are not gated here.
use super::{
    engine_stores::{EngineStores, Reads},
    ProcessEngine,
};
use crate::{
    context::RequestContext,
    contract::{AgentContext, EngineError, Principal},
    ops::context::OperationContext,
};
use serde_json::Value;
use std::sync::Arc;

/// Typed refusal on the wire (`E_NOT_AVAILABLE`, see `methods.rs`).
pub(in crate::rpc) const REASON: &str = crate::store::lance::ORIGIN_UNVERIFIED;

pub(super) fn refusal() -> EngineError {
    EngineError::NotAvailable {
        reason: REASON.into(),
    }
}

/// The same check for the memory ports that do not hold the engine itself.
#[derive(Clone)]
pub(super) struct OriginGate {
    stores: Arc<EngineStores>,
    operations: Arc<OperationContext>,
}

impl OriginGate {
    pub(super) fn new(stores: Arc<EngineStores>, operations: Arc<OperationContext>) -> Self {
        Self { stores, operations }
    }

    /// Refuse when a private or shared store this entry reads carries one of the
    /// six columns (R-Ü9-5b). The private routes and the shared pools are looked
    /// at independently, so a shared pool that cannot be opened never hides a
    /// private store that carries them. The read-only routes never create a store.
    ///
    /// The lock opens only when there is nothing to look at (no store root, a
    /// closed or cancelled engine, pools that do not open and fail the same way
    /// inside the read path before it returns anything) or when every source the
    /// entry reads is clean. A private store that cannot be looked at refuses.
    /// A request that cannot be built is left to the read path, which builds the
    /// same request and fails with it; the two builds are separate calls, so a
    /// host that fails only for the first one is a known limit.
    pub(super) fn require(
        &self,
        principal: &Principal,
        agent: &AgentContext,
        reads: Reads,
    ) -> Result<(), EngineError> {
        let Ok((context, _)) =
            RequestContext::build_with_host_path(principal, agent, self.operations.host())
        else {
            return Ok(());
        };
        match self.stores.origin_unverified_for(&context, reads) {
            Ok(false) => Ok(()),
            Ok(true) | Err(_) => Err(refusal()),
        }
    }
}

pub(super) fn require_verified_origin(
    engine: &ProcessEngine,
    principal: &Principal,
    agent: &AgentContext,
    reads: Reads,
) -> Result<(), EngineError> {
    OriginGate::new(engine.live_stores.clone(), engine.operations.clone())
        .require(principal, agent, reads)
}

/// The engine serves no native expand. A direct call on such a store gets the
/// same typed refusal as recall; every other call keeps its previous answer.
pub(super) fn expand_refusal(engine: &ProcessEngine, params: &Value) -> Option<EngineError> {
    let principal = serde_json::from_value::<Principal>(params.get("p")?.clone()).ok()?;
    let agent = serde_json::from_value::<AgentContext>(params.get("a")?.clone()).ok()?;
    require_verified_origin(engine, &principal, &agent, Reads::Visible).err()
}
