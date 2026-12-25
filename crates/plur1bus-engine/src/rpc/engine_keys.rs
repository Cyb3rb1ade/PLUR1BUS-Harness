//! Writes each agent's workspace key down once, so that a later move of its directory does not
//! change it (`context_workspace_keys.rs`).
//!
//! A thread of its own does it behind the opening of an agent. The first thing that is stored for
//! the agent waits for it, for a short time and once ([`KeyGate`]), so that no backup holds
//! something whose key it does not name. If it takes longer, the agent goes on under the same key,
//! that of its directory. If the store holds something of the agent under another key, the
//! directory has already changed. Then nothing is written, because the new directory is not known
//! to be right.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::json;

use crate::{
    capture::retained_work,
    context::{
        workspace_keys::{self, KeyGate, Standing},
        workspace_pool_key, WORKSPACE_DIR_PREFIX,
    },
    contract::{AgentId, Cancel, EngineError, HostServices, StoreError},
    neo::{
        capture_journal::{pending_work, session_owners},
        merged::Layout,
    },
    ops::workspace_policy::PolicyStore,
    rpc::diagnostics::degraded,
    store::{filter::sql_string, lock::JobLock, OpenMode, Store},
    verify::inventory,
    workspace_key::findings::{self, Finding},
};

const COMPONENT: &str = "workspace-keys";
/// How long the search for earlier keys of one agent may take. Without an answer in this time
/// nothing is written, and the next start searches again.
const SEARCH: Duration = Duration::from_secs(10);
/// How long the first write of an agent waits for its key.
const FIRST_WRITE: Duration = Duration::from_secs(2);
/// A table that cannot be opened and files that cannot be read are tried this often, with a pause.
const TABLE_TRIES: usize = 10;
const FILE_TRIES: usize = 4;
const PAUSE: Duration = Duration::from_millis(50);
/// The directory may change while the search runs; then it starts over, this often.
const ROUNDS: usize = 3;
const LOCK_STALE: Duration = Duration::from_secs(30);

/// What became of one agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    /// Written, or nothing to write.
    Done,
    /// Reported under this category; the next start tries again.
    Reported(&'static str),
    /// The host or the file gave no answer, or the engine closes; the agent's next opening or turn
    /// tries again.
    Later,
}

#[derive(Default)]
struct State {
    waiting: VecDeque<AgentId>,
    /// Agents that are waiting, being looked at, or finished with for this process.
    known: HashSet<String>,
    /// Agents whose writes wait no more: the key is there, will not come, or was waited for.
    decided: HashSet<String>,
    running: bool,
}

struct Inner {
    host: Arc<dyn HostServices>,
    base: PathBuf,
    /// Where the namespaces, generations and shared pools are; mostly `base` itself.
    root: PathBuf,
    neo: PathBuf,
    state: Mutex<State>,
    idle: Condvar,
    /// Something was decided.
    changed: Condvar,
    stop: Cancel,
    /// Held while something is written; `true` once the engine closes.
    closed: Mutex<bool>,
    #[cfg(test)]
    hooks: tests_support::Hooks,
}

pub(super) struct KeyRecorder(Arc<Inner>);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl KeyRecorder {
    pub(super) fn new(
        host: Arc<dyn HostServices>,
        base: PathBuf,
        root: PathBuf,
        neo: PathBuf,
    ) -> Self {
        Self(Arc::new(Inner {
            host,
            base,
            root,
            neo,
            state: Mutex::default(),
            idle: Condvar::new(),
            changed: Condvar::new(),
            stop: Cancel::never(),
            closed: Mutex::new(false),
            #[cfg(test)]
            hooks: tests_support::Hooks::default(),
        }))
    }

    /// Have the key of `agent` written down in the background, once in this process.
    pub(super) fn remember(&self, agent: &AgentId) {
        self.0.remember(agent);
    }

    /// For whoever stores something.
    pub(super) fn gate(&self) -> Arc<dyn KeyGate> {
        Arc::new(Gate(self.0.clone()))
    }

    /// Nothing is written after this returns. A search or a host call that is still running
    /// ends by itself.
    pub(super) fn close(&self) {
        self.0.stop.cancel();
        *lock(&self.0.closed) = true;
    }
}

impl Drop for KeyRecorder {
    fn drop(&mut self) {
        self.close();
    }
}

struct Gate(Arc<Inner>);

