//! Principal-bound Neo capture with a frozen durable plan and idempotent replay.
//! Each record's contents are synced. A batch is acknowledged after syncing the source
//! directory and publishing the derived indexes. Runtime activation is separate.
use super::{
    capture_plan,
    derived_fields::{object, text},
    embedding_plan::Beside,
    journal_io::{self, FILES},
    merged::{optional, Layout, RecordKind},
    ownership::Ownership,
    root_adoption::{self, NeoFiles, CAPTURE, WAITING_CAPTURE},
    sources::Forgotten,
};
use crate::{
    capture::{shared_scope::CapturePolicy, wal::kernel_lock},
    context::{is_user_principal, RequestContext},
    contract::{
        AgentContext, Cancel, EngineError, HostServices, Principal, StoreError, TurnRecord,
    },
    store::{
        atomic_write::atomic_write,
        directory::TrustedDirectory,
        lock::{Lock, LockGuard},
        root_id::RootId,
    },
    text::{
        js::JsString,
        json::{write_json, TolerantJsonValue as Json},
    },
};
use chrono::{SecondsFormat, TimeZone, Utc};
use sha2::{Digest, Sha256};
use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

#[path = "capture_cap.rs"]
mod cap;
#[path = "capture_conflict_application_recovery.rs"]
mod conflict_application_recovery;
#[path = "capture_curation.rs"]
mod curation;
#[path = "capture_interference_recovery.rs"]
mod interference_recovery;
#[path = "capture_merge_recovery.rs"]
mod merge_recovery;
#[path = "capture_normal_duplicate_recovery.rs"]
mod normal_duplicate_recovery;
#[path = "capture_normal_insert_recovery.rs"]
mod normal_insert_recovery;
#[path = "capture_recovery.rs"]
mod recovery;
pub(in crate::neo) use recovery::{attempts_file, ATTEMPTS};
pub(crate) use recovery::{open_plans, pending_work, session_owners, waiting_callers};
pub(in crate::neo) use recovery::{past_age_bound, PendingPlans, PlanAssessment};
#[cfg(test)]
#[path = "capture_offset_tests.rs"]
mod offset_tests;
#[path = "capture_revision_recovery.rs"]
mod revision_recovery;
pub(in crate::neo) use revision_recovery::REVISION;
#[path = "capture_transaction.rs"]
mod transaction;

