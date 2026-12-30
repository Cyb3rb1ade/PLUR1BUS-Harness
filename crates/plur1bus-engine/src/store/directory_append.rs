//! Directory-relative durable JSONL writes for the principal-bound Neo writer.
use super::{directory_open_error, valid_child, TrustedDirectory};
use crate::{
    contract::{EngineError, StoreError},
    text::json::{write_json, TolerantJsonValue as Json},
};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
};

impl TrustedDirectory {
    /// Resume only the exact frozen binary append. Caller owns the writer lease and authorizes
    /// the payload; a complete prefix digest and every existing suffix byte must match first.
    pub(crate) fn append_binary_replay_durable(
        &self,
        name: &str,
        prefix_len: u64,
        prefix_sha: &[u8; 32],
        suffix: &[u8],
        max_bytes: usize,
        cancel: &crate::contract::Cancel,
    ) -> Result<usize, EngineError> {
        use sha2::{Digest, Sha256};
        cancel.check()?;
        valid_child(name)?;
        let prefix = usize::try_from(prefix_len).map_err(|_| StoreError::InvalidInput)?;
        let total = prefix
            .checked_add(suffix.len())
            .ok_or(StoreError::InvalidInput)?;
        if total > max_bytes || (prefix == 0 && *prefix_sha != <[u8; 32]>::from(Sha256::digest([])))
        {
            return Err(StoreError::InvalidInput.into());
        }
        let mut file = AppendFile::open_mode(self, name, prefix == 0)?;
        let current = usize::try_from(file.file.metadata().map_err(StoreError::from)?.len())
            .map_err(|_| StoreError::Corrupt)?;
        if current < prefix || current > total {
            return Err(StoreError::Corrupt.into());
        }
        file.file
            .seek(SeekFrom::Start(0))
            .map_err(StoreError::from)?;
        let mut buffer = [0; 65536];
        let mut hashed = 0;
        let mut sha = Sha256::new();
        while hashed < prefix {
            cancel.check()?;
            let count = (prefix - hashed).min(buffer.len());
            file.file
                .read_exact(&mut buffer[..count])
                .map_err(StoreError::from)?;
            sha.update(&buffer[..count]);
            hashed += count;
        }
        let digest: [u8; 32] = sha.finalize().into();
        if &digest != prefix_sha {
            return Err(StoreError::Corrupt.into());
        }
        let present = current - prefix;
        let mut checked = 0;
        while checked < present {
            cancel.check()?;
            let count = (present - checked).min(buffer.len());
            file.file
                .read_exact(&mut buffer[..count])
                .map_err(StoreError::from)?;
            if buffer[..count] != suffix[checked..checked + count] {
                return Err(StoreError::Corrupt.into());
            }
            checked += count;
        }
        file.check()?;
        if file.file.metadata().map_err(StoreError::from)?.len() != current as u64 {
            return Err(StoreError::Unavailable.into());
        }
        cancel.check()?;
        if present < suffix.len() {
            if current == 0 {
                super::super::durability::entry_created(self.path());
            }
            file.write_at_end(&suffix[present..])?;
        }
        // Even a complete suffix may come from a process killed between write and fsync.
        // Re-acknowledgement must sync it before a caller publishes its manifest.
        super::super::durability::sync_file(
            &file.file,
            &self.path().join(name),
            super::super::durability::Kind::Source,
            "append-file",
        )
        .map_err(StoreError::from)?;
        #[cfg(unix)]
        super::super::durability::sync_directory(
            &self.anchor,
            self.path(),
            prefix == 0,
            "append-directory",
        )
        .map_err(StoreError::from)?;
        file.check()?;
        Ok(suffix.len() - present)
    }
    /// Reconfirm an existing ordinary file's durability before acknowledging recovered rows.
    pub(crate) fn sync_file_durable(&self, name: &str) -> Result<(), StoreError> {
        let file = AppendFile::open_mode(self, name, false)?;
        file.sync_contents()?;
        file.sync_parent()?;
        file.check()
    }

