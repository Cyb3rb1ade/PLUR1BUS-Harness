//! The random ID of a directory whose files name the directory they belong to.
//!
//! A plan or a checkpoint is only good for the root it was written under. Device and inode say
//! so while the process holds the directory, but not across a restart: a restored or moved copy
//! has new ones, and its files were refused for good. The ID is copied with the root, so the
//! copy of a whole root goes on, and files that come from another root are still refused.
//!
//! Files written before there was an ID are taken over once, when the root gets its ID. After
//! that nothing but the ID counts. A root that has files with an ID and lost its own, or whose
//! ID cannot be read, is refused and reported; a new ID would cut it off from its files.
use super::{
    atomic_write::atomic_write,
    directory::{regular_file_identity, TrustedDirectory},
    durability, kernel_lease,
};
use crate::contract::{Cancel, EngineError, StoreError};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::Read,
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock, PoisonError},
    time::{Duration, Instant},
};

/// The file under the root that holds its ID.
pub(crate) const FILE: &str = "root-id.json";
/// Beside it: the lease of whoever gives the root its ID, and its file.
const LEASE: &str = ".root-id";
pub(crate) const LEASE_FILE: &str = ".root-id.lock";
const MAX_BYTES: u64 = 4096;
/// Taking over reads and writes a few small files; another process that does it is waited for.
const WAIT: Duration = Duration::from_secs(30);
/// The root has files with an ID, and its own is gone.
pub(crate) const MISSING: &str = "root-id-missing";
/// The ID is there and cannot be read.
pub(crate) const DAMAGED: &str = "root-id-damaged";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Mark {
    version: u8,
    id: uuid::Uuid,
    /// Files from before the ID are still being taken over.
    adopting: bool,
}

/// What the files under a root say.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Holds {
    /// No file names a root.
    Nothing,
    /// Files from before there was an ID.
    Unmarked,
    /// At least one file with an ID.
    Marked,
}
/// The files of one kind of root.
pub(crate) trait Files {
    /// What is there. Only looks.
    fn holds(&self, root: &TrustedDirectory) -> Result<Holds, EngineError>;
    /// Take over what was written before there was an ID. It can be cut off anywhere and is
    /// then done again, so what is done must stay done.
    fn adopt(&self, root: &TrustedDirectory, id: &str) -> Result<(), EngineError>;
}

/// The fixed text of a refusal by the ID of a root, if `error` is one. It holds until an
/// operator puts the file back, so retained work waits for that.
pub(crate) fn refusal(error: &EngineError) -> Option<&'static str> {
    match error {
        EngineError::NotAvailable { reason } => {
            [MISSING, DAMAGED].into_iter().find(|text| text == reason)
        }
        _ => None,
    }
}
fn refuse(reason: &'static str) -> EngineError {
    crate::rpc::diagnostics::degraded("root-id", reason);
    EngineError::NotAvailable {
        reason: reason.to_owned(),
    }
}

/// The device and inode of a directory, by its path.
type Seen = BTreeMap<PathBuf, (u64, u64)>;
/// The ID of one root, read once per opened root, and what its store saw since it was opened.
#[derive(Clone, Default)]
pub(crate) struct RootId {
    id: Arc<OnceLock<String>>,
    workspaces: Arc<Mutex<Seen>>,
}
impl RootId {
    /// Refuse a workspace that was replaced under the running store. Across a restart the
    /// directory may be another one; within one process nobody restored it for this store.
    pub(crate) fn stays(&self, workspace: &TrustedDirectory) -> Result<(), StoreError> {
        let identity = workspace.identity_parts();
        let mut seen = self
            .workspaces
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(before) = seen.get(workspace.path()) {
            return if *before == identity {
                Ok(())
            } else {
                Err(StoreError::Corrupt)
            };
        }
        seen.insert(workspace.path().to_owned(), identity);
        Ok(())
    }
    /// The ID; the root gets one if it has none yet.
    pub(crate) fn settle(
        &self,
        root: &TrustedDirectory,
        files: &dyn Files,
    ) -> Result<String, EngineError> {
        if let Some(id) = self.id.get() {
            return Ok(id.clone());
        }
        let id = match read(root)? {
            Some(mark) if !mark.adopting => mark.id,
            // Whole syncs, also inside a capture: no file may name an ID that a crash takes back.
            _ => durability::undeferred(|| settle(root, files))?,
        };
        Ok(self.id.get_or_init(|| id.to_string()).clone())
    }
    /// For a reader that creates nothing: `None` while no file under the root names one.
    pub(crate) fn peek(
        &self,
        root: &TrustedDirectory,
        files: &dyn Files,
    ) -> Result<Option<String>, EngineError> {
        if self.id.get().is_none() && read(root)?.is_none() && files.holds(root)? == Holds::Nothing
        {
            return Ok(None);
        }
        self.settle(root, files).map(Some)
    }
}

fn settle(root: &TrustedDirectory, files: &dyn Files) -> Result<uuid::Uuid, EngineError> {
    let wait = Cancel::never().limited_to(Instant::now() + WAIT);
    let lease = kernel_lease::acquire(root, LEASE, &wait, &mut || {})?;
    let mark = match read(root)? {
        Some(mark) if !mark.adopting => return Ok(mark.id),
        Some(mark) => mark,
        None => {
            let holds = files.holds(root)?;
            if holds == Holds::Marked {
                return Err(refuse(MISSING));
            }
            let mark = Mark {
                version: 1,
                id: uuid::Uuid::new_v4(),
                adopting: holds == Holds::Unmarked,
            };
            write(root, &mark)?;
            mark
        }
    };
    if mark.adopting {
        files.adopt(root, &mark.id.to_string())?;
        lease.check(root)?;
        write(
            root,
            &Mark {
                adopting: false,
                ..mark
            },
        )?;
    }
    Ok(mark.id)
}

fn write(root: &TrustedDirectory, mark: &Mark) -> Result<(), StoreError> {
    let mut bytes = serde_json::to_vec(mark).map_err(|_| StoreError::Corrupt)?;
    bytes.push(b'\n');
    root.assert_unchanged()?;
    atomic_write(&root.path().join(FILE), &bytes)?;
    root.assert_unchanged()
}

/// The ID file; `None` only if there is none.
fn read(root: &TrustedDirectory) -> Result<Option<Mark>, EngineError> {
    match load(root) {
        Err(StoreError::Io {
            kind: std::io::ErrorKind::NotFound,
        }) => Ok(None),
        // A link, a directory, a second name for it, or anything that is no ID.
        Err(StoreError::Corrupt | StoreError::UntrustedPath) => Err(refuse(DAMAGED)),
        result => Ok(Some(result?)),
    }
}
fn load(root: &TrustedDirectory) -> Result<Mark, StoreError> {
    let file = root.open_file(FILE)?;
    regular_file_identity(&file)?;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(StoreError::Corrupt);
    }
    let mark: Mark = serde_json::from_slice(&bytes).map_err(|_| StoreError::Corrupt)?;
    if mark.version != 1 || mark.id.is_nil() {
        return Err(StoreError::Corrupt);
    }
    Ok(mark)
}

/// The ID of a root as a check from outside finds it: why it refuses, if it does. Only looks.
pub(crate) fn fault(root: &TrustedDirectory, files: &dyn Files) -> Option<&'static str> {
    match load(root) {
        Ok(_) => None,
        Err(StoreError::Io {
            kind: std::io::ErrorKind::NotFound,
        }) => match files.holds(root) {
            Ok(Holds::Marked) => Some(MISSING),
            _ => None,
        },
        Err(_) => Some(DAMAGED),
    }
}
