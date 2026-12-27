//! The real `backup/{manifest,archive,forgotten,tombstones}.rs` of the `plur1bus` binary crate (which has no lib target),
//! included by path and unmodified. `BackupError` is copied from `backup/mod.rs` (the rest of that file is CLI glue).
#![allow(dead_code, clippy::all)]
use std::fmt;

#[derive(Debug)]
pub struct BackupError {
    pub reason: &'static str,
    pub detail: String,
}

impl BackupError {
    pub fn new(reason: &'static str, detail: impl Into<String>) -> Self {
        BackupError {
            reason,
            detail: detail.into(),
        }
    }
}

impl fmt::Display for BackupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.reason, self.detail)
    }
}

impl std::error::Error for BackupError {}

impl From<std::io::Error> for BackupError {
    fn from(e: std::io::Error) -> Self {
        BackupError::new("io", e.to_string())
    }
}

#[path = "../../crates/plur1bus/src/backup/manifest.rs"]
pub mod manifest;

#[path = "../../crates/plur1bus/src/backup/archive.rs"]
pub mod archive;

#[path = "../../crates/plur1bus/src/backup/forgotten.rs"]
pub mod forgotten;

#[path = "../../crates/plur1bus/src/backup/tombstones.rs"]
pub mod tombstones;

/// Stand-in for the one function of `backup/restore.rs` that `tombstones.rs` uses, from a writer no target calls.
mod restore {
    pub(super) fn create_private_dirs(dir: &std::path::Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)
    }
}