impl KeyGate for Gate {
    fn before_change(&self, agent: &AgentId, cancel: &Cancel) {
        let decided = lock(&self.0.state).decided.contains(agent.as_str());
        if !decided && self.0.base.exists() {
            self.before_write(agent, cancel);
        }
    }

    fn before_write(&self, agent: &AgentId, cancel: &Cancel) {
        let inner = &self.0;
        if lock(&inner.state).decided.contains(agent.as_str()) {
            return;
        }
        inner.remember(agent);
        let patience = cancel.remaining().map_or(FIRST_WRITE, |own| own / 2);
        let end = Instant::now() + patience.min(FIRST_WRITE);
        let mut state = lock(&inner.state);
        // An agent that is not known any more is looked at again by its next write.
        while state.known.contains(agent.as_str()) && !state.decided.contains(agent.as_str()) {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() || cancel.is_cancelled() || inner.stop.is_cancelled() {
                state.decided.insert(agent.to_string());
                return;
            }
            state = inner
                .changed
                .wait_timeout(state, left.min(Duration::from_millis(20)))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

impl Inner {
    fn remember(self: &Arc<Self>, agent: &AgentId) {
        let mut state = lock(&self.state);
        if self.stop.is_cancelled() || !state.known.insert(agent.to_string()) {
            return;
        }
        state.waiting.push_back(agent.clone());
        if state.running {
            return;
        }
        let inner = self.clone();
        let started = std::thread::Builder::new()
            .name("workspace-keys".into())
            .spawn(move || inner.work());
        state.running = started.is_ok();
        if !state.running {
            state.waiting.clear();
            state.known.remove(agent.as_str());
        }
    }

    fn work(&self) {
        loop {
            let agent = {
                let mut state = lock(&self.state);
                let next = state.waiting.pop_front();
                if next.is_none() || self.stop.is_cancelled() {
                    state.running = false;
                    self.idle.notify_all();
                    return;
                }
                next
            };
            let Some(agent) = agent else { return };
            #[cfg(test)]
            self.hooks.wait_while_held();
            // A panic must not leave the state saying that somebody works.
            let outcome =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.settle(&agent)))
                    .unwrap_or(Outcome::Reported(findings::NOT_RECORDED));
            {
                let mut state = lock(&self.state);
                if outcome == Outcome::Later {
                    state.known.remove(agent.as_str());
                } else {
                    state.decided.insert(agent.to_string());
                }
            }
            self.changed.notify_all();
            self.note(&agent, outcome);
            #[cfg(test)]
            self.hooks.note_reports();
        }
    }

    /// Nothing of these agents waits any more.
    fn decide(&self, agents: Vec<String>) {
        lock(&self.state).decided.extend(agents);
        self.changed.notify_all();
    }

    fn settle(&self, agent: &AgentId) -> Outcome {
        match self.look(agent) {
            Ok(outcome) => outcome,
            // Said where it was found, and to every request.
            Err(error) if workspace_keys::refusal(&error).is_some() => Outcome::Later,
            Err(EngineError::Host(_) | EngineError::Cancelled(_)) => Outcome::Later,
            // Disk full, read-only or locked: everything goes on as without the file.
            Err(_) => report(findings::NOT_RECORDED),
        }
    }

    /// Leave for `1staid check` what became of `agent`, or take back what was said before. Nothing
    /// depends on it, so a failure is no news of its own.
    fn note(&self, agent: &AgentId, outcome: Outcome) {
        let found = match outcome {
            Outcome::Later => return,
            Outcome::Done if !findings::speaks_of(&self.base, agent.as_str()) => return,
            Outcome::Done => None,
            Outcome::Reported(category) => Some(Finding {
                agent_id: agent.to_string(),
                category: category.to_owned(),
                at: self.host.now_ms(),
            }),
        };
        let agents = [agent.to_string()].into();
        let _ = self.write(
            || Ok(true),
            || Ok(findings::replace(&self.base, &agents, found)?),
        );
    }

    fn look(&self, agent: &AgentId) -> Result<Outcome, EngineError> {
        let mut clean: HashMap<(String, String), ()> = HashMap::new();
        for _ in 0..ROUNDS {
            self.stop.check()?;
            let (key, members) =
                match workspace_keys::standing(self.host.as_ref(), &self.base, agent)? {
                    Standing::Closed => return Ok(Outcome::Done),
                    Standing::Recorded {
                        key,
                        directory,
                        recorded,
                    } => {
                        if !workspace_keys::has_note(&self.base, agent) {
                            self.write(
                                || Ok(true),
                                || workspace_keys::complete_note(&self.base, agent),
                            )?;
                        }
                        // Their keys are safe, whatever the search below finds and how long it takes.
                        self.decide(recorded);
                        return Ok(self.look_under_directory(agent, &key, &directory));
                    }
                    Standing::Open {
                        key,
                        members,
                        recorded,
                    } => {
                        self.decide(recorded);
                        (key, members)
                    }
                };
            for member in &members {
                let place = (member.clone(), key.clone());
                if clean.contains_key(&place) {
                    continue;
                }
                match self.search(member, Wanted::Other(&key)) {
                    Some(false) => {
                        clean.insert(place, ());
                    }
                    Some(true) => return Ok(report(findings::EARLIER_KEY)),
                    None => return Ok(self.incomplete()),
                }
            }
            #[cfg(test)]
            self.hooks.before_write();
            let written = self.write(
                || {
                    // The host may have moved the agent since, and others may have come.
                    let now = workspace_keys::standing(self.host.as_ref(), &self.base, agent)?;
                    Ok(matches!(&now, Standing::Open { key: at, members: who, .. }
                        if *at == key && *who == members))
                },
                || workspace_keys::record(&self.base, &key, &members, self.host.now_ms()),
            )?;
            if written {
                self.decide(members);
                return Ok(Outcome::Done);
            }
        }
        Ok(report(findings::NOT_RECORDED))
    }

    /// An agent that keeps its key in another directory can have been used by the Node engine
    /// meanwhile, which files under the directory. Nothing is joined here; it is only said.
    fn look_under_directory(&self, agent: &AgentId, key: &str, directory: &str) -> Outcome {
        if key == directory {
            return Outcome::Done;
        }
        match self.search(agent, Wanted::Exactly(directory)) {
            Some(false) => Outcome::Done,
            Some(true) => report(findings::UNDER_DIRECTORY),
            None => self.incomplete(),
        }
    }

    fn incomplete(&self) -> Outcome {
        if self.stop.is_cancelled() {
            return Outcome::Later;
        }
        report(findings::SEARCH_INCOMPLETE)
    }

    /// Under the lock of the file, make `change` if `still` holds and the engine is not closing.
    /// `still` may ask the host, which may never answer; closing does not wait for that.
    fn write(
        &self,
        still: impl FnOnce() -> Result<bool, EngineError>,
        change: impl FnOnce() -> Result<(), EngineError>,
    ) -> Result<bool, EngineError> {
        let lease = JobLock::acquire(&self.base.join("control"), COMPONENT, LOCK_STALE)
            .map_err(|_| StoreError::Busy)?;
        if !still()? {
            return Ok(false);
        }
        let closed = lock(&self.closed);
        if *closed {
            return Err(StoreError::Unavailable.into());
        }
        if !lease.is_owned() {
            return Err(StoreError::Busy.into());
        }
        change()?;
        Ok(true)
    }

    fn search(&self, agent: &str, wanted: Wanted<'_>) -> Option<bool> {
        let search = Search {
            base: &self.base,
            root: &self.root,
            neo: &self.neo,
            agent,
            wanted,
            end: Instant::now() + self.budget(),
            stop: &self.stop,
        };
        search.run()
    }

    #[cfg(not(test))]
    #[allow(clippy::unused_self, reason = "tests set the budget")]
    fn budget(&self) -> Duration {
        SEARCH
    }
    #[cfg(test)]
    fn budget(&self) -> Duration {
        self.hooks.budget().unwrap_or(SEARCH)
    }
}

fn report(category: &'static str) -> Outcome {
    degraded(COMPONENT, category);
    Outcome::Reported(category)
}

/// Agents with the workspace key that something of them is bound to, and how many files nobody can
/// read.
type Found = (Vec<(String, String)>, u64);

/// Which keys a search asks for.
#[derive(Clone, Copy)]
enum Wanted<'a> {
    /// Any but this one.
    Other(&'a str),
    /// This one.
    Exactly(&'a str),
}

/// A search for what the store holds of one agent under certain workspace keys. It reads keys and
/// ids, no text. `None` when it could not be finished.
struct Search<'a> {
    base: &'a Path,
    root: &'a Path,
    neo: &'a Path,
    agent: &'a str,
    wanted: Wanted<'a>,
    end: Instant,
    stop: &'a Cancel,
}

impl Search<'_> {
    fn run(&self) -> Option<bool> {
        for part in [Self::policy, Self::open_work, Self::journals, Self::tables] {
            if part(self)? {
                return Some(true);
            }
        }
        Some(false)
    }