/// Numbers of newly persisted records in this call, excluding replayed existing records.
#[derive(Default, Debug)]
pub struct JournalResult {
    /// Conversation turns.
    pub turns: usize,
    /// Memory candidates.
    pub candidates: usize,
    /// User reactions.
    pub reactions: usize,
    /// Behavior cards.
    pub behavior: usize,
    /// Embedding queue entries (not generated embeddings).
    pub queued: usize,
}
impl JournalResult {
    fn add(&mut self, other: &Self) {
        self.turns += other.turns;
        self.candidates += other.candidates;
        self.reactions += other.reactions;
        self.behavior += other.behavior;
        self.queued += other.queued;
    }
    fn total(&self) -> usize {
        self.turns + self.candidates + self.reactions + self.behavior + self.queued
    }
}
struct Binding {
    ctx: RequestContext,
    workspace: TrustedDirectory,
    proof: Ownership,
    file: String,
    layout: Layout,
    /// Whom it was made for, as a plan names its caller.
    caller: Json,
}
thread_local! {
    /// The binding last decided in this thread's capture scope (RS1b, R-CAP-5).
    static CHECKED: std::cell::RefCell<Option<(u64, String)>> = const { std::cell::RefCell::new(None) };
    /// The turn that this thread's capture scope has put into the journal ([`CaptureJournal::has`]).
    static JOURNALED: std::cell::RefCell<Option<(u64, String)>> = const { std::cell::RefCell::new(None) };
    /// Whether this thread is in work that hands text to a provider ([`DecideAfresh`]).
    static AFRESH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
/// While this lives, every check on this thread asks the host and the policy again, also
/// inside a capture scope. For work that hands text to a provider and publishes what comes
/// back: a revocation must stop the very next text, not the next capture's.
pub(in crate::neo) struct DecideAfresh(bool);
impl DecideAfresh {
    pub(in crate::neo) fn begin() -> Self {
        Self(AFRESH.replace(true))
    }
}
impl Drop for DecideAfresh {
    fn drop(&mut self) {
        AFRESH.set(self.0);
    }
}
/// Trusted root plus actual host/policy adapters. Opening creates no persistent state.
pub struct CaptureJournal {
    root: TrustedDirectory,
    /// What tells this root from another one across restarts.
    root_id: RootId,
    host: Arc<dyn HostServices>,
    policy: Arc<dyn CapturePolicy>,
}
/// The Neo step's budget at the pin: `max(1000, neo.agentEndBudgetMs || 20000)`
/// (`engine/create-engine.js:867` `neoAgentEndBudgetMs`), which
/// `engine/capture/capture-turn.js:359` applies to a turn's Neo step through
/// `deriveBudgetedSignal`, never more than the turn's capture budget.
pub(crate) fn neo_budget(host: &dyn HostServices) -> Duration {
    static KEPT: crate::config::Kept<Duration> = crate::config::Kept::new();
    let budget = |config: &serde_json::Value| {
        let capture =
            crate::capture::queue::RuntimeConfig::from_value(&config["runtime"]).capture_timeout_ms;
        let neo = config["neo"]["agentEndBudgetMs"]
            .as_u64()
            .filter(|value| *value > 0)
            .unwrap_or(20_000)
            .max(1000);
        Duration::from_millis(capture.min(neo))
    };
    // A configuration that cannot be used counts as one without settings.
    serde_json::to_value(host.config())
        .ok()
        .and_then(|raw| {
            KEPT.of(raw, |raw| {
                crate::config::effective_config(raw).map(|config| budget(&config))
            })
            .ok()
        })
        .unwrap_or_else(|| budget(&serde_json::Value::Null))
}
/// The limits of a step that needs the workspace: its own, and how long it waits for the
/// workspace lease and the Neo write lock.
#[derive(Clone, Copy)]
pub(in crate::neo) struct Limits<'a> {
    pub cancel: &'a Cancel,
    /// Without one the wait ends with the Neo budget ([`neo_budget`]).
    pub wait: Option<&'a Cancel>,
}
impl<'a> From<&'a Cancel> for Limits<'a> {
    fn from(cancel: &'a Cancel) -> Self {
        Self { cancel, wait: None }
    }
}
impl CaptureJournal {
    /// The same journal over another view of the host (RE-D163): a recovery attempt
    /// replays a binding with the host's answers taken before any lease.
    pub(in crate::neo) fn over(&self, host: Arc<dyn HostServices>) -> Result<Self, StoreError> {
        self.root.assert_unchanged()?;
        Ok(Self {
            root: TrustedDirectory::open(self.root.path())?,
            root_id: self.root_id.clone(),
            host,
            policy: self.policy.clone(),
        })
    }
    /// Hold an existing physical Neo root. No caller-supplied row grants authority.
    pub fn open(
        root: &Path,
        host: Arc<dyn HostServices>,
        policy: Arc<dyn CapturePolicy>,
    ) -> Result<Self, StoreError> {
        Ok(Self {
            root: TrustedDirectory::open(root)?,
            root_id: RootId::default(),
            host,
            policy,
        })
    }
    pub(super) fn root_path(&self) -> &Path {
        self.root.path()
    }
    fn bind(&self, principal: &Principal, agent: &AgentContext) -> Result<Binding, EngineError> {
        self.root.assert_in_step()?;
        let (ctx, path) =
            RequestContext::build_with_host_path(principal, agent, self.host.as_ref())?;
        let path = path.ok_or(StoreError::InvalidInput)?;
        if ctx.workspace_key.is_empty() || !is_user_principal(&ctx.owner_user_id) {
            return Err(StoreError::InvalidInput.into());
        }
        let workspace = TrustedDirectory::open_in_step(&path)?;
        if self.host.workspace_dir(&principal.agent_id)?.as_ref() != Some(&path) {
            return Err(StoreError::InvalidInput.into());
        }
        if !self.policy.allowed(&ctx)? {
            return Err(StoreError::Unavailable.into());
        }
        workspace.assert_in_step()?;
        // Only now, for a caller who may write: the root may get its ID here.
        let root_id = self.root_id.settle(&self.root, &NeoFiles)?;
        self.root_id.stays(&workspace)?;
        let proof = Ownership::of(&ctx, &workspace, &self.root, Some(&root_id))?;
        Ok(Binding {
            layout: Layout::for_key(&ctx.workspace_key),
            ctx,
            workspace,
            file: proof.file(CAPTURE),
            proof,
            caller: super::caller::encode(principal, agent)?,
        })
    }
    /// Make what earlier captures wrote for the workspace with this key durable: every source
    /// journal there is, and the directory that names them. Runs inside the caller's
    /// durability scope, whose end is the one full sync. Neither host nor policy is asked:
    /// nothing is read out or written, and no file has to be writable.
    pub(in crate::neo) fn sync_sources(&self, workspace: &str) -> Result<(), StoreError> {
        if workspace.is_empty() {
            return Ok(());
        }
        self.root.assert_unchanged()?;
        let Some(parent) = optional(self.root.open_child("workspaces"))? else {
            return Ok(());
        };
        let layout = Layout::for_key(workspace);
        let Some(directory) = optional(parent.open_child(&layout.canonical))? else {
            return Ok(());
        };
        let mut found = false;
        for file in FILES {
            match directory.sync_existing_file(file) {
                Ok(()) => found = true,
                Err(StoreError::Io {
                    kind: std::io::ErrorKind::NotFound,
                }) => {}
                Err(error) => return Err(error),
            }
        }
        directory.sync_entries_after_append(found)
    }
    fn directory(
        &self,
        binding: &Binding,
        create: bool,
    ) -> Result<Option<TrustedDirectory>, StoreError> {
        if create {
            let parent = self.root.create_child("workspaces")?;
            let directory = parent.create_child(&binding.layout.canonical)?;
            // What a capture finds here may be new and still owe its sync, and a workspace's
            // own directory is such an entry too. (`workspaces` itself is created once per
            // installation; its entry is not synced on its own.)
            parent.settle_entries()?;
            directory.settle_entries()?;
            return Ok(Some(directory));
        }
        let Some(parent) = optional(self.root.open_child("workspaces"))? else {
            return Ok(None);
        };
        optional(parent.open_child(&binding.layout.canonical))
    }
    fn check(
        &self,
        binding: &Binding,
        principal: &Principal,
        agent: &AgentContext,
        cancel: &Cancel,
    ) -> Result<(), EngineError> {
        cancel.check()?;
        binding.workspace.assert_in_step()?;
        // RS1b (R-CAP-5): the binding is decided afresh for every capture, once. Later
        // write steps of the same capture reuse that decision; the path checks above still
        // run. Work that hands text to a provider never reuses it ([`DecideAfresh`]).
        let key = crate::store::durability::scope_id()
            .filter(|_| !AFRESH.get())
            .map(|scope| {
                (
                    scope,
                    format!("{}|{principal:?}|{agent:?}", binding.proof.here()),
                )
            });
        if key
            .as_ref()
            .is_some_and(|key| CHECKED.with(|checked| checked.borrow().as_ref() == Some(key)))
        {
            return Ok(());
        }
        let current = self.bind(principal, agent)?;
        if current.proof != binding.proof || current.ctx != binding.ctx {
            return Err(StoreError::InvalidInput.into());
        }
        if let Some(key) = key {
            CHECKED.with(|checked| *checked.borrow_mut() = Some(key));
        }
        Ok(())
    }
    /// Persist selected visible messages. Incognito does not acquire locks or create files.
    /// On an error after publication starts, replay retains the original timestamp and IDs.
    pub fn record(
        &self,
        turn: &TurnRecord,
        expected: &RequestContext,
        cancel: &Cancel,
    ) -> Result<JournalResult, EngineError> {
        self.record_at(turn, expected, None, cancel)
    }
    /// [`Self::record`] with the time a new plan's rows carry (`None`: the host's clock). A
    /// plan that is already prepared keeps its own time, as before.
    pub(in crate::neo) fn record_at(
        &self,
        turn: &TurnRecord,
        expected: &RequestContext,
        at_ms: Option<i64>,
        cancel: &Cancel,
    ) -> Result<JournalResult, EngineError> {
        self.record_with_metadata(turn, expected, at_ms, None, cancel)
    }

