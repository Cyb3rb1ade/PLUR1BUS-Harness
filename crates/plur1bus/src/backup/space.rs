//! Free space, asked before something large is written. What cannot be asked is no reason to refuse.
use super::BackupError;
use std::path::Path;

/// Refuses with `insufficient-disk` if the volume of the existing directory `at` has less than `need` bytes left for
/// this user. `hint` says what to do about it.
pub fn require(at: &Path, need: u64, hint: &str) -> Result<(), BackupError> {
    match free(at) {
        Some(free) if free < need => Err(BackupError::new(
            "insufficient-disk",
            format!(
                "{need} bytes are needed on the volume of {} and {free} are free; nothing was changed. {hint}",
                at.display()
            ),
        )),
        _ => Ok(()),
    }
}

#[cfg(test)]
thread_local! {
    /// What [`free`] answers in this test instead of asking.
    pub static FREE: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

fn free(at: &Path) -> Option<u64> {
    #[cfg(test)]
    if let Some(free) = FREE.get() {
        return Some(free);
    }
    ask(at)
}

#[cfg(unix)]
fn ask(at: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::CString::new(at.as_os_str().as_bytes()).ok()?;
    // SAFETY: an all-zero statvfs is a valid out-parameter; statvfs only writes into it.
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: the NUL-terminated path and the out-parameter both live across the call.
    if unsafe { libc::statvfs(name.as_ptr(), &mut stat) } != 0 {
        return None;
    }
    // The widths of the fields differ per platform.
    #[allow(clippy::useless_conversion)]
    let free = u64::from(stat.f_bavail).saturating_mul(u64::from(stat.f_frsize));
    Some(free)
}

#[cfg(windows)]
fn ask(at: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = at.as_os_str().encode_wide().chain([0]).collect();
    let mut available = 0_u64;
    // SAFETY: the NUL-terminated wide path and the out-parameter live across the call; the two optional totals are null.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(available)
}

#[cfg(not(any(unix, windows)))]
fn ask(_: &Path) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_real_volume_answers_and_a_missing_directory_does_not_refuse() {
        let d = tempfile::tempdir().unwrap();
        assert!(ask(d.path()).is_some_and(|free| free > 0));
        assert_eq!(
            require(d.path(), u64::MAX, "hint").unwrap_err().reason,
            "insufficient-disk"
        );
        require(&d.path().join("not-there"), u64::MAX, "hint").unwrap();
    }
}
