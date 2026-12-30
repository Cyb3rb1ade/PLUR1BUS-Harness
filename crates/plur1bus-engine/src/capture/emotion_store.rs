//! Authenticated workspace mood state. Node's ownerless restoration is not authority (RE-D51).
use super::{
    emotion_json::{entries, num, numeric, object, string, text},
    emotion_state::{format_mood_file, EmotionalState},
    wal::kernel_lock,
};
use crate::{
    context::RequestContext,
    contract::{AgentContext, Cancel, EngineError, HostServices, Principal, StoreError},
    store::{atomic_write::atomic_write, directory::TrustedDirectory, state_file::StateFile},
    text::{
        js::JsString,
        json::{parse_json, write_json, TolerantJsonValue as Json},
    },
};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::Read,
    path::Path,
    sync::{Arc, Mutex},
};

/// The one file of a directory that persons without a local identity share, and that the Node engine writes.
const STATE: &str = ".emotional-state.json";
const PERSONAL: &str = ".emotional-state-";
const DISPLAY: &str = ".current-mood.txt";
const MAX_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Clone, PartialEq, Eq, Hash)]
struct Binding {
    agent: String,
    workspace: String,
    owner: String,
    /// The real directory, which is the key as long as none is fixed. With a fixed key the file goes
    /// where the directory of the agent goes, so neither its name nor its owner holds the path.
    directory: Option<String>,
}
impl Binding {
    fn json(&self) -> Json {
        let version = if self.directory.is_some() { 1. } else { 2. };
        let mut fields = vec![
            ("version", num(version)),
            ("agentId", string(&self.agent)),
            ("workspaceIdentity", string(&self.workspace)),
            ("ownerUserId", string(&self.owner)),
        ];
        fields.extend(self.directory.iter().map(|it| ("directory", string(it))));
        object(fields)
    }
    fn at(&self, directory: Option<String>) -> Self {
        Self {
            directory,
            ..self.clone()
        }
    }
    /// The binding a record with this owner was written under, if it is of the same agent, person and
    /// key. A fixed key proves that alone; without one the directory has to be the same as well.
    fn wrote(&self, ownership: &Json) -> Option<Self> {
        let directory = exact(ownership, "directory").ok().and_then(text);
        let same = self.directory.is_none() || directory.is_none() || directory == self.directory;
        let writer = self.at(directory);
        (same && *ownership == writer.json()).then_some(writer)
    }

    fn files(&self) -> (String, String) {
        if !self.owner.starts_with("user:v2:") {
            return (STATE.into(), DISPLAY.into());
        }
        let key = format!("{:x}", Sha256::digest(write_json(&self.json()).as_bytes()));
        (
            format!("{PERSONAL}{key}.json"),
            format!(".current-mood-{key}.txt"),
        )
    }
}
/// Whether `directory` holds a mood of `agent` towards `owner` under this key, in the file of a fixed
/// key or in one from before.
pub(crate) fn mood_is_kept(agent: &str, owner: &str, workspace: &str, directory: &Path) -> bool {
    let binding = Binding {
        agent: agent.to_owned(),
        workspace: workspace.to_owned(),
        owner: owner.to_owned(),
        directory: None,
    };
    let (name, _) = binding.files();
    let earlier = || {
        let directory = TrustedDirectory::open(directory)?;
        earlier(&directory, &binding, &name).map(|found| found.record.is_some())
    };
    name != STATE && (directory.join(&name).is_file() || earlier().unwrap_or(false))
}