    pub(super) fn record_with_metadata(
        &self,
        turn: &TurnRecord,
        expected: &RequestContext,
        at_ms: Option<i64>,
        metadata: Option<&[super::turn_batch::MessageMetadata]>,
        cancel: &Cancel,
    ) -> Result<JournalResult, EngineError> {
        // A turn with a time of its own is resumed.
        self.record_turn(turn, expected, at_ms, metadata, at_ms.is_some(), cancel)
    }
    /// `waited`: the turn may have been forgotten since it was said.
    pub(super) fn record_turn(
        &self,
        turn: &TurnRecord,
        expected: &RequestContext,
        at_ms: Option<i64>,
        metadata: Option<&[super::turn_batch::MessageMetadata]>,
        waited: bool,
        cancel: &Cancel,
    ) -> Result<JournalResult, EngineError> {
        if turn.incognito {
            return Ok(JournalResult::default());
        }
        cancel.check()?;
        turn.cancel.check()?;
        let binding = self.bind(&turn.principal, &turn.agent)?;
        if &binding.ctx != expected || turn.agent_id != binding.ctx.agent_id {
            return Err(StoreError::InvalidInput.into());
        }
        let directory = self
            .directory(&binding, true)?
            .ok_or(StoreError::Unavailable)?;
        let result = self.with_locks(
            &binding,
            &directory,
            &turn.principal,
            &turn.agent,
            cancel.into(),
            |check| {
                let check = || -> Result<(), EngineError> {
                    turn.cancel.check()?;
                    check()
                };
                super::revision_io::guard_pending(&directory, cancel)?;
                self.replay(&binding, &directory, cancel, &check, true)?;
                // RE-D162 / m1: the owner's own live replay succeeded; the attempts counted
                // for an earlier plan of this binding do not carry over to a later one.
                self.forget_binding_attempts(&binding);
                check()?;
                // A prepared embedding publication does not hold up the turn: a capture only adds
                // rows of its own, and the publication names the rows it is about. Only what takes
                // rows out of the journals has to wait for it, and that is the cap.
                self.cap_when_settled(&binding, &directory, cancel, &check)?;
                let now = Utc
                    .timestamp_millis_opt(at_ms.unwrap_or_else(|| self.host.now_ms()))
                    .single()
                    .ok_or(StoreError::InvalidInput)?
                    .to_rfc3339_opts(SecondsFormat::Millis, true);
                let plan = capture_plan::build(
                    turn,
                    metadata,
                    &binding.ctx,
                    &directory,
                    &JsString::from(now.as_str()),
                    cancel,
                )?;
                if plan.iter().all(Vec::is_empty) {
                    return Ok(JournalResult::default());
                }
                check()?;
                preflight(&directory, &plan, &binding.ctx, cancel)?;
                journal_io::write_plan(
                    &directory,
                    &binding.file,
                    &binding.proof,
                    &plan,
                    &binding.caller,
                )?;
                // A new plan starts with no attempt counted.
                self.forget_binding_attempts(&binding);
                self.replay(&binding, &directory, cancel, &check, waited)
            },
        )?;
        JOURNALED.set(Self::journaled(turn, expected)?);
        Ok(result)
    }
    /// Whether the capture on this thread has already put this turn into the journal, for this person and
    /// workspace. The step after the cards then does not do it again: no other lease, no other look at every
    /// journal. In another capture, a resumed one too, this is false.
    pub(super) fn has(
        &self,
        turn: &TurnRecord,
        expected: &RequestContext,
    ) -> Result<bool, EngineError> {
        let Some(this) = Self::journaled(turn, expected)? else {
            return Ok(false);
        };
        Ok(JOURNALED.with(|journaled| journaled.borrow().as_ref() == Some(&this)))
    }
    fn journaled(
        turn: &TurnRecord,
        expected: &RequestContext,
    ) -> Result<Option<(u64, String)>, EngineError> {
        let Some(scope) = crate::store::durability::scope_id() else {
            return Ok(None);
        };
        let turn = crate::capture::replay_guard::turn_key_of(turn)?;
        let (person, workspace) = (&expected.owner_user_id, &expected.workspace_key);
        Ok(Some((scope, format!("{person}|{workspace}|{turn}"))))
    }
    fn forget_binding_attempts(&self, binding: &Binding) {
        if let Some(digest) = binding
            .file
            .strip_prefix("native-capture-pending-")
            .and_then(|name| name.strip_suffix(".json"))
        {
            self.forget_attempts(&binding.layout.canonical, digest);
        }
    }
    /// Resume this principal's pending plan. No ownerless or foreign pending state is adopted.
    pub fn recover(
        &self,
        principal: &Principal,
        agent: &AgentContext,
        cancel: &Cancel,
    ) -> Result<usize, EngineError> {
        cancel.check()?;
        let binding = self.bind(principal, agent)?;
        let Some(directory) = self.directory(&binding, false)? else {
            return Ok(0);
        };
        if journal_io::read_plan(&directory, &binding.file, &binding.proof, cancel)?.is_none() {
            return Ok(0);
        }
        let limits = cancel.into();
        self.with_locks(&binding, &directory, principal, agent, limits, |check| {
            super::revision_io::guard_pending(&directory, cancel)?;
            self.replay(&binding, &directory, cancel, check, true)
                .map(|r| r.total())
        })
    }
    /// Authorized composition under the existing native and interoperable Neo writer leases.
    pub(super) fn transaction<T>(
        &self,
        turn: &TurnRecord,
        expected: &RequestContext,
        cancel: &Cancel,
        action: impl FnOnce(
            &TrustedDirectory,
            &Ownership,
            &str,
            &dyn Fn() -> Result<(), EngineError>,
        ) -> Result<T, EngineError>,
    ) -> Result<T, EngineError> {
        turn.cancel.check()?;
        if turn.agent_id != expected.agent_id || turn.incognito {
            return Err(StoreError::InvalidInput.into());
        }
        self.with_writer(
            &turn.principal,
            &turn.agent,
            expected,
            cancel,
            &|| {
                turn.cancel.check()?;
                Ok(())
            },
            action,
        )
    }

