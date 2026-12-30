//! Bringing the selected generation into use.
//!
//! The configuration names the generation, and the next start of the process puts it into effect. What
//! the store got between the last look of the migration and that start is missing in the new
//! generation. After a way back the other one knows nothing of what happened since the switch. So a
//! process that is configured with another generation than the one that was in use last first carries
//! over what separates them ([`super::backend::delta`]), before anything reads or writes the store.
//! That is the same in both directions.
//!
//! The generation that was in use last is noted in `control/active-generation.json`, with the time from
//! which on nothing was written into any other. The note names another one only when that has
//! everything. Until then the store is not available, and an attempt that failed or was cut off is
//! repeated and keeps what it did. The noted generation stays whole all the while: whoever selects it
//! again has the store as it was.
use super::{
    backend::{
        delta::{Difference, Gone, Space, LEGACY},
        generation, BackendConfig, BackendError, GenerationBackend,
    },
    state::{MigrationStateStore, StateError},
    state_json::{get_text, number, revision, string},
};
use crate::{
    contract::{Cancel, EmbedKind, EngineConfig, EngineError, StoreError, VectorSpaceIdentity},
    embedding::EmbeddingProvider,
    ops::{catch_up, import_primitives::field},
    recall::namespaces::writer_layout,
    rpc::diagnostics,
    store::{
        atomic_write::atomic_write,
        directory::TrustedDirectory,
        identity::canonical_identity,
        paths::{assert_trusted_path, secure_dir},
        Store,
    },
    text::json::TolerantJsonValue as Json,
};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

const NOTE: &str = "active-generation.json";
const NOTE_LIMIT: u64 = 4096;
/// How long one attempt may take, its last comparison included. The next one goes on from there.
const ATTEMPT: Duration = Duration::from_secs(300);
/// The pause after an attempt that failed.
const PAUSE: Duration = Duration::from_secs(5);
/// How often both sides are compared in one attempt. The last comparison has to find nothing.
const PASSES: usize = 4;
/// How many cards go to the provider at once.
const BATCH: usize = 16;
/// How often records that cannot be written are tried again, with [`PAUSE`] in between. A lock that a
/// killed process left behind is free after half a minute.
const RECORD_ATTEMPTS: usize = 12;

fn not_in_use() -> EngineError {
    EngineError::NotAvailable {
        reason: "startup-recovery-incomplete".into(),
    }
}
/// Why the store is not available after an attempt.
#[derive(Clone, Copy)]
enum Refusal {
    NotInUse,
    /// The configured model is not the one of the selected tables: waiting does not help.
    OtherModel,
    /// Nobody can say what was deleted, as a record of it is damaged or missing.
    Unverified,
}
impl Refusal {
    fn error(self) -> EngineError {
        match self {
            Self::NotInUse => not_in_use(),
            Self::OtherModel => StoreError::IdentityMismatch.into(),
            Self::Unverified => EngineError::NotAvailable {
                reason: catch_up::UNVERIFIED.into(),
            },
        }
    }
}
fn fault(error: BackendError) -> EngineError {
    match error {
        BackendError::Conflict => StoreError::IdentityMismatch,
        BackendError::UnsafePath => StoreError::UntrustedPath,
        _ => StoreError::Unavailable,
    }
    .into()
}

/// The generation that was in use last. `None` where no migration was ever begun.
pub(crate) fn in_use(base: &Path) -> Result<Option<String>, StoreError> {
    Ok(noted(base)?.map(|(generation, _)| generation))
}

/// The generation in use, and since when nothing was written into another one, in milliseconds.
fn noted(base: &Path) -> Result<Option<(String, i64)>, StoreError> {
    let control = base.join("control");
    let path = control.join(NOTE);
    assert_trusted_path(&path)?;
    match std::fs::symlink_metadata(&path) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
        Ok(found) if found.is_file() && found.len() <= NOTE_LIMIT => {}
        Ok(_) => return Err(StoreError::Corrupt),
    }
    let mut bytes = Vec::new();
    TrustedDirectory::open(&control)?
        .open_file(NOTE)?
        .take(NOTE_LIMIT)
        .read_to_end(&mut bytes)?;
    let note: Value = serde_json::from_slice(&bytes).map_err(|_| StoreError::Corrupt)?;
    let name = note["generation"]
        .as_str()
        .filter(|name| note["schemaVersion"] == 1 && generation(name).is_ok())
        .ok_or(StoreError::Corrupt)?;
    let at = note["at"].as_i64().ok_or(StoreError::Corrupt)?;
    Ok(Some((name.to_owned(), at)))
}