struct Cached {
    disk: Option<String>,
    state: EmotionalState,
}
/// Result after the authoritative JSON is durable. A failed derived display is explicitly partial.
pub struct MoodCommit<T> {
    /// Caller computation performed against the committed state.
    pub value: T,
    /// Whether the optional human-readable companion was also published successfully.
    pub display_written: bool,
}
/// A host-owned pool. Every call rebuilds request authority; no caller may select a file path.
pub struct MoodStore {
    host: Arc<dyn HostServices>,
    options: Json,
    cache: Mutex<HashMap<Binding, Cached>>,
}
impl MoodStore {
    /// Own one configuration snapshot; changing temperament creates a fresh pool.
    pub fn new(host: Arc<dyn HostServices>, options: Json) -> Result<Self, EngineError> {
        EmotionalState::new(&options, host.now_ms())?;
        Ok(Self {
            host,
            options,
            cache: Mutex::new(HashMap::new()),
        })
    }
    fn bind(
        &self,
        principal: &Principal,
        agent: &AgentContext,
    ) -> Result<(Binding, TrustedDirectory), EngineError> {
        let first = self
            .host
            .workspace_dir(&principal.agent_id)?
            .ok_or(StoreError::InvalidInput)?;
        let (ctx, fixed) = RequestContext::build_with_fixed(principal, agent, self.host.as_ref())?;
        let second = self.host.workspace_dir(&principal.agent_id)?;
        if second.as_ref() != Some(&first) || ctx.workspace_key.is_empty() {
            return Err(StoreError::InvalidInput.into());
        }
        let directory = TrustedDirectory::open_in_step(&first)?;
        let physical = directory.path().to_str().ok_or(StoreError::InvalidInput)?;
        let binding = Binding {
            agent: ctx.agent_id.to_string(),
            workspace: ctx.workspace_key,
            owner: ctx.owner_user_id,
            directory: (!fixed).then(|| physical.to_owned()),
        };
        Ok((binding, directory))
    }
    fn state(
        &self,
        cache: &HashMap<Binding, Cached>,
        binding: &Binding,
        record: Option<&Json>,
        now: i64,
    ) -> Result<EmotionalState, EngineError> {
        let disk = record.map(write_json);
        if let Some(previous) = cache.get(binding).filter(|v| v.disk == disk) {
            return Ok(previous.state.clone());
        }
        let mut state = EmotionalState::new(&self.options, now)?;
        if record.is_some() && !state.hydrate_once(record, now)? {
            return Err(StoreError::Corrupt.into());
        }
        Ok(state)
    }
    /// Read-only decay/projection. No state, directory or lease file is created.
    pub fn read<T>(
        &self,
        p: &Principal,
        a: &AgentContext,
        cancel: &Cancel,
        project: impl FnOnce(&mut EmotionalState, i64) -> Result<T, EngineError>,
    ) -> Result<T, EngineError> {
        cancel.check()?;
        let (binding, directory) = self.bind(p, a)?;
        let cache = self.cache.lock().map_err(|_| StoreError::Corrupt)?;
        let (state_file, _) = binding.files();
        let record = load_bound(&directory, &binding, &state_file)?.record;
        let now = self.host.now_ms();
        let mut state = self.state(&cache, &binding, record.as_ref(), now)?;
        let result = project(&mut state, now)?;
        directory.assert_in_step()?;
        cancel.check()?;
        Ok(result)
    }
    /// Serialize updates across processes, reread ownership, then fsync JSON before publishing display.
    /// Failed work never changes the cache. After the JSON commit cancellation cannot undo that commit.
    pub fn update<T>(
        &self,
        p: &Principal,
        a: &AgentContext,
        cancel: &Cancel,
        update: impl FnOnce(&mut EmotionalState, i64) -> Result<T, EngineError>,
    ) -> Result<MoodCommit<T>, EngineError> {
        let (value, prepared) = self.prepare(p, a, cancel, update)?;
        let display_written = self.commit(prepared, cancel)?;
        Ok(MoodCommit {
            value,
            display_written,
        })
    }
    /// The same update with its durable commit handed back: the caller may use the computed
    /// value while [`PendingMood::commit`] writes. The pending value keeps the writer lease,
    /// so no other writer starts from the state this update was computed from; nothing is
    /// written and the cache is unchanged until the commit succeeds.
    pub fn update_deferred<T>(
        self: &Arc<Self>,
        p: &Principal,
        a: &AgentContext,
        cancel: &Cancel,
        update: impl FnOnce(&mut EmotionalState, i64) -> Result<T, EngineError>,
    ) -> Result<(T, PendingMood), EngineError> {
        let (value, prepared) = self.prepare(p, a, cancel, update)?;
        Ok((
            value,
            PendingMood {
                store: self.clone(),
                prepared,
            },
        ))
    }
    /// Everything before the first write: authority, lease, the reread state and the update.
    fn prepare<T>(
        &self,
        p: &Principal,
        a: &AgentContext,
        cancel: &Cancel,
        update: impl FnOnce(&mut EmotionalState, i64) -> Result<T, EngineError>,
    ) -> Result<(T, Prepared), EngineError> {
        cancel.check()?;
        let (binding, directory) = self.bind(p, a)?;
        let (state_file, display_file) = binding.files();
        // Reject foreign/corrupt state before even creating lock metadata.
        load_bound(&directory, &binding, &state_file)?;
        let locks = directory.create_child(".mood-leases")?;
        let lease_key = if state_file == STATE {
            "state"
        } else {
            &state_file
        };
        // The kernel lease, not the cache lock, excludes every other writer of this state,
        // in this process and in others, until the prepared update is committed or dropped.
        let lease = kernel_lock::acquire(&locks, lease_key, cancel, &mut || {})?;
        let existing = load(&directory, &binding, &state_file)?;
        let display_owned = display_matches(&directory, &binding, &display_file, existing.as_ref());
        let Found { record, left } = bound_or_legacy(existing, &directory, &binding, &state_file)?;
        let now = self.host.now_ms();
        let mut state = {
            let cache = self.cache.lock().map_err(|_| StoreError::Corrupt)?;
            self.state(&cache, &binding, record.as_ref(), now)?
        };
        let value = update(&mut state, now)?;
        let mood = state.describe(now)?;
        let mut fields = entries(&mood);
        fields.extend([
            ("agentId".into(), string(&binding.agent)),
            ("ts".into(), num(now as f64)),
            ("state".into(), state.serialize_state(now)?),
            ("ownership".into(), binding.json()),
        ]);
        let record = object(fields);
        // Match the reader bound so an acknowledged state can always be reopened.
        if write_json(&record).len() as u64 + 1 > MAX_BYTES {
            return Err(StoreError::InvalidInput.into());
        }
        let display = format_mood_file(&mood, &binding.agent, now)?;
        Ok((
            value,
            Prepared {
                binding,
                directory,
                locks,
                lease,
                state,
                record,
                display,
                display_owned,
                state_file,
                display_file,
                left,
            },
        ))
    }
    /// Fsync the authoritative JSON, remember it, then publish the display companion.
    fn commit(&self, prepared: Prepared, cancel: &Cancel) -> Result<bool, EngineError> {
        let Prepared {
            binding,
            directory,
            locks,
            lease,
            state,
            record,
            display,
            display_owned,
            state_file,
            display_file,
            left,
        } = prepared;
        lease.check(&locks)?;
        directory.assert_unchanged()?;
        cancel.check()?;
        StateFile::<Json>::store(&directory.path().join(&state_file), &record)?;
        directory.assert_unchanged()?;
        // From now on the new file is there, so this is said once.
        for reason in left {
            crate::rpc::diagnostics::degraded("mood", reason);
        }
        // A poisoned cache only loses the shortcut: the next call rereads the committed file.
        if let Ok(mut cache) = self.cache.lock() {
            cache.insert(
                binding,
                Cached {
                    disk: Some(write_json(&record)),
                    state,
                },
            );
        }
        // JSON is authoritative. Companion failure does not misreport a durable update as rolled back.
        let display_path = directory.path().join(display_file);
        Ok(display_owned
            && directory.assert_unchanged().is_ok()
            && crate::store::paths::assert_trusted_path(&display_path).is_ok()
            && atomic_write(&display_path, display.as_bytes()).is_ok()
            && directory.assert_unchanged().is_ok())
    }
}
/// A computed update and everything its commit needs; the lease is held until it is dropped.
struct Prepared {
    binding: Binding,
    directory: TrustedDirectory,
    locks: TrustedDirectory,
    lease: kernel_lock::KernelLease,
    state: EmotionalState,
    record: Json,
    display: String,
    display_owned: bool,
    state_file: String,
    display_file: String,
    left: Vec<&'static str>,
}
/// A mood update that is computed but not yet durable ([`MoodStore::update_deferred`]).
/// Dropping it without a commit leaves file and cache as they were.
pub struct PendingMood {
    store: Arc<MoodStore>,
    prepared: Prepared,
}
impl PendingMood {
    /// Make the update durable. `Ok` carries whether the display companion was published too.
    pub fn commit(self, cancel: &Cancel) -> Result<bool, EngineError> {
        self.store.commit(self.prepared, cancel)
    }
}
fn exact<'a>(value: &'a Json, key: &str) -> Result<&'a Json, StoreError> {
    let Json::Object(fields) = value else {
        return Err(StoreError::Corrupt);
    };
    let mut matches = fields
        .iter()
        .filter(|(name, _)| name == &JsString::from(key));
    let field = matches.next().ok_or(StoreError::Corrupt)?;
    if matches.next().is_some() {
        return Err(StoreError::Corrupt);
    }
    Ok(&field.1)
}
fn display_matches(
    directory: &TrustedDirectory,
    binding: &Binding,
    name: &str,
    record: Option<&Json>,
) -> bool {
    let file = match directory.open_file(name) {
        Ok(file) => file,
        Err(StoreError::Io {
            kind: std::io::ErrorKind::NotFound,
        }) => return true,
        Err(_) => return false,
    };
    let Some(record) = record else {
        return false;
    };
    let Ok(Json::Number(timestamp)) = exact(record, "ts") else {
        return false;
    };
    let Ok(timestamp) = timestamp.parse::<i64>() else {
        return false;
    };
    let Ok(expected) = format_mood_file(record, &binding.agent, timestamp) else {
        return false;
    };
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes).is_ok() && bytes == expected.as_bytes()
}
fn load_bound(
    directory: &TrustedDirectory,
    binding: &Binding,
    name: &str,
) -> Result<Found, StoreError> {
    let record = load(directory, binding, name)?;
    bound_or_legacy(record, directory, binding, name)
}

