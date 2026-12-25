//! `control/workspace-keys.json`: the workspace key an agent keeps, whatever directory it works in.
//!
//! Without the file, or without an entry in it, an agent's key is its real directory. The engine
//! writes that key down once ([`record`]), so that a later move does not change it; a key that
//! came with a store that was taken over is written by an operator's command. A file that cannot
//! be trusted refuses every request that needs a workspace. It never means "use the directory":
//! rows would then be stored under another key than the ones the agent already has. Nor does a
//! file that is gone. Each recorded agent has a note of its key beside the file, in
//! `_workspace-keys/`, and a note without its entry says that there was one.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{is_safe_agent_id, node_realpath, normalize_workspace_target, WORKSPACE_DIR_PREFIX};

#[path = "context_workspace_keys_edit.rs"]
pub(crate) mod edit;

use crate::{
    contract::{AgentId, Cancel, EngineError, HostServices, StoreError},
    store::{atomic_write::open_replaced, paths::assert_trusted_path, state_file::StateFile},
};

const FILE: &str = "control/workspace-keys.json";
/// One note per recorded agent, apart from `control/` so that the two are not lost together.
const NOTES: &str = "_workspace-keys";
const SCHEMA_VERSION: u64 = 1;
const MAX_BYTES: u64 = 1024 * 1024;
/// The latest recording time the file may name, as in the other control files.
const MAX_TIME_MS: u64 = 1_000_000_000_000_000;

/// The file is there and cannot be used.
pub(crate) const UNUSABLE: &str = "workspace-keys-unusable";
/// The key this request would use belongs to another agent as well.
pub(crate) const CONFLICT: &str = "workspace-key-conflict";

/// The fixed text of a refusal by the key file, if `error` is one. It holds until an operator
/// repairs the file, so retained work waits for that as it waits for the end of a maintenance.
pub(crate) fn refusal(error: &EngineError) -> Option<&'static str> {
    match error {
        EngineError::NotAvailable { reason } => {
            [UNUSABLE, CONFLICT].into_iter().find(|text| text == reason)
        }
        _ => None,
    }
}

fn refuse(reason: &'static str) -> EngineError {
    EngineError::NotAvailable {
        reason: reason.to_owned(),
    }
}

/// Report the category and refuse. Neither the path nor an agent is named.
fn unusable(category: &'static str) -> EngineError {
    crate::rpc::diagnostics::degraded("workspace-keys", category);
    refuse(UNUSABLE)
}

fn conflict() -> EngineError {
    crate::rpc::diagnostics::degraded("workspace-keys", "key-of-another-agent");
    refuse(CONFLICT)
}

#[derive(Deserialize)]
struct Version {
    #[serde(rename = "schemaVersion")]
    schema_version: u64,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Document {
    schema_version: u64,
    agents: Vec<Entry>,
}

/// The key of one agent as the engine last saw it in the file.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Note {
    schema_version: u64,
    agent_id: String,
    workspace_key: String,
}

/// Who says where an agent works: the host of a running engine, or, without a Core, the layout of
/// the Harness home.
pub(crate) trait Directories {
    fn directory(&self, agent: &AgentId) -> Result<Option<PathBuf>, EngineError>;
}

impl<T: HostServices + ?Sized> Directories for T {
    fn directory(&self, agent: &AgentId) -> Result<Option<PathBuf>, EngineError> {
        Ok(self.workspace_dir(agent)?)
    }
}

/// Has the key of an agent written down before the first thing that carries it.
pub(crate) trait KeyGate: Send + Sync {
    /// Wait until the key of `agent` is written down or will not be, two seconds at most and never
    /// longer than half of what `cancel` leaves. Only the first write of an agent in this process
    /// waits; every later one looks into memory and reads no file.
    fn before_write(&self, agent: &AgentId, cancel: &Cancel);
    /// [`Self::before_write`] for a change of what the store holds. Without a store there is nothing
    /// to change, and none is made for the key alone.
    fn before_change(&self, agent: &AgentId, cancel: &Cancel);
}

