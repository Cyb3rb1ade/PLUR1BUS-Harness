//! `backup restore`: verify, plan, extract into a staging directory, swap each unit in by rename, keep what was replaced.
//!
//! A restore never writes into live state. The archive is read twice (verify, then extract, each file re-checked against its
//! digest on the way), everything lands in `<home>/.restore-<id>/`, and only then is each unit swapped by `rename`: the live
//! tree moves to `<home>/backups/pre-restore-<id>/<target>` (RULING R5: that displaced tree is the automatic pre-restore
//! backup) and the staged tree takes its place. A failure at any step puts the units already swapped back, so the old
//! state stays as it was. The core must be stopped (R5); the units are the allow-list of `manifest.rs` and nothing else.
//!
//! Forgotten memories stay forgotten: the tombstone registry (`state/_tombstones`, a sibling of the store) is the one
//! unit that is not swapped. What the archive has on record is added to it, before the first swap (`tombstones.rs`), so
//! that nothing comes back on a new computer either. The restored store rows are the backup's, though, and a memory
//! forgotten after the backup, or while it was made, is active in them again. The restore therefore leaves
//! [`REAPPLY_MARKER`] behind (written before the first swap, removed again by a clean roll-back); the next core start
//! re-applies the committed tombstones to the restored rows before it serves a recall and removes the marker once that
//! succeeded (`packages/core/src/restore-reapply.ts`).
use super::approved::{self, Incoming};
use super::archive::{verify_and_read, visit, Contents};
use super::create::{ensure_backups_dir, Cleanup};
use super::ext_data;
use super::manifest::{
    is_left_out, is_sqlite_name, redacted_config_keys, Kind, Manifest, EXT_DATA, REGISTRY,
    SQLITE_SIDECARS,
};
use super::tombstones::Merge;
use super::{now_ms, short_id, utc_stamp, BackupError};
use crate::paths::Layout;
use serde::Serialize;
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Home-relative marker a restore leaves for the next core start: "the store rows came from a backup, re-apply the
/// committed tombstones to them". The core (`packages/core/src/restore-reapply.ts`) reads the same path.
pub const REAPPLY_MARKER: &str = "state/.restore-reapply-tombstones";
/// Schema id in the marker's JSON body; the core only checks that the file exists and reads the time for its log line.
const REAPPLY_MARKER_SCHEMA: &str = "plur1bus.restore-reapply-tombstones/1";

/// What the CLI says if neither the archive nor this home has a record of what was forgotten.
pub const NOTHING_ON_RECORD: &str = concat!(
    "this backup is from an earlier version and does not say what was forgotten, and this home has no record of it ",
    "either: forgotten messages, episodes and dreams can come back. Forget them again, or make a new backup on the old ",
    "computer with this version"
);

pub struct RestoreOpts {
    pub dry_run: bool,
    /// Explicit operator override for endpoint probes only. Kernel writer fences are mandatory.
    pub force: bool,
    /// Test seam (`PLUR1BUS_TEST_BACKUP_FAIL_AT`, honoured only with `PLUR1BUS_ALLOW_TEST_INTERNALS=1`):
    /// `extract`, `swap:<i>` (after unit i's live tree was moved aside) or `swap-after:<i>` (after unit i was placed).
    /// `hold:<name>` parks the process there instead (writes the file named by `PLUR1BUS_TEST_BACKUP_HOLD_FILE`, then
    /// waits to be killed): the names above plus `marker` (marker written, nothing swapped), `absent:<j>` (absent unit
    /// j moved aside) and `done` (everything swapped).
    pub fail_at: Option<String>,
    /// `--keep N`: after a restore that swapped completely, keep only the N newest `pre-restore-*` copies (the one just
    /// made counts). `None`: keep them all. Never applied while an earlier restore's re-apply marker is still there.
    pub keep: Option<usize>,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UnitPlan {
    pub target: String,
    pub kind: Kind,
    /// `replace` (a live tree exists and is moved to the pre-restore tree), `create`, or `merge` (the tombstone
    /// registry: what is missing is added).
    pub action: &'static str,
}

#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RestoreReport {
    pub archive: String,
    pub dry_run: bool,
    pub applied: bool,
    pub units: Vec<UnitPlan>,
    /// Known units absent at backup time that exist now: moved to the pre-restore tree.
    pub removed: Vec<String>,
    pub pre_restore: Option<String>,
    pub created_at_ms: u64,
    pub archive_harness: String,
    pub current_harness: String,
    pub store_schema: Option<String>,
    /// Guidance for CLI stderr only; the JSON result shape remains unchanged (owner SH2 ruling).
    #[serde(skip)]
    pub redacted_config_keys: Vec<String>,
    /// Nobody here knows what was forgotten: [`NOTHING_ON_RECORD`]. For CLI stderr only, as above.
    #[serde(skip)]
    pub nothing_on_record: bool,
    /// `--keep` notes for CLI stderr only (retention skipped, or a copy that could not be removed); never in the JSON.
    #[serde(skip)]
    pub retention_warnings: Vec<String>,
    /// What this archive does not have or what will not last (`media::notices`), for CLI stderr only, as above.
    #[serde(skip)]
    pub notices: Vec<String>,
    /// The secrets the configuration in the archive uses, by name, with the setting. For CLI stderr only, as above.
    #[serde(skip)]
    pub secret_names: Vec<(String, String)>,
    /// There are agents, which speak to somebody through a sign-in. For CLI stderr only, as above.
    #[serde(skip)]
    pub agents: bool,
    /// There are approvals or permissions, which only the old computer's keys prove. For CLI stderr only, as above.
    #[serde(skip)]
    pub approvals: bool,
    /// What of the archive does not run here before somebody allows it. For CLI stderr only, as above.
    #[serde(skip)]
    pub allowed: approved::Report,
    /// The `--keep` of this run, for the human text only.
    #[serde(skip)]
    pub keep: Option<usize>,
}

fn live(home: &Path, target: &str) -> PathBuf {
    target.split('/').fold(home.to_path_buf(), |p, s| p.join(s))
}

