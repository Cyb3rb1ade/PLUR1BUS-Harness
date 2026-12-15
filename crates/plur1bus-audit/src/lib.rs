//! The audit chain writer (`logs/audit-chain.jsonl` and its anchor), shared by the CLI and the Rust core (Phase 4, P4-03).
//!
//! Moved out of `crates/plur1bus/src/audit_chain.rs` (with `create_private` and `now_ms` from `audit.rs`) so that the CLI and
//! `plur1bus-core` write one chain with one implementation and one process-wide writer lock. The file formats, the SQLite
//! byte-range lock that conflicts with the TypeScript core's `BEGIN EXCLUSIVE`, and every refusal are unchanged; see
//! `docs/audit-chain.md`.
//!
//! [`lock::CoreLock`] (P4-10) takes the core's single-instance lock on `state/core.lock` with the same byte-range primitive, so
//! the Rust front door and a TypeScript core exclude each other.
//!
//! This crate is not `forbid(unsafe_code)`: the byte-range lock is `fcntl(F_SETLK)` on Unix and `LockFileEx` on Windows.
#![warn(missing_docs)]
#![warn(clippy::print_stdout, clippy::print_stderr)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod chain;
pub mod lock;

use std::fs;
use std::io;
use std::path::Path;

/// Opens `path` for writing, creating it private to the user: mode 0600 on unix (also applied to an existing file),
/// a protected DACL for the user and SYSTEM on Windows, set before any content is written. `truncate` empties an
/// existing file; without it, a new file is created and an existing one is left as it is (`create_new` semantics are
/// not needed by the callers).
pub fn create_private(path: &Path, truncate: bool) -> io::Result<fs::File> {
    let mut o = fs::OpenOptions::new();
    o.write(true).create(true).truncate(truncate);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Foundation::GENERIC_WRITE;
        use windows_sys::Win32::Storage::FileSystem::WRITE_DAC;
        o.access_mode(GENERIC_WRITE | WRITE_DAC);
    }
    let f = o.open(path)?;
    restrict_file(&f)?;
    Ok(f)
}

/// [`create_private`] for a file that must not exist yet (P4-10 security review L6): `O_CREAT|O_EXCL` and, on Unix,
/// `O_NOFOLLOW`, so whatever is already at `path` (a link planted there, a leftover) makes the open fail instead of
/// being written through. `0600` / the user-and-SYSTEM DACL as [`create_private`].
pub fn create_new_private(path: &Path) -> io::Result<fs::File> {
    create_new_private_with(path, restrict_file)
}

fn create_new_private_with(
    path: &Path,
    restrict: impl FnOnce(&fs::File) -> io::Result<()>,
) -> io::Result<fs::File> {
    let mut o = fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Foundation::GENERIC_WRITE;
        use windows_sys::Win32::Storage::FileSystem::WRITE_DAC;
        o.access_mode(GENERIC_WRITE | WRITE_DAC);
    }
    let f = o.open(path)?;
    if let Err(error) = restrict(&f) {
        // Only this successful exclusive open owns a file to roll back.
        drop(f);
        fs::remove_file(path)?;
        return Err(error);
    }
    Ok(f)
}

fn restrict_file(f: &fs::File) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        f.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        plur1bus_rpc::win::restrict_to_user(f.as_raw_handle())?;
    }
    Ok(())
}

/// Milliseconds since the Unix epoch; 0 when the clock is before it.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod private_file_tests {
    use super::*;

    #[test]
    fn permission_failure_releases_only_the_new_reservation() {
        let dir = tempfile::tempdir().unwrap();
        let slot = dir.path().join("slot");
        let denied =
            create_new_private_with(&slot, |_| Err(io::ErrorKind::PermissionDenied.into()));
        assert_eq!(denied.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert!(
            !slot.exists(),
            "an unsuccessful reservation must allow a retry"
        );

        drop(create_new_private(&slot).unwrap());
        fs::write(&slot, b"reserved").unwrap();
        let occupied = create_new_private_with(&slot, |_| panic!("existing slot was opened"));
        assert_eq!(occupied.unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&slot).unwrap(), b"reserved");
    }
}
