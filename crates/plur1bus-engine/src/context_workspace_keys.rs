//! `control/workspace-keys.json`: the workspace key an agent keeps, whatever directory it works in.
//!
//! Without the file, or without an entry in it, an agent's key is its real directory. The engine
//! only reads the file; an operator's command writes it. A file that cannot be trusted refuses
//! every request that needs a workspace. It never means "use the directory": rows would then be
//! stored under another key than the ones the agent already has. Nor does a file that is gone:
//! once this process has met one in a store, its absence there is refused as well.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::{is_safe_agent_id, node_realpath, normalize_workspace_target, WORKSPACE_DIR_PREFIX};
use crate::{
    contract::{AgentId, EngineError, HostServices},
    store::paths::assert_trusted_path,
};

const FILE: &str = "control/workspace-keys.json";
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

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Document {
    #[serde(rename = "schemaVersion")]
    _schema_version: u64,
    agents: Vec<Entry>,
}

/// Where a fixed key comes from.
#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Source {
    /// Found in a store that was taken over.
    Import,
    /// The agent's own key, written down before its directory can change.
    Recorded,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Entry {
    agent_id: String,
    workspace_key: String,
    #[serde(rename = "source")]
    _source: Source,
    recorded_at: u64,
    /// Every other agent with this key. Two entries with one key that do not name each other
    /// make the file unusable.
    #[serde(default)]
    shared_with: Vec<String>,
}

/// By store base and agent: the version of the file whose key for the agent was found free.
type Cleared = HashMap<(PathBuf, String), [u8; 32]>;

/// The file as one request found it.
pub(super) struct WorkspaceKeys {
    base: PathBuf,
    digest: [u8; 32],
    agents: Vec<Entry>,
}

/// How often a request asked for the file, for the cost measurement.
#[cfg(test)]
pub(crate) static LOADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The stores in which this process has met the file, usable or not.
fn met() -> MutexGuard<'static, HashSet<PathBuf>> {
    static MET: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    MET.get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Read the file of this host's store. `None` when there is no file.
pub(super) fn load(host: &dyn HostServices) -> Result<Option<WorkspaceKeys>, EngineError> {
    #[cfg(test)]
    LOADS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let Some(base) = host.store_base() else {
        return Ok(None);
    };
    let path = base.join(FILE);
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return if met().contains(&base) {
                Err(unusable("file-gone"))
            } else {
                Ok(None)
            };
        }
        Ok(_) => {
            let mut met = met();
            if !met.contains(&base) {
                met.insert(base.clone());
            }
        }
        // Reading it says what is wrong.
        Err(_) => {}
    }
    let bytes = read(&path).map_err(unusable)?;
    let agents = parse(&bytes).map_err(unusable)?;
    Ok(Some(WorkspaceKeys {
        base,
        digest: Sha256::digest(&bytes).into(),
        agents,
    }))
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
    let file = options.open(path).map_err(|_| "unreadable")?;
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

impl WorkspaceKeys {
    /// The fixed key of `agent`, once it is known that no other agent works in the directory the
    /// key names. The host is asked for the others once per version of the file. Only the good
    /// answer is kept, and [`Self::require_unclaimed`] keeps it true: an agent that comes into
    /// that directory later is refused before it can store anything. A host that does not
    /// answer leaves the question open, and its failure ends the request.
    pub(super) fn fixed(
        &self,
        host: &dyn HostServices,
        agent: &AgentId,
    ) -> Result<Option<&str>, EngineError> {
        static CLEARED: OnceLock<Mutex<Cleared>> = OnceLock::new();
        let Some(entry) = self
            .agents
            .iter()
            .find(|entry| entry.agent_id == agent.as_str())
        else {
            return Ok(None);
        };
        let cleared = CLEARED.get_or_init(Mutex::default);
        let place = (self.base.clone(), agent.to_string());
        let known = cleared
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&place)
            == Some(&self.digest);
        if !known {
            self.require_free(host, entry)?;
            cleared
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(place, self.digest);
        }
        Ok(Some(&entry.workspace_key))
    }

    fn require_free(&self, host: &dyn HostServices, entry: &Entry) -> Result<(), EngineError> {
        if !entry.workspace_key.starts_with(WORKSPACE_DIR_PREFIX) {
            return Ok(());
        }
        for other in self.known_agents()? {
            if other == entry.agent_id || entry.shared_with.contains(&other) {
                continue;
            }
            let Ok(other) = other.parse::<AgentId>() else {
                continue;
            };
            let Some(directory) = host.workspace_dir(&other)? else {
                continue;
            };
            let named = directory.to_string_lossy();
            // A directory that is gone has no real path; its agent's rows still carry its name.
            let real = node_realpath(&named).unwrap_or_else(|_| named.into_owned());
            if names_directory(&entry.workspace_key, &real) {
                return Err(conflict());
            }
        }
        Ok(())
    }

    /// The agents this store knows: those the file names, and those with a directory of their
    /// own in the store or in one of its namespaces.
    fn known_agents(&self) -> Result<BTreeSet<String>, EngineError> {
        let mut known: BTreeSet<_> = self
            .agents
            .iter()
            .map(|entry| entry.agent_id.clone())
            .collect();
        for name in directories(&self.base)? {
            known.extend(directories(&self.base.join(&name))?);
            known.insert(name);
        }
        Ok(known)
    }

    /// Refuse an agent without an entry whose key is another agent's fixed key.
    pub(super) fn require_unclaimed(&self, agent: &AgentId, key: &str) -> Result<(), EngineError> {
        let directory = key.strip_prefix(WORKSPACE_DIR_PREFIX);
        let claimed = self.agents.iter().any(|entry| {
            entry.agent_id != agent.as_str()
                && (entry.workspace_key == key
                    || directory.is_some_and(|real| names_directory(&entry.workspace_key, real)))
        });
        if claimed {
            Err(conflict())
        } else {
            Ok(())
        }
    }
}

/// The directories in `path` that can be an agent's: links and the engine's own are left out.
fn directories(path: &Path) -> Result<Vec<String>, EngineError> {
    let failed = |_| unusable("store-not-listed");
    let mut names = Vec::new();
    for entry in fs::read_dir(path).map_err(failed)? {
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

#[cfg(test)]
#[path = "context_workspace_keys_tests.rs"]
mod tests;
