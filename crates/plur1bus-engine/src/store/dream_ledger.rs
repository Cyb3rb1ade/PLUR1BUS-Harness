//! Native ownership of the ADR-009 ledger after the Core stops its legacy writer.

use std::{
    io::{ErrorKind, Read, Seek, SeekFrom},
    path::Path,
    sync::{Mutex, MutexGuard, TryLockError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use rusqlite::{
    params, params_from_iter, types::Value as SqlValue, Connection, OpenFlags, Transaction,
    TransactionBehavior,
};
use serde::Deserialize;
use serde_json::{json, Map, Value};

#[cfg(unix)]
use rusqlite::FileControl;

use crate::contract::{Cancel, EngineError, StoreError};

use super::{
    directory::{regular_file_identity, TrustedDirectory},
    paths::{secure_dir, secure_file},
};

mod candidates;
mod runs;
pub(crate) use runs::{transition, RunCall, RunTransition, RunTransitionResult};

const LEGACY: &str = "dreams.db";
const NATIVE: &str = "engine.sqlite";
const DDL: &str = include_str!("dream-ledger-v1.sql");
const AUXILIARY_DDL_MARKER: &str = "-- BEGIN NATIVE AUXILIARY OBJECTS";
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
const NATIVE_ACCESS_POLL: Duration = Duration::from_millis(5);
const OPEN: OpenFlags = OpenFlags::SQLITE_OPEN_NO_MUTEX.union(OpenFlags::SQLITE_OPEN_NOFOLLOW);
const MAX_LOG_UNITS: usize = 262_144;
const DIARY_NAME: &str = "DREAMS.md";
const MAX_DIARY_BYTES: usize = 262_144;

const TABLES: [(&str, &str); 3] = [
    ("dream_run", "run_id,agent_id,phase,job_id,partition,idempotency_key,trigger,scheduled_for,started_at,finished_at,outcome,reason,counts_json,tokens_in,tokens_out,cost_micros,log_path,error_json"),
    ("dream_schedule", "agent_id,phase,cron,timezone,enabled,stagger_offset_s,next_run_at,last_run_id,breaker_state,breaker_until,breaker_reason,importance_acc,captures_acc,capture_seq,last_capture_at"),
    ("dream_candidate", "candidate_id,agent_id,partition,content_hash,source_run_id,first_seen_at,expires_at,recalls,unique_queries,score,state,decision_json"),
];

#[derive(Clone, Copy)]
pub(crate) struct Imported {
    pub(crate) runs: i64,
    pub(crate) schedules: i64,
    pub(crate) candidates: i64,
}

fn sequence_native_access(cancel: &Cancel) -> Result<Option<MutexGuard<'static, ()>>, EngineError> {
    if !cfg!(windows) && !crate::rpc::seams::fixture_step("dream-run-before-commit") {
        return Ok(None);
    }
    // One Engine process serves one native ledger. Hold access across commit
    // and rollback so SQLite cannot remove the journal under another RPC's
    // identity check. The Windows path still refuses a replaced file.
    static NATIVE_ACCESS: Mutex<()> = Mutex::new(());
    let deadline = Instant::now() + BUSY_TIMEOUT;
    loop {
        cancel.check()?;
        match NATIVE_ACCESS.try_lock() {
            Ok(access) => return Ok(Some(access)),
            Err(TryLockError::Poisoned(_)) => return Err(StoreError::Unavailable.into()),
            Err(TryLockError::WouldBlock) => {}
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(StoreError::Busy.into());
        }
        std::thread::sleep(remaining.min(NATIVE_ACCESS_POLL));
    }
}

fn is_missing(error: &StoreError) -> bool {
    matches!(
        error,
        StoreError::Io {
            kind: ErrorKind::NotFound
        }
    )
}

fn check_sidecars(dir: &TrustedDirectory, name: &str) -> Result<(), StoreError> {
    for suffix in ["-journal", "-wal", "-shm"] {
        let child = format!("{name}{suffix}");
        // Under Unix these are SQLite's lock files too: ask about them, never open them.
        let rollback_journal = cfg!(unix) && suffix == "-journal";
        check_sidecar(
            || {
                sidecar_links(dir, &child, rollback_journal, || {
                    #[cfg(unix)]
                    if name == NATIVE {
                        let step = match suffix {
                            "-wal" => Some("dream-wal-opened"),
                            "-shm" => Some("dream-shm-opened"),
                            _ => None,
                        };
                        if let Some(step) = step {
                            crate::rpc::seams::pause_fixture_step(dir.path(), step)?;
                        }
                    }
                    Ok(())
                })
            },
            rollback_journal,
        )?;
    }
    Ok(())
}

/// Looks at the sidecar `child` twice, `between` the looks, and answers how many names the
/// file there has.
///
/// Every transaction of another connection creates and removes a rollback journal. One that
/// is gone at the second look is no sidecar at all, and one that replaced the first is judged
/// by its own names, as the first one would be. Any other sidecar that is gone or replaced
/// has no name of its own left.
fn sidecar_links(
    dir: &TrustedDirectory,
    child: &str,
    rollback_journal: bool,
    between: impl FnOnce() -> Result<(), StoreError>,
) -> Result<u64, StoreError> {
    let seen = dir.leaf(child)?;
    between()?;
    // A directory that was exchanged, or anything but a regular file, is refused here.
    let now = dir.leaf(child);
    if rollback_journal {
        return Ok(now?.links);
    }
    Ok(match optional_file(now)? {
        Some(now) if now.identity == seen.identity => now.links,
        _ => 0,
    })
}

/// `links` answers how many names the sidecar it found has, or that there is none.
fn check_sidecar(
    mut links: impl FnMut() -> Result<u64, StoreError>,
    rollback_journal: bool,
) -> Result<(), StoreError> {
    for _ in 0..3 {
        match optional_file(links())? {
            None | Some(1) => return Ok(()),
            // A committing SQLite connection can unlink the journal just seen. Check
            // the current pathname again before SQLite can use any replacement.
            Some(0) if rollback_journal => {}
            Some(_) => return Err(StoreError::UntrustedPath),
        }
    }
    Err(StoreError::UntrustedPath)
}

fn optional_file<T>(result: Result<T, StoreError>) -> Result<Option<T>, StoreError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if is_missing(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

fn open(dir: &TrustedDirectory, name: &str, flags: OpenFlags) -> Result<Connection, StoreError> {
    // No descriptor of our own on the database: closing it would release the POSIX locks of
    // another request's connection.
    let identity = dir.leaf(name)?.sole_identity()?;
    // Windows locks belong to the handle, so one may stay open there; it pins the file.
    #[cfg(windows)]
    let _pin = dir.open_file(name)?;
    check_sidecars(dir, name)?;
    let db = Connection::open_with_flags(dir.path().join(name), OPEN | flags)?;
    db.busy_timeout(BUSY_TIMEOUT)?;
    db.pragma_update(None, "trusted_schema", false)?;
    if name == NATIVE {
        crate::rpc::seams::pause_fixture_step(dir.path(), "dream-native-opened")?;
    }
    verify_open_identity(&db, dir, name, identity)?;
    Ok(db)
}

/// Checks that `db` holds the file that had `identity` before SQLite opened the path.
///
/// Windows compares the file behind SQLite's own handle. Unix SQLite does not hand out its
/// descriptor, so the path is compared with `identity` and SQLite is asked, before and after,
/// whether the path still names the file it holds (`SQLITE_FCNTL_HAS_MOVED`). What is left of the
/// window on Unix: the path would have to name SQLite's file at both questions and the earlier file
/// at the comparison between them. SQLite also compares inode numbers without the device, and a
/// locking style that records no inode always answers "not moved". Closing this needs an own VFS
/// (RE-11, RY-B2 handoff).
fn verify_open_identity(
    db: &Connection,
    dir: &TrustedDirectory,
    name: &str,
    identity: (u64, u64),
) -> Result<(), StoreError> {
    let path_matches = || {
        if dir.leaf(name)?.sole_identity()? != identity {
            return Err(StoreError::UntrustedPath);
        }
        Ok(())
    };
    #[cfg(unix)]
    {
        while_unmoved(db, path_matches)
    }
    #[cfg(windows)]
    {
        check_held_identity(db, identity)?;
        path_matches()
    }
}

/// Runs `check` between two questions to SQLite whether its database file has moved.
#[cfg(unix)]
fn while_unmoved(
    db: &Connection,
    check: impl FnOnce() -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    fn unmoved(db: &Connection) -> Result<(), StoreError> {
        // Anything but a clear "no", a VFS without this query included, refuses.
        let mut moved = 1;
        match db.file_control(Some(rusqlite::MAIN_DB), FileControl::HasMoved(&mut moved)) {
            Ok(()) if moved == 0 => Ok(()),
            _ => Err(StoreError::UntrustedPath),
        }
    }
    unmoved(db)?;
    check()?;
    unmoved(db)
}

#[cfg(windows)]
fn check_held_identity(db: &Connection, identity: (u64, u64)) -> Result<(), StoreError> {
    use std::os::windows::io::{BorrowedHandle, RawHandle};

    let mut handle: RawHandle = std::ptr::null_mut();
    // SAFETY: `db` is open and not shared for the whole call, the schema name is NUL-terminated, and
    // for this opcode SQLite's Windows VFS writes one HANDLE into the pointed-to variable.
    let code = unsafe {
        rusqlite::ffi::sqlite3_file_control(
            db.handle(),
            c"main".as_ptr(),
            rusqlite::ffi::SQLITE_FCNTL_WIN32_GET_HANDLE,
            (&raw mut handle).cast(),
        )
    };
    if code != rusqlite::ffi::SQLITE_OK || handle.is_null() {
        return Err(StoreError::UntrustedPath);
    }
    // SAFETY: the connection owns the handle and outlives this borrow.
    let held = unsafe { BorrowedHandle::borrow_raw(handle) }.try_clone_to_owned()?;
    if regular_file_identity(&std::fs::File::from(held))? != identity {
        return Err(StoreError::UntrustedPath);
    }
    Ok(())
}

fn copy(
    source: &Transaction<'_>,
    destination: &Transaction<'_>,
    table: &str,
    columns: &str,
    cancel: &Cancel,
) -> Result<i64, EngineError> {
    let mut select = source
        .prepare(&format!("SELECT {columns} FROM {table} ORDER BY rowid"))
        .map_err(StoreError::from)?;
    let n = select.column_count();
    let placeholders = vec!["?"; n].join(",");
    let mut insert = destination
        .prepare(&format!(
            "INSERT INTO {table} ({columns}) VALUES ({placeholders})"
        ))
        .map_err(StoreError::from)?;
    let mut rows = select.query([]).map_err(StoreError::from)?;
    let mut count = 0;
    while let Some(row) = rows.next().map_err(StoreError::from)? {
        cancel.check()?;
        let values = (0..n)
            .map(|index| row.get::<_, SqlValue>(index))
            .collect::<Result<Vec<_>, _>>()
            .map_err(StoreError::from)?;
        insert
            .execute(params_from_iter(values))
            .map_err(StoreError::from)?;
        count += 1;
    }
    Ok(count)
}

fn read_version(db: &Connection) -> rusqlite::Result<i64> {
    db.pragma_query_value(None, "user_version", |row| row.get(0))
}

fn version(db: &Connection) -> Result<i64, StoreError> {
    Ok(read_version(db)?)
}

fn not_imported() -> EngineError {
    EngineError::NotAvailable {
        reason: "dream-ledger-not-imported".into(),
    }
}

fn unsupported_version() -> EngineError {
    EngineError::NotAvailable {
        reason: "dream-ledger-version-unsupported".into(),
    }
}

fn ledger_imported(db: &Connection, version: i64) -> Result<bool, EngineError> {
    match version {
        0 => Ok(false),
        1 => {
            let complete = db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM dream_import WHERE id=1)",
                    [],
                    |row| row.get(0),
                )
                .map_err(StoreError::from)?;
            if complete {
                Ok(true)
            } else {
                Err(StoreError::Corrupt.into())
            }
        }
        _ => Err(unsupported_version()),
    }
}

