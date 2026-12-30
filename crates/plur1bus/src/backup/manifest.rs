//! `manifest.json` of a backup archive and the allow-list of what an archive may carry and a restore may write.
//!
//! Everything a restore does with the filesystem is derived from a *validated* manifest: every target is checked against
//! [`target_allowed`] and every file path against [`safe_rel`], so a crafted archive cannot name `run/`, a path outside the
//! home, or a credential location (RULING R4: the allow-list, not a deny-list, is what keeps secrets out).
use super::forgotten::What;
use super::BackupError;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// What `create` writes, unless the archive has media.
pub const SCHEMA: &str = "plur1bus.backup/2";
/// With the unit [`MEDIA`], which format 2 does not know: a binary that reads only 2 says that it is too old.
pub const SCHEMA_WITH_MEDIA: &str = "plur1bus.backup/3";
/// With the unit [`EXT_DATA`], and with or without media.
pub const SCHEMA_WITH_EXT_DATA: &str = "plur1bus.backup/4";
/// With a record of what was taken back beside the one of what was forgotten, and with or without the units above. An
/// earlier binary would refuse the file as one that nobody knows; now it says that it is too old.
pub const SCHEMA_WITH_WITHDRAWALS: &str = "plur1bus.backup/5";
/// The newest format. The older ones are still read; [`since`] says which units they do not have.
pub const FORMAT_MAJOR: u64 = 5;
pub const MANIFEST_NAME: &str = "manifest.json";
pub const DATA_PREFIX: &str = "data/";
/// A manifest larger than this is refused unread: it is never legitimately big.
pub const MAX_MANIFEST_BYTES: u64 = 64 * 1024 * 1024;

/// Unit targets (home-relative) that are directories / single files, besides the store and SQLite databases.
pub const FIXED_DIRS: &[&str] = &[
    "agents",
    "skills",
    "modules",
    "extensions",
    "catalog",
    "state/journal",
    "state/system-jobs",
    "state/memory/_archive",
];
pub const FIXED_FILES: &[&str] = &[
    "config.json",
    "state/memory/run-state.json",
    "state/memory/merge-proposals.jsonl",
];
/// The private dream diaries (`state/dream-diaries/<agent>/<person>/DREAMS.md`). An archive without them says nothing
/// about them, so they are never `absent`: what a home has stays there.
pub const DIARIES: &str = "state/dream-diaries";
/// Images, videos and attachments (`media.rs`). As with the diaries, an archive without them says nothing about them.
pub const MEDIA: &str = "media";
/// What extensions keep for themselves (`ext_data.rs`). An archive without it says nothing about it either.
pub const EXT_DATA: &str = "data/ext";
/// Places that no archive has, though somebody could miss them: `create`, `verify`, `restore` and `uninstall --purge`
/// name those that hold something. `Manifest::skipped` is where an archive says so, and that [`MEDIA`] were left out.
/// [`EXT_DATA`] is one of them unless it is a unit: earlier versions never took it, and somebody can leave it out.
pub const NOT_ARCHIVED: &[&str] = &[
    EXT_DATA,
    "mcp",
    "state/_proposals",
    "state/tool-results",
    "state/subagent-results",
    "state/worktrees",
    "capability-calibration.json",
];
/// The engine's tombstone registry directory (`<dirname of the store>/_tombstones`, i.e. `state/_tombstones`): the record
/// of what was forgotten. Every archive of format 2 has the one of its store ([`registry_target`]), and a restore only
/// adds to the one that is there (`tombstones.rs`). No other unit may be, or lie in, a directory of this name: neither an
/// old backup nor a crafted manifest may replace the record (a store target of `state/_tombstones` would swap it for the
/// archive's files and bring every forgotten memory back).
pub const TOMBSTONE_DIR: &str = super::forgotten::DIR;
/// Its archive prefix.
pub const REGISTRY: &str = "tombstones";
/// First path segments never part of an archive (tokens and sockets, logs, the runtime, the models, the backups).
const EXCLUDED_ROOTS: &[&str] = &["run", "logs", "runtime", "models", "backups"];
/// Engine-staged units (their archive prefix is `memory/…`, `store`) the core produces; the rest the CLI copies.
pub const ENGINE_FILES: &[&str] = &[
    "state/memory/run-state.json",
    "state/memory/merge-proposals.jsonl",
];
pub const ENGINE_DIRS: &[&str] = &["state/memory/_archive"];