    /// Sync an existing ordinary file that an earlier capture wrote. Nothing is read out or
    /// written, so neither its permissions to write nor a second name of it matter: both
    /// refuse an append, not the promise about what is already in it.
    pub(crate) fn sync_existing_file(&self, name: &str) -> Result<(), StoreError> {
        self.assert_unchanged()?;
        let Some(file) = open_to_sync(self, name)? else {
            return Ok(());
        };
        let (synced, _) = identity_and_links(&file)?;
        super::super::durability::sync_file(
            &file,
            &self.path().join(name),
            super::super::durability::Kind::Source,
            "append-file",
        )?;
        // The name still leads to the file that was synced.
        self.assert_unchanged()?;
        if identity_and_links(&self.open_file(name)?)?.0 != synced {
            return Err(StoreError::UntrustedPath);
        }
        Ok(())
    }

    /// Publish separately synced JSONL files with one final directory sync. The caller
    /// holds its writer lease and keeps a durable replay plan until this returns.
    pub(crate) fn publish_jsonl<T>(
        &self,
        write: impl FnOnce(&mut JsonlPublication<'_>) -> Result<T, EngineError>,
    ) -> Result<T, EngineError> {
        let mut publication = JsonlPublication {
            directory: self,
            files: BTreeMap::new(),
            created: false,
        };
        let value = write(&mut publication)?;
        publication.verify_files()?;
        self.sync_entries_after_append(publication.created)?;
        publication.verify_files()?;
        Ok(value)
    }
    /// Drop only an incomplete final JSONL record under the caller's writer lease. Both lengths
    /// come from a bounded, validated read of this same file; complete malformed lines are errors.
    pub(crate) fn truncate_jsonl_tail(
        &self,
        name: &str,
        expected: u64,
        committed: u64,
    ) -> Result<(), StoreError> {
        self.cut_jsonl_tail(name, expected, committed).map(drop)
    }

    /// [`Self::truncate_jsonl_tail`], returning the identity of the file it cut.
    fn cut_jsonl_tail(
        &self,
        name: &str,
        expected: u64,
        committed: u64,
    ) -> Result<(u64, u64), StoreError> {
        if committed >= expected {
            return Err(StoreError::InvalidInput);
        }
        let mut file = AppendFile::open_mode(self, name, false)?;
        if file.file.metadata().map_err(StoreError::from)?.len() != expected {
            return Err(StoreError::Unavailable);
        }
        if committed > 0 {
            file.file.seek(SeekFrom::Start(committed - 1))?;
            let mut last = [0];
            file.file.read_exact(&mut last)?;
            if last[0] != b'\n' {
                return Err(StoreError::InvalidInput);
            }
        }
        file.check()?;
        file.file.set_len(committed)?;
        super::super::durability::sync_file(
            &file.file,
            &self.path().join(name),
            super::super::durability::Kind::Source,
            "append-file",
        )?;
        file.check()?;
        Ok(file.identity)
    }
    /// Append one bounded ordered JSON record through this held directory and sync its file.
    /// The caller must hold the workspace writer lease and authorize the record first. This
    /// method supplies path integrity, not authorization or multi-record transaction semantics.
    /// A torn tail is closed before the new line. New files are private on Unix. The directory
    /// is also synced on Unix; Windows uses the existing private-parent policy and file sync.
    /// A failure after writing may have persisted bytes: callers must recover through their WAL.
    pub fn append_jsonl_durable(
        &self,
        name: &str,
        record: &Json,
        max_bytes: usize,
    ) -> Result<(), StoreError> {
        let line = bounded_line(name, record, max_bytes)?;
        AppendFile::open(self, name)?.append(line.as_bytes())
    }
}

pub(crate) struct JsonlPublication<'a> {
    directory: &'a TrustedDirectory,
    files: BTreeMap<String, (u64, u64)>,
    /// RS1b: a file was created, so its directory entry needs the capture's final sync.
    created: bool,
}

