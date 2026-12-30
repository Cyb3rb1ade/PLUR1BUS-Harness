//! Lazy process-owned writer pools. Opening a table grants no row authority.
use crate::{
    context::RequestContext,
    contract::{
        AgentId, AgentStoreHandle, Cancel, EngineConfig, EngineError, MemoryShareTarget,
        StoreError, VectorSpaceIdentity,
    },
    ops::{
        context::{deletions_refusal, origin_refusal, refuse_unverified_sources},
        import::ImportStores,
        memory::{ReadSource, ReadStores},
        private_routes::PrivateMemoryStores,
        rebind::RebindStores,
        reembedding::activation::Activation,
        routes::MemoryStores,
        sharing::SharedStores,
        unimport::UnimportStores,
        write::MutationStores,
    },
    recall::{
        namespaces::NamespaceStores,
        origin::{OriginFilter, RequestTables},
    },
    store::{imported_deletions, shared_pool::SharedPool, Store},
};
use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

const IDLE_STORES_PER_ROUTE: usize = 8;
/// How long a request waits for a generation that is being brought into use.
const ACTIVATION_PATIENCE: Duration = Duration::from_secs(2);
/// How long closing waits for that work to end. It looks for a cancellation between two steps.
const ACTIVATION_STOP: Duration = Duration::from_secs(10);

/// The pools a context-level look of the read lock uses (R-Ü9-5b). Recall and
/// comparison hand over the pools they read instead (R-Ü9-5d).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Reads {
    /// Warm-up whose sources could not be leased: private routes and shared
    /// pools from the read-only warm pools.
    Warm,
    /// Listing, showing, promotion and expand: private routes and shared pools.
    Visible,
    /// R-RS2-0b: proposals and curation. As [`Self::Visible`], but they answer
    /// from journals, so private pools that fail to open refuse.
    Journals,
}

/// R-Ü9-5d: the private store foreground recall reads its reminder rows from, as
/// the read lock looked at it. Recall reads reminders only through this.
pub(super) struct CheckedPrivate(Result<Option<Arc<Store>>, StoreError>);

impl CheckedPrivate {
    /// Nothing looked at, nothing to read: recall then serves no reminder rows.
    pub(super) fn none() -> Self {
        Self(Ok(None))
    }
}

impl MutationStores for CheckedPrivate {
    fn existing_private(&self, _: &RequestContext) -> Result<Option<Arc<Store>>, StoreError> {
        self.0.clone()
    }
}

fn store_failure(error: EngineError) -> StoreError {
    match error {
        EngineError::Store(error) => error,
        _ => StoreError::Unavailable,
    }
}

#[derive(Default)]
struct State {
    pools: Option<Arc<NamespaceStores>>,
    memory_routes: Option<Arc<MemoryStores>>,
    warm_pools: Option<Arc<NamespaceStores>>,
    warm_routes: Option<Arc<MemoryStores>>,
    recovered: bool,
    /// The cards that had to be closed once more before the store could be read, by agent.
    closed_on_opening: Vec<(String, String)>,
    agents: BTreeSet<String>,
    closed: bool,
}