/// Where a fixed key comes from.
#[derive(Clone, Copy, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Source {
    /// Found in a store that was taken over.
    Import,
    /// The agent's own key, written down before its directory can change.
    Recorded,
}

#[derive(Clone, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Entry {
    agent_id: String,
    workspace_key: String,
    source: Source,
    recorded_at: u64,
    /// Every other agent with this key. Two entries with one key that do not name each other
    /// make the file unusable.
    #[serde(default)]
    shared_with: Vec<String>,
}

/// By store base, agent and key: the version of the file in which the agent may use the key.
type Settled = HashMap<(PathBuf, String, String), [u8; 32]>;

fn settled() -> MutexGuard<'static, Settled> {
    static SETTLED: OnceLock<Mutex<Settled>> = OnceLock::new();
    SETTLED
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// The file as one request found it.
pub(crate) struct WorkspaceKeys {
    base: PathBuf,
    digest: [u8; 32],
    agents: Vec<Entry>,
}

/// How often the file of each store was asked for.
#[cfg(test)]
pub(crate) static LOADS: Mutex<std::collections::BTreeMap<PathBuf, usize>> =
    Mutex::new(std::collections::BTreeMap::new());

/// The stores in which this process has met the file, usable or not.
fn met() -> MutexGuard<'static, HashSet<PathBuf>> {
    static MET: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    MET.get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Treat the store at `base` as one that this process has never seen, as a restart does.
#[cfg(test)]
pub(crate) fn forget_store(base: &Path) {
    met().remove(base);
    unmarked().remove(base);
}

/// The stores this process has found without a file and without a note.
fn unmarked() -> MutexGuard<'static, HashSet<PathBuf>> {
    static UNMARKED: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    UNMARKED
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Read the file of this host's store. `None` when there is no file and never was one.
pub(super) fn load(host: &dyn HostServices) -> Result<Option<WorkspaceKeys>, EngineError> {
    match host.store_base() {
        Some(base) => load_at(base),
        None => Ok(None),
    }
}

fn load_at(base: PathBuf) -> Result<Option<WorkspaceKeys>, EngineError> {
    #[cfg(test)]
    {
        let mut loads = LOADS.lock().unwrap_or_else(PoisonError::into_inner);
        *loads.entry(base.clone()).or_default() += 1;
    }
    let path = base.join(FILE);
    let mut found = fs::symlink_metadata(&path);
    if is_missing(&found) {
        #[cfg(test)]
        if let Some(meanwhile) = AFTER_MISSING.take() {
            meanwhile();
        }
        if !met().contains(&base) {
            if unmarked().contains(&base) {
                return Ok(None);
            }
            if !any_note(&base).map_err(unusable)? {
                unmarked().insert(base);
                return Ok(None);
            }
        }
        // There was a file. Only this process writes while it runs, and it writes the file before
        // anything that says so. So if it was written since the look above, it is there now.
        found = fs::symlink_metadata(&path);
        if is_missing(&found) {
            return Err(unusable("file-gone"));
        }
    }
    // Where it cannot be looked at, reading it says what is wrong.
    if found.is_ok() {
        let mut met = met();
        if !met.contains(&base) {
            met.insert(base.clone());
        }
    }
    let bytes = read(&path).map_err(unusable)?;
    let agents = parse(&bytes).map_err(unusable)?;
    Ok(Some(WorkspaceKeys {
        base,
        digest: Sha256::digest(&bytes).into(),
        agents,
    }))
}

fn is_missing(found: &std::io::Result<fs::Metadata>) -> bool {
    matches!(found, Err(error) if error.kind() == ErrorKind::NotFound)
}

fn any_note(base: &Path) -> Result<bool, &'static str> {
    let entries = match fs::read_dir(base.join(NOTES)) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
        Err(_) => return Err("note-unreadable"),
    };
    for entry in entries {
        let name = entry.map_err(|_| "note-unreadable")?.file_name();
        // What an interrupted write left behind is no note.
        if !name.to_string_lossy().starts_with('.') {
            return Ok(true);
        }
    }
    Ok(false)
}

fn note_path(base: &Path, agent: &str) -> PathBuf {
    base.join(NOTES).join(format!("{agent}.json"))
}

