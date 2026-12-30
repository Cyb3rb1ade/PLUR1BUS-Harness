//! Deletion mask for every recall candidate source (RE-D153).
//!
//! The pin's recall consults no tombstone registry (`lib/recall-pipeline.js`
//! filters candidates only by lifecycle and ACL), so a card forgotten from the
//! active writer returns through a physically retained legacy copy. The native
//! forget keeps such copies (RE-D142); recall masks them with the same predicate
//! as the warm path: a committed deletion or a still-interrupted attempt.
//!
//! Some readers may use less than is there. A mask made for recall also takes out the critical cards that
//! wait for their person's answer, and one made for further work the disputed ones as well.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use crate::capture::critical_review::{is_disputed, Reviews};
use crate::contract::{MemoryRow, StoreError};
use crate::store::tombstone::{registry_owners, TombstoneRegistry};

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
    withheld: Option<Withheld>,
}

/// The cards a reader leaves alone although they are there.
#[derive(Clone, Debug)]
struct Withheld {
    reviews: Reviews,
    now_ms: i64,
    disputed: bool,
}

impl TombstoneMask {
    /// Bind the same store base the memory readers use.
    #[must_use]
    pub fn new(base: &Path) -> Self {
        Self {
            base: base.to_owned(),
            resolved: Arc::default(),
            owners: Arc::default(),
            withheld: None,
        }
    }

    /// The mask of a recall at `now_ms`, which also leaves out what waits for an answer.
    #[must_use]
    pub fn for_recall(base: &Path, now_ms: i64) -> Self {
        Self {
            withheld: Some(Withheld {
                reviews: Reviews::new(base),
                now_ms,
                disputed: false,
            }),
            ..Self::new(base)
        }
    }

    /// The mask of work that makes something new from cards: a merge, a derivation, the knowledge file.
    /// Neither a card that waits for an answer nor a disputed one is a ground for that.
    #[must_use]
    pub fn for_further_work(base: &Path, now_ms: i64) -> Self {
        let mut mask = Self::for_recall(base, now_ms);
        if let Some(withheld) = &mut mask.withheld {
            withheld.disputed = true;
        }
        mask
    }

    /// Whether the row owner's registry blocks this id: a committed deletion, or an
    /// interrupted attempt not yet reconciled by S5 (the warm path's predicate).
    /// A row without an owner binding cannot have been forgotten by its owner.
    /// A card that is [withheld](Self::withholds) counts as well.
    ///
    /// # Errors
    ///
    /// An unreadable or untrusted registry is an error, never an unmasked read.
    pub fn masks(&self, row: &MemoryRow) -> Result<bool, StoreError> {
        if self.withholds(row) {
            return Ok(true);
        }
        self.masks_id(&row.id, &row.agent_id, &row.stored_by)
    }

    /// Whether the card is there, but not for this reader.
    #[must_use]
    pub fn withholds(&self, row: &MemoryRow) -> bool {
        self.withheld.as_ref().is_some_and(|withheld| {
            withheld.disputed && is_disputed(row)
                || withheld.reviews.is_waiting(row, withheld.now_ms)
        })
    }

    /// The time from which on a search need not bring cards that wait ([`Self::withholds`]).
    pub(crate) fn waiting_at(&self) -> Option<i64> {
        self.withheld.as_ref().map(|withheld| withheld.now_ms)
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
        Self {
            withheld: self.withheld.as_ref().map(|withheld| Withheld {
                reviews: Reviews::new(&self.base),
                ..withheld.clone()
            }),
            ..Self::new(&self.base)
        }
    }

    /// Whether any registry blocks this card, for text that a workspace's agents share and
    /// that names only the card. `agent` is asked even without a registry file of its own.
    ///
    /// # Errors
    ///
    /// No registry records the card and one of them, or their directory, cannot be read.
    pub(crate) fn masks_card(&self, id: &str, agent: &str) -> Result<bool, StoreError> {
        let owners = self
            .owners
            .get_or_init(|| registry_owners(&self.base))
            .as_ref();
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
