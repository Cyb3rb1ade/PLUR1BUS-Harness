//! RS1c (R-CAP-8, R-CAP-9): the capture's Neo embedding drain runs after the answer.
//!
//! A capture answers once its source journals and its embedding-queue entries are durable.
//! The drain that embeds those entries goes to the pipeline's lane:
//!
//! - One drain per agent at a time, and none while another works on the same workspace (only
//!   one drain at a time works there, and a second one would be left out). No agent waits behind another one's drain
//!   as long as fewer than [`MAX_RUNNING`] run; past that the agents take turns.
//! - At most one drain waits per owner ([`Owner`]). A drain works off its owner's whole
//!   backlog, so a further one that would only wait behind it is merged into it. What waits
//!   is therefore bounded by the owners, and holds no message text.
//!
//! Readers whose results depend on the embedded vectors (recall, warm-up, comparison) wait a
//! moment for the drains handed over for their agent and person before they started.
//!
//! A drain that never runs (a crash, a closing engine) leaves its queue entries pending;
//! the next drain of that owner, or the embedding-drain job, embeds them once (R-CAP-10).
//! Everything left out is logged, without content.
use crate::contract::Cancel;
use std::{
    collections::{HashMap, VecDeque},
    panic::AssertUnwindSafe,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError},
    thread,
    time::{Duration, Instant},
};

/// Drains that run at the same time in one pipeline. Each keeps an embedding provider busy,
/// and the workspace lease while it chooses and publishes; the rest of the engine must stay
/// responsive beside them.
pub(crate) const MAX_RUNNING: usize = 4;

type Key = (PathBuf, String, String);

/// Drains handed over and finished per store base, agent and person. Both only grow, so a
/// waiter's target stays meaningful whatever is handed over after it.
#[derive(Default)]
struct Registry {
    counts: Mutex<HashMap<Key, (u64, u64)>>,
    changed: Condvar,
}

fn registry() -> &'static Registry {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    REGISTRY.get_or_init(Registry::default)
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whose backlog a drain works off.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Owner {
    pub(crate) agent: String,
    pub(crate) person: String,
    pub(crate) workspace: String,
}

impl Owner {
    fn name(&self) -> String {
        format!("{}\n{}\n{}", self.agent, self.person, self.workspace)
    }
}

/// One handed-over drain. It counts as finished once it has run or was dropped unrun, so
/// no waiter outlives its drain.
pub(crate) struct Ticket {
    key: Key,
}

impl Ticket {
    /// Count a drain for `base` and `owner` as pending, before the capture answers.
    pub(crate) fn new(base: &Path, owner: &Owner) -> Self {
        let key = (
            base.to_path_buf(),
            owner.agent.clone(),
            owner.person.clone(),
        );
        lock(&registry().counts).entry(key.clone()).or_default().0 += 1;
        Self { key }
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        let registry = registry();
        if let Some(count) = lock(&registry.counts).get_mut(&self.key) {
            count.1 += 1;
        }
        registry.changed.notify_all();
    }
}

/// How a reader's wait for pending drains ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Waited {
    /// No drain was pending.
    Idle,
    /// Every drain pending at the start has finished, after this long.
    Drained(Duration),
    /// The reader's patience ended first, after this long.
    Expired(Duration),
}