/// The key in the note of `agent`, `None` without a note.
fn noted(base: &Path, agent: &str) -> Result<Option<String>, &'static str> {
    let path = note_path(base, agent);
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        _ => {}
    }
    let bytes = read(&path).map_err(|_| "note-unreadable")?;
    let note: Note = serde_json::from_slice(&bytes).map_err(|_| "note-unreadable")?;
    if note.schema_version != SCHEMA_VERSION || note.agent_id != agent {
        return Err("note-unreadable");
    }
    Ok(Some(note.workspace_key))
}

fn read(path: &Path) -> Result<Vec<u8>, &'static str> {
    assert_trusted_path(path).map_err(|_| "untrusted-file")?;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // No link, and no waiting for the writer of a pipe put in the file's place.
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = open_replaced(|| options.open(path)).map_err(|_| "unreadable")?;
    let metadata = file.metadata().map_err(|_| "unreadable")?;
    if !metadata.is_file() {
        return Err("untrusted-file");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid has no preconditions and does not fail.
        let user = unsafe { libc::geteuid() };
        if metadata.uid() != user || metadata.mode() & 0o077 != 0 {
            return Err("untrusted-file");
        }
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "unreadable")?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("damaged");
    }
    Ok(bytes)
}

fn parse(bytes: &[u8]) -> Result<Vec<Entry>, &'static str> {
    let version: Version = serde_json::from_slice(bytes).map_err(|_| "damaged")?;
    if version.schema_version != SCHEMA_VERSION {
        return Err("unknown-version");
    }
    let agents = serde_json::from_slice::<Document>(bytes)
        .map_err(|_| "damaged")?
        .agents;
    let mut seen = BTreeSet::new();
    for entry in &agents {
        let canonical = normalize_workspace_target(&entry.workspace_key, "workspace key");
        if !is_safe_agent_id(&entry.agent_id)
            || canonical.as_ref() != Ok(&entry.workspace_key)
            || !(1..=MAX_TIME_MS).contains(&entry.recorded_at)
        {
            return Err("damaged");
        }
        if !seen.insert(entry.agent_id.as_str()) {
            return Err("agent-listed-twice");
        }
    }
    for entry in &agents {
        let others: BTreeSet<_> = agents
            .iter()
            .filter(|other| {
                other.workspace_key == entry.workspace_key && other.agent_id != entry.agent_id
            })
            .map(|other| other.agent_id.as_str())
            .collect();
        let named: BTreeSet<_> = entry.shared_with.iter().map(String::as_str).collect();
        if others != named || named.len() != entry.shared_with.len() {
            return Err("sharing-not-declared");
        }
    }
    Ok(agents)
}

/// Whether `key` names the real directory `directory`. The spelling may differ where the file
/// system does not tell the two apart, so the key's path is resolved here and not believed.
pub(super) fn names_directory(key: &str, directory: &str) -> bool {
    key.strip_prefix(WORKSPACE_DIR_PREFIX).is_some_and(|path| {
        path == directory || node_realpath(path).is_ok_and(|real| real == directory)
    })
}

/// The real directory `agent` works in. One that is gone has no real path and keeps its name,
/// because its agent's rows still carry it. `None` when the host knows no directory.
fn directory_of<D: Directories + ?Sized>(
    host: &D,
    agent: &AgentId,
) -> Result<Option<String>, EngineError> {
    Ok(host
        .directory(agent)?
        .filter(|directory| !directory.as_os_str().is_empty())
        .map(|directory| {
            let named = directory.to_string_lossy();
            node_realpath(&named).unwrap_or_else(|_| named.into_owned())
        }))
}

impl WorkspaceKeys {
    fn entry(&self, agent: &str) -> Option<&Entry> {
        self.agents.iter().find(|entry| entry.agent_id == agent)
    }

    fn is_settled(&self, agent: &AgentId, key: &str) -> bool {
        let place = (self.base.clone(), agent.to_string(), key.to_owned());
        settled().get(&place) == Some(&self.digest)
    }