pub(super) struct EngineStores {
    config: EngineConfig,
    base: Option<PathBuf>,
    identity: VectorSpaceIdentity,
    fingerprint: String,
    state: Mutex<State>,
    count: AtomicUsize,
    clock: Arc<dyn Fn() -> i64 + Send + Sync>,
    cancel: Cancel,
    /// Another generation than the last one has to get what it lacks before it is opened (Ü78).
    activation: Option<Activation>,
    /// The file that stands for a store that came from a backup and is not brought up to date yet.
    restored: Option<PathBuf>,
    /// The shared-pool support the last share decision found (RE-D165): 0 not decided yet,
    /// 1 supported, 2 confirmed unsafe root. Status reads it without any lock.
    shared: AtomicU8,
}
impl EngineStores {
    pub(super) fn new(
        config: EngineConfig,
        base: Option<PathBuf>,
        identity: VectorSpaceIdentity,
        fingerprint: String,
        clock: Arc<dyn Fn() -> i64 + Send + Sync>,
        cancel: Cancel,
    ) -> Self {
        Self {
            config,
            base,
            identity,
            fingerprint,
            state: Mutex::default(),
            count: AtomicUsize::new(0),
            clock,
            cancel,
            activation: None,
            restored: None,
            shared: AtomicU8::new(0),
        }
    }
    pub(super) fn with_activation(mut self, activation: Option<Activation>) -> Self {
        self.activation = activation;
        self
    }
    /// Whether the selected generation has all that the last one had. Every way to its tables asks
    /// this first, and before it locks the state, as the answer may take a moment.
    pub(super) fn ready(&self, limit: Duration) -> Result<(), EngineError> {
        match &self.activation {
            Some(activation) => activation.ready(limit),
            None => Ok(()),
        }
    }
    /// Look for the file that a restore leaves in the host's state directory.
    pub(super) fn with_restore_marker(mut self, marker: PathBuf) -> Self {
        self.restored = Some(marker);
        self
    }
    pub(super) fn open(self: &Arc<Self>, agent: &AgentId) -> Result<AgentStoreHandle, EngineError> {
        // Contract AgentId is broader than the physical store segment grammar.
        let id = crate::context::safe_agent_id(&agent.to_string()).map_err(|_| {
            EngineError::Invalid {
                field: "agentId".into(),
                message: "invalid store agent ID".into(),
            }
        })?;
        self.ready(ACTIVATION_PATIENCE)?;
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        let pools = self
            .namespaces(&mut state, true)?
            .ok_or(StoreError::Unavailable)?;
        pools.write_store(&id)?;
        state.agents.insert(id.clone());
        self.count.store(state.agents.len(), Ordering::Release);
        let weak = Arc::downgrade(self);
        let closed = AtomicBool::new(false);
        Ok(AgentStoreHandle {
            agent_id: agent.clone(),
            close: Box::new(move || {
                if closed.load(Ordering::Acquire) {
                    return Ok(());
                }
                if let Some(owner) = weak.upgrade() {
                    let mut state = owner.state.lock().map_err(|_| StoreError::Unavailable)?;
                    if !closed.swap(true, Ordering::AcqRel) {
                        state.agents.remove(&id);
                        owner.count.store(state.agents.len(), Ordering::Release);
                    }
                }
                Ok(())
            }),
        })
    }
    fn namespaces(
        &self,
        state: &mut State,
        create_root: bool,
    ) -> Result<Option<Arc<NamespaceStores>>, EngineError> {
        if state.closed {
            return Err(EngineError::NotAvailable {
                reason: "closed".into(),
            });
        }
        self.cancel.check()?;
        let base = self.base.as_ref().ok_or_else(|| EngineError::Invalid {
            field: "baseDbPath".into(),
            message: "resolved store path required".into(),
        })?;
        if state.pools.is_none() {
            let pools = if self.config.reembedding.is_some() {
                Some(NamespaceStores::open_generation(
                    base,
                    &self.config,
                    &self.identity,
                    &self.fingerprint,
                    IDLE_STORES_PER_ROUTE,
                )?)
            } else if create_root {
                Some(NamespaceStores::open(
                    base,
                    &self.config,
                    &self.identity,
                    IDLE_STORES_PER_ROUTE,
                )?)
            } else {
                NamespaceStores::open_existing(
                    base,
                    &self.config,
                    &self.identity,
                    IDLE_STORES_PER_ROUTE,
                )?
            };
            state.pools = pools.map(Arc::new);
        }
        let Some(pools) = &state.pools else {
            return Ok(None);
        };
        if !state.recovered {
            // Before S5, which gives up a deletion whose card it still finds.
            let restored = self.restored.as_ref().is_some_and(|marker| marker.exists());
            let caught_up =
                crate::ops::catch_up::on_opening(base, &self.config, restored, &self.cancel)?;
            state.closed_on_opening.extend(caught_up);
            let lookup = crate::ops::tombstones::NamespaceGenerationLookup::new(pools.clone());
            let report =
                crate::ops::tombstones::reconcile(base, &lookup, (self.clock)(), &self.cancel)?;
            if !report.errors.is_empty() || !report.registry_errors.is_empty() {
                return Err(EngineError::NotAvailable {
                    reason: "startup-recovery-incomplete".into(),
                });
            }
            state.recovered = true;
        }
        self.cancel.check()?;
        Ok(Some(pools.clone()))
    }

