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
//! cache flush covers every barrier before it) and one full sync of each directory in which
//! a source file was created. Files written on other threads keep their full syncs.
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
    directories: Vec<(PathBuf, File)>,
    /// Work that starts only once the scope's sources are durable (RS1c, R-CAP-8).
    after: Vec<Box<dyn FnOnce()>>,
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

/// Run `action` once this thread's capture scope has made its sources durable, whether or
/// not that succeeded; outside a scope at once. A scope that ends without its final syncs
/// (a panic) drops the action unrun.
pub(crate) fn after_finish(action: Box<dyn FnOnce()>) {
    let now = SCOPE.with(|scope| match scope.borrow_mut().as_mut() {
        Some(scope) => {
            scope.after.push(action);
            None
        }
        None => Some(action),
    });
    if let Some(action) = now {
        action();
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
        if kind == Kind::Source {
            scope.last_source = Some((path.to_path_buf(), file.try_clone()?));
        }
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

/// Sync a directory's entries: a full sync outside a capture scope. Inside, only a
/// directory that received a new source file is synced, once, by [`Capture::finish`].
/// Unix only: Windows has no directory sync, as before RS1b.
#[cfg(unix)]
pub(crate) fn sync_directory(
    directory: &File,
    path: &Path,
    created_source: bool,
    probe: &'static str,
) -> io::Result<()> {
    let deferred = SCOPE.with(|scope| -> io::Result<bool> {
        let mut scope = scope.borrow_mut();
        let Some(scope) = scope.as_mut() else {
            return Ok(false);
        };
        if created_source && !scope.directories.iter().any(|(known, _)| known == path) {
            scope
                .directories
                .push((path.to_path_buf(), directory.try_clone()?));
        }
        Ok(true)
    })?;
    if deferred {
        return Ok(());
    }
    directory.sync_all()?;
    #[cfg(test)]
    super::durability_probe::record(path, probe);
    #[cfg(not(test))]
    let _ = probe;
    Ok(())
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

    /// Make the attempt's source journals durable: one full sync of the last source file
    /// and one of each directory that received a new source file. Ends the scope.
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
            action();
        }
        synced
    }

    fn sync(scope: &Scope) -> io::Result<()> {
        if let Some((path, file)) = &scope.last_source {
            file.sync_all()?;
            #[cfg(test)]
            abort_point();
            #[cfg(test)]
            super::durability_probe::record(path, "full-file");
            #[cfg(not(test))]
            let _ = path;
        }
        for (path, directory) in &scope.directories {
            directory.sync_all()?;
            #[cfg(test)]
            abort_point();
            #[cfg(test)]
            super::durability_probe::record(path, "full-directory");
            #[cfg(not(test))]
            let _ = path;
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
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_BARRIERFSYNC) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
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
