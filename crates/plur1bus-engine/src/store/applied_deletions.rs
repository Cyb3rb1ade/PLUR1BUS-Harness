//! `control/deletions.json`: what a store knows of the deletions on record.
//!
//! The records lie beside the store (`_tombstones`), so that no restore replaces them. This file lies in the
//! store and comes back with it. It says two things:
//!
//! ```json
//! {"schemaVersion":1,"known":{"agent":{"deletions":4,"withdrawals":1}},"last":"generations/two",
//!  "applied":{"":{"agent":{"deletions":2,"withdrawals":0}},"generations/two":{"agent":{"deletions":4,"withdrawals":1}}}}
//! ```
//!
//! `applied` says for each state of the store, its root (`""`) or a generation, how many records of each agent
//! were applied to its tables. There are more by now if the state is an older one, and then they are applied
//! once more (`ops/catch_up.rs`). `last` is the state that was in use last.
//!
//! `known` is how many records of each agent there were at least. The files only grow. With fewer than that
//! something is missing, and nobody can say what is to stay away.
use super::{control_file, state_file::StateFile};
use crate::contract::StoreError;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

/// The file, in `control/` of the store.
const NAME: &str = "deletions.json";
const MAX_BYTES: u64 = 4 * 1024 * 1024;
const VERSION: u32 = 1;

/// How many records of one agent there are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Count {
    /// Lines of the registry.
    pub(crate) deletions: usize,
    /// Lines of the file with the withdrawals.
    pub(crate) withdrawals: usize,
}
impl Count {
    fn has_all_of(self, other: Self) -> bool {
        self.deletions >= other.deletions && self.withdrawals >= other.withdrawals
    }
    fn or_more(self, other: Self) -> Self {
        Self {
            deletions: self.deletions.max(other.deletions),
            withdrawals: self.withdrawals.max(other.withdrawals),
        }
    }
}

/// The records of every agent.
pub(crate) type Counts = BTreeMap<String, Count>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Applied {
    schema_version: u32,
    known: Counts,
    last: String,
    applied: BTreeMap<String, Counts>,
}

impl Applied {
    fn new(last: &str) -> Self {
        Self {
            schema_version: VERSION,
            known: Counts::new(),
            last: last.to_owned(),
            applied: BTreeMap::new(),
        }
    }

    /// What the store says, `None` where it never said anything. A damaged file is an error.
    pub(crate) fn load(root: &Path) -> Result<Option<Self>, StoreError> {
        let Some(content) = control_file::read(root, NAME, MAX_BYTES)? else {
            return Ok(None);
        };
        let applied: Self = serde_json::from_str(&content).map_err(|_| StoreError::Corrupt)?;
        if applied.schema_version != VERSION {
            return Err(StoreError::Corrupt);
        }
        Ok(Some(applied))
    }

    fn store(&self, root: &Path) -> Result<(), StoreError> {
        StateFile::store(&root.join("control").join(NAME), self)
    }

    /// Whether all records are there that this store knew of.
    pub(crate) fn has_all(&self, records: &Counts) -> bool {
        self.known.iter().all(|(agent, known)| {
            let there = records.get(agent).copied().unwrap_or_default();
            there.has_all_of(*known)
        })
    }

    /// The state that was in use last.
    pub(crate) fn last(&self) -> &str {
        &self.last
    }

