//! `plur1bus daemon start|stop|restart|status` (spec §6.4/§6.6): the CLI's control surface over the supervisor,
//! and [`supervisor_detail`], the supervisor's view that names *why* the core is unreachable in every
//! `E_CORE_UNAVAILABLE`/`degraded` document (`memory add|recall`, the memory-ops surface, `dreams`).
use crate::cli::DaemonCmd;
use crate::output::Out;
use crate::paths::{supervisor_address, Layout};
use crate::service::{self, Manager, Runner, ServiceError};
use crate::supervisor;
use crate::supervisor::Role;
use plur1bus_rpc::{ConnectOptions, Endpoint, RpcError};
use serde_json::{json, Value};
use std::ffi::OsString;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn platform_str() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else {
        "posix"
    }
}

/// Bounds a single probe of the supervisor: [`supervisor_detail`]'s "100 ms timeout and a 150 ms call deadline"
/// (the brief); reused for `daemon status`'s own probe, which has the same "answer within a second" requirement.
const PROBE_CONNECT_TIMEOUT: Duration = Duration::from_millis(100);
const PROBE_CALL_TIMEOUT: Duration = Duration::from_millis(150);

/// How long `daemon start` waits for the supervisor's endpoint to answer (the brief: "wait ≤ 10 s for
/// `supervisor.auth`").
const ENDPOINT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long `daemon start` then waits for the core child to become ready, unless `--no-wait`.
const READY_TIMEOUT: Duration = Duration::from_secs(30);
/// How much longer `daemon stop` waits, on top of the stop budget, for `run/supervisor.pid` to disappear.
const STOP_GRACE: Duration = Duration::from_secs(10);
/// The default `daemon.stop { budgetMs }` when `--budget-ms` is not given (matches the supervisor's own default).
const DEFAULT_STOP_BUDGET_MS: u64 = supervisor::DEFAULT_STOP_BUDGET.as_secs() * 1000;

const POLL_INTERVAL: Duration = Duration::from_millis(20);
/// How long `daemon start` waits for the Rust engine once the core is ready. Past it the start still succeeded.
const ENGINE_WAIT: Duration = Duration::from_secs(10);
/// A crash reported this early may be the one `daemon.start` has just reset.
const ENGINE_CRASH_SETTLE: Duration = Duration::from_millis(500);
/// One attempt of `daemon stop` to reach the supervisor, and the pause before the next.
const STOP_CONNECT_TIMEOUT: Duration = Duration::from_secs(1);
const STOP_RETRY_INTERVAL: Duration = Duration::from_millis(100);

/// What a bounded probe of the supervisor's endpoint found.
enum Probe {
    /// No supervisor answers at all: no token file, or the address refuses/has nothing behind it.
    NotRunning,
    /// Something is listening but did not complete the handshake or answer `daemon.status` in time.
    Unresponsive,
    /// `daemon.status`'s result.
    Answered(Value),
}

/// Connects to the supervisor with a bounded budget and calls `daemon.status`; never blocks longer than
/// `connect_timeout + call_timeout` (plus scheduling slack).
fn probe(layout: &Layout, connect_timeout: Duration, call_timeout: Duration) -> Probe {
    let Some(token) = supervisor::read_token(layout) else {
        return Probe::NotRunning;
    };
    let address = supervisor_address(&layout.home, platform_str());
    let opts = ConnectOptions {
        connect_timeout,
        call_timeout,
        endpoint: Endpoint::Supervisor,
        expected_server_pid: None, // set by connect_recorded
    };
    let mut client = match super::connect_recorded(layout, &address, &token, opts) {
        Ok(c) => c,
        Err(RpcError::Unavailable { reason, .. }) if reason == "core-unavailable" => {
            return Probe::NotRunning
        }
        Err(_) => return Probe::Unresponsive,
    };
    match client.call("daemon.status", json!({})) {
        Ok(v) => Probe::Answered(v),
        Err(_) => Probe::Unresponsive,
    }
}

/// A short, bounded probe (used by `daemon status` and [`supervisor_detail`]): `Some` only when the supervisor
/// actually answered.
pub(crate) fn probe_status(layout: &Layout) -> Option<Value> {
    match probe(layout, PROBE_CONNECT_TIMEOUT, PROBE_CALL_TIMEOUT) {
        Probe::Answered(v) => Some(v),
        Probe::NotRunning | Probe::Unresponsive => None,
    }
}

/// Whether a supervisor answers for this home (M8 `backup restore` refuses while one does: it would restart the core).
/// An unresponsive listener counts: something owns the home.
pub(crate) fn supervisor_answers(layout: &Layout) -> bool {
    !matches!(
        probe(layout, PROBE_CONNECT_TIMEOUT, PROBE_CALL_TIMEOUT),
        Probe::NotRunning
    )
}

/// [`supervisor_answers`], or one that cannot be asked (no token) but is not proven gone. For callers that hold none
/// of the home's locks: `backup restore` holds the supervisor's itself.
pub(crate) fn supervisor_present(layout: &Layout) -> bool {
    supervisor_answers(layout) || !proven_not_running(layout)
}

/// The core child of a `daemon.status` result, if any: the child of `kind: "core"` (1.3.0), wherever it is listed
/// (the engine, the tools and the API are children too, RE-D172). A supervisor before 1.3.0 reports no `kind` and
/// only the core.
pub(crate) fn core_child(status: &Value) -> Option<&Value> {
    status["children"]
        .as_array()?
        .iter()
        .find(|c| c["kind"] == "core" || c.get("kind").is_none())
}

