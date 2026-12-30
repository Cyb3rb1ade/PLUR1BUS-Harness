//! Held directory capabilities for namespace routing, with the pin's verified-path fallback.
//!
//! Unix children are opened relative to a held descriptor with `openat` and `O_NOFOLLOW`.
//! Lance receives a verified descriptor alias when the host exposes one. Otherwise the held
//! identity is checked against the physical path before use, as Node's verified-path router does.

#[cfg(windows)]
use std::fs;
use std::fs::{File, OpenOptions};
use std::path::{Component, Path, PathBuf};

use crate::contract::StoreError;

use super::paths::assert_trusted_path;

#[path = "directory_append.rs"]
mod append;
#[path = "directory_replace.rs"]
mod replace;
pub(crate) use append::identity as regular_file_identity;

/// One ordinary child as seen from the held directory.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Leaf {
    /// Volume and file.
    pub(crate) identity: (u64, u64),
    /// Names the file has.
    pub(crate) links: u64,
    /// Bytes.
    pub(crate) len: u64,
}

impl Leaf {
    /// The identity of a file with exactly this one name, as `regular_file_identity` asks.
    pub(crate) fn sole_identity(&self) -> Result<(u64, u64), StoreError> {
        if self.links != 1 {
            return Err(StoreError::UntrustedPath);
        }
        Ok(self.identity)
    }
}

#[cfg(test)]
#[path = "directory_append_tests.rs"]
mod append_tests;
#[cfg(all(test, unix))]
#[path = "directory_step_tests.rs"]
mod step_tests;

