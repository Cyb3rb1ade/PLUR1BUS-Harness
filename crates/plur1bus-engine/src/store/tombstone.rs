//! Node-compatible tombstone registry persistence and the shared pre-write guard (RE-02).

use std::{
    collections::BTreeSet,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant, SystemTime},
};

use sha2::{Digest, Sha256};

use crate::{
    contract::{MemoryRow, StoreError},
    text::{
        js,
        json::{parse_json, write_json, TolerantJsonErrorKind, TolerantJsonValue},
    },
};

use super::{
    lock::{Lock, LockGuard},
    paths::{assert_trusted_path, secure_dir},
    row::RowPatch,
};

#[path = "deletion.rs"]
pub(crate) mod deletion;

/// Persisted registry schema version; unknown versions remain corrupt, never silently migrated.
pub const TOMBSTONE_SCHEMA_VERSION: u32 = 1;
const LOCK_STALE: Duration = Duration::from_secs(10);
const LOCK_TIMEOUT: Duration = Duration::from_secs(5);
const LOCK_RETRY: Duration = Duration::from_millis(25);
const REGISTRY_CACHE_CAPACITY: usize = 50;
/// What follows the agent in the name of its registry.
const REGISTRY: &str = ".jsonl";

fn io_error(error: std::io::Error) -> StoreError {
    StoreError::from(error)
}

fn property<'a>(value: &'a TolerantJsonValue, key: &str) -> Option<&'a TolerantJsonValue> {
    let TolerantJsonValue::Object(fields) = value else {
        return None;
    };
    fields
        .iter()
        .rev()
        .find(|(name, _)| name.to_utf8_lossy() == key)
        .map(|(_, value)| value)
}

fn string(value: &TolerantJsonValue, key: &str) -> Option<String> {
    let TolerantJsonValue::String(value) = property(value, key)? else {
        return None;
    };
    Some(value.to_utf8_lossy())
}

fn value_or(value: &TolerantJsonValue, key: &str, fallback: &str) -> String {
    string(value, key)
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| fallback.to_owned())
}

/// The agents with a registry beside this store base.
pub(crate) fn registry_owners(base: &Path) -> Result<Vec<String>, StoreError> {
    owners(base, REGISTRY)
}

/// The agents with a file that ends like this beside this store base.
pub(super) fn owners(base: &Path, suffix: &str) -> Result<Vec<String>, StoreError> {
    let directory = base.parent().unwrap_or(Path::new(".")).join("_tombstones");
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(StoreError::Unavailable),
    };
    let mut owners = Vec::new();
    for entry in entries {
        let name = entry.map_err(|_| StoreError::Unavailable)?.file_name();
        // Lock files and names that no writer can produce are not registries.
        let owner = name.to_str().and_then(|name| name.strip_suffix(suffix));
        owners.extend(owner.filter(|owner| safe_agent(owner)).map(str::to_owned));
    }
    Ok(owners)
}