/// The engine child of a `daemon.status` result; there is one only with `engine.implementation: rust`.
fn engine_child(status: &Value) -> Option<&Value> {
    status["children"]
        .as_array()?
        .iter()
        .find(|c| c["kind"] == "engine")
}

/// Waits, for at most [`ENGINE_WAIT`], until the engine serves: memory is not there before. `None`: no engine slot
/// (the Node engine lives in the core). Otherwise whether it is ready, with the latest status. Never fails: a slow
/// engine does not undo a start.
fn wait_for_engine(layout: &Layout, mut status: Value) -> (Option<bool>, Value) {
    if engine_child(&status).is_none() {
        return (None, status);
    }
    let began = Instant::now();
    loop {
        if let Some(latest) = probe_status(layout) {
            status = latest;
        }
        let Some(engine) = engine_child(&status) else {
            return (None, status);
        };
        let ready = engine["process"]["state"] == "ready";
        let given_up = engine["process"]["state"] == "crashed"
            && engine["nextRestartAt"].is_null()
            && began.elapsed() >= ENGINE_CRASH_SETTLE;
        if ready || given_up || began.elapsed() >= ENGINE_WAIT {
            return (Some(ready), status);
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}

/// The `daemon start`/`restart` line's addition when the engine is not serving yet.
fn describe_engine(ready: Option<bool>, status: &Value) -> &'static str {
    match (ready, engine_child(status)) {
        (Some(false), Some(engine)) if engine["process"]["state"] == "crashed" => {
            "; memory is not available, the engine crashed (see `plur1bus daemon status`)"
        }
        (Some(false), _) => "; memory is still loading (see `plur1bus daemon status`)",
        _ => "",
    }
}

/// The core child's `process.state` in a `daemon.status` result, if there is one.
fn core_state(status: &Value) -> Option<&str> {
    core_child(status)?["process"]["state"].as_str()
}

/// The core's own `engine.sharedMemory` (E4), read directly from it: the supervisor's `daemon.status` result
/// (`$defs/ChildStatus`) does not carry engine detail, so `daemon status` probes the core itself, with the same
/// bounded budget as the supervisor probe. `None` when the core is unreachable or does not report it yet.
fn core_shared_memory(layout: &Layout) -> Option<Value> {
    let token = super::read_token_of(layout, Endpoint::Core)?;
    let address = layout.endpoints(&Role::core(), platform_str()).address;
    let opts = ConnectOptions {
        connect_timeout: PROBE_CONNECT_TIMEOUT,
        call_timeout: PROBE_CALL_TIMEOUT,
        endpoint: Endpoint::Core,
        expected_server_pid: None, // set by connect_recorded
    };
    let mut client = super::connect_recorded(layout, &address, &token, opts).ok()?;
    let status = client.call("core.status", json!({})).ok()?;
    let shared = status["engine"]["sharedMemory"].clone();
    if shared.is_null() {
        None
    } else {
        Some(shared)
    }
}

/// The `daemon status` human line for shared memory: the mode when supported, else `unavailable (<reason>)`.
fn describe_shared_memory(shared: &Value) -> String {
    if shared["supported"].as_bool().unwrap_or(false) {
        shared["mode"].as_str().unwrap_or("unknown").to_string()
    } else {
        format!(
            "unavailable ({})",
            shared["reason"].as_str().unwrap_or("unknown")
        )
    }
}

/// The supervisor's view of why the core is unreachable, for every `E_CORE_UNAVAILABLE`/`degraded` document
/// (`memory add|recall`, the memory-ops surface, `dreams`). Connects with a 100 ms timeout and a 150 ms call
/// deadline, so a degraded answer stays well under the 1 s the callers are held to.
pub(crate) fn supervisor_detail(layout: &Layout) -> String {
    match probe(layout, PROBE_CONNECT_TIMEOUT, PROBE_CALL_TIMEOUT) {
        Probe::NotRunning => "supervisor not running".to_string(),
        Probe::Unresponsive => "supervisor unresponsive".to_string(),
        Probe::Answered(status) => describe_core(&status),
    }
}

/// `core <state>[: reason][; restart in N ms]` for the core child of a `daemon.status` result (ruling H3-R25): the
/// wording of every core-unavailable document and, without the `core ` prefix, of `daemon status`'s `core:` line.
fn describe_core(status: &Value) -> String {
    let Some(child) = core_child(status) else {
        return "core starting".to_string();
    };
    format!("core {}", describe_child_state(child))
}

/// `<state>[: reason][; restart in N ms]` for one `daemon.status` child.
fn describe_child_state(child: &Value) -> String {
    let state = child["process"]["state"].as_str().unwrap_or("starting");
    let mut text = state.to_string();
    if let Some(reason) = child["process"]["reason"].as_str() {
        text.push_str(&format!(": {reason}"));
    } else if state == "crashed" {
        text.push_str(": none");
    }
    if state == "crashed" {
        if let Some(next_at) = child["nextRestartAt"].as_u64() {
            let remaining = next_at.saturating_sub(supervisor::now_ms());
            text.push_str(&format!("; restart in {remaining} ms"));
        }
    }
    text
}

/// Starts `<bin> --home <home> supervise` detached from this process: on unix in its own session
/// (`setsid`, so the terminal's Ctrl-C and hang-up never reach it), on Windows with no console and its own
/// process group. Inherits this process's environment (the test seams included).
fn spawn_supervise(bin: &Path, layout: &Layout) -> std::io::Result<std::process::Child> {
    let mut cmd = Command::new(bin);
    cmd.arg("--home")
        .arg(&layout.home)
        .arg("supervise")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: setsid() is async-signal-safe and touches only the child's own new process.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
        // The detached supervisor outlives this CLI: it must not inherit the CLI's stdout/stderr (a pipe to the
        // caller), or the caller waits for EOF for as long as the supervisor runs.
        crate::supervisor::keep_std_handles_private();
    }
    cmd.spawn()
}

