//! Under which workspace keys a store holds something, and whose it is. Keys, ids and counts; no
//! content leaves this module.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
};

use serde::Deserialize;

use crate::{
    context::{workspace_keys::edit::key_of_field, workspace_pool_key},
    contract::StoreError,
    neo::merged::Layout,
    ops::workspace_policy::PolicyStore,
    store::{FiledRow, OpenMode, Store},
    verify::inventory,
};

/// What one agent has under one key.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Counts {
    /// Cards in the agent's own tables. It reads them under any key, but only the jobs of this
    /// key maintain them.
    pub private: u64,
    /// Reminders, which fall due under this key only.
    pub reminders: u64,
    /// Cards it shared in the workspace.
    pub shared: u64,
    /// Lines of its Neo journals.
    pub journal: u64,
    /// Automatic capture is switched off.
    pub capture_off: bool,
}

impl Counts {
    pub(super) fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// The cards shared in one workspace.
#[derive(Debug, Default)]
pub(super) struct Pool {
    pub cards: u64,
    pub agents: BTreeSet<String>,
    /// The engine refuses recall over this table, because a plugin wrote it.
    pub locked: bool,
}

#[derive(Debug, Default)]
pub(super) struct Survey {
    pub found: BTreeMap<String, BTreeMap<String, Counts>>,
    /// Live cards that name no workspace, by agent.
    pub without_key: BTreeMap<String, u64>,
    pub pools: BTreeMap<String, Pool>,
    /// Agents whose own table the engine refuses for the same reason.
    pub locked: BTreeSet<String>,
    /// Tables and journals that could not be read through.
    pub unreadable: u64,
}

/// The two fields of a journal line that count here.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Line {
    #[serde(default)]
    agent_id: String,
    #[serde(default)]
    workspace_key: String,
}

impl Survey {
    pub(super) fn take(base: &Path, root: &Path, neo: &Path) -> Self {
        let mut survey = Self::default();
        // A generation of a re-embedding holds the same cards again.
        let mut seen = HashSet::new();
        for (table, owner) in inventory::tables(root) {
            match rows(&table) {
                Ok((rows, locked)) => match owner {
                    Some(agent) => survey.own_table(&agent, rows, locked, &mut seen),
                    None => survey.pool(&table, rows, locked, &mut seen),
                },
                Err(_) => survey.unreadable += 1,
            }
        }
        survey.journals(&neo.join("workspaces"));
        survey.policy(base);
        survey
    }

    pub(super) fn counts(&self, agent: &str, key: &str) -> Counts {
        let found = self.found.get(agent).and_then(|keys| keys.get(key));
        found.copied().unwrap_or_default()
    }

    fn at(&mut self, agent: &str, key: String) -> &mut Counts {
        let keys = self.found.entry(agent.to_owned()).or_default();
        keys.entry(key).or_default()
    }

    fn own_table(
        &mut self,
        agent: &str,
        rows: Vec<FiledRow>,
        locked: bool,
        seen: &mut HashSet<(String, String)>,
    ) {
        if locked {
            self.locked.insert(agent.to_owned());
        }
        for row in rows {
            if !seen.insert((agent.to_owned(), row.id.clone())) {
                continue;
            }
            match key_of(&row) {
                Some(key) if row.reminder => self.at(agent, key).reminders += 1,
                Some(key) => self.at(agent, key).private += 1,
                None => *self.without_key.entry(agent.to_owned()).or_default() += 1,
            }
        }
    }

    fn pool(
        &mut self,
        table: &Path,
        rows: Vec<FiledRow>,
        locked: bool,
        seen: &mut HashSet<(String, String)>,
    ) {
        // The directory is named by the hash of the key, so a row can only confirm it.
        let name = table.file_name().unwrap_or_default().to_os_string();
        let named = |row: &FiledRow| key_of(row).filter(|key| *name == *workspace_pool_key(key));
        let Some(key) = rows.iter().find_map(named) else {
            return;
        };
        self.pools.entry(key.clone()).or_default().locked |= locked;
        for row in rows {
            if key_of(&row).as_ref() != Some(&key) || !seen.insert((key.clone(), row.id)) {
                continue;
            }
            let pool = self.pools.entry(key.clone()).or_default();
            pool.cards += 1;
            pool.agents.insert(row.agent.clone());
            self.at(&row.agent, key.clone()).shared += 1;
        }
    }

    fn journals(&mut self, workspaces: &Path) {
        for workspace in directories(workspaces) {
            let folder = workspace.file_name().unwrap_or_default().to_os_string();
            for file in fs::read_dir(&workspace).into_iter().flatten().flatten() {
                let path = file.path();
                let regular = file.file_type().is_ok_and(|kind| kind.is_file());
                if !regular || path.extension().is_none_or(|kind| kind != "jsonl") {
                    continue;
                }
                let Ok(open) = fs::File::open(&path) else {
                    self.unreadable += 1;
                    continue;
                };
                for line in BufReader::new(open).split(b'\n') {
                    let Ok(line) = line else {
                        self.unreadable += 1;
                        break;
                    };
                    let Ok(line) = serde_json::from_slice::<Line>(&line) else {
                        continue;
                    };
                    let layout = Layout::for_key(&line.workspace_key);
                    let here = *folder == *layout.canonical
                        || layout.legacy.is_some_and(|legacy| *folder == *legacy);
                    match key_of_field(&line.workspace_key) {
                        Some(key) if here && !line.agent_id.is_empty() => {
                            self.at(&line.agent_id, key).journal += 1;
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    fn policy(&mut self, base: &Path) {
        let policies = PolicyStore::new(base).and_then(|store| store.list());
        let Ok(policies) = policies else {
            self.unreadable += 1;
            return;
        };
        for policy in policies.as_array().into_iter().flatten() {
            let agent = policy["agentId"].as_str();
            let key = policy["workspaceIdentity"].as_str();
            if let (Some(agent), Some(key), Some(false)) = (agent, key, policy["enabled"].as_bool())
            {
                self.at(agent, key.to_owned()).capture_off = true;
            }
        }
    }
}

fn key_of(row: &FiledRow) -> Option<String> {
    key_of_field(&row.workspace_key).or_else(|| key_of_field(&row.workspace_id))
}

/// The live rows of a table and whether the engine refuses recall over it. A panic of the storage
/// library on a damaged file ends this one table, not the command.
fn rows(table: &Path) -> Result<(Vec<FiledRow>, bool), StoreError> {
    let table = table.to_owned();
    std::thread::spawn(move || {
        let store = Store::open(&table, OpenMode::ReadOnly, None)?;
        Ok((store.filed_rows()?, store.origin_unverified_now()?))
    })
    .join()
    .unwrap_or(Err(StoreError::Corrupt))
}

fn directories(path: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(path).into_iter().flatten().flatten();
    entries
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect()
}
