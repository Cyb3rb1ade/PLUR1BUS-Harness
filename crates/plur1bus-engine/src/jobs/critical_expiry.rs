//! The scheduled `auto-accept-stale` job writes down that nobody answered in time. It never accepts.
use super::{
    lance_scope::LanceScope,
    registry::{JobBody, JobContext, JobReport},
};
use crate::{
    capture::critical_review::Reviews,
    contract::{Cancel, EngineError, JobName},
    recall::{acl, tombstone_mask::TombstoneMask},
    store::lance::critical_cards::Answer,
};
use std::{path::PathBuf, sync::Arc};

pub(crate) struct CriticalExpiry {
    pub scope: Arc<LanceScope>,
    pub base: PathBuf,
}

impl JobBody for CriticalExpiry {
    fn name(&self) -> JobName {
        JobName::AutoAcceptStale
    }

    fn run(&self, context: &JobContext, cancel: &Cancel) -> Result<JobReport, EngineError> {
        let authority = context.authority()?;
        let (principal, agent) = authority.caller();
        let request = authority.request();
        let _operation = self.scope.operations.enter(principal, agent)?;
        if let Some(skip) = self.scope.check(authority, cancel)? {
            return Ok(skip);
        }
        let _mutation = self.scope.operations.mutation()?;
        cancel.check()?;
        let Some(store) = self.scope.stores.existing_private(request)? else {
            return Ok(JobReport::completed());
        };
        let scope = LanceScope::filter(authority);
        let now = context.now_ms;
        let reviews = Reviews::new(&self.base);
        let tombstones = TombstoneMask::new(&self.base);
        let mut expired = 0;
        for row in store.undecided_cards(&scope, now)? {
            cancel.check()?;
            if reviews.is_waiting(&row, now)
                || acl::allowed(&row, request).is_err()
                || tombstones.masks(&row)?
            {
                continue;
            }
            if let Some(skip) = self.scope.check(authority, cancel)? {
                return Ok(skip);
            }
            expired += store.settle_cards(&scope, now, &[&row], Answer::Note)?;
        }
        context.note_count("expired", expired)?;
        Ok(JobReport::completed())
    }
}