/// Wait until every drain handed over for `base`, `agent` and `person` before this call has
/// finished, or until `deadline`.
pub(crate) fn wait(base: &Path, agent: &str, person: &str, deadline: Instant) -> Waited {
    let registry = registry();
    let key = (base.to_path_buf(), agent.to_owned(), person.to_owned());
    let mut counts = lock(&registry.counts);
    let target = match counts.get(&key) {
        Some(&(handed, finished)) if finished < handed => handed,
        _ => return Waited::Idle,
    };
    let started = Instant::now();
    loop {
        if counts
            .get(&key)
            .is_none_or(|&(_, finished)| finished >= target)
        {
            return Waited::Drained(started.elapsed());
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Waited::Expired(started.elapsed());
        }
        counts = registry
            .changed
            .wait_timeout(counts, left)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
}

/// The drains that failed for something that passes, at most one per owner, with whose they are.
/// The recovery runs them again; a drain works off the owner's whole backlog, so the newest one
/// stands for all.
pub(crate) struct Unfinished<T> {
    left: Mutex<Vec<(Owner, T)>>,
    waits: super::Waits,
    wake: OnceLock<super::retained::Wake>,
}
impl<T> Default for Unfinished<T> {
    fn default() -> Self {
        Self {
            left: Mutex::default(),
            waits: super::Waits::default(),
            wake: OnceLock::new(),
        }
    }
}
impl<T> Unfinished<T> {
    /// Have `wake` called whenever a drain is left from now on.
    pub(crate) fn on_left(&self, wake: super::retained::Wake) {
        let _ = self.wake.set(wake);
    }
    /// `owner`'s drain ended: with what it takes to run it again, or finished. One that ran for the
    /// recovery (`anew` false) waits on as [`Self::due`] has said, any other one starts anew.
    pub(crate) fn ended(&self, owner: Owner, again: Option<T>, anew: bool) {
        let mut left = lock(&self.left);
        left.retain(|(one, _)| *one != owner);
        if anew || again.is_none() {
            self.waits.over(&owner.name());
        }
        let Some(again) = again else { return };
        left.push((owner, again));
        drop(left);
        if let (true, Some(wake)) = (anew, self.wake.get()) {
            wake();
        }
    }
    /// Those whose turn has come. Each waits longer for its next one, unless it ends well.
    pub(crate) fn due(&self, round: Instant) -> Vec<T> {
        let mut left = lock(&self.left);
        let (due, others) = std::mem::take(&mut *left)
            .into_iter()
            .partition::<Vec<_>, _>(|(owner, _)| self.waits.due(&owner.name(), round));
        *left = others;
        let due = due.into_iter().map(|(owner, again)| {
            self.waits.later(&owner.name(), round);
            again
        });
        due.collect()
    }
    /// The round is over: when the next one is due.
    pub(crate) fn next(&self, round: Instant) -> Option<Instant> {
        self.waits.settle(round);
        self.waits.next()
    }
}

/// A drain: it gets the lane's stop signal and takes its own time limit from its start.
pub(crate) type Job = Box<dyn FnOnce(&Cancel) + Send>;

struct Drain {
    owner: Owner,
    /// Its own ticket and those of the drains merged into it: all are finished with it.
    tickets: Vec<Ticket>,
    job: Job,
}

#[derive(Default)]
struct State {
    /// Agents with a waiting drain, in the order in which they take their turns.
    line: VecDeque<String>,
    /// At most one drain per owner.
    waiting: HashMap<String, VecDeque<Drain>>,
    running: Vec<Owner>,
    closed: bool,
}

impl State {
    /// The next drain that may start now, if any.
    fn next(&mut self) -> Option<Drain> {
        if self.running.len() >= MAX_RUNNING {
            return None;
        }
        let busy = |owner: &Owner| {
            self.running
                .iter()
                .any(|one| one.agent == owner.agent || one.workspace == owner.workspace)
        };
        let at = self.line.iter().position(|agent| {
            let first = self.waiting.get(agent).and_then(VecDeque::front);
            first.is_some_and(|drain| !busy(&drain.owner))
        })?;
        let agent = self.line.remove(at)?;
        let drains = self.waiting.get_mut(&agent)?;
        let drain = drains.pop_front()?;
        if drains.is_empty() {
            self.waiting.remove(&agent);
        } else {
            // The agent's next drain comes after every other agent's turn.
            self.line.push_back(agent);
        }
        self.running.push(drain.owner.clone());
        Some(drain)
    }

    fn finished(&mut self, owner: &Owner) {
        if let Some(at) = self.running.iter().position(|one| one == owner) {
            self.running.swap_remove(at);
        }
    }

    fn give_back(&mut self, drain: Drain) {
        self.finished(&drain.owner);
        let agent = drain.owner.agent.clone();
        self.line.retain(|one| *one != agent);
        self.line.push_front(agent.clone());
        self.waiting.entry(agent).or_default().push_front(drain);
    }
}

struct Shared {
    state: Mutex<State>,
    idle: Condvar,
    stop: Cancel,
}

/// Runs one pipeline's drains beside its captures. A thread lives as long as it finds a
/// drain that may start.
pub(crate) struct Lane(Arc<Shared>);

impl Default for Lane {
    fn default() -> Self {
        Self(Arc::new(Shared {
            state: Mutex::default(),
            idle: Condvar::new(),
            stop: Cancel::never(),
        }))
    }
}

impl Lane {
    /// Hand a drain over. It is merged into the one that already waits for this owner. A
    /// closed lane leaves it out: its queue entries stay pending for a later drain. When no
    /// thread can take it and none is there to take it later, it comes back and the caller
    /// runs it in place, as before RS1c.
    pub(crate) fn submit(
        &self,
        owner: Owner,
        ticket: Ticket,
        job: Job,
    ) -> Result<(), (Ticket, Job)> {
        let mut state = lock(&self.0.state);
        if state.closed {
            left_out(1, "the engine is closing");
            return Ok(());
        }
        let drains = state.waiting.entry(owner.agent.clone()).or_default();
        if let Some(waiting) = drains.iter_mut().find(|drain| drain.owner == owner) {
            waiting.tickets.push(ticket);
            // The newest caller speaks for the owner.
            waiting.job = job;
            return Ok(());
        }
        let first = drains.is_empty();
        let agent = owner.agent.clone();
        drains.push_back(Drain {
            owner,
            tickets: vec![ticket],
            job,
        });
        if first {
            state.line.push_back(agent.clone());
        }
        if start(&self.0, &mut state) || !state.running.is_empty() {
            return Ok(());
        }
        // No thread, and no running drain whose thread would come back for this one.
        let drain = state.waiting.get_mut(&agent).and_then(VecDeque::pop_back);
        if state.waiting.get(&agent).is_some_and(VecDeque::is_empty) {
            state.waiting.remove(&agent);
            state.line.retain(|one| *one != agent);
        }
        match drain {
            Some(mut drain) => match drain.tickets.pop() {
                Some(ticket) => Err((ticket, drain.job)),
                None => Ok(()),
            },
            None => Ok(()),
        }
    }

    /// Stop taking drains and let those handed over run for up to `budget`. Past it the lane
    /// stops: running drains hear the stop signal, what has not started is left out and its
    /// entries stay pending. False when a drain was still running or waiting then.
    pub(crate) fn close(&self, budget: Duration) -> bool {
        let end = Instant::now() + budget;
        let mut state = lock(&self.0.state);
        state.closed = true;
        while !(state.running.is_empty() && state.waiting.is_empty()) {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                self.0.stop.cancel();
                let dropped: Vec<_> = state
                    .waiting
                    .drain()
                    .flat_map(|(_, drains)| drains)
                    .collect();
                state.line.clear();
                drop(state);
                if !dropped.is_empty() {
                    left_out(dropped.len(), "the engine closed first");
                }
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

impl Drop for Lane {
    fn drop(&mut self) {
        // Closed before: that caller's budget has been spent, nobody waits again.
        if !lock(&self.0.state).closed {
            self.close(Duration::from_secs(5));
        }
    }
}

/// `count` drains did not run; their queue entries stay pending.
pub(crate) fn left_out(count: usize, reason: &str) {
    log::info!("neo: {count} embedding drain(s) left out, {reason}; the entries stay pending");
}

/// Give every drain that may start a thread; false when one was left without.
fn start(shared: &Arc<Shared>, state: &mut State) -> bool {
    while let Some(drain) = state.next() {
        let handed = Arc::new(Mutex::new(Some(drain)));
        let (lane, taken) = (shared.clone(), handed.clone());
        let spawned = thread::Builder::new()
            .name("neo-drain".into())
            .spawn(move || {
                if let Some(drain) = lock(&taken).take() {
                    work(&lane, drain);
                }
            });
        if spawned.is_err() {
            if let Some(drain) = lock(&handed).take() {
                state.give_back(drain);
            }
            return false;
        }
    }
    true
}

/// Run `drain`, then whatever may start next, until nothing may.
fn work(shared: &Arc<Shared>, mut drain: Drain) {
    loop {
        let Drain {
            owner,
            tickets,
            job,
        } = drain;
        #[cfg(test)]
        if let Some(ticket) = tickets.first() {
            test_gate(&ticket.key.0, &shared.stop);
        }
        if shared.stop.is_cancelled() {
            left_out(1, "the engine closed first");
        } else if std::panic::catch_unwind(AssertUnwindSafe(|| job(&shared.stop))).is_err() {
            // A failing drain must not take the ones behind it with it.
            crate::rpc::diagnostics::degraded("neo", "drain-panicked");
        }
        drop(tickets);
        let mut state = lock(&shared.state);
        state.finished(&owner);
        let next = state.next();
        // This one's end may have freed more than the drain this thread goes on with.
        start(shared, &mut state);
        if state.running.is_empty() && state.waiting.is_empty() {
            shared.idle.notify_all();
        }
        drop(state);
        match next {
            Some(next) => drain = next,
            None => return,
        }
    }
}

/// Test control per store base: hold its drains before they start, or abort the process
/// when one starts (a crash between the answer and the drain).
#[cfg(test)]
static GATE: Mutex<Option<HashMap<PathBuf, bool>>> = Mutex::new(None);
#[cfg(test)]
static GATE_CHANGED: Condvar = Condvar::new();

/// Hold (`Some(false)`), abort at (`Some(true)`) or release (`None`) drains of `base`.
#[cfg(test)]
pub(crate) fn gate(base: &Path, mode: Option<bool>) {
    let mut gate = lock(&GATE);
    let gates = gate.get_or_insert_with(HashMap::new);
    match mode {
        Some(abort) => gates.insert(base.to_path_buf(), abort),
        None => gates.remove(base),
    };
    GATE_CHANGED.notify_all();
}

/// The patience of readers of `base` in place of the real one, so that a test decides who
/// comes first. Set with [`set_patience`].
#[cfg(test)]
static PATIENCE: Mutex<Option<HashMap<PathBuf, Duration>>> = Mutex::new(None);
#[cfg(test)]
pub(crate) fn set_patience(base: &Path, patience: Duration) {
    lock(&PATIENCE)
        .get_or_insert_with(HashMap::new)
        .insert(base.to_path_buf(), patience);
}
#[cfg(test)]
pub(crate) fn patience(base: &Path) -> Option<Duration> {
    lock(&PATIENCE).as_ref()?.get(base).copied()
}

/// A held drain still hears the lane's stop signal.
#[cfg(test)]
fn test_gate(base: &Path, stop: &Cancel) {
    let mut gate = lock(&GATE);
    loop {
        match gate.as_ref().and_then(|gates| gates.get(base)) {
            Some(false) if !stop.is_cancelled() => {}
            Some(true) => std::process::abort(),
            _ => return,
        }
        gate = GATE_CHANGED
            .wait_timeout(gate, Duration::from_millis(5))
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
}

#[cfg(test)]
#[path = "drain_lane_tests.rs"]
mod tests;