#[cfg(test)]
thread_local! {
    /// Directory syncs this thread requested (cost tests).
    pub(crate) static ENTRY_SYNCS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct DirectoryId(u64, u64);

fn io_error(error: std::io::Error) -> StoreError {
    StoreError::from(error)
}

fn absolute_path(path: &Path) -> Result<PathBuf, StoreError> {
    if path.as_os_str().is_empty() {
        return Err(StoreError::InvalidInput);
    }
    #[cfg(windows)]
    if !path.is_absolute() && matches!(path.components().next(), Some(Component::Prefix(_))) {
        // A drive-relative C:child depends on per-drive process state instead of an anchor.
        return Err(StoreError::InvalidInput);
    }
    let absolute = if path.is_absolute() {
        path.to_owned()
    } else {
        std::env::current_dir().map_err(io_error)?.join(path)
    };
    let mut physical = PathBuf::new();
    for component in absolute.components() {
        if component == Component::ParentDir {
            return Err(StoreError::UntrustedPath);
        }
        if component != Component::CurDir {
            physical.push(component.as_os_str());
        }
    }
    Ok(physical)
}

fn valid_child(name: &str) -> Result<(), StoreError> {
    if name.is_empty() || matches!(name, "." | "..") || name.contains(['/', '\\', '\0']) {
        return Err(StoreError::InvalidInput);
    }
    #[cfg(windows)]
    if name.contains(':') || name.ends_with(['.', ' ']) {
        return Err(StoreError::InvalidInput);
    }
    Ok(())
}

/// A live directory handle whose identity cannot be recycled while the store uses it.
///
/// Keep this value alive for the lifetime of every connection using [`Self::lance_path`].
/// `assert_unchanged` must precede operations: it rejects a replaced pathname even when the
/// held Unix descriptor could still route safely to the original directory.
pub struct TrustedDirectory {
    physical: PathBuf,
    lance: PathBuf,
    anchor: File,
    identity: DirectoryId,
}

impl TrustedDirectory {
    /// Open an existing non-symlink directory, walking from the filesystem root without links.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        let physical = absolute_path(path)?;
        #[cfg(test)]
        super::durability_probe::walked(&physical);
        assert_trusted_path(&physical)?;
        let anchor = open_chain(&physical)?;
        let directory = Self::from_anchor(physical, anchor)?;
        directory.assert_unchanged()?;
        Ok(directory)
    }

    /// [`Self::open`] for a directory that one capture goes back to again and again (macOS and Linux).
    /// The first time in a capture it is walked to from the root. After that the handle opened then
    /// serves again, as long as the path names the same directory, and before the capture answers the
    /// path is walked once more ([`super::durability::Capture::finish`]). Another directory under the
    /// path is opened like any, for the caller to compare. Outside a capture this is [`Self::open`].
    pub(crate) fn open_in_step(path: &Path) -> Result<Self, StoreError> {
        #[cfg(unix)]
        {
            let physical = absolute_path(path)?;
            if let Some(known) = super::durability::in_step(|held| {
                let known = held.iter().find(|known| known.physical == physical);
                known.map(Self::again)
            })
            .flatten()
            {
                let known = known?;
                if known.assert_held().is_ok() {
                    return Ok(known);
                }
            }
            let directory = Self::open(&physical)?;
            directory.walk_again_before_the_answer()?;
            Ok(directory)
        }
        #[cfg(not(unix))]
        Self::open(path)
    }

    /// The same directory through a handle of its own.
    #[cfg(unix)]
    fn again(&self) -> Result<Self, StoreError> {
        Self::from_anchor(
            self.physical.clone(),
            self.anchor.try_clone().map_err(io_error)?,
        )
    }

    /// Have the capture on this thread check this directory in full before it answers. One that is
    /// known under this path already stays: were it another, that check would tell.
    #[cfg(unix)]
    fn walk_again_before_the_answer(&self) -> Result<(), StoreError> {
        let known = super::durability::in_step(|held| {
            held.iter().any(|known| known.physical == self.physical)
        });
        if known == Some(false) {
            let again = self.again()?;
            super::durability::in_step(|held| held.push(again));
        }
        Ok(())
    }

    /// Refuse a directory in the place of another one that the capture on this thread has worked in. A
    /// capture has several steps, and each opens its directories again.
    #[cfg(unix)]
    fn is_as_before_in_step(&self) -> Result<(), StoreError> {
        let replaced = super::durability::in_step(|held| {
            let known = held.iter().find(|known| known.physical == self.physical);
            known.is_some_and(|known| known.identity != self.identity)
        });
        match replaced {
            Some(true) => Err(StoreError::UntrustedPath),
            Some(false) | None => Ok(()),
        }
    }

    fn from_anchor(physical: PathBuf, anchor: File) -> Result<Self, StoreError> {
        let identity = file_identity(&anchor)?;
        let lance = route(&anchor, identity).unwrap_or_else(|| physical.clone());
        Ok(Self {
            physical,
            lance,
            anchor,
            identity,
        })
    }

    /// The absolute physical pathname that was verified when the handle was opened.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.physical
    }

    /// Persist directory-entry changes on Unix; Windows relies on synced private child files.
    /// RS1b: inside a capture scope (a removed admission record, a cleared lease) the entry
    /// change is only ordered behind the capture's writes; a lost removal is recovered as
    /// after a process killed before it.
    pub(crate) fn sync_entries(&self) -> Result<(), StoreError> {
        self.assert_unchanged()?;
        if super::durability::active() {
            return Ok(());
        }
        #[cfg(test)]
        ENTRY_SYNCS.with(|syncs| syncs.set(syncs.get() + 1));
        #[cfg(unix)]
        self.anchor.sync_all().map_err(io_error)?;
        #[cfg(all(test, unix))]
        super::durability_probe::record(self.path(), "trusted-directory");
        self.assert_unchanged()
    }

    /// Remove one ordinary single-link child under the caller's cooperating writer lease.
    /// The directory handle prevents Unix ancestor substitution from redirecting deletion.
    pub(crate) fn remove_file(&self, name: &str) -> Result<(), StoreError> {
        self.remove_file_unsynced(name)?;
        self.sync_entries()
    }

    /// Remove what interrupted atomic writes left in this directory more than an hour ago
    /// (`atomic_write::stale_temporaries`), with one directory sync. No lease is needed:
    /// after an hour no writer is between writing and renaming. Returns the number removed.
    pub(crate) fn remove_stale_temporaries(&self, now_ms: i64) -> Result<usize, StoreError> {
        let mut removed = 0;
        for name in super::atomic_write::stale_temporaries(self.path(), now_ms).map_err(io_error)? {
            if self.remove_file_unsynced(&name).is_ok() {
                removed += 1;
            }
        }
        if removed > 0 {
            self.sync_entries()?;
        }
        Ok(removed)
    }

    /// [`Self::remove_file`] without the directory sync. A caller that removes many
    /// children persists them with one [`Self::sync_entries`] at the end.
    pub(crate) fn remove_file_unsynced(&self, name: &str) -> Result<(), StoreError> {
        valid_child(name)?;
        let file = self.open_file(name)?;
        regular_file_identity(&file)?;
        self.unlink(name)
    }

    /// Remove one non-directory entry by name without opening it: a link is removed, never
    /// followed, and another link to the same file stays. For an entry that cannot be
    /// trusted as a regular file.
    pub(crate) fn remove_entry(&self, name: &str) -> Result<(), StoreError> {
        valid_child(name)?;
        self.unlink(name)?;
        self.sync_entries()
    }

    fn unlink(&self, name: &str) -> Result<(), StoreError> {
        self.assert_unchanged()?;
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            let name = std::ffi::CString::new(name).map_err(|_| StoreError::InvalidInput)?;
            // SAFETY: both held directory and NUL-terminated single child name are live.
            if unsafe { libc::unlinkat(self.anchor.as_raw_fd(), name.as_ptr(), 0) } != 0 {
                return Err(io_error(std::io::Error::last_os_error()));
            }
        }
        #[cfg(windows)]
        fs::remove_file(self.physical.join(name)).map_err(io_error)?;
        Ok(())
    }

    /// Opaque device/volume and inode/file-index identity for a native ownership envelope.
    /// This supplements the physical pathname; callers must still retain and revalidate the handle.
    pub(crate) fn identity_parts(&self) -> (u64, u64) {
        (self.identity.0, self.identity.1)
    }

    /// The verified descriptor alias, or the identity-checked physical fallback path.
    #[must_use]
    pub fn lance_path(&self) -> &Path {
        &self.lance
    }

    /// Verify the held handle, every current pathname component, and its final directory id.
    pub fn assert_unchanged(&self) -> Result<(), StoreError> {
        #[cfg(test)]
        super::durability_probe::walked(&self.physical);
        if file_identity(&self.anchor)? != self.identity {
            return Err(StoreError::UntrustedPath);
        }
        assert_trusted_path(&self.physical)?;
        let current = open_chain(&self.physical).map_err(|error| match error {
            StoreError::Io {
                kind: std::io::ErrorKind::NotFound,
            } => StoreError::UntrustedPath,
            other => other,
        })?;
        if file_identity(&current)? != self.identity {
            return Err(StoreError::UntrustedPath);
        }
        if self.lance != self.physical {
            let alias = open_alias(&self.lance)?;
            if file_identity(&alias)? != self.identity {
                return Err(StoreError::UntrustedPath);
            }
        }
        Ok(())
    }

    /// R-CAP-5: the check for each read. The pathname must still name the held directory.
    /// Every open goes through `openat` on this handle without following a leaf link, so a
    /// swapped path cannot redirect it; the full pathname walk stays in
    /// [`Self::assert_unchanged`], which the callers run at their lease and step boundaries.
    /// (The held descriptor alone cannot tell: APFS keeps the link count of a removed
    /// directory.)
    pub(crate) fn assert_held(&self) -> Result<(), StoreError> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            match std::fs::symlink_metadata(&self.physical) {
                Ok(now) if DirectoryId(now.dev(), now.ino()) == self.identity => Ok(()),
                Ok(_) => Err(StoreError::UntrustedPath),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    Err(StoreError::UntrustedPath)
                }
                Err(error) => Err(io_error(error)),
            }
        }
        #[cfg(not(unix))]
        self.assert_unchanged()
    }

    /// The check around one access of many that a capture makes through this handle. The path was
    /// walked in full when the directory was opened or its lease taken, and is again before the
    /// capture answers; in between it has to name the held directory still. So a directory put in its
    /// place, or a link to another one, refuses the very next access, and none is ever redirected,
    /// because each goes through the handle. Only a link that leads to this same directory waits for
    /// the next full walk. Outside a capture, and on Windows, where files are opened by path, this is
    /// [`Self::assert_unchanged`]. So is what comes before every operation that goes by path or takes
    /// something away: [`super::atomic_write`], Lance, removing, renaming and permissions.
    pub(crate) fn assert_in_step(&self) -> Result<(), StoreError> {
        #[cfg(unix)]
        if super::durability::active() {
            return self.assert_held();
        }
        self.assert_unchanged()
    }

    /// RS1b: [`Self::sync_entries`] after a source publication. Inside a capture scope only
    /// a directory that received a new file is synced, once, before the capture answers.
    pub(crate) fn sync_entries_after_append(&self, created: bool) -> Result<(), StoreError> {
        if !super::durability::active() {
            return self.sync_entries();
        }
        self.assert_unchanged()?;
        #[cfg(unix)]
        super::durability::sync_directory(&self.anchor, self.path(), created, "trusted-directory")
            .map_err(io_error)?;
        #[cfg(not(unix))]
        let _ = created;
        self.assert_unchanged()
    }

    /// Have the capture that runs on this thread sync this directory's entries before it
    /// answers, if they owe that; outside a capture scope nothing, as before.
    pub(crate) fn settle_entries(&self) -> Result<(), StoreError> {
        #[cfg(unix)]
        if super::durability::active() && super::durability::entries_owed(self.path()) {
            return self.sync_entries_after_append(false);
        }
        Ok(())
    }

    /// Restrict this explicitly selected state directory through its held handle on Unix.
    /// Windows retains the already verified directory DACL; this does not repair ancestors.
    pub(crate) fn restrict_private(&self) -> Result<(), StoreError> {
        self.assert_unchanged()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            self.anchor
                .set_permissions(std::fs::Permissions::from_mode(0o700))
                .map_err(io_error)?;
            self.anchor.sync_all().map_err(io_error)?;
        }
        self.assert_unchanged()
    }

    /// Open one directory segment relative to this capability; names cannot escape the parent.
    pub fn open_child(&self, name: &str) -> Result<Self, StoreError> {
        valid_child(name)?;
        self.assert_in_step()?;
        #[cfg(unix)]
        let anchor = unix_child(&self.anchor, std::ffi::OsStr::new(name))?;
        #[cfg(windows)]
        let anchor = open_chain(&self.physical.join(name))?;
        let child = Self::from_anchor(self.physical.join(name), anchor)?;
        self.assert_in_step()?;
        child.assert_in_step()?;
        #[cfg(unix)]
        child.is_as_before_in_step()?;
        Ok(child)
    }

    /// Create or open one private directory segment without following a leaf link.
    pub(crate) fn create_child(&self, name: &str) -> Result<Self, StoreError> {
        valid_child(name)?;
        self.assert_in_step()?;
        super::schema_version::before_create(&self.physical.join(name))?;
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            let child = std::ffi::CString::new(name).map_err(|_| StoreError::InvalidInput)?;
            // SAFETY: the parent fd is held and the child name is NUL-terminated.
            let status = unsafe { libc::mkdirat(self.anchor.as_raw_fd(), child.as_ptr(), 0o700) };
            if status != 0 {
                let error = std::io::Error::last_os_error();
                if error.kind() != std::io::ErrorKind::AlreadyExists {
                    return Err(io_error(error));
                }
            } else {
                super::durability::entry_created(&self.physical);
            }
        }
        #[cfg(windows)]
        if let Err(error) = fs::create_dir(self.physical.join(name)) {
            if error.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(io_error(error));
            }
        }
        self.open_child(name)
    }

    /// Create a new private ordinary file relative to this held directory. Existing
    /// files, symlinks and special files all fail; this never truncates a target.
    pub(crate) fn create_file(&self, name: &str) -> Result<File, StoreError> {
        valid_child(name)?;
        self.assert_in_step()?;
        #[cfg(unix)]
        let file = {
            use std::os::fd::{AsRawFd, FromRawFd};
            let child = std::ffi::CString::new(name).map_err(|_| StoreError::InvalidInput)?;
            // SAFETY: the directory and name are live; EXCL refuses any existing leaf.
            let fd = unsafe {
                libc::openat(
                    self.anchor.as_raw_fd(),
                    child.as_ptr(),
                    libc::O_WRONLY
                        | libc::O_CREAT
                        | libc::O_EXCL
                        | libc::O_NOFOLLOW
                        | libc::O_CLOEXEC,
                    0o600,
                )
            };
            if fd < 0 {
                return Err(directory_open_error(std::io::Error::last_os_error()));
            }
            // SAFETY: openat returned a newly owned descriptor.
            unsafe { File::from_raw_fd(fd) }
        };
        #[cfg(windows)]
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(self.physical.join(name))
            .map_err(io_error)?;
        self.assert_in_step()?;
        Ok(file)
    }

    /// Open one ordinary readonly file relative to the held directory, never following
    /// a leaf link. The caller retains this directory and checks it after consuming bytes.
    pub(crate) fn open_file(&self, name: &str) -> Result<File, StoreError> {
        valid_child(name)?;
        self.assert_held()?;
        #[cfg(unix)]
        let file = {
            use std::os::fd::{AsRawFd, FromRawFd};
            let name = std::ffi::CString::new(name).map_err(|_| StoreError::InvalidInput)?;
            // SAFETY: the directory descriptor is held, name is NUL-terminated and flags
            // open only this child. NONBLOCK prevents a substituted FIFO from hanging.
            let fd = unsafe {
                libc::openat(
                    self.anchor.as_raw_fd(),
                    name.as_ptr(),
                    libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
                )
            };
            if fd < 0 {
                return Err(directory_open_error(std::io::Error::last_os_error()));
            }
            // SAFETY: openat returned one newly owned descriptor.
            unsafe { File::from_raw_fd(fd) }
        };
        #[cfg(windows)]
        let file = self.open_windows_file(name, false)?;
        if !file.metadata().map_err(io_error)?.is_file() {
            return Err(StoreError::UntrustedPath);
        }
        self.assert_held()?;
        Ok(file)
    }

    /// Looks at one ordinary child, never following a leaf link.
    ///
    /// This is the way to check a file SQLite may hold. Under Unix, closing any descriptor of a
    /// file releases every POSIX record lock this process has on it, so nothing is opened here:
    /// the question goes relative to the held directory. Windows locks belong to the handle.
    #[cfg_attr(
        unix,
        allow(
            clippy::unnecessary_cast,
            reason = "the widths of the stat fields differ between platforms"
        )
    )]
    pub(crate) fn leaf(&self, name: &str) -> Result<Leaf, StoreError> {
        valid_child(name)?;
        self.assert_in_step()?;
        #[cfg(unix)]
        let leaf = {
            use std::os::fd::AsRawFd;
            let name = std::ffi::CString::new(name).map_err(|_| StoreError::InvalidInput)?;
            let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
            // SAFETY: the directory descriptor is held, name is NUL-terminated and the pointer
            // is valid for the one structure fstatat writes.
            let code = unsafe {
                libc::fstatat(
                    self.anchor.as_raw_fd(),
                    name.as_ptr(),
                    stat.as_mut_ptr(),
                    libc::AT_SYMLINK_NOFOLLOW,
                )
            };
            if code != 0 {
                return Err(directory_open_error(std::io::Error::last_os_error()));
            }
            // SAFETY: fstatat succeeded, so the structure is filled.
            let stat = unsafe { stat.assume_init() };
            if stat.st_mode & libc::S_IFMT != libc::S_IFREG {
                return Err(StoreError::UntrustedPath);
            }
            Leaf {
                identity: (stat.st_dev as u64, stat.st_ino as u64),
                links: stat.st_nlink as u64,
                len: u64::try_from(stat.st_size).map_err(|_| StoreError::UntrustedPath)?,
            }
        };
        #[cfg(windows)]
        let leaf = {
            let file = self.open_file(name)?;
            let (identity, links) = append::identity_and_links(&file)?;
            Leaf {
                identity,
                links,
                len: file.metadata().map_err(io_error)?.len(),
            }
        };
        self.assert_in_step()?;
        Ok(leaf)
    }

    #[cfg(windows)]
    fn open_windows_file(&self, name: &str, write: bool) -> Result<File, StoreError> {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
        };
        let path = self.physical.join(name);
        let non_file = |attributes| {
            attributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT) != 0
        };
        let file = OpenOptions::new()
            .read(true)
            .write(write)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&path)
            .map_err(|error| {
                // CreateFileW can return access denied before exposing the
                // attributes of a directory. Inspect only the leaf's metadata.
                if error.kind() == std::io::ErrorKind::PermissionDenied
                    && fs::symlink_metadata(&path)
                        .is_ok_and(|metadata| non_file(metadata.file_attributes()))
                {
                    StoreError::UntrustedPath
                } else {
                    io_error(error)
                }
            })?;
        if non_file(file.metadata().map_err(io_error)?.file_attributes()) {
            return Err(StoreError::UntrustedPath);
        }
        Ok(file)
    }

    /// Flush an already-published file on Windows. FlushFileBuffers requires
    /// write access; reopen without creating or truncating and bind the same file.
    #[cfg(windows)]
    pub(crate) fn flush_existing_file(
        &self,
        name: &str,
        identity: (u64, u64),
    ) -> Result<(), StoreError> {
        valid_child(name)?;
        self.assert_unchanged()?;
        let file = self.open_windows_file(name, true)?;
        if regular_file_identity(&file)? != identity {
            return Err(StoreError::UntrustedPath);
        }
        self.assert_unchanged()?;
        file.sync_all().map_err(io_error)
    }
}

