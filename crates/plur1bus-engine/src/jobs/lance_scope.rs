//! Binding for unattended Lance work. Foreground memory authority is never inferred here.
use super::{
    authority::{self, JobAuthority},
    registry::{JobContext, JobReport},
};
use crate::{
    capture::shared_scope::{CapturePolicy, PolicyDecision},
    context::{RequestContext, RouteVocabulary},
    contract::{Cancel, EngineError, JobOutcome, MemoryRow, MemoryScope},
    ops::{context::OperationContext, write::MutationStores},
    recall::acl,
    store::{RowFilter, Store},
};
use std::sync::Arc;

pub(crate) struct LanceScope {
    pub operations: Arc<OperationContext>,
    pub stores: Arc<dyn MutationStores>,
    pub policy: Arc<dyn CapturePolicy>,
}

impl LanceScope {
    pub fn check(
        &self,
        authority: &JobAuthority,
        cancel: &Cancel,
    ) -> Result<Option<JobReport>, EngineError> {
        authority.check(cancel)?;
        self.operations.assert_open()?;
        let (principal, agent) = authority.caller();
        let current = RequestContext::build_for_job(
            principal,
            agent,
            self.operations.host(),
            RouteVocabulary::shared(),
        )?;
        if &current != authority.request() {
            return Err(authority::unbound());
        }
        let reason = match self.policy.decision(&current)? {
            PolicyDecision::Allowed => return Ok(None),
            PolicyDecision::Revoked => "workspace-policy-disabled",
            PolicyDecision::Maintenance => "workspace-maintenance",
        };
        Ok(Some(JobReport {
            outcome: JobOutcome::Skipped,
            reason: Some(reason.into()),
        }))
    }

    /// R-Ü9-8: `check` for a job that publishes card-derived text outside the
    /// store, delivers it or sends card content to a model. On a store with
    /// plugin columns from 7.21.2 on (R-RS2-0) the job is skipped with the typed reason before any
    /// work, so it marks nothing as done and catches up once the lock lifts.
    pub fn check_publishing(
        &self,
        authority: &JobAuthority,
        cancel: &Cancel,
    ) -> Result<Option<JobReport>, EngineError> {
        if let Some(skip) = self.check(authority, cancel)? {
            return Ok(Some(skip));
        }
        self.origin_skip(authority)
    }

    /// The typed skip on a store with plugin columns from 7.21.2 on, else `None`.
    pub fn origin_skip(&self, authority: &JobAuthority) -> Result<Option<JobReport>, EngineError> {
        if !self.stores.origin_unverified(authority.request())? {
            return Ok(None);
        }
        Ok(Some(JobReport {
            outcome: JobOutcome::Skipped,
            reason: Some(crate::store::lance::ORIGIN_UNVERIFIED.into()),
        }))
    }

    pub fn filter(authority: &JobAuthority) -> RowFilter {
        RowFilter {
            scope: Some(MemoryScope::AgentPrivate),
            ..Self::agent_rows(authority)
        }
    }

    /// Availability within the physical agent table, independently of ownership scope.
    pub fn agent_rows(authority: &JobAuthority) -> RowFilter {
        let request = authority.request();
        RowFilter {
            agent_id: Some(request.agent_id.to_string()),
            workspace_id: Some(request.workspace_key.clone()),
            owner_user_id: Some(request.owner_user_id.clone()),
            memory_kind: Some("memory".into()),
            ..RowFilter::default()
        }
    }

    /// Say how many of the cards in `filter` this run leaves alone, because more than one row has their ID
    /// and nobody can say which of them a change means (`store/doubled.rs`).
    pub fn note_doubled(
        context: &JobContext,
        store: &Store,
        filter: &RowFilter,
    ) -> Result<(), EngineError> {
        let doubled = store.count_doubled(filter)?;
        if doubled > 0 {
            context.note_count("duplicateIds", doubled)?;
            crate::rpc::diagnostics::degraded("store", "duplicate-ids-skipped");
        }
        Ok(())
    }

    pub fn owns_agent_row(row: &MemoryRow, request: &RequestContext) -> bool {
        row.agent_id == request.agent_id.as_str()
            && row.stored_by == request.agent_id.as_str()
            && row.owner_user_id == request.owner_user_id
            && row.workspace_key == request.workspace_key
            && row.workspace_id == request.workspace_key
            && acl::allowed(row, request).is_ok()
    }
}