    fn memory_routes(&self) -> Result<Option<Arc<MemoryStores>>, StoreError> {
        self.ready(ACTIVATION_PATIENCE).map_err(store_failure)?;
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        let Some(pools) = self.namespaces(&mut state, false).map_err(store_failure)? else {
            return Ok(None);
        };
        if state.memory_routes.is_none() {
            state.memory_routes = Some(self.compose_read_routes(pools)?);
        }
        Ok(state.memory_routes.clone())
    }

    fn compose_read_routes(
        &self,
        pools: Arc<NamespaceStores>,
    ) -> Result<Arc<MemoryStores>, StoreError> {
        let shared = SharedPool::open(pools.base(), &self.identity, IDLE_STORES_PER_ROUTE)?
            .with_parent_pins(pools.root_pins())?;
        Ok(Arc::new(MemoryStores::new(
            PrivateMemoryStores::new(pools),
            Arc::new(shared),
        )))
    }

    /// The write-capable process pools after S5 recovery, as the pin's recall leases its writer.
    pub(super) fn recall_pools(&self) -> Result<Arc<NamespaceStores>, EngineError> {
        self.ready(ACTIVATION_PATIENCE)?;
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        self.namespaces(&mut state, true)?
            .ok_or_else(|| StoreError::Unavailable.into())
    }

    /// The process pools after S5 recovery, without establishing a missing store root
    /// (RE-D170 reapply): `None` when the configured layout does not exist yet.
    pub(super) fn existing_pools(&self) -> Result<Option<Arc<NamespaceStores>>, EngineError> {
        self.ready(ACTIVATION_PATIENCE)?;
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        self.namespaces(&mut state, false)
    }

    /// The cards that were closed once more when the store was opened, each time once.
    pub(super) fn closed_on_opening(&self) -> Vec<(String, String)> {
        let state = self.state.lock();
        state.map_or_else(
            |_| Vec::new(),
            |mut state| std::mem::take(&mut state.closed_on_opening),
        )
    }

    /// Refuse while nobody can say what was deleted in this store.
    pub(super) fn require_deletions(&self) -> Result<(), EngineError> {
        match self.existing_pools() {
            Err(error) if crate::ops::catch_up::is_refusal(&error) => Err(error),
            _ => Ok(()),
        }
    }

    pub(super) fn configured_base(&self) -> Option<&std::path::Path> {
        self.base.as_deref()
    }

    /// Bind fresh, read-only routes without writer recovery or a process-wide lease cache.
    pub(super) fn diagnostic_routes(&self) -> Result<Option<NamespaceStores>, StoreError> {
        let base = self.base.as_deref().ok_or(StoreError::Unavailable)?;
        if self.cancel.is_cancelled() || self.ready(ACTIVATION_PATIENCE).is_err() {
            return Err(StoreError::Unavailable);
        }
        NamespaceStores::open_for_warm(
            base,
            &self.config,
            &self.identity,
            &self.fingerprint,
            IDLE_STORES_PER_ROUTE,
        )
    }

    /// The read-only pools of warm-up and comparison. They deliberately do not invoke
    /// write-capable S5 recovery. `None` when the configured layout does not exist yet.
    fn warm_pools(&self, state: &mut State) -> Result<Option<Arc<NamespaceStores>>, StoreError> {
        // Without waiting: a warm-up that comes too early is repeated.
        if state.closed || self.cancel.is_cancelled() || self.ready(Duration::ZERO).is_err() {
            return Err(StoreError::Unavailable);
        }
        if state.warm_pools.is_none() {
            let base = self.base.as_deref().ok_or(StoreError::Unavailable)?;
            state.warm_pools = NamespaceStores::open_for_warm(
                base,
                &self.config,
                &self.identity,
                &self.fingerprint,
                IDLE_STORES_PER_ROUTE,
            )?
            .map(Arc::new);
        }
        Ok(state.warm_pools.clone())
    }

    fn warm_routes(&self) -> Result<Option<Arc<MemoryStores>>, StoreError> {
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        if state.warm_routes.is_none() {
            let Some(pools) = self.warm_pools(&mut state)? else {
                return Ok(None);
            };
            state.warm_routes = Some(self.compose_read_routes(pools)?);
        }
        Ok(state.warm_routes.clone())
    }