#[cfg(unix)]
fn unix_policy(file: &File) -> Result<(), StoreError> {
    use std::os::unix::fs::MetadataExt;
    let metadata = file.metadata().map_err(io_error)?;
    // SAFETY: geteuid only reads this process's effective identity.
    let user = unsafe { libc::geteuid() };
    if !metadata.is_dir()
        || (metadata.uid() != 0 && metadata.uid() != user)
        || (metadata.mode() & 0o022 != 0 && metadata.mode() & 0o1000 == 0)
    {
        return Err(StoreError::UntrustedPath);
    }
    Ok(())
}

#[cfg(unix)]
fn unix_flags() -> i32 {
    libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC
}

#[cfg(unix)]
fn unix_child(parent: &File, name: &std::ffi::OsStr) -> Result<File, StoreError> {
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::CString::new(name.as_bytes()).map_err(|_| StoreError::InvalidInput)?;
    // SAFETY: parent owns a live directory fd; the NUL-terminated name and flags are valid.
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | unix_flags(),
        )
    };
    if fd < 0 {
        return Err(directory_open_error(std::io::Error::last_os_error()));
    }
    // SAFETY: successful openat returned one newly owned descriptor.
    let file = unsafe { File::from_raw_fd(fd) };
    unix_policy(&file)?;
    Ok(file)
}