fn initialize(
    tx: &Transaction<'_>,
    dir: &TrustedDirectory,
    now: Option<i64>,
    cancel: &Cancel,
) -> Result<Option<Imported>, EngineError> {
    if ledger_imported(tx, version(tx)?)? {
        // Earlier v1 ledgers created these objects on first write. An explicit
        // import retry completes that schema without copying the legacy rows.
        let (_, auxiliary_ddl) = DDL
            .split_once(AUXILIARY_DDL_MARKER)
            .ok_or(StoreError::Corrupt)?;
        tx.execute_batch(auxiliary_ddl).map_err(StoreError::from)?;
        return Ok(None);
    }
    tx.execute_batch(DDL).map_err(StoreError::from)?;
    let mut counts = [0; 3];
    match open(dir, LEGACY, OpenFlags::SQLITE_OPEN_READ_ONLY) {
        Ok(mut source) => {
            let snapshot = source.transaction().map_err(StoreError::from)?;
            if version(&snapshot)? != 1 {
                return Err(unsupported_version());
            }
            for (count, (table, columns)) in counts.iter_mut().zip(TABLES) {
                *count = copy(&snapshot, tx, table, columns, cancel)?;
            }
            snapshot.commit().map_err(StoreError::from)?;
            reconcile_open_runs(tx, now, cancel)?;
        }
        Err(err) if is_missing(&err) => {}
        Err(err) => return Err(err.into()),
    }
    let [runs, schedules, candidates] = counts;
    tx.execute(
        "INSERT INTO dream_import (id,runs,schedules,candidates) VALUES (1,?,?,?)",
        params![runs, schedules, candidates],
    )
    .map_err(StoreError::from)?;
    tx.pragma_update(None, "user_version", 1)
        .map_err(StoreError::from)?;
    Ok(Some(Imported {
        runs,
        schedules,
        candidates,
    }))
}

