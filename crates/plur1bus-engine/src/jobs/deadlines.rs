//! The nightly `auto-accept-stale` job: what has run out goes, whatever else is switched off.
//!
//! None of it needs a model, and all it asks for is the grant of its person. So it hangs neither on
//! `dailyConsolidation`, which is off unless the user switches it on, nor on anything that another job has to
//! do first: the cards whose time is up, the text of proposals nobody decided on, and the critical cards
//! nobody answered.
use super::{
    consolidate_daily::proposals::journal,
    critical_expiry::CriticalExpiry,
    registry::{JobBody, JobContext, JobReport},
};
use crate::contract::{Cancel, EngineError, JobName, StoreError};

pub(crate) struct Deadlines(pub CriticalExpiry);

impl JobBody for Deadlines {
    fn name(&self) -> JobName {
        JobName::AutoAcceptStale
    }

    /// None of them waits for another one, or fails with it. The run fails with the first that did, so that
    /// nobody takes what is still there for gone.
    fn run(&self, context: &JobContext, cancel: &Cancel) -> Result<JobReport, EngineError> {
        let cards = self.expired_cards(context, cancel);
        let proposals = self.old_proposals(context, cancel);
        let report = self.0.run(context, cancel)?;
        cards.and(proposals)?;
        Ok(report)
    }
}

impl Deadlines {
    /// Whether the job may do something for this person now. [`CriticalExpiry`] reports why it may not.
    fn allowed(&self, context: &JobContext, cancel: &Cancel) -> Result<bool, EngineError> {
        Ok(self.0.scope.check(context.authority()?, cancel)?.is_none())
    }

    /// Delete the cards of this person whose time is up. Recall does not show them any more, and nobody else
    /// deletes them.
    fn expired_cards(&self, context: &JobContext, cancel: &Cancel) -> Result<(), EngineError> {
        let scope = &self.0.scope;
        let authority = context.authority()?;
        let (principal, agent) = authority.caller();
        let _operation = scope.operations.enter(principal, agent)?;
        let _mutation = scope.operations.mutation()?;
        if !self.allowed(context, cancel)? {
            return Ok(());
        }
        let request = authority.request();
        if let Some(store) = scope.stores.existing_private(request)? {
            let deleted = store.purge_job_expired(request, context.now_ms)?;
            context.note_count("expiredDeleted", deleted)?;
        }
        Ok(())
    }

    /// Take the text out of the proposals that this person can no longer decide on.
    fn old_proposals(&self, context: &JobContext, cancel: &Cancel) -> Result<(), EngineError> {
        let scope = &self.0.scope;
        let authority = context.authority()?;
        let (principal, agent) = authority.caller();
        let _operation = scope.operations.enter(principal, agent)?;
        if !self.allowed(context, cancel)? {
            return Ok(());
        }
        let still = || match self.allowed(context, cancel)? {
            true => Ok(()),
            false => Err(StoreError::Unavailable.into()),
        };
        let (base, request, now) = (&self.0.base, authority.request(), context.now_ms);
        let expired = journal::expire(base, request, now, cancel, &still)?;
        context.note_count("proposalsExpired", expired)
    }
}