fn safe_agent(agent: &str) -> bool {
    (1..=64).contains(&agent.len())
        && agent
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

fn uuid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(index, byte)| {
            if [8, 13, 18, 23].contains(&index) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

/// Node's conservative NFKC/lowercase/ECMAScript-whitespace normalization.
pub fn normalize_content_for_fingerprint(text: &str) -> String {
    js::js_to_lower_case(&js::nfkc(text))
        .split(js::is_js_whitespace)
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// SHA-256 of the exact normalized text, retaining no plaintext in the registry.
pub fn content_fingerprint(text: &str) -> String {
    format!(
        "{:x}",
        Sha256::digest(normalize_content_for_fingerprint(text).as_bytes())
    )
}

/// The field that marks a record a move brought from a plugin store (`ops/import_deletions.rs`).
pub(crate) const ADOPTED: &str = "adopted";
/// Whether a move brought this record.
pub(crate) fn adopted(row: &TolerantJsonValue) -> bool {
    matches!(property(row, ADOPTED), Some(TolerantJsonValue::Number(mark)) if mark == "1")
}
/// The words of a group message without the line the plugin puts before them: `Anna in „Verein“: `,
/// `„Anna“: ` or `In „Verein“: ` (7.29.3 `lib/group-speaker-context.js`). `None` for any other text.
pub(crate) fn without_speaker(text: &str) -> Option<&str> {
    let (prefix, words) = text.split_once(": ")?;
    let (lead, quoted) = prefix.strip_suffix('“')?.rsplit_once('„')?;
    let speaker = lead.is_empty() || lead == "In " || lead.ends_with(" in ");
    let short = prefix.chars().count() <= 300 && !prefix.contains('\n');
    (speaker && short && !quoted.is_empty() && !quoted.contains('“')).then_some(words)
}

/// Validate Node's schema, principal and registry-agent binding while retaining unknown fields.
pub fn is_valid_tombstone(value: &TolerantJsonValue, expected_agent: Option<&str>) -> bool {
    let version = match property(value, "schemaVersion") {
        Some(TolerantJsonValue::Number(value)) => value.parse::<f64>().ok(),
        _ => None,
    };
    if version != Some(f64::from(TOMBSTONE_SCHEMA_VERSION)) {
        return false;
    }
    if !string(value, "memoryId").is_some_and(|id| uuid(&id)) {
        return false;
    }
    let Some(agent) = string(value, "agentId").filter(|agent| safe_agent(agent)) else {
        return false;
    };
    if expected_agent.is_some_and(|expected| expected != agent) {
        return false;
    }
    let Some(scope) = string(value, "scope") else {
        return false;
    };
    match scope.as_str() {
        "agent-private" => {}
        "workspace"
            if ["workspaceId", "workspaceKey"].iter().any(|key| {
                string(value, key).is_some_and(|value| !js::js_trim(&value).is_empty())
            }) => {}
        "user"
            if string(value, "ownerUserId")
                .is_some_and(|value| !js::js_trim(&value).is_empty()) => {}
        _ => return false,
    }
    if !string(value, "status")
        .is_some_and(|status| matches!(status.as_str(), "attempted" | "committed" | "failed"))
    {
        return false;
    }
    string(value, "contentFingerprint")
        .is_some_and(|hash| hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

/// Scope principals used to determine whether a committed fingerprint blocks a write.
#[derive(Clone, Copy)]
pub struct TombstoneContext<'a> {
    /// Owning agent; tombstones are always agent-bound.
    pub agent_id: &'a str,
    /// Scope type, defaulting to agent-private when empty.
    pub scope: &'a str,
    /// Resolved workspace id/key.
    pub workspace_identity: &'a str,
    /// Resolved user principal.
    pub owner_user_id: &'a str,
}

/// Apply Node's scope/owner/workspace matching; committed filtering belongs to the lookup.
pub fn tombstone_blocks_capture(value: &TolerantJsonValue, context: TombstoneContext<'_>) -> bool {
    if string(value, "status").as_deref() == Some("failed")
        || value_or(value, "agentId", "") != context.agent_id
    {
        return false;
    }
    let scope = value_or(value, "scope", "agent-private");
    let context_scope = if context.scope.is_empty() {
        "agent-private"
    } else {
        context.scope
    };
    match scope.as_str() {
        "agent-private" => context_scope == "agent-private",
        // The plugin names workspaces and persons otherwise than the Harness, and nobody can say for
        // certain which is which. A record from there holds for the agent, whoever asks.
        "workspace" | "user" if adopted(value) => scope == context_scope,
        "workspace" => {
            let workspace = value_or(value, "workspaceId", &value_or(value, "workspaceKey", ""));
            context_scope == "workspace"
                && !workspace.is_empty()
                && workspace == context.workspace_identity
        }
        "user" => {
            let owner = value_or(value, "ownerUserId", "");
            context_scope == "user" && !owner.is_empty() && owner == context.owner_user_id
        }
        _ => true,
    }
}

/// A classified snapshot, distinguishing semantic corruption from a final torn append.
#[derive(Clone)]
pub struct RegistryRead {
    /// Valid rows in append order, including attempted and failed rows.
    pub tombstones: Vec<TolerantJsonValue>,
    /// Total corrupt rows, including a torn tail when repair was explicitly disabled.
    pub corrupt_lines: usize,
    /// JSON syntax failures outside a repairable final tail.
    pub unparseable: usize,
    /// Complete JSON rows that fail schema, principal or agent validation.
    pub invalid: usize,
    /// A final incomplete/nonparseable row was retained because repair was disabled.
    pub torn_tail: bool,
}

#[derive(Clone)]
struct Classified {
    rows: RegistryRead,
    tail: Option<(String, usize)>,
}

struct CacheEntry {
    file: PathBuf,
    agent: String,
    modified: SystemTime,
    size: u64,
    classified: Classified,
}

fn registry_cache() -> &'static Mutex<Vec<CacheEntry>> {
    static CACHE: OnceLock<Mutex<Vec<CacheEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

/// What a line of a file has to be: a record of this agent.
type Valid = fn(&TolerantJsonValue, Option<&str>) -> bool;

fn classify(text: &str, agent: &str, valid: Valid) -> Classified {
    let ends_with_newline = text.ends_with('\n');
    let mut lines = text.split('\n').collect::<Vec<_>>();
    if ends_with_newline {
        lines.pop();
    }
    let mut result = Classified {
        rows: RegistryRead {
            tombstones: Vec::new(),
            corrupt_lines: 0,
            unparseable: 0,
            invalid: 0,
            torn_tail: false,
        },
        tail: None,
    };
    for (index, line) in lines.iter().enumerate() {
        if js::js_trim(line).is_empty() {
            continue;
        }
        match parse_json(line) {
            Ok(row) if valid(&row, Some(agent)) => result.rows.tombstones.push(row),
            Ok(_) => {
                result.rows.corrupt_lines += 1;
                result.rows.invalid += 1;
            }
            // Only a syntax error can be a torn append. A complete record beyond the depth
            // limit parses in Node, so it stays a corrupt line that fails closed instead of
            // being quarantined away.
            Err(error)
                if error.kind == TolerantJsonErrorKind::Syntax
                    && index + 1 == lines.len()
                    && !ends_with_newline
                    && result.rows.corrupt_lines == 0 =>
            {
                result.tail = Some(((*line).to_owned(), text.len() - line.len()));
            }
            Err(_) => {
                result.rows.corrupt_lines += 1;
                result.rows.unparseable += 1;
            }
        }
    }
    result
}

/// One agent's append-only registry, beside the LanceDB base directory.
pub struct TombstoneRegistry {
    file: PathBuf,
    agent: String,
    valid: Valid,
}

impl TombstoneRegistry {
    /// Resolve `<parent(base)>/_tombstones/<agent>.jsonl` without creating anything.
    pub fn new(base: &Path, agent: &str) -> Result<Self, StoreError> {
        Self::beside(base, agent, REGISTRY, is_valid_tombstone)
    }

    /// Another file of records that lies beside the registry and is kept with the same care: locked,
    /// repaired after a torn write, and an error where it is damaged (`store/withdrawals.rs`).
    pub(super) fn beside(
        base: &Path,
        agent: &str,
        suffix: &str,
        valid: Valid,
    ) -> Result<Self, StoreError> {
        if !safe_agent(agent) {
            return Err(StoreError::InvalidInput);
        }
        let file = base
            .parent()
            .unwrap_or(Path::new("."))
            .join("_tombstones")
            .join(format!("{agent}{suffix}"));
        let registry = Self {
            file,
            agent: agent.to_owned(),
            valid,
        };
        if let Err(error) = assert_trusted_path(&registry.file) {
            registry.report(Some("untrusted-path"));
            return Err(error);
        }
        Ok(registry)
    }

    /// The exact Node registry path.
    pub fn path(&self) -> &Path {
        &self.file
    }

    /// Whose records these are.
    pub(super) fn agent(&self) -> &str {
        &self.agent
    }

    fn classify(&self, text: &str) -> Classified {
        classify(text, &self.agent, self.valid)
    }

    fn classify_file_uncached(&self) -> Result<Classified, StoreError> {
        assert_trusted_path(&self.file)?;
        match fs::read(&self.file) {
            Ok(bytes) => Ok(self.classify(&String::from_utf8_lossy(&bytes))),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(self.classify("")),
            Err(error) => Err(io_error(error)),
        }
    }

    fn classify_file(&self) -> Result<Classified, StoreError> {
        assert_trusted_path(&self.file)?;
        let metadata = match fs::metadata(&self.file) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(self.classify(""))
            }
            Err(error) => return Err(io_error(error)),
        };
        let modified = metadata.modified().map_err(io_error)?;
        let size = metadata.len();
        {
            let mut cache = registry_cache().lock().map_err(|_| StoreError::Corrupt)?;
            if let Some(index) = cache
                .iter()
                .position(|entry| entry.file == self.file && entry.agent == self.agent)
            {
                let entry = cache.remove(index);
                if entry.modified == modified && entry.size == size {
                    let classified = entry.classified.clone();
                    cache.push(entry);
                    return Ok(classified);
                }
            }
        }
        let classified = self.classify_file_uncached()?;
        let mut cache = registry_cache().lock().map_err(|_| StoreError::Corrupt)?;
        cache.retain(|entry| entry.file != self.file);
        if cache.len() >= REGISTRY_CACHE_CAPACITY {
            cache.remove(0);
        }
        cache.push(CacheEntry {
            file: self.file.clone(),
            agent: self.agent.clone(),
            modified,
            size,
            classified: classified.clone(),
        });
        Ok(classified)
    }

    fn acquire(&self) -> Result<LockGuard, StoreError> {
        let mut path = self.file.clone().into_os_string();
        path.push(".lock");
        let path = PathBuf::from(path);
        let deadline = Instant::now() + LOCK_TIMEOUT;
        loop {
            if let Some(guard) = Lock::try_acquire(&path, LOCK_STALE, None)? {
                return Ok(guard);
            }
            if Instant::now() >= deadline {
                return Err(StoreError::Busy);
            }
            std::thread::sleep(LOCK_RETRY);
        }
    }

    fn repair_locked(&self) -> Result<(), StoreError> {
        let Some((fragment, valid_length)) = self.classify_file_uncached()?.tail else {
            return Ok(());
        };
        let quarantine = self.file.with_extension("corrupt.log");
        assert_trusted_path(&quarantine)?;
        let mut output = OpenOptions::new()
            .append(true)
            .create(true)
            .open(quarantine)
            .map_err(io_error)?;
        output
            .write_all(format!("{fragment}\n").as_bytes())
            .map_err(io_error)?;
        output.sync_all().map_err(io_error)?;
        drop(output);
        OpenOptions::new()
            .write(true)
            .open(&self.file)
            .map_err(io_error)?
            .set_len(valid_length as u64)
            .map_err(io_error)
    }

    /// Tell the process log about a registry that cannot be read: it stops every write of its
    /// agent, and nothing else names the file. Once per file until it is readable again.
    fn report(&self, cause: Option<&'static str>) {
        static REPORTED: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());
        let mut reported = REPORTED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match cause {
            Some(cause) if !reported.contains(&self.file) => {
                reported.insert(self.file.clone());
                crate::rpc::diagnostics::deletions_unreadable(&self.file, cause);
            }
            Some(_) => {}
            None => {
                reported.remove(&self.file);
            }
        }
    }

    /// Read valid rows; repair only a final nonparseable non-newline tail, under the shared lock.
    /// Other corrupt lines are retained and counted, never skipped as an empty registry.
    pub fn read(&self, repair_torn_tail: bool) -> Result<RegistryRead, StoreError> {
        let result = self.read_rows(repair_torn_tail);
        match &result {
            // A torn tail is repaired by the next writer, a held lock passes.
            Ok(rows) if rows.torn_tail => {}
            Err(StoreError::Busy) => {}
            Ok(rows) if rows.corrupt_lines == 0 => self.report(None),
            Ok(_) | Err(StoreError::Corrupt) => self.report(Some("damaged")),
            Err(StoreError::UntrustedPath) => self.report(Some("untrusted-path")),
            Err(_) => self.report(Some("io")),
        }
        result
    }

    fn read_rows(&self, repair_torn_tail: bool) -> Result<RegistryRead, StoreError> {
        let mut classified = self.classify_file()?;
        if classified.tail.is_none() {
            return Ok(classified.rows);
        }
        if !repair_torn_tail {
            classified.rows.corrupt_lines += 1;
            classified.rows.torn_tail = true;
            return Ok(classified.rows);
        }
        let _guard = self.acquire()?;
        self.repair_locked()?;
        let repaired = self.classify_file()?;
        if repaired.tail.is_some() {
            return Err(StoreError::Corrupt);
        }
        Ok(repaired.rows)
    }

    /// Append Node's compact JSON plus newline, repairing a preceding torn tail first.
    /// The registry inode stays in place, preserving any cooperating O_APPEND descriptor.
    pub fn append(&self, tombstone: &TolerantJsonValue) -> Result<PathBuf, StoreError> {
        self.append_all(std::slice::from_ref(tombstone))
    }

    /// [`Self::append`] for several rows, written at once.
    pub(crate) fn append_all(
        &self,
        tombstones: &[TolerantJsonValue],
    ) -> Result<PathBuf, StoreError> {
        if let Some(parent) = self.file.parent() {
            secure_dir(parent)?;
        }
        assert_trusted_path(&self.file)?;
        let _guard = self.acquire()?;
        self.repair_locked()?;
        let mut output = OpenOptions::new()
            .append(true)
            .create(true)
            .open(&self.file)
            .map_err(io_error)?;
        let lines: String = tombstones
            .iter()
            .map(|tombstone| format!("{}\n", write_json(tombstone)))
            .collect();
        output.write_all(lines.as_bytes()).map_err(io_error)?;
        Ok(self.file.clone())
    }

    /// [`Self::append_all`], on the disk when it returns.
    pub(crate) fn append_durable(
        &self,
        tombstones: &[TolerantJsonValue],
    ) -> Result<(), StoreError> {
        let path = self.append_all(tombstones)?;
        let file = OpenOptions::new().append(true).open(&path);
        file.and_then(|file| file.sync_all()).map_err(io_error)?;
        let directory = path.parent().ok_or(StoreError::InvalidInput)?;
        super::directory::TrustedDirectory::open(directory)?.sync_entries()
    }

    fn valid_rows(&self, repair: bool) -> Result<Vec<TolerantJsonValue>, StoreError> {
        let result = self.read(repair)?;
        if result.corrupt_lines > 0 {
            return Err(StoreError::Corrupt);
        }
        Ok(result.tombstones)
    }

    /// The latest committed canonical-origin or memory-id match, as in Node.
    pub fn find_by_origin(
        &self,
        origin: &str,
        repair: bool,
    ) -> Result<Option<TolerantJsonValue>, StoreError> {
        Ok(self.valid_rows(repair)?.into_iter().rev().find(|row| {
            string(row, "status").as_deref() == Some("committed")
                && (string(row, "canonicalOriginId").as_deref() == Some(origin)
                    || string(row, "memoryId").as_deref() == Some(origin))
        }))
    }

    /// Whether a reader may not see this card: it is forgotten, it told of what is, or it is what became
    /// of the forgotten one ([`deletion`]). The deletion of a card itself is [`Self::find_by_origin`].
    /// Never repairs the registry.
    pub(crate) fn hides(&self, id: &str) -> Result<bool, StoreError> {
        let rows = self.valid_rows(false)?;
        Ok(rows.iter().any(|row| {
            string(row, "status").as_deref() == Some("committed")
                && (string(row, "canonicalOriginId").as_deref() == Some(id)
                    || string(row, "memoryId").as_deref() == Some(id))
        }) || blocking(&rows)
            .iter()
            .any(|(_, row)| deletion::along(row).any(|card| card == id)))
    }

    /// Whether a reader may not see a shared copy of this card. `scope` and `owner` are those of the copy:
    /// the one that another person shared stays ([`deletion`]). Never repairs the registry.
    pub(crate) fn hides_copy(
        &self,
        source: &str,
        scope: &str,
        owner: &str,
    ) -> Result<bool, StoreError> {
        let rows = self.valid_rows(false)?;
        Ok(deletion::hides_copy(&rows, source, scope, owner))
    }

    /// Read-only outbound eligibility check: a warm call never repairs the registry.
    /// An interrupted deletion may still be physically present until S5 can reconcile it.
    pub(crate) fn blocks_warm_read(&self, origin: &str) -> Result<bool, StoreError> {
        Ok(self.recall_blocked_origins()?.contains(origin))
    }

    /// Every origin no recall path may read (RE-D153 review N5, one predicate for warm and
    /// foreground recall): a committed deletion, or an attempt whose latest record is still
    /// `attempted`, i.e. interrupted until S5 reconciles it. Read-only; a corrupt line fails.
    pub(crate) fn recall_blocked_origins(
        &self,
    ) -> Result<std::collections::HashSet<String>, StoreError> {
        let rows = self.read(false)?;
        if rows.corrupt_lines != 0 {
            return Err(StoreError::Corrupt);
        }
        let mut blocked = std::collections::HashSet::new();
        for (_, row) in blocking(&rows.tombstones) {
            blocked.extend(
                ["canonicalOriginId", "memoryId"]
                    .iter()
                    .filter_map(|key| string(row, key))
                    .filter(|id| !id.is_empty()),
            );
            blocked.extend(deletion::along(row));
        }
        Ok(blocked)
    }

    /// The cards of every deletion that is done, with the ones that go with it.
    pub(crate) fn gone(&self) -> Result<std::collections::HashSet<String>, StoreError> {
        let rows = self.valid_rows(false)?;
        let blocking = blocking(&rows);
        let done: std::collections::HashSet<_> = blocking
            .iter()
            .filter(|(_, row)| string(row, "status").as_deref() == Some("committed"))
            .map(|(deletion, _)| deletion)
            .collect();
        let rows = blocking
            .iter()
            .filter(|(deletion, _)| done.contains(deletion));
        Ok(rows
            .flat_map(|(_, row)| {
                string(row, "memoryId")
                    .into_iter()
                    .chain(deletion::along(row))
            })
            .collect())
    }

    /// How many deletions were taken over from a plugin's registry (RS2-11c): the different ids of the
    /// rows that carry `"adopted":1`.
    pub(crate) fn adopted(&self) -> Result<usize, StoreError> {
        let rows = self.read(false)?.tombstones;
        let ids = rows.iter().filter(|row| adopted(row));
        Ok(ids
            .filter_map(|row| string(row, "tombstoneId"))
            .collect::<BTreeSet<_>>()
            .len())
    }

    /// When the file was last written and how long it is; `None` without a file.
    pub(crate) fn stamp(&self) -> Result<Option<(SystemTime, u64)>, StoreError> {
        assert_trusted_path(&self.file)?;
        match fs::metadata(&self.file) {
            Ok(file) => Ok(Some((file.modified().map_err(io_error)?, file.len()))),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(io_error(error)),
        }
    }

    /// The latest committed exact fingerprint match.
    pub fn find_by_fingerprint(
        &self,
        fingerprint: &str,
    ) -> Result<Option<TolerantJsonValue>, StoreError> {
        Ok(self.valid_rows(true)?.into_iter().rev().find(|row| {
            string(row, "status").as_deref() == Some("committed")
                && string(row, "contentFingerprint").as_deref() == Some(fingerprint)
        }))
    }

    /// Find every committed fingerprint in its principal context; an unrelated newer scope cannot hide one.
    pub fn find_blocking(
        &self,
        text: &str,
        context: TombstoneContext<'_>,
    ) -> Result<Option<TolerantJsonValue>, StoreError> {
        self.find_blocking_inner(text, context, true)
    }

    /// Dry-run lookup never repairs a torn registry tail or creates a quarantine file.
    pub fn find_blocking_readonly(
        &self,
        text: &str,
        context: TombstoneContext<'_>,
    ) -> Result<Option<TolerantJsonValue>, StoreError> {
        self.find_blocking_inner(text, context, false)
    }

    fn find_blocking_inner(
        &self,
        text: &str,
        context: TombstoneContext<'_>,
        repair: bool,
    ) -> Result<Option<TolerantJsonValue>, StoreError> {
        if text.is_empty() {
            return Ok(None);
        }
        let fingerprint = content_fingerprint(text);
        // Plugin 7.29.3 records a group message without the line that names its speaker.
        let words = without_speaker(text).map(content_fingerprint);
        Ok(self.valid_rows(repair)?.into_iter().find(|row| {
            let print = string(row, "contentFingerprint");
            string(row, "status").as_deref() == Some("committed")
                && (print.as_deref() == Some(fingerprint.as_str())
                    || (words.is_some() && print == words && adopted(row)))
                && tombstone_blocks_capture(row, context)
        }))
    }
}

/// The cards that go with a deletion: the dreams that told of what is forgotten, and what was
/// made of these (`neo/forgotten_dreams.rs`).
fn dreams(row: &TolerantJsonValue) -> impl Iterator<Item = String> + '_ {
    let neo = property(row, "refs").and_then(|refs| property(refs, "neo"));
    let dreams = match neo.and_then(|neo| property(neo, "dreams")) {
        Some(TolerantJsonValue::Array(dreams)) => dreams.as_slice(),
        _ => &[],
    };
    dreams.iter().filter_map(|id| match id {
        TolerantJsonValue::String(id) => Some(id.to_utf8_lossy()),
        _ => None,
    })
}

