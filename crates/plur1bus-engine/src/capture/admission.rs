//! Original capture input retained independently of the Node-compatible row-ID WAL.
//! A source record is private recovery material, never a grant or an inferred new message.
use super::pipeline::{CapturePostStore, ReminderEffect};
use super::{
    replay_guard::turn_key_of,
    shared_scope::{CapturePolicy, PolicyDecision},
    wal::kernel_lock,
};
use crate::{
    context::{workspace_keys::undecided, RequestContext},
    contract::{
        Cancel, CaptureOptions, EngineError, HostError, HostServices, StoreError, TurnRecord,
    },
    neo::turn_batch::{valid_metadata, MessageMetadata},
    ops::workspace_policy::{PolicyError, PolicyStore},
    store::{
        directory::TrustedDirectory,
        origin_stamp::OriginStamp,
        paths::secure_dir,
        root_id::{self, Holds, RootId},
    },
};
use serde::{Deserialize, Serialize};
#[path = "admission_io.rs"]
mod io;
pub(super) use io::row_digest;
use io::{read, read_with_budget, validate, write};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};
pub(super) const MAX_BYTES: usize = 64 * 1024 * 1024;
/// Open records per owner scope (agent and owner); other owners never count (RE-D159).
const MAX_PENDING: usize = 512;

/// The owner scope of a retained record: a digest of agent and owner, never content.
pub(super) fn scope_of(agent: &str, owner: &str) -> Result<String, StoreError> {
    Ok(digest(&(agent, owner))?[..16].to_owned())
}
/// The admission root under the store base and its lease directory.
const ROOT: &str = super::ADMISSIONS;
const LEASES: &str = ".leases";
/// Below an owner scope: the records nobody goes on with, for `1staid check` and for the seven
/// days that retained input has. A turn reads nothing here.
const ASIDE: &str = "set-aside";
/// Why a record can be set aside besides the reasons of a step.
const ASIDE_REASONS: [&str; 4] = [
    "recovery-exhausted",
    "config-changed",
    "workspace-identity-changed",
    "caller-changed",
];
fn hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
/// `<hash64>.json`, the hash of agent and turn key: a record inside its owner scope's
/// directory `<scope16>/` (RE-D162).
fn record_name(name: &str) -> bool {
    name.strip_suffix(".json").is_some_and(|hash| hex(hash, 64))
}
/// The file name of a turn's record in its owner scope's directory.
fn record_file(agent: &str, key: &str) -> Result<String, StoreError> {
    Ok(format!("{}.json", digest(&(agent, key))?))
}
/// A top-level file of one of the two earlier branch formats: `<hash64>.json` (RE-D156) or
/// `<scope16>-<hash64>.json` (RE-D159).
fn earlier_format(name: &str) -> bool {
    name.strip_suffix(".json").is_some_and(|stem| {
        hex(stem, 64)
            || stem
                .split_once('-')
                .is_some_and(|(scope, hash)| hex(scope, 16) && hex(hash, 64))
    })
}
/// What a top-level entry of the admission root is, from its name and kind alone. There is
/// no entry count after which this changes (the RE-D156 ceiling of 50 000 entries is gone).
#[derive(Debug, PartialEq, Eq)]
pub(super) enum TopLevel {
    /// The lease directory.
    Leases,
    /// An owner scope's directory.
    Scope,
    /// The ID of the root, or the lease of whoever gives it one.
    Id,
    /// A file of an earlier branch format: removed without migration.
    Earlier,
    /// Anything else: kept, counted and reported.
    Foreign,
}
pub(super) fn classify(name: &str, directory: bool) -> TopLevel {
    if directory && name == LEASES {
        TopLevel::Leases
    } else if directory && hex(name, 16) {
        TopLevel::Scope
    } else if !directory && [root_id::FILE, root_id::LEASE_FILE].contains(&name) {
        TopLevel::Id
    } else if !directory && earlier_format(name) {
        TopLevel::Earlier
    } else {
        TopLevel::Foreign
    }
}
/// Whether retained input is past the seven-day bound (RE-D162): the pin's pending TTL,
/// inclusive like its `fresh`.
pub(super) fn expired(at_ms: i64, now_ms: i64) -> bool {
    now_ms.saturating_sub(at_ms) > super::replay_guard::REPLAY_GUARD_TTL_MS
}
/// One owner scope's other records and the bytes they occupy, from its own directory only.
struct Usage {
    records: usize,
    bytes: u64,
}
/// The admission root classified from directory entries; nothing is opened.
pub(super) struct Inventory {
    /// Owner scopes whose directory holds at least one record file.
    pub scopes: BTreeSet<String>,
    /// Top-level entries nobody owns: kept, reported, never read.
    pub foreign: usize,
}
/// How an admission is opened.
#[derive(Clone, Copy)]
pub(super) struct Begin<'a> {
    pub metadata: Option<&'a [MessageMetadata]>,
    /// The replay WAL hands this turn row IDs of an earlier, unfinished attempt.
    pub inherits_rows: bool,
    /// A recovery step: a busy scope lease defers the record instead of waiting.
    pub recovery: bool,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Proof {
    agent: String,
    owner: String,
    caller: String,
    workspace: String,
    /// The ID of the admission root ([`crate::store::root_id`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    root_id: Option<String>,
    /// What a record from before the root had an ID says instead; only read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    workspace_path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    workspace_identity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    root_path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    root_identity: Option<String>,
}
/// The directories an admission holds on to while its process lives. They are not part of
/// what a restart, or a copy of the store, has to find again.
#[derive(Clone, PartialEq, Eq)]
struct Place {
    workspace: Option<(PathBuf, (u64, u64))>,
    root: (u64, u64),
}
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Phase {
    Primary,
    PostStore,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Record {
    version: u32,
    proof: Proof,
    config: String,
    space: String,
    key: String,
    pub turn: TurnRecord,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_metadata: Option<Vec<MessageMetadata>>,
    pub options: CaptureOptions,
    pub at_ms: i64,
    pub phase: Phase,
    pub post_at_ms: Option<i64>,
    /// Exact successfully built native rows, before their first upsert. Never authorize by ID alone.
    pub rows: BTreeMap<String, String>,
    /// The chat columns written with those rows, by row; without an entry they hold the defaults.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub stamps: BTreeMap<String, OriginStamp>,
    pub row_order: Vec<String>,
    pub result: Option<crate::contract::CaptureResult>,
    pub classifier_started: bool,
    pub classifier_done: bool,
    pub neo_started: bool,
    pub neo_done: bool,
    pub reminders: BTreeMap<usize, ReminderEffect>,
    /// Post-store steps closed by a terminal refusal (RE-D155): fixed reasons only, no content.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub post_skipped: Vec<String>,
    /// Recovery attempts so far, counted before each attempt (RE-D156); bounded.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub recovery_attempts: u32,
    /// The attempts were counted since waiting for something else is none. An earlier version also
    /// counted those, so without this mark they are read as zero.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    own_attempts: bool,
    /// `rows` holds the last row of a turn none of whose texts failed. Saved with that row's
    /// digest, before the row is written; from the result on, the result tells.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole: bool,
    /// Neo's journal has what of this turn goes there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub neo_journaled: bool,
    /// Why nobody goes on with this record: a fixed reason, no content. Only below [`ASIDE`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set_aside: Option<String>,
    /// Messages of this turn were forgotten after it was set aside. `turn` has only the others, and
    /// `key` is still that of the whole turn. Only below [`ASIDE`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    shortened: bool,
}
impl Record {
    /// The owner scope this record belongs to.
    pub fn scope(&self) -> Result<String, StoreError> {
        scope_of(&self.proof.agent, &self.proof.owner)
    }
    /// The chat columns that were written with this row.
    pub fn stamp_of(&self, row: &str) -> OriginStamp {
        self.stamps.get(row).cloned().unwrap_or_default()
    }
}
#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde skip predicate signature"
)]
fn is_zero(value: &u32) -> bool {
    *value == 0
}
/// One structurally read admission file; semantic checks are per record (RE-D156).
pub(super) enum Entry {
    /// A well-formed record, not yet checked against the current host, policy or config.
    Record(Box<Record>),
    /// A file with a record name that is not a well-formed record of its scope: never
    /// recovered, never blocking others. Its scope stays deferred and reported until the
    /// file is past the age bound and removed (RE-D162).
    Unreadable {
        name: String,
        /// The file's modification time, when it can be read.
        modified_ms: Option<i64>,
    },
}
/// What the current host, policy and configuration allow for one retained record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Assessment {
    /// Recoverable under the current state.
    Ready,
    /// The workspace owner switched capture off: close and discard the retained input.
    Revoked,
    /// Temporary maintenance: keep pending without affecting anyone else.
    Maintenance,
    /// Recorded under another effective configuration or vector space.
    ConfigChanged,
    /// The record is one of another admission root.
    WorkspaceChanged,
    /// The caller now resolves to another agent, owner or principal.
    CallerChanged,
    /// Begun under a workspace key that the agent does not have now, and nothing says yet which
    /// one it keeps: the record waits.
    KeyUndecided,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    record: Option<Record>,
}