/// Starts the supervisor through its registered OS service (`systemctl --user start`, `launchctl kickstart`
/// (falling back to `bootstrap`, see [`start_launchd`]), `schtasks /Run`).
fn start_via_manager(
    r: &dyn Runner,
    manager: Manager,
    name: &str,
    path: &Path,
) -> Result<(), ServiceError> {
    match manager {
        Manager::Systemd => service::exec_ok(
            r,
            "systemctl",
            &service::os_args(&["--user", "start", &format!("{name}.service")]),
        ),
        Manager::Launchd => start_launchd(r, name, path),
        Manager::TaskScheduler => {
            service::exec_ok(r, "schtasks", &service::os_args(&["/Run", "/TN", name]))
        }
    }
}

/// `launchctl kickstart gui/<uid>/<label>` starts an *already-loaded* agent. `service install --no-start` writes
/// the plist (so `service status` reports it `registered`) but never loads it into launchd — real launchd only
/// picks it up at the next login — so `kickstart` on such a service fails with ESRCH (3, "not loaded"), not
/// success. Falling back to `bootstrap`ing the plist directly in that case loads *and* starts it at once
/// (`RunAtLoad`), matching what `service install` (without `--no-start`) itself does.
fn start_launchd(r: &dyn Runner, name: &str, path: &Path) -> Result<(), ServiceError> {
    let domain = service::launchd::gui_domain();
    match service::exec_ok(
        r,
        "launchctl",
        &service::os_args(&["kickstart", &format!("{domain}/{name}")]),
    ) {
        Err(ServiceError::Command { code: Some(3), .. }) => {
            let args = vec![
                OsString::from("bootstrap"),
                OsString::from(&domain),
                path.as_os_str().to_os_string(),
            ];
            service::exec_ok(r, "launchctl", &args)
        }
        other => other,
    }
}

fn fail_service(out: &Out, e: &ServiceError) -> ! {
    out.fail(
        "E_INTERNAL",
        &e.to_string(),
        json!({ "reason": "service-manager" }),
    )
}

/// The core child's `process` (`{ state: "crashed", reason, since }`) when it crashed in a way the supervisor will
/// not retry on its own: `nextRestartAt: null` (`config-invalid`, `engine-contract`, or a give-up).
fn fatal_crash(status: &Value) -> Option<&Value> {
    let child = core_child(status)?;
    let process = &child["process"];
    (process["state"] == "crashed" && child["nextRestartAt"].is_null()).then_some(process)
}

/// Whether `daemon.start` sent to a running supervisor starts the core (`started` in `daemon start`'s result): only a
/// core that is down, `crashed` or `stopped`. A core that is `starting` (or not spawned yet: a supervisor answers
/// before it spawns its core) is being started by that supervisor, as after a concurrent `daemon start` won the
/// race; the call changes nothing for it, so this invocation started nothing.
fn start_starts_the_core(status: &Value) -> bool {
    matches!(core_state(status), Some("crashed" | "stopped"))
}

/// Polls `daemon.status` until the core child is `ready` or `deadline` passes; `E_CORE_UNAVAILABLE
/// reason=not-ready` on timeout, with the last known status in the document (the brief). A crash the supervisor will
/// not retry fails at once with `reason=core-crashed` and the crash reason (final review M3) instead of waiting out
/// the timeout — except the crash `reset` names (its `process`, `since` included): the one `daemon.start` has just
/// reset, which the supervisor still reports until its scheduler has respawned the core.
fn wait_for_ready(
    out: &Out,
    layout: &Layout,
    timeout: Duration,
    mut last: Value,
    reset: Option<Value>,
) -> Value {
    let deadline = Instant::now() + timeout;
    loop {
        if core_state(&last) == Some("ready") {
            return last;
        }
        if let Some(process) = fatal_crash(&last).filter(|p| Some(*p) != reset.as_ref()) {
            let reason = process["reason"].as_str().unwrap_or("none").to_string();
            out.fail(
                "E_CORE_UNAVAILABLE",
                &format!("the core crashed: {reason}"),
                json!({ "reason": "core-crashed", "detail": reason, "status": last }),
            );
        }
        if Instant::now() >= deadline {
            out.fail(
                "E_CORE_UNAVAILABLE",
                "the core did not become ready in time",
                json!({ "reason": "not-ready", "status": last }),
            );
        }
        std::thread::sleep(POLL_INTERVAL);
        if let Some(s) = probe_status(layout) {
            last = s;
        }
    }
}