fn note(base: &Path, generation: &str, now_ms: i64) -> Result<(), StoreError> {
    let control = base.join("control");
    secure_dir(&control)?;
    let path = control.join(NOTE);
    assert_trusted_path(&path)?;
    let note = json!({"schemaVersion":1,"generation":generation,"at":now_ms}).to_string();
    Ok(atomic_write(&path, note.as_bytes())?)
}

/// Refuse maintenance of a generation that is selected and does not have everything yet.
pub(crate) fn assert_in_use(base: &Path, generation: &str) -> Result<(), EngineError> {
    match in_use(base)? {
        Some(last) if last != generation => Err(not_in_use()),
        _ => Ok(()),
    }
}

/// Note the generation in use before there is another one to select.
pub(crate) fn note_in_use(base: &Path, generation: &str, now_ms: i64) -> Result<(), EngineError> {
    assert_in_use(base, generation)?;
    if in_use(base)?.is_none() {
        note(base, generation, now_ms)?;
    }
    Ok(())
}

/// Note the time of the last look of a migration: up to now its target got all that `generation` had,
/// and from now on nobody writes into the target until it is brought into use.
pub(crate) fn note_look(base: &Path, generation: &str, now_ms: i64) -> Result<(), EngineError> {
    assert_in_use(base, generation)?;
    Ok(note(base, generation, now_ms)?)
}

/// Called between two durable steps. An authorized test process stops there.
pub(crate) type Step = Box<dyn Fn(&'static str, &Cancel) + Send + Sync>;

/// The store as this process was configured with it.
pub(crate) struct Selected {
    pub(crate) base: PathBuf,
    pub(crate) config: EngineConfig,
    pub(crate) identity: VectorSpaceIdentity,
    pub(crate) embedder: Arc<dyn EmbeddingProvider>,
    pub(crate) clock: Arc<dyn Fn() -> i64 + Send + Sync>,
    pub(crate) cancel: Cancel,
    pub(crate) step: Step,
}

#[derive(Default)]
struct State {
    /// The selected generation is in use.
    done: bool,
    /// A thread works on it, or on the records behind it.
    working: bool,
    /// What the last attempt ended with, and when the next one may begin.
    failed: Option<(Refusal, Instant)>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}
impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One process's way to the selected generation. The work runs on a thread of its own, so nobody waits
/// longer than they want to.
pub(crate) struct Activation {
    selected: Arc<Selected>,
    shared: Arc<Shared>,
}

impl Activation {
    pub(crate) fn new(selected: Selected) -> Self {
        Self {
            selected: Arc::new(selected),
            shared: Arc::default(),
        }
    }

    /// Whether the store may be opened. The first call begins the work if there is any; a call waits
    /// for it at most `limit`.
    pub(crate) fn ready(&self, limit: Duration) -> Result<(), EngineError> {
        let until = Instant::now() + limit;
        let mut state = self.shared.lock();
        loop {
            if state.done {
                return Ok(());
            }
            self.selected.cancel.check()?;
            if state.working {
                let left = until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(not_in_use());
                }
                // In short waits, as a cancellation wakes nobody.
                let wait = self
                    .shared
                    .changed
                    .wait_timeout(state, left.min(Duration::from_millis(50)));
                state = wait.unwrap_or_else(PoisonError::into_inner).0;
                continue;
            }
            if let Some((refusal, next)) = state.failed {
                if Instant::now() < next {
                    return Err(refusal.error());
                }
            }
            if !self.selected.has_work()? {
                state.done = true;
                return Ok(());
            }
            state.working = true;
            let (selected, shared) = (self.selected.clone(), self.shared.clone());
            let thread = std::thread::Builder::new().name("generation-activation".into());
            if thread.spawn(move || work(&selected, &shared)).is_err() {
                state.working = false;
                state.failed = Some((Refusal::NotInUse, Instant::now() + PAUSE));
            }
        }
    }

    /// End the work and wait for its thread, at most `limit`.
    pub(crate) fn stop(&self, limit: Duration) {
        self.selected.cancel.cancel();
        let until = Instant::now() + limit;
        let mut state = self.shared.lock();
        while state.working {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            let wait = self.shared.changed.wait_timeout(state, left);
            state = wait.unwrap_or_else(PoisonError::into_inner).0;
        }
    }
}

/// Frees the waiting callers whatever happens to the thread.
struct Working<'a>(&'a Shared);
impl Drop for Working<'_> {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.working = false;
        if !state.done && state.failed.is_none() {
            state.failed = Some((Refusal::NotInUse, Instant::now() + PAUSE));
        }
        drop(state);
        self.0.changed.notify_all();
    }
}