impl JsonlPublication<'_> {
    pub(crate) fn append(
        &mut self,
        name: &str,
        record: &Json,
        max_bytes: usize,
    ) -> Result<(), StoreError> {
        let line = bounded_line(name, record, max_bytes)?;
        let mut file = AppendFile::open(self.directory, name)?;
        self.pin(name, file.identity)?;
        file.append_and_sync_file(line.as_bytes())?;
        self.created |= file.created;
        Ok(())
    }

    /// Cut an incomplete final record of `name` inside this publication (RY-B2 handoff 4).
    /// The cut file is pinned like an appended one, so it is rechecked before and after the
    /// parent sync even when the publication appends no row to it.
    pub(crate) fn truncate_tail(
        &mut self,
        name: &str,
        expected: u64,
        committed: u64,
    ) -> Result<(), StoreError> {
        let identity = self.directory.cut_jsonl_tail(name, expected, committed)?;
        self.pin(name, identity)
    }

    pub(crate) fn confirm_existing(&mut self, name: &str) -> Result<(), StoreError> {
        let file = AppendFile::open_mode(self.directory, name, false)?;
        self.pin(name, file.identity)?;
        file.sync_contents()
    }

    fn pin(&mut self, name: &str, file: (u64, u64)) -> Result<(), StoreError> {
        if *self.files.entry(name.to_owned()).or_insert(file) != file {
            return Err(StoreError::UntrustedPath);
        }
        Ok(())
    }

    fn verify_files(&self) -> Result<(), StoreError> {
        for (name, expected) in &self.files {
            if identity(&self.directory.open_file(name)?)? != *expected {
                return Err(StoreError::UntrustedPath);
            }
        }
        Ok(())
    }
}

fn bounded_line(name: &str, record: &Json, max_bytes: usize) -> Result<String, StoreError> {
    valid_child(name)?;
    let line = write_json(record);
    // Include both framing bytes even when this file does not need a torn-tail separator.
    if line
        .len()
        .checked_add(2)
        .is_none_or(|size| size > max_bytes)
    {
        return Err(StoreError::InvalidInput);
    }
    Ok(line)
}

pub(super) struct AppendFile<'a> {
    directory: &'a TrustedDirectory,
    name: &'a str,
    file: File,
    identity: (u64, u64),
    /// The file was empty before this append (new, or truncated to nothing).
    created: bool,
}
impl<'a> AppendFile<'a> {
    pub(super) fn open(directory: &'a TrustedDirectory, name: &'a str) -> Result<Self, StoreError> {
        Self::open_mode(directory, name, true)
    }
    fn open_mode(
        directory: &'a TrustedDirectory,
        name: &'a str,
        create: bool,
    ) -> Result<Self, StoreError> {
        valid_child(name)?;
        directory.assert_in_step()?;
        // What a capture appends counts only if the path still leads here when it answers.
        #[cfg(unix)]
        directory.walk_again_before_the_answer()?;
        let file = open_child(directory, name, create)?;
        let identity = identity(&file)?;
        let out = Self {
            directory,
            name,
            file,
            identity,
            created: false,
        };
        out.check()?;
        Ok(out)
    }
    fn check(&self) -> Result<(), StoreError> {
        // A held directory replaced at its path refuses the append before any target is opened.
        self.directory.assert_in_step()?;
        let current = self.directory.open_file(self.name)?;
        if identity(&current)? != self.identity || identity(&self.file)? != self.identity {
            return Err(StoreError::UntrustedPath);
        }
        Ok(())
    }
    pub(super) fn append(&mut self, line: &[u8]) -> Result<(), StoreError> {
        self.append_and_sync_file(line)?;
        self.sync_parent()?;
        self.check()
    }

    fn append_and_sync_file(&mut self, line: &[u8]) -> Result<(), StoreError> {
        self.check()?;
        let mut record = Vec::with_capacity(line.len() + 2);
        let length = self.file.metadata()?.len();
        if length == 0 && !self.created {
            self.created = true;
            // Said before the write: the next append sees a file that is not new.
            super::super::durability::entry_created(self.directory.path());
        }
        if length > 0 {
            self.file.seek(SeekFrom::End(-1))?;
            let mut last = [0];
            self.file.read_exact(&mut last)?;
            if last[0] != b'\n' {
                record.push(b'\n');
            }
        }
        record.extend_from_slice(line);
        record.push(b'\n');
        self.check()?;
        self.write_at_end(&record)?;
        self.sync_contents()
    }