    pub(super) fn warm_sources(
        &self,
        context: &RequestContext,
    ) -> Result<Vec<ReadSource>, StoreError> {
        match self.warm_routes()? {
            Some(routes) => routes.sources(context),
            None => Ok(Vec::new()),
        }
    }

    /// R-Ü9-5d for foreground recall, with the recall's own request context: the
    /// private sources of the very pools its pipeline reads, the private store
    /// its reminder rows come from (handed over as [`CheckedPrivate`]) and, as
    /// before, the readable shared pools. Nothing here asks the host.
    ///
    /// The one place where the lock opens (RS2-11a). A table that a plugin wrote is admitted if `origin`,
    /// the check of this request, says that it takes it on, and if its deletion records are here. The
    /// recall has to be served through the same `origin`.
    pub(super) fn admit_recall(
        &self,
        pools: &Arc<NamespaceStores>,
        context: &RequestContext,
        origin: &mut OriginFilter,
    ) -> Result<(CheckedPrivate, RequestTables), EngineError> {
        let sources = Self::leased_private(pools, context)?;
        let mut locked = Vec::new();
        for source in &sources {
            Self::note_locked(&source.store, &mut locked)?;
        }
        let sources = Self::with_shared(sources, self.memory_routes(), context);
        let reminders =
            MutationStores::existing_private(&PrivateMemoryStores::new(pools.clone()), context);
        if let Ok(Some(store)) = &reminders {
            Self::note_locked(store, &mut locked)?;
        }
        if !locked.is_empty() || self.shared_origin_unverified(context, false) {
            // Every table there is has to be known, the shared ones too.
            let Some(tables) = &sources else {
                return Err(origin_refusal());
            };
            for table in tables {
                Self::note_locked(table, &mut locked)?;
            }
            if !origin.may_open_imported() {
                return Err(origin_refusal());
            }
            let base = self.base.as_deref().ok_or(StoreError::Unavailable)?;
            let known = imported_deletions::taken_over(base, pools.base(), &locked);
            if !known || !origin.open_imported() {
                return Err(deletions_refusal());
            }
        }
        Ok((CheckedPrivate(reminders), sources))
    }

    /// Remember a table that a plugin wrote. One that cannot be looked at refuses.
    fn note_locked(store: &Arc<Store>, locked: &mut Vec<Arc<Store>>) -> Result<(), EngineError> {
        match store.origin_unverified_now() {
            Ok(false) => {}
            Ok(true) => locked.push(store.clone()),
            Err(_) => return Err(origin_refusal()),
        }
        Ok(())
    }

    /// R-Ü9-5d for comparison: the private sources of its read-only pools. The shared pools for the
    /// origin check are opened beside them, so that no writer pool and no recovery is started.
    pub(super) fn admit_private(
        &self,
        pools: &Arc<NamespaceStores>,
        context: &RequestContext,
    ) -> Result<RequestTables, EngineError> {
        let sources = Self::checked_private(pools, context)?;
        let routes = self.compose_read_routes(pools.clone()).map(Some);
        Ok(Self::with_shared(sources, routes, context))
    }

    /// The private sources of the pools a read path reads, looked at in the table as it is now. A
    /// source that cannot be leased or looked at refuses.
    fn checked_private(
        pools: &Arc<NamespaceStores>,
        context: &RequestContext,
    ) -> Result<Vec<ReadSource>, EngineError> {
        let sources = Self::leased_private(pools, context)?;
        refuse_unverified_sources(&sources)?;
        Ok(sources)
    }

    fn leased_private(
        pools: &Arc<NamespaceStores>,
        context: &RequestContext,
    ) -> Result<Vec<ReadSource>, EngineError> {
        PrivateMemoryStores::new(pools.clone())
            .sources(context)
            .map_err(|_| origin_refusal())
    }

    /// The tables the origin check looks at. Recall does not read the shared pools, but a copy of a
    /// card there may be the stricter one, and plugin columns there put the request under the check
    /// (RS2-3). `None` when a shared pool is there and cannot be opened.
    fn with_shared(
        mut sources: Vec<ReadSource>,
        routes: Result<Option<Arc<MemoryStores>>, StoreError>,
        context: &RequestContext,
    ) -> RequestTables {
        if let Some(routes) = routes.ok()? {
            sources.extend(routes.shared_sources(context).ok()?);
        }
        Some(sources.into_iter().map(|source| source.store).collect())
    }

