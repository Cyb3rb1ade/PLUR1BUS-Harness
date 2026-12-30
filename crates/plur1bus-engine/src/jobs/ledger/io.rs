//! Bounded ordinary-file reads beneath held directories; no link-following fallback.
use crate::{
    contract::{Cancel, EngineError, StoreError},
    store::{
        atomic_write::stale_temporaries,
        directory::{regular_file_identity, TrustedDirectory},
    },
};
use std::io::{Read, Write};
pub(super) fn child(
    dir: &TrustedDirectory,
    name: &str,
) -> Result<Option<TrustedDirectory>, EngineError> {
    match dir.open_child(name) {
        Ok(child) => Ok(Some(child)),
        Err(StoreError::Io {
            kind: std::io::ErrorKind::NotFound,
        }) => Ok(None),
        Err(e) => Err(e.into()),
    }
}
pub(crate) fn read(
    dir: &TrustedDirectory,
    name: &str,
    max: usize,
    cancel: &Cancel,
) -> Result<Option<Vec<u8>>, EngineError> {
    cancel.check()?;
    let mut file = match dir.open_file(name) {
        Ok(file) => file,
        Err(StoreError::Io {
            kind: std::io::ErrorKind::NotFound,
        }) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let identity = regular_file_identity(&file)?;
    let size = file.metadata().map_err(StoreError::from)?.len();
    if size > max as u64 {
        return Err(StoreError::Corrupt.into());
    }
    let mut bytes = Vec::new();
    let mut chunk = [0; 65536];
    loop {
        cancel.check()?;
        let read = file.read(&mut chunk).map_err(StoreError::from)?;
        if read == 0 {
            break;
        }
        if bytes.len() + read > max {
            return Err(StoreError::Corrupt.into());
        }
        bytes.extend_from_slice(&chunk[..read]);
    }
    if regular_file_identity(&dir.open_file(name)?)? != identity
        || file.metadata().map_err(StoreError::from)?.len() != size
        || bytes.len() as u64 != size
    {
        return Err(StoreError::Unavailable.into());
    }
    dir.assert_unchanged()?;
    Ok(Some(bytes))
}
pub(super) fn sync(dir: &TrustedDirectory) -> Result<(), EngineError> {
    dir.sync_entries()?;
    Ok(())
}
pub(super) fn remove(dir: &TrustedDirectory, name: &str) -> Result<(), EngineError> {
    dir.remove_file(name)?;
    Ok(())
}

/// Verify only the exact acknowledged row span; unrelated earlier ledger content is not reread per marker.
pub(super) fn verify_range(
    dir: &TrustedDirectory,
    name: &str,
    offset: u64,
    bytes: &[u8],
    cancel: &Cancel,
) -> Result<(), EngineError> {
    use std::io::{Seek, SeekFrom};
    cancel.check()?;
    let mut file = dir.open_file(name)?;
    let identity = regular_file_identity(&file)?;
    file.seek(SeekFrom::Start(offset))
        .map_err(StoreError::from)?;
    let mut buffer = [0; 65536];
    let mut position = 0;
    while position < bytes.len() {
        cancel.check()?;
        let count = (bytes.len() - position).min(buffer.len());
        file.read_exact(&mut buffer[..count])
            .map_err(StoreError::from)?;
        if buffer[..count] != bytes[position..position + count] {
            return Err(StoreError::Corrupt.into());
        }
        position += count;
    }
    if regular_file_identity(&dir.open_file(name)?)? != identity {
        return Err(StoreError::UntrustedPath.into());
    }
    dir.assert_unchanged()?;
    Ok(())
}

pub(crate) fn identity(
    dir: &TrustedDirectory,
    name: &str,
) -> Result<Option<(u64, u64)>, EngineError> {
    match dir.open_file(name) {
        Ok(file) => Ok(Some(regular_file_identity(&file)?)),
        Err(StoreError::Io {
            kind: std::io::ErrorKind::NotFound,
        }) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// A job that was killed between writing and renaming leaves everything the file was to hold. Nobody else
/// knows of it, so the next one that writes the file takes it away.
pub(crate) fn remove_leftovers(dir: &TrustedDirectory, target: &str) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let now = now.map_or(0, |now| i64::try_from(now.as_millis()).unwrap_or(0));
    let own = format!(".{target}.");
    for name in stale_temporaries(dir.path(), now).unwrap_or_default() {
        if name.starts_with(&own) {
            let _ = dir.remove_file_unsynced(&name);
        }
    }
}

pub(crate) fn replace(
    dir: &TrustedDirectory,
    target: &str,
    before: Option<&[u8]>,
    bytes: &[u8],
    max: usize,
    cancel: &Cancel,
    check: &dyn Fn() -> Result<(), EngineError>,
) -> Result<(), EngineError> {
    remove_leftovers(dir, target);
    let name = format!(
        ".{target}.{}.{:012x}.tmp",
        std::process::id(),
        uuid::Uuid::new_v4().as_u128() & 0xffff_ffff_ffff
    );
    let mut file = dir.create_file(&name)?;
    let staged_identity = regular_file_identity(&file)?;
    let result = (|| {
        file.write_all(bytes).map_err(StoreError::from)?;
        file.sync_all().map_err(StoreError::from)?;
        drop(file);
        check()?;
        let old_identity = identity(dir, target)?;
        if read(dir, target, max, cancel)?.as_deref() != before {
            return Err(StoreError::Unavailable.into());
        }
        check()?;
        dir.replace_staged(&name, target, staged_identity, old_identity)?;
        Ok(())
    })();
    if result.is_err() && identity(dir, &name).ok().flatten() == Some(staged_identity) {
        let _ = dir.remove_file(&name);
    }
    result
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "synthetic files")]
mod tests {
    use super::*;
    use std::{
        fs,
        time::{Duration, SystemTime},
    };

    #[test]
    fn what_a_killed_job_left_of_the_file_goes_with_the_next_write() {
        let root = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let dir = TrustedDirectory::open(root.path()).unwrap();
        let old = SystemTime::now() - Duration::from_secs(2 * 60 * 60);
        let names = [
            ("own", ".state.json.4242.0123456789ab.tmp", old),
            (
                "in work",
                ".state.json.4243.0123456789ab.tmp",
                SystemTime::now(),
            ),
            ("another", ".notes.json.4242.0123456789ab.tmp", old),
            ("somebody", ".state.json.swp", old),
        ];
        for (text, name, at) in names {
            let file = fs::File::create(root.path().join(name)).unwrap();
            (&file).write_all(text.as_bytes()).unwrap();
            file.set_modified(at).unwrap();
        }
        let (cancel, free) = (Cancel::never(), || Ok(()));
        replace(&dir, "state.json", None, b"{}", 100, &cancel, &free).unwrap();
        // One that is stopped leaves nothing.
        let stop = || Err(StoreError::Unavailable.into());
        let stopped = replace(&dir, "state.json", Some(b"{}"), b"[]", 100, &cancel, &stop);
        assert!(stopped.is_err());
        let left = fs::read_dir(root.path()).unwrap();
        let mut left = left
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect::<Vec<_>>();
        left.sort();
        let mut wanted = [names[1].1, names[2].1, names[3].1, "state.json"];
        wanted.sort_unstable();
        assert_eq!(left, wanted);
        assert_eq!(fs::read(root.path().join("state.json")).unwrap(), b"{}");
    }
}