fn exists(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

pub fn plan(manifest: &Manifest, home: &Path) -> (Vec<UnitPlan>, Vec<String>) {
    let units = manifest
        .units
        .iter()
        .map(|u| UnitPlan {
            target: u.target.clone(),
            kind: u.kind,
            action: if u.archive == REGISTRY {
                "merge"
            } else if exists(&live(home, &u.target)) {
                "replace"
            } else {
                "create"
            },
        })
        .collect();
    let removed = manifest
        .absent
        .iter()
        .filter(|t| exists(&live(home, t)))
        .cloned()
        .collect();
    (units, removed)
}

/// Refuses while a supervisor or a core answers for this home (`E_LOCKED reason=core-running`).
pub fn ensure_quiescent(layout: &Layout) -> Result<(), BackupError> {
    if crate::commands::daemon::supervisor_answers(layout) {
        return Err(BackupError::new(
            "core-running",
            "a supervisor answers for this home; stop it first (plur1bus daemon stop) and start no core until the restore has finished",
        ));
    }
    let probe =
        crate::supervisor::adopt::probe_core(layout, crate::supervisor::adopt::PROBE_TIMEOUT);
    if !matches!(probe, crate::supervisor::adopt::Probe::Absent) {
        return Err(BackupError::new(
            "core-running",
            "a core answers for this home; stop it first (plur1bus daemon stop, or end the `core run` process) and start no core until the restore has finished",
        ));
    }
    drop(hold_legacy_lock(layout)?);
    Ok(())
}

/// Phase 4 (P4-10 security review M3): behind the Rust front door the TypeScript core runs as `core-legacy` and holds
/// `run/core-legacy.lock` for its whole life. When the front door dies abruptly, nothing answers on the core's address any
/// more while that legacy core may still be stopping and writing the stores, so the probes above see no core. Its lock
/// is taken here without waiting and held for the restore (`core-running` while it is held). A legacy core creates the
/// file before it opens a store and it is never removed, so where it does not exist no legacy core ever got that far:
/// nothing to take, and a refused restore leaves the home byte for byte as it was. The restore takes no other lock, so
/// the order every holder follows (`state/core.lock`, then `run/core-legacy.lock`) cannot deadlock with it. It also means
/// that on a home without the file a core started after these checks is not excluded (docs/phase4/defects.md P4D-5,
/// re-review M-a): the help and the refusals tell the operator to keep the core stopped until the restore has finished.
pub(super) fn hold_legacy_lock(
    layout: &Layout,
) -> Result<Option<plur1bus_audit::lock::CoreLock>, BackupError> {
    let path = layout.run().join("core-legacy.lock");
    if path.symlink_metadata().is_err() {
        return Ok(None);
    }
    match plur1bus_audit::lock::CoreLock::try_acquire(&path) {
        Ok(Some(lock)) => Ok(Some(lock)),
        Ok(None) => Err(BackupError::new(
            "core-running",
            "a legacy core behind a stopped front door still holds run/core-legacy.lock; wait until it has stopped, and start no core until the restore has finished",
        )),
        Err(e) => Err(BackupError::new(
            "core-running",
            format!("run/core-legacy.lock cannot be checked ({e}); refusing to restore"),
        )),
    }
}

/// Test seam: `hold:<at>` in `fail_at` writes the checkpoint file (atomically) and parks until the process is killed.
/// Inert unless `PLUR1BUS_ALLOW_TEST_INTERNALS=1` and `PLUR1BUS_TEST_BACKUP_HOLD_FILE` are both set.
fn hold_point(opts: &RestoreOpts, at: &str) {
    let Some(want) = opts
        .fail_at
        .as_deref()
        .and_then(|s| s.strip_prefix("hold:"))
    else {
        return;
    };
    if want != at || std::env::var("PLUR1BUS_ALLOW_TEST_INTERNALS").as_deref() != Ok("1") {
        return;
    }
    let Some(file) = std::env::var_os("PLUR1BUS_TEST_BACKUP_HOLD_FILE").map(PathBuf::from) else {
        return;
    };
    let tmp = file.with_extension("tmp");
    if fs::write(&tmp, at)
        .and_then(|()| fs::rename(&tmp, &file))
        .is_err()
    {
        return;
    }
    loop {
        std::thread::park();
    }
}

fn fail_point(opts: &RestoreOpts, at: &str) -> Result<(), BackupError> {
    hold_point(opts, at);
    if opts.fail_at.as_deref() == Some(at) {
        return Err(BackupError::new(
            "restore-failed",
            format!("injected failure at {at}"),
        ));
    }
    Ok(())
}

#[cfg(unix)]
fn set_mode(p: &Path, recorded: Option<u32>) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    // Never wider than the owner: a restore only keeps the owner's bits, so a 0644 file comes back 0600.
    let mode = recorded.map_or(0o600, |m| (m & 0o700) | 0o600);
    fs::set_permissions(p, fs::Permissions::from_mode(mode))
}
#[cfg(not(unix))]
fn set_mode(_: &Path, _: Option<u32>) -> io::Result<()> {
    Ok(())
}

/// `left_out` are the paths this file system cannot have. More of them can show up on the way.
fn extract(
    archive: &Path,
    staging: &Path,
    opts: &RestoreOpts,
    left_out: &mut BTreeSet<String>,
) -> Result<Manifest, BackupError> {
    let mut written = 0usize;
    let manifest = visit(archive, &mut |f, r| {
        if is_left_out(&f.path) {
            // visit drains and hashes even an omitted payload. A damaged legacy cache must
            // still fail verification, but its database and sidecars never become live state.
            return Ok(());
        }
        if left_out.contains(&f.path) {
            return Ok(());
        }
        let data = Path::new(&f.path).starts_with(EXT_DATA);
        let dest = live(staging, &f.path);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        // Everything here is new. What is there already has another spelling of the same name, and stays.
        let mut w = match plur1bus_audit::create_new_private(&dest) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && data => {
                left_out.insert(f.path.clone());
                return Ok(());
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                return Err(BackupError::new(
                    "restore-failed",
                    format!(
                        "{:?} and another file of the archive have the same name on this computer; nothing was changed",
                        f.path
                    ),
                ));
            }
            other => other?,
        };
        io::copy(r, &mut w)?;
        w.sync_all()?;
        drop(w);
        // Data are no programs, whatever an archive says.
        set_mode(&dest, f.mode.filter(|_| !data))?;
        written += 1;
        if written == 1 {
            fail_point(opts, "extract")?;
        }
        Ok(())
    })?;
    for u in manifest.units.iter().filter(|u| u.kind == Kind::Dir) {
        fs::create_dir_all(live(staging, &u.archive))?;
    }
    for d in &manifest.dirs {
        if !is_left_out(d) && !left_out.contains(d) {
            fs::create_dir_all(live(staging, d))?;
        }
    }
    private_dirs(staging)?;
    Ok(manifest)
}

