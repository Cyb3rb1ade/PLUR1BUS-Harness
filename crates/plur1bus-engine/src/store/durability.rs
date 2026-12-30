//! RS1b (R-CAP-1): a capture is durable when the engine answers, not after every step.
//!
//! Outside a capture scope every sync is a full sync, as before. Inside the scope of one
//! capture attempt (this thread only) a file sync is an ordering barrier: the file's data
//! reaches the device before any later write is issued (`F_BARRIERFSYNC` on Apple
//! platforms, `fdatasync` elsewhere on Unix), so a power loss leaves a prefix of the
//! capture's writes, the same state a process killed at that point leaves. Directory syncs
//! after a rename are left out: a lost rename brings back the previous version, which the
//! plans and derived-file checks already handle. Before the attempt returns, [`Capture::finish`]
//! makes the source journals durable with one full sync of the last one written (the drive
//! cache flush covers every barrier before it) and one full sync of each directory whose
//! entries are not known to be durable: a source file was created in it and no full sync has
//! succeeded since, or this process has not synced it yet, whatever its predecessor left. An
//! attempt that wrote no source (Neo switched off) ends with one full sync of the last file
//! it did write. Files written on other threads keep their
//! full syncs; Lance rows are not synced here, inside a scope or outside.
//!
//! The scope is also the step within which a capture uses the directories it opened again
//! ([`super::directory::TrustedDirectory::open_in_step`]): it holds their handles, and before
//! the final syncs [`Capture::finish`] walks the path to each from the root.
#[cfg(unix)]
use super::directory::TrustedDirectory;
use std::{
    cell::RefCell,
    fs::File,
    io,
    path::{Path, PathBuf},
};

/// What a synced file holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// An appended source journal: made durable by the capture's final full sync.
    Source,
    /// The contents of a file about to be renamed over its target.
    Replace,
}

#[derive(Default)]
struct Scope {
    id: u64,
    last_source: Option<(PathBuf, File)>,
    /// The last file of any kind, for an attempt without a source.
    last_file: Option<(PathBuf, File)>,
    #[cfg(unix)]
    directories: Vec<(PathBuf, File)>,
    /// The directories this scope opened by path or appended to, one for each path.
    #[cfg(unix)]
    held: Vec<TrustedDirectory>,
    /// Work that hears whether the scope's sources became durable (RS1c, R-CAP-8).
    after: Vec<After>,
}

thread_local! {
    static SCOPE: RefCell<Option<Scope>> = const { RefCell::new(None) };
}

static NEXT_SCOPE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// The identity of this thread's capture scope, if any: decisions cached for one capture
/// (R-CAP-5) are keyed by it and never outlive it.
pub(crate) fn scope_id() -> Option<u64> {
    SCOPE.with(|scope| scope.borrow().as_ref().map(|scope| scope.id))
}

/// Whether this thread runs inside a capture scope.
pub(crate) fn active() -> bool {
    SCOPE.with(|scope| scope.borrow().is_some())
}

/// Look at, or add to, the directories of this thread's capture scope; `None` outside of one.
#[cfg(unix)]
pub(crate) fn in_step<T>(look: impl FnOnce(&mut Vec<TrustedDirectory>) -> T) -> Option<T> {
    SCOPE.with(|scope| {
        let mut scope = scope.borrow_mut();
        scope.as_mut().map(|scope| look(&mut scope.held))
    })
}

/// What runs after a scope's final syncs; it is told whether they succeeded.
pub(crate) type After = Box<dyn FnOnce(bool)>;

/// Run `action` after the final syncs of this thread's capture scope; outside a scope every
/// write was synced already and it runs at once. A scope that ends without its final syncs
/// (a panic) drops the action unrun.
pub(crate) fn after_finish(action: After) {
    let now = SCOPE.with(|scope| match scope.borrow_mut().as_mut() {
        Some(scope) => {
            scope.after.push(action);
            None
        }
        None => Some(action),
    });
    if let Some(action) = now {
        action(true);
    }
}