/// Close interrupted runs and release their claims as part of writer handoff.
fn reconcile_open_runs(
    tx: &Connection,
    now: Option<i64>,
    cancel: &Cancel,
) -> Result<(), EngineError> {
    cancel.check()?;
    let now = now.unwrap_or_else(|| {
        let elapsed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or(Duration::ZERO);
        i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
    });
    // The legacy scheduler visits open runs in insertion order, so the last
    // imported open row wins for a schedule with more than one interrupted run.
    tx.execute_batch(
        "UPDATE dream_schedule AS schedule SET last_run_id = (
            SELECT run.run_id FROM dream_run AS run
             WHERE run.agent_id = schedule.agent_id AND run.phase = schedule.phase
               AND run.outcome IS NULL ORDER BY run.rowid DESC LIMIT 1
         ) WHERE EXISTS (
            SELECT 1 FROM dream_run AS run
             WHERE run.agent_id = schedule.agent_id AND run.phase = schedule.phase
               AND run.outcome IS NULL
         )",
    )
    .map_err(StoreError::from)?;
    cancel.check()?;
    let error = json!({"message":"the process stopped before the run finished"});
    tx.execute(
        "UPDATE dream_run SET outcome = 'aborted', reason = 'crashed', finished_at = ?1,
            tokens_in = NULL, tokens_out = NULL, error_json = ?2,
            idempotency_key = CASE WHEN instr(idempotency_key, '#') = 0 THEN idempotency_key
                ELSE substr(idempotency_key, 1, instr(idempotency_key, '#') - 1)
            END || '#aborted:' || run_id
         WHERE outcome IS NULL",
        params![now, error.to_string()],
    )
    .map_err(StoreError::from)?;
    Ok(())
}