fn work(selected: &Selected, shared: &Shared) {
    let working = Working(shared);
    shared.lock().failed = None;
    if let Err(error) = selected.activate() {
        if !selected.cancel.is_cancelled() {
            diagnostics::degraded("reembedding", "selected-generation-not-in-use");
        }
        let refusal = match error {
            EngineError::Store(StoreError::IdentityMismatch) => Refusal::OtherModel,
            error if catch_up::is_refusal(&error) => Refusal::Unverified,
            _ => Refusal::NotInUse,
        };
        shared.lock().failed = Some((refusal, Instant::now() + PAUSE));
        return;
    }
    let mut settled = selected.settle_records();
    shared.lock().done = true;
    shared.changed.notify_all();
    // The store is in use. Its records are only what a later migration goes by.
    for _ in 0..RECORD_ATTEMPTS {
        if settled.is_ok() || selected.cancel.is_cancelled() {
            break;
        }
        let next = Instant::now() + PAUSE;
        while Instant::now() < next && !selected.cancel.is_cancelled() {
            std::thread::sleep(Duration::from_millis(50));
        }
        settled = selected.settle_records();
    }
    if settled.is_err() && !selected.cancel.is_cancelled() {
        diagnostics::degraded("reembedding", "migration-record-not-settled");
    }
    drop(working);
}

impl Selected {
    fn generation(&self) -> &str {
        self.config
            .reembedding
            .as_ref()
            .map_or(LEGACY, |selected| selected.active_generation.as_str())
    }

    fn has_work(&self) -> Result<bool, EngineError> {
        Ok(match in_use(&self.base)? {
            Some(last) if last == self.generation() => self.records().is_ok_and(|store| {
                store
                    .1
                    .iter()
                    .any(|record| !steps(record, &last).is_empty())
            }),
            Some(_) => true,
            // Records that cannot be read hold up captures and maintenance, but no reader.
            None => {
                let begun = || self.records().is_ok_and(|store| !store.1.is_empty());
                self.config.reembedding.is_some() || begun()
            }
        })
    }

    fn activate(&self) -> Result<(), EngineError> {
        let cancel = self.cancel.limited_to(Instant::now() + ATTEMPT);
        let selected = self.generation();
        let last = noted(&self.base)?;
        if last.as_ref().is_some_and(|(last, _)| last == selected) {
            return Ok(());
        }
        (self.step)("activate", &cancel);
        let (root, namespace) = writer_layout(&self.base, &self.config)?;
        // Without a note the selected generation counts as the one in use: it cannot be said what
        // became of it since a switch that nobody noted.
        if let Some((last, since)) = &last {
            let gone = Gone::Close { before: *since };
            self.carry_over(last, gone, &root, namespace, &cancel)?;
        }
        self.repeat_deletions(&cancel)?;
        (self.step)("deleted", &cancel);
        cancel.check()?;
        note(&self.base, selected, (self.clock)())?;
        (self.step)("noted", &cancel);
        Ok(())
    }

    /// Give the selected generation all that the last one has and it has not.
    fn carry_over(
        &self,
        last: &str,
        gone: Gone,
        root: &Path,
        namespace: Option<String>,
        cancel: &Cancel,
    ) -> Result<(), EngineError> {
        let selected = self.generation();
        let (_, identity, key) = canonical_identity(&self.identity)?;
        let dimensions = self.identity.dimension.as_f64().unwrap_or_default() as usize;
        let former = data_root(root, last);
        let private = below(&former, namespace.as_deref());
        let selection = if last == LEGACY {
            json!({"mode":"legacy"})
        } else {
            json!({"mode":"generation","generation":last})
        };
        let backend = GenerationBackend::new(BackendConfig {
            state_root: root.to_owned(),
            active_root: private,
            active_shared_base: former,
            namespace,
            active_generation: last.to_owned(),
            active_selection: selection,
            // Only an inventory goes by it, and none is taken here.
            active_fingerprint: json!({ "dimensions": dimensions }),
            active_secret_ref: None,
            config_revision: None,
        })
        .and_then(|backend| backend.as_owner(root.to_owned()))
        .map_err(fault)?;
        if selected != LEGACY {
            // The same check as at every opening of the generation, before anything is written.
            let own = backend.space(selected).map_err(fault)?;
            let foreign = own.identity.is_some_and(|(_, id)| id != key);
            if foreign || own.dimensions != dimensions {
                return Err(StoreError::IdentityMismatch.into());
            }
        }
        if !backend.has_tables(cancel).map_err(fault)? {
            // Whoever took it away has decided: there is nothing to carry over, and nothing is closed.
            diagnostics::degraded("reembedding", "former-generation-missing");
            return Ok(());
        }
        let space = Space {
            dimensions,
            identity: Some((identity, key)),
        };
        for _ in 0..PASSES {
            let mut parts = backend
                .compare(selected, &space, &BTreeMap::new(), gone, cancel)
                .map_err(fault)?;
            if parts.iter().all(Difference::is_empty) {
                return Ok(());
            }
            for part in &mut parts {
                backend
                    .carry_over(selected, part, gone, cancel)
                    .map_err(fault)?;
            }
            (self.step)("aligned", cancel);
            for part in &mut parts {
                while !part.embed.is_empty() {
                    self.embed(&backend, part, cancel)?;
                    (self.step)("embedded", cancel);
                }
            }
        }
        Err(not_in_use())
    }