    fn settle(&self, agent: &AgentId, key: &str) {
        let place = (self.base.clone(), agent.to_string(), key.to_owned());
        settled().insert(place, self.digest);
    }

    /// The fixed key of `agent`, once it is known that it agrees with the agent's note and that
    /// no other agent has a claim to the directory it names. The host is asked for the others
    /// once per version of the file. Only the good answer is kept, and
    /// [`Self::require_unclaimed`] keeps it true: an agent that comes into that directory later
    /// is refused before it can store anything. A host that does not answer leaves the question
    /// open, and its failure ends the request.
    pub(super) fn fixed(
        &self,
        host: &dyn HostServices,
        agent: &AgentId,
    ) -> Result<Option<&str>, EngineError> {
        let Some(entry) = self.entry(agent) else {
            return Ok(None);
        };
        if !self.is_settled(agent, &entry.workspace_key) {
            self.require_note(entry.agent_id.as_str(), Some(&entry.workspace_key))?;
            self.require_free(host, entry)?;
            self.settle(agent, &entry.workspace_key);
        }
        Ok(Some(&entry.workspace_key))
    }

    fn require_note(&self, agent: &str, key: Option<&str>) -> Result<(), EngineError> {
        match (noted(&self.base, agent).map_err(unusable)?, key) {
            (None, _) => Ok(()),
            (Some(noted), Some(key)) if noted == key => Ok(()),
            (Some(_), Some(_)) => Err(unusable("entry-changed")),
            (Some(_), None) => Err(unusable("entry-gone")),
        }
    }

    fn require_free<D: Directories + ?Sized>(
        &self,
        host: &D,
        entry: &Entry,
    ) -> Result<(), EngineError> {
        if !entry.workspace_key.starts_with(WORKSPACE_DIR_PREFIX) {
            return Ok(());
        }
        for other in known_agents(&self.base, &self.agents)? {
            if other == entry.agent_id || entry.shared_with.contains(&other) {
                continue;
            }
            // An agent whose own key was recorded has stored under that key only: it had no
            // other when it was recorded, and has used it since.
            if self
                .entry(&other)
                .is_some_and(|other| other.source == Source::Recorded)
            {
                continue;
            }
            let Ok(other) = other.parse::<AgentId>() else {
                continue;
            };
            let Some(real) = directory_of(host, &other)? else {
                continue;
            };
            if names_directory(&entry.workspace_key, &real) && !self.holders_at_home(host, &real)? {
                return Err(conflict());
            }
        }
        Ok(())
    }