pub(super) struct Admissions {
    base: PathBuf,
    root_id: RootId,
    host: Arc<dyn HostServices>,
    policy: Arc<dyn CapturePolicy>,
    config: String,
    space: String,
    /// Where the records of this process were begun, by scope and name: within the process a
    /// directory that was replaced is another one.
    places: Mutex<BTreeMap<(String, String), Place>>,
}
pub(super) struct Admission<'a> {
    owner: &'a Admissions,
    /// The admission root; the recorded proof names it.
    root: TrustedDirectory,
    place: Place,
    /// The owner scope's own directory under the root.
    directory: TrustedDirectory,
    locks: TrustedDirectory,
    lease: kernel_lock::KernelLease,
    name: String,
    pub record: Record,
    /// A step of this attempt failed for something else than the record
    /// ([`super::failure::held_up`]).
    pub held_up: bool,
    /// Neo has the turn of this attempt, or a plan for it that will be written.
    pub in_neo: bool,
    closed: std::cell::Cell<bool>,
}
fn digest(value: &impl Serialize) -> Result<String, StoreError> {
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(value).map_err(|_| StoreError::InvalidInput)?)
    ))
}
/// Whether a record can be set aside with this reason.
fn aside_reason(reason: &str) -> bool {
    ASIDE_REASONS.contains(&reason) || super::failure::is_step_reason(reason)
}
/// The effective-configuration keys (JSON pointers) whose value changes what a resumed turn
/// stores or which of its steps run (RE-D162). Everything else is operational and never
/// closes a retained record: all of `runtime`, time budgets, queue and batch sizes,
/// credentials, endpoints and model names. The vector space is the record's own field.
/// `docs/engine-stores.md` (RE-D162) gives one reason per key.
pub(super) const CAPTURE_SEMANTICS: [&str; 20] = [
    "/duplicateThreshold",
    "/captureChunking",
    "/captureChunkingMode",
    "/captureMaxChars",
    "/summaryMaxWords",
    "/merging/enabled",
    "/emotion/tier",
    "/emotion/t2/enabled",
    "/emotion/t3/enabled",
    "/emotion/t3/onlyWhenProviderAvailable",
    "/emotion/t3/escalationConfidence",
    "/emotion/t3/captureMode",
    "/emotion/t3/refineImportanceMin",
    "/emotion/moodInfluence",
    "/emotion/intensityHalfLifeFactor",
    "/emotion/temperaments",
    "/memoryDynamics/flashbulbEncoding",
    "/recall/halfLifeDaysMap",
    "/reminders/autoExtract",
    // The capture pipeline writes through the writer route's pool, and that route is this
    // key (`recall::namespace_routes`, `NamespaceStores::writer_pool`).
    "/namespaces/activeWriteNamespace",
];
/// Digest of the capture-semantic projection of an effective configuration.
pub(super) fn semantic_digest(config: &serde_json::Value) -> Result<String, StoreError> {
    let projection = CAPTURE_SEMANTICS
        .iter()
        .map(|pointer| (*pointer, config.pointer(pointer)))
        .collect::<Vec<_>>();
    digest(&projection)
}
impl Admissions {
    pub fn new(
        base: &Path,
        host: Arc<dyn HostServices>,
        policy: Arc<dyn CapturePolicy>,
        config: &serde_json::Value,
        space: String,
    ) -> Result<Self, StoreError> {
        Ok(Self {
            base: base.to_owned(),
            root_id: RootId::default(),
            host,
            policy,
            // Only capture semantics decide `config-changed` (RE-D162); a record written
            // under the earlier whole-configuration digest is closed once.
            config: semantic_digest(config)?,
            space,
            places: Mutex::default(),
        })
    }
    /// The caller's identity, without the workspace policy.
    fn identity_context(
        &self,
        turn: &TurnRecord,
        cancel: &Cancel,
    ) -> Result<RequestContext, EngineError> {
        self.identity_workspace(turn, cancel)
            .map(|(context, _)| context)
    }
    fn identity_workspace(
        &self,
        turn: &TurnRecord,
        cancel: &Cancel,
    ) -> Result<(RequestContext, Option<PathBuf>), EngineError> {
        cancel.check()?;
        if turn.incognito || turn.agent_id != turn.principal.agent_id {
            return Err(StoreError::InvalidInput.into());
        }
        let (ctx, path) =
            RequestContext::build_with_host_path(&turn.principal, &turn.agent, self.host.as_ref())?;
        if ctx.origin_wire() != "user" {
            return Err(StoreError::InvalidInput.into());
        }
        Ok((ctx, path))
    }
    /// The workspace policy as a typed refusal: revocation and maintenance stay distinct.
    fn policy_allows(&self, ctx: &RequestContext) -> Result<(), EngineError> {
        match self.policy.decision(ctx)? {
            PolicyDecision::Allowed => Ok(()),
            PolicyDecision::Revoked => Err(EngineError::NotAvailable {
                reason: "workspace-policy-disabled".into(),
            }),
            PolicyDecision::Maintenance => Err(EngineError::NotAvailable {
                reason: "workspace-maintenance".into(),
            }),
        }
    }
    fn context(&self, turn: &TurnRecord, cancel: &Cancel) -> Result<RequestContext, EngineError> {
        let ctx = self.identity_context(turn, cancel)?;
        self.policy_allows(&ctx)?;
        Ok(ctx)
    }
    fn proof(
        &self,
        turn: &TurnRecord,
        dir: &TrustedDirectory,
        cancel: &Cancel,
    ) -> Result<(Proof, Place, RequestContext), EngineError> {
        let (ctx, path) = self.identity_workspace(turn, cancel)?;
        let workspace = path
            .as_ref()
            .map(|p| TrustedDirectory::open(p))
            .transpose()?;
        if path != self.host.workspace_dir(&turn.principal.agent_id)? {
            return Err(StoreError::InvalidInput.into());
        }
        dir.assert_unchanged()?;
        let proof = Proof {
            agent: ctx.agent_id.to_string(),
            owner: ctx.owner_user_id.clone(),
            caller: digest(&(&turn.principal, &turn.agent))?,
            workspace: ctx.workspace_key.clone(),
            root_id: Some(self.root_id.settle(dir, &RecordFiles)?),
            workspace_path: None,
            workspace_identity: None,
            root_path: None,
            root_identity: None,
        };
        let place = Place {
            workspace: workspace
                .as_ref()
                .map(|dir| (dir.path().to_owned(), dir.identity_parts())),
            root: dir.identity_parts(),
        };
        Ok((proof, place, ctx))
    }
    /// Where a record lives: its owner scope's directory and its file name in it. Caller,
    /// workspace and the ID of the root are checked in the record, not included in the name:
    /// another chat of the owner, or a record of another root, is found and refused rather
    /// than silently starting fresh.
    fn place(record: &Record) -> Result<(String, String), StoreError> {
        Ok((
            scope_of(&record.proof.agent, &record.proof.owner)?,
            record_file(&record.proof.agent, &record.key)?,
        ))
    }
    /// Note where a record is begun. One that is retained has to be begun where this process
    /// began it.
    fn begun(&self, scope: &str, name: &str, place: &Place, fresh: bool) -> Result<(), StoreError> {
        let mut places = self.places.lock().unwrap_or_else(PoisonError::into_inner);
        let key = (scope.to_owned(), name.to_owned());
        if !fresh && places.get(&key).is_some_and(|before| before != place) {
            return Err(StoreError::Corrupt);
        }
        places.insert(key, place.clone());
        Ok(())
    }
    /// The record is gone.
    fn ended(&self, record: &Record) {
        if let Ok(key) = Self::place(record) {
            let mut places = self.places.lock().unwrap_or_else(PoisonError::into_inner);
            places.remove(&key);
        }
    }
    /// The admission root, if it exists.
    fn root(&self) -> Result<Option<TrustedDirectory>, EngineError> {
        let base = match TrustedDirectory::open(&self.base) {
            Err(StoreError::Io {
                kind: std::io::ErrorKind::NotFound,
            }) => return Ok(None),
            result => result?,
        };
        Ok(optional(base.open_child(ROOT))?)
    }
    /// One owner scope's existing directory, with the root it lives in.
    fn scope_dir(
        &self,
        scope: &str,
    ) -> Result<Option<(TrustedDirectory, TrustedDirectory)>, EngineError> {
        let Some(root) = self.root()? else {
            return Ok(None);
        };
        Ok(optional(root.open_child(scope))?.map(|dir| (root, dir)))
    }
    /// The caller's own scope from its own directory's metadata. No other directory is
    /// read and no file is opened, so the cost of a turn depends on nobody else (RE-D162).
    fn usage(&self, dir: &TrustedDirectory, own: &str) -> Result<Usage, EngineError> {
        let mut usage = Usage {
            records: 0,
            bytes: 0,
        };
        for entry in std::fs::read_dir(dir.path()).map_err(StoreError::from)? {
            let entry = entry.map_err(StoreError::from)?;
            #[cfg(test)]
            io::note_listed();
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if !record_name(&name) || name == own {
                continue;
            }
            let meta = entry.metadata().map_err(StoreError::from)?;
            usage.bytes = usage.bytes.saturating_add(meta.len());
            usage.records += 1;
        }
        dir.assert_unchanged()?;
        Ok(usage)
    }
    /// Whether another owner scope retains a record for the same agent and turn key. Asked
    /// only for a fresh admission that inherits rollback IDs from the replay WAL (after a
    /// kill or an abort): the Node key excludes the owner, and a new caller must not use it
    /// to remove another caller's unsettled rows.
    fn claimed_elsewhere(
        &self,
        root: &TrustedDirectory,
        scope: &str,
        name: &str,
    ) -> Result<bool, EngineError> {
        for entry in std::fs::read_dir(root.path()).map_err(StoreError::from)? {
            let Ok(other) = entry.map_err(StoreError::from)?.file_name().into_string() else {
                continue;
            };
            if other == scope || !hex(&other, 16) {
                continue;
            }
            let Ok(dir) = root.open_child(&other) else {
                continue;
            };
            if !matches!(
                dir.open_file(name),
                Err(StoreError::Io {
                    kind: std::io::ErrorKind::NotFound
                })
            ) {
                return Ok(true);
            }
        }
        root.assert_unchanged()?;
        Ok(false)
    }
    pub fn begin(
        &self,
        turn: &TurnRecord,
        ctx: &RequestContext,
        options: &CaptureOptions,
        cancel: &Cancel,
        mode: Begin<'_>,
    ) -> Result<Admission<'_>, EngineError> {
        if self.context(turn, cancel)? != *ctx {
            return Err(StoreError::InvalidInput.into());
        }
        secure_dir(&self.base)?;
        let base = TrustedDirectory::open(&self.base)?;
        let root = base.create_child(ROOT)?;
        let (proof, place, pinned) = self.proof(turn, &root, cancel)?;
        if &pinned != ctx {
            return Err(StoreError::InvalidInput.into());
        }
        let expected = Record {
            version: 1,
            proof,
            config: self.config.clone(),
            space: self.space.clone(),
            key: turn_key_of(turn)?,
            turn: turn.clone(),
            message_metadata: mode.metadata.map(<[_]>::to_vec),
            options: options.clone(),
            at_ms: self.host.now_ms(),
            phase: Phase::Primary,
            post_at_ms: None,
            rows: BTreeMap::new(),
            stamps: BTreeMap::new(),
            row_order: Vec::new(),
            result: None,
            classifier_started: false,
            classifier_done: false,
            neo_started: false,
            neo_done: false,
            reminders: BTreeMap::new(),
            post_skipped: Vec::new(),
            recovery_attempts: 0,
            own_attempts: false,
            whole: false,
            neo_journaled: false,
            set_aside: None,
            shortened: false,
        };
        let (scope, name) = Self::place(&expected)?;
        let locks = root.create_child(LEASES)?;
        // One lease per owner scope: lease files stay bounded by the number of owners. A
        // recovery step never waits for it; the record is deferred instead (RE-D162).
        let lease = if mode.recovery {
            kernel_lock::try_acquire(&locks, &scope)?.ok_or(StoreError::Busy)?
        } else {
            kernel_lock::acquire(&locks, &scope, cancel, &mut || {})?
        };
        let directory = root.create_child(&scope)?;
        let previous = read(&directory, &name, cancel)?;
        let fresh = previous.is_none();
        self.begun(&scope, &name, &place, fresh)?;
        let record = previous.unwrap_or(expected.clone());
        if record.proof != expected.proof
            || record.config != expected.config
            || record.space != expected.space
            || record.key != expected.key
            || digest(&record.turn)? != digest(turn)?
            || digest(&record.options)? != digest(options)?
            || record.message_metadata != expected.message_metadata
        {
            return Err(StoreError::Corrupt.into());
        }
        validate(&record)?;
        let guard = Admission {
            owner: self,
            root,
            place,
            directory,
            locks,
            lease,
            name,
            record,
            held_up: false,
            in_neo: false,
            closed: std::cell::Cell::new(false),
        };
        guard.check(cancel)?;
        if fresh {
            if mode.inherits_rows && self.claimed_elsewhere(&guard.root, &scope, &guard.name)? {
                return Err(StoreError::Corrupt.into());
            }
            // Only this owner's own directory counts; a full scope refuses only its owner.
            guard.save(cancel)?;
        }
        Ok(guard)
    }
    /// Classify the admission root from directory entries alone (RE-D162): which owner
    /// scopes hold a record file, and what nobody owns. No file is opened for reading and
    /// no lease is taken. Files of the two earlier branch formats are removed without
    /// migration, with one directory sync at the end.
    pub fn inventory(&self, cancel: &Cancel) -> Result<Inventory, EngineError> {
        cancel.check()?;
        let mut inventory = Inventory {
            scopes: BTreeSet::new(),
            foreign: 0,
        };
        let Some(root) = self.root()? else {
            return Ok(inventory);
        };
        let mut removed = false;
        for entry in std::fs::read_dir(root.path()).map_err(StoreError::from)? {
            cancel.check()?;
            let entry = entry.map_err(StoreError::from)?;
            let Ok(name) = entry.file_name().into_string() else {
                inventory.foreign += 1;
                continue;
            };
            let directory = entry.file_type().is_ok_and(|kind| kind.is_dir());
            match classify(&name, directory) {
                TopLevel::Leases | TopLevel::Id => {}
                TopLevel::Scope => match retains(&root, &name) {
                    Ok(true) => {
                        inventory.scopes.insert(name);
                    }
                    Ok(false) => {}
                    Err(_) => inventory.foreign += 1,
                },
                // No current writer uses these names, so no lease can race the removal.
                TopLevel::Earlier if root.remove_file_unsynced(&name).is_ok() => removed = true,
                TopLevel::Earlier | TopLevel::Foreign => inventory.foreign += 1,
            }
        }
        if removed {
            root.sync_entries()?;
        }
        root.assert_unchanged()?;
        Ok(inventory)
    }
    /// Remove what interrupted atomic writes left in the owner scopes (RE-D163), also beside what
    /// is set aside there: a whole record under a temporary name, older than an hour by the host's clock. Directory
    /// entries and file times only; no lease, no host callback. Returns the number removed.
    pub fn remove_stale_temporaries(&self, cancel: &Cancel) -> Result<usize, EngineError> {
        cancel.check()?;
        let Some(root) = self.root()? else {
            return Ok(0);
        };
        let now = self.host.now_ms();
        let mut removed = 0;
        for entry in std::fs::read_dir(root.path()).map_err(StoreError::from)? {
            cancel.check()?;
            let Ok(entry) = entry else { continue };
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let directory = entry.file_type().is_ok_and(|kind| kind.is_dir());
            if !matches!(classify(&name, directory), TopLevel::Scope) {
                continue;
            }
            if let Ok(dir) = root.open_child(&name) {
                // One scope's failure is its own; the others are still looked at.
                removed += dir.remove_stale_temporaries(now).unwrap_or(0);
                if let Ok(aside) = dir.open_child(ASIDE) {
                    removed += aside.remove_stale_temporaries(now).unwrap_or(0);
                }
            }
        }
        Ok(removed)
    }
    /// Read one owner scope's record files with that scope's own budget and count. The
    /// flag reports files beyond the per-scope bound, left for a later attempt.
    pub fn entries(&self, scope: &str, cancel: &Cancel) -> Result<(Vec<Entry>, bool), EngineError> {
        let Some((root, dir)) = self.scope_dir(scope)? else {
            return Ok((Vec::new(), false));
        };
        // Records from before the root had an ID get it before anyone reads them, once. A
        // refusal is reported and leaves the records waiting.
        let _ = self.root_id.peek(&root, &RecordFiles);
        let mut names = Vec::new();
        for entry in std::fs::read_dir(dir.path()).map_err(StoreError::from)? {
            cancel.check()?;
            if let Ok(name) = entry.map_err(StoreError::from)?.file_name().into_string() {
                if record_name(&name) {
                    names.push(name);
                }
            }
        }
        names.sort();
        let more = names.len() > MAX_PENDING;
        names.truncate(MAX_PENDING);
        let mut budget = MAX_BYTES;
        let mut entries = Vec::new();
        for name in names {
            cancel.check()?;
            match structural(&dir, scope, &name, cancel, &mut budget) {
                Ok(record) => entries.push(Entry::Record(Box::new(record))),
                Err(EngineError::Cancelled(cancelled)) => {
                    return Err(EngineError::Cancelled(cancelled))
                }
                Err(_) => entries.push(Entry::Unreadable {
                    modified_ms: modified(&dir, &name),
                    name,
                }),
            }
        }
        Ok((entries, more))
    }
    /// The record that `scope` retains for this very turn (agent and turn key), whoever
    /// delivers it now.
    pub fn retained_turn(
        &self,
        scope: &str,
        turn: &TurnRecord,
        cancel: &Cancel,
    ) -> Result<Option<Record>, EngineError> {
        let Some((_root, dir)) = self.scope_dir(scope)? else {
            return Ok(None);
        };
        let name = record_file(turn.agent_id.as_str(), &turn_key_of(turn)?)?;
        match structural(&dir, scope, &name, cancel, &mut MAX_BYTES.clone()) {
            Ok(record) => Ok(Some(record)),
            Err(EngineError::Store(StoreError::Io {
                kind: std::io::ErrorKind::NotFound,
            })) => Ok(None),
            Err(error) => Err(error),
        }
    }
    /// Whether `scope` retains no record at all any more.
    pub fn is_empty(&self, scope: &str) -> Result<bool, EngineError> {
        Ok(match self.root()? {
            Some(root) => !retains(&root, scope)?,
            None => true,
        })
    }
    /// Remove a file of this scope that is not a well-formed record, once it is past the
    /// age bound. Under the scope lease: a file that is a record by now is left alone.
    pub fn remove_unreadable(
        &self,
        scope: &str,
        name: &str,
        cancel: &Cancel,
    ) -> Result<(), EngineError> {
        if !record_name(name) {
            return Err(StoreError::InvalidInput.into());
        }
        let Some((root, dir)) = self.scope_dir(scope)? else {
            return Ok(());
        };
        let locks = root.create_child(LEASES)?;
        let _lease = kernel_lock::acquire(&locks, scope, cancel, &mut || {})?;
        let mut budget = MAX_BYTES;
        if structural(&dir, scope, name, cancel, &mut budget).is_ok() {
            return Ok(());
        }
        cancel.check()?;
        match dir.remove_entry(name) {
            Ok(())
            | Err(StoreError::Io {
                kind: std::io::ErrorKind::NotFound,
            }) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
    /// Check one retained record against the current policy, configuration, caller identity and
    /// workspace. Errors are the host's or store's; refusals are assessments. A revocation comes
    /// first: whatever else has changed or is missing, its text goes.
    pub fn assess(&self, record: &Record, cancel: &Cancel) -> Result<Assessment, EngineError> {
        if is_revoked(&self.base, record)? {
            return Ok(Assessment::Revoked);
        }
        // Its channel was registered when it was admitted. Not yet again is no other caller.
        if !record.proof.owner.is_empty()
            && RequestContext::waits_for_channel(&record.turn.principal)
        {
            return Err(HostError::Unavailable.into());
        }
        if undecided(
            self.host.as_ref(),
            &record.turn.agent_id,
            &record.proof.workspace,
        )? {
            return Ok(Assessment::KeyUndecided);
        }
        let ctx = self.identity_context(&record.turn, cancel)?;
        match self.policy.decision(&ctx)? {
            PolicyDecision::Allowed => {}
            PolicyDecision::Revoked => return Ok(Assessment::Revoked),
            PolicyDecision::Maintenance => return Ok(Assessment::Maintenance),
        }
        if record.config != self.config || record.space != self.space {
            return Ok(Assessment::ConfigChanged);
        }
        let base = TrustedDirectory::open(&self.base)?;
        let root = base.open_child(ROOT)?;
        let (current, _, _) = self.proof(&record.turn, &root, cancel)?;
        let recorded = &record.proof;
        Ok(
            if current.agent != recorded.agent
                || current.owner != recorded.owner
                || current.caller != recorded.caller
                || current.workspace != recorded.workspace
            {
                Assessment::CallerChanged
            } else if current != *recorded {
                Assessment::WorkspaceChanged
            } else {
                Assessment::Ready
            },
        )
    }
    /// Lease a retained record's scope and apply `change` to the record's current version.
    fn with_record<T>(
        &self,
        record: &Record,
        cancel: &Cancel,
        change: impl FnOnce(&TrustedDirectory, &str, Option<Record>) -> Result<T, EngineError>,
    ) -> Result<T, EngineError> {
        let (scope, name) = Self::place(record)?;
        let (root, dir) = self.scope_dir(&scope)?.ok_or(StoreError::Io {
            kind: std::io::ErrorKind::NotFound,
        })?;
        let locks = root.create_child(LEASES)?;
        let _lease = kernel_lock::acquire(&locks, &scope, cancel, &mut || {})?;
        let current = read(&dir, &name, cancel)?;
        if let Some(current) = &current {
            if digest(&current.turn)? != digest(&record.turn)? {
                return Err(StoreError::Corrupt.into());
            }
        }
        change(&dir, &name, current)
    }
    /// Close a retained record terminally: its stored turn content is discarded, rows
    /// already written stay. No host, policy or store authority is needed for this.
    pub fn abandon_record(&self, record: &Record, cancel: &Cancel) -> Result<(), EngineError> {
        self.with_record(record, cancel, |dir, name, current| match current {
            Some(_) => Ok(dir.remove_file(name)?),
            None => Ok(()),
        })?;
        self.ended(record);
        Ok(())
    }
    /// Close a retained record without discarding it: it goes to the records that are set aside,
    /// with the reason.
    pub fn set_aside_record(
        &self,
        record: &Record,
        reason: &str,
        cancel: &Cancel,
    ) -> Result<(), EngineError> {
        self.with_record(record, cancel, |dir, name, current| match current {
            Some(current) => put_aside(dir, name, current, reason),
            None => Ok(()),
        })?;
        self.ended(record);
        Ok(())
    }
    /// See [`sweep_set_aside`].
    pub fn sweep_set_aside(&self, cancel: &Cancel) -> Result<Swept, EngineError> {
        sweep_set_aside(&self.base, self.host.now_ms(), cancel)
    }
    /// The scopes that have something of this very turn set aside, whoever delivers it now.
    pub fn aside_of(&self, turn: &TurnRecord) -> Result<Vec<String>, EngineError> {
        let name = record_file(turn.agent_id.as_str(), &turn_key_of(turn)?)?;
        let mut scopes = Vec::new();
        each_scope(&self.base, &mut |_, dir, scope| {
            if dir.path().join(ASIDE).join(&name).exists() {
                scopes.push(scope.to_owned());
            }
            Ok(())
        })?;
        Ok(scopes)
    }
    /// Put what `scope` has set aside of this turn back among the records that wait: the turn was
    /// delivered again, and its cards are stored. It goes on under the settings of today and
    /// without the attempts it has had. False when nothing of it can go on.
    pub fn take_up_aside(
        &self,
        scope: &str,
        turn: &TurnRecord,
        cancel: &Cancel,
    ) -> Result<bool, EngineError> {
        let name = record_file(turn.agent_id.as_str(), &turn_key_of(turn)?)?;
        let Some((root, dir)) = self.scope_dir(scope)? else {
            return Ok(false);
        };
        let Some(aside) = optional(dir.open_child(ASIDE))? else {
            return Ok(false);
        };
        let Some(record) = read(&aside, &name, cancel)? else {
            return Ok(false);
        };
        // The host is asked before anything is held.
        let (proof, _, ctx) = self.proof(&record.turn, &root, cancel)?;
        if scope_of(&proof.agent, &proof.owner)? != scope {
            return Ok(false);
        }
        self.policy_allows(&ctx)?;
        let locks = root.create_child(LEASES)?;
        let _lease = kernel_lock::acquire(&locks, scope, cancel, &mut || {})?;
        let Some(mut record) = read(&aside, &name, cancel)? else {
            return Ok(false);
        };
        if read(&dir, &name, cancel)?.is_some() {
            return Ok(true);
        }
        if record.shortened {
            // What was forgotten is left out again on the way.
            record.turn.messages.clone_from(&turn.messages);
            record.message_metadata = None;
            record.shortened = false;
        }
        if record.phase == Phase::Primary {
            // Cut off after its last row, and acknowledged when it was set aside.
            if !record.whole {
                return Ok(false);
            }
            record.phase = Phase::PostStore;
            record.post_at_ms = Some(self.host.now_ms());
            record.row_order = record.rows.keys().cloned().collect();
            record.result = Some(super::result::counts(record.rows.len() as u64, 0, None));
            record.whole = false;
        }
        record.proof = proof;
        record.config.clone_from(&self.config);
        record.space.clone_from(&self.space);
        record.set_aside = None;
        record.recovery_attempts = 0;
        record.own_attempts = false;
        validate(&record)?;
        let record = Some(record);
        write(&dir, &name, &Envelope { record })?;
        aside.remove_file(&name)?;
        Ok(true)
    }
    /// Take back an attempt counted for an attempt that maintenance prevented.
    pub fn revert_attempt(&self, record: &Record, cancel: &Cancel) -> Result<(), EngineError> {
        self.with_record(record, cancel, |dir, name, current| {
            let Some(mut current) = current else {
                return Ok(());
            };
            if current.recovery_attempts == 0 {
                return Ok(());
            }
            current.recovery_attempts -= 1;
            current.own_attempts = current.recovery_attempts > 0;
            write(
                dir,
                name,
                &Envelope {
                    record: Some(current),
                },
            )
        })
    }
    /// Count one recovery attempt durably before it starts. Returns the attempts made
    /// before this one, or None when the record is no longer pending.
    pub fn note_attempt(
        &self,
        record: &Record,
        cancel: &Cancel,
    ) -> Result<Option<u32>, EngineError> {
        self.with_record(record, cancel, |dir, name, current| {
            let Some(mut current) = current else {
                return Ok(None);
            };
            let before = current.recovery_attempts;
            if before < super::failure::MAX_RECOVERY_ATTEMPTS {
                current.recovery_attempts = before + 1;
                current.own_attempts = true;
                validate(&current)?;
                write(
                    dir,
                    name,
                    &Envelope {
                        record: Some(current),
                    },
                )?;
            }
            Ok(Some(before))
        })
    }
    pub fn pending(&self, record: &Record, cancel: &Cancel) -> Result<bool, EngineError> {
        Ok(self.current(record, cancel)?.is_some())
    }
    /// A retained record as it is on disk now.
    pub fn current(&self, record: &Record, cancel: &Cancel) -> Result<Option<Record>, EngineError> {
        let (scope, name) = Self::place(record)?;
        let Some((_root, dir)) = self.scope_dir(&scope)? else {
            return Ok(None);
        };
        read(&dir, &name, cancel)
    }
}
/// A well-formed record of this scope under this name; anything else is an error.
fn structural(
    dir: &TrustedDirectory,
    scope: &str,
    name: &str,
    cancel: &Cancel,
    budget: &mut usize,
) -> Result<Record, EngineError> {
    // A closed envelope is never written into a scope directory: not a record.
    let record = read_with_budget(dir, name, cancel, budget)?.ok_or(StoreError::Corrupt)?;
    validate(&record)?;
    let (owner, file) = Admissions::place(&record)?;
    if record.version != 1
        || owner != scope
        || file != name
        || record.key != turn_key_of(&record.turn)?
    {
        return Err(StoreError::Corrupt.into());
    }
    Ok(record)
}
/// Write `record` below [`ASIDE`] and remove it from its scope. The oldest ones make room when there
/// are more than a scope may hold; that is reported.
fn put_aside(
    dir: &TrustedDirectory,
    name: &str,
    mut record: Record,
    reason: &str,
) -> Result<(), EngineError> {
    // A reason without a name of its own must not keep the record from its place.
    let named = if aside_reason(reason) {
        reason
    } else {
        "store-refused"
    };
    record.set_aside = Some(named.to_owned());
    validate(&record)?;
    let bytes = serde_json::to_vec(&Envelope {
        record: Some(record),
    })
    .map_err(|_| StoreError::InvalidInput)?;
    let aside = dir.create_child(ASIDE)?;
    let mut held = Vec::new();
    for entry in std::fs::read_dir(aside.path()).map_err(StoreError::from)? {
        let entry = entry.map_err(StoreError::from)?;
        let Ok(other) = entry.file_name().into_string() else {
            continue;
        };
        if record_name(&other) && other != name {
            let size = entry.metadata().map_err(StoreError::from)?.len();
            held.push((modified(&aside, &other), other, size));
        }
    }
    held.sort();
    let mut size = held.iter().fold(bytes.len() as u64, |sum, (_, _, size)| {
        sum.saturating_add(*size)
    });
    let mut left = held.len();
    for (_, other, bytes) in &held {
        if left < MAX_PENDING && size <= MAX_BYTES as u64 {
            break;
        }
        aside.remove_file(other)?;
        crate::rpc::diagnostics::degraded("capture", "set-aside-full");
        left -= 1;
        size = size.saturating_sub(*bytes);
    }
    io::write_bytes(&aside, name, &bytes)?;
    crate::rpc::diagnostics::degraded("capture", "record-set-aside");
    Ok(dir.remove_file(name)?)
}
/// One record that was not finished, for `1staid check`: no content.
pub(crate) struct Unfinished {
    pub agent: String,
    /// When the turn was admitted.
    pub at_ms: i64,
    /// Why it was set aside; without a reason it still waits.
    pub reason: Option<String>,
}
/// The captures below the store base that are not finished, waiting and set aside. Looks only.
pub(crate) fn unfinished(base: &Path) -> Result<Vec<Unfinished>, EngineError> {
    let mut found = Vec::new();
    each_scope(base, &mut |_, scope, _| {
        let aside = optional(scope.open_child(ASIDE))?;
        for dir in std::iter::once(scope).chain(aside.as_ref()) {
            for name in record_names(dir)? {
                // One that is finished or replaced meanwhile is none.
                if let Ok(Some(record)) = read(dir, &name, &Cancel::never()) {
                    found.push(Unfinished {
                        agent: record.proof.agent,
                        at_ms: record.at_ms,
                        reason: record.set_aside,
                    });
                }
            }
        }
        Ok(())
    })?;
    Ok(found)
}
/// What a look at the records that are set aside came to.
#[derive(Default)]
pub(crate) struct Swept {
    /// Gone because of their age.
    pub expired: usize,
    /// Gone, or shortened, because a message was forgotten or the storing was switched off.
    pub withdrawn: usize,
    /// Left as they are: nobody could read the deletions or the settings they go by, or somebody
    /// works on them. What is too old goes all the same.
    pub unjudged: usize,
}
/// How long a look waits for a scope that somebody works on.
const SWEEP_PATIENCE: Duration = Duration::from_secs(5);
/// Remove what was set aside and is past the age bound, what holds the text of a workspace whose
/// storing was switched off, and every message that was forgotten since; the other messages of
/// its turn stay. No host is asked. What fails for one record or scope fails for that one only.
pub(crate) fn sweep_set_aside(
    base: &Path,
    now_ms: i64,
    cancel: &Cancel,
) -> Result<Swept, EngineError> {
    let mut swept = Swept::default();
    each_scope(base, &mut |root, scope, name| match sweep_scope(
        base,
        (root, scope, name),
        now_ms,
        cancel,
        &mut swept,
    ) {
        Err(error) if !cancel.is_cancelled() => {
            log::debug!("capture: a scope with set aside records was not looked at: {error}");
            swept.unjudged += 1;
            Ok(())
        }
        looked => looked,
    })?;
    Ok(swept)
}
fn sweep_scope(
    base: &Path,
    (root, scope, name): (&TrustedDirectory, &TrustedDirectory, &str),
    now_ms: i64,
    cancel: &Cancel,
    swept: &mut Swept,
) -> Result<(), EngineError> {
    let Some(aside) = optional(scope.open_child(ASIDE))? else {
        return Ok(());
    };
    let names = record_names(&aside)?;
    if names.is_empty() {
        return Ok(());
    }
    let patience = cancel.limited_to(Instant::now() + SWEEP_PATIENCE);
    let locks = root.create_child(LEASES)?;
    let _lease = kernel_lock::acquire(&locks, name, &patience, &mut || {})?;
    for name in names {
        cancel.check()?;
        let record = match read(&aside, &name, cancel) {
            Err(error @ EngineError::Cancelled(_)) => return Err(error),
            read => read.ok().flatten(),
        };
        let at = match &record {
            Some(record) => Some(record.at_ms),
            None => modified(&aside, &name),
        };
        if at.is_some_and(|at| expired(at, now_ms)) {
            aside.remove_file(&name)?;
            swept.expired += 1;
            continue;
        }
        // Of what nobody can read only the age counts.
        let Some(record) = record else { continue };
        match left_of(base, record) {
            Ok(Left::Whole) => {}
            Ok(Left::Part(record)) => {
                let record = Some(*record);
                write(&aside, &name, &Envelope { record })?;
                swept.withdrawn += 1;
            }
            Ok(Left::Nothing) => {
                aside.remove_file(&name)?;
                swept.withdrawn += 1;
            }
            Err(_) => swept.unjudged += 1,
        }
    }
    Ok(())
}
/// What may stay of a record that is set aside.
enum Left {
    Whole,
    Part(Box<Record>),
    Nothing,
}
fn left_of(base: &Path, mut record: Record) -> Result<Left, EngineError> {
    if is_revoked(base, &record)? {
        return Ok(Left::Nothing);
    }
    let gone = forgotten(base, &record)?;
    if !gone.contains(&true) {
        return Ok(Left::Whole);
    }
    if !gone.contains(&false) {
        return Ok(Left::Nothing);
    }
    let mut stays = gone.iter().map(|gone| !gone);
    record
        .turn
        .messages
        .retain(|_| stays.next().unwrap_or_default());
    if let Some(metadata) = &mut record.message_metadata {
        let mut stays = gone.iter().map(|gone| !gone);
        metadata.retain(|_| stays.next().unwrap_or_default());
    }
    // A planned reminder has the words of its message, and does not say which one that is.
    record.reminders.clear();
    if record.phase == Phase::PostStore {
        record.classifier_started = true;
        record.classifier_done = true;
    }
    record.shortened = true;
    validate(&record)?;
    Ok(Left::Part(Box::new(record)))
}
/// Whether the store at `base` holds text of captures that are not finished: a record that waits
/// or is set aside, or what an interrupted write left of one. Names only. As long as it does,
/// somebody has to look at its age.
pub(crate) fn holds_text(base: &Path) -> bool {
    let mut holds = false;
    let looked = each_scope(base, &mut |_, scope, _| {
        let aside = scope.path().join(ASIDE);
        for dir in [scope.path(), aside.as_path()] {
            let mut entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
            holds |= entries.any(|entry| entry.file_name() != ASIDE);
        }
        Ok(())
    });
    looked.is_ok() && holds
}
/// Whether the storing is switched off for the workspace of this record. No host is asked.
fn is_revoked(base: &Path, record: &Record) -> Result<bool, EngineError> {
    let policies = PolicyStore::new(base).map_err(|_| StoreError::Unavailable)?;
    let off = |workspace: &str| {
        let identity = serde_json::json!({
            "agentId": record.proof.agent, "workspaceIdentity": workspace
        });
        match policies.get(&identity) {
            Ok(policy) => Ok(policy["enabled"] == false),
            // No workspace that a switch could be filed under.
            Err(PolicyError::Invalid | PolicyError::IdentityRequired) => Ok(false),
            Err(_) => Err(StoreError::Unavailable),
        }
    };
    let caller =
        serde_json::to_value(&record.turn.principal).map_err(|_| StoreError::InvalidInput)?;
    // The Node engine files the switch under the directory, also where the agent keeps another key.
    let directory = caller["workspace"].as_str().unwrap_or_default();
    Ok(off(&record.proof.workspace)? || off(directory)?)
}
/// Which messages of this record are on record as deleted.
fn forgotten(base: &Path, record: &Record) -> Result<Vec<bool>, EngineError> {
    use crate::neo::{merged::RecordKind, sources::Forgotten};
    let forgotten = Forgotten::read(base, &record.proof.agent)?;
    let messages =
        serde_json::to_value(&record.turn.messages).map_err(|_| StoreError::InvalidInput)?;
    let messages = messages.as_array().into_iter().flatten();
    messages
        .map(|message| {
            let row = serde_json::json!({
                "role": message["role"], "content": message["content"],
                "agentId": record.proof.agent, "ownerUserId": record.proof.owner,
                "captureContext": {"runId": record.turn.run_id},
            });
            let row =
                crate::text::json::parse_json(&row.to_string()).map_err(|_| StoreError::Corrupt)?;
            Ok(forgotten.hides(RecordKind::Turns, &row)
                || forgotten.refuses(&record.proof.agent, RecordKind::Turns, &row))
        })
        .collect()
}
/// Every owner scope's directory below the store base, with the root it lives in and its name. One
/// that nobody can open is reported by the inventory.
fn each_scope(
    base: &Path,
    action: &mut dyn FnMut(&TrustedDirectory, &TrustedDirectory, &str) -> Result<(), EngineError>,
) -> Result<(), EngineError> {
    let Some(base) = optional(TrustedDirectory::open(base))? else {
        return Ok(());
    };
    let Some(root) = optional(base.open_child(ROOT))? else {
        return Ok(());
    };
    for scope in std::fs::read_dir(root.path()).map_err(StoreError::from)? {
        let scope = scope.map_err(StoreError::from)?;
        let directory = scope.file_type().is_ok_and(|kind| kind.is_dir());
        let Ok(name) = scope.file_name().into_string() else {
            continue;
        };
        if classify(&name, directory) != TopLevel::Scope {
            continue;
        }
        if let Ok(dir) = root.open_child(&name) {
            action(&root, &dir, &name)?;
        }
    }
    Ok(())
}
fn record_names(dir: &TrustedDirectory) -> Result<Vec<String>, EngineError> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(dir.path()).map_err(StoreError::from)? {
        if let Ok(name) = entry.map_err(StoreError::from)?.file_name().into_string() {
            if record_name(&name) {
                names.push(name);
            }
        }
    }
    names.sort();
    Ok(names)
}
/// The records under the admission root.
struct RecordFiles;
impl RecordFiles {
    /// Every record of every scope, with its directory and its name. What is none stays as it
    /// is: its scope reports it.
    fn each(
        root: &TrustedDirectory,
        action: &mut dyn FnMut(&TrustedDirectory, &str, Record) -> Result<(), EngineError>,
    ) -> Result<(), EngineError> {
        for scope in std::fs::read_dir(root.path()).map_err(StoreError::from)? {
            let scope = scope.map_err(StoreError::from)?;
            let directory = scope.file_type().is_ok_and(|kind| kind.is_dir());
            let Ok(scope) = scope.file_name().into_string() else {
                continue;
            };
            if classify(&scope, directory) != TopLevel::Scope {
                continue;
            }
            let Ok(dir) = root.open_child(&scope) else {
                continue;
            };
            for entry in std::fs::read_dir(dir.path()).map_err(StoreError::from)? {
                let entry = entry.map_err(StoreError::from)?.file_name();
                let Some(name) = entry.to_str().filter(|name| record_name(name)) else {
                    continue;
                };
                let mut budget = MAX_BYTES;
                if let Ok(record) = structural(&dir, &scope, name, &Cancel::never(), &mut budget) {
                    action(&dir, name, record)?;
                }
            }
        }
        Ok(())
    }
}
impl root_id::Files for RecordFiles {
    fn holds(&self, root: &TrustedDirectory) -> Result<Holds, EngineError> {
        let mut holds = Holds::Nothing;
        Self::each(root, &mut |_, _, record| {
            holds = holds.max(match record.proof.root_id {
                Some(_) => Holds::Marked,
                None => Holds::Unmarked,
            });
            Ok(())
        })?;
        Ok(holds)
    }
    fn adopt(&self, root: &TrustedDirectory, id: &str) -> Result<(), EngineError> {
        Self::each(root, &mut |dir, name, mut record| {
            if record.proof.root_id.is_some() {
                return Ok(());
            }
            record.proof = Proof {
                root_id: Some(id.to_owned()),
                workspace_path: None,
                workspace_identity: None,
                root_path: None,
                root_identity: None,
                ..record.proof
            };
            let record = Some(record);
            write(dir, name, &Envelope { record })
        })
    }
}
fn optional(
    result: Result<TrustedDirectory, StoreError>,
) -> Result<Option<TrustedDirectory>, StoreError> {
    match result {
        Err(StoreError::Io {
            kind: std::io::ErrorKind::NotFound,
        }) => Ok(None),
        result => result.map(Some),
    }
}
/// Whether an owner scope's directory holds at least one record file (names only).
fn retains(root: &TrustedDirectory, scope: &str) -> Result<bool, StoreError> {
    let dir = root.open_child(scope)?;
    for entry in std::fs::read_dir(dir.path())? {
        if entry?.file_name().to_str().is_some_and(record_name) {
            return Ok(true);
        }
    }
    Ok(false)
}
/// Why the open captures below the store base are refused, if they are ([`root_id::fault`]).
pub(crate) fn admission_fault(base: &TrustedDirectory) -> Option<&'static str> {
    let root = optional(base.open_child(ROOT)).ok()??;
    root_id::fault(&root, &RecordFiles)
}
/// The agent and the workspace key of each unfinished capture that the store at `base` retains, and
/// how many files nobody can read. Looks only: unlike [`Admissions::inventory`] it removes nothing.
pub(crate) fn retained_work(base: &Path) -> Result<(Vec<(String, String)>, u64), EngineError> {
    let (mut retained, mut unreadable) = (Vec::new(), 0);
    let Some(base) = optional(TrustedDirectory::open(base))? else {
        return Ok((retained, 0));
    };
    let Some(root) = optional(base.open_child(ROOT))? else {
        return Ok((retained, 0));
    };
    for scope in std::fs::read_dir(root.path()).map_err(StoreError::from)? {
        let scope = scope.map_err(StoreError::from)?;
        let directory = scope.file_type().is_ok_and(|kind| kind.is_dir());
        let Some(name) = scope.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if classify(&name, directory) != TopLevel::Scope {
            continue;
        }
        // A scope goes with its last record, also while this looks.
        let scope = match root.open_child(&name) {
            Err(_) if !root.path().join(&name).exists() => continue,
            scope => scope?,
        };
        let entries = match std::fs::read_dir(scope.path()) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            entries => entries.map_err(StoreError::from)?,
        };
        for entry in entries {
            let entry = entry.map_err(StoreError::from)?.file_name();
            let Some(name) = entry.to_str().filter(|name| record_name(name)) else {
                continue;
            };
            match read(&scope, name, &Cancel::never()) {
                Ok(Some(record)) => retained.push((record.proof.agent, record.proof.workspace)),
                Ok(None) => {}
                Err(_) => unreadable += 1,
            }
        }
    }
    Ok((retained, unreadable))
}
/// A file's own modification time in milliseconds since the epoch; a link is not followed.
fn modified(dir: &TrustedDirectory, name: &str) -> Option<i64> {
    let time = std::fs::symlink_metadata(dir.path().join(name))
        .ok()?
        .modified()
        .ok()?;
    let since = time.duration_since(std::time::UNIX_EPOCH).ok()?;
    i64::try_from(since.as_millis()).ok()
}
impl Admission<'_> {
    pub fn check(&self, cancel: &Cancel) -> Result<(), EngineError> {
        cancel.check()?;
        self.root.assert_unchanged()?;
        self.directory.assert_unchanged()?;
        self.locks.assert_unchanged()?;
        self.lease.check(&self.locks)?;
        let (proof, place, ctx) = self.owner.proof(&self.record.turn, &self.root, cancel)?;
        if proof != self.record.proof || place != self.place {
            return Err(StoreError::InvalidInput.into());
        }
        // Revocation and maintenance are typed, so the caller can close or keep the record.
        cancel.check()?;
        self.owner.policy_allows(&ctx)
    }
    pub fn save(&self, cancel: &Cancel) -> Result<(), EngineError> {
        self.check(cancel)?;
        validate(&self.record)?;
        // The owner scope lease is held: only this owner's own directory is listed.
        let usage = self.owner.usage(&self.directory, &self.name)?;
        let value = Envelope {
            record: Some(self.record.clone()),
        };
        let bytes = serde_json::to_vec(&value).map_err(|_| StoreError::Corrupt)?;
        if usage.records >= MAX_PENDING
            || usage
                .bytes
                .checked_add(bytes.len() as u64)
                .is_none_or(|size| size > MAX_BYTES as u64)
        {
            return Err(StoreError::Unavailable.into());
        }
        io::write_bytes(&self.directory, &self.name, &bytes)?;
        self.check(cancel)
    }
    /// Revoke only this held admission's future recovery. No host/store/effect work is
    /// authorized by this cleanup, so policy revocation or caller abort cannot prevent it.
    /// The file is removed (RE-D159): idempotency rests on the replay WAL, not on it.
    pub fn abandon(&self) -> Result<(), EngineError> {
        if self.closed.get() {
            return Ok(());
        }
        self.directory.assert_unchanged()?;
        self.locks.assert_unchanged()?;
        self.lease.check(&self.locks)?;
        self.remove()
    }
    fn remove(&self) -> Result<(), EngineError> {
        match self.directory.remove_file(&self.name) {
            Ok(())
            | Err(StoreError::Io {
                kind: std::io::ErrorKind::NotFound,
            }) => {}
            Err(error) => return Err(error.into()),
        }
        self.owner.ended(&self.record);
        self.closed.set(true);
        Ok(())
    }
    /// Give this turn up without discarding it: see [`Admissions::set_aside_record`].
    pub fn set_aside(&self, reason: &str) -> Result<(), EngineError> {
        if self.closed.get() {
            return Ok(());
        }
        self.directory.assert_unchanged()?;
        self.locks.assert_unchanged()?;
        self.lease.check(&self.locks)?;
        put_aside(&self.directory, &self.name, self.record.clone(), reason)?;
        self.owner.ended(&self.record);
        self.closed.set(true);
        Ok(())
    }
    /// Whether this admission was completed or abandoned (its input is no longer retained).
    pub fn is_closed(&self) -> bool {
        self.closed.get()
    }
    pub fn complete(&self, cancel: &Cancel) -> Result<(), EngineError> {
        if self.closed.get() {
            return Ok(());
        }
        self.check(cancel)?;
        self.remove()?;
        // The same turn may have been given up before and was delivered again.
        if let Some(aside) = optional(self.directory.open_child(ASIDE))? {
            match aside.remove_file(&self.name) {
                Ok(())
                | Err(StoreError::Io {
                    kind: std::io::ErrorKind::NotFound,
                }) => {}
                Err(error) => return Err(error.into()),
            }
        }
        self.directory.assert_unchanged()?;
        Ok(())
    }
}
impl CapturePostStore for Admission<'_> {
    fn reference_time(&self) -> i64 {
        self.record.post_at_ms.unwrap_or(self.record.at_ms)
    }
    fn reminder(&self, position: usize) -> Option<ReminderEffect> {
        self.record.reminders.get(&position).cloned()
    }
    fn plan_reminder(
        &mut self,
        position: usize,
        effect: ReminderEffect,
        cancel: &Cancel,
    ) -> Result<(), EngineError> {
        if self.record.phase != Phase::PostStore
            || position >= 8
            || self.record.reminders.contains_key(&position)
        {
            return Err(StoreError::InvalidInput.into());
        }
        self.record.reminders.insert(position, effect);
        self.save(cancel)
    }
    fn check(&self, cancel: &Cancel) -> Result<(), EngineError> {
        Admission::check(self, cancel)
    }
}