    fn embed(
        &self,
        backend: &GenerationBackend,
        part: &mut Difference,
        cancel: &Cancel,
    ) -> Result<(), EngineError> {
        let rows = backend.next_batch(part, BATCH, cancel).map_err(fault)?;
        let texts = rows
            .iter()
            .map(|row| Ok(row["text"].as_str().ok_or(StoreError::Corrupt)?.to_owned()))
            .collect::<Result<Vec<_>, StoreError>>()?;
        let vectors = self
            .embedder
            .embed(&texts, EmbedKind::Passage, cancel)?
            .into_iter()
            .map(|vector| vector.into_iter().map(f64::from).collect())
            .collect();
        backend
            .put(self.generation(), part, rows, vectors, cancel)
            .map_err(fault)
    }

    /// The records of what was forgotten or taken back outlive every generation. They hold in the
    /// selected one too, whatever the comparison found.
    fn repeat_deletions(&self, cancel: &Cancel) -> Result<(), EngineError> {
        let selected = self.config.reembedding.as_ref();
        let generation = selected.map(|selected| selected.active_generation.as_str());
        let close = |store: &Store, ids: &[String]| store.close(ids);
        catch_up::before_going_back(&self.base, &self.config, generation, None, &close, cancel)?;
        Ok(())
    }

    fn records(&self) -> Result<(MigrationStateStore, Vec<Json>), StoreError> {
        let unread = |_| StoreError::Unavailable;
        let store = MigrationStateStore::new(&self.base).map_err(unread)?;
        let records = store.list().map_err(unread)?;
        Ok((store, records))
    }

    /// Bring every record to where it belongs now. A switch or a way back that was cut off leaves one
    /// that would hold up the captures and the next migration.
    fn settle_records(&self) -> Result<(), EngineError> {
        let (store, records) = self.records()?;
        for mut record in records {
            for to in steps(&record, self.generation()) {
                record = self
                    .advance(&store, &record, to)
                    .map_err(|_| StoreError::Unavailable)?;
                (self.step)("recorded", &self.cancel);
            }
        }
        Ok(())
    }

    fn advance(
        &self,
        store: &MigrationStateStore,
        record: &Json,
        to: &str,
    ) -> Result<Json, StateError> {
        let object = |fields: Vec<(&str, Json)>| {
            Json::Object(
                fields
                    .into_iter()
                    .map(|(name, value)| (name.into(), value))
                    .collect(),
            )
        };
        let error = match to {
            "failed" => object(vec![
                ("code", string("switch_target_not_activated")),
                ("rollbackRestored", Json::Bool(true)),
            ]),
            _ => Json::Null,
        };
        let text = |name| get_text(record, name).ok_or(StateError::InvalidState);
        store.transition(
            &text("id")?,
            &text("state")?,
            to,
            &object(vec![
                ("expectedRevision", number(revision(record)?)),
                ("patch", object(vec![("error", error)])),
            ]),
            (self.clock)() as f64,
            &self.cancel,
        )
    }
}

/// The states that a record still has to go through while `selected` is in use.
fn steps(record: &Json, selected: &str) -> &'static [&'static str] {
    let names = |side| {
        field(record, side)
            .and_then(|side| get_text(side, "generation"))
            .is_some_and(|name| name == selected)
    };
    let state = get_text(record, "state").unwrap_or_default();
    if names("target") {
        match state.as_str() {
            "ready_to_switch" => &["switching", "completed"],
            // The way back never took effect.
            "switching" | "rollback_planned" | "rolling_back" => &["completed"],
            _ => &[],
        }
    } else if names("source") {
        match state.as_str() {
            // The switch never took effect.
            "switching" => &["failed"],
            "completed" => &["rollback_planned", "rolling_back", "rolled_back"],
            "rollback_planned" => &["rolling_back", "rolled_back"],
            "rolling_back" => &["rolled_back"],
            _ => &[],
        }
    } else {
        &[]
    }
}

/// The directory of a generation; the tables without one are in the layout's root itself.
fn data_root(root: &Path, generation: &str) -> PathBuf {
    if generation == LEGACY {
        root.to_owned()
    } else {
        root.join("generations").join(generation)
    }
}
fn below(root: &Path, namespace: Option<&str>) -> PathBuf {
    namespace.map_or_else(|| root.to_owned(), |name| root.join(name))
}

#[cfg(test)]
#[path = "activation_tests.rs"]
mod tests;