    /// Whether everyone whose fixed key names the directory `real` works in it at this moment and
    /// had the key recorded there. They share the directory then, as agents without a file do,
    /// and whoever works there with them shares it too. A key that an operator gave is different:
    /// only the operator can say who shares it.
    fn holders_at_home<D: Directories + ?Sized>(
        &self,
        host: &D,
        real: &str,
    ) -> Result<bool, EngineError> {
        for entry in &self.agents {
            if !names_directory(&entry.workspace_key, real) {
                continue;
            }
            let Ok(holder) = entry.agent_id.parse::<AgentId>() else {
                return Ok(false);
            };
            if entry.source != Source::Recorded
                || directory_of(host, &holder)?.as_deref() != Some(real)
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Refuse an agent without an entry whose key is another agent's fixed key, unless they work
    /// in that directory together (`at_home`: the key is this agent's real directory). Refuse
    /// it, too, when its note says that it had an entry.
    pub(super) fn require_unclaimed(
        &self,
        host: &dyn HostServices,
        agent: &AgentId,
        key: &str,
        at_home: bool,
    ) -> Result<(), EngineError> {
        if self.is_settled(agent, key) {
            return Ok(());
        }
        if let Some(noted) = noted(&self.base, agent).map_err(unusable)? {
            // The entry is gone, or the engine wrote entry and note after this file was read.
            let now = load_at(self.base.clone())?;
            let written = match &now {
                Some(now) if noted == key => now.fixed(host, agent)?,
                _ => None,
            };
            return match written {
                Some(_) => Ok(()),
                None => Err(unusable("entry-gone")),
            };
        }
        let directory = key.strip_prefix(WORKSPACE_DIR_PREFIX);
        if self.is_claimed(key) {
            match directory.filter(|_| at_home) {
                Some(real) if self.holders_at_home(host, real)? => {}
                _ => return Err(conflict()),
            }
        }
        self.settle(agent, key);
        Ok(())
    }

    /// Whether an entry has this key, or one that names the same directory.
    fn is_claimed(&self, key: &str) -> bool {
        let directory = key.strip_prefix(WORKSPACE_DIR_PREFIX);
        self.agents.iter().any(|entry| {
            entry.workspace_key == key
                || directory.is_some_and(|real| names_directory(&entry.workspace_key, real))
        })
    }
}

/// Let every entry name all others with its key.
fn declare_sharing(agents: &mut [Entry]) {
    let held: Vec<_> = agents
        .iter()
        .map(|entry| (entry.workspace_key.clone(), entry.agent_id.clone()))
        .collect();
    for entry in agents {
        entry.shared_with = held
            .iter()
            .filter(|(key, agent)| *key == entry.workspace_key && *agent != entry.agent_id)
            .map(|(_, agent)| agent.clone())
            .collect();
    }
}

/// The agents a store knows: those the file names, and those with a directory of their own in
/// the store or in one of its namespaces.
fn known_agents(base: &Path, entries: &[Entry]) -> Result<BTreeSet<String>, EngineError> {
    let mut known: BTreeSet<_> = entries.iter().map(|entry| entry.agent_id.clone()).collect();
    for name in directories(base)? {
        known.extend(directories(&base.join(&name))?);
        known.insert(name);
    }
    Ok(known)
}

/// The directories in `path` that can be an agent's: links and the engine's own are left out.
fn directories(path: &Path) -> Result<Vec<String>, EngineError> {
    let failed = |_| unusable("store-not-listed");
    let entries = match fs::read_dir(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries.map_err(failed)?,
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(failed)?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if is_safe_agent_id(&name)
            && !name.starts_with('_')
            && name != "control"
            && entry.file_type().map_err(failed)?.is_dir()
        {
            names.push(name);
        }
    }
    Ok(names)
}

/// What is left to write down for one agent.
#[derive(Debug, PartialEq)]
pub(crate) enum Standing {
    /// It has an entry. `directory` is the key of the directory it works in now.
    Recorded {
        /// The fixed key.
        key: String,
        /// The key its directory would give it.
        directory: String,
        /// The agents that have an entry.
        recorded: Vec<String>,
    },
    /// Nobody has a claim to its directory but the agents that work in it.
    Open {
        /// The key of the directory.
        key: String,
        /// The agent and the known ones without an entry that work there with it, sorted.
        members: Vec<String>,
        /// The agents that have an entry.
        recorded: Vec<String>,
    },
    /// Nothing can be written: it has no directory, or its requests are refused.
    Closed,
}

/// Look at the file, the store and the host as they are now.
pub(crate) fn standing(
    host: &dyn HostServices,
    base: &Path,
    agent: &AgentId,
) -> Result<Standing, EngineError> {
    let Some(real) = directory_of(host, agent)? else {
        return Ok(Standing::Closed);
    };
    let directory = format!("{WORKSPACE_DIR_PREFIX}{real}");
    let keys = load_at(base.to_owned())?;
    let entries = keys.as_ref().map_or(&[][..], |keys| &keys.agents);
    let recorded: Vec<_> = entries.iter().map(|entry| entry.agent_id.clone()).collect();
    if let Some(entry) = entries
        .iter()
        .find(|entry| entry.agent_id == agent.as_str())
    {
        return Ok(Standing::Recorded {
            key: entry.workspace_key.clone(),
            directory,
            recorded,
        });
    }
    if let Some(keys) = &keys {
        keys.require_note(agent, None)?;
        if !keys.holders_at_home(host, &real)? {
            return Ok(Standing::Closed);
        }
    }
    let mut members = BTreeSet::from([agent.to_string()]);
    for other in known_agents(base, entries)? {
        if entries.iter().any(|entry| entry.agent_id == other) {
            continue;
        }
        let Ok(id) = other.parse::<AgentId>() else {
            continue;
        };
        if directory_of(host, &id)?.as_deref() == Some(real.as_str()) {
            members.insert(other);
        }
    }
    Ok(Standing::Open {
        key: directory,
        members: members.into_iter().collect(),
        recorded,
    })
}

/// Whether work that was begun under `key` has to wait until somebody says which key `agent` keeps:
/// it works in another directory now, and nothing is written down for it.
pub(crate) fn undecided(
    host: &dyn HostServices,
    agent: &AgentId,
    key: &str,
) -> Result<bool, EngineError> {
    if !key.starts_with(WORKSPACE_DIR_PREFIX) {
        return Ok(false);
    }
    if load(host)?.is_some_and(|keys| keys.entry(agent.as_str()).is_some()) {
        return Ok(false);
    }
    Ok(directory_of(host, agent)?.is_some_and(|real| !names_directory(key, &real)))
}

/// Whether [`undecided`] could be true of such work, without a question to the host: nothing is
/// written down for `agent`. A file that cannot be used is no answer.
pub(crate) fn unrecorded(host: &dyn HostServices, agent: &AgentId, key: &str) -> bool {
    key.starts_with(WORKSPACE_DIR_PREFIX)
        && load(host).is_ok_and(|keys| keys.is_none_or(|keys| keys.entry(agent.as_str()).is_none()))
}

/// Write `key` down for `members`, in one replacement of the file: with those who hold the key
/// already, each names all the others. Then write the notes. The caller holds the lock of the
/// file and has just looked at [`standing`].
pub(crate) fn record(
    base: &Path,
    key: &str,
    members: &[String],
    now_ms: i64,
) -> Result<(), EngineError> {
    let mut agents = load_at(base.to_owned())?.map_or_else(Vec::new, |keys| keys.agents);
    let recorded_at = u64::try_from(now_ms).unwrap_or(0).clamp(1, MAX_TIME_MS);
    agents.extend(members.iter().map(|agent| Entry {
        agent_id: agent.clone(),
        workspace_key: key.to_owned(),
        source: Source::Recorded,
        recorded_at,
        shared_with: Vec::new(),
    }));
    declare_sharing(&mut agents);
    let document = Document {
        schema_version: SCHEMA_VERSION,
        agents,
    };
    StateFile::store(&base.join(FILE), &document)?;
    met().insert(base.to_owned());
    #[cfg(test)]
    if STOP_BEFORE_NOTES.get() {
        return Ok(());
    }
    for agent in members {
        write_note(base, agent, key)?;
    }
    Ok(())
}

/// Write the note of an agent with an entry that has none: after an interruption between the
/// two, or after somebody else wrote the entry. The caller holds the lock of the file.
pub(crate) fn complete_note(base: &Path, agent: &str) -> Result<(), EngineError> {
    let Some(keys) = load_at(base.to_owned())? else {
        return Ok(());
    };
    match keys.entry(agent) {
        Some(entry) if noted(base, agent).map_err(unusable)?.is_none() => {
            Ok(write_note(base, agent, &entry.workspace_key)?)
        }
        _ => Ok(()),
    }
}

/// Whether `agent` has a note. One that cannot be read counts.
pub(crate) fn has_note(base: &Path, agent: &str) -> bool {
    !matches!(noted(base, agent), Ok(None))
}

fn write_note(base: &Path, agent: &str, key: &str) -> Result<(), StoreError> {
    let note = Note {
        schema_version: SCHEMA_VERSION,
        agent_id: agent.to_owned(),
        workspace_key: key.to_owned(),
    };
    StateFile::store(&note_path(base, agent), &note)
}

#[cfg(test)]
thread_local! {
    /// Runs once in [`load_at`] on this thread, after it has found no file.
    pub(crate) static AFTER_MISSING: std::cell::Cell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::Cell::new(None) };
    /// End [`record`] and an operator's command on this thread between the file and the notes.
    pub(crate) static STOP_BEFORE_NOTES: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
}

#[cfg(test)]
#[path = "context_workspace_keys_tests.rs"]
mod tests;