    /// Restored metadata is only a candidate identity: current host binding/policy must prove it.
    pub(super) fn authorize_caller(
        &self,
        caller: &super::caller::Caller,
        proof: &Ownership,
        cancel: &Cancel,
    ) -> Result<RequestContext, EngineError> {
        cancel.check()?;
        let binding = self.bind(&caller.principal, &caller.agent)?;
        if &binding.proof != proof {
            return Err(StoreError::InvalidInput.into());
        }
        Ok(binding.ctx)
    }
    fn with_locks<T>(
        &self,
        binding: &Binding,
        directory: &TrustedDirectory,
        principal: &Principal,
        agent: &AgentContext,
        limits: Limits<'_>,
        action: impl FnOnce(&dyn Fn() -> Result<(), EngineError>) -> Result<T, EngineError>,
    ) -> Result<T, EngineError> {
        let cancel = limits.cancel;
        self.with_leases(binding, directory, principal, agent, limits, |check| {
            // Active durable plans must settle before compaction can remove source evidence.
            self.cap_when_settled(binding, directory, cancel, check)?;
            let result = action(check)?;
            self.cap_when_settled(binding, directory, cancel, check)?;
            Ok(result)
        })
    }
    fn with_leases<T>(
        &self,
        binding: &Binding,
        directory: &TrustedDirectory,
        principal: &Principal,
        agent: &AgentContext,
        limits: Limits<'_>,
        action: impl FnOnce(&dyn Fn() -> Result<(), EngineError>) -> Result<T, EngineError>,
    ) -> Result<T, EngineError> {
        let cancel = limits
            .cancel
            .limited_to(Instant::now() + Duration::from_secs(300));
        self.check(binding, principal, agent, &cancel)?;
        let locks = directory.create_child(".native-capture-leases")?;
        // RE-D163: a Neo step waits for the workspace lease and the Neo write lock no longer
        // than the pin's Neo budget, whatever its caller's own budget is. A holder that does
        // not let go defers this step (a cancellation, which is transient); it never holds
        // up the turn's rows or ends the turn as aborted. An embedding drain holds up nobody
        // and brings a limit of its own.
        let wait = match limits.wait {
            Some(wait) => wait.clone(),
            None => cancel.limited_to(Instant::now() + neo_budget(self.host.as_ref())),
        };
        #[cfg(test)]
        use crate::capture::isolation_probe::{budget, event, Phase, Span};
        #[cfg(test)]
        event(
            directory.path(),
            "Neo workspace lease requested",
            budget(wait.remaining()),
        );
        let kernel = kernel_lock::acquire(&locks, "workspace", &wait, &mut || {});
        #[cfg(test)]
        event(
            directory.path(),
            "Neo workspace lease returned",
            format_args!("{:?}", kernel.as_ref().err()),
        );
        let kernel = kernel?;
        #[cfg(test)]
        event(
            directory.path(),
            "Neo write lock requested",
            budget(wait.remaining()),
        );
        let neo: LockGuard = loop {
            #[cfg(test)]
            let attempt = Span::start(directory.path(), Phase::Attempt);
            self.check(binding, principal, agent, &wait)?;
            directory.assert_unchanged()?;
            if let Some(guard) = Lock::try_acquire_neo(
                &directory.path().join(".neo-write.lock"),
                Duration::from_secs(300),
            )? {
                break guard;
            }
            #[cfg(test)]
            drop(attempt);
            std::thread::sleep(Duration::from_millis(5));
        };
        #[cfg(test)]
        event(
            directory.path(),
            "Neo write lock acquired",
            budget(wait.remaining()),
        );
        #[cfg(test)]
        let _held = Span::start(directory.path(), Phase::Held);
        // The host is asked last: when nothing but its answer is missing, the leases are held.
        let check = || -> Result<(), EngineError> {
            #[cfg(test)]
            let _checking = Span::start(directory.path(), Phase::Check);
            cancel.check()?;
            directory.assert_in_step()?;
            locks.assert_in_step()?;
            kernel.check(&locks)?;
            if !neo.is_neo_owned() {
                return Err(StoreError::Unavailable.into());
            }
            self.check(binding, principal, agent, &cancel)
        };
        check()?;
        action(&check)
    }
    /// The deletions on record ([`CapturePolicy::forgotten`]), as they are now.
    pub(in crate::neo) fn forgotten(
        &self,
        context: &RequestContext,
    ) -> Result<Forgotten, EngineError> {
        self.policy.forgotten(context)
    }
    /// Run `action` as the only embedding drain of this caller's workspace, in this process
    /// or another; `None` when another one works there. Only a caller that brings a `wait`
    /// gives it that long to end. This lease is a drain's own: it is taken before the
    /// workspace lease and keeps no other writer waiting. It is a lock of the operating
    /// system, so it ends with its process. The check given to `action` covers the lease, the
    /// directory, the binding and the policy.
    pub(in crate::neo) fn with_drain_lease<T>(
        &self,
        principal: &Principal,
        agent: &AgentContext,
        expected: &RequestContext,
        wait: Option<&Cancel>,
        cancel: &Cancel,
        action: impl FnOnce(&Beside<'_>) -> Result<T, EngineError>,
    ) -> Result<Option<T>, EngineError> {
        cancel.check()?;
        let binding = self.bind(principal, agent)?;
        if &binding.ctx != expected {
            return Err(StoreError::InvalidInput.into());
        }
        let directory = self
            .directory(&binding, true)?
            .ok_or(StoreError::Unavailable)?;
        let locks = directory.create_child(".native-capture-leases")?;
        let lease = match wait {
            None => kernel_lock::try_acquire(&locks, "embedding-drain")?,
            Some(wait) => match kernel_lock::acquire(&locks, "embedding-drain", wait, &mut || {}) {
                Err(EngineError::Cancelled(_)) if !cancel.is_cancelled() => None,
                lease => Some(lease?),
            },
        };
        let Some(lease) = lease else {
            return Ok(None);
        };
        let check = || -> Result<(), EngineError> {
            self.check(&binding, principal, agent, cancel)?;
            directory.assert_in_step()?;
            locks.assert_in_step()?;
            Ok(lease.check(&locks)?)
        };
        check()?;
        action(&Beside {
            dir: &directory,
            ctx: &binding.ctx,
            proof: &binding.proof,
            check: &check,
            journal: self,
        })
        .map(Some)
    }
    /// The deletions on record, for a plan that waits: one that cannot be read leaves the plan
    /// where it is, it does not refuse it.
    pub(in crate::neo) fn forgotten_of_plan(
        &self,
        context: &RequestContext,
    ) -> Result<Forgotten, EngineError> {
        self.forgotten(context).map_err(|error| match error {
            EngineError::Store(StoreError::Corrupt) => StoreError::Unavailable.into(),
            error => error,
        })
    }
    /// Finish the decision that was cut off in the workspace with this key.
    pub(crate) fn finish_revision_of(
        &self,
        workspace: &str,
        cancel: &Cancel,
    ) -> Result<bool, EngineError> {
        self.finish_revision(&Layout::for_key(workspace).canonical, cancel)
    }
    /// Give the root its ID, and its files from before that. Done when the engine starts, so no
    /// capture waits for the syncs.
    pub(in crate::neo) fn settle_root(&self) -> Result<(), EngineError> {
        self.root.assert_unchanged()?;
        self.root_id.settle(&self.root, &NeoFiles).map(drop)
    }
    /// Only the second half of [`Self::settle_root`]: a root without files stays as it is.
    pub(in crate::neo) fn adopt_files(&self) -> Result<(), EngineError> {
        self.root.assert_unchanged()?;
        self.root_id.peek(&self.root, &NeoFiles).map(drop)
    }
    /// Write the prepared plan, and after it every one that waits for its place. `waited` says
    /// that messages of the plan may have been forgotten since it was prepared.
    fn replay(
        &self,
        binding: &Binding,
        directory: &TrustedDirectory,
        cancel: &Cancel,
        check: &dyn Fn() -> Result<(), EngineError>,
        waited: bool,
    ) -> Result<JournalResult, EngineError> {
        let mut done = self.replay_one(binding, directory, cancel, check, waited)?;
        while Self::next_waiting(binding, directory, check)? {
            done.add(&self.replay_one(binding, directory, cancel, check, true)?);
        }
        Ok(done)
    }
    /// Put the next waiting plan in the place of the settled one ([`super::root_adoption`]).
    fn next_waiting(
        binding: &Binding,
        directory: &TrustedDirectory,
        check: &dyn Fn() -> Result<(), EngineError>,
    ) -> Result<bool, EngineError> {
        let own = binding
            .file
            .strip_prefix(CAPTURE)
            .and_then(|name| name.strip_suffix(".json"))
            .ok_or(StoreError::Corrupt)?;
        let Some((waiting, next)) = root_adoption::next_waiting(directory, own, WAITING_CAPTURE)?
        else {
            return Ok(false);
        };
        check()?;
        waiting.assert_unchanged()?;
        directory.assert_unchanged()?;
        std::fs::rename(
            waiting.path().join(next),
            directory.path().join(&binding.file),
        )
        .map_err(StoreError::from)?;
        waiting.sync_entries()?;
        directory.sync_entries()?;
        Ok(true)
    }
    fn replay_one(
        &self,
        binding: &Binding,
        directory: &TrustedDirectory,
        cancel: &Cancel,
        check: &dyn Fn() -> Result<(), EngineError>,
        waited: bool,
    ) -> Result<JournalResult, EngineError> {
        let Some(plan) = journal_io::read_plan(directory, &binding.file, &binding.proof, cancel)?
        else {
            return Ok(JournalResult::default());
        };
        if plan.records.iter().all(Vec::is_empty) {
            return Ok(JournalResult::default());
        }
        let caller = super::caller::decode(&plan.caller)?;
        let original = self.authorize_caller(&caller, &binding.proof, cancel)?;
        // The check of the leases proves the caller they were taken for. A plan of that very caller needs no
        // proof of its own beside it; everybody else's does, at every step.
        let of_another = plan.caller != binding.caller;
        let check = || -> Result<(), EngineError> {
            check()?;
            if of_another && self.authorize_caller(&caller, &binding.proof, cancel)? != original {
                return Err(StoreError::InvalidInput.into());
            }
            Ok(())
        };
        check()?;
        let (mut plan, caller) = (plan.records, plan.caller);
        if waited {
            without_forgotten(&mut plan, &self.forgotten_of_plan(&original)?)?;
        }
        let existing = preflight(directory, &plan, &original, cancel)?;
        let mut counts = [0; 5];
        directory.publish_jsonl(|publication| {
            for (index, group) in plan.iter().enumerate() {
                if let Some(bytes) = journal_io::bytes(directory, FILES[index], cancel)? {
                    let committed = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
                    if committed < bytes.len() {
                        check()?;
                        // RY-B2 handoff 4: cut inside the publication, so the file is
                        // rechecked around the directory sync even without a new row.
                        publication.truncate_tail(
                            FILES[index],
                            bytes.len() as u64,
                            committed as u64,
                        )?;
                    }
                }
                let mut ids = existing[index]
                    .iter()
                    .map(|(id, _)| id.clone())
                    .collect::<std::collections::HashSet<_>>();
                for row in group {
                    if ids.insert(journal_io::id(row)?) {
                        check()?;
                        publication.append(FILES[index], row, journal_io::MAX_BYTES)?;
                        counts[index] += 1;
                    }
                }
                if !group.is_empty() {
                    check()?;
                    // A newly appended line already synced this file. If any
                    // plan rows were only observed, a prior writer may have died before its sync.
                    if counts[index] != group.len() {
                        publication.confirm_existing(FILES[index])?;
                    }
                }
            }
            check()
        })?;
        // Rebuild from current authoritative candidates, never the stale plan's candidate snapshot.
        // The global index intentionally outlives capped journal history. Preserve its older
        // entries, then merge current source revisions by time so replay cannot resurrect a card.
        // RY-B4: advanced from the verified offset of the previous rebuild when it applies.
        let index = super::candidate_projection::rebuild(directory, &[], cancel)?;
        check()?;
        let compatibility = super::journal_index::project(directory, cancel)?;
        if write_json(&compatibility).len() + 1 > journal_io::MAX_BYTES {
            return Err(StoreError::Corrupt.into());
        }
        check()?;
        // RS1b (R-CAP-3): both projections are computed; the seal goes before the derived
        // files it describes.
        super::derived_seal::write(directory, cancel)?;
        check()?;
        if journal_io::bytes(directory, "candidate-index.jsonl", cancel)?.as_deref()
            != Some(index.as_bytes())
        {
            directory.assert_unchanged()?;
            atomic_write(
                &directory.path().join("candidate-index.jsonl"),
                index.as_bytes(),
            )
            .map_err(StoreError::from)?;
        }
        check()?;
        directory.assert_unchanged()?;
        crate::store::state_file::StateFile::store(
            &directory.path().join("record-index.json"),
            &compatibility,
        )?;
        // R-CAP-7: the dedupe evidence is no longer copied on every capture. Live rows are
        // their own evidence; a cap or retention preserves rows before removing them.
        check()?;
        journal_io::write_plan(
            directory,
            &binding.file,
            &binding.proof,
            &vec![Vec::new(); FILES.len()],
            // Whose queue entries these were: a drain that never came is made up for with it
            // ([`waiting_callers`]). The entries themselves name an owner, not a caller.
            &caller,
        )?;
        Ok(JournalResult {
            turns: counts[0],
            candidates: counts[1],
            reactions: counts[2],
            behavior: counts[3],
            queued: counts[4],
        })
    }
}

/// Take the forgotten messages out of a plan, with all that was derived from them.
fn without_forgotten(plan: &mut [Vec<Json>], forgotten: &Forgotten) -> Result<(), StoreError> {
    let [sources @ .., queue] = plan else {
        return Err(StoreError::Corrupt);
    };
    let kinds = [
        RecordKind::Turns,
        RecordKind::Candidates,
        RecordKind::Reactions,
        RecordKind::Behavior,
    ];
    let mut gone = std::collections::HashSet::new();
    for (kind, rows) in kinds.into_iter().zip(sources) {
        let mut kept = Vec::new();
        for row in rows.drain(..) {
            if forgotten.hides(kind, &row) {
                gone.insert(journal_io::id(&row)?);
            } else {
                kept.push(row);
            }
        }
        *rows = kept;
    }
    queue.retain(|row| {
        !matches!(super::merged_order::field(row, "targetId"), Some(Json::String(id)) if gone.contains(id))
    });
    Ok(())
}

/// Each source's existing rows as `(id, owned)` facts, after validating the plan.
type Existing = Vec<Arc<Vec<super::journal_memo::Owned>>>;

fn preflight(
    directory: &TrustedDirectory,
    plan: &[Vec<Json>],
    ctx: &RequestContext,
    cancel: &Cancel,
) -> Result<Existing, EngineError> {
    let mut existing = Vec::new();
    // Validate the complete plan and every collision before any source journal mutation.
    for (index, group) in plan.iter().enumerate() {
        let bytes = journal_io::bytes(directory, FILES[index], cancel)?.unwrap_or_default();
        // RY-B4: the rows and their ownership come from the verified offset of the last read.
        let (_, rows) =
            super::journal_memo::owned(&directory.path().join(FILES[index]), &bytes, ctx, cancel)?;
        let mut ids = std::collections::HashMap::new();
        for (id, owned) in rows.iter() {
            ids.entry(id.clone())
                .and_modify(|v| *v &= *owned)
                .or_insert(*owned);
        }
        let mut count = rows.len();
        let mut size = bytes.len();
        for row in group {
            cancel.check()?;
            if !journal_io::owned(row, ctx) {
                return Err(StoreError::Corrupt.into());
            }
            let id = journal_io::id(row)?;
            match ids.insert(id, true) {
                Some(false) => return Err(StoreError::InvalidInput.into()),
                Some(true) => (),
                None => {
                    count += 1;
                    size += write_json(row).len() + 1;
                }
            }
            if count > journal_io::MAX_ROWS || size > journal_io::MAX_BYTES {
                return Err(StoreError::InvalidInput.into());
            }
        }
        existing.push(rows);
    }
    Ok(existing)
}
