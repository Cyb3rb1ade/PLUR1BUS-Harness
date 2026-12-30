//! R-Ü9-5 and R-Ü9-5a: temporary native read boundary until Ü24 and Ü15
//! evaluate origin and confidentiality. Plugin versions from 7.21.2 on add
//! columns to `memories` that carry chat origin, confidentiality, speakers and
//! addressing (ten from 7.21.2, six more from 7.21.21; R-RS2-0). The engine passes them
//! through but does not evaluate them yet, so every native entry that returns
//! card text, summaries or excerpts refuses a request when a store it reads
//! carries any of them: recall, warm-up, comparison, expand, `memory.list`,
//! `memory.show`, `memory.proposals.list` and `memory.curation.list`.
//! Capture, counting, status, backup, restore, re-embedding and maintenance
//! are not gated here.
//!
//! RS2-11a opens it for one entry: recall by a person in a proved direct chat, where
//! `recall.contextWeighting.recall` is `imported` (`EngineStores::admit_recall`). Every other
//! entry in this file, sharing and the jobs keep refusing, whatever is configured.
//!
//! R-Ü9-5d: the lock never builds a request context of its own. Each read path
//! builds its one context and hands it to the lock (memory ports through
//! [`ReadGate`], recall, warm-up and comparison directly); where the path reads
//! leased sources, it hands over exactly those sources before the first read.
use super::{
    engine_stores::{EngineStores, Reads},
    ProcessEngine,
};
use crate::{
    context::RequestContext,
    contract::{AgentContext, EngineError, Principal},
    ops::context::{origin_refusal, ReadGate},
};
use serde_json::Value;
use std::sync::Arc;

/// Typed refusal on the wire (`E_NOT_AVAILABLE`, see `methods.rs`).
pub(in crate::rpc) const REASON: &str = crate::store::lance::ORIGIN_UNVERIFIED;

pub(super) fn refusal() -> EngineError {
    origin_refusal()
}

/// The lock for the memory ports (list, show, proposals, curation, promotion).
#[derive(Clone)]
pub(super) struct OriginGate {
    stores: Arc<EngineStores>,
}

impl OriginGate {
    pub(super) fn new(stores: Arc<EngineStores>) -> Self {
        Self { stores }
    }

    /// Refuse when a private or shared store the entry reads carries one of the
    /// plugin columns (R-Ü9-5b, R-RS2-0), judged with the caller's own request context. The
    /// private routes and the shared pools are looked at independently, so a
    /// shared pool that cannot be opened never hides a private store that
    /// carries them. A private store that cannot be looked at refuses.
    pub(super) fn require(
        &self,
        context: &RequestContext,
        reads: Reads,
    ) -> Result<(), EngineError> {
        if reads != Reads::Warm {
            self.stores.require_deletions()?;
        }
        match self.stores.origin_unverified_for(context, reads) {
            Ok(false) => Ok(()),
            Ok(true) | Err(_) => Err(refusal()),
        }
    }
}

impl ReadGate for OriginGate {
    fn admit(&self, context: &RequestContext) -> Result<(), EngineError> {
        self.require(context, Reads::Visible)
    }

    fn admit_journals(&self, context: &RequestContext) -> Result<(), EngineError> {
        self.require(context, Reads::Journals)
    }
}

/// The engine serves no native expand. A direct call on such a store gets the
/// same typed refusal as recall; every other call keeps its previous answer.
/// There is no read path behind it, so this is the call's only request context.
pub(super) fn expand_refusal(engine: &ProcessEngine, params: &Value) -> Option<EngineError> {
    let principal = serde_json::from_value::<Principal>(params.get("p")?.clone()).ok()?;
    let agent = serde_json::from_value::<AgentContext>(params.get("a")?.clone()).ok()?;
    let (context, _) =
        RequestContext::build_with_host_path(&principal, &agent, engine.operations.host()).ok()?;
    OriginGate::new(engine.live_stores.clone())
        .require(&context, Reads::Visible)
        .err()
}