/// Sync a file's contents: a full sync outside a capture scope, an ordering barrier inside.
pub(crate) fn sync_file(
    file: &File,
    path: &Path,
    kind: Kind,
    probe: &'static str,
) -> io::Result<()> {
    let deferred = SCOPE.with(|scope| -> io::Result<bool> {
        let mut scope = scope.borrow_mut();
        let Some(scope) = scope.as_mut() else {
            return Ok(false);
        };
        ordered(file)?;
        let last = match kind {
            Kind::Source => &mut scope.last_source,
            Kind::Replace => &mut scope.last_file,
        };
        *last = Some((path.to_path_buf(), file.try_clone()?));
        #[cfg(test)]
        abort_point();
        Ok(true)
    })?;
    if !deferred {
        file.sync_all()?;
    }
    #[cfg(test)]
    super::durability_probe::record(path, if deferred { "ordered-file" } else { probe });
    #[cfg(not(test))]
    let _ = probe;
    Ok(())
}

/// Sync a file that an earlier capture replaced, as [`sync_file`] syncs a new one.
pub(crate) fn sync_existing(path: &Path) -> io::Result<()> {
    super::paths::assert_trusted_path(path).map_err(|_| io::ErrorKind::InvalidInput)?;
    // Windows flushes through a handle with write access only.
    let file = File::options().read(true).write(cfg!(windows)).open(path)?;
    sync_file(&file, path, Kind::Replace, "atomic-file")
}

/// Per source directory how many creations this process saw, and how many of them its last
/// full sync covered. A directory it has not met yet counts as one creation: a predecessor
/// may have died, or failed to sync, after creating a file.
#[cfg(unix)]
static ENTRIES: std::sync::Mutex<std::collections::BTreeMap<PathBuf, (u64, u64)>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

#[cfg(unix)]
fn with_entries<T>(path: &Path, action: impl FnOnce(&mut (u64, u64)) -> T) -> T {
    let mut entries = ENTRIES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    action(entries.entry(path.to_path_buf()).or_insert((1, 0)))
}

/// An entry was created in this directory. Said at once, so that it stays owed however the
/// attempt that created it ends, until a full sync of the directory succeeded.
pub(crate) fn entry_created(path: &Path) {
    #[cfg(unix)]
    with_entries(path, |(created, _)| *created += 1);
    #[cfg(not(unix))]
    let _ = path;
}

/// Whether a full sync of this directory is owed before a capture may answer.
#[cfg(unix)]
pub(crate) fn entries_owed(path: &Path) -> bool {
    with_entries(path, |(created, synced)| synced < created)
}

/// One full sync of a directory's entries. What is created meanwhile stays owed.
#[cfg(unix)]
fn sync_entries(directory: &File, path: &Path, probe: &'static str) -> io::Result<()> {
    let covered = with_entries(path, |(created, _)| *created);
    directory.sync_all()?;
    #[cfg(test)]
    super::durability_probe::record(path, probe);
    #[cfg(not(test))]
    let _ = probe;
    with_entries(path, |(_, synced)| *synced = covered.max(*synced));
    Ok(())
}

/// Sync a directory's entries: a full sync outside a capture scope. Inside, only a
/// directory that owes one ([`entries_owed`]) is synced, once, by [`Capture::finish`].
/// Unix only: Windows has no directory sync, as before RS1b.
#[cfg(unix)]
pub(crate) fn sync_directory(
    directory: &File,
    path: &Path,
    created_source: bool,
    probe: &'static str,
) -> io::Result<()> {
    if created_source {
        entry_created(path);
    }
    let deferred = SCOPE.with(|scope| -> io::Result<bool> {
        let mut scope = scope.borrow_mut();
        let Some(scope) = scope.as_mut() else {
            return Ok(false);
        };
        if entries_owed(path) && !scope.directories.iter().any(|(known, _)| known == path) {
            scope
                .directories
                .push((path.to_path_buf(), directory.try_clone()?));
        }
        Ok(true)
    })?;
    if deferred {
        return Ok(());
    }
    sync_entries(directory, path, probe)
}

/// The durability scope of one capture attempt on this thread. A nested scope is inert.
pub(crate) struct Capture {
    owner: bool,
}

impl Capture {
    pub(crate) fn begin() -> Self {
        let owner = SCOPE.with(|scope| {
            let mut scope = scope.borrow_mut();
            if scope.is_some() {
                return false;
            }
            *scope = Some(Scope {
                id: NEXT_SCOPE.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
                ..Scope::default()
            });
            true
        });
        Self { owner }
    }