/// The records that take something away from readers, latest first, each with the deletion it
/// belongs to: a committed deletion, or an attempt whose latest record is still `attempted`.
pub(crate) fn blocking(rows: &[TolerantJsonValue]) -> Vec<(String, &TolerantJsonValue)> {
    let mut seen = std::collections::HashSet::new();
    let mut blocking = Vec::new();
    for row in rows.iter().rev() {
        let attempt = property(row, "tombstoneId")
            .filter(|v| !matches!(v, TolerantJsonValue::Null))
            .map(write_json)
            .unwrap_or_else(|| {
                let part = |key| string(row, key).unwrap_or_default();
                format!("{}:{}", part("memoryId"), part("deletedAt"))
            });
        let latest = seen.insert(attempt.clone());
        match string(row, "status").as_deref() {
            Some("committed") => blocking.push((attempt, row)),
            Some("attempted") if latest => blocking.push((attempt, row)),
            _ => {}
        }
    }
    blocking
}

/// The error of a registry that cannot be consulted. Only a deletion on record answers
/// `TombstoneBlocked`, which callers settle as done; this one leaves their work pending.
pub(crate) fn unreadable(error: &StoreError) -> StoreError {
    match error {
        StoreError::Busy => StoreError::Busy,
        _ => StoreError::Corrupt,
    }
}