pub(crate) fn schedules(state: &Path, agent: &str, cancel: &Cancel) -> Result<Value, EngineError> {
    with_ledger(state, false, cancel, |db, _| {
        Ok(json!({"schedules": read_schedules(db, agent)?}))
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct SchedulePlan {
    cron: String,
    timezone: String,
    enabled: bool,
    next_run_at: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct ScheduleEdit {
    phase: String,
    expected: SchedulePlan,
    desired: SchedulePlan,
}

fn bounded_text(value: &str, limit: usize) -> bool {
    !value.is_empty() && value.chars().count() <= limit && !value.chars().any(char::is_control)
}

impl ScheduleEdit {
    fn valid(&self) -> bool {
        matches!(self.phase.as_str(), "light" | "rem" | "deep")
            && [&self.expected, &self.desired]
                .into_iter()
                .all(|plan| bounded_text(&plan.cron, 256) && bounded_text(&plan.timezone, 128))
    }
}

pub(crate) enum ScheduleEditResult {
    Updated(Value),
    Missing,
    Stale,
}

pub(crate) fn edit_schedule(
    state: &Path,
    agent: &str,
    edit: &ScheduleEdit,
    cancel: &Cancel,
) -> Result<ScheduleEditResult, EngineError> {
    if !edit.valid() {
        return Err(StoreError::InvalidInput.into());
    }
    with_ledger(state, true, cancel, |db, _| {
        let expected = &edit.expected;
        let desired = &edit.desired;
        let updated = db
            .execute(
                "UPDATE dream_schedule
             SET cron=?1, timezone=?2, enabled=?3,
                 next_run_at=CASE WHEN ?3 THEN ?4 ELSE next_run_at END
             WHERE agent_id=?5 AND phase=?6 AND cron=?7 AND timezone=?8 AND enabled=?9
                 AND (CASE WHEN enabled THEN next_run_at ELSE NULL END) IS ?10",
                params![
                    desired.cron,
                    desired.timezone,
                    desired.enabled,
                    desired.next_run_at,
                    agent,
                    edit.phase,
                    expected.cron,
                    expected.timezone,
                    expected.enabled,
                    expected.next_run_at,
                ],
            )
            .map_err(StoreError::from)?;
        if updated > 0 {
            return Ok(ScheduleEditResult::Updated(
                json!({"schedules": read_schedules(db, agent)?}),
            ));
        }
        let exists = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM dream_schedule WHERE agent_id=? AND phase=?)",
                params![agent, edit.phase],
                |row| row.get(0),
            )
            .map_err(StoreError::from)?;
        Ok(if exists {
            ScheduleEditResult::Stale
        } else {
            ScheduleEditResult::Missing
        })
    })
}

/// This read returns only authoritative ledger fields. The caller projects
/// volatile scheduler state, runtime thresholds and workspace diary metadata.
pub(crate) fn status(
    state: &Path,
    agent: Option<&str>,
    cancel: &Cancel,
) -> Result<Value, EngineError> {
    with_ledger(state, false, cancel, |db, _| {
        let mut statement = db
            .prepare(
                "SELECT DISTINCT agent_id FROM dream_schedule
             WHERE ?1 IS NULL OR agent_id = ?1 ORDER BY agent_id",
            )
            .map_err(StoreError::from)?;
        let agents = statement
            .query_map([agent], |row| row.get::<_, String>(0))
            .map_err(StoreError::from)?;
        let mut results = Vec::new();
        for agent in agents {
            cancel.check()?;
            let agent = agent.map_err(StoreError::from)?;
            results.push(json!({"agentId":agent,"phases":phase_status(db, &agent, cancel)?}));
        }
        Ok(json!({"schemaVersion":version(db)?, "agents":results}))
    })
}

fn phase_status(db: &Connection, agent: &str, cancel: &Cancel) -> Result<Vec<Value>, EngineError> {
    let mut schedules = db
        .prepare(
            "SELECT phase, cron, timezone, enabled, stagger_offset_s, next_run_at,
                breaker_state, breaker_until, breaker_reason, importance_acc, captures_acc
         FROM dream_schedule WHERE agent_id = ?
         ORDER BY CASE phase WHEN 'light' THEN 0 WHEN 'rem' THEN 1 ELSE 2 END",
        )
        .map_err(StoreError::from)?;
    let mut rows = schedules.query([agent]).map_err(StoreError::from)?;
    let mut result = Vec::new();
    while let Some(row) = rows.next().map_err(StoreError::from)? {
        cancel.check()?;
        let get = |index| row.get::<_, String>(index).map_err(StoreError::from);
        let phase = get(0)?;
        let breaker = get(6)?;
        if !matches!(phase.as_str(), "light" | "rem" | "deep")
            || !matches!(breaker.as_str(), "closed" | "open")
        {
            return Err(StoreError::Corrupt.into());
        }
        let enabled = row.get::<_, i64>(3).map_err(StoreError::from)? == 1;
        let next: Option<i64> = if enabled {
            row.get(5).map_err(StoreError::from)?
        } else {
            None
        };
        let mut last_run = read_runs(
            db,
            &LogQuery {
                agent_id: Some(agent.into()),
                phase: Some(phase.clone()),
                run_id: None,
                limit: Some(1),
            },
            cancel,
        )?;
        let importance = row.get::<_, f64>(9).map_err(StoreError::from)?;
        if !importance.is_finite() {
            return Err(StoreError::Corrupt.into());
        }
        let accumulated = if importance.fract() == 0.0 && importance.abs() <= (1i64 << 53) as f64 {
            json!(importance as i64)
        } else {
            json!(importance)
        };
        result.push(json!({
            "phase":phase, "cron":get(1)?, "timezone":get(2)?, "enabled":enabled,
            "staggerOffsetS":row.get::<_, i64>(4).map_err(StoreError::from)?,
            "nextRunAt":next, "lastRun":last_run.pop(),
            "breaker": {
                "state":breaker,
                "until":row.get::<_, Option<i64>>(7).map_err(StoreError::from)?,
                "reason":row.get::<_, Option<String>>(8).map_err(StoreError::from)?,
            },
            "importance": {
                "accumulated":accumulated,
                "capturesSinceRun":row.get::<_, i64>(10).map_err(StoreError::from)?,
            },
        }));
    }
    Ok(result)
}

/// The Core asserts that its legacy writer has stopped before this operation.
/// The three tables and the import record become visible in one commit.
pub(crate) fn import_legacy(
    state: &Path,
    now: Option<i64>,
    cancel: &Cancel,
    check_core: impl Fn() -> Result<(), EngineError>,
) -> Result<Option<Imported>, EngineError> {
    cancel.check()?;
    check_core()?;
    secure_dir(state)?;
    let dir = TrustedDirectory::open(state)?.create_child("dreams")?;
    secure_dir(dir.path())?;
    let _native_access = sequence_native_access(cancel)?;
    create_native(&dir)?;
    let mut db = open(&dir, NATIVE, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(StoreError::from)?;
    let imported = initialize(&tx, &dir, now, cancel)?;
    cancel.check()?;
    dir.assert_unchanged()?;
    check_core()?;
    tx.commit().map_err(StoreError::from)?;
    if imported.is_some() {
        dir.sync_entries()?;
    }
    Ok(imported)
}

/// Creates the empty native ledger if it is missing.
///
/// The descriptor that creates the file must be closed before any connection locks it, or the
/// close releases that lock under Unix. Every import passes here before it opens the ledger.
fn create_native(dir: &TrustedDirectory) -> Result<(), StoreError> {
    static CREATING: Mutex<()> = Mutex::new(());
    let _creating = CREATING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match dir.create_file(NATIVE) {
        Ok(file) => {
            regular_file_identity(&file)?;
            secure_file(&dir.path().join(NATIVE))
        }
        Err(StoreError::Io {
            kind: ErrorKind::AlreadyExists,
        }) => Ok(()),
        Err(err) => Err(err),
    }
}

fn recover_hot_native_journal(dir: &TrustedDirectory, cancel: &Cancel) -> Result<(), EngineError> {
    cancel.check()?;
    // SQLite needs a writable handle to roll back an interrupted transaction.
    // READ_WRITE omits CREATE and this path never invokes the legacy importer.
    let recover = open(dir, NATIVE, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    version(&recover)?;
    cancel.check()?;
    Ok(())
}

fn with_ledger<T>(
    state: &Path,
    write: bool,
    cancel: &Cancel,
    operation: impl FnOnce(&Connection, &TrustedDirectory) -> Result<T, EngineError>,
) -> Result<T, EngineError> {
    fn open_error(error: StoreError) -> EngineError {
        if is_missing(&error) {
            not_imported()
        } else {
            error.into()
        }
    }
    cancel.check()?;
    let dir = TrustedDirectory::open(state)
        .and_then(|root| root.open_child("dreams"))
        .map_err(open_error)?;
    let _native_access = sequence_native_access(cancel)?;
    let (flags, behavior) = if write {
        (
            OpenFlags::SQLITE_OPEN_READ_WRITE,
            TransactionBehavior::Immediate,
        )
    } else {
        (
            OpenFlags::SQLITE_OPEN_READ_ONLY,
            TransactionBehavior::Deferred,
        )
    };
    let mut db = open(&dir, NATIVE, flags).map_err(open_error)?;
    let mut tx = db
        .transaction_with_behavior(behavior)
        .map_err(StoreError::from)?;
    let mut version = read_version(&tx);
    if !write
        && matches!(
            &version,
            Err(rusqlite::Error::SqliteFailure(error, _))
                if error.extended_code == rusqlite::ffi::SQLITE_READONLY_ROLLBACK
        )
    {
        drop(tx);
        drop(db);
        recover_hot_native_journal(&dir, cancel)?;
        db = open(&dir, NATIVE, flags).map_err(open_error)?;
        tx = db
            .transaction_with_behavior(behavior)
            .map_err(StoreError::from)?;
        version = read_version(&tx);
    }
    if !ledger_imported(&tx, version.map_err(StoreError::from)?)? {
        return Err(not_imported());
    }
    let value = operation(&tx, &dir)?;
    cancel.check()?;
    dir.assert_unchanged()?;
    tx.commit().map_err(StoreError::from)?;
    Ok(value)
}

pub(crate) fn require_imported(state: &Path, cancel: &Cancel) -> Result<(), EngineError> {
    with_ledger(state, false, cancel, |_, _| Ok(()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct LogQuery {
    pub(crate) agent_id: Option<String>,
    pub(crate) phase: Option<String>,
    pub(crate) run_id: Option<String>,
    pub(crate) limit: Option<u16>,
}

pub(crate) fn log(
    state: &Path,
    query: &LogQuery,
    cancel: &Cancel,
) -> Result<Option<Value>, EngineError> {
    with_ledger(state, false, cancel, |db, dir| {
        let runs = read_runs(db, query, cancel)?;
        if query.run_id.is_some() && runs.is_empty() {
            return Ok(None);
        }
        let log = if let Some(run) = runs.first().filter(|_| query.run_id.is_some()) {
            read_log_tail(dir, run)?
        } else {
            None
        };
        let mut value = json!({"runs":runs});
        if let Some(log) = log {
            value["log"] = json!(log);
        }
        Ok(Some(value))
    })
}

fn read_runs(
    db: &Connection,
    query: &LogQuery,
    cancel: &Cancel,
) -> Result<Vec<Value>, EngineError> {
    let mut terms = Vec::new();
    let mut args = Vec::new();
    if let Some(agent) = query.agent_id.as_ref() {
        terms.push("agent_id = ?");
        args.push(SqlValue::Text(agent.clone()));
    }
    if let Some(phase) = query.phase.as_ref() {
        terms.push("phase = ?");
        args.push(SqlValue::Text(phase.clone()));
    }
    let limit = if let Some(run) = query.run_id.as_ref() {
        terms.push("run_id = ?");
        args.push(SqlValue::Text(run.clone()));
        1
    } else {
        query.limit.unwrap_or(20)
    };
    args.push(SqlValue::Integer(i64::from(limit)));
    let predicate = if terms.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", terms.join(" AND "))
    };
    let mut select = db.prepare(&format!(
        "SELECT run_id,agent_id,phase,job_id,partition,idempotency_key,trigger,scheduled_for,started_at,
                finished_at,outcome,reason,counts_json,tokens_in,tokens_out,log_path,error_json
         FROM dream_run {predicate} ORDER BY started_at DESC, rowid DESC LIMIT ?"
    )).map_err(StoreError::from)?;
    let mut rows = select
        .query(params_from_iter(args))
        .map_err(StoreError::from)?;
    let mut runs = Vec::new();
    while let Some(row) = rows.next().map_err(StoreError::from)? {
        cancel.check()?;
        runs.push(project_run(row)?);
    }
    Ok(runs)
}

fn project_run(row: &rusqlite::Row<'_>) -> Result<Value, StoreError> {
    let key: String = row.get(5)?;
    let (key, claimed) = key
        .split_once('#')
        .map_or((key.as_str(), true), |(key, _)| (key, false));
    let started: i64 = row.get(8)?;
    let finished: Option<i64> = row.get(9)?;
    let mut counts: Map<String, Value> =
        serde_json::from_str(&row.get::<_, String>(12)?).map_err(|_| StoreError::Corrupt)?;
    counts.retain(|_, value| value.is_number());
    let failure: Option<String> = row.get(16)?;
    let failure = failure
        .filter(|value| !value.is_empty())
        .map(|value| -> Result<Value, StoreError> {
            let data: Value = serde_json::from_str(&value).map_err(|_| StoreError::Corrupt)?;
            if data.is_null() {
                return Ok(Value::Null);
            }
            let mut error =
                json!({"message": data["message"].as_str().ok_or(StoreError::Corrupt)?});
            if let Some(name) = data["name"].as_str().filter(|name| !name.is_empty()) {
                error["name"] = json!(name);
            }
            Ok(error)
        })
        .transpose()?;
    Ok(json!({
        "runId":row.get::<_, String>(0)?, "agentId":row.get::<_, String>(1)?,
        "phase":row.get::<_, String>(2)?, "jobId":row.get::<_, String>(3)?,
        "partition":row.get::<_, Option<String>>(4)?, "idempotencyKey":key, "claimed":claimed,
        "trigger":row.get::<_, String>(6)?, "scheduledFor":row.get::<_, Option<i64>>(7)?,
        "startedAt":started, "finishedAt":finished,
        "durationMs":finished.map(|end| end.saturating_sub(started).max(0)),
        "outcome":row.get::<_, Option<String>>(10)?, "reason":row.get::<_, Option<String>>(11)?,
        "counts":counts, "tokensIn":row.get::<_, Option<i64>>(13)?, "tokensOut":row.get::<_, Option<i64>>(14)?,
        "logPath":row.get::<_, Option<String>>(15)?, "error":failure,
    }))
}

fn read_log_tail(dir: &TrustedDirectory, run: &Value) -> Result<Option<String>, StoreError> {
    let Some(recorded) = run["logPath"].as_str().map(Path::new) else {
        return Ok(None);
    };
    let agent_id = run["agentId"].as_str().ok_or(StoreError::Corrupt)?;
    let phase_name = run["phase"].as_str().ok_or(StoreError::Corrupt)?;
    let run_id = run["runId"].as_str().ok_or(StoreError::Corrupt)?;
    let name = format!("{run_id}.log");
    if recorded != dir.path().join(agent_id).join(phase_name).join(&name) {
        return Err(StoreError::UntrustedPath);
    }
    let Some(agent) = optional_file(dir.open_child(agent_id))? else {
        return Ok(None);
    };
    let Some(phase) = optional_file(agent.open_child(phase_name))? else {
        return Ok(None);
    };
    let Some(mut file) = optional_file(phase.open_file(&name))? else {
        return Ok(None);
    };
    regular_file_identity(&file)?;
    let len = file.metadata()?.len();
    // A UTF-16 unit needs at most three UTF-8 bytes. Leave room for the
    // leading partial UTF-8 code point when seeking into a large file.
    let size = len.min((MAX_LOG_UNITS * 3 + 3) as u64);
    file.seek(SeekFrom::Start(len - size))?;
    let mut raw = Vec::new();
    file.take(size).read_to_end(&mut raw)?;
    phase.assert_unchanged()?;
    let text = String::from_utf8_lossy(&raw);
    let mut units = 0;
    let start = text
        .char_indices()
        .rev()
        .find_map(|(index, character)| {
            units += character.len_utf16();
            (units > MAX_LOG_UNITS).then_some(index + character.len_utf8())
        })
        .unwrap_or(0);
    Ok(Some(text[start..].to_owned()))
}

pub(crate) fn diary(
    workspace: Option<&Path>,
    agent: &str,
    cancel: &Cancel,
) -> Result<Value, EngineError> {
    cancel.check()?;
    let path = workspace.map(|dir| dir.join(DIARY_NAME));
    let (size, text, truncated) = workspace
        .map(read_diary)
        .transpose()?
        .flatten()
        .unwrap_or_default();
    cancel.check()?;
    Ok(json!({
        "agentId":agent,"path":path,"exists":size > 0,"bytes":size,"text":text,"truncated":truncated,
    }))
}

type DiaryPrefix = (u64, String, bool);

fn read_diary(workspace: &Path) -> Result<Option<DiaryPrefix>, StoreError> {
    let Some(dir) = optional_file(TrustedDirectory::open(workspace))? else {
        return Ok(None);
    };
    let Some(file) = optional_file(dir.open_file(DIARY_NAME))? else {
        return Ok(None);
    };
    regular_file_identity(&file)?;
    let size = file.metadata()?.len();
    let mut prefix = Vec::new();
    file.take(MAX_DIARY_BYTES as u64 + 1)
        .read_to_end(&mut prefix)?;
    dir.assert_unchanged()?;
    let truncated = prefix.len() > MAX_DIARY_BYTES;
    if truncated {
        let mut end = MAX_DIARY_BYTES;
        while end > 0 && prefix[end] & 0xc0 == 0x80 {
            end -= 1;
        }
        prefix.truncate(end);
    }
    Ok(Some((
        size,
        String::from_utf8_lossy(&prefix).into_owned(),
        truncated,
    )))
}

fn read_schedules(db: &Connection, agent: &str) -> Result<Vec<Value>, StoreError> {
    let mut query = db.prepare(
        "SELECT phase,cron,timezone,enabled,stagger_offset_s,next_run_at
         FROM dream_schedule WHERE agent_id = ?
         ORDER BY CASE phase WHEN 'light' THEN 0 WHEN 'rem' THEN 1 ELSE 2 END",
    )?;
    let rows = query.query_map([agent], |row| {
        let enabled = row.get::<_, i64>(3)? == 1;
        let next: Option<i64> = if enabled { row.get(5)? } else { None };
        Ok(json!({
            "agentId": agent, "phase": row.get::<_, String>(0)?,
            "cron": row.get::<_, String>(1)?, "timezone": row.get::<_, String>(2)?,
            "enabled": enabled, "staggerOffsetS": row.get::<_, i64>(4)?, "nextRunAt": next,
        }))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

#[cfg(test)]
mod diary_tests {
    #![allow(clippy::unwrap_used, reason = "private workspace fixture")]
    use super::*;
    use std::fs;

    #[test]
    fn reopened_database_must_match_the_original_identity() {
        let root = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        fs::write(root.path().join(NATIVE), []).unwrap();
        fs::write(root.path().join(LEGACY), []).unwrap();
        let dir = TrustedDirectory::open(root.path()).unwrap();
        let original = regular_file_identity(&dir.open_file(NATIVE).unwrap()).unwrap();
        let db = connect(&dir, NATIVE);
        verify_open_identity(&db, &dir, NATIVE, original).unwrap();
        assert!(matches!(
            verify_open_identity(&db, &dir, LEGACY, original),
            Err(StoreError::UntrustedPath)
        ));
    }

    fn native_database() -> (tempfile::TempDir, TrustedDirectory, (u64, u64)) {
        let root = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        database_at(&root.path().join(NATIVE), 1);
        let dir = TrustedDirectory::open(root.path()).unwrap();
        let identity = regular_file_identity(&dir.open_file(NATIVE).unwrap()).unwrap();
        (root, dir, identity)
    }

    fn database_at(path: &Path, version: i64) {
        let db = Connection::open(path).unwrap();
        db.pragma_update(None, "user_version", version).unwrap();
        drop(db);
        secure_file(path).unwrap();
    }

    /// Opens as `open` does, on the directory's own spelling of the path.
    fn connect(dir: &TrustedDirectory, name: &str) -> Connection {
        Connection::open_with_flags(
            dir.path().join(name),
            OPEN | OpenFlags::SQLITE_OPEN_READ_WRITE,
        )
        .unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn an_untouched_database_passes_the_open_check() {
        let (_root, dir, identity) = native_database();
        let db = connect(&dir, NATIVE);
        verify_open_identity(&db, &dir, NATIVE, identity).unwrap();
        assert_eq!(version(&db).unwrap(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_database_renamed_or_replaced_after_the_open_is_refused() {
        for replace in [false, true] {
            let (root, dir, identity) = native_database();
            let db = connect(&dir, NATIVE);
            let path = root.path().join(NATIVE);
            fs::rename(&path, root.path().join("aside")).unwrap();
            if replace {
                database_at(&path, 2);
            }
            let result = verify_open_identity(&db, &dir, NATIVE, identity);
            assert!(
                matches!(result, Err(StoreError::UntrustedPath)),
                "replace={replace}: {result:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_connection_to_another_file_than_the_path_names_is_refused() {
        // SQLite opens a substitute, and the original is back before the check: the path alone
        // looks untouched.
        let (root, dir, identity) = native_database();
        let path = root.path().join(NATIVE);
        fs::rename(&path, root.path().join("original")).unwrap();
        database_at(&path, 2);
        let db = connect(&dir, NATIVE);
        assert_eq!(version(&db).unwrap(), 2);
        fs::rename(&path, root.path().join("substitute")).unwrap();
        fs::rename(root.path().join("original"), &path).unwrap();
        assert_eq!(
            regular_file_identity(&dir.open_file(NATIVE).unwrap()).unwrap(),
            identity
        );
        let result = verify_open_identity(&db, &dir, NATIVE, identity);
        assert!(
            matches!(result, Err(StoreError::UntrustedPath)),
            "{result:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_database_moved_while_it_is_checked_is_refused() {
        let (root, dir, _) = native_database();
        let db = connect(&dir, NATIVE);
        let result = while_unmoved(&db, || {
            fs::rename(root.path().join(NATIVE), root.path().join("aside")).unwrap();
            Ok(())
        });
        assert!(
            matches!(result, Err(StoreError::UntrustedPath)),
            "{result:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_connection_that_cannot_say_whether_its_file_moved_is_refused() {
        // An in-memory database has no file for SQLite to answer about.
        let db = Connection::open_in_memory().unwrap();
        let result = while_unmoved(&db, || Ok(()));
        assert!(
            matches!(result, Err(StoreError::UntrustedPath)),
            "{result:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_second_open_keeps_the_held_write_transaction() {
        use crate::store::second_writer::second_process_writes;
        // A rollback journal locks the database itself, a write-ahead log its `-shm` file.
        for mode in ["delete", "wal"] {
            let (_root, dir, _) = native_database();
            let path = dir.path().join(NATIVE);
            let first = open(&dir, NATIVE, OpenFlags::SQLITE_OPEN_READ_WRITE).unwrap();
            first.pragma_update(None, "journal_mode", mode).unwrap();
            first
                .execute_batch("BEGIN IMMEDIATE; CREATE TABLE held (x);")
                .unwrap();
            assert!(!second_process_writes(&path), "control, {mode}");
            drop(open(&dir, NATIVE, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap());
            assert!(!second_process_writes(&path), "{mode}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_connection_holding_another_file_than_the_checked_one_is_refused() {
        let (root, dir, identity) = native_database();
        verify_open_identity(&connect(&dir, NATIVE), &dir, NATIVE, identity).unwrap();
        database_at(&root.path().join(LEGACY), 2);
        // The path still names the original: only SQLite's handle tells the two apart.
        let result = verify_open_identity(&connect(&dir, LEGACY), &dir, NATIVE, identity);
        assert!(
            matches!(result, Err(StoreError::UntrustedPath)),
            "{result:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn removed_journals_are_reopened_with_a_bounded_identity_check() {
        use std::os::unix::fs::MetadataExt;
        let root = tempfile::tempdir().unwrap();
        let file = tempfile::tempfile_in(root.path()).unwrap();
        for (journal, attempts) in [(true, 3), (false, 1)] {
            let mut calls = 0;
            let result = check_sidecar(
                || {
                    calls += 1;
                    Ok(file.metadata()?.nlink())
                },
                journal,
            );
            assert!(
                matches!(result, Err(StoreError::UntrustedPath)),
                "{result:?}"
            );
            assert_eq!(calls, attempts);
        }
        let mut calls = 0;
        let result = check_sidecar(
            || {
                calls += 1;
                if calls == 1 {
                    Ok(file.metadata()?.nlink())
                } else {
                    Err(StoreError::Io {
                        kind: ErrorKind::NotFound,
                    })
                }
            },
            true,
        );
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(calls, 2);
    }

    #[cfg(unix)]
    #[test]
    fn replacement_journal_is_checked_for_a_single_link() {
        use std::os::unix::fs::MetadataExt;
        let root = tempfile::tempdir().unwrap();
        let gone = tempfile::tempfile_in(root.path()).unwrap();
        let current = tempfile::NamedTempFile::new_in(root.path()).unwrap();
        for hardlinked in [false, true] {
            if hardlinked {
                fs::hard_link(current.path(), root.path().join("second-name")).unwrap();
            }
            let mut opened = [&gone, current.as_file()].into_iter();
            let result = check_sidecar(|| Ok(opened.next().unwrap().metadata()?.nlink()), true);
            if hardlinked {
                assert!(matches!(result, Err(StoreError::UntrustedPath)));
            } else {
                result.unwrap();
            }
            assert!(opened.next().is_none());
        }
    }

    /// The held state directory and the name of its rollback journal, which does not exist.
    #[cfg(unix)]
    fn journal_place() -> (tempfile::TempDir, TrustedDirectory, std::path::PathBuf) {
        let scratch =
            tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let state = scratch.path().join("state");
        std::fs::create_dir(&state).unwrap();
        let dir = TrustedDirectory::open(&state).unwrap();
        let journal = dir.path().join("engine.sqlite-journal");
        (scratch, dir, journal)
    }

    /// Check a journal three writers in a row create, and `between` the two looks change.
    #[cfg(unix)]
    fn churned(
        dir: &TrustedDirectory,
        journal: &Path,
        rollback_journal: bool,
        between: impl Fn(),
    ) -> Result<(), StoreError> {
        check_sidecar(
            || {
                std::fs::write(journal, b"seen").unwrap();
                sidecar_links(dir, "engine.sqlite-journal", rollback_journal, || {
                    between();
                    Ok(())
                })
            },
            rollback_journal,
        )
    }

    #[test]
    #[cfg(unix)]
    fn a_rollback_journal_that_other_writers_remove_or_replace_is_not_refused() {
        let (_scratch, dir, journal) = journal_place();
        let removed = || std::fs::remove_file(&journal).unwrap();
        churned(&dir, &journal, true, removed).unwrap();
        let next = dir.path().join("next");
        let replaced = || {
            std::fs::write(&next, b"next").unwrap();
            std::fs::rename(&next, &journal).unwrap();
        };
        churned(&dir, &journal, true, replaced).unwrap();
        // Only the rollback journal comes and goes under a reader.
        for change in [&removed as &dyn Fn(), &replaced] {
            assert!(matches!(
                churned(&dir, &journal, false, change),
                Err(StoreError::UntrustedPath)
            ));
        }
    }

    #[test]
    #[cfg(unix)]
    fn what_replaces_a_rollback_journal_is_still_checked() {
        let (scratch, dir, journal) = journal_place();
        let other = scratch.path().join("other");
        std::fs::write(&other, b"other").unwrap();
        let refused = |between: &dyn Fn()| {
            let result = churned(&dir, &journal, true, between);
            assert!(
                matches!(result, Err(StoreError::UntrustedPath)),
                "{result:?}"
            );
        };
        refused(&|| {
            std::fs::remove_file(&journal).unwrap();
            std::fs::hard_link(&other, &journal).unwrap();
        });
        refused(&|| {
            std::fs::remove_file(&journal).unwrap();
            std::os::unix::fs::symlink(&other, &journal).unwrap();
        });
        std::fs::remove_file(&journal).unwrap();
        // The directory the journal was seen in is exchanged for another one.
        refused(&|| {
            std::fs::rename(dir.path(), scratch.path().join("moved")).unwrap();
            std::fs::create_dir(dir.path()).unwrap();
        });
    }

    #[test]
    fn diary_reports_absence_and_reads_a_utf8_prefix_with_true_file_size() {
        let ws = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let path = ws.path().join("DREAMS.md");
        let cancel = Cancel::never();
        assert_eq!(
            diary(None, "a1", &cancel).unwrap(),
            json!({"agentId":"a1","path":null,"exists":false,"bytes":0,"text":"","truncated":false})
        );
        assert_eq!(
            diary(Some(ws.path()), "a1", &cancel).unwrap(),
            json!({"agentId":"a1","path":path,"exists":false,"bytes":0,"text":"","truncated":false})
        );
        let text = format!("{}🌙\n", "a".repeat(262_143));
        fs::write(&path, &text).unwrap();
        secure_file(&path).unwrap();
        assert_eq!(
            diary(Some(ws.path()), "a1", &cancel).unwrap(),
            json!({"agentId":"a1","path":path,"exists":true,"bytes":text.len(),
                "text":"a".repeat(262_143),"truncated":true})
        );
    }
}