    fn left(&self) -> Option<Duration> {
        let left = self.end.saturating_duration_since(Instant::now());
        (!left.is_zero() && !self.stop.is_cancelled()).then_some(left)
    }

    fn key(&self) -> &str {
        match self.wanted {
            Wanted::Other(key) | Wanted::Exactly(key) => key,
        }
    }

    fn wants(&self, key: &str) -> bool {
        match self.wanted {
            Wanted::Other(own) => key != own,
            Wanted::Exactly(one) => key == one,
        }
    }

    /// Capture switched off under such a key.
    fn policy(&self) -> Option<bool> {
        let policies = PolicyStore::new(self.base).and_then(|store| store.list());
        let policies = policies.ok()?;
        Some(policies.as_array()?.iter().any(|policy| {
            policy["agentId"] == self.agent
                && policy["enabled"] == false
                && policy["workspaceIdentity"]
                    .as_str()
                    .is_some_and(|key| self.wants(key))
        }))
    }

    /// Open captures, plans and decisions, and the state of sessions, that are bound to such a key.
    fn open_work(&self) -> Option<bool> {
        Some(
            self.bound(|| retained_work(self.base))?
                || self.bound(|| pending_work(self.neo))?
                || self.bound(|| session_owners(self.neo))?,
        )
    }