/// `daemon start` (the brief, ruling H3-R4): a supervisor that already answers gets `daemon.start` (a no-op
/// reset unless the core is crashed) and is reported `via: "running"`, `started` only when its core was down
/// ([`start_starts_the_core`]); otherwise a registered service is
/// started through its manager (`via: "service"`), or a fresh supervisor is spawned detached (`via: "spawn"`).
/// A spawn that loses the single-instance race waits for the winner's endpoint instead and answers
/// `started: false, via: "running"`.
pub(crate) fn start(out: &Out, layout: &Layout, no_wait: bool) -> (bool, &'static str, Value) {
    if let Probe::Answered(status) = probe(layout, PROBE_CONNECT_TIMEOUT, PROBE_CALL_TIMEOUT) {
        let already_ready = core_state(&status) == Some("ready");
        let started = start_starts_the_core(&status);
        // A fatal crash reported before the reset below is the one being reset, not a new one.
        let reset = fatal_crash(&status).cloned();
        // A healthy Core can coexist with a failed API (for example before setup installs its payload).
        // Start is idempotent for healthy slots and must also rearm the first-party API slot.
        let _ = call_daemon_start(layout);
        let status = if already_ready || no_wait {
            status
        } else {
            wait_for_ready(out, layout, READY_TIMEOUT, status, reset)
        };
        return (started, "running", status);
    }

    let runner = super::service::runner(out);
    let svc = service::status(runner.as_ref(), layout);
    let mut via = "spawn";
    let mut spawned: Option<std::process::Child> = None;
    if svc.registered {
        via = "service";
        if let Err(e) = start_via_manager(runner.as_ref(), svc.manager, &svc.name, &svc.path) {
            fail_service(out, &e);
        }
    } else {
        let bin = std::env::current_exe().unwrap_or_else(|e| {
            out.fail(
                "E_INTERNAL",
                &format!("cannot locate the plur1bus binary: {e}"),
                json!({}),
            )
        });
        spawned = Some(spawn_supervise(&bin, layout).unwrap_or_else(|e| {
            out.fail(
                "E_INTERNAL",
                &format!("cannot spawn the supervisor: {e}"),
                json!({}),
            )
        }));
    }

    let deadline = Instant::now() + ENDPOINT_TIMEOUT;
    let mut lost_race = false;
    let status = loop {
        if let Probe::Answered(s) = probe(layout, PROBE_CONNECT_TIMEOUT, PROBE_CALL_TIMEOUT) {
            // H3-R4: the endpoint may be up because *we* won the race, or because a concurrent `daemon
            // start`/service start won it first — the winner's pid in the answer tells us which.
            if let Some(child) = spawned.as_ref() {
                if s["supervisor"]["pid"].as_u64() != Some(child.id() as u64) {
                    lost_race = true;
                    via = "running";
                }
            }
            break Some(s);
        }
        if let Some(child) = spawned.as_mut() {
            if let Ok(Some(exit)) = child.try_wait() {
                match exit.code() {
                    Some(3) => {
                        // Our own spawn lost the single-instance race before the winner's endpoint was even
                        // up yet. Keep waiting for it (below) and report as if we had merely found it
                        // running.
                        lost_race = true;
                        via = "running";
                    }
                    other => {
                        // Any other exit (a usage error, a set-up failure, a panic) means this spawn is not
                        // going to become the supervisor: say so now instead of waiting out the full
                        // endpoint timeout on an already-dead process.
                        let detail = match other {
                            Some(code) => format!("supervise exited with code {code}"),
                            None => "supervise exited via a signal".to_string(),
                        };
                        out.fail(
                            "E_CORE_UNAVAILABLE",
                            &format!("the spawned supervisor did not start: {detail}"),
                            json!({ "reason": "supervisor-exited", "detail": detail }),
                        );
                    }
                }
            }
        }
        if Instant::now() >= deadline {
            break None;
        }
        std::thread::sleep(POLL_INTERVAL);
    };
    let Some(status) = status else {
        out.fail(
            "E_CORE_UNAVAILABLE",
            "the supervisor did not become reachable in time",
            json!({ "reason": "not-ready" }),
        );
    };

    let started = !lost_race;
    let status = if no_wait || core_state(&status) == Some("ready") {
        status
    } else {
        wait_for_ready(out, layout, READY_TIMEOUT, status, None)
    };
    (started, via, status)
}

fn call_daemon_start(layout: &Layout) -> Result<Value, ()> {
    let token = supervisor::read_token(layout).ok_or(())?;
    let opts = ConnectOptions {
        connect_timeout: PROBE_CONNECT_TIMEOUT,
        call_timeout: PROBE_CALL_TIMEOUT,
        endpoint: Endpoint::Supervisor,
        expected_server_pid: None, // set by connect_recorded
    };
    let address = supervisor_address(&layout.home, platform_str());
    let mut client = super::connect_recorded(layout, &address, &token, opts).map_err(drop)?;
    client.call("daemon.start", json!({})).map_err(drop)
}

/// `daemon stop`: see [`stop_supervisor`]. Nothing running: `{ stopped: false, wasRunning: false }`, exit 0.
fn do_stop(out: &Out, layout: &Layout, budget_ms: Option<u64>) -> (bool, bool) {
    match stop_supervisor(layout, budget_ms) {
        Stop::NotRunning => (false, false),
        Stop::Stopped(stopped) => (stopped, true),
        Stop::Refused(e) => out.from_rpc_error(&e),
        Stop::Unresponsive { pid } => fail_unresponsive(out, layout, pid),
    }
}

/// What [`stop_supervisor`] found and did.
pub(crate) enum Stop {
    /// Proven, see [`proven_not_running`].
    NotRunning,
    /// It took `daemon.stop`, or went away while being asked; `true`: it is gone.
    Stopped(bool),
    Refused(RpcError),
    /// Something is there and did not answer within the stop budget. Nothing was stopped.
    Unresponsive {
        pid: Option<u32>,
    },
}

