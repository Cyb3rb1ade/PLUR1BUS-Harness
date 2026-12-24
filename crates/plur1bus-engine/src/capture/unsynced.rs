//! Which agents' earlier captures still owe a full sync (RS1b).
//!
//! A capture settles its turn in the WAL before its one full sync, so that this sync covers
//! the settlement too. If the sync fails the caller hears the store failure, but the WAL
//! says done; a process that dies before the sync leaves the same. The next delivery must not
//! hear `duplicate-turn`, which lets the caller drop its copy, before a full sync succeeded.
//!
//! Kept per agent, because the WAL and the question "duplicate?" are, and an agent has one
//! workspace. A new process knows nothing of its predecessor, so every agent starts out
//! owing; one sync at its first duplicate settles that.
//!
//! Limit: after a real write error an operating system may report the pages as clean, and a
//! repeated sync succeeds although data is lost. No later sync can find that out.
use crate::contract::EngineError;
use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, PoisonError},
};

#[derive(Default)]
struct Agent {
    paid: bool,
    failures: u64,
}

/// See the module documentation.
#[derive(Default)]
pub(super) struct Unsynced(Mutex<HashMap<String, Agent>>);

impl Unsynced {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Agent>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn owed(&self, agent: &str) -> bool {
        self.lock().get(agent).is_none_or(|agent| !agent.paid)
    }

    /// A capture's full sync failed.
    pub(super) fn failed(&self, agent: &str) {
        let mut agents = self.lock();
        let agent = agents.entry(agent.to_owned()).or_default();
        agent.paid = false;
        agent.failures += 1;
    }

    /// Run `sync`; the agent owes nothing once it succeeded, unless a capture failed to sync
    /// meanwhile. The lock is not held while syncing.
    pub(super) fn pay(
        &self,
        agent: &str,
        sync: impl FnOnce() -> Result<(), EngineError>,
    ) -> Result<(), EngineError> {
        let before = self.lock().get(agent).map_or(0, |agent| agent.failures);
        sync()?;
        let mut agents = self.lock();
        let agent = agents.entry(agent.to_owned()).or_default();
        agent.paid = agent.failures == before;
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test assertions")]
mod tests {
    use super::*;
    use crate::contract::StoreError;

    #[test]
    fn a_sync_is_owed_at_first_after_a_failure_and_until_one_succeeds() {
        let unsynced = Unsynced::default();
        assert!(unsynced.owed("agent"));
        unsynced
            .pay("agent", || Err(StoreError::Unavailable.into()))
            .unwrap_err();
        assert!(unsynced.owed("agent"));
        unsynced.pay("agent", || Ok(())).unwrap();
        assert!(!unsynced.owed("agent"));
        assert!(unsynced.owed("other"));
        unsynced.failed("agent");
        assert!(unsynced.owed("agent"));
        // A capture whose sync fails while another delivery pays is not covered by it.
        unsynced
            .pay("agent", || {
                unsynced.failed("agent");
                Ok(())
            })
            .unwrap();
        assert!(unsynced.owed("agent"));
    }
}