    /// Whether `look` finds something of the agent under such a key. A file that is being replaced
    /// cannot be read for a moment, so it is looked at again; one that stays unreadable is nobody's.
    fn bound(&self, look: impl Fn() -> Result<Found, EngineError>) -> Option<bool> {
        for _ in 0..FILE_TRIES {
            self.left()?;
            let (found, unreadable) = look().ok()?;
            let mut mine = found.iter().filter(|(agent, _)| agent == self.agent);
            if mine.any(|(_, key)| key.starts_with(WORKSPACE_DIR_PREFIX) && self.wants(key)) {
                return Some(true);
            }
            if unreadable == 0 {
                break;
            }
            std::thread::sleep(PAUSE);
        }
        Some(false)
    }

    /// Neo journals in the folder of such a key.
    fn journals(&self) -> Option<bool> {
        let own = Layout::for_key(self.key());
        let own = |name: &str| name == own.canonical || own.legacy.as_deref() == Some(name);
        let needle = json!({"agentId": self.agent}).to_string();
        let needle = needle.trim_matches(['{', '}']).as_bytes().to_vec();
        for (name, folder) in subdirectories(&self.neo.join("workspaces"))? {
            if own(&name) != matches!(self.wanted, Wanted::Exactly(_)) {
                continue;
            }
            for entry in fs::read_dir(folder).ok()? {
                let path = entry.ok()?.path();
                if path.extension().is_none_or(|ext| ext != "jsonl") {
                    continue;
                }
                let mut reader = BufReader::new(fs::File::open(path).ok()?);
                let mut line = Vec::new();
                loop {
                    self.left()?;
                    line.clear();
                    if reader.read_until(b'\n', &mut line).ok()? == 0 {
                        break;
                    }
                    if line.windows(needle.len()).any(|part| part == needle) {
                        return Some(true);
                    }
                }
            }
        }
        Some(false)
    }

    /// Cards in the agent's own tables and in the shared ones of a workspace.
    fn tables(&self) -> Option<bool> {
        let key = self.key();
        let path = key.strip_prefix("workspace-dir:v1:").unwrap_or(key);
        let names = format!("({}, {})", sql_string(key), sql_string(path));
        let column = |name: &str| match self.wanted {
            // `default` is what a reminder without any directory is filed under.
            Wanted::Other(_) => format!(
                "({name} IS NOT NULL AND {name} NOT IN ('', 'default') AND {name} NOT IN {names})"
            ),
            Wanted::Exactly(_) => format!("({name} IN {names})"),
        };
        let agent = sql_string(self.agent);
        let predicate = format!(
            "(agentId = {agent} OR storedBy = {agent}) AND ({} OR {})",
            column("workspaceKey"),
            column("workspaceId")
        );
        let own_pool = workspace_pool_key(key);
        for (table, shared) in inventory::tables_of(self.root, self.agent) {
            let is_own = table.file_name().is_some_and(|name| *name == *own_pool);
            if shared && is_own != matches!(self.wanted, Wanted::Exactly(_)) {
                continue;
            }
            self.left()?;
            let Some(store) = self.table(&table)? else {
                continue;
            };
            if store.any_row(predicate.clone(), self.left()?).ok()?? {
                return Some(true);
            }
        }
        Some(false)
    }