    fn sync_contents(&self) -> Result<(), StoreError> {
        self.check()?;
        super::super::durability::sync_file(
            &self.file,
            &self.directory.path().join(self.name),
            super::super::durability::Kind::Source,
            "append-file",
        )?;
        self.check()
    }

    fn sync_parent(&self) -> Result<(), StoreError> {
        #[cfg(unix)]
        super::super::durability::sync_directory(
            &self.directory.anchor,
            self.directory.path(),
            self.created,
            "append-directory",
        )?;
        Ok(())
    }

    fn write_at_end(&mut self, bytes: &[u8]) -> Result<(), StoreError> {
        // All append callers hold the writer lease. A Windows handle needs
        // FILE_WRITE_DATA for sync and torn-tail repair, so seek under that lease.
        #[cfg(windows)]
        self.file.seek(SeekFrom::End(0))?;
        self.file.write_all(bytes)?;
        Ok(())
    }
}

#[cfg(unix)]
fn open_child(directory: &TrustedDirectory, name: &str, create: bool) -> Result<File, StoreError> {
    use std::os::fd::{AsRawFd, FromRawFd};
    let name = std::ffi::CString::new(name).map_err(|_| StoreError::InvalidInput)?;
    // SAFETY: both the held directory descriptor and NUL-terminated child name are live.
    // NONBLOCK refuses to hang on a substituted FIFO; identity() then rejects special files.
    let fd = unsafe {
        libc::openat(
            directory.anchor.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDWR
                | libc::O_APPEND
                | if create { libc::O_CREAT } else { 0 }
                | libc::O_NOFOLLOW
                | libc::O_CLOEXEC
                | libc::O_NONBLOCK,
            0o600,
        )
    };
    if fd < 0 {
        return Err(directory_open_error(std::io::Error::last_os_error()));
    }
    // SAFETY: openat returned a newly owned file descriptor.
    Ok(unsafe { File::from_raw_fd(fd) })
}
#[cfg(windows)]
fn open_child(directory: &TrustedDirectory, name: &str, create: bool) -> Result<File, StoreError> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
    };
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(create)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(directory.path().join(name))
        .map_err(directory_open_error)?;
    if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(StoreError::UntrustedPath);
    }
    Ok(file)
}
/// A handle for [`TrustedDirectory::sync_existing_file`]; `None` leaves the file out.
#[cfg(unix)]
fn open_to_sync(directory: &TrustedDirectory, name: &str) -> Result<Option<File>, StoreError> {
    directory.open_file(name).map(Some)
}
/// Windows flushes through a handle with write access only, which a read-only file refuses.
/// Every append there was flushed by the append itself, before its turn was settled, so such
/// a file owes nothing; the replay file is still synced.
#[cfg(windows)]
fn open_to_sync(directory: &TrustedDirectory, name: &str) -> Result<Option<File>, StoreError> {
    match open_child(directory, name, false) {
        Ok(file) => Ok(Some(file)),
        Err(error) => {
            let file = directory.open_file(name)?;
            if file.metadata()?.permissions().readonly() {
                return Ok(None);
            }
            Err(error)
        }
    }
}
pub(crate) fn identity(file: &File) -> Result<(u64, u64), StoreError> {
    let (identity, links) = identity_and_links(file)?;
    if links != 1 {
        return Err(StoreError::UntrustedPath);
    }
    Ok(identity)
}

#[cfg(unix)]
fn identity_and_links(file: &File) -> Result<((u64, u64), u64), StoreError> {
    use std::os::unix::fs::MetadataExt;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(StoreError::UntrustedPath);
    }
    Ok(((metadata.dev(), metadata.ino()), metadata.nlink()))
}
#[cfg(windows)]
pub(super) fn identity_and_links(file: &File) -> Result<((u64, u64), u64), StoreError> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    if !file.metadata()?.is_file() {
        return Err(StoreError::UntrustedPath);
    }
    // SAFETY: this POD is initialized for an output-only Windows API parameter.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: File owns its live handle and info is a valid writable output buffer.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok((
        (
            u64::from(info.dwVolumeSerialNumber),
            (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
        ),
        u64::from(info.nNumberOfLinks),
    ))
}
