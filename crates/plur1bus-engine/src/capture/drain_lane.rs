//! RS1c (R-CAP-8, R-CAP-9): the capture's Neo embedding drain runs after the answer.
//!
//! A capture answers once its source journals and its embedding-queue entries are durable.
//! The drain that embeds those entries goes to one worker per pipeline, which runs the
//! drains in the order the captures handed them over. Readers whose results depend on the
//! embedded vectors (recall, warm-up, comparison) wait for the drains handed over for their
//! store base and agent before they started, within their own budget.
//!
//! A drain that never runs (a crash, a closing engine) leaves its queue entries pending;
//! the next drain of that owner, or the embedding-drain job, embeds them once (R-CAP-10).
use crate::contract::Cancel;
use std::{
    collections::HashMap,
    panic::AssertUnwindSafe,
    path::{Path, PathBuf},
    sync::{mpsc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

type Key = (PathBuf, String);

/// Drains handed over and finished per store base and agent. Both only grow, so a waiter's
/// target stays meaningful whatever is handed over after it.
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

/// One handed-over drain. It counts as finished once it has run or was dropped unrun, so
/// no waiter outlives its drain.
pub(crate) struct Ticket {
    key: Key,
}

impl Ticket {
    /// Count a drain for `base` and `agent` as pending, before the capture answers.
    pub(crate) fn new(base: &Path, agent: &str) -> Self {
        let key = (base.to_path_buf(), agent.to_owned());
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
    /// The reader's budget ended first, after this long.
    Expired(Duration),
}

/// Wait until every drain handed over for `base` and `agent` before this call has finished,
/// or until `deadline`.
pub(crate) fn wait(base: &Path, agent: &str, deadline: Instant) -> Waited {
    let registry = registry();
    let key = (base.to_path_buf(), agent.to_owned());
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

/// A drain: it gets the lane's stop signal for its own budget.
pub(crate) type Job = Box<dyn FnOnce(&Cancel) + Send>;

#[derive(Default)]
struct State {
    sender: Option<mpsc::Sender<(Ticket, Job)>>,
    worker: Option<JoinHandle<()>>,
    closed: bool,
}

/// The worker that runs one pipeline's drains in the order they were handed over. Its
/// thread starts with the first drain.
pub(crate) struct Lane {
    state: Mutex<State>,
    stop: Cancel,
}

impl Default for Lane {
    fn default() -> Self {
        Self {
            state: Mutex::default(),
            stop: Cancel::never(),
        }
    }
}

impl Lane {
    /// Queue `job` behind the drains already handed over. A closed lane drops it: its queue
    /// entries stay pending for a later drain. When no worker can take it, the job comes
    /// back and the caller runs it in place, as before RS1c.
    pub(crate) fn submit(&self, ticket: Ticket, job: Job) -> Result<(), (Ticket, Job)> {
        let mut state = lock(&self.state);
        if state.closed {
            return Ok(());
        }
        if state.sender.is_none() {
            let (sender, receiver) = mpsc::channel::<(Ticket, Job)>();
            let stop = self.stop.clone();
            let spawned = thread::Builder::new()
                .name("neo-drain".into())
                .spawn(move || {
                    for (ticket, job) in receiver {
                        #[cfg(test)]
                        test_gate(&ticket.key.0);
                        if !stop.is_cancelled() {
                            // A failing drain must not end the lane for the drains behind it.
                            let _ = std::panic::catch_unwind(AssertUnwindSafe(|| job(&stop)));
                        }
                        drop(ticket);
                    }
                });
            match spawned {
                Ok(worker) => {
                    state.worker = Some(worker);
                    state.sender = Some(sender);
                }
                Err(_) => return Err((ticket, job)),
            }
        }
        let Some(sender) = state.sender.as_ref() else {
            return Err((ticket, job));
        };
        sender
            .send((ticket, job))
            .map_err(|mpsc::SendError(item)| item)
    }

    /// Stop taking drains and let the queued ones run for up to `budget`. Past it the lane
    /// stops: what has not started is dropped unrun and its entries stay pending. False
    /// when the worker has not finished within the budget.
    pub(crate) fn close(&self, budget: Duration) -> bool {
        let worker = {
            let mut state = lock(&self.state);
            state.closed = true;
            state.sender = None;
            state.worker.take()
        };
        let Some(worker) = worker else {
            return true;
        };
        let end = Instant::now() + budget;
        while !worker.is_finished() {
            if Instant::now() >= end {
                self.stop.cancel();
                return false;
            }
            thread::sleep(Duration::from_millis(1));
        }
        let _ = worker.join();
        true
    }
}

impl Drop for Lane {
    fn drop(&mut self) {
        self.close(Duration::from_secs(5));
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

#[cfg(test)]
fn test_gate(base: &Path) {
    let mut gate = lock(&GATE);
    loop {
        match gate.as_ref().and_then(|gates| gates.get(base)) {
            Some(false) => {}
            Some(true) => std::process::abort(),
            None => return,
        }
        gate = GATE_CHANGED
            .wait(gate)
            .unwrap_or_else(PoisonError::into_inner);
    }
}

#[cfg(test)]
#[path = "drain_lane_tests.rs"]
mod tests;