/// The engine's derived LLM response cache lives directly below its database root. Do not
/// match identically named user files in agents/workspaces or a different store subdirectory.
/// Legacy archives remain valid: consumers omit this subtree only after verification.
pub fn is_derived_cache(p: &str) -> bool {
    let mut parts = p.split('/');
    parts.next() == Some("store")
        && parts
            .next()
            .is_some_and(|name| name.eq_ignore_ascii_case("llm-result-cache-v1"))
}

/// The write lock of a Neo workspace is a directory that exists for the length of a write, under a second name while it
/// goes. Whoever held it when an older backup was made does not hold it in the restored store, and a process ID or a
/// host name that happens to fit would keep every writer waiting.
fn is_neo_write_lock(p: &str) -> bool {
    let mut parts = p.split('/');
    parts.next() == Some("store") && parts.any(|name| name.starts_with(".neo-write.lock"))
}

/// `.plur1bus-authority/legacy-exports` of a table that a plugin wrote: cards as plain text, copied out of an Obsidian
/// vault. No record of what was forgotten speaks of these files, so a restore could bring a forgotten text back.
fn is_legacy_export(p: &str) -> bool {
    let mut parts = p
        .split('/')
        .skip_while(|name| *name != ".plur1bus-authority");
    p.starts_with("store/") && parts.nth(1) == Some("legacy-exports")
}

