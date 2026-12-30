//! Test-only count of explicit capture durability barriers, across the engine's worker threads.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Mutex,
};

type Counts = BTreeMap<&'static str, usize>;
type SyncCallback = (&'static str, Box<dyn FnOnce() + Send>);

#[derive(Default)]
struct Observation {
    counts: Counts,
    /// By the capture scope of the thread that walked, if it had one.
    walks: BTreeMap<Option<u64>, usize>,
    on_sync: Option<SyncCallback>,
}

static ACTIVE: Mutex<BTreeMap<PathBuf, Observation>> = Mutex::new(BTreeMap::new());

#[allow(
    clippy::unwrap_used,
    reason = "a failed test probe lock is a test failure"
)]
pub(crate) fn record(path: &Path, kind: &'static str) {
    let mut on_sync = None;
    {
        let mut active = ACTIVE.lock().unwrap();
        for (root, observation) in active.iter_mut() {
            if !path.starts_with(root) {
                continue;
            }
            *observation.counts.entry(kind).or_default() += 1;
            if path == root.as_path()
                && observation
                    .on_sync
                    .as_ref()
                    .is_some_and(|(event, _)| *event == kind)
            {
                on_sync = observation.on_sync.take();
            }
        }
    }
    if let Some((_, callback)) = on_sync {
        callback();
    }
}

/// The path to this directory was walked from the root.
#[allow(
    clippy::unwrap_used,
    reason = "a failed test probe lock is a test failure"
)]
pub(crate) fn walked(path: &Path) {
    let scope = super::durability::scope_id();
    for (root, observation) in ACTIVE.lock().unwrap().iter_mut() {
        if path.starts_with(root) {
            *observation.walks.entry(scope).or_default() += 1;
        }
    }
}

/// Files or directories below which the next full syncs of a capture fail, and how many.
static FAILING: Mutex<BTreeMap<PathBuf, usize>> = Mutex::new(BTreeMap::new());

/// Let the next `count` full syncs at the end of a capture below `root` fail as a drive would.
#[allow(
    clippy::unwrap_used,
    reason = "a failed test probe lock is a test failure"
)]
pub(crate) fn fail_full_syncs(root: &Path, count: usize) {
    FAILING.lock().unwrap().insert(root.to_path_buf(), count);
}

#[allow(
    clippy::unwrap_used,
    reason = "a failed test probe lock is a test failure"
)]
pub(crate) fn full_sync_fails(path: &Path) -> std::io::Result<()> {
    for (root, left) in FAILING.lock().unwrap().iter_mut() {
        if *left > 0 && path.starts_with(root) {
            *left -= 1;
            // EIO
            return Err(std::io::Error::from_raw_os_error(5));
        }
    }
    Ok(())
}

pub(crate) struct Probe(PathBuf);

#[allow(
    clippy::unwrap_used,
    reason = "a failed test probe lock is a test failure"
)]
impl Probe {
    pub(crate) fn start(root: &Path) -> Self {
        assert!(ACTIVE
            .lock()
            .unwrap()
            .insert(root.to_path_buf(), Observation::default())
            .is_none());
        Self(root.to_path_buf())
    }

    /// Run once after the real sync for this exact file or directory has succeeded.
    pub(crate) fn after_sync(&self, kind: &'static str, callback: impl FnOnce() + Send + 'static) {
        let mut active = ACTIVE.lock().unwrap();
        let entry = active.get_mut(&self.0).unwrap();
        assert!(entry.on_sync.replace((kind, Box::new(callback))).is_none());
    }

    /// How often the path to a directory at or below the root of this probe was walked.
    pub(crate) fn walks(&self) -> usize {
        let active = ACTIVE.lock().unwrap();
        active.get(&self.0).unwrap().walks.values().sum()
    }

    /// The same of one capture up to now, by the ID of its scope.
    pub(crate) fn walks_in(&self, scope: u64) -> usize {
        let active = ACTIVE.lock().unwrap();
        let walks = &active.get(&self.0).unwrap().walks;
        walks.get(&Some(scope)).copied().unwrap_or_default()
    }

    pub(crate) fn counts(&self) -> Counts {
        ACTIVE.lock().unwrap().get(&self.0).unwrap().counts.clone()
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        if let Ok(mut active) = ACTIVE.lock() {
            active.remove(&self.0);
        }
    }
}