fn assert_write(base: &Path, row: &MemoryRow, text: &str) -> Result<(), StoreError> {
    if text.is_empty() {
        return Ok(());
    }
    let agent = if row.agent_id.is_empty() {
        &row.stored_by
    } else {
        &row.agent_id
    };
    let context = TombstoneContext {
        agent_id: agent,
        scope: &row.scope,
        workspace_identity: if row.workspace_id.is_empty() {
            &row.workspace_key
        } else {
            &row.workspace_id
        },
        owner_user_id: &row.owner_user_id,
    };
    let registry = TombstoneRegistry::new(base, agent).map_err(|error| unreadable(&error))?;
    match registry
        .find_blocking(text, context)
        .map_err(|error| unreadable(&error))?
    {
        None => Ok(()),
        Some(_) => Err(StoreError::TombstoneBlocked),
    }
}

/// Guard a new card by content fingerprint and its exact agent/scope principals.
/// A registry that cannot be read refuses the write as well, as `Corrupt` (`Busy` while it is
/// locked), so that a caller never takes it for a deletion.
pub fn assert_card_write_allowed(base: &Path, row: &MemoryRow) -> Result<(), StoreError> {
    assert_write(
        base,
        row,
        if row.text.is_empty() {
            &row.summary
        } else {
            &row.text
        },
    )
}