/// Windows has no error number for a symlink in the path: its callers open with `FILE_FLAG_OPEN_REPARSE_POINT` and
/// refuse a reparse point by its attributes afterwards.
#[cfg(windows)]
fn directory_open_error(error: std::io::Error) -> StoreError {
    io_error(error)
}

#[cfg(unix)]
fn directory_open_error(error: std::io::Error) -> StoreError {
    if matches!(error.raw_os_error(), Some(libc::ELOOP | libc::ENOTDIR)) {
        StoreError::UntrustedPath
    } else {
        io_error(error)
    }
}

#[cfg(unix)]
fn open_chain(path: &Path) -> Result<File, StoreError> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut anchor = OpenOptions::new()
        .read(true)
        .custom_flags(unix_flags())
        .open(Path::new("/"))
        .map_err(directory_open_error)?;
    unix_policy(&anchor)?;
    for component in path.components() {
        match component {
            Component::RootDir => {}
            Component::Normal(name) => anchor = unix_child(&anchor, name)?,
            _ => return Err(StoreError::UntrustedPath),
        }
    }
    Ok(anchor)
}

#[cfg(unix)]
fn file_identity(file: &File) -> Result<DirectoryId, StoreError> {
    use std::os::unix::fs::MetadataExt;
    let metadata = file.metadata().map_err(io_error)?;
    if !metadata.is_dir() {
        return Err(StoreError::UntrustedPath);
    }
    Ok(DirectoryId(metadata.dev(), metadata.ino()))
}