impl Stop {
    /// The one sentence for [`Stop::Unresponsive`], with what to do about it. Without a living pid it cannot say who
    /// holds the lock: `backup` and `module` take the same one.
    pub(crate) fn unresponsive_message(layout: &Layout, pid: Option<u32>) -> String {
        match pid {
            Some(pid) => format!(
                "a supervisor is running (pid {pid}) but does not answer; nothing was stopped. Try again, see {}, \
                 or end that process yourself and run the command again",
                layout.logs().join("supervisor.log").display()
            ),
            None => format!(
                "the supervisor or another plur1bus command (backup, module) holds {} and no supervisor answers; \
                 nothing was stopped. Try again once it is done",
                layout.supervisor_lock().display()
            ),
        }
    }
}

pub(crate) fn fail_unresponsive(out: &Out, layout: &Layout, pid: Option<u32>) -> ! {
    out.fail(
        "E_LOCKED",
        &Stop::unresponsive_message(layout, pid),
        json!({ "reason": "supervisor-unresponsive", "pid": pid }),
    )
}

/// The lock decides: the supervisor holds it from before it writes its pid file until it has removed it, and the
/// system releases it when the process dies. Only without a lock file (`run/` emptied under a running supervisor)
/// does the pid file count; with one, a number that was given out again means nothing.
pub(crate) fn proven_not_running(layout: &Layout) -> bool {
    supervisor_lock_available(layout)
        && (layout.supervisor_lock().exists() || living_supervisor_pid(layout).is_none())
}

fn living_supervisor_pid(layout: &Layout) -> Option<u32> {
    layout
        .recorded_pid(Endpoint::Supervisor)
        .filter(|pid| crate::proc::pid_alive(*pid))
}

/// Asks the running supervisor to stop (`daemon.stop`) and waits up to `budget + 10 s` for `run/supervisor.pid` to
/// disappear and its single-instance lock to be released. One that does not answer is asked again until the stop
/// budget is over; it is never ended from here. Also used by `service uninstall` on Windows, where Task Scheduler's
/// own `/End` can only terminate the process, and by `uninstall`.
pub(crate) fn stop_supervisor(layout: &Layout, budget_ms: Option<u64>) -> Stop {
    let budget = Duration::from_millis(budget_ms.unwrap_or(DEFAULT_STOP_BUDGET_MS));
    let deadline = Instant::now() + budget;
    let address = supervisor_address(&layout.home, platform_str());
    let params = match budget_ms {
        Some(b) => json!({ "budgetMs": b }),
        None => json!({}),
    };
    let mut seen = false;
    loop {
        if let Some(token) = supervisor::read_token(layout) {
            let opts = ConnectOptions {
                connect_timeout: STOP_CONNECT_TIMEOUT,
                call_timeout: Duration::from_secs(5),
                endpoint: Endpoint::Supervisor,
                expected_server_pid: None, // set by connect_recorded
            };
            if let Ok(mut client) = super::connect_recorded(layout, &address, &token, opts) {
                match client.call("daemon.stop", params.clone()) {
                    Ok(_) => {
                        let deadline = Instant::now() + budget + STOP_GRACE;
                        return Stop::Stopped(wait_for_supervisor_exit(layout, deadline));
                    }
                    Err(e @ RpcError::Call { .. }) => return Stop::Refused(e),
                    Err(_) => {}
                }
            }
        }
        // Asked only after a failed attempt: the check takes the lock for an instant.
        if proven_not_running(layout) {
            return if seen {
                Stop::Stopped(true)
            } else {
                Stop::NotRunning
            };
        }
        seen = true;
        if Instant::now() >= deadline {
            return Stop::Unresponsive {
                pid: living_supervisor_pid(layout),
            };
        }
        std::thread::sleep(STOP_RETRY_INTERVAL);
    }
}

