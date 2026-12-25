//! What an operator's command changes in the key file and its notes, without a Core. Like the
//! engine it replaces the file first and writes the notes then; interrupted in between, the agent is
//! refused until the same command has run again.

use super::*;
use crate::store::directory::TrustedDirectory;

/// Why there is nothing to change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Fault {
    /// The file is there and cannot be used.
    Unusable,
    /// The file is gone, and notes say that there was one.
    Gone,
}

/// The note of one agent.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Noted {
    No,
    Key(String),
    Unreadable,
}

/// The entry of one agent.
pub(crate) struct Fixed<'a> {
    pub key: &'a str,
    /// An operator gave it; otherwise the engine recorded it.
    pub given: bool,
    pub shared_with: &'a [String],
}

/// The file with its entries, as it is or as it shall be.
pub(crate) struct KeyFile(WorkspaceKeys);

impl KeyFile {
    pub(crate) fn load(base: &Path) -> Result<Self, Fault> {
        let path = base.join(FILE);
        let agents = match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == ErrorKind::NotFound => match any_note(base) {
                Ok(false) => Vec::new(),
                _ => return Err(Fault::Gone),
            },
            _ => read(&path)
                .and_then(|bytes| parse(&bytes))
                .map_err(|_| Fault::Unusable)?,
        };
        Ok(Self::of(base, agents))
    }

    fn of(base: &Path, agents: Vec<Entry>) -> Self {
        Self(WorkspaceKeys {
            base: base.to_owned(),
            digest: [0; 32],
            agents,
        })
    }

    pub(crate) fn noted(&self, agent: &str) -> Noted {
        match noted(&self.0.base, agent) {
            Ok(None) => Noted::No,
            Ok(Some(key)) => Noted::Key(key),
            Err(_) => Noted::Unreadable,
        }
    }

    pub(crate) fn fixed(&self, agent: &str) -> Option<Fixed<'_>> {
        self.0.entry(agent).map(|entry| Fixed {
            key: &entry.workspace_key,
            given: entry.source == Source::Import,
            shared_with: &entry.shared_with,
        })
    }

    /// The agents with this key.
    pub(crate) fn holders(&self, key: &str) -> Vec<&str> {
        self.0
            .agents
            .iter()
            .filter(|entry| entry.workspace_key == key)
            .map(|entry| entry.agent_id.as_str())
            .collect()
    }

    /// The agents the store knows and those with an entry.
    pub(crate) fn known_agents(&self) -> Result<BTreeSet<String>, EngineError> {
        known_agents(&self.0.base, &self.0.agents)
    }

    /// Whether the engine would serve `agent` with these entries. Notes are not asked.
    pub(crate) fn serves<D: Directories + ?Sized>(
        &self,
        directories: &D,
        agent: &str,
    ) -> Result<bool, EngineError> {
        if let Some(entry) = self.0.entry(agent) {
            return match self.0.require_free(directories, entry) {
                Err(error) if refusal(&error).is_some() => Ok(false),
                free => free.map(|()| true),
            };
        }
        let Ok(id) = agent.parse::<AgentId>() else {
            return Ok(true);
        };
        let Some(real) = directory_of(directories, &id)? else {
            return Ok(true);
        };
        let claimed = self.0.is_claimed(&format!("{WORKSPACE_DIR_PREFIX}{real}"));
        Ok(!claimed || self.0.holders_at_home(directories, &real)?)
    }

    /// These entries with `key` for each of `agents`. Who has it already keeps the entry.
    pub(crate) fn with(&self, key: &str, agents: &BTreeSet<String>, now_ms: i64) -> Self {
        let mut entries = self.0.agents.clone();
        entries.retain(|entry| entry.workspace_key == key || !agents.contains(&entry.agent_id));
        for agent in agents {
            if !entries.iter().any(|entry| entry.agent_id == *agent) {
                entries.push(Entry {
                    agent_id: agent.clone(),
                    workspace_key: key.to_owned(),
                    source: Source::Import,
                    recorded_at: u64::try_from(now_ms).unwrap_or(0).clamp(1, MAX_TIME_MS),
                    shared_with: Vec::new(),
                });
            }
        }
        declare_sharing(&mut entries);
        Self::of(&self.0.base, entries)
    }

    /// These entries without that of `agent`; nobody names it any more.
    pub(crate) fn without(&self, agent: &str) -> Self {
        let mut entries = self.0.agents.clone();
        entries.retain(|entry| entry.agent_id != agent);
        declare_sharing(&mut entries);
        Self::of(&self.0.base, entries)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.agents.is_empty()
    }

    pub(crate) fn same_entries(&self, other: &Self) -> bool {
        self.0.agents == other.0.agents
    }

    /// Replace the file, unless it says this already, and then bring the notes of `agents` in line
    /// with it. The caller holds the lock of the file.
    pub(crate) fn store(&self, before: &Self, agents: &BTreeSet<String>) -> Result<(), StoreError> {
        let base = &self.0.base;
        if !self.same_entries(before) {
            let document = Document {
                schema_version: SCHEMA_VERSION,
                agents: self.0.agents.clone(),
            };
            StateFile::store(&base.join(FILE), &document)?;
        }
        #[cfg(test)]
        if STOP_BEFORE_NOTES.get() {
            return Err(StoreError::Unavailable);
        }
        for agent in agents {
            match self.fixed(agent) {
                Some(fixed) => write_note(base, agent, fixed.key)?,
                None if self.noted(agent) != Noted::No => {
                    TrustedDirectory::open(&base.join(NOTES))?
                        .remove_file(&format!("{agent}.json"))?;
                }
                None => {}
            }
        }
        Ok(())
    }
}

/// The key of the directory `agent` works in, if it has one.
pub(crate) fn directory_key<D: Directories + ?Sized>(
    directories: &D,
    agent: &str,
) -> Result<Option<String>, EngineError> {
    let Ok(id) = agent.parse::<AgentId>() else {
        return Ok(None);
    };
    Ok(directory_of(directories, &id)?.map(|real| format!("{WORKSPACE_DIR_PREFIX}{real}")))
}

/// The key a card or journal line is filed under, from what its workspace fields say. The writer of
/// reminders leaves the prefix of a directory key out. `None` for anything that is no workspace.
pub(crate) fn key_of_field(field: &str) -> Option<String> {
    // A store can come from another system, so a Windows path is one everywhere.
    let drive = matches!(field.as_bytes(), [letter, b':', b'\\' | b'/', ..] if letter.is_ascii_alphabetic());
    let key = if drive || field.starts_with(['/', '\\']) {
        format!("{WORKSPACE_DIR_PREFIX}{field}")
    } else if field.starts_with("workspace:v1:") || field.starts_with(WORKSPACE_DIR_PREFIX) {
        field.to_owned()
    } else {
        return None;
    };
    (normalize_workspace_target(&key, "workspace key").as_ref() == Ok(&key)).then_some(key)
}

/// The file and the notes, to be copied before a change.
pub(crate) fn files(base: &Path) -> Vec<PathBuf> {
    let mut files = vec![PathBuf::from(FILE)];
    let notes = fs::read_dir(base.join(NOTES)).into_iter().flatten();
    files.extend(
        notes
            .filter_map(Result::ok)
            .map(|entry| Path::new(NOTES).join(entry.file_name())),
    );
    files.retain(|file| fs::symlink_metadata(base.join(file)).is_ok_and(|kind| kind.is_file()));
    files.sort();
    files
}