#[cfg(unix)]
fn open_alias(path: &Path) -> Result<File, StoreError> {
    use std::os::unix::fs::OpenOptionsExt;
    // This deliberately follows only our verified fd alias, never a caller-supplied path.
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC)
        .open(path.join("."))
        .map_err(io_error)
}

#[cfg(unix)]
fn route(file: &File, identity: DirectoryId) -> Option<PathBuf> {
    use std::os::fd::AsRawFd;
    let fd = file.as_raw_fd();
    #[cfg(target_os = "linux")]
    let candidates = vec![
        PathBuf::from(format!("/proc/self/fd/{fd}")),
        PathBuf::from(format!("/dev/fd/{fd}")),
    ];
    #[cfg(not(target_os = "linux"))]
    let candidates = vec![PathBuf::from(format!("/dev/fd/{fd}"))];
    candidates.into_iter().find(|candidate| {
        open_alias(candidate)
            .is_ok_and(|alias| file_identity(&alias).is_ok_and(|found| found == identity))
    })
}

#[cfg(windows)]
fn windows_open(path: &Path) -> Result<File, StoreError> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_READ_ATTRIBUTES,
    };
    let metadata = fs::symlink_metadata(path).map_err(io_error)?;
    if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(StoreError::UntrustedPath);
    }
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(io_error)?;
    let held = file.metadata().map_err(io_error)?;
    if !held.is_dir() || held.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(StoreError::UntrustedPath);
    }
    Ok(file)
}