/// What a backup leaves out of the store, and a restore out of an older backup.
pub fn is_left_out(p: &str) -> bool {
    is_derived_cache(p) || is_neo_write_lock(p) || is_legacy_export(p)
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    pub schema: String,
    pub created_at_ms: u64,
    pub harness: Harness,
    pub platform: Platform,
    pub engine: Engine,
    /// The store's home-relative path (`state/lancedb` unless configured otherwise inside the home).
    pub store_target: String,
    pub units: Vec<Unit>,
    /// Known units that did not exist at backup time: a restore removes them (moving them to the pre-restore tree).
    pub absent: Vec<String>,
    /// Every directory below a directory unit, archive paths, so empty ones survive.
    pub dirs: Vec<String>,
    pub files: Vec<FileEntry>,
    /// Symlinks and special files found in a unit and not archived.
    pub skipped: Vec<String>,
    pub secrets: Secrets,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Harness {
    pub version: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Platform {
    pub os: String,
    pub arch: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Engine {
    pub contract: String,
    pub store_schema: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Unit {
    /// Path of the unit inside `data/`.
    pub archive: String,
    /// Home-relative path it is restored to.
    pub target: String,
    pub kind: Kind,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Dir,
    File,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FileEntry {
    /// Archive path (inside `data/`).
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
    /// Unix permission bits at backup time; a restore keeps only the owner's (never widens).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<u32>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Secrets {
    /// Always `false`: a manifest that says otherwise is refused (R4). It means the secret store (keyring, encrypted fallback
    /// file, `run/`) is not in the archive; `note` says which credential material is.
    pub included: bool,
    pub note: String,
}

/// Ordinary archives exclude API accounts by default (owner decision 2026-10-21, SH8); the secret store is never read.
pub const SECRETS_NOTE: &str = concat!(
    "no secret-store values are part of this archive: API keys and tokens stay in the OS keyring, ",
    "run/ is never archived, and the encrypted fallback file is not included; config secret references ",
    "are preserved, schema-marked literals are replaced by placeholders, and URL userinfo, query and ",
    "fragment values are masked; the API account database (state/api/accounts.db) is excluded by default; ",
    "--include-api-accounts explicitly includes it when present, with its password hashes, TOTP seeds ",
    "and token hashes; the archive is neither signed nor encrypted"
);

const INCLUSIVE_SECRETS_NOTE: &str = concat!(
    "no secret-store values are part of this archive: API keys and tokens stay in the OS keyring, ",
    "run/ is never archived, and the encrypted fallback file is not included; config secret references ",
    "are preserved, schema-marked literals are replaced by placeholders, and URL userinfo, query and ",
    "fragment values are masked; the API account database (state/api/accounts.db, when present) is ",
    "explicitly included with its password hashes, TOTP seeds and token hashes; ",
    "the archive is neither signed nor encrypted"
);

/// Selected archive policy, independent of any collected snapshot redaction metadata.
pub fn secrets_policy_note(include_api_accounts: bool) -> &'static str {
    if include_api_accounts {
        INCLUSIVE_SECRETS_NOTE
    } else {
        SECRETS_NOTE
    }
}

// The existing note field carries versioned names-only metadata without changing CLI/RPC result shapes (SH2).
const CONFIG_REDACTIONS_PREFIX: &str = "plur1bus.backup.config-redactions/";
const MAX_REDACTED_CONFIG_KEYS: usize = 65_536;
const MAX_REDACTED_CONFIG_KEY_BYTES: usize = 4096;

/// Append sorted, unique replaced-key names, never values; manifest validation enforces this input contract.
pub fn secrets_note(keys: &[String]) -> String {
    secrets_note_with_api_accounts(keys, false)
}

/// Disclose the selected API-account policy and append names-only config metadata without changing archive shapes.
pub fn secrets_note_with_api_accounts(keys: &[String], include_api_accounts: bool) -> String {
    let note = secrets_policy_note(include_api_accounts);
    format!(
        "{note}\n{CONFIG_REDACTIONS_PREFIX}1: {}",
        serde_json::json!(keys)
    )
}

/// Read replaced-key metadata; older archives have none. Malformed or unsupported metadata refuses the archive.
pub fn redacted_config_keys(note: &str) -> Result<Vec<String>, BackupError> {
    let invalid = || {
        BackupError::new(
            "manifest-invalid",
            "config redaction metadata is malformed or unsupported",
        )
    };
    let mut lines = note
        .lines()
        .filter(|line| line.contains(CONFIG_REDACTIONS_PREFIX));
    let Some(line) = lines.next() else {
        return Ok(Vec::new());
    };
    if lines.next().is_some() {
        return Err(invalid());
    }
    let encoded = line
        .strip_prefix("plur1bus.backup.config-redactions/1: ")
        .ok_or_else(invalid)?;
    let keys: Vec<String> = serde_json::from_str(encoded).map_err(|_| invalid())?;
    if keys.len() > MAX_REDACTED_CONFIG_KEYS
        || keys
            .iter()
            .any(|key| key.is_empty() || key.len() > MAX_REDACTED_CONFIG_KEY_BYTES)
        || keys.windows(2).any(|pair| pair[0] >= pair[1])
    {
        return Err(invalid());
    }
    Ok(keys)
}

/// A home-relative path that is the same on every OS and cannot climb out: non-empty `/`-separated segments, none of them
/// `.`/`..`, no backslash, colon or NUL (a drive or stream on Windows), not absolute.
pub fn safe_rel(p: &str) -> bool {
    !p.is_empty()
        && p.len() <= 1024
        && !p.starts_with('/')
        && !p.contains(['\\', ':', '\0'])
        && p.split('/').all(|s| !s.is_empty() && s != "." && s != "..")
}

fn first_segment(p: &str) -> &str {
    p.split('/').next().unwrap_or("")
}

fn excluded(p: &str) -> bool {
    EXCLUDED_ROOTS.contains(&first_segment(p))
        || p.split('/').any(|s| s == TOMBSTONE_DIR)
        || first_segment(p).starts_with(".restore-")
        || p == "state/core.lock"
        || p == "state/backup-staging"
        || p.starts_with("state/backup-staging/")
        || p.starts_with("state/memory/.snapshots")
}

/// `a` equals `b` or lies inside it.
fn within(a: &str, b: &str) -> bool {
    a == b || (a.starts_with(b) && a.as_bytes().get(b.len()) == Some(&b'/'))
}

/// SQLite's per-connection sidecars (`<db>-wal`, `<db>-shm`, `<db>-journal`). They describe a live connection, not data
/// at rest: never part of a backup (the core stages self-contained databases) and never trusted on restore.
pub const SQLITE_SIDECARS: [&str; 3] = ["-wal", "-shm", "-journal"];

pub fn is_sqlite_sidecar(p: &str) -> bool {
    let lower = p.to_ascii_lowercase();
    SQLITE_SIDECARS.iter().any(|s| lower.ends_with(s))
}

pub fn is_sqlite_name(p: &str) -> bool {
    let lower = p.to_ascii_lowercase();
    [".sqlite", ".sqlite3", ".db"]
        .iter()
        .any(|e| lower.ends_with(e))
}

/// Whether the store may live at `store_target`: inside the home, not an excluded or fixed location, not overlapping one.
pub fn store_target_allowed(store_target: &str) -> bool {
    safe_rel(store_target)
        && store_target != "state"
        && !excluded(store_target)
        && !FIXED_DIRS
            .iter()
            .chain(FIXED_FILES)
            .chain(&[DIARIES])
            .any(|t| within(store_target, t) || within(t, store_target))
}

/// Where the tombstone registry of a store lies.
pub fn registry_target(store_target: &str) -> String {
    match store_target.rsplit_once('/') {
        Some((parent, _)) => format!("{parent}/{TOMBSTONE_DIR}"),
        None => TOMBSTONE_DIR.into(),
    }
}

/// The first format that has this unit.
fn since(target: &str, store_target: &str) -> u64 {
    if target == EXT_DATA {
        4
    } else if target == MEDIA {
        3
    } else if target == DIARIES || target == registry_target(store_target) {
        2
    } else {
        1
    }
}

/// The agent whose tombstone registry this archive path is, and what that has on record: the one of the store, or one
/// that an earlier configuration of the same tables left inside the store. `None` for every other file.
pub fn registry_of(path: &str) -> Option<(&str, What)> {
    let (dir, name) = path.rsplit_once('/')?;
    let inside = dir.starts_with("store/") && dir.rsplit('/').next() == Some(TOMBSTONE_DIR);
    super::forgotten::record_of(name).filter(|_| inside || dir == REGISTRY)
}

/// The archive prefix a unit `target` maps to (a fixed, reversible mapping: a manifest's `archive` must equal it).
pub fn archive_prefix(target: &str, store_target: &str) -> String {
    if target == store_target {
        return "store".into();
    }
    if let Some(rest) = target.strip_prefix("state/memory/") {
        return format!("memory/{rest}");
    }
    if target == registry_target(store_target) {
        return REGISTRY.into();
    }
    match target {
        DIARIES => return "dream-diaries".into(),
        "state/journal" => return "journal".into(),
        "state/system-jobs" => return "system-jobs".into(),
        _ => {}
    }
    if let Some(rest) = target.strip_prefix("state/") {
        if is_sqlite_name(rest) {
            return format!("sqlite/{rest}");
        }
    }
    target.to_string()
}

/// The unit kind a `target` must have, or `None` when the allow-list does not contain it.
pub fn target_kind(target: &str, store_target: &str) -> Option<Kind> {
    if safe_rel(target) && target == registry_target(store_target) {
        return Some(Kind::Dir);
    }
    if !safe_rel(target) || excluded(target) {
        return None;
    }
    if target == store_target {
        return Some(Kind::Dir);
    }
    if FIXED_DIRS.contains(&target) || [DIARIES, MEDIA, EXT_DATA].contains(&target) {
        return Some(Kind::Dir);
    }
    if FIXED_FILES.contains(&target) {
        return Some(Kind::File);
    }
    let rest = target.strip_prefix("state/")?;
    let inside_other = FIXED_DIRS
        .iter()
        .chain(FIXED_FILES)
        .chain(&[DIARIES])
        .any(|t| within(target, t))
        || within(target, store_target);
    (is_sqlite_name(rest) && !inside_other).then_some(Kind::File)
}

fn valid_sha(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// ASCII digits only, no sign and no leading zero: the spelling a version has when this tool writes it (`u64::parse` alone
/// also reads `01` and `+1`).
fn is_plain_decimal(m: &str) -> bool {
    !m.is_empty() && m.bytes().all(|b| b.is_ascii_digit()) && (m == "0" || !m.starts_with('0'))
}

impl Manifest {
    /// Whether the archive says what was forgotten. One of format 1 does not.
    pub fn has_registry(&self) -> bool {
        self.units.iter().any(|u| u.archive == REGISTRY)
    }

    /// The [`NOT_ARCHIVED`] places that held something when the archive was made.
    pub fn not_archived(&self) -> Vec<&'static str> {
        NOT_ARCHIVED
            .iter()
            .copied()
            .filter(|place| self.skipped.iter().any(|s| s == place))
            .collect()
    }

    /// Structural validation; every restore and verify runs it before touching a byte of data.
    pub fn validate(&self) -> Result<(), BackupError> {
        let bad = |d: String| Err(BackupError::new("manifest-invalid", d));
        let Some(major) = self
            .schema
            .strip_prefix("plur1bus.backup/")
            .filter(|m| is_plain_decimal(m))
            .and_then(|m| m.parse::<u64>().ok())
        else {
            return bad(format!(
                "schema {:?} is not a plur1bus.backup id",
                self.schema
            ));
        };
        if !(1..=FORMAT_MAJOR).contains(&major) {
            let newer = if major > FORMAT_MAJOR {
                "; a newer plur1bus wrote it: update this one first"
            } else {
                ""
            };
            return Err(BackupError::new(
                "unsupported-format",
                format!(
                    "archive format {major} is not supported (this binary reads 1 to {FORMAT_MAJOR}){newer}"
                ),
            ));
        }
        if self.secrets.included {
            return bad("the manifest claims secrets are included".into());
        }
        redacted_config_keys(&self.secrets.note)?;
        if !store_target_allowed(&self.store_target) {
            return bad(format!(
                "store target {:?} is not allowed",
                self.store_target
            ));
        }
        let mut targets = HashSet::new();
        let mut prefixes = HashMap::new();
        for u in &self.units {
            if target_kind(&u.target, &self.store_target) != Some(u.kind) {
                return bad(format!("unit target {:?} is not allowed", u.target));
            }
            if major < since(&u.target, &self.store_target) {
                return bad(format!(
                    "unit target {:?} is not in format {major}",
                    u.target
                ));
            }
            if [MEDIA, EXT_DATA].contains(&u.target.as_str())
                && (within(&self.store_target, &u.target) || within(&u.target, &self.store_target))
            {
                return bad(format!("the store and {} lie in one another", u.target));
            }
            if u.archive != archive_prefix(&u.target, &self.store_target) {
                return bad(format!(
                    "unit {:?} has an unexpected archive path",
                    u.target
                ));
            }
            if !targets.insert(u.target.as_str()) {
                return bad(format!("unit {:?} is listed twice", u.target));
            }
            prefixes.insert(u.archive.as_str(), u.kind);
        }
        if major >= 2 && !self.has_registry() {
            return bad("the record of what was forgotten is missing".into());
        }
        for a in &self.absent {
            let known = FIXED_DIRS.contains(&a.as_str())
                || FIXED_FILES.contains(&a.as_str())
                || *a == self.store_target;
            if !known || targets.contains(a.as_str()) {
                return bad(format!("absent unit {a:?} is not allowed"));
            }
        }
        // A directory that is a unit root or lies below a directory unit.
        let dir_unit_of = |path: &str| {
            self.units
                .iter()
                .find(|u| u.kind == Kind::Dir && within(path, &u.archive))
        };
        for d in &self.dirs {
            if !safe_rel(d) || dir_unit_of(d).is_none() {
                return bad(format!("directory {d:?} belongs to no unit"));
            }
        }
        let mut seen = HashSet::new();
        for f in &self.files {
            if !safe_rel(&f.path) || !valid_sha(&f.sha256) {
                return bad(format!("file entry {:?} is malformed", f.path));
            }
            let owned = self.units.iter().any(|u| match u.kind {
                Kind::File => u.archive == f.path,
                Kind::Dir => f.path.len() > u.archive.len() && within(&f.path, &u.archive),
            });
            if !owned {
                return bad(format!("file {:?} belongs to no unit", f.path));
            }
            if within(&f.path, REGISTRY) {
                match registry_of(&f.path) {
                    None => return bad(format!("file {:?} is no tombstone registry", f.path)),
                    Some((_, What::TakenBack)) if major < 5 => {
                        return bad(format!("file {:?} is not in format {major}", f.path));
                    }
                    Some(_) => {}
                }
            }
            if !seen.insert(f.path.as_str()) {
                return bad(format!("file {:?} is listed twice", f.path));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Manifest {
        Manifest {
            schema: SCHEMA.into(),
            created_at_ms: 1,
            harness: Harness {
                version: "0.1.0".into(),
            },
            platform: Platform {
                os: "linux".into(),
                arch: "x86_64".into(),
            },
            engine: Engine {
                contract: "1.12.0".into(),
                store_schema: Some("1".into()),
            },
            store_target: "state/lancedb".into(),
            units: vec![
                Unit {
                    archive: "store".into(),
                    target: "state/lancedb".into(),
                    kind: Kind::Dir,
                },
                Unit {
                    archive: "config.json".into(),
                    target: "config.json".into(),
                    kind: Kind::File,
                },
                Unit {
                    archive: "tombstones".into(),
                    target: "state/_tombstones".into(),
                    kind: Kind::Dir,
                },
            ],
            absent: vec![],
            dirs: vec![],
            files: vec![
                FileEntry {
                    path: "store/a".into(),
                    bytes: 1,
                    sha256: "0".repeat(64),
                    mode: None,
                },
                FileEntry {
                    path: "config.json".into(),
                    bytes: 2,
                    sha256: "1".repeat(64),
                    mode: Some(0o600),
                },
            ],
            skipped: vec![],
            secrets: Secrets {
                included: false,
                note: SECRETS_NOTE.into(),
            },
        }
    }

    /// The same of format 1, which knew neither a registry nor a diary.
    fn format_1() -> Manifest {
        let mut manifest = base();
        manifest.schema = "plur1bus.backup/1".into();
        manifest.units.pop();
        manifest
    }

    #[test]
    fn a_well_formed_manifest_validates() {
        base().validate().unwrap();
        assert!(base().has_registry());
        format_1().validate().unwrap();
        assert!(!format_1().has_registry());
    }

    /// Without the registry a restore would bring back what was forgotten, and nobody would hear of it. And an archive
    /// that has one is of the format that an earlier binary refuses as a whole.
    #[test]
    fn a_registry_and_format_2_go_together() {
        let mut without = format_1();
        without.schema = SCHEMA.into();
        let refused = without.validate().unwrap_err();
        assert!(refused.detail.contains("forgotten"), "{refused}");
        let mut with = base();
        with.schema = "plur1bus.backup/1".into();
        assert!(with.validate().is_err());
        let mut diaries = format_1();
        diaries.units.push(Unit {
            archive: "dream-diaries".into(),
            target: DIARIES.into(),
            kind: Kind::Dir,
        });
        assert!(diaries.validate().is_err());
        diaries.schema = SCHEMA.into();
        diaries.units.push(base().units.pop().unwrap());
        diaries.validate().unwrap();
        // An earlier binary knows neither as `absent`, and it would mean to move them aside.
        for target in [DIARIES, "state/_tombstones"] {
            let mut absent = format_1();
            absent.absent.push(target.into());
            assert!(absent.validate().is_err(), "{target}");
        }
    }

    #[test]
    fn selected_account_notes_preserve_names_only_metadata_and_credential_disclosure() {
        let keys = vec!["engine.apiKey".into(), "providers.one.apiKey".into()];
        for include_api_accounts in [false, true] {
            let note = secrets_note_with_api_accounts(&keys, include_api_accounts);
            assert_eq!(redacted_config_keys(&note).unwrap(), keys);
            assert_eq!(
                note.lines()
                    .filter(|line| line.starts_with(CONFIG_REDACTIONS_PREFIX))
                    .count(),
                1
            );
            assert!(note.contains(if include_api_accounts {
                "explicitly included"
            } else {
                "excluded by default"
            }));
            for phrase in [
                "state/api/accounts.db",
                "password hashes",
                "TOTP seeds",
                "token hashes",
                "neither signed nor encrypted",
                "run/ is never archived",
                "encrypted fallback file is not included",
            ] {
                assert!(note.contains(phrase), "missing disclosure: {phrase}");
            }
            if !include_api_accounts {
                assert_eq!(note, secrets_note(&keys));
            }
        }
    }

    #[test]
    fn legacy_account_units_and_overlapping_store_manifests_remain_readable() {
        let mut account = format_1();
        account.secrets.note = "legacy account-inclusive archive".into();
        account.units.push(Unit {
            archive: "sqlite/api/accounts.db".into(),
            target: "state/api/accounts.db".into(),
            kind: Kind::File,
        });
        account.files.push(FileEntry {
            path: "sqlite/api/accounts.db".into(),
            bytes: 1,
            sha256: "2".repeat(64),
            mode: None,
        });
        account.validate().unwrap();

        // SH8 refuses this configuration only when creating; old archives keep their reader contract.
        let mut overlapping = format_1();
        overlapping.store_target = "state/api".into();
        overlapping.units[0].target = overlapping.store_target.clone();
        overlapping.validate().unwrap();
    }

    #[test]
    fn malformed_config_redaction_metadata_is_refused_instead_of_losing_restore_guidance() {
        for suffix in [
            "plur1bus.backup.config-redactions/1: not-json",
            "plur1bus.backup.config-redactions/1: [42]",
            "plur1bus.backup.config-redactions/1: [\"\"]",
            "plur1bus.backup.config-redactions/1: [\"engine.apiKey\",\"engine.apiKey\"]",
            "plur1bus.backup.config-redactions/2: []",
            "plur1bus.backup.config-redactions/1: []\nplur1bus.backup.config-redactions/1: []",
        ] {
            let mut manifest = base();
            manifest.secrets.note = format!("{SECRETS_NOTE}\n{suffix}");
            assert_eq!(manifest.validate().unwrap_err().reason, "manifest-invalid");
        }
        let mut legacy = format_1();
        legacy.secrets.note = "the older archive has no redaction metadata".into();
        legacy.validate().expect("older manifests remain readable");
    }

    #[test]
    fn learning_review_database_is_a_portable_sqlite_unit() {
        assert_eq!(
            target_kind("state/dreams/learn.db", "state/lancedb"),
            Some(Kind::File)
        );
        assert_eq!(
            archive_prefix("state/dreams/learn.db", "state/lancedb"),
            "sqlite/dreams/learn.db"
        );
        assert!(is_sqlite_sidecar("state/dreams/learn.db-wal"));
        assert!(is_sqlite_sidecar("state/dreams/learn.db-shm"));
    }

    #[test]
    fn paths_must_be_relative_portable_and_inside() {
        for ok in ["a", "a/b", "state/x.db"] {
            assert!(safe_rel(ok), "{ok}");
        }
        for bad in [
            "",
            "/a",
            "a//b",
            "a/../b",
            "..",
            "a/.",
            "a\\b",
            "C:/x",
            "a\0b",
            "a/b:stream",
        ] {
            assert!(!safe_rel(bad), "{bad:?}");
        }
    }

    #[test]
    fn the_allow_list_refuses_secrets_runtime_and_unknown_locations() {
        let store = "state/lancedb";
        for t in [
            "run/core.token",
            "logs/audit.log",
            "runtime/node",
            "models/x",
            "backups/old",
            "state/core.lock",
            "state/backup-staging/x",
            "state/_tombstones/x.sqlite",
            "data/_tombstones",
            "_tombstones",
            "state/dream-diaries/a",
            "state/dream-diaries/x.sqlite",
            "state/lancedb/_tombstones",
            "elsewhere",
            "state/other.txt",
            "../x",
            ".restore-1/x",
        ] {
            assert_eq!(target_kind(t, store), None, "{t}");
        }
        assert_eq!(target_kind("config.json", store), Some(Kind::File));
        assert_eq!(target_kind("agents", store), Some(Kind::Dir));
        assert_eq!(target_kind("state/dream-diaries", store), Some(Kind::Dir));
        // The registry of this store, wherever that is, and of no other.
        assert_eq!(target_kind("state/_tombstones", store), Some(Kind::Dir));
        assert_eq!(target_kind("state/_tombstones", "data/x/db"), None);
        assert_eq!(
            target_kind("data/x/_tombstones", "data/x/db"),
            Some(Kind::Dir)
        );
        assert!(!store_target_allowed("state/dream-diaries/store"));
        assert_eq!(target_kind("state/app.sqlite", store), Some(Kind::File));
        assert_eq!(
            target_kind("state/journal/x.db", store),
            None,
            "inside another unit"
        );
        assert!(!store_target_allowed("run/store"));
        assert!(!store_target_allowed("agents/store"));
        assert!(store_target_allowed("state/lancedb"));
        // The tombstone registry is never a store, nor inside one, nor a place a unit may land.
        for t in [
            "state/_tombstones",
            "state/_tombstones/a",
            "data/_tombstones",
        ] {
            assert!(!store_target_allowed(t), "{t}");
        }
    }

    #[test]
    fn archive_prefixes_are_fixed() {
        let s = "state/lancedb";
        assert_eq!(archive_prefix("state/lancedb", s), "store");
        assert_eq!(
            archive_prefix("state/memory/run-state.json", s),
            "memory/run-state.json"
        );
        assert_eq!(archive_prefix("state/journal", s), "journal");
        assert_eq!(archive_prefix("state/a/b.sqlite", s), "sqlite/a/b.sqlite");
        assert_eq!(archive_prefix("agents", s), "agents");
        assert_eq!(archive_prefix("state/_tombstones", s), "tombstones");
        assert_eq!(archive_prefix("state/dream-diaries", s), "dream-diaries");
        assert_eq!(archive_prefix("media", s), "media");
    }

    #[test]
    fn media_need_format_3_and_a_store_that_is_elsewhere() {
        let mut m = base();
        m.units.push(Unit {
            archive: MEDIA.into(),
            target: MEDIA.into(),
            kind: Kind::Dir,
        });
        let refused = m.validate().unwrap_err();
        assert_eq!(refused.reason, "manifest-invalid");
        assert!(refused.detail.contains("not in format 2"));
        m.schema = SCHEMA_WITH_MEDIA.into();
        m.validate().unwrap();
        m.store_target = "media/store".into();
        m.units[0].target = "media/store".into();
        m.units[2].target = "media/_tombstones".into();
        let refused = m.validate().unwrap_err();
        assert!(refused.detail.contains("lie in one another"), "{refused}");
        // Never `absent`: a restore would move the media of the home aside.
        let mut m = base();
        m.absent.push(MEDIA.into());
        assert_eq!(m.validate().unwrap_err().reason, "manifest-invalid");
    }

    #[test]
    fn invalid_manifests_are_refused_with_a_reason() {
        let mut m = base();
        m.secrets.included = true;
        assert_eq!(m.validate().unwrap_err().reason, "manifest-invalid");
        let mut m = base();
        m.schema = "plur1bus.backup/5".into();
        let refused = m.validate().unwrap_err();
        assert_eq!(refused.reason, "unsupported-format");
        assert!(refused.detail.contains("update this one first"));
        let mut m = base();
        m.units[1].target = "run/core.token".into();
        assert_eq!(m.validate().unwrap_err().reason, "manifest-invalid");
        let mut m = base();
        m.units[0].archive = "elsewhere".into();
        assert_eq!(m.validate().unwrap_err().reason, "manifest-invalid");
        let mut m = base();
        m.files.push(FileEntry {
            path: "stray".into(),
            bytes: 0,
            sha256: "0".repeat(64),
            mode: None,
        });
        assert_eq!(m.validate().unwrap_err().reason, "manifest-invalid");
        let mut m = base();
        m.files[0].sha256 = "XYZ".into();
        assert_eq!(m.validate().unwrap_err().reason, "manifest-invalid");
        let mut m = base();
        m.files.push(m.files[0].clone());
        assert_eq!(m.validate().unwrap_err().reason, "manifest-invalid");
        let mut m = base();
        m.absent.push("run".into());
        assert_eq!(m.validate().unwrap_err().reason, "manifest-invalid");
    }
}