/// Whether a patch changes either recallable-content field, exactly as Node's helper.
pub fn is_content_changing_update(existing: &MemoryRow, patch: &RowPatch) -> bool {
    patch
        .text
        .as_ref()
        .is_some_and(|text| text != &existing.text)
        || patch
            .summary
            .as_ref()
            .is_some_and(|summary| summary != &existing.summary)
}

/// Guard content changes using the existing row's principals, matching Node's native update path.
pub fn assert_patch_write_allowed(
    base: &Path,
    existing: &MemoryRow,
    patch: &RowPatch,
) -> Result<(), StoreError> {
    if !is_content_changing_update(existing, patch) {
        return Ok(());
    }
    let next = patch.text.as_deref().unwrap_or(&existing.text);
    let text = if !next.is_empty() {
        next
    } else {
        patch
            .summary
            .as_deref()
            .filter(|summary| !summary.is_empty())
            .unwrap_or(&existing.summary)
    };
    assert_write(base, existing, text)
}

#[cfg(test)]
mod tests {
    use super::{classify, is_valid_tombstone};

    #[test]
    fn an_unterminated_final_record_beyond_the_depth_limit_is_corrupt_not_a_torn_tail() {
        let deep = format!("{}{}", "[".repeat(129), "]".repeat(129));
        let classified = classify(&deep, "a1", is_valid_tombstone);
        assert!(classified.tail.is_none());
        assert_eq!(classified.rows.corrupt_lines, 1);
        assert_eq!(classified.rows.unparseable, 1);
    }

    #[test]
    fn an_unterminated_final_record_cut_mid_json_is_still_a_torn_tail() {
        let classified = classify("{\"schemaVersion\":", "a1", is_valid_tombstone);
        assert!(classified.tail.is_some());
        assert_eq!(classified.rows.corrupt_lines, 0);
    }
}
