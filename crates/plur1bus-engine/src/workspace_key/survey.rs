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
    capture::{emotion_store::mood_file, retained_work},
    context::{workspace_keys::edit::key_of_field, workspace_pool_key},
    contract::StoreError,
    neo::{
        capture_journal::{pending_work, session_owners},
        merged::Layout,
    },
    ops::workspace_policy::PolicyStore,
    recall::knowledge,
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
    /// What it keeps for single persons outside of the tables.
    pub files: Files,
    /// Conversations that wait for their episode.
    pub waiting: u64,
    /// Unfinished captures, plans and decisions that are bound to this key.
    pub open: u64,
    /// States of sessions.
    pub sessions: u64,
    /// Automatic capture is switched off.
    pub capture_off: bool,
}

impl Counts {
    pub(super) fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// Files an agent keeps for one person each. Their name is made of agent, person and key, so under
/// another key they are not found. What a job derives anew by itself is not counted.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Files {
    /// `_knowledge/…/KNOWLEDGE.md`, which recall reads.
    pub knowledge: u64,
    /// `_reflection/…/persona-voice*.json`: how the agent speaks with the person.
    pub voice: u64,
    /// `_skills/…/skill-proposals.jsonl`.
    pub skills: u64,
    /// `.emotional-state-….json` in the directory of the agent.
    pub mood: u64,
}

impl Files {
    pub(super) fn total(self) -> u64 {
        self.knowledge + self.voice + self.skills + self.mood
    }
}

/// The folders with one folder per person in them, and the files that count there.
const PERSONAL: [(&str, &[&str]); 3] = [
    (knowledge::PRIVATE_ROOT, &["KNOWLEDGE.md"]),
    (
        "_reflection",
        &["persona-voice-direct.json", "persona-voice.json"],
    ),
    ("_skills", &["skill-proposals.jsonl"]),
];
const WAITING: &str = "_post-turn";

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
    /// The persons that cards and journal lines name, by agent.
    owners: BTreeMap<String, BTreeSet<String>>,
    /// Folders with personal files of nobody and no key that is known here.
    pub unassigned: u64,
}

/// The fields of a journal line that count here.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Line {
    #[serde(default)]
    agent_id: String,
    #[serde(default)]
    workspace_key: String,
    #[serde(default)]
    owner_user_id: String,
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
        survey.bound(base, neo);
        survey.policy(base);
        survey
    }

    pub(super) fn counts(&self, agent: &str, key: &str) -> Counts {
        let found = self.found.get(agent).and_then(|keys| keys.get(key));
        found.copied().unwrap_or_default()
    }

    /// Count the personal files of `agent` under each of `keys`. `directory` is where it works.
    pub(super) fn personal(
        &mut self,
        base: &Path,
        agent: &str,
        keys: &BTreeSet<String>,
        directory: Option<&str>,
        assigned: &mut BTreeSet<PathBuf>,
    ) {
        let owners = self.owners.get(agent).cloned().unwrap_or_default();
        for (key, owner) in keys
            .iter()
            .flat_map(|key| owners.iter().map(move |o| (key, o)))
        {
            let Some(name) = knowledge::private_key_of(agent, owner, key) else {
                continue;
            };
            let mut found = [0; PERSONAL.len()];
            for (count, (root, files)) in found.iter_mut().zip(PERSONAL) {
                let folder = base.join(root).join(&name);
                if holds(&folder, files) {
                    *count = 1;
                    assigned.insert(folder);
                }
            }
            let queue = fs::read_dir(base.join(WAITING).join(&name));
            let queue = queue.into_iter().flatten().flatten();
            let waiting = queue.filter(|entry| {
                Path::new(&entry.file_name())
                    .extension()
                    .is_some_and(|kind| kind == "json")
            });
            let waiting = waiting.count() as u64;
            let mood = directory.is_some_and(|directory| {
                let file = mood_file(agent, owner, key, directory);
                file.len() > ".emotional-state-.json".len()
                    && Path::new(directory).join(file).is_file()
            });
            let [knowledge, voice, skills] = found;
            let files = Files {
                knowledge,
                voice,
                skills,
                mood: mood.into(),
            };
            if files.total() + waiting > 0 {
                let counts = self.at(agent, key.clone());
                counts.files.knowledge += files.knowledge;
                counts.files.voice += files.voice;
                counts.files.skills += files.skills;
                counts.files.mood += files.mood;
                counts.waiting += waiting;
            }
        }
    }

    /// What [`Self::personal`] assigned to nobody.
    pub(super) fn rest(&mut self, base: &Path, assigned: &BTreeSet<PathBuf>) {
        for (root, files) in PERSONAL {
            let folders = directories(&base.join(root));
            let others = folders
                .iter()
                .filter(|folder| holds(folder, files) && !assigned.contains(*folder));
            self.unassigned += others.count() as u64;
        }
    }

    fn at(&mut self, agent: &str, key: String) -> &mut Counts {
        let keys = self.found.entry(agent.to_owned()).or_default();
        keys.entry(key).or_default()
    }

    fn names(&mut self, agent: &str, owner: &str) {
        if !owner.is_empty() {
            let owners = self.owners.entry(agent.to_owned()).or_default();
            if !owners.contains(owner) {
                owners.insert(owner.to_owned());
            }
        }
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
            self.names(agent, &row.owner);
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
            self.names(&row.agent, &row.owner);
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
                            self.names(&line.agent_id, &line.owner_user_id);
                            self.at(&line.agent_id, key).journal += 1;
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    /// What is bound to a key without a journal line or a card that says so.
    fn bound(&mut self, base: &Path, neo: &Path) {
        type Count = fn(&mut Counts) -> &mut u64;
        let parts: [(_, Count); 3] = [
            (retained_work(base), |counts| &mut counts.open),
            (pending_work(neo), |counts| &mut counts.open),
            (session_owners(neo), |counts| &mut counts.sessions),
        ];
        for (found, count) in parts {
            let Ok((found, unreadable)) = found else {
                self.unreadable += 1;
                continue;
            };
            self.unreadable += unreadable;
            for (agent, key) in found {
                if let Some(key) = key_of_field(&key) {
                    *count(self.at(&agent, key)) += 1;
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

fn holds(folder: &Path, files: &[&str]) -> bool {
    files.iter().any(|file| folder.join(file).is_file())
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