/// What a mood goes on from, and why other files from before stay behind.
struct Found {
    record: Option<Json>,
    left: Vec<&'static str>,
}
impl From<Option<Json>> for Found {
    fn from(record: Option<Json>) -> Self {
        let left = Vec::new();
        Self { record, left }
    }
}

fn bound_or_legacy(
    record: Option<Json>,
    directory: &TrustedDirectory,
    binding: &Binding,
    name: &str,
) -> Result<Found, StoreError> {
    if record.is_some() || name == STATE {
        return Ok(record.into());
    }
    if binding.directory.is_none() {
        return earlier(directory, binding, name);
    }
    // Adopt only an exactly matching legacy record. The shared file and any foreign or
    // malformed legacy state stay untouched when this person starts their own state.
    match load(directory, binding, STATE) {
        Ok(legacy) => Ok(legacy.into()),
        Err(StoreError::Corrupt | StoreError::UntrustedPath) => Ok(None.into()),
        Err(error) => Err(error),
    }
}

/// The newest state from before the key was fixed: of the same agent, person and key, whatever directory it
/// names. The time in the state counts, because a copy or a backup sets that of the file anew. Nothing
/// is removed. A file that cannot be read for the moment ends the request; begun anew, the mood would
/// be lost for good.
fn earlier(
    directory: &TrustedDirectory,
    binding: &Binding,
    own: &str,
) -> Result<Found, StoreError> {
    let (mut found, mut unreadable) = (Vec::new(), false);
    for entry in std::fs::read_dir(directory.path())? {
        let Ok(name) = entry?.file_name().into_string() else {
            continue;
        };
        let personal = name.starts_with(PERSONAL) && name.ends_with(".json");
        if name == own || !(personal || name == STATE) {
            continue;
        }
        let record = match read_record(directory, &name) {
            Ok(Some(record)) => record,
            Ok(None) => continue,
            Err(StoreError::Corrupt | StoreError::UntrustedPath) => {
                unreadable = true;
                continue;
            }
            Err(error) => return Err(error),
        };
        // Without an owner it is of the Node engine. With one, a personal file has the name its owner gives it.
        let writer = exact(&record, "ownership").map(|owner| binding.wrote(owner));
        if !matches!(writer, Ok(Some(writer)) if name == STATE || writer.files().0 == name) {
            continue;
        }
        match (check(&record, binding), exact(&record, "ts").map(numeric)) {
            (Ok(()), Ok(Some(at))) => found.push((at, name, record)),
            _ => unreadable = true,
        }
    }
    directory.assert_in_step()?;
    found.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let record = found.pop().map(|newest| newest.2);
    let left = [
        (!found.is_empty()).then_some("earlier-file-left"),
        unreadable.then_some("earlier-file-unreadable"),
    ];
    Ok(Found {
        record,
        left: left.into_iter().flatten().collect(),
    })
}

