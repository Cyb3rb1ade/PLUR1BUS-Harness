//! Deletion mask for every recall candidate source (RE-D153).
//!
//! The pin's recall consults no tombstone registry (`lib/recall-pipeline.js`
//! filters candidates only by lifecycle and ACL), so a card forgotten from the
//! active writer returns through a physically retained legacy copy. The native
//! forget keeps such copies (RE-D142); recall masks them with the same predicate
//! as the warm path: a committed deletion or a still-interrupted attempt.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use crate::contract::{MemoryRow, StoreError};
use crate::store::tombstone::{is_registry_owner, TombstoneRegistry};

type Resolved = Result<Arc<HashSet<String>>, StoreError>;

/// The per-agent registries beside the process store base; nothing is created or repaired.
/// One mask serves one recall call: each owner's registry is resolved once and reused,
/// so every candidate source of that call sees the same snapshot.
#[derive(Clone, Debug)]
pub struct TombstoneMask {
    base: PathBuf,
    resolved: Arc<Mutex<HashMap<String, Resolved>>>,
    /// Agents that have a registry, listed on first use.
    owners: Arc<OnceLock<Result<Vec<String>, StoreError>>>,
}

impl TombstoneMask {
    /// Bind the same store base the memory readers use.
    #[must_use]
    pub fn new(base: &Path) -> Self {
        Self {
            base: base.to_owned(),
            resolved: Arc::default(),
            owners: Arc::default(),
        }
    }

    /// Whether the row owner's registry blocks this id: a committed deletion, or an
    /// interrupted attempt not yet reconciled by S5 (the warm path's predicate).
    /// A row without an owner binding cannot have been forgotten by its owner.
    ///
    /// # Errors
    ///
    /// An unreadable or untrusted registry is an error, never an unmasked read.
    pub fn masks(&self, row: &MemoryRow) -> Result<bool, StoreError> {
        self.masks_id(&row.id, &row.agent_id, &row.stored_by)
    }

    /// The same check over a selected entry's projected `id`, `agentId` and `storedBy`.
    ///
    /// # Errors
    ///
    /// As [`Self::masks`].
    pub fn masks_entry(&self, entry: &serde_json::Value) -> Result<bool, StoreError> {
        let field = |name: &str| entry[name].as_str().unwrap_or_default();
        self.masks_id(field("id"), field("agentId"), field("storedBy"))
    }

    /// Whether any source of a REM pattern is blocked. The registry of the pattern's own agent
    /// decides; `agent` stands in for a record that names none. Name and description cannot be
    /// cleaned in part, so one blocked source drops the whole pattern.
    ///
    /// # Errors
    ///
    /// As [`Self::masks`].
    pub fn masks_pattern(
        &self,
        pattern: &serde_json::Value,
        agent: &str,
    ) -> Result<bool, StoreError> {
        let owner = pattern["agentId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .unwrap_or(agent);
        for member in pattern["memberIds"].as_array().into_iter().flatten() {
            if self.masks_id(member.as_str().unwrap_or_default(), owner, "")? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// A mask over the same base with nothing resolved yet: a second, fresh snapshot.
    #[must_use]
    pub fn refreshed(&self) -> Self {
        Self::new(&self.base)
    }

    /// Whether any registry blocks this card, for text that a workspace's agents share and
    /// that names only the card. `agent` is asked even without a registry file of its own.
    ///
    /// # Errors
    ///
    /// No registry records the card and one of them, or their directory, cannot be read.
    pub(crate) fn masks_card(&self, id: &str, agent: &str) -> Result<bool, StoreError> {
        let owners = self.owners.get_or_init(|| self.registry_owners()).as_ref();
        let mut unread = owners.err().cloned();
        for owner in std::iter::once(agent).chain(owners.into_iter().flatten().map(String::as_str))
        {
            match self.blocked(owner) {
                Ok(blocked) if blocked.contains(id) => return Ok(true),
                Ok(_) => {}
                Err(error) => unread = Some(error),
            }
        }
        unread.map_or(Ok(false), Err)
    }

    fn registry_owners(&self) -> Result<Vec<String>, StoreError> {
        let directory = self
            .base
            .parent()
            .unwrap_or(Path::new("."))
            .join("_tombstones");
        let entries = match std::fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(_) => return Err(StoreError::Unavailable),
        };
        let mut owners = Vec::new();
        for entry in entries {
            let path = entry.map_err(|_| StoreError::Unavailable)?.path();
            // Lock files and names that no writer can produce are not registries.
            if path
                .extension()
                .is_some_and(|extension| extension == "jsonl")
            {
                if let Some(owner) = path.file_stem().and_then(|stem| stem.to_str()) {
                    if is_registry_owner(owner) {
                        owners.push(owner.to_owned());
                    }
                }
            }
        }
        Ok(owners)
    }

    pub(crate) fn base(&self) -> &Path {
        &self.base
    }

    fn masks_id(&self, id: &str, agent_id: &str, stored_by: &str) -> Result<bool, StoreError> {
        // The owner exactly as `MemoryReader::source_visible` resolves it.
        let owner = if agent_id.is_empty() {
            stored_by
        } else {
            agent_id
        };
        if owner.is_empty() {
            return Ok(false);
        }
        Ok(self.blocked(owner)?.contains(id))
    }

    fn blocked(&self, owner: &str) -> Resolved {
        let mut resolved = self.resolved.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = resolved.get(owner) {
            return known.clone();
        }
        let fresh = TombstoneRegistry::new(&self.base, owner)
            .and_then(|registry| registry.recall_blocked_origins())
            .map(Arc::new);
        resolved.insert(owner.to_owned(), fresh.clone());
        fresh
    }
}