    /// R-Ü9-5d for warm-up: exactly the sources it leased and reads. When they
    /// could not be leased, warm-up reads nothing and fails; the private routes
    /// are then still looked at on their own (R-Ü9-5b), so a broken shared pool
    /// never hides a private store with the columns.
    pub(super) fn admit_warm(
        &self,
        leased: &Result<Vec<ReadSource>, StoreError>,
        context: &RequestContext,
    ) -> Result<(), EngineError> {
        match leased {
            Ok(sources) => refuse_unverified_sources(sources),
            Err(_) => match self.origin_unverified_for(context, Reads::Warm) {
                Ok(false) => Ok(()),
                Ok(true) | Err(_) => Err(origin_refusal()),
            },
        }
    }

    /// R-Ü9-5b: whether a store the given entry reads carries plugin columns.
    /// The private routes and the shared pools are looked at independently, each
    /// from the pools the entry itself reads, and always against the table as it
    /// is now (a pooled handle keeps its open-time schema).
    ///
    /// `Ok(false)` only when every source that could be looked at is clean and
    /// the rest is not read by the entry or fails inside the entry's own read
    /// path before it returns anything: no store root, a closed or cancelled
    /// engine, pools that do not open (the read path opens the same pools), a
    /// shared pool that does not open. A private store that cannot be looked at
    /// is an error, which the gate turns into the refusal. So are, for
    /// [`Reads::Journals`], a closed or cancelled engine and private pools that
    /// fail to open: those lists would answer.
    pub(super) fn origin_unverified_for(
        &self,
        context: &RequestContext,
        reads: Reads,
    ) -> Result<bool, StoreError> {
        let warm = reads == Reads::Warm;
        if self.base.is_none() {
            return Ok(false);
        }
        if !warm {
            // Never taken for a store without sources: the read behind this gate may find it open.
            self.ready(ACTIVATION_PATIENCE).map_err(store_failure)?;
        }
        let pools = {
            let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
            if reads != Reads::Journals && (state.closed || self.cancel.is_cancelled()) {
                return Ok(false);
            }
            let pools = match reads {
                Reads::Warm => self.warm_pools(&mut state).ok().flatten(),
                Reads::Visible => self.namespaces(&mut state, false).ok().flatten(),
                // `Ok(None)`: there is no store yet, and the list stays open.
                Reads::Journals => match self.namespaces(&mut state, false) {
                    Ok(pools) => pools,
                    Err(_) => return Err(StoreError::Unavailable),
                },
            };
            match pools {
                Some(pools) => pools,
                None => return Ok(false),
            }
        };
        for source in PrivateMemoryStores::new(pools).sources(context)? {
            if source.store.origin_unverified_now()? {
                return Ok(true);
            }
        }
        Ok(self.shared_origin_unverified(context, warm))
    }

    /// The workspace and user pools, as far as they can be looked at. Foreground
    /// recall does not read them and is locked by them all the same; warm-up,
    /// listing and showing fail as a whole on a pool that does not open and
    /// return nothing.
    fn shared_origin_unverified(&self, context: &RequestContext, warm: bool) -> bool {
        let routes = if warm {
            self.warm_routes()
        } else {
            self.memory_routes()
        };
        let Ok(Some(routes)) = routes else {
            return false;
        };
        routes.shared_sources(context).is_ok_and(|sources| {
            sources
                .iter()
                .any(|source| source.store.origin_unverified_now().unwrap_or(false))
        })
    }

    fn writable_private(&self, context: &RequestContext) -> Result<Arc<Store>, StoreError> {
        self.ready(ACTIVATION_PATIENCE).map_err(store_failure)?;
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        let pools = self
            .namespaces(&mut state, true)
            .map_err(store_failure)?
            .ok_or(StoreError::Unavailable)?;
        pools.write_store(context.agent_id.as_str())
    }