/// Directories this restore created are private to the user (0700 on unix; Windows inherits the home's ACL).
#[cfg(unix)]
fn private_dirs(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    for e in fs::read_dir(dir)? {
        let e = e?;
        if e.file_type()?.is_dir() {
            private_dirs(&e.path())?;
        }
    }
    Ok(())
}
#[cfg(not(unix))]
fn private_dirs(_: &Path) -> io::Result<()> {
    Ok(())
}

/// Writes [`REAPPLY_MARKER`] (private, fsynced) and returns whether this call created it. A marker that is already there
/// belongs to an earlier restore whose re-apply is still owed: it is kept as it is and a roll-back of this restore must
/// not remove it.
fn write_reapply_marker(home: &Path) -> io::Result<bool> {
    fn create(path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let body = serde_json::json!({ "schema": REAPPLY_MARKER_SCHEMA, "restoredAtMs": now_ms() });
        let mut w = crate::audit::create_private(path, true)?;
        io::Write::write_all(&mut w, body.to_string().as_bytes())?;
        w.sync_all()
    }
    let path = live(home, REAPPLY_MARKER);
    if exists(&path) {
        return Ok(false);
    }
    if let Err(e) = create(&path) {
        let _ = fs::remove_file(&path); // never leave half a marker behind a refused restore
        return Err(e);
    }
    Ok(true)
}

/// One completed step of the swap, kept to undo it.
struct Done {
    live: PathBuf,
    moved_to: Option<PathBuf>,
    placed: bool,
}

/// `create_dir_all`, with every directory it creates private to the user (0700 on unix, whatever the umask; Windows inherits
/// the home's ACL). The pre-restore tree holds the replaced live state: `config.json`, the API accounts database.
pub(super) fn create_private_dirs(dir: &Path) -> io::Result<()> {
    let mut b = fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    b.create(dir)
}

fn move_aside(home: &Path, pre: &Path, target: &str) -> io::Result<Option<PathBuf>> {
    let from = live(home, target);
    if !exists(&from) {
        return Ok(None);
    }
    let to = live(pre, target);
    if let Some(p) = to.parent() {
        create_private_dirs(p)?;
    }
    fs::rename(&from, &to)?;
    Ok(Some(to))
}

fn swap(
    home: &Path,
    staging: &Path,
    pre: &Path,
    manifest: &Manifest,
    opts: &RestoreOpts,
    done: &mut Vec<Done>,
) -> Result<(), BackupError> {
    for (i, u) in manifest.units.iter().enumerate() {
        if u.archive == REGISTRY {
            continue; // added to before, never swapped
        }
        let target = live(home, &u.target);
        let moved_to = move_aside(home, pre, &u.target)?;
        let unit_idx = done.len();
        done.push(Done {
            live: target.clone(),
            moved_to,
            placed: false,
        });
        // A `-wal`/`-shm`/`-journal` left next to a database that is being replaced belongs to the OLD file: SQLite
        // could replay it onto the restored one. It goes aside with the old tree (and comes back on a roll-back).
        if u.kind == Kind::File && is_sqlite_name(&u.target) {
            for sfx in SQLITE_SIDECARS {
                let side = format!("{}{sfx}", u.target);
                if let Some(to) = move_aside(home, pre, &side)? {
                    done.push(Done {
                        live: live(home, &side),
                        moved_to: Some(to),
                        placed: false,
                    });
                }
            }
        }
        fail_point(opts, &format!("swap:{i}"))?;
        if let Some(p) = target.parent() {
            fs::create_dir_all(p)?;
        }
        fs::rename(live(staging, &u.archive), &target)?;
        done[unit_idx].placed = true;
        fail_point(opts, &format!("swap-after:{i}"))?;
    }
    for (j, a) in manifest.absent.iter().enumerate() {
        let moved_to = move_aside(home, pre, a)?;
        if moved_to.is_some() {
            done.push(Done {
                live: live(home, a),
                moved_to,
                placed: false,
            });
        }
        hold_point(opts, &format!("absent:{j}"));
    }
    Ok(())
}

/// [`roll_back`], and then the registries as they were. If anything of the archive has to stay, what was added to them
/// stays as well: it names what is forgotten in there.
fn take_back(done: Vec<Done>, rejected: &Path, forgotten: &mut Merge) -> Result<(), String> {
    roll_back(done, rejected)?;
    forgotten.undo().map_err(|e| format!("tombstones: {e}"))
}

/// Puts every swapped unit back, newest first. `Err` carries what could not be undone.
fn roll_back(done: Vec<Done>, rejected: &Path) -> Result<(), String> {
    let mut problems = Vec::new();
    for (n, d) in done.into_iter().enumerate().rev() {
        if d.placed {
            let away = rejected.join(n.to_string());
            let r = fs::create_dir_all(rejected).and_then(|_| fs::rename(&d.live, &away));
            if let Err(e) = r {
                problems.push(format!("{}: {e}", d.live.display()));
                continue;
            }
        }
        if let Some(from) = d.moved_to {
            if let Err(e) = fs::rename(&from, &d.live) {
                problems.push(format!("{} -> {}: {e}", from.display(), d.live.display()));
            }
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("; "))
    }
}

