//! The small files in `<store base>/control/` that a command writes and the engine only reads.
use super::directory::TrustedDirectory;
use crate::contract::StoreError;
use std::{
    fs::File,
    io::{ErrorKind, Read},
    path::Path,
};

/// The text of `control/<name>`, `None` without such a file. A link, another owner, rights for anybody
/// else and more than `limit` bytes are errors.
pub(crate) fn read(base: &Path, name: &str, limit: u64) -> Result<Option<String>, StoreError> {
    let open = || {
        TrustedDirectory::open(base)?
            .open_child("control")?
            .open_file(name)
    };
    let file = match open() {
        Err(StoreError::Io {
            kind: ErrorKind::NotFound,
        }) => return Ok(None),
        file => file?,
    };
    of_this_user(&file)?;
    text(file, limit).map(Some)
}

pub(super) fn text(file: File, limit: u64) -> Result<String, StoreError> {
    let mut content = String::new();
    file.take(limit + 1).read_to_string(&mut content)?;
    if content.len() as u64 > limit {
        return Err(StoreError::Corrupt);
    }
    Ok(content)
}

/// Written by this user and open to nobody else, as the file of the workspace keys beside it.
#[cfg(unix)]
fn of_this_user(file: &File) -> Result<(), StoreError> {
    use std::os::unix::fs::MetadataExt;
    let metadata = file.metadata()?;
    // SAFETY: geteuid has no preconditions and does not fail.
    let user = unsafe { libc::geteuid() };
    if metadata.uid() != user || metadata.mode() & 0o077 != 0 {
        return Err(StoreError::UntrustedPath);
    }
    Ok(())
}
#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps, reason = "Unix checks owner and mode here")]
fn of_this_user(_: &File) -> Result<(), StoreError> {
    Ok(())
}
