//! Which agents' earlier captures still owe a full sync (RS1b).
//!
//! A capture settles its turn in the WAL before its one full sync, so that this sync covers
//! the settlement too. If the sync fails the caller hears the store failure, but the WAL
//! says done; a process that dies before the sync leaves the same. The next delivery must not
//! hear `duplicate-turn`, which lets the caller drop its copy, before a full sync succeeded.
//!
//! Kept per agent, because the WAL and the question "duplicate?" are, and per workspace,
//! because the source journals are: an agent whose workspace changed owes each on its own.
//! A new process knows nothing of its predecessor, so every workspace starts out owing; one
//! sync at the first duplicate there settles that. A payment also covers every other
//! workspace in which this process saw a sync of the agent fail, since the turn may be from
//! there.
//!
//! Limit: what a predecessor owes in a workspace the agent has left is paid when the agent
//! is back there, not before; nothing says that there was one.
//!
//! Limit: after a real write error an operating system may report the pages as clean, and a
//! repeated sync succeeds although data is lost. No later sync can find that out.
use crate::contract::EngineError;
use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, PoisonError},
};

#[derive(Default)]
struct Workspace {
    paid: bool,
    failures: u64,
}

/// By workspace key; the empty key stands for a caller without a workspace.
type Agent = HashMap<String, Workspace>;

/// See the module documentation.
#[derive(Default)]
pub(super) struct Unsynced(Mutex<HashMap<String, Agent>>);

impl Unsynced {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Agent>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether a workspace of this agent is known to owe, or none is known to have paid.
    pub(super) fn owed(&self, agent: &str) -> bool {
        self.lock()
            .get(agent)
            .is_none_or(|agent| agent.values().any(|workspace| !workspace.paid))
    }

    /// A capture's full sync failed.
    pub(super) fn failed(&self, agent: &str, workspace: &str) {
        let mut agents = self.lock();
        let agent = agents.entry(agent.to_owned()).or_default();
        let workspace = agent.entry(workspace.to_owned()).or_default();
        workspace.paid = false;
        workspace.failures += 1;
    }

    /// Run `sync` for this workspace and every other one of the agent known to owe, if there
    /// is any. They owe nothing once it succeeded, unless a capture failed to sync there
    /// meanwhile. The lock is not held while syncing.
    pub(super) fn pay(
        &self,
        agent: &str,
        workspace: &str,
        sync: impl FnOnce(&[&str]) -> Result<(), EngineError>,
    ) -> Result<(), EngineError> {
        let before: Vec<(String, u64)> = {
            let agents = self.lock();
            let known = agents.get(agent);
            let mut owing: Vec<_> = known
                .into_iter()
                .flatten()
                .filter(|(_, workspace)| !workspace.paid)
                .map(|(key, workspace)| (key.clone(), workspace.failures))
                .collect();
            if known.is_none_or(|known| !known.contains_key(workspace)) {
                owing.push((workspace.to_owned(), 0));
            }
            owing
        };
        if before.is_empty() {
            return Ok(());
        }
        sync(
            &before
                .iter()
                .map(|(key, _)| key.as_str())
                .collect::<Vec<_>>(),
        )?;
        let mut agents = self.lock();
        let agent = agents.entry(agent.to_owned()).or_default();
        for (key, failures) in before {
            let workspace = agent.entry(key).or_default();
            workspace.paid = workspace.failures == failures;
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test assertions")]
mod tests {
    use super::*;
    use crate::contract::StoreError;

    fn failing(_: &[&str]) -> Result<(), EngineError> {
        Err(StoreError::Unavailable.into())
    }

    /// The workspaces a payment syncs, sorted; none if it does not sync at all.
    fn paid(unsynced: &Unsynced, agent: &str, workspace: &str) -> Vec<String> {
        let mut synced = Vec::new();
        unsynced
            .pay(agent, workspace, |owing| {
                synced = owing.iter().map(|key| (*key).to_owned()).collect();
                Ok(())
            })
            .unwrap();
        synced.sort();
        synced
    }

    #[test]
    fn a_sync_is_owed_at_first_after_a_failure_and_until_one_succeeds() {
        let unsynced = Unsynced::default();
        assert!(unsynced.owed("agent"));
        unsynced.pay("agent", "w", failing).unwrap_err();
        assert!(unsynced.owed("agent"));
        assert_eq!(paid(&unsynced, "agent", "w"), ["w"]);
        assert!(!unsynced.owed("agent"));
        assert!(unsynced.owed("other"));
        unsynced.pay("agent", "w", failing).unwrap();
        unsynced.failed("agent", "w");
        assert!(unsynced.owed("agent"));
        // A capture whose sync fails while another delivery pays is not covered by it.
        unsynced
            .pay("agent", "w", |_| {
                unsynced.failed("agent", "w");
                Ok(())
            })
            .unwrap();
        assert!(unsynced.owed("agent"));
    }

    #[test]
    fn every_workspace_of_an_agent_owes_on_its_own() {
        let unsynced = Unsynced::default();
        assert_eq!(paid(&unsynced, "agent", "new"), ["new"]);
        assert_eq!(paid(&unsynced, "agent", "old"), ["old"]);
        // Without a workspace nothing of one is paid.
        assert_eq!(paid(&unsynced, "agent", ""), [""]);
        assert_eq!(paid(&unsynced, "agent", "third"), ["third"]);
        // A known failure is paid from wherever the agent is, once.
        unsynced.failed("agent", "old");
        assert!(unsynced.owed("agent"));
        unsynced.pay("agent", "new", failing).unwrap_err();
        assert_eq!(paid(&unsynced, "agent", "new"), ["old"]);
        assert!(!unsynced.owed("agent"));
        for workspace in ["old", "new", ""] {
            assert!(paid(&unsynced, "agent", workspace).is_empty());
        }
    }
}