fn load(
    directory: &TrustedDirectory,
    binding: &Binding,
    name: &str,
) -> Result<Option<Json>, StoreError> {
    let Some(value) = read_record(directory, name)? else {
        return Ok(None);
    };
    check(&value, binding)?;
    directory.assert_in_step()?;
    Ok(Some(value))
}

/// A state of this agent, person and key.
fn check(value: &Json, binding: &Binding) -> Result<(), StoreError> {
    if exact(value, "agentId")? != &string(&binding.agent)
        || binding.wrote(exact(value, "ownership")?).is_none()
    {
        return Err(StoreError::Corrupt);
    }
    match exact(exact(value, "state")?, "current")? {
        Json::Object(_) | Json::Array(_) => Ok(()),
        _ => Err(StoreError::Corrupt),
    }
}

fn read_record(directory: &TrustedDirectory, name: &str) -> Result<Option<Json>, StoreError> {
    let file = match directory.open_file(name) {
        Ok(f) => f,
        Err(StoreError::Io {
            kind: std::io::ErrorKind::NotFound,
        }) => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(StoreError::from)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(StoreError::Corrupt);
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| StoreError::Corrupt)?;
    parse_json(text).map(Some).map_err(|_| StoreError::Corrupt)
}

#[cfg(test)]
#[path = "emotion_move_tests.rs"]
mod move_tests;