fn wait_for_supervisor_exit(layout: &Layout, deadline: Instant) -> bool {
    loop {
        if !layout.supervisor_pid().exists() && supervisor_lock_available(layout) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}

fn supervisor_lock_available(layout: &Layout) -> bool {
    let lock = match std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(layout.supervisor_lock())
    {
        Ok(lock) => lock,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return true,
        Err(_) => return false,
    };
    matches!(lock.try_lock(), Ok(()))
}

pub fn run(out: &Out, layout: &Layout, cmd: DaemonCmd) {
    match cmd {
        DaemonCmd::Start { no_wait } => {
            super::update_apply::recover_at_start(layout);
            let (started, via, status) = start(out, layout, no_wait);
            let (engine_ready, status) = if no_wait {
                (None, status)
            } else {
                wait_for_engine(layout, status)
            };
            let note = describe_engine(engine_ready, &status);
            let mut document = json!({ "started": started, "via": via, "status": status });
            if let Some(ready) = engine_ready {
                document["engineReady"] = json!(ready);
            }
            out.ok("daemon.start/1", &document, || {
                format!(
                    "{} (via {via}){note}",
                    if started {
                        "started"
                    } else {
                        "already running"
                    }
                )
            });
        }
        DaemonCmd::Stop { budget_ms } => {
            let (stopped, was_running) = do_stop(out, layout, budget_ms);
            out.ok(
                "daemon.stop/1",
                &json!({ "stopped": stopped, "wasRunning": was_running }),
                || {
                    if !was_running {
                        "not running".to_string()
                    } else if stopped {
                        "stopped".to_string()
                    } else {
                        "stop requested, still shutting down".to_string()
                    }
                },
            );
        }
        DaemonCmd::Restart => {
            let (stopped, was_running) = do_stop(out, layout, None);
            if was_running && !stopped {
                // Starting now would only meet the one that is still going.
                out.fail(
                    "E_LOCKED",
                    "the supervisor took the stop request and is still shutting down; nothing was started. \
                     Run `plur1bus daemon restart` again in a moment",
                    json!({ "reason": "supervisor-still-running" }),
                );
            }
            let (started, via, status) = start(out, layout, false);
            let (engine_ready, status) = wait_for_engine(layout, status);
            let note = describe_engine(engine_ready, &status);
            let mut document = json!({
                "stopped": stopped,
                "wasRunning": was_running,
                "started": started,
                "via": via,
                "status": status,
            });
            if let Some(ready) = engine_ready {
                document["engineReady"] = json!(ready);
            }
            out.ok("daemon.restart/1", &document, || {
                format!("restarted (via {via}){note}")
            });
        }
        DaemonCmd::Status => {
            let runner = super::service::runner(out);
            let svc = service::status(runner.as_ref(), layout);
            let (supervisor, children, cpu) =
                status_parts(probe(layout, PROBE_CONNECT_TIMEOUT, PROBE_CALL_TIMEOUT));
            let shared_memory = core_shared_memory(layout);
            let mut doc = json!({ "supervisor": supervisor, "children": children, "service": svc });
            if let (Some(obj), Some(s)) = (doc.as_object_mut(), &shared_memory) {
                obj.insert("sharedMemory".to_string(), s.clone());
            }
            if let (Some(obj), false) = (doc.as_object_mut(), cpu.is_null()) {
                obj.insert("cpu".to_string(), cpu.clone());
            }
            out.ok("daemon.status/1", &doc, || {
                let mut lines = vec![
                    format!(
                        "supervisor: {}",
                        supervisor["process"]["state"].as_str().unwrap_or("unknown")
                    ),
                    format!("core (core): {}", core_line(&supervisor, &children)),
                ];
                // One line per child with its kind: the core above, then every module.
                lines.extend(
                    children
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|c| c["kind"] == "module")
                        .map(|c| {
                            format!(
                                "{} ({}): {}",
                                c["role"].as_str().unwrap_or("?"),
                                c["kind"].as_str().unwrap_or("module"),
                                describe_child_state(c)
                            )
                        }),
                );
                lines.extend([format!(
                    "service: {} ({})",
                    if svc.registered {
                        "registered"
                    } else {
                        "not registered"
                    },
                    svc.manager.as_str()
                )]);
                if let Some(s) = &shared_memory {
                    lines.push(format!("shared memory: {}", describe_shared_memory(s)));
                }
                if !cpu.is_null() {
                    lines.push(format!("cpu: {}", describe_cpu(&cpu)));
                }
                lines.join("\n")
            });
        }
    }
}

/// `daemon status --json` (ruling H3-R25): the supervisor's own entry always sits at `supervisor` (`{ process: {
/// state, … }, instanceId?, pid?, uptimeMs? }`) and the children always at `children`, whether the supervisor
/// answered, is not running or is unresponsive — never the nested `daemon.status` result. The third part is the
/// supervisor's `cpu` (`supervisor.maxCores`), null when it did not answer or predates it.
fn status_parts(probe: Probe) -> (Value, Value, Value) {
    match probe {
        Probe::Answered(mut v) => {
            let children = match v["children"].take() {
                Value::Null => json!([]),
                c => c,
            };
            (v["supervisor"].take(), children, v["cpu"].take())
        }
        Probe::NotRunning => (
            json!({ "process": { "state": "stopped" } }),
            json!([]),
            Value::Null,
        ),
        Probe::Unresponsive => (
            json!({ "process": { "state": "degraded", "reason": "unresponsive" } }),
            json!([]),
            Value::Null,
        ),
    }
}

/// The `daemon status` human line for `daemon.status.cpu`: how many of the detected cores every PLUR1BUS process may
/// use, and why a configured limit does not hold.
fn describe_cpu(cpu: &Value) -> String {
    let n = |k: &str| cpu[k].as_u64().unwrap_or(0);
    let (detected, effective, max) = (n("detected"), n("effective"), n("maxCores"));
    let reason = cpu["reason"].as_str().unwrap_or("unknown");
    match cpu["state"].as_str() {
        Some("limited") => format!("{effective} of {detected} cores (supervisor.maxCores)"),
        Some("unsupported") => {
            format!("all {detected} cores; supervisor.maxCores {max} is not enforced: {reason}")
        }
        Some("failed") => format!(
            "{effective} of {detected} cores; supervisor.maxCores {max} could not be applied: {reason}"
        ),
        _ => format!("all {detected} cores"),
    }
}