    /// The agents whose records were not all applied to `state`.
    pub(crate) fn behind<'a>(
        before: Option<&Self>,
        state: &str,
        records: &'a Counts,
    ) -> Vec<&'a str> {
        let done = before.and_then(|applied| applied.applied.get(state));
        let behind = records.iter().filter(|(agent, there)| {
            let done = done.and_then(|done| done.get(*agent)).copied();
            !done.unwrap_or_default().has_all_of(**there)
        });
        behind.map(|(agent, _)| agent.as_str()).collect()
    }

    /// Say that `records` were applied to these states, but not those of the agents named with them. `last` is
    /// the state in use, if one is.
    pub(crate) fn applied_to(
        root: &Path,
        before: Option<Self>,
        states: &[(String, BTreeSet<String>)],
        last: Option<String>,
        records: &Counts,
    ) -> Result<(), StoreError> {
        let mut after = before.clone().unwrap_or_else(|| Self::new(""));
        after.last = last.unwrap_or(after.last);
        for (state, left) in states {
            let mut done = records.clone();
            done.retain(|agent, _| !left.contains(agent));
            after.applied.insert(state.clone(), done);
        }
        after.know(records);
        if before.as_ref() == Some(&after) {
            return Ok(());
        }
        after.store(root)
    }

    fn know(&mut self, records: &Counts) {
        for (agent, there) in records {
            let known = self.known.entry(agent.clone()).or_default();
            *known = known.or_more(*there);
        }
    }

    /// Keep in mind that there are so many records of `agent` now, while `state` is in use.
    pub(crate) fn remember(
        root: &Path,
        state: &str,
        agent: &str,
        count: Count,
    ) -> Result<(), StoreError> {
        let before = Self::load(root)?;
        let mut after = before.clone().unwrap_or_else(|| Self::new(state));
        after.know(&Counts::from([(agent.to_owned(), count)]));
        if before.as_ref() == Some(&after) {
            return Ok(());
        }
        after.store(root)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "isolated fixture errors are fatal")]
    use super::*;
    use std::fs;

    fn counts(deletions: usize, withdrawals: usize) -> Counts {
        let count = Count {
            deletions,
            withdrawals,
        };
        Counts::from([("agent".to_owned(), count)])
    }

    #[test]
    fn a_state_is_behind_until_the_records_were_applied_to_it() {
        let temp = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let root = temp.path().join("db");
        fs::create_dir(&root).unwrap();
        assert_eq!(Applied::load(&root).unwrap(), None);
        assert_eq!(Applied::behind(None, "", &counts(2, 0)), ["agent"]);

        let all = |state: &str| (state.to_owned(), BTreeSet::new());
        let used = Some(String::new());
        Applied::applied_to(&root, None, &[all("")], used, &counts(2, 1)).unwrap();
        let before = Applied::load(&root).unwrap();
        let behind =
            |state: &str, records: &Counts| Applied::behind(before.as_ref(), state, records).len();
        assert_eq!(behind("", &counts(2, 1)), 0);
        assert_eq!(behind("", &counts(3, 1)), 1);
        assert_eq!(behind("", &counts(2, 2)), 1);
        assert_eq!(behind("generations/two", &counts(2, 1)), 1);
        // The tables of this agent could not be looked at, so there it still has to be done.
        let left = BTreeSet::from(["agent".to_owned()]);
        let states = [(String::new(), left), all("generations/two")];
        Applied::applied_to(&root, before.clone(), &states, None, &counts(2, 1)).unwrap();
        let after = Applied::load(&root).unwrap();
        let behind = |state: &str| Applied::behind(after.as_ref(), state, &counts(2, 1)).len();
        assert_eq!((behind(""), behind("generations/two")), (1, 0));
        // It was looked at, not used.
        assert_eq!(after.clone().unwrap().last(), "");
        let used = Some("generations/two".to_owned());
        Applied::applied_to(&root, after, &[], used, &counts(2, 1)).unwrap();
        let after = Applied::load(&root).unwrap().unwrap();
        assert_eq!(after.last(), "generations/two");
        let said = before.unwrap();
        assert!(said.has_all(&counts(2, 1)) && said.has_all(&counts(5, 5)));
        assert!(!said.has_all(&counts(1, 1)) && !said.has_all(&counts(2, 0)));
        assert!(!said.has_all(&Counts::new()));
    }

    #[test]
    fn what_was_known_is_never_less() {
        let temp = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let root = temp.path().join("db");
        fs::create_dir(&root).unwrap();
        let more = Count {
            deletions: 4,
            withdrawals: 0,
        };
        let states = [(String::new(), BTreeSet::new())];
        Applied::applied_to(&root, None, &states, None, &counts(2, 1)).unwrap();
        Applied::remember(&root, "", "agent", more).unwrap();
        let said = Applied::load(&root).unwrap().unwrap();
        assert!(said.has_all(&counts(4, 1)));
        assert!(!said.has_all(&counts(3, 1)) && !said.has_all(&counts(4, 0)));
        // The new record still has to be applied.
        assert_eq!(Applied::behind(Some(&said), "", &counts(4, 1)), ["agent"]);
        Applied::remember(&root, "", "peer", more).unwrap();
        let said = Applied::load(&root).unwrap().unwrap();
        let mut both = counts(4, 1);
        assert!(!said.has_all(&both));
        both.insert("peer".to_owned(), more);
        assert!(said.has_all(&both));
    }

    #[test]
    fn a_damaged_file_is_an_error() {
        let temp = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let root = temp.path().join("db");
        fs::create_dir(&root).unwrap();
        let states = [(String::new(), BTreeSet::new())];
        Applied::applied_to(&root, None, &states, None, &counts(2, 1)).unwrap();
        let path = root.join("control").join(NAME);
        let whole = fs::read_to_string(&path).unwrap();
        for damaged in [
            &whole[..20],
            &whole.replace("\"schemaVersion\":1", "\"schemaVersion\":2"),
        ] {
            fs::write(&path, damaged).unwrap();
            assert_eq!(Applied::load(&root), Err(StoreError::Corrupt));
        }
    }
}
