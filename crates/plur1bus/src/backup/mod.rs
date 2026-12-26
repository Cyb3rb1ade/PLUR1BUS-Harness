//! M8 backup and restore (`plur1bus backup create|verify|restore`, docs/superpowers/plans/2026-10-06-m8-backup-restore.md).
//!
//! The archive is a `tar.gz` whose first entry is `manifest.json` (schema `plur1bus.backup/2`, with media `/3`, with data of extensions `/4`, a SHA-256 per file) and
//! whose other entries are `data/<archive path>`. The engine- and SQLite-owned parts are staged by the core
//! (`admin.backup.snapshot`, RULING R1/R6); everything else is a point-in-time copy of an allow-listed unit. Nothing
//! here reads a secret store (R4). The module is reached only from `commands::backup`, never from `supervisor/`.
pub mod after;
pub mod approved;
pub mod archive;
mod config_json;
mod config_policy;
pub mod create;
pub mod ext_data;
mod forgotten;
pub mod manifest;
pub mod media;
pub mod redact;
pub mod restore;
mod retention;
mod space;
mod store_guard;
mod tombstones;
mod writer_guard;

#[cfg(test)]
mod hardening;
#[cfg(test)]
mod module_policy_tests;

#[cfg(test)]
mod derived_cache_tests;

use std::fmt;

/// A refusal or failure with a machine-readable `reason` (the `reason` field of the CLI's error document).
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

    /// The CLI error code (an `ErrorCode` of the RPC schema) and exit status for this reason.
    pub fn code(&self) -> (&'static str, i32) {
        let code = match self.reason {
            "core-running" => "E_LOCKED",
            "core-unavailable" => "E_CORE_UNAVAILABLE",
            "io" | "restore-failed" | "source-busy" | "snapshot-mismatch" | "insufficient-disk" => {
                "E_STORAGE"
            }
            "exists" => "E_CONFLICT",
            _ => "E_INVALID_PARAMS",
        };
        (code, crate::output::exit_code_for(code))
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
        let reason = match e.kind() {
            std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded => {
                "insufficient-disk"
            }
            _ => "io",
        };
        BackupError::new(reason, e.to_string())
    }
}

/// Keeps every writer of the home out for as long as it lives (see [`fence`]).
pub(crate) struct Fence {
    _writers: writer_guard::WriterGuard,
    _legacy: Option<plur1bus_audit::lock::CoreLock>,
}

/// The locks of a restore, for another offline change of the home: nothing answers for it, and no core, supervisor,
/// import or engine can start until the fence is dropped.
pub(crate) fn fence(layout: &crate::paths::Layout) -> Result<Fence, BackupError> {
    let locked = || {
        restore::ensure_quiescent(layout)?;
        let writers = writer_guard::WriterGuard::acquire(layout)?;
        restore::ensure_quiescent(layout)?;
        Ok(Fence {
            _writers: writers,
            _legacy: restore::hold_legacy_lock(layout)?,
        })
    };
    // The texts of these checks speak of a restore.
    locked().map_err(|error: BackupError| match error.reason {
        "core-running" => BackupError::new(
            "core-running",
            "a core, supervisor, import or engine uses this home; stop it first (plur1bus daemon stop) and start none until this command has finished",
        ),
        _ => error,
    })
}

/// Milliseconds since the Unix epoch.
pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// `yyyymmddThhmmssZ` of `ms` (UTC), for file names; civil-from-days after H. Hinnant.
pub(crate) fn utc_stamp(ms: u64) -> String {
    let secs = (ms / 1000) as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}{m:02}{d:02}T{:02}{:02}{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// A short unique suffix for staging and pre-restore directory names.
pub(crate) fn short_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..8].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_stamp_is_the_calendar_date_of_the_epoch_second() {
        assert_eq!(utc_stamp(0), "19700101T000000Z");
        assert_eq!(utc_stamp(951_782_400_000), "20000229T000000Z"); // a leap day
        assert_eq!(utc_stamp(1_791_298_800_000 + 1_000), "20261006T150001Z");
    }

    #[test]
    fn reasons_map_to_codes() {
        assert_eq!(
            BackupError::new("core-running", "x").code(),
            ("E_LOCKED", 3)
        );
        assert_eq!(
            BackupError::new("checksum-mismatch", "x").code().0,
            "E_INVALID_PARAMS"
        );
        assert_eq!(BackupError::new("io", "x").code().0, "E_STORAGE");
    }
}