/// The `core:` line of `daemon status`: `<state>[: reason][; restart in …]`, the same wording [`describe_core`]
/// gives every core-unavailable document, minus its `core ` prefix. `unknown` while no supervisor answers.
fn core_line(supervisor: &Value, children: &Value) -> String {
    let answered = supervisor.get("pid").is_some();
    if !answered {
        return "unknown (the supervisor is not answering)".to_string();
    }
    let text = describe_core(&json!({ "children": children }));
    text.strip_prefix("core ").unwrap_or(&text).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_start_on_a_running_supervisor_starts_only_a_core_that_is_down() {
        let with = |state: &str| json!({ "children": [{ "role": "core", "kind": "core", "process": { "state": state } }] });
        for state in ["crashed", "stopped"] {
            assert!(start_starts_the_core(&with(state)), "{state}");
        }
        // A concurrent `daemon start` that lost the race finds the winner's core starting (or not spawned yet).
        for state in ["starting", "ready", "degraded", "orphaned", "stopping"] {
            assert!(!start_starts_the_core(&with(state)), "{state}");
        }
        assert!(!start_starts_the_core(&json!({ "children": [] })));
    }

    #[test]
    fn the_core_is_found_among_module_children_whatever_its_position() {
        let status = json!({ "children": [
            { "role": "fixture", "kind": "module", "process": { "state": "crashed", "reason": "manifest-invalid" } },
            { "role": "core", "kind": "core", "process": { "state": "ready" } },
        ] });
        assert_eq!(core_child(&status).unwrap()["role"], "core");
        assert_eq!(describe_core(&status), "core ready");
        assert_eq!(
            describe_child_state(&status["children"][0]),
            "crashed: manifest-invalid"
        );
        // A supervisor before 1.3.0: no kind, only the core.
        let old = json!({ "children": [{ "role": "core", "process": { "state": "ready" } }] });
        assert_eq!(core_child(&old).unwrap()["role"], "core");
        let only_modules = json!({ "children": [{ "role": "fixture", "kind": "module", "process": { "state": "ready" } }] });
        assert!(core_child(&only_modules).is_none());
        // RE-D172 (B1): the engine, the tools and the API are not the core, wherever they are listed.
        let engine_first = json!({ "children": [
            { "role": "engine", "kind": "engine", "process": { "state": "crashed", "reason": "lock-held" } },
            { "role": "core", "kind": "core", "process": { "state": "starting" } },
        ] });
        assert_eq!(core_child(&engine_first).unwrap()["role"], "core");
        assert!(!start_starts_the_core(&engine_first));
        assert_eq!(describe_core(&engine_first), "core starting");
        let no_core = json!({ "children": [
            { "role": "engine", "kind": "engine", "process": { "state": "ready" } },
            { "role": "tools", "kind": "tools", "process": { "state": "ready" } },
        ] });
        assert!(core_child(&no_core).is_none());
    }

    #[test]
    fn describe_core_names_every_state() {
        let child = |extra: Value| {
            let mut v = json!({ "process": { "state": "ready" }, "restarts": 0 });
            merge(&mut v, extra);
            json!({ "children": [v] })
        };
        fn merge(a: &mut Value, b: Value) {
            if let (Some(a), Some(b)) = (a.as_object_mut(), b.as_object()) {
                for (k, v) in b {
                    a.insert(k.clone(), v.clone());
                }
            }
        }
        assert_eq!(describe_core(&json!({ "children": [] })), "core starting");
        assert_eq!(
            describe_core(&child(json!({ "process": { "state": "ready" } }))),
            "core ready"
        );
        assert_eq!(
            describe_core(&child(
                json!({ "process": { "state": "degraded", "reason": "unresponsive" } })
            )),
            "core degraded: unresponsive"
        );
        assert_eq!(
            describe_core(&child(json!({
                "process": { "state": "crashed", "reason": "config-invalid" },
                "nextRestartAt": Value::Null
            }))),
            "core crashed: config-invalid"
        );
        let now = supervisor::now_ms();
        let d = describe_core(&child(json!({
            "process": { "state": "crashed", "reason": "lock-held" },
            "restarts": 2,
            "nextRestartAt": now + 500
        })));
        assert!(d.starts_with("core crashed: lock-held; restart in "), "{d}");
        assert!(d.ends_with(" ms"), "{d}");
    }

    #[test]
    fn status_parts_keep_the_same_paths_in_every_case() {
        // Ruling H3-R25: `supervisor.process.state` and `children` sit at the same path whatever the probe found.
        let answered = json!({
            "supervisor": { "process": { "state": "ready", "since": 1 }, "instanceId": "i", "pid": 7, "uptimeMs": 5 },
            "cpu": { "detected": 8, "maxCores": 4, "effective": 4, "state": "limited" },
            "children": [{ "role": "core", "process": { "state": "ready" } }]
        });
        let (sup, children, cpu) = status_parts(Probe::Answered(answered));
        assert_eq!(sup["process"]["state"], "ready");
        assert_eq!(sup["pid"], 7);
        assert_eq!(children[0]["role"], "core");
        assert_eq!(core_line(&sup, &children), "ready");
        assert_eq!(cpu["state"], "limited");

        let (sup, children, cpu) = status_parts(Probe::NotRunning);
        assert_eq!(sup["process"]["state"], "stopped");
        assert_eq!(children, json!([]));
        assert!(core_line(&sup, &children).starts_with("unknown"));
        assert!(cpu.is_null());

        let (sup, children, cpu) = status_parts(Probe::Unresponsive);
        assert_eq!(sup["process"]["state"], "degraded");
        assert_eq!(sup["process"]["reason"], "unresponsive");
        assert_eq!(children, json!([]));
        assert!(cpu.is_null());
    }

    #[test]
    fn the_cpu_line_names_the_limit_or_every_core() {
        let cpu = |state: &str, effective: u64, reason: Option<&str>| {
            let mut v =
                json!({ "detected": 8, "maxCores": 4, "effective": effective, "state": state });
            if let Some(r) = reason {
                v["reason"] = json!(r);
            }
            v
        };
        assert_eq!(
            describe_cpu(&cpu("limited", 4, None)),
            "4 of 8 cores (supervisor.maxCores)"
        );
        assert_eq!(
            describe_cpu(
                &json!({ "detected": 8, "maxCores": 0, "effective": 8, "state": "unlimited" })
            ),
            "all 8 cores"
        );
        assert_eq!(
            describe_cpu(&cpu("unsupported", 8, Some("no binding here"))),
            "all 8 cores; supervisor.maxCores 4 is not enforced: no binding here"
        );
        assert_eq!(
            describe_cpu(&cpu("failed", 8, Some("cannot bind process 1"))),
            "8 of 8 cores; supervisor.maxCores 4 could not be applied: cannot bind process 1"
        );
    }

    #[test]
    fn stop_waits_for_the_supervisor_lock_after_its_pid_file_is_removed() {
        let tmp = tempfile::tempdir().unwrap();
        let layout = Layout::new(tmp.path().to_path_buf());
        std::fs::create_dir_all(layout.run()).unwrap();
        let lock_path = layout.supervisor_lock();
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(lock_path)
            .unwrap();
        lock.try_lock().unwrap();

        let releaser = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            drop(lock);
        });
        let started = Instant::now();
        assert!(wait_for_supervisor_exit(
            &layout,
            started + Duration::from_secs(2)
        ));
        assert!(started.elapsed() >= Duration::from_millis(80));
        releaser.join().unwrap();
    }

    /// A recorded call as `service::fake::FakeRunner`'s `calls.jsonl` stores it.
    fn calls(dir: &Path) -> Vec<Value> {
        std::fs::read_to_string(dir.join("calls.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn verbs(dir: &Path) -> Vec<String> {
        calls(dir)
            .iter()
            .map(|c| c["args"][0].as_str().unwrap_or_default().to_string())
            .collect()
    }

    /// `start_via_manager`/`start_launchd` against `FakeRunner` directly (not a subprocess), so this runs
    /// identically on Linux, macOS and Windows CI regardless of which manager the *host* actually has — unlike
    /// `tests/daemon.rs`'s `daemon_start_uses_a_registered_service_instead_of_spawning`, which only ever exercises
    /// the current host's own manager.
    #[test]
    fn start_launchd_falls_back_to_bootstrap_for_a_service_installed_without_start() {
        use crate::service::fake::FakeRunner;

        let tmp = tempfile::tempdir().unwrap();
        let fake = FakeRunner::new(tmp.path().to_path_buf());
        let name = "dev.plur1bus.supervisor-test";
        let plist = tmp.path().join(format!("{name}.plist"));
        std::fs::write(&plist, "x").unwrap();

        // Mirrors `service install --no-start`: the plist exists (so `service::status` reports the service
        // `registered`) but was never loaded into launchd (`launchd::install` only runs `bootout`/`bootstrap`
        // when `start` is true) — a real `launchctl kickstart` on it fails with ESRCH (3, "not loaded").
        assert_eq!(service::launchd::status(&fake, name, &plist), (true, false));

        let before = verbs(tmp.path()).len();
        start_launchd(&fake, name, &plist).unwrap();

        assert_eq!(&verbs(tmp.path())[before..], ["kickstart", "bootstrap"]);
        assert_eq!(service::launchd::status(&fake, name, &plist), (true, true));
    }

    #[test]
    fn start_launchd_kickstarts_an_already_loaded_service_without_a_fallback() {
        use crate::service::fake::FakeRunner;

        let tmp = tempfile::tempdir().unwrap();
        let fake = FakeRunner::new(tmp.path().to_path_buf());
        let name = "dev.plur1bus.supervisor-test";
        let plist = tmp.path().join(format!("{name}.plist"));
        std::fs::write(&plist, "x").unwrap();
        service::launchd::install(&fake, name, &plist, true).unwrap();
        assert_eq!(service::launchd::status(&fake, name, &plist), (true, true));

        let before = verbs(tmp.path()).len();
        start_launchd(&fake, name, &plist).unwrap();

        // No `bootstrap` fallback needed: `kickstart` alone succeeded on an already-loaded agent.
        assert_eq!(&verbs(tmp.path())[before..], ["kickstart"]);
    }

    #[test]
    fn start_via_manager_issues_the_expected_command_per_manager() {
        use crate::service::fake::FakeRunner;

        let systemd_tmp = tempfile::tempdir().unwrap();
        let fake = FakeRunner::new(systemd_tmp.path().to_path_buf());
        fake.run(
            "systemctl",
            &service::os_args(&["--user", "enable", "p1b.service"]),
        )
        .unwrap();
        let path = systemd_tmp.path().join("p1b.service");
        start_via_manager(&fake, Manager::Systemd, "p1b", &path).unwrap();
        assert_eq!(
            calls(systemd_tmp.path()).last().unwrap(),
            &json!({ "program": "systemctl", "args": ["--user", "start", "p1b.service"] })
        );

        let schtasks_tmp = tempfile::tempdir().unwrap();
        let fake = FakeRunner::new(schtasks_tmp.path().to_path_buf());
        fake.run(
            "schtasks",
            &service::os_args(&["/Create", "/XML", "x.xml", "/TN", "p1b", "/F"]),
        )
        .unwrap();
        let path = schtasks_tmp.path().join("p1b.xml");
        start_via_manager(&fake, Manager::TaskScheduler, "p1b", &path).unwrap();
        assert_eq!(
            calls(schtasks_tmp.path()).last().unwrap(),
            &json!({ "program": "schtasks", "args": ["/Run", "/TN", "p1b"] })
        );
    }
}