    /// The table in `directory`, `Some(None)` if it holds nothing yet. The agent may be opened
    /// while this looks: a table that is just being made has no version, and cannot be read for a
    /// moment after its first one.
    fn table(&self, directory: &Path) -> Option<Option<Store>> {
        for _ in 0..TABLE_TRIES {
            if let Ok(store) = Store::open(directory, OpenMode::ReadOnly, None) {
                return Some(Some(store));
            }
            if versions(directory) == Some(0) {
                return Some(None);
            }
            self.left()?;
            std::thread::sleep(PAUSE);
        }
        None
    }
}

/// How many versions the table in `directory` has, `None` if nobody can tell.
fn versions(directory: &Path) -> Option<usize> {
    match fs::read_dir(directory.join("memories.lance/_versions")) {
        Err(error) if error.kind() == ErrorKind::NotFound => Some(0),
        entries => Some(
            entries
                .ok()?
                .flatten()
                .filter(|entry| {
                    entry
                        .path()
                        .extension()
                        .is_some_and(|ext| ext == "manifest")
                })
                .count(),
        ),
    }
}

fn subdirectories(path: &Path) -> Option<Vec<(String, PathBuf)>> {
    let entries = match fs::read_dir(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Some(Vec::new()),
        entries => entries.ok()?,
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry.ok()?;
        if entry.file_type().ok()?.is_dir() {
            found.push((entry.file_name().into_string().ok()?, entry.path()));
        }
    }
    Some(found)
}

#[cfg(test)]
mod tests_support {
    use super::{lock, Condvar, Duration, Instant, KeyRecorder, Mutex, PoisonError};

    type Hook = Box<dyn Fn() + Send + Sync>;

    #[derive(Default)]
    pub(super) struct Hooks {
        held: Mutex<bool>,
        released: Condvar,
        budget: Mutex<Option<Duration>>,
        before_write: Mutex<Option<Hook>>,
        reports: Mutex<Vec<&'static str>>,
    }

    impl Hooks {
        pub(super) fn wait_while_held(&self) {
            let mut held = lock(&self.held);
            while *held {
                held = self
                    .released
                    .wait(held)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        }
        pub(super) fn budget(&self) -> Option<Duration> {
            *lock(&self.budget)
        }
        /// Keep what this thread reported for the test's.
        pub(super) fn note_reports(&self) {
            let reported = crate::rpc::diagnostics::reported::take();
            lock(&self.reports).extend(
                reported
                    .into_iter()
                    .filter(|(component, _)| *component == super::COMPONENT)
                    .map(|(_, reason)| reason),
            );
        }
        pub(super) fn before_write(&self) {
            if let Some(hook) = lock(&self.before_write).as_ref() {
                hook();
            }
        }
    }

    impl KeyRecorder {
        /// Keep the recorder from starting on an agent, or let it go on.
        pub(in crate::rpc::engine) fn hold(&self, hold: bool) {
            *lock(&self.0.hooks.held) = hold;
            self.0.hooks.released.notify_all();
        }
        pub(in crate::rpc::engine) fn set_budget(&self, budget: Duration) {
            *lock(&self.0.hooks.budget) = Some(budget);
        }
        pub(in crate::rpc::engine) fn set_before_write(&self, hook: Hook) {
            *lock(&self.0.hooks.before_write) = Some(hook);
        }
        /// What the recorder has reported since the last call.
        pub(in crate::rpc::engine) fn reports(&self) -> Vec<&'static str> {
            std::mem::take(&mut lock(&self.0.hooks.reports))
        }
        /// Wait until nothing is waiting or being looked at.
        pub(in crate::rpc::engine) fn settled(&self, budget: Duration) -> bool {
            let end = Instant::now() + budget;
            let mut state = lock(&self.0.state);
            while state.running {
                let left = end.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return false;
                }
                state = self
                    .0
                    .idle
                    .wait_timeout(state, left)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
            true
        }
    }
}