    /// Make the attempt durable: one full sync of the last source file (of the last file
    /// written if there was no source) and one of each source directory that owes one.
    /// Nothing written, nothing synced. Before that the path to every directory the scope
    /// worked in is walked in full: were one no longer the same or led to by a link, nothing is
    /// acknowledged, as if the sync had failed. Ends the scope.
    pub(crate) fn finish(mut self) -> io::Result<()> {
        if !self.owner {
            return Ok(());
        }
        self.owner = false;
        let Some(mut scope) = SCOPE.with(|scope| scope.borrow_mut().take()) else {
            return Ok(());
        };
        let synced = Self::sync(&scope);
        for action in scope.after.drain(..) {
            action(synced.is_ok());
        }
        synced
    }

    fn sync(scope: &Scope) -> io::Result<()> {
        #[cfg(unix)]
        for directory in &scope.held {
            directory.assert_unchanged().map_err(io::Error::other)?;
        }
        if let Some((path, file)) = scope.last_source.as_ref().or(scope.last_file.as_ref()) {
            #[cfg(test)]
            super::durability_probe::full_sync_fails(path)?;
            file.sync_all()?;
            #[cfg(test)]
            abort_point();
            #[cfg(test)]
            super::durability_probe::record(path, "full-file");
            #[cfg(not(test))]
            let _ = path;
        }
        #[cfg(unix)]
        for (path, directory) in &scope.directories {
            sync_entries(directory, path, "full-directory")?;
            #[cfg(test)]
            abort_point();
        }
        Ok(())
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        if self.owner {
            SCOPE.with(|scope| scope.borrow_mut().take());
        }
    }
}

/// Run `action` with full syncs even inside a capture scope (caps and archives, whose
/// destructive steps rely on each predecessor being durable).
pub(crate) fn undeferred<T>(action: impl FnOnce() -> T) -> T {
    let saved = SCOPE.with(|scope| scope.borrow_mut().take());
    let result = action();
    if let Some(saved) = saved {
        SCOPE.with(|scope| *scope.borrow_mut() = Some(saved));
    }
    result
}

#[cfg(test)]
static ABORT_AT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(test)]
static EVENTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Crash-matrix tests: abort this process right after the `n`-th barrier or full sync of a
/// capture scope from now on, as a process killed between two steps (no destructors).
#[cfg(test)]
pub(crate) fn abort_after(n: usize) {
    use std::sync::atomic::Ordering;
    EVENTS.store(0, Ordering::SeqCst);
    ABORT_AT.store(n, Ordering::SeqCst);
}
#[cfg(test)]
fn abort_point() {
    use std::sync::atomic::Ordering;
    let at = ABORT_AT.load(Ordering::SeqCst);
    if at != 0 && EVENTS.fetch_add(1, Ordering::SeqCst) + 1 == at {
        std::process::abort();
    }
}

/// Order this file's written data before every later write, without a drive cache flush.
#[cfg(target_vendor = "apple")]
fn ordered(file: &File) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    // SAFETY: the descriptor is owned by `file` and stays open for the call.
    let barrier = match unsafe { libc::fcntl(file.as_raw_fd(), libc::F_BARRIERFSYNC) } {
        -1 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    };
    or_full_sync(barrier, || file.sync_all())
}

/// A file system without the barrier gets the full sync instead; every other error stays.
/// `EINVAL` counts as "without": the command is a constant and the descriptor is open, so
/// nothing else about the call can be invalid, and the full sync still reports a real fault.
#[cfg(target_vendor = "apple")]
fn or_full_sync(barrier: io::Result<()>, full: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    match barrier {
        Err(error)
            if matches!(
                error.raw_os_error(),
                Some(libc::ENOTSUP | libc::EOPNOTSUPP | libc::ENOTTY | libc::EINVAL)
            ) =>
        {
            full()
        }
        other => other,
    }
}
#[cfg(all(unix, not(target_vendor = "apple")))]
fn ordered(file: &File) -> io::Result<()> {
    file.sync_data()
}
#[cfg(not(unix))]
fn ordered(file: &File) -> io::Result<()> {
    file.sync_all()
}

// The tests open a directory handle, which Windows refuses without backup semantics; the
// directory step is Unix only anyway.
#[cfg(all(test, unix))]
#[path = "durability_tests.rs"]
mod tests;