#[cfg(windows)]
fn file_identity(file: &File) -> Result<DirectoryId, StoreError> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    // SAFETY: the correctly laid out POD is populated through a live owned handle.
    let mut information: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: the handle and output buffer remain live for the duration of this query.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut information) } == 0 {
        return Err(io_error(std::io::Error::last_os_error()));
    }
    Ok(DirectoryId(
        u64::from(information.dwVolumeSerialNumber),
        (u64::from(information.nFileIndexHigh) << 32) | u64::from(information.nFileIndexLow),
    ))
}

#[cfg(windows)]
fn open_chain(path: &Path) -> Result<File, StoreError> {
    let mut walked = PathBuf::new();
    let mut held = Vec::new();
    for component in path.components() {
        walked.push(component.as_os_str());
        match component {
            Component::Prefix(_) => continue,
            Component::RootDir | Component::Normal(_) => {}
            _ => return Err(StoreError::UntrustedPath),
        }
        let file = windows_open(&walked)?;
        let identity = file_identity(&file)?;
        held.push((walked.clone(), file, identity));
    }
    // Verify every ancestor after the child is pinned; a swapped ancestor cannot redirect it.
    for (name, _, identity) in &held {
        if file_identity(&windows_open(name)?)? != *identity {
            return Err(StoreError::UntrustedPath);
        }
    }
    held.pop()
        .map(|(_, file, _)| file)
        .ok_or(StoreError::InvalidInput)
}

#[cfg(windows)]
fn open_alias(path: &Path) -> Result<File, StoreError> {
    windows_open(path)
}

#[cfg(windows)]
fn route(_file: &File, _identity: DirectoryId) -> Option<PathBuf> {
    None
}