    pub(super) fn close(&self) -> Result<(), EngineError> {
        if let Some(activation) = &self.activation {
            activation.stop(ACTIVATION_STOP);
        }
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        state.closed = true;
        state.agents.clear();
        self.count.store(0, Ordering::Release);
        state.memory_routes = None;
        state.warm_routes = None;
        state.warm_pools = None;
        state.pools = None;
        Ok(())
    }
    /// What the last share decision found ([`SharedStores::supported`], which every share,
    /// propose and accept asks first): `None` before the first one. No lock, store or host.
    pub(super) fn shared_support(&self) -> Option<bool> {
        match self.shared.load(Ordering::Acquire) {
            1 => Some(true),
            2 => Some(false),
            _ => None,
        }
    }
    pub(super) fn count(&self) -> usize {
        self.count.load(Ordering::Acquire)
    }
}

impl ReadStores for EngineStores {
    fn sources(&self, context: &RequestContext) -> Result<Vec<ReadSource>, StoreError> {
        match self.memory_routes()? {
            Some(routes) => routes.sources(context),
            None => Ok(Vec::new()),
        }
    }
}

impl MutationStores for EngineStores {
    fn existing_private(&self, context: &RequestContext) -> Result<Option<Arc<Store>>, StoreError> {
        match self.memory_routes()? {
            Some(routes) => routes.existing_private(context),
            None => Ok(None),
        }
    }
    /// The private store, every private route a job or the promotion reads,
    /// read-only ones included, and, as for the read gate, the readable shared
    /// pools. A writer's store that cannot be looked at fails the job; it is
    /// never run on a guess. A read route that cannot be leased or looked at
    /// counts as unverified: nothing is published from it, and a job's own
    /// upkeep of the writer's store goes on. Jobs read private rows, so a shared
    /// pool that does not open is not a source they could read.
    fn origin_unverified(&self, context: &RequestContext) -> Result<bool, StoreError> {
        if let Some(store) = self.existing_private(context)? {
            if store.origin_unverified_now()? {
                return Ok(true);
            }
        }
        if let Some(pools) = self.existing_pools().map_err(store_failure)? {
            let Ok(sources) = PrivateMemoryStores::new(pools).sources(context) else {
                return Ok(true);
            };
            if refuse_unverified_sources(&sources).is_err() {
                return Ok(true);
            }
        }
        Ok(self.shared_origin_unverified(context, false))
    }
}

impl ImportStores for EngineStores {
    fn existing(&self, context: &RequestContext) -> Result<Option<Arc<Store>>, StoreError> {
        self.existing_private(context)
    }

    fn writable(&self, context: &RequestContext) -> Result<Arc<Store>, StoreError> {
        self.writable_private(context)
    }
}

impl RebindStores for EngineStores {
    fn existing(&self, context: &RequestContext) -> Result<Option<Arc<Store>>, StoreError> {
        self.existing_private(context)
    }

    fn writable(&self, context: &RequestContext) -> Result<Arc<Store>, StoreError> {
        self.writable_private(context)
    }
}

impl UnimportStores for EngineStores {
    fn existing(&self, context: &RequestContext) -> Result<Option<Arc<Store>>, StoreError> {
        self.existing_private(context)
    }

    fn writable(&self, context: &RequestContext) -> Result<Arc<Store>, StoreError> {
        self.writable_private(context)
    }

    /// The same workspace and user pools the reads use. Without a namespace root there is no
    /// composed shared route, as for [`ReadStores::sources`]; an unusable route fails.
    fn shared_pools(&self, context: &RequestContext) -> Result<Vec<Arc<Store>>, StoreError> {
        match self.memory_routes()? {
            Some(routes) => routes.shared_pools(context),
            None => Ok(Vec::new()),
        }
    }
}

impl SharedStores for EngineStores {
    /// The routes are cloned out of the state lock first; their roots are checked without it.
    fn supported(&self) -> bool {
        let result = self.memory_routes().and_then(|routes| {
            routes
                .ok_or(StoreError::Unavailable)?
                .check_shared_support()
        });
        let status = match result {
            Ok(()) => 1,
            Err(StoreError::UntrustedPath) => 2,
            Err(_) => 0,
        };
        self.shared.store(status, Ordering::Release);
        status == 1
    }

    fn target(
        &self,
        context: &RequestContext,
        scope: MemoryShareTarget,
    ) -> Result<Arc<Store>, StoreError> {
        self.memory_routes()?
            .ok_or(StoreError::Unavailable)?
            .target(context, scope)
    }
}