pub fn restore(
    layout: &Layout,
    archive: &Path,
    opts: &RestoreOpts,
) -> Result<RestoreReport, BackupError> {
    let home = &layout.home;
    let Contents {
        mut manifest,
        config,
        extensions,
    } = verify_and_read(archive)?;
    // `create` makes no archive with such a file. What could not be read here could not be switched off either.
    let configured = manifest.files.iter().any(|f| f.path == "config.json");
    if configured && !config.as_ref().is_some_and(serde_json::Value::is_object) {
        return Err(BackupError::new(
            "config-unreadable",
            "config.json in the archive is not a readable configuration, so nothing was restored",
        ));
    }
    let on_record = super::tombstones::check(home, &manifest.store_target)?;
    let (units, removed) = plan(&manifest, home);
    let archived = config.clone().filter(|_| opts.dry_run);
    let mut report = RestoreReport {
        archive: archive.display().to_string(),
        dry_run: opts.dry_run,
        applied: false,
        units,
        removed,
        pre_restore: None,
        created_at_ms: manifest.created_at_ms,
        archive_harness: manifest.harness.version.clone(),
        current_harness: env!("CARGO_PKG_VERSION").to_string(),
        store_schema: manifest.engine.store_schema.clone(),
        redacted_config_keys: redacted_config_keys(&manifest.secrets.note)?,
        nothing_on_record: !on_record && !manifest.has_registry(),
        retention_warnings: Vec::new(),
        notices: [
            super::media::notices(&manifest, now_ms()),
            ext_data::notices(&manifest),
        ]
        .concat(),
        agents: config.as_ref().is_some_and(|config| {
            let agents = config["agents"].as_object();
            agents.is_some_and(|agents| !agents.is_empty())
        }),
        secret_names: config.map_or_else(Vec::new, |config| {
            super::after::secret_names(layout, &config)
        }),
        approvals: true,
        allowed: approved::Report::default(),
        keep: opts.keep,
    };
    let paths = manifest.files.iter().map(|file| &file.path);
    let paths = paths.chain(&manifest.dirs).map(String::as_str);
    let mut left_out = ext_data::impossible(paths, ext_data::Names::at(home));
    let files_of = |left_out: &BTreeSet<String>| -> BTreeSet<String> {
        let files = manifest.files.iter().map(|file| file.path.clone());
        files.filter(|path| left_out.contains(path)).collect()
    };
    if opts.dry_run {
        report
            .notices
            .extend(ext_data::left_behind(&files_of(&left_out)));
        let incoming = Incoming::listed(&manifest, extensions.as_deref(), archived);
        let decision = approved::decide(layout, incoming);
        if let Some(config) = &decision.config {
            report.secret_names = super::after::secret_names(layout, config);
        }
        report.allowed = decision.report;
        approved::settle_keys(
            layout,
            &mut report.redacted_config_keys,
            &mut report.allowed,
        );
        return Ok(report);
    }
    if !opts.force {
        ensure_quiescent(layout)?;
    }
    // Keep all writer fences through extraction, swapping and any rollback. A one-time
    // socket probe cannot exclude a core/import/engine starting immediately afterwards.
    let _writers = super::writer_guard::WriterGuard::acquire(layout)?;
    if !opts.force {
        ensure_quiescent(layout)?;
    }
    // Held until the restore returns: no legacy core that outlived its front door writes the units being swapped.
    let _legacy = hold_legacy_lock(layout)?;

    // Everything is unpacked beside the live state before anything is swapped, and what is replaced only changes its name.
    let need = manifest
        .files
        .iter()
        .filter(|f| !is_left_out(&f.path))
        .fold(0_u64, |sum, f| sum.saturating_add(f.bytes));
    super::space::require(home, need, "Make room and repeat the restore")?;

    let id = format!("{}-{}", utc_stamp(now_ms()), short_id());
    let staging = home.join(format!(".restore-{id}"));
    // `backups/` holds the replaced state below: private, like `create` makes it (it may not exist yet, or have been made
    // under the umask by an older restore).
    let pre = ensure_backups_dir(layout)?.join(format!("pre-restore-{id}"));
    create_private_dirs(&staging)?;
    let mut cleanup = Cleanup(staging.clone());
    extract(archive, &staging, opts, &mut left_out)?;
    report
        .notices
        .extend(ext_data::left_behind(&files_of(&left_out)));
    let opened = super::redact::open_staged_config(&staging)?;
    // A webhook secret `create` redacted gets a fresh value here, never the placeholder the archive carries.
    super::redact::refill_staged_config(&staging)?;
    // The last word about the unpacked files: what may run is decided here, not in the archive.
    let decision = approved::apply(layout, &staging, &mut manifest)?;
    if let Some(config) = &decision.config {
        report.secret_names = super::after::secret_names(layout, config);
    }
    let mut allowed = decision.report;
    // Under the fences: nobody adds to the live registries any more.
    let mut forgotten = super::tombstones::merge(home, &manifest.store_target, &staging)?;

    // Before the first swap: a restore that dies half-way must not leave swapped rows without the marker. Nothing in the
    // home has changed yet, so a failure here is a plain refusal (the marker is the only thing it may have created).
    let marker_created = write_reapply_marker(home)?;
    hold_point(opts, "marker");
    let mut done = Vec::new();
    let swapped = forgotten
        .write()
        .map_err(BackupError::from)
        .and_then(|()| fail_point(opts, "forgotten"))
        .and_then(|()| swap(home, &staging, &pre, &manifest, opts, &mut done));
    if let Err(e) = swapped {
        return match take_back(done, &staging.join(".rejected"), &mut forgotten) {
            Ok(()) => {
                if marker_created {
                    let _ = fs::remove_file(live(home, REAPPLY_MARKER));
                }
                let _ = fs::remove_dir_all(&pre);
                Err(BackupError::new(
                    "restore-failed",
                    format!("{}; the previous state was put back untouched", e.detail),
                ))
            }
            Err(left) => {
                // Keep the staging and pre-restore trees: they hold the only copies of whatever could not be put back.
                // The marker stays too: the store may be the restored one, and the re-apply is idempotent.
                cleanup.0 = PathBuf::new(); // disarm: removing "" is a no-op
                Err(BackupError::new(
                    "restore-failed",
                    format!(
                        "{}; rolling back failed ({left}); the replaced state is in {} and {}",
                        e.detail,
                        pre.display(),
                        staging.display()
                    ),
                ))
            }
        };
    }
    hold_point(opts, "done");
    report.applied = true;
    report.redacted_config_keys.extend(opened);
    report.redacted_config_keys.sort_unstable();
    report.redacted_config_keys.dedup();
    approved::settle_keys(layout, &mut report.redacted_config_keys, &mut allowed);
    report.allowed = allowed;
    report.approvals = super::after::has_approvals(home);
    report.pre_restore = pre.exists().then(|| pre.display().to_string());
    if let Some(keep) = opts.keep {
        // Only after a swap that went through, under the fences. "A re-apply is still owed" is the marker existing before
        // this restore wrote it: an earlier restore's copies are the only way back until the core has re-applied.
        if marker_created {
            let current = format!("pre-restore-{id}");
            let backups = super::create::backups_dir(layout);
            report.retention_warnings =
                super::retention::purge_pre_restore(&backups, keep, &current);
        } else {
            report.retention_warnings.push(
                "--keep: no pre-restore copy was deleted: an earlier restore is not finished (state/.restore-reapply-tombstones is still there: the tombstone re-apply is still owed); the older copies stay"
                    .to_string(),
            );
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::super::archive::verify;
    use super::super::create::{self, CreateOpts, SnapFile};
    use super::*;
    use std::collections::BTreeMap;

    fn account_archive(root: &Path, opts: CreateOpts, accounts: Option<&[u8]>) -> PathBuf {
        let source = Layout::new(root.join("src"));
        let mut snapshot = create::testkit::staged(&source, b"BACKED-UP-DB", false);
        if let Some(bytes) = accounts {
            let path = snapshot.dir.join("sqlite/api/accounts.db");
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, bytes).unwrap();
            let (sha256, bytes) = super::super::archive::hash_file(&path).unwrap();
            snapshot.files.push(SnapFile {
                path: "sqlite/api/accounts.db".into(),
                bytes,
                sha256,
            });
        }
        let archive = root.join("accounts.tar.gz");
        create::create_with_opts(&source, &archive, &snapshot, opts).unwrap();
        assert!(
            !snapshot.dir.exists(),
            "private Core staging is cleaned after selection"
        );
        archive
    }

    fn live_api_state(destination: &Layout) -> BTreeMap<String, Vec<u8>> {
        let mut state = BTreeMap::new();
        for name in [
            "accounts.db",
            "accounts.db-wal",
            "accounts.db-shm",
            "accounts.db-journal",
            "neighbor.json",
        ] {
            let relative = format!("state/api/{name}");
            let path = destination.home.join(&relative);
            let bytes = uuid::Uuid::new_v4().to_string().into_bytes();
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, &bytes).unwrap();
            state.insert(relative, bytes);
        }
        fs::write(destination.state().join("budget.sqlite"), b"LIVE-DB").unwrap();
        state
    }

    fn assert_api_state(destination: &Layout, expected: &BTreeMap<String, Vec<u8>>) {
        for (relative, bytes) in expected {
            assert_eq!(
                fs::read(destination.home.join(relative)).unwrap(),
                *bytes,
                "{relative}"
            );
        }
    }

    #[test]
    fn default_account_omission_preserves_live_api_bytes_and_produces_no_account_restore_action() {
        let root = tempfile::tempdir().unwrap();
        let incoming = uuid::Uuid::new_v4();
        let archive = account_archive(
            root.path(),
            CreateOpts::default(),
            Some(incoming.as_bytes()),
        );
        let destination = Layout::new(root.path().join("dst"));
        let before = live_api_state(&destination);
        let dry = restore(
            &destination,
            &archive,
            &RestoreOpts {
                force: false,
                dry_run: true,
                fail_at: None,
                keep: None,
            },
        )
        .unwrap();
        assert!(!dry.applied && dry.pre_restore.is_none());
        assert!(dry
            .units
            .iter()
            .all(|unit| !unit.target.starts_with("state/api/")));
        assert!(dry
            .removed
            .iter()
            .all(|target| !target.starts_with("state/api/")));
        assert_api_state(&destination, &before);
        assert_eq!(
            fs::read(destination.state().join("budget.sqlite")).unwrap(),
            b"LIVE-DB"
        );
        assert!(!destination.home.join("backups").exists());
        let applied = apply(&destination, &archive, None).unwrap();
        assert_api_state(&destination, &before);
        assert_eq!(
            fs::read(destination.state().join("budget.sqlite")).unwrap(),
            b"BACKED-UP-DB"
        );
        let pre = PathBuf::from(
            applied
                .pre_restore
                .expect("the selected budget DB was displaced"),
        );
        assert_eq!(
            fs::read(pre.join("state/budget.sqlite")).unwrap(),
            b"LIVE-DB"
        );
        assert!(
            !pre.join("state/api").exists(),
            "default omission must not move API files aside"
        );
    }

    #[test]
    fn missing_source_accounts_preserve_destination_for_both_creation_policies() {
        for include_api_accounts in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let archive = account_archive(
                root.path(),
                CreateOpts {
                    include_api_accounts,
                    ..CreateOpts::default()
                },
                None,
            );
            let manifest = verify(&archive).unwrap();
            assert!(manifest
                .units
                .iter()
                .all(|unit| unit.target != "state/api/accounts.db"));
            assert!(manifest
                .absent
                .iter()
                .all(|target| target != "state/api/accounts.db"));
            let destination = Layout::new(root.path().join("dst"));
            let before = live_api_state(&destination);
            let report = apply(&destination, &archive, None).unwrap();
            assert!(report.applied);
            assert_api_state(&destination, &before);
            assert!(report
                .units
                .iter()
                .all(|unit| !unit.target.starts_with("state/api/")));
            let pre = PathBuf::from(
                report
                    .pre_restore
                    .expect("the selected budget DB was displaced"),
            );
            assert!(!pre.join("state/api").exists());
        }
    }

    #[test]
    fn opted_in_accounts_replace_the_database_and_keep_displaced_sidecars_for_recovery() {
        let root = tempfile::tempdir().unwrap();
        let incoming = uuid::Uuid::new_v4().to_string().into_bytes();
        let archive = account_archive(
            root.path(),
            CreateOpts {
                include_api_accounts: true,
                ..CreateOpts::default()
            },
            Some(&incoming),
        );
        let destination = Layout::new(root.path().join("dst"));
        let before = live_api_state(&destination);
        let report = apply(&destination, &archive, None).unwrap();
        assert_eq!(
            fs::read(destination.home.join("state/api/accounts.db")).unwrap(),
            incoming
        );
        let pre = PathBuf::from(report.pre_restore.expect("old account bytes are retained"));
        for (relative, bytes) in before {
            if relative.ends_with("neighbor.json") {
                assert_eq!(fs::read(destination.home.join(&relative)).unwrap(), bytes);
                assert!(!pre.join(relative).exists());
            } else {
                assert_eq!(fs::read(pre.join(&relative)).unwrap(), bytes, "{relative}");
                if relative != "state/api/accounts.db" {
                    assert!(!destination.home.join(relative).exists());
                }
            }
        }
    }

    #[test]
    fn opted_in_account_rollback_restores_all_old_api_bytes_before_and_after_placement() {
        let root = tempfile::tempdir().unwrap();
        let incoming = uuid::Uuid::new_v4();
        let archive = account_archive(
            root.path(),
            CreateOpts {
                include_api_accounts: true,
                ..CreateOpts::default()
            },
            Some(incoming.as_bytes()),
        );
        let manifest = verify(&archive).unwrap();
        let index = manifest
            .units
            .iter()
            .position(|unit| unit.target == "state/api/accounts.db")
            .unwrap();
        let destination = Layout::new(root.path().join("dst"));
        let before = live_api_state(&destination);
        for phase in ["swap", "swap-after"] {
            let point = format!("{phase}:{index}");
            let error = apply(&destination, &archive, Some(&point)).unwrap_err();
            assert_eq!(error.reason, "restore-failed", "{point}");
            assert_api_state(&destination, &before);
            assert_eq!(
                fs::read(destination.state().join("budget.sqlite")).unwrap(),
                b"LIVE-DB"
            );
            assert!(!destination
                .state()
                .join(".restore-reapply-tombstones")
                .exists());
            assert_eq!(
                fs::read_dir(destination.home.join("backups"))
                    .unwrap()
                    .count(),
                0
            );
        }
    }

    fn archive_of_a_fresh_home(d: &Path) -> (PathBuf, Layout) {
        use super::super::create::{create, testkit};
        let src = Layout::new(d.join("src"));
        let snap = testkit::staged(&src, b"BACKED-UP-DB", false);
        let out = d.join("backup.tar.gz");
        create(&src, &out, &snap).expect("create on a fresh home");
        // The target: a live database that is still in WAL use (a crash left its sidecars behind).
        let dst = Layout::new(d.join("dst"));
        fs::create_dir_all(dst.state()).unwrap();
        for (n, c) in [
            ("budget.sqlite", "LIVE-DB"),
            ("budget.sqlite-wal", "STALE-WAL"),
            ("budget.sqlite-shm", "STALE-SHM"),
        ] {
            fs::write(dst.state().join(n), c).unwrap();
        }
        (out, dst)
    }

    #[test]
    fn a_restore_sets_stale_sqlite_sidecars_aside_so_they_cannot_be_replayed_onto_the_restored_database(
    ) {
        let d = tempfile::tempdir().unwrap();
        let (out, dst) = archive_of_a_fresh_home(d.path());
        let report = restore(
            &dst,
            &out,
            &RestoreOpts {
                force: false,
                dry_run: false,
                fail_at: None,
                keep: None,
            },
        )
        .unwrap();
        assert!(report.applied);
        let st = dst.state();
        assert_eq!(fs::read(st.join("budget.sqlite")).unwrap(), b"BACKED-UP-DB");
        assert!(!exists(&st.join("budget.sqlite-wal")) && !exists(&st.join("budget.sqlite-shm")));
        let pre = PathBuf::from(report.pre_restore.expect("the replaced state is kept"));
        assert_eq!(
            fs::read(pre.join("state/budget.sqlite")).unwrap(),
            b"LIVE-DB"
        );
        assert_eq!(
            fs::read(pre.join("state/budget.sqlite-wal")).unwrap(),
            b"STALE-WAL"
        );
        assert_eq!(
            fs::read(pre.join("state/budget.sqlite-shm")).unwrap(),
            b"STALE-SHM"
        );
    }

    #[test]
    fn a_failed_restore_puts_the_database_and_its_sidecars_back_untouched() {
        let d = tempfile::tempdir().unwrap();
        let (out, dst) = archive_of_a_fresh_home(d.path());
        for at in ["swap:1", "swap-after:1"] {
            let err = restore(
                &dst,
                &out,
                &RestoreOpts {
                    force: false,
                    dry_run: false,
                    fail_at: Some(at.into()),
                    keep: None,
                },
            )
            .unwrap_err();
            assert_eq!(err.reason, "restore-failed", "{at}");
            let st = dst.state();
            for (n, c) in [
                ("budget.sqlite", "LIVE-DB"),
                ("budget.sqlite-wal", "STALE-WAL"),
                ("budget.sqlite-shm", "STALE-SHM"),
            ] {
                assert_eq!(fs::read_to_string(st.join(n)).unwrap(), c, "{at}: {n}");
            }
        }
    }

    const REGISTRY_LINE: &str =
        "{\"schemaVersion\":1,\"status\":\"committed\",\"agentId\":\"bernd\",\"scope\":\"agent-private\",\"memoryId\":\"00000001-0000-4000-8000-000000000001\",\"contentFingerprint\":\"0000000000000000000000000000000000000000000000000000000000000000\"}\n";

    /// A live tombstone registry next to the store, as the engine keeps it (`state/_tombstones/<agent>.jsonl`).
    fn with_registry(dst: &Layout) -> PathBuf {
        let dir = dst.state().join("_tombstones");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("bernd.jsonl"), REGISTRY_LINE).unwrap();
        dir
    }

    fn apply(
        dst: &Layout,
        out: &Path,
        fail_at: Option<&str>,
    ) -> Result<RestoreReport, BackupError> {
        restore(
            dst,
            out,
            &RestoreOpts {
                force: false,
                dry_run: false,
                fail_at: fail_at.map(String::from),
                keep: None,
            },
        )
    }

    /// The engine refuses an agent whose note and key file contradict each other, so a restore must bring both back
    /// from the archive and leave neither of the replaced store behind.
    #[test]
    fn a_restore_brings_back_the_key_file_and_its_notes_together() {
        const KEYS: &str = "control/workspace-keys.json";
        const NOTE: &str = "_workspace-keys/bernd.json";
        const LATER_NOTE: &str = "_workspace-keys/clara.json";
        let d = tempfile::tempdir().unwrap();
        let src = Layout::new(d.path().join("src"));
        let mut snapshot = create::testkit::staged(&src, b"BACKED-UP-DB", false);
        for (name, contents) in [(KEYS, "archived keys"), (NOTE, "archived note")] {
            let path = snapshot.dir.join("store").join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, contents).unwrap();
            let (sha256, bytes) = super::super::archive::hash_file(&path).unwrap();
            snapshot.files.push(SnapFile {
                path: format!("store/{name}"),
                bytes,
                sha256,
            });
        }
        let out = d.path().join("backup.tar.gz");
        create::create(&src, &out, &snapshot).unwrap();

        let dst = Layout::new(d.path().join("dst"));
        let store = dst.state().join("lancedb");
        for (name, contents) in [
            (KEYS, "live keys"),
            (NOTE, "live note"),
            (LATER_NOTE, "live note"),
        ] {
            let path = store.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, contents).unwrap();
        }
        let report = apply(&dst, &out, None).unwrap();
        assert!(report.applied);

        for (name, contents) in [(KEYS, "archived keys"), (NOTE, "archived note")] {
            let path = store.join(name);
            assert_eq!(fs::read_to_string(&path).unwrap(), contents, "{name}");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o600, "{name}");
            }
        }
        assert!(
            !exists(&store.join(LATER_NOTE)),
            "a note without its entry would refuse the agent"
        );
    }

    /// The proof counts the records beside the store (`docs/engine-stores.md`, "Taken over deletions"). An archive
    /// brings both, also the record of a move that hides nothing, and the verdicts with them.
    #[test]
    fn a_restore_brings_back_what_a_move_from_a_plugin_took_over() {
        const PROOF: &str = "control/imported-deletions.json";
        const VERDICTS: &str = "_sensitivity/verdicts.jsonl";
        let line = |id: &str, status: &str| {
            let mut row: serde_json::Value = serde_json::from_str(REGISTRY_LINE).unwrap();
            row["tombstoneId"] = id.into();
            row["status"] = status.into();
            row["adopted"] = 1.into();
            format!("{row}\n")
        };
        let taken = format!("{}{}", line("receipt", "failed"), line("one", "committed"));
        let d = tempfile::tempdir().unwrap();
        let src = Layout::new(d.path().join("src"));
        let mut snapshot = create::testkit::staged(&src, b"BACKED-UP-DB", false);
        for (name, contents) in [(PROOF, "the proof"), (VERDICTS, "the verdicts")] {
            let path = snapshot.dir.join("store").join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, contents).unwrap();
            let (sha256, bytes) = super::super::archive::hash_file(&path).unwrap();
            snapshot.files.push(SnapFile {
                path: format!("store/{name}"),
                bytes,
                sha256,
            });
        }
        fs::write(with_registry(&src).join("bernd.jsonl"), &taken).unwrap();
        let out = d.path().join("backup.tar.gz");
        create::create(&src, &out, &snapshot).unwrap();
        // Into an empty home, and into one with a record of its own.
        for own in [false, true] {
            let dst = Layout::new(d.path().join(format!("dst-{own}")));
            if own {
                with_registry(&dst);
            }
            assert!(apply(&dst, &out, None).unwrap().applied);
            let store = dst.state().join("lancedb");
            for (name, contents) in [(PROOF, "the proof"), (VERDICTS, "the verdicts")] {
                assert_eq!(fs::read_to_string(store.join(name)).unwrap(), contents);
            }
            let kept = fs::read_to_string(dst.state().join("_tombstones/bernd.jsonl")).unwrap();
            let before = if own { REGISTRY_LINE } else { "" };
            assert_eq!(kept, format!("{before}{taken}"));
        }
    }

    #[test]
    fn a_restore_keeps_the_tombstone_registry_and_leaves_the_reapply_marker() {
        let d = tempfile::tempdir().unwrap();
        let (out, dst) = archive_of_a_fresh_home(d.path());
        let registry = with_registry(&dst);
        let report = apply(&dst, &out, None).unwrap();
        assert!(report.applied);
        // The registry is neither replaced nor moved aside, so what was forgotten stays on record.
        assert_eq!(
            fs::read_to_string(registry.join("bernd.jsonl")).unwrap(),
            REGISTRY_LINE
        );
        let marker = live(&dst.home, REAPPLY_MARKER);
        let body: serde_json::Value = serde_json::from_slice(&fs::read(&marker).unwrap()).unwrap();
        assert_eq!(body["schema"], REAPPLY_MARKER_SCHEMA);
        assert!(body["restoredAtMs"].as_u64().unwrap() > 0, "{body}");
        let pre = PathBuf::from(report.pre_restore.expect("the replaced state is kept"));
        assert!(!exists(&pre.join("state/_tombstones")));
        assert!(!exists(&pre.join(REAPPLY_MARKER)));
    }

    /// The private dream diary of one person of `bernd`, as the engine keeps it.
    const DIARY: &str = "state/dream-diaries/bernd/0f1e/DREAMS.md";

    fn write(home: &Layout, path: &str, text: &str) {
        let path = live(&home.home, path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fn read(home: &Path, path: &str) -> Option<String> {
        fs::read_to_string(live(home, path)).ok()
    }
    /// An archive of a home with these files.
    fn archive_with(d: &Path, files: &[(&str, &str)]) -> PathBuf {
        let src = Layout::new(d.join("src"));
        for (path, text) in files {
            write(&src, path, text);
        }
        let out = d.join("backup.tar.gz");
        create::create(&src, &out, &create::testkit::staged(&src, b"db", false)).unwrap();
        out
    }

    /// The diary moves to a new computer, and only the diary: what the engine keeps beside it while it writes is no
    /// part of it.
    #[test]
    fn a_backup_brings_the_private_dream_diary() {
        let d = tempfile::tempdir().unwrap();
        let (lock, staged) = (
            "state/dream-diaries/bernd/0f1e/.native-dream-diary.lock",
            "state/dream-diaries/bernd/0f1e/.job-1.tmp",
        );
        let out = archive_with(d.path(), &[(DIARY, "dreamt"), (lock, ""), (staged, "half")]);
        let dst = Layout::new(d.path().join("dst"));
        apply(&dst, &out, None).unwrap();
        assert_eq!(read(&dst.home, DIARY).as_deref(), Some("dreamt"));
        assert_eq!(
            (read(&dst.home, lock), read(&dst.home, staged)),
            (None, None)
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for path in [
                "state/dream-diaries",
                "state/dream-diaries/bernd/0f1e",
                DIARY,
            ] {
                let mode = fs::metadata(live(&dst.home, path)).unwrap().permissions();
                assert_eq!(mode.mode() & 0o077, 0, "{path}");
            }
        }
    }

    /// A diary that is there is replaced by that of the backup and kept beside it, like every other unit.
    #[test]
    fn the_replaced_diary_is_kept() {
        let d = tempfile::tempdir().unwrap();
        let out = archive_with(d.path(), &[(DIARY, "dreamt")]);
        let dst = Layout::new(d.path().join("dst"));
        write(&dst, DIARY, "dreamt later");
        let report = apply(&dst, &out, None).unwrap();
        assert_eq!(read(&dst.home, DIARY).as_deref(), Some("dreamt"));
        let pre = PathBuf::from(report.pre_restore.unwrap());
        assert_eq!(read(&pre, DIARY).as_deref(), Some("dreamt later"));
    }

    /// An archive without a diary says nothing about it. What is there stays there.
    #[test]
    fn an_archive_without_a_diary_leaves_the_one_that_is_there() {
        let d = tempfile::tempdir().unwrap();
        let out = archive_with(d.path(), &[("state/dream-diaries/bernd/0f1e/.x.tmp", "")]);
        let manifest = verify(&out).unwrap();
        assert!(!serde_json::to_string(&manifest)
            .unwrap()
            .contains("dream-diaries"));
        let dst = Layout::new(d.path().join("dst"));
        write(&dst, DIARY, "dreamt later");
        let report = apply(&dst, &out, None).unwrap();
        assert_eq!(read(&dst.home, DIARY).as_deref(), Some("dreamt later"));
        assert!(!report.removed.iter().any(|unit| unit.contains("dream")));
    }

    #[test]
    fn a_dry_run_and_a_failed_extraction_leave_no_marker() {
        let d = tempfile::tempdir().unwrap();
        let (out, dst) = archive_of_a_fresh_home(d.path());
        let marker = live(&dst.home, REAPPLY_MARKER);
        let report = restore(
            &dst,
            &out,
            &RestoreOpts {
                force: false,
                dry_run: true,
                fail_at: None,
                keep: None,
            },
        )
        .unwrap();
        assert!(!report.applied);
        assert!(!exists(&marker), "a dry run changes nothing");
        assert_eq!(
            apply(&dst, &out, Some("extract")).unwrap_err().reason,
            "restore-failed"
        );
        assert!(!exists(&marker), "nothing was swapped, nothing is owed");
    }

    #[test]
    fn a_rolled_back_restore_removes_the_marker_it_wrote() {
        let d = tempfile::tempdir().unwrap();
        let (out, dst) = archive_of_a_fresh_home(d.path());
        let marker = live(&dst.home, REAPPLY_MARKER);
        for at in ["swap:0", "swap-after:0", "swap:1", "swap-after:1"] {
            assert_eq!(
                apply(&dst, &out, Some(at)).unwrap_err().reason,
                "restore-failed",
                "{at}"
            );
            assert!(
                !exists(&marker),
                "{at}: the old rows are back, nothing is owed"
            );
        }
    }

    #[test]
    fn a_marker_from_an_earlier_restore_is_kept_whatever_this_restore_does() {
        let d = tempfile::tempdir().unwrap();
        let (out, dst) = archive_of_a_fresh_home(d.path());
        let marker = live(&dst.home, REAPPLY_MARKER);
        fs::write(&marker, "earlier").unwrap();
        apply(&dst, &out, Some("swap:1")).unwrap_err();
        assert_eq!(
            fs::read_to_string(&marker).unwrap(),
            "earlier",
            "rolled back"
        );
        apply(&dst, &out, None).unwrap();
        assert_eq!(fs::read_to_string(&marker).unwrap(), "earlier", "applied");
    }

    #[cfg(unix)]
    #[test]
    fn backups_and_the_pre_restore_tree_are_private_to_the_user() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let (out, dst) = archive_of_a_fresh_home(d.path());
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        // A `backups/` that an older restore (or the user) left open is tightened, not trusted.
        let backups = dst.home.join("backups");
        fs::create_dir_all(&backups).unwrap();
        fs::set_permissions(&backups, fs::Permissions::from_mode(0o755)).unwrap();
        let report = restore(
            &dst,
            &out,
            &RestoreOpts {
                force: false,
                dry_run: false,
                fail_at: None,
                keep: None,
            },
        )
        .unwrap();
        let pre = PathBuf::from(report.pre_restore.expect("the replaced state is kept"));
        assert_eq!(mode(&backups), 0o700, "backups/");
        assert_eq!(mode(&pre), 0o700, "{}", pre.display());
        // Every directory the restore made below it (the replaced state includes config.json and the account database).
        fn dirs(p: &Path, out: &mut Vec<PathBuf>) {
            for e in fs::read_dir(p).unwrap() {
                let e = e.unwrap();
                if e.file_type().unwrap().is_dir() {
                    out.push(e.path());
                    dirs(&e.path(), out);
                }
            }
        }
        let mut below = Vec::new();
        dirs(&pre, &mut below);
        assert!(!below.is_empty(), "the replaced database sits in pre/state");
        for p in below {
            assert_eq!(mode(&p), 0o700, "{}", p.display());
        }
        // And nothing else of the restore is left behind readable: the staging tree is gone.
        assert!(!fs::read_dir(&dst.home).unwrap().any(|e| {
            e.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".restore-")
        }));
    }

    #[test]
    fn fail_points_fire_only_where_named() {
        let o = RestoreOpts {
            force: false,
            dry_run: false,
            fail_at: Some("swap:1".into()),
            keep: None,
        };
        assert!(fail_point(&o, "swap:0").is_ok());
        assert_eq!(
            fail_point(&o, "swap:1").unwrap_err().reason,
            "restore-failed"
        );
    }

    #[test]
    fn roll_back_puts_moved_and_placed_units_back() {
        let d = tempfile::tempdir().unwrap();
        let (home, pre, rej) = (
            d.path().join("home"),
            d.path().join("pre"),
            d.path().join("rej"),
        );
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&pre).unwrap();
        // unit a: old tree moved to pre, new tree placed; unit b: only moved aside.
        fs::create_dir_all(pre.join("a")).unwrap();
        fs::write(pre.join("a/old"), "old-a").unwrap();
        fs::create_dir_all(home.join("a")).unwrap();
        fs::write(home.join("a/new"), "new").unwrap();
        fs::write(pre.join("b"), "old-b").unwrap();
        let done = vec![
            Done {
                live: home.join("a"),
                moved_to: Some(pre.join("a")),
                placed: true,
            },
            Done {
                live: home.join("b"),
                moved_to: Some(pre.join("b")),
                placed: false,
            },
        ];
        roll_back(done, &rej).unwrap();
        assert_eq!(fs::read_to_string(home.join("a/old")).unwrap(), "old-a");
        assert!(!home.join("a/new").exists());
        assert_eq!(fs::read_to_string(home.join("b")).unwrap(), "old-b");
    }

    /// What was added to the registry goes only if everything of the archive is gone again.
    #[test]
    fn a_registry_is_taken_back_only_with_the_data() {
        for stuck in [true, false] {
            let d = tempfile::tempdir().unwrap();
            let (out, dst) = archive_of_a_fresh_home(d.path());
            let staging = d.path().join("staging");
            fs::create_dir_all(staging.join("tombstones")).unwrap();
            let theirs = REGISTRY_LINE.replace("00000001-", "00000002-");
            fs::write(staging.join("tombstones/bernd.jsonl"), &theirs).unwrap();
            let registry = with_registry(&dst).join("bernd.jsonl");
            let store = verify(&out).unwrap().store_target;
            let mut forgotten =
                super::super::tombstones::merge(&dst.home, &store, &staging).unwrap();
            forgotten.write().unwrap();
            let both = format!("{REGISTRY_LINE}{theirs}");
            assert_eq!(fs::read_to_string(&registry).unwrap(), both);
            fs::create_dir_all(live(&dst.home, "agents")).unwrap();
            let kept = d.path().join("pre");
            if !stuck {
                fs::create_dir_all(&kept).unwrap();
            }
            let done = vec![Done {
                live: live(&dst.home, "agents"),
                moved_to: Some(kept),
                placed: true,
            }];
            let back = take_back(done, &d.path().join("rejected"), &mut forgotten);
            assert_eq!(back.is_err(), stuck);
            let expected = if stuck { both.as_str() } else { REGISTRY_LINE };
            assert_eq!(fs::read_to_string(&registry).unwrap(), expected);
        }
    }
}
