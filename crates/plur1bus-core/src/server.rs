//! The front door's listener and connections (P4-10): `run/core.sock` (`0600` in a `0700` `run/`, a stale socket probed
//! and removed first) or the Windows pipe with the explicit user-and-SYSTEM DACL of `plur1bus_rpc::server_transport`
//! (closing ADR-012 deviation C2 for the core's own pipe), NDJSON framing with 4 MiB lines, a 16 MiB back-pressure limit
//! per client, the 30 s authentication deadline, and the route table that decides native or relay before any dispatch.
//!
//! Before `core.auth` everything is answered here, exactly as module-api's `RpcServer` answers it (API delegation, request
//! validation, `auth-required`). After it, the method table ([`crate::route`]) decides:
//! - `core.auth` again (a re-authentication): the front door verifies the client's credentials, then opens the client's
//!   link with them and the link credential, and answers with its own `pid` and `instanceId` and the union of native and
//!   relayed methods as capabilities (the first handshake takes the same path);
//! - `bridge.*`: native, for the legacy core's own connection only;
//! - `core.status`, `core.adopt`, `core.shutdown`, `events.subscribe`, `events.unsubscribe`: relayed so the legacy core
//!   still runs its admission and RBAC on them, and completed here: the status names the front door's process, an
//!   adoption makes the client connection the front door's lifeline, an accepted shutdown stops the front door, and an
//!   owner's subscriptions are kept for the front door's own `core.state`;
//! - the native set (`route::NATIVE`): module-api's admission here, then the generated dispatcher, with the RBAC guard
//!   inside every native method (`native.rs`);
//! - the engine's set (`route::ENGINE_NATIVE`, P4-20 flip B2): for an engine connection only, after the check
//!   module-api makes before every request of one, that its token is still the one in `run/engine.token`
//!   ([`native_engine`]); for every other caller relayed;
//! - everything else, known or unknown: relayed byte for byte on the client's link.
use crate::auth::{self, Caller, Refusal, Secret};
use crate::events::{self, Sub};
use crate::frame::{self, Line, RpcErr, MAX_PENDING_BYTES};
use crate::lifecycle::{self, relock, Event, Lifeline, ProcessState, Timings};
use crate::peek;
use crate::relay::Link;
use crate::route::{self, Kind, Route};
use crate::run_files::{self, RunFiles};
use plur1bus_rpc::server::{compile, findings, pruned_root, schema};
use plur1bus_rpc::server_transport::{Accepted, Listener};
use plur1bus_rpc::transport::Stream;
use serde_json::value::RawValue;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, VecDeque};
use std::io::{self, BufReader, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// The prefix of the request ids the front door sends on a link ([`Link::next_id`]); refused from a client.
const FRONT_DOOR_ID_PREFIX: &str = "fd-";

/// An unauthenticated connection is closed after this long (`authIdleMs`).
pub const AUTH_IDLE: Duration = Duration::from_secs(30);
/// At most this many client connections at once; more are closed on accept (each costs threads, not a Node socket). The
/// descriptors can lower it ([`Capacity`]).
pub const MAX_CONNECTIONS: usize = 512;
/// At most this many connections wait for their handshake at once; the oldest is ended to make room for a new one.
pub const MAX_UNAUTHENTICATED: usize = 64;
/// Descriptors an authenticated client holds in the front door: its socket, and its link's three (writer, reader,
/// closer).
const DESCRIPTORS_PER_CLIENT: u64 = 4;
/// Descriptors kept for everything else: stdio, the listener, the lock, the control link, the legacy core's pipes, the
/// signal pipe, run files being written.
const RESERVED_DESCRIPTORS: u64 = 64;

/// How many client connections the front door takes at once (P4-10 security review M2), from its open-file limit
/// (raised to the hard limit at start, as Node raises it for the TypeScript core).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capacity {
    /// Connections at once, at most [`MAX_CONNECTIONS`].
    pub connections: usize,
    /// Of those, connections still before their handshake; a new one beyond it ends the oldest of them.
    pub unauthenticated: usize,
    /// The soft open-file limit it is derived from; `None` where there is none (Windows).
    pub open_files: Option<u64>,
}

impl Capacity {
    /// The capacity a soft open-file limit allows.
    pub fn for_open_files(open_files: Option<u64>) -> Capacity {
        let connections = open_files.map_or(MAX_CONNECTIONS, |limit| {
            usize::try_from(limit.saturating_sub(RESERVED_DESCRIPTORS) / DESCRIPTORS_PER_CLIENT)
                .unwrap_or(usize::MAX)
                .clamp(1, MAX_CONNECTIONS)
        });
        Capacity {
            connections,
            unauthenticated: MAX_UNAUTHENTICATED.min(connections / 2).max(1),
            open_files,
        }
    }
}

/// Whether an error is the descriptor table being full (`EMFILE`, `ENFILE`).
fn out_of_descriptors(e: &io::Error) -> bool {
    cfg!(unix) && matches!(e.raw_os_error(), Some(23 | 24))
}
/// How long the accept loop waits for the slot of a connection it ended at the connection limit.
const SLOT_WAIT: Duration = Duration::from_millis(200);
/// The longest a handshake waits for the legacy core's answer.
const LINK_AUTH_TIMEOUT: Duration = Duration::from_secs(30);
const THREAD_STACK: usize = 512 * 1024;

/// Where [`log`] writes besides stderr: the front door's log, while one is installed.
static FRONT_LOG: std::sync::RwLock<Option<Arc<crate::front_log::FrontLog>>> =
    std::sync::RwLock::new(None);

#[cfg(test)]
thread_local! {
    /// Test seam: every line [`log`] was given on this thread (level, message, fields), oldest first.
    static LOGGED: std::cell::RefCell<Vec<(String, String, Value)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Test seam: the lines [`log`] was given on this thread since the last call, oldest first.
#[cfg(test)]
pub(crate) fn take_logged() -> Vec<(String, String, Value)> {
    LOGGED.with(|logged| std::mem::take(&mut *logged.borrow_mut()))
}

/// Installs (or, with `None`, withdraws) the log that [`log`] also writes to (P4D-7).
pub fn set_front_log(log: Option<Arc<crate::front_log::FrontLog>>) {
    *FRONT_LOG
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = log;
}

/// One-line diagnostics, never a credential: on stderr (`plur1bus-core: <level> <message> <fields>`) and, while a
/// front-door log is installed, as a line of `logs/core.log`. Both copies are masked with the values of the legacy
/// core's redaction registry (P4-20 flip A): no caller puts a value into a line, and should a text from elsewhere
/// (a code the legacy core sent) be one, it does not leave the process in the clear.
#[allow(clippy::needless_pass_by_value)] // callers build the fields in place
pub fn log(level: &str, message: &str, fields: Value) {
    #[cfg(test)]
    LOGGED.with(|logged| {
        logged
            .borrow_mut()
            .push((level.to_owned(), message.to_owned(), fields.clone()));
    });
    let line = if fields.is_null() {
        format!("plur1bus-core: {level} {message}\n")
    } else {
        format!("plur1bus-core: {level} {message} {fields}\n")
    };
    let front_log = FRONT_LOG
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let line = match &front_log {
        Some(front_log) => front_log.mask(&line),
        None => line,
    };
    let _ = io::stderr().lock().write_all(line.as_bytes());
    if let Some(front_log) = front_log {
        front_log.write(level, message, &fields);
    }
}

/// The params and result validators of every `x-server: "core"` method, compiled from pruned schema roots (P4-03). The
/// front door itself compiles only the few it runs ([`Checks`]); the packages that serve methods natively build these.
pub fn validators() -> Result<plur1bus_rpc::server::Validators, String> {
    plur1bus_rpc::server::Validators::for_server("core")
}

/// The validators the front door runs itself, compiled once from pruned roots of the RPC schema.
pub struct Checks {
    request: jsonschema::Validator,
    auth_params: jsonschema::Validator,
    status_result: jsonschema::Validator,
    adopt_result: jsonschema::Validator,
    hello_params: jsonschema::Validator,
    hello_result: jsonschema::Validator,
    audit_params: jsonschema::Validator,
    audit_result: jsonschema::Validator,
    shadow_params: jsonschema::Validator,
}

impl Checks {
    /// Compiles them; an error is a schema bug and fails the start.
    pub fn new() -> Result<Checks, String> {
        let s = schema();
        let part = |method: &str, part: &str| {
            compile(&pruned_root(s, &s["$defs"]["methods"][method][part]))
                .map_err(|e| format!("{method} {part}: {e}"))
        };
        Ok(Checks {
            request: compile(&pruned_root(s, &json!({"$ref": "#/$defs/Request"})))?,
            auth_params: part("core.auth", "params")?,
            status_result: part("core.status", "result")?,
            adopt_result: part("core.adopt", "result")?,
            hello_params: part("bridge.hello", "params")?,
            hello_result: part("bridge.hello", "result")?,
            audit_params: part("audit.verify", "params")?,
            audit_result: part("audit.verify", "result")?,
            shadow_params: part(crate::shadow::METHOD, "params")?,
        })
    }
}

/// `validateParams`: `_meta` is not a method field (D111).
fn without_meta(params: &Value) -> Value {
    let mut p = params.clone();
    if let Some(map) = p.as_object_mut() {
        map.remove("_meta");
    }
    p
}

/// What the front door holds for its whole life.
pub struct FrontDoor {
    /// The run files.
    pub files: RunFiles,
    /// The instance id (`--instance`, or a fresh one).
    pub instance: String,
    /// This process.
    pub pid: u32,
    started: Instant,
    core_token: Secret,
    api_token: Secret,
    link_token: Secret,
    legacy_pid: u32,
    /// The legacy core's `core.auth` result on the control link (its `contract`).
    legacy_contract: String,
    checks: Checks,
    state: Mutex<ProcessState>,
    conns: Mutex<HashMap<u64, Arc<Conn>>>,
    next_conn: AtomicU64,
    live: AtomicUsize,
    accepting: AtomicBool,
    stopping: AtomicBool,
    /// Held while the stop is entered, so that no caller of [`FrontDoor::enter_stopping`] goes on before `stopping` is
    /// queued for the owner subscribers.
    stop_entry: Mutex<()>,
    lifeline: Mutex<Lifeline>,
    events: Mutex<Sender<Event>>,
    /// How many connections it takes.
    pub capacity: Capacity,
    /// Out of descriptors since the last accepted connection (logged once per burst).
    exhausted: AtomicBool,
    /// Unauthenticated connections at their cap since it was last below it (logged once per burst).
    crowded: AtomicBool,
    /// The guard and the stores of the methods served here (`route::NATIVE`).
    native: Arc<crate::native::Native>,
}

/// The credentials the front door wrote into `run/`.
pub struct Credentials {
    /// `run/core.token`.
    pub core: Secret,
    /// `run/api-delegation.token`.
    pub api: Secret,
    /// `run/core-legacy.token`.
    pub link: Secret,
}

impl FrontDoor {
    /// The front door for a running legacy core.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        files: RunFiles,
        instance: String,
        credentials: Credentials,
        legacy_pid: u32,
        legacy_contract: String,
        checks: Checks,
        events: Sender<Event>,
        stdin_lifeline: bool,
        capacity: Capacity,
    ) -> FrontDoor {
        let home = files.home.clone();
        FrontDoor {
            files,
            instance,
            pid: std::process::id(),
            started: Instant::now(),
            core_token: credentials.core,
            api_token: credentials.api,
            link_token: credentials.link,
            legacy_pid,
            legacy_contract,
            checks,
            state: Mutex::new(ProcessState::now("starting")),
            conns: Mutex::new(HashMap::new()),
            next_conn: AtomicU64::new(1),
            live: AtomicUsize::new(0),
            accepting: AtomicBool::new(true),
            stopping: AtomicBool::new(false),
            stop_entry: Mutex::new(()),
            lifeline: Mutex::new(Lifeline {
                connection: None,
                orphaned_since: None,
                generation: u64::from(stdin_lifeline),
            }),
            events: Mutex::new(events),
            capacity,
            exhausted: AtomicBool::new(false),
            crowded: AtomicBool::new(false),
            native: Arc::new(crate::native::Native::new(&home)),
        }
    }

    /// Logs a descriptor shortage once per burst (until a connection is accepted again), with the limit in force.
    fn log_exhaustion(&self, what: &str, e: &io::Error) -> bool {
        if !out_of_descriptors(e) {
            return false;
        }
        if !self.exhausted.swap(true, Ordering::SeqCst) {
            log(
                "warn",
                what,
                json!({"err": e.to_string(), "openFiles": self.capacity.open_files, "maxConnections": self.capacity.connections}),
            );
        }
        true
    }

    /// The connections before their handshake whose `core.auth` has not reached the credential check, oldest first: the
    /// only ones counted against the unauthenticated cap and ended to make room (fix round 1b F5, narrowed by re-review
    /// N1). A connection whose handshake is under way, or that is past it, is never among them, so a flood of sockets
    /// cannot end an owner's handshake while the legacy core verifies it; a socket that only sends other lines (each
    /// answered `auth-required`) stays among them, so it cannot escape the cap either. Every accepted connection is
    /// registered before its thread starts, so the accept loop sees them all.
    fn waiting(&self) -> Vec<Arc<Conn>> {
        let mut waiting: Vec<Arc<Conn>> = self
            .connections()
            .into_iter()
            .filter(|c| {
                let st = relock(&c.state);
                !st.authed && !st.spoke && !st.closing
            })
            .collect();
        waiting.sort_by_key(|c| c.id);
        waiting
    }

    /// Ends the oldest connection still waiting for its handshake; `false` when there is none.
    fn evict_oldest_waiting(&self) -> bool {
        let Some(oldest) = self.waiting().into_iter().next() else {
            return false;
        };
        if !self.crowded.swap(true, Ordering::SeqCst) {
            log(
                "warn",
                "unauthenticated connections at their limit, ending the oldest",
                json!({"limit": self.capacity.unauthenticated, "maxConnections": self.capacity.connections}),
            );
        }
        oldest.evict();
        true
    }

    /// Keeps the connections before their handshake under their cap (security review M2): when it is reached, the oldest
    /// of them ends to make room for the one just accepted, so idle sockets cannot keep an owner from its handshake.
    fn make_room_for_unauthenticated(&self) {
        if self.waiting().len() < self.capacity.unauthenticated {
            self.crowded.store(false, Ordering::SeqCst);
            return;
        }
        self.evict_oldest_waiting();
    }

    /// Takes a connection slot for a connection just accepted (fix round 1b F2). At the limit, the oldest connection still
    /// waiting for its handshake is ended instead of refusing the new one, and the slot is taken once its socket is
    /// closed (its thread ends at once; it is waited for at most [`SLOT_WAIT`]). `false`: every slot is held by a
    /// connection past its handshake.
    fn take_slot(&self) -> bool {
        let until = Instant::now() + SLOT_WAIT;
        let mut evicted = false;
        loop {
            let live = self.live.load(Ordering::SeqCst);
            if live < self.capacity.connections {
                if self
                    .live
                    .compare_exchange(live, live + 1, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
                {
                    return true;
                }
                continue;
            }
            if !evicted {
                if !self.evict_oldest_waiting() {
                    return false;
                }
                evicted = true;
            }
            if Instant::now() >= until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// The current process state.
    pub fn state(&self) -> ProcessState {
        relock(&self.state).clone()
    }

    /// Changes the process state and sends `core.state` to the owner subscribers.
    pub fn set_state(&self, next: ProcessState) {
        let note = frame::encode(
            &json!({"jsonrpc":"2.0","method":"core.state","params":{"process": next.to_json()}}),
        );
        *relock(&self.state) = next;
        for conn in self.connections() {
            let deliver = {
                let st = relock(&conn.state);
                st.authed
                    && !st.closing
                    && st.caller == Some(Caller::Owner)
                    && events::takes_core_state(&st.subs)
            };
            if deliver {
                conn.out.push(note.clone());
            }
        }
    }

    /// Client connections still open.
    pub fn open_connections(&self) -> usize {
        relock(&self.conns).len()
    }

    fn connections(&self) -> Vec<Arc<Conn>> {
        relock(&self.conns).values().cloned().collect()
    }

    /// The legacy core behind this front door, for the native methods that need it after a change (P4-12 flip A2).
    pub fn set_legacy(&self, legacy: Arc<dyn crate::native::LegacyCore>) {
        self.native.set_legacy(legacy);
    }

    /// This process was started for an import maintenance: no method is served here (R-20-34).
    pub fn hold_for_import_maintenance(&self) {
        self.native.hold_for_import_maintenance();
    }

    /// The secret store this front door owns, for the native `secret.*` methods (P4-20 flip B2).
    pub fn set_secrets(&self, store: Arc<crate::secrets::SecretStore>) {
        self.native.set_secrets(store);
    }

    /// The mirror of the legacy core's redaction registry, for the native `logs.query` (P4-20 flip A).
    pub fn set_redaction(&self, mirror: Arc<crate::redaction_mirror::RedactionMirror>) {
        self.native.set_redaction(mirror);
    }

    /// Whether a stop has begun.
    pub fn is_stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }

    /// Marks the stop as begun; `false` when it already was.
    pub fn begin_stop(&self) -> bool {
        !self.stopping.swap(true, Ordering::SeqCst)
    }

    /// Begins the stop and tells the owner subscribers (`stopping`), once; `false` when the stop had begun already. No
    /// caller returns before `stopping` is queued for every owner subscriber still open: a link thread that reads the
    /// legacy core's `stopping` and then the end of its link must not end its client's connection while another thread
    /// that entered the stop first has not reached that connection yet (fix round 1b F7).
    pub fn enter_stopping(&self) -> bool {
        let _entry = relock(&self.stop_entry);
        let first = self.begin_stop();
        if first {
            self.set_state(ProcessState::now("stopping"));
        }
        first
    }

    fn send_event(&self, event: Event) {
        let _ = relock(&self.events).send(event);
    }

    /// Asks the main loop to stop; `budget` `None` is `core.shutdownBudgetMs` as it is when the stop begins.
    pub fn request_stop(&self, budget: Option<Duration>, why: &'static str) {
        self.send_event(Event::Stop {
            budget,
            why,
            ok_code: 0,
        });
    }

    /// The stdin lifeline ended: orphaned unless an adoption replaced it.
    pub fn stdin_lost(&self) {
        let lost = {
            let l = relock(&self.lifeline);
            l.connection.is_none()
        };
        if lost {
            self.orphan();
        }
    }

    fn connection_lost(&self, id: u64) {
        let lost = {
            let mut l = relock(&self.lifeline);
            if l.connection == Some(id) {
                l.connection = None;
                true
            } else {
                false
            }
        };
        if lost {
            self.orphan();
        }
    }

    fn orphan(&self) {
        if self.is_stopping() {
            return;
        }
        let (generation, since) = {
            let mut l = relock(&self.lifeline);
            if l.orphaned_since.is_some() {
                return;
            }
            let since = lifecycle::now_ms();
            l.orphaned_since = Some(since);
            (l.generation, since)
        };
        // `supervisor.graceMs` is live: the grace in force now (task review M1).
        let grace = Timings::read(&self.files.config).grace;
        log(
            "warn",
            "lifeline lost, core orphaned",
            json!({"graceMs": u64::try_from(grace.as_millis()).unwrap_or(u64::MAX)}),
        );
        self.set_state(ProcessState {
            state: "orphaned",
            since,
            reason: None,
        });
        lifecycle::arm_grace(relock(&self.events).clone(), generation, grace);
    }

    /// An adoption made connection `id` the lifeline (`orphan-watch.ts` `watchConnection`).
    fn attach_lifeline(&self, id: u64) {
        let was_orphaned = {
            let mut l = relock(&self.lifeline);
            l.connection = Some(id);
            l.generation += 1;
            l.orphaned_since.take().is_some()
        };
        if was_orphaned && !self.is_stopping() {
            log("info", "lifeline re-attached", Value::Null);
            self.set_state(ProcessState::now("ready"));
        }
    }

    /// Whether the orphan grace of `generation` still applies.
    pub fn grace_applies(&self, generation: u64) -> bool {
        let l = relock(&self.lifeline);
        l.generation == generation && l.orphaned_since.is_some()
    }

    /// Stops accepting and ends every client connection: queued replies are flushed, then the connection is closed; one
    /// still open after `grace` is destroyed.
    pub fn close_connections(&self, grace: Duration) {
        self.accepting.store(false, Ordering::SeqCst);
        for conn in self.connections() {
            conn.end(grace);
        }
    }

    fn patch_status(&self, status: &mut Value) {
        if status.is_object() {
            status["process"] = self.state().to_json();
            status["pid"] = Value::from(self.pid);
            status["instanceId"] = Value::from(self.instance.clone());
            status["uptimeMs"] =
                Value::from(u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX));
        }
    }
}

/// The accept loop: one thread per connection until the front door stops accepting.
pub fn accept_loop(front: &Arc<FrontDoor>, listener: &Listener) {
    let mut failures = 0u32;
    while front.accepting.load(Ordering::SeqCst) {
        let accepted = match listener.accept_timeout(Duration::from_millis(25)) {
            Ok(Some(a)) => {
                failures = 0;
                front.exhausted.store(false, Ordering::SeqCst);
                a
            }
            Ok(None) => continue,
            Err(e) => {
                failures = failures.saturating_add(1);
                if failures == 1 || failures.is_multiple_of(100) {
                    log(
                        "warn",
                        "accept failed",
                        json!({"err": e.to_string(), "consecutive": failures, "openFiles": front.capacity.open_files}),
                    );
                }
                std::thread::sleep(Duration::from_millis(50).saturating_mul(failures.min(20)));
                continue;
            }
        };
        // Room first, then the limit (fix round 1b F2): a connection still waiting for its handshake makes way for the new
        // one, both below its own cap and at the connection limit.
        front.make_room_for_unauthenticated();
        if !front.take_slot() {
            log(
                "warn",
                "connection limit reached, closing a new connection",
                Value::Null,
            );
            (accepted.closer)();
            continue;
        }
        // Registered before its thread starts, so the next accept counts it.
        let id = front.next_conn.fetch_add(1, Ordering::Relaxed);
        let conn = Arc::new(Conn {
            id,
            out: Arc::new(Outbox::new()),
            closer: accepted.closer.clone(),
            state: Mutex::new(ConnState::default()),
        });
        relock(&front.conns).insert(id, conn.clone());
        let f = front.clone();
        let c = conn.clone();
        let spawned = std::thread::Builder::new()
            .name("core-conn".into())
            .stack_size(THREAD_STACK)
            .spawn(move || {
                serve_connection(&f, &c, accepted);
                f.live.fetch_sub(1, Ordering::SeqCst);
            });
        if spawned.is_err() {
            relock(&front.conns).remove(&id);
            (conn.closer)();
            front.live.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// A client's outgoing bytes: a queue drained by its own writer thread, so a slow client never blocks the link that
/// feeds it. More than [`MAX_PENDING_BYTES`] queued disconnects the client (ADR-012 §3, `MAX_PENDING_BYTES`).
struct Outbox {
    inner: Mutex<OutState>,
    ready: Condvar,
}

#[derive(Default)]
struct OutState {
    queue: VecDeque<Vec<u8>>,
    pending: usize,
    ending: bool,
    dead: bool,
}

impl Outbox {
    fn new() -> Self {
        Outbox {
            inner: Mutex::new(OutState::default()),
            ready: Condvar::new(),
        }
    }

    /// Queues `bytes`; `false` when the client is gone or has just been disconnected for not reading.
    fn push(&self, bytes: Vec<u8>) -> bool {
        let mut st = relock(&self.inner);
        if st.dead || st.ending {
            return false;
        }
        st.pending += bytes.len();
        st.queue.push_back(bytes);
        let over = st.pending > MAX_PENDING_BYTES;
        if over {
            st.dead = true;
        }
        drop(st);
        self.ready.notify_all();
        !over
    }
}

/// One client connection.
pub struct Conn {
    id: u64,
    out: Arc<Outbox>,
    closer: Arc<dyn Fn() + Send + Sync>,
    state: Mutex<ConnState>,
}

#[derive(Default)]
struct ConnState {
    audit_verify: Option<Box<plur1bus_audit::chain::verify::Verification>>,
    authed: bool,
    /// A `core.auth` reached the credential check (fix round 1b F5, narrowed by re-review N1): from then on the connection
    /// is never ended to make room for another. Any other line before the handshake leaves it counted and evictable.
    spoke: bool,
    caller: Option<Caller>,
    /// What an API connection's handshake bound it to; `None` for every other caller.
    api: Option<ApiBinding>,
    /// The token an engine connection's handshake presented (module-api's `c.engineToken`); `None` for every other
    /// caller. A method served here for the engine is served only while this is still `run/engine.token`.
    engine_token: Option<Arc<Secret>>,
    link: Option<Arc<Link>>,
    subs: Vec<Sub>,
    intercepts: HashMap<String, Intercept>,
    closing: bool,
}

/// What an API connection's handshake delegation bound the connection to: module-api's `c.api` (the user id and kind of
/// the principal the API acts for, or nobody for the API service itself) and `c.apiTransport`. The legacy core refuses a
/// request of the connection whose delegation names another identity or transport; the front door serves a request
/// natively only when its delegation names this one (P4-12 flip A3).
#[derive(Clone, Debug, PartialEq, Eq)]
struct ApiBinding {
    /// `(userId, kind)` of `api.principal`; `None` without a principal.
    principal: Option<(String, String)>,
    /// `api.transport`.
    transport: Option<String>,
}

impl ApiBinding {
    /// The binding a verified delegation gives.
    fn of(delegation: &Value) -> ApiBinding {
        let member = |key: &str| {
            delegation
                .pointer(&format!("/principal/{key}"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        ApiBinding {
            principal: member("userId").zip(member("kind")),
            transport: delegation
                .get("transport")
                .and_then(Value::as_str)
                .map(str::to_owned),
        }
    }
}

/// A request id as the client wrote it (its raw JSON text, `null` without one), so an answer carries back exactly what the
/// client sent, a lone surrogate included.
#[derive(Clone, Debug, PartialEq, Eq)]
struct RawId(String);

impl RawId {
    fn null() -> Self {
        RawId("null".to_owned())
    }

    /// The member a peek found (`null` when it is absent).
    fn of(raw: Option<&RawValue>) -> Self {
        raw.map_or_else(Self::null, |r| RawId(r.get().to_owned()))
    }

    /// The id of a parsed request (`msg?.id ?? null`, see [`frame::id_of`]).
    fn of_value(id: &Value) -> Self {
        RawId(id.to_string())
    }

    fn is_null(&self) -> bool {
        self.0 == "null"
    }

    /// `{"jsonrpc":"2.0","id":<id>,"<member>":<value>}`, module-api's order.
    fn frame(&self, member: &str, value: &Value) -> Vec<u8> {
        format!(r#"{{"jsonrpc":"2.0","id":{},"{member}":{value}}}"#, self.0).into_bytes()
    }

    /// The answer `msg` with this id in place of the one it carries.
    fn answer(&self, mut msg: Value) -> Vec<u8> {
        if let Some(map) = msg.as_object_mut() {
            map.remove("id");
        }
        let rest = msg.to_string();
        match rest.strip_prefix('{') {
            Some("}") => format!("{{\"id\":{}}}", self.0),
            Some(tail) => format!("{{\"id\":{},{tail}", self.0),
            None => rest,
        }
        .into_bytes()
    }

    /// The answer `text` as written, with this id in place of the one it carries.
    fn splice_into(&self, text: &str) -> Vec<u8> {
        peek::members(text, ["id"])
            .and_then(|[id]| id)
            .and_then(|id| peek::splice(text, id, &self.0))
            .unwrap_or_else(|| text.as_bytes().to_vec())
    }
}

/// A relayed request whose answer the front door completes.
enum Intercept {
    Auth {
        id: RawId,
        caller: Caller,
        /// For an API connection: what its delegation binds the connection to once the legacy core accepts it.
        api: Option<ApiBinding>,
        /// For an engine connection: the token it presented, kept once the legacy core accepts the handshake.
        engine: Option<Arc<Secret>>,
        done: Sender<bool>,
    },
    Status {
        id: RawId,
    },
    Adopt {
        id: RawId,
        nonce: String,
    },
    Shutdown {
        id: RawId,
        budget: Option<u64>,
    },
    Subscribe {
        id: RawId,
        params: Value,
    },
    Unsubscribe {
        id: RawId,
        sub: String,
    },
}

impl Conn {
    fn caller(&self) -> Option<Caller> {
        relock(&self.state).caller
    }

    fn authed(&self) -> bool {
        relock(&self.state).authed
    }

    fn send_raw(&self, mut bytes: Vec<u8>) {
        bytes.push(b'\n');
        if !self.out.push(bytes) && relock(&self.out.inner).dead {
            self.disconnect_slow();
        }
    }

    fn disconnect_slow(&self) {
        let first = {
            let mut st = relock(&self.state);
            !std::mem::replace(&mut st.closing, true)
        };
        if first {
            log(
                "warn",
                "client not reading, disconnecting",
                json!({"connectionId": self.id}),
            );
        }
        (self.closer)();
    }

    #[allow(clippy::needless_pass_by_value)] // every caller builds the error in place
    fn error(&self, id: &RawId, e: RpcErr) {
        self.send_raw(id.frame("error", &e.to_json()));
    }

    /// The legacy core cannot be reached for this connection (it is stopping or gone): the connection ends without a
    /// reply, which is what a client of a TypeScript core that goes away sees (module-api's `closed`, the CLI's
    /// unavailable core). Callers treat that like an unreachable core (a capture is journaled, a recall degrades, the
    /// API admits its import maintenance fallback); a refusal from the front door would read as an answer instead.
    fn legacy_gone(&self) {
        if relock(&self.state).closing {
            return;
        }
        self.end(Duration::from_secs(1));
    }

    /// `replyAndClose`: the error, then the connection ends (destroyed after a second if the peer does not close).
    fn reply_and_close(&self, id: &RawId, e: RpcErr) {
        if relock(&self.state).closing {
            return;
        }
        self.error(id, e);
        self.end(Duration::from_secs(1));
    }

    /// Ends a connection that has not authenticated at once (nothing is queued for it that matters).
    fn evict(&self) {
        relock(&self.state).closing = true;
        (self.closer)();
    }

    /// Ends the connection after its queued bytes are written; destroys it after `grace`.
    fn end(&self, grace: Duration) {
        let link = {
            let mut st = relock(&self.state);
            st.closing = true;
            st.link.clone()
        };
        if let Some(link) = link {
            link.close();
        }
        {
            let mut out = relock(&self.out.inner);
            out.ending = true;
        }
        self.out.ready.notify_all();
        let closer = self.closer.clone();
        let _ = std::thread::Builder::new()
            .name("core-conn-grace".into())
            .stack_size(64 * 1024)
            .spawn(move || {
                std::thread::sleep(grace);
                closer();
            });
    }
}

fn refusal(r: Refusal) -> RpcErr {
    RpcErr::new(r.code, r.message, r.reason)
}

fn serve_connection(front: &Arc<FrontDoor>, conn: &Arc<Conn>, accepted: Accepted) {
    let Accepted {
        reader,
        writer,
        closer,
        drain,
        read_timeout,
        ..
    } = accepted;
    let id = conn.id;
    let out = conn.out.clone();
    let writer_closer = closer.clone();
    let writer_thread = std::thread::Builder::new()
        .name("core-conn-out".into())
        .stack_size(THREAD_STACK)
        .spawn(move || write_loop(&out, writer, drain, &*writer_closer));
    if writer_thread.is_err() {
        closer();
        relock(&front.conns).remove(&id);
        return;
    }
    let deadline = Instant::now() + AUTH_IDLE;
    let mut reader = BufReader::with_capacity(64 * 1024, reader);
    let mut timed = true;
    loop {
        if conn.authed() {
            if timed {
                let _ = read_timeout(None);
                timed = false;
            }
        } else {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || read_timeout(Some(left)).is_err() {
                break;
            }
        }
        match frame::read_line(&mut reader) {
            Ok(Line::Data(bytes)) => handle_line(front, conn, &bytes),
            Ok(Line::TooLong(n)) => {
                conn.reply_and_close(&RawId::null(), frame::line_too_long(n));
                break;
            }
            Ok(Line::Eof) | Err(_) => break,
        }
        if relock(&conn.state).closing {
            break;
        }
    }
    // Flush what is queued, close the link, and destroy the connection after a second if the writer is stuck.
    conn.end(Duration::from_secs(1));
    relock(&front.conns).remove(&id);
    front.connection_lost(id);
    if let Ok(t) = writer_thread {
        let _ = t.join();
    }
}

fn write_loop(
    out: &Outbox,
    mut writer: Box<dyn Write + Send>,
    mut drain: Box<dyn FnMut() + Send>,
    closer: &(dyn Fn() + Send + Sync),
) {
    loop {
        let next = {
            let mut st = relock(&out.inner);
            loop {
                if st.dead {
                    break None;
                }
                if let Some(bytes) = st.queue.pop_front() {
                    st.pending -= bytes.len();
                    break Some(bytes);
                }
                if st.ending {
                    break None;
                }
                st = out.ready.wait(st).unwrap_or_else(|p| p.into_inner());
            }
        };
        match next {
            Some(bytes) => {
                if writer
                    .write_all(&bytes)
                    .and_then(|()| writer.flush())
                    .is_err()
                {
                    relock(&out.inner).dead = true;
                    break;
                }
            }
            None => break,
        }
    }
    drain();
    closer();
}

fn handle_line(front: &Arc<FrontDoor>, conn: &Arc<Conn>, bytes: &[u8]) {
    let authed = conn.authed();
    // After the handshake the front door reads only what it routes on, so a frame goes where the TypeScript core would
    // take it whatever serde_json thinks of the rest (security review M1/L3).
    if authed && conn.caller() != Some(Caller::LegacyCore) {
        return post_auth(front, conn, bytes);
    }
    // Before it, and on the legacy core's bridge connection, the front door answers itself (a lone surrogate escape is a
    // parse error there, P4-10 P4D-3).
    match parse_line(bytes) {
        Ok(msg) if authed => {
            let id = RawId::of_value(&frame::id_of(&msg));
            let method = msg
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            bridge_call(front, conn, &id, &method, &msg);
        }
        Ok(msg) => pre_auth(front, conn, msg),
        Err(_) => conn.error(&RawId::null(), frame::parse_error()),
    }
}

/// A line as the TypeScript server reads it: invalid UTF-8 is replaced by U+FFFD before `JSON.parse` (its decoder does
/// the same), so such a line is answered like any other. A relayed line still goes on as the client wrote it.
fn parse_line(bytes: &[u8]) -> Result<Value, serde_json::Error> {
    match std::str::from_utf8(bytes) {
        Ok(text) => serde_json::from_str(text),
        Err(_) => serde_json::from_str(&String::from_utf8_lossy(bytes)),
    }
}

/// The API delegation of a request as module-api's `dispatch` reads it.
struct Delegation {
    /// `hasApi`: an `api` member at the top (even `null`), or a `core.auth` with `params.api`.
    present: bool,
    /// The top-level `api` member as sent.
    top: Option<Value>,
    /// What is verified: `msg.api ?? params.api` (`null` when neither).
    value: Value,
}

fn api_delegation(msg: &Value) -> Delegation {
    let is_auth = msg.get("method").and_then(Value::as_str) == Some("core.auth");
    let in_params = is_auth
        .then(|| {
            msg.get("params")
                .and_then(Value::as_object)
                .and_then(|p| p.get("api"))
                .cloned()
        })
        .flatten();
    let top = msg.get("api").cloned();
    let present = msg.is_object() && (top.is_some() || in_params.is_some());
    let value = top
        .clone()
        .filter(|v| !v.is_null())
        .or(in_params)
        .unwrap_or(Value::Null);
    Delegation {
        present,
        top,
        value,
    }
}

/// module-api's `validateRequest` refusal: `E_INVALID_PARAMS`, reason `invalid-request`, JSON-RPC −32600, the findings.
fn invalid_request(found: &[String]) -> RpcErr {
    RpcErr::new(
        "E_INVALID_PARAMS",
        "invalid request",
        Some("invalid-request"),
    )
    .detail(found.join("; "))
    .jsonrpc(-32600)
}

/// Whether a request id breaks `$defs/Id` (an integer or a string) as module-api's `validateRequest` reads it (fix round
/// 1b F8): `JSON.parse` makes every number a double, so `1.0`, `1e3` and `-0` are integers and `1.5` or `1e400`
/// (Infinity) are not; an object, an array or a boolean is no id. `null` does not count here: a request without a usable
/// id goes to the legacy core, which answers it, as before.
fn breaks_id_rule(id: &RawValue) -> bool {
    let text = id.get();
    match text.as_bytes().first() {
        Some(b'"' | b'n') => false,
        Some(b'{' | b'[' | b't' | b'f') => true,
        // serde_json refuses a number out of range (`1e400`); the fraction of an infinity would be NaN.
        _ => serde_json::from_str::<f64>(text).map_or(true, |n| n.fract() != 0.0),
    }
}

/// module-api's answer to a request whose id breaks `$defs/Id` (fix round 1b F8), where the front door can give it from
/// the request alone. Its `dispatch` runs `validateRequest` after the delegation checks: on an owner or engine connection
/// a delegation the request carries is verified first (`api-delegation`); a scoped client that sends one is refused
/// (`E_DENIED`) before; an API connection's checks compare it with the binding of its handshake. `None` where the answer
/// is the legacy core's: a scoped client's delegation, any API connection, and a request the front door cannot read
/// (`1e400` is Infinity to `JSON.parse`, which `JSON.stringify` echoes as `null`). The caller relays those.
fn bad_id_answer(
    checks: &Checks,
    api_token: &Secret,
    caller: Option<Caller>,
    text: &str,
) -> Option<RpcErr> {
    let mut msg = peek::value_lossy(text)?;
    match caller? {
        Caller::Owner | Caller::Engine => {
            let delegation = api_delegation(&msg);
            if delegation.present {
                if let Err(r) = auth::verify_api_delegation(&delegation.value, api_token) {
                    return Some(refusal(r));
                }
            }
        }
        Caller::Client => {
            let in_params = msg
                .get("params")
                .and_then(Value::as_object)
                .is_some_and(|p| p.contains_key("api"));
            if msg.get("api").is_some() || in_params {
                return None;
            }
        }
        Caller::Api | Caller::LegacyCore => return None,
    }
    if let Some(map) = msg.as_object_mut() {
        map.remove("api");
    }
    let found = findings(&checks.request, &msg);
    (!found.is_empty()).then(|| invalid_request(&found))
}

/// module-api's `dispatch` up to the handshake: the API delegation, `validateRequest`, `core.auth`, `auth-required`.
fn pre_auth(front: &Arc<FrontDoor>, conn: &Arc<Conn>, mut msg: Value) {
    let id = RawId::of_value(&frame::id_of(&msg));
    let is_auth = msg.get("method").and_then(Value::as_str) == Some("core.auth");
    let delegation = api_delegation(&msg);
    if delegation.present {
        if let Err(r) = auth::verify_api_delegation(&delegation.value, &front.api_token) {
            return conn.error(&id, refusal(r));
        }
        if let Some(map) = msg.as_object_mut() {
            map.remove("api");
        }
    }
    let found = findings(&front.checks.request, &msg);
    if !found.is_empty() {
        return conn.error(&id, invalid_request(&found));
    }
    if is_auth {
        return handle_auth(
            front,
            conn,
            &id,
            &msg,
            delegation.present,
            delegation.top,
            &delegation.value,
        );
    }
    conn.error(
        &id,
        RpcErr::new(
            "E_UNAUTHORIZED",
            "authenticate first",
            Some("auth-required"),
        ),
    );
}

/// `core.auth`: the front door's own credential checks, then the link.
fn handle_auth(
    front: &Arc<FrontDoor>,
    conn: &Arc<Conn>,
    id: &RawId,
    msg: &Value,
    has_api: bool,
    top_api: Option<Value>,
    delegation: &Value,
) {
    let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));
    let (authed, current) = {
        let st = relock(&conn.state);
        (st.authed, st.caller)
    };
    if current == Some(Caller::Client) {
        return conn.reply_and_close(
            id,
            RpcErr::new("E_DENIED", "scoped identity cannot change", None),
        );
    }
    let found = findings(&front.checks.auth_params, &without_meta(&params));
    if !found.is_empty() {
        return conn.reply_and_close(
            id,
            RpcErr::new("E_INVALID_PARAMS", "invalid params", None).detail(found.join("; ")),
        );
    }
    let Some(p) = params.as_object() else {
        return conn.reply_and_close(id, RpcErr::new("E_INVALID_PARAMS", "invalid params", None));
    };
    // A link credential never comes from a client: only the front door presents one, and only to the legacy core.
    if p.contains_key("frontDoor") {
        return conn.reply_and_close(
            id,
            RpcErr::new(
                "E_UNAUTHORIZED",
                "front door link refused",
                Some("front-door-link"),
            ),
        );
    }
    let has_engine = p.contains_key("engine");
    if authed && (current == Some(Caller::Engine)) != has_engine {
        return conn.reply_and_close(
            id,
            RpcErr::new(
                "E_DENIED",
                "connection identity cannot change",
                Some("engine-identity-change"),
            ),
        );
    }
    // The credential check begins (re-review N1): from here on this connection is never ended to make room.
    relock(&conn.state).spoke = true;
    let token = p.get("token").and_then(Value::as_str).unwrap_or("");
    let caller = if has_engine {
        if has_api || current == Some(Caller::Api) {
            return conn.reply_and_close(
                id,
                RpcErr::new(
                    "E_DENIED",
                    "engine credentials cannot delegate",
                    Some("engine-delegation"),
                ),
            );
        }
        let engine_token = run_files::read_token(&front.files.engine_token)
            .ok()
            .flatten();
        if let Err(r) = auth::verify_engine(p, engine_token.as_ref()) {
            return conn.reply_and_close(id, refusal(r));
        }
        Caller::Engine
    } else if front.core_token.matches(token) {
        if has_api {
            Caller::Api
        } else {
            Caller::Owner
        }
    } else if !has_api && front.link_token.matches(token) {
        Caller::LegacyCore
    } else if has_api {
        return conn.reply_and_close(
            id,
            RpcErr::new("E_UNAUTHORIZED", "bad token", Some("bad-token")),
        );
    } else {
        Caller::Client
    };
    if caller == Caller::LegacyCore || current == Some(Caller::LegacyCore) {
        if caller != Caller::LegacyCore || (authed && current != Some(Caller::LegacyCore)) {
            return conn.reply_and_close(id, bridge_principal());
        }
        {
            let mut st = relock(&conn.state);
            st.authed = true;
            st.caller = Some(Caller::LegacyCore);
        }
        return conn.send_raw(id.frame(
            "result",
            &json!({
                "contract": front.legacy_contract, "rpc": plur1bus_rpc::RPC_VERSION, "instanceId": front.instance,
                "pid": front.pid, "capabilities": plur1bus_rpc::capabilities("bridge", &[]),
            }),
        ));
    }
    let Some(link) = link_of(front, conn) else {
        return conn.legacy_gone();
    };
    let link_id = link.next_id();
    let mut forwarded = p.clone();
    forwarded.insert(
        "frontDoor".into(),
        json!({"token": front.link_token.expose(), "caller": caller.as_str()}),
    );
    let mut request = Map::new();
    request.insert("jsonrpc".into(), Value::from("2.0"));
    request.insert("id".into(), Value::from(link_id.clone()));
    request.insert("method".into(), Value::from("core.auth"));
    request.insert("params".into(), Value::Object(forwarded));
    if let Some(api) = top_api {
        request.insert("api".into(), api);
    }
    let (done, finished) = mpsc::channel();
    relock(&conn.state).intercepts.insert(
        link_id,
        Intercept::Auth {
            id: id.clone(),
            caller,
            api: (caller == Caller::Api).then(|| ApiBinding::of(delegation)),
            engine: (caller == Caller::Engine).then(|| Arc::new(Secret::new(token.to_owned()))),
            done,
        },
    );
    if link.send(&frame::encode(&Value::Object(request))).is_err() {
        return conn.legacy_gone();
    }
    // The next request of this client waits for the handshake, as the TypeScript server serves a pipelined request
    // after an owner's synchronous handshake.
    if finished.recv_timeout(LINK_AUTH_TIMEOUT).is_err() {
        conn.legacy_gone();
    }
}

fn bridge_principal() -> RpcErr {
    RpcErr::new(
        "E_DENIED",
        "bridge methods are for the legacy core only",
        Some("bridge-principal"),
    )
}

/// The client's link, opened (and its reader started) on first use.
fn link_of(front: &Arc<FrontDoor>, conn: &Arc<Conn>) -> Option<Arc<Link>> {
    if let Some(link) = relock(&conn.state).link.clone() {
        return Some(link);
    }
    let (link, reader) = match Link::connect(&front.files.legacy_address, front.legacy_pid) {
        Ok(pair) => pair,
        Err(e) => {
            if !front.log_exhaustion("cannot open a link to the legacy core", &e) {
                log(
                    "warn",
                    "cannot open a link to the legacy core",
                    json!({"err": e.to_string(), "connectionId": conn.id}),
                );
            }
            return None;
        }
    };
    let link = Arc::new(link);
    relock(&conn.state).link = Some(link.clone());
    let (f, c, l) = (front.clone(), conn.clone(), link.clone());
    let spawned = std::thread::Builder::new()
        .name("core-link".into())
        .stack_size(THREAD_STACK)
        .spawn(move || link_loop(&f, &c, &l, reader));
    if spawned.is_err() {
        link.close();
        return None;
    }
    Some(link)
}

/// Everything after the handshake, except on the bridge connection. The frame is routed on its `id` and `method` alone,
/// read with the tolerant peek, and goes on as the client wrote it: relayed byte for byte, or, when the front door
/// completes the answer, with only the id replaced by its own. Only the members the front door acts on are read further.
fn post_auth(front: &Arc<FrontDoor>, conn: &Arc<Conn>, bytes: &[u8]) {
    let text = String::from_utf8_lossy(bytes);
    let Some([id_raw, method, api, params]) =
        peek::members(&text, ["id", "method", "api", "params"])
    else {
        // Not one JSON object: the legacy core answers it as the TypeScript core does (parse error, invalid request).
        return relay_raw(conn, bytes);
    };
    let id = RawId::of(id_raw);
    // The front door's own ids (`fd-<link nonce>-<n>`) are never a client's (security review L1): a client that learnt a
    // link nonce could otherwise answer the front door's pending request itself. Every frame after the handshake is
    // peeked here, so this holds for one serde_json cannot read as well.
    if id_raw
        .and_then(peek::string_lossy)
        .is_some_and(|i| i.starts_with(FRONT_DOOR_ID_PREFIX))
    {
        return conn.error(
            &id,
            RpcErr::new(
                "E_INVALID_PARAMS",
                "request ids starting with fd- are the front door's",
                Some("front-door-id"),
            )
            .jsonrpc(-32600),
        );
    }
    // An id that is no `$defs/Id` (an object, an array, a fraction) is refused as module-api refuses it, and a request
    // with one is never completed here under the front door's own id (fix round 1b F8): where module-api's answer needs
    // the legacy core's state, the legacy core gives it.
    let bad_id = id_raw.is_some_and(breaks_id_rule);
    if bad_id {
        if let Some(answer) = bad_id_answer(&front.checks, &front.api_token, conn.caller(), &text) {
            return conn.error(&id, answer);
        }
    }
    let method = method.and_then(peek::string_lossy).unwrap_or_default();
    // A native method serves the local owner and, request by request, a person the API acts for; a scoped client's
    // and the engine's call is relayed (fix round 1b F3, flip A3).
    let route = route::route_for(&method, conn.caller().unwrap_or(Caller::Client));
    // `logs.query` is served here only while the mirror of the legacy core's redaction registry is in step (P4-20
    // flip A); until then the legacy core answers it, as it always did.
    let route =
        if matches!(route, Route::Native | Route::Engine) && !front.native.serves_now(&method) {
            Route::Relay
        } else {
            route
        };
    match route {
        Route::Bridge => return conn.error(&id, bridge_principal()),
        Route::Legacy => {
            let Some(msg) = peek::value_lossy(&text) else {
                return conn.error(&id, frame::parse_error());
            };
            return legacy_namespace(front, conn, &id, &method, msg);
        }
        Route::Native if conn.caller() == Some(Caller::Api) => {
            // Served here for a person the API acts for, when the request's delegation is the handshake's (flip A3);
            // every other request of an API connection goes on to the legacy core as before, which answers it.
            if let Some((principal, msg)) = api_native(front, conn, &text) {
                return native_api(front, conn, &id, &method, &msg, principal);
            }
        }
        Route::Native => {
            let Some(msg) = peek::value_lossy(&text) else {
                return conn.error(&id, frame::parse_error());
            };
            return native(front, conn, &id, &method, msg);
        }
        Route::Engine => {
            // Served here for the engine when the request is one module-api would hand to the method; any other
            // request goes on to the legacy core as before, which answers it.
            if let Some(msg) = engine_native(front, conn, &text) {
                return native_engine(front, conn, &id, &method, &msg);
            }
        }
        Route::Complete(_) | Route::Relay => {}
    }
    // An API connection's every request carries its delegation: the front door checks it before relaying it.
    if conn.caller() == Some(Caller::Api) {
        if let Some(delegation) = api.filter(|d| d.get() != "null") {
            let checked = peek::value_lossy(delegation.get())
                .ok_or(auth::API_DELEGATION)
                .and_then(|d| auth::verify_api_delegation(&d, &front.api_token));
            if let Err(r) = checked {
                return conn.error(&id, refusal(r));
            }
        }
    }
    let Route::Complete(kind) = route else {
        return relay_raw(conn, bytes);
    };
    if bad_id {
        return relay_raw(conn, bytes);
    }
    let param = |key: &str| params.and_then(|p| peek::member(p, key));
    let intercept = match kind {
        Kind::Auth => {
            // A re-authentication: the handshake path, on the whole request.
            let Some(msg) = peek::value_lossy(&text) else {
                return conn.reply_and_close(&id, frame::parse_error());
            };
            return reauth(front, conn, &id, &msg);
        }
        Kind::Status => Intercept::Status { id: id.clone() },
        Kind::Adopt => {
            if front.is_stopping() {
                return conn.error(
                    &id,
                    RpcErr::new("E_NOT_AVAILABLE", "core is stopping", Some("stopping")),
                );
            }
            Intercept::Adopt {
                id: id.clone(),
                nonce: param("nonce")
                    .and_then(peek::string_lossy)
                    .unwrap_or_default(),
            }
        }
        Kind::Shutdown => Intercept::Shutdown {
            id: id.clone(),
            budget: param("budgetMs").and_then(|b| serde_json::from_str::<u64>(b.get()).ok()),
        },
        Kind::Subscribe => {
            let mut facts = Map::new();
            for key in ["names", "agentId"] {
                if let Some(value) = param(key).and_then(|v| peek::value_lossy(v.get())) {
                    facts.insert(key.into(), value);
                }
            }
            Intercept::Subscribe {
                id: id.clone(),
                params: Value::Object(facts),
            }
        }
        Kind::Unsubscribe => Intercept::Unsubscribe {
            id: id.clone(),
            sub: param("subscriptionId")
                .and_then(peek::string_lossy)
                .unwrap_or_default(),
        },
    };
    // A request without a usable id is relayed as written: the legacy core answers it (invalid request).
    let Some(id_raw) = id_raw.filter(|_| !id.is_null()) else {
        return relay_raw(conn, bytes);
    };
    let link = relock(&conn.state).link.clone();
    let Some(link) = link else {
        return conn.legacy_gone();
    };
    let link_id = link.next_id();
    let Some(line) = peek::splice(&text, id_raw, &format!("\"{link_id}\"")) else {
        return relay_raw(conn, bytes);
    };
    relock(&conn.state).intercepts.insert(link_id, intercept);
    if link.send_line(&line).is_err() {
        conn.legacy_gone();
    }
}

/// `core.auth` after the handshake: the delegation checks of `pre_auth`, then the handshake itself.
fn reauth(front: &Arc<FrontDoor>, conn: &Arc<Conn>, id: &RawId, msg: &Value) {
    let delegation = api_delegation(msg);
    if delegation.present {
        if let Err(r) = auth::verify_api_delegation(&delegation.value, &front.api_token) {
            return conn.error(id, refusal(r));
        }
    }
    let mut stripped = msg.clone();
    if let Some(map) = stripped.as_object_mut() {
        map.remove("api");
    }
    handle_auth(
        front,
        conn,
        id,
        &stripped,
        delegation.present,
        delegation.top,
        &delegation.value,
    );
}

/// A method the front door serves itself (`route::NATIVE`) for the local owner (a person the API acts for takes
/// [`native_api`]). Before the generated dispatcher it runs module-api's admission of an owner connection in its
/// `dispatch` order: a delegation the request carries is verified (`api-delegation`), the request shape
/// (`invalid-request`), then a valid delegation is refused because the connection did not delegate at its handshake
/// (`api-handshake-required`). RBAC is the method's, as in a TypeScript handler. A native call is never relayed: one that
/// answers `NotServed` is a route-table drift (`E_INTERNAL`, reason `route-table-drift`).
fn native(front: &Arc<FrontDoor>, conn: &Arc<Conn>, id: &RawId, method: &str, mut msg: Value) {
    // The principal comes from the connection, never assumed (re-review 1b N2): a non-owner here is a route-table drift.
    let principal = match route::native_principal(method, conn.caller()) {
        Ok(principal) => principal,
        Err(error) => return conn.send_raw(id.frame("error", &error)),
    };
    if let Err(refused) = admission(front, &mut msg) {
        return conn.error(id, refused);
    }
    serve_native(front, conn, id, method, &msg, principal);
}

/// The generated dispatcher for an admitted native request of `principal`, and its answer.
fn serve_native(
    front: &Arc<FrontDoor>,
    conn: &Arc<Conn>,
    id: &RawId,
    method: &str,
    msg: &Value,
    principal: route::Principal,
) {
    let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));
    let cx = route::CallContext {
        principal,
        native: Arc::clone(&front.native),
    };
    match route::serve(&cx, method, params) {
        Ok(result) => conn.send_raw(id.frame("result", &result)),
        Err(error) => conn.send_raw(id.frame("error", &error)),
    }
}

/// Whether a native method's request on an API connection is served here (P4-12 flip A3), and for whom: the request
/// with its delegation removed and the principal that delegation names.
///
/// module-api admits a request of an API connection in this order: the delegation is verified, it must name the
/// identity and the transport of the handshake (`c.api`, `c.apiTransport`), then the request's shape. The front door
/// serves the request only when the first two hold here and the delegation names a person: the delegation verifies
/// against `run/api-delegation.token`, its principal is of kind `person`, and user id, kind and transport are the ones
/// the handshake bound this connection to. In every other case (no delegation, a refused one, the API service itself,
/// an agent principal, another identity or transport) the request is not the front door's: the caller relays it and the
/// legacy core answers on the link, whose identity is the handshake's.
fn api_native(
    front: &Arc<FrontDoor>,
    conn: &Arc<Conn>,
    text: &str,
) -> Option<(route::Principal, Value)> {
    let mut msg = peek::value_lossy(text)?;
    let Delegation { present, value, .. } = api_delegation(&msg);
    if !present {
        return None;
    }
    let transport = auth::verify_api_delegation(&value, &front.api_token).ok()?;
    let principal = value.get("principal")?;
    if principal.get("kind").and_then(Value::as_str) != Some("person") {
        return None;
    }
    let bound = relock(&conn.state).api.clone()?;
    if bound != ApiBinding::of(&value) {
        return None;
    }
    let transport = route::Transport::Api(match transport.as_deref() {
        Some("loopback") => Some(route::ApiTransport::Loopback),
        Some("remote") => Some(route::ApiTransport::Remote),
        _ => None,
    });
    let principal = route::Principal::Api {
        principal: Some(principal.clone()),
        transport,
    };
    msg.as_object_mut()?.remove("api");
    Some((principal, msg))
}

/// A native method for a person the API acts for ([`api_native`] has checked the delegation and the binding): the
/// request's shape, as module-api checks it next, then the dispatcher. The principal is bound for this request alone
/// (task review I4): the next request is checked again.
fn native_api(
    front: &Arc<FrontDoor>,
    conn: &Arc<Conn>,
    id: &RawId,
    method: &str,
    msg: &Value,
    principal: route::Principal,
) {
    let found = findings(&front.checks.request, msg);
    if !found.is_empty() {
        return conn.error(id, invalid_request(&found));
    }
    serve_native(front, conn, id, method, msg, principal);
}

/// Whether a request of an engine connection for one of its native methods (`route::ENGINE_NATIVE`) is served here
/// (P4-20 flip B2, R-20-32): the request, when it is one module-api would pass on to the engine token check and the
/// method. A request that carries a delegation, or whose shape is no request's, is not the front door's: the caller
/// relays it and the legacy core gives its own answer, in its own order, as it did for every engine request before.
fn engine_native(front: &Arc<FrontDoor>, conn: &Arc<Conn>, text: &str) -> Option<Value> {
    if conn.caller() != Some(Caller::Engine) {
        return None;
    }
    let msg = peek::value_lossy(text)?;
    if api_delegation(&msg).present || !findings(&front.checks.request, &msg).is_empty() {
        return None;
    }
    Some(msg)
}

/// A native method for the engine ([`engine_native`] has admitted the request). What module-api does before every
/// request of an engine connection comes first: the token the connection presented at its handshake must still be
/// the one in `run/engine.token`, which is read again here, in a `run/` that is looked at again as well
/// ([`run_files::engine_token_now`]), and compared in constant time. An engine that was started
/// again has a new token, and a connection of the old one gets nothing more: the answer is the one the TypeScript
/// server gives (`E_UNAUTHORIZED`, reason `engine-delegation`), and the connection stays open, as there. The front
/// door checked the token at the handshake only, which was enough while every engine request went on to the legacy
/// core and was checked there.
fn native_engine(front: &Arc<FrontDoor>, conn: &Arc<Conn>, id: &RawId, method: &str, msg: &Value) {
    let presented = relock(&conn.state).engine_token.clone();
    let current = run_files::engine_token_now(&front.files);
    if let Err(refused) = auth::verify_engine_request(current.as_ref(), presented.as_deref()) {
        return conn.error(id, refusal(refused));
    }
    let principal = route::Principal::Engine {
        transport: route::Transport::Ipc,
    };
    serve_native(front, conn, id, method, msg, principal);
}

/// Relays a client line to its link unchanged.
fn relay_raw(conn: &Arc<Conn>, bytes: &[u8]) {
    let link = relock(&conn.state).link.clone();
    match link {
        Some(link) => {
            if link.send_line(bytes).is_err() {
                conn.legacy_gone();
            }
        }
        None => conn.legacy_gone(),
    }
}

/// What module-api checks of an owner's request before it looks the method up: a delegation the request carries, then
/// the request's shape. The front door answers these itself for every request it does not relay.
fn admission(front: &Arc<FrontDoor>, msg: &mut Value) -> Result<(), RpcErr> {
    let Delegation {
        present: has_api,
        value: delegation,
        ..
    } = api_delegation(msg);
    if has_api {
        if let Some(map) = msg.as_object_mut() {
            map.remove("api");
        }
        auth::verify_api_delegation(&delegation, &front.api_token).map_err(refusal)?;
    }
    let found = findings(&front.checks.request, msg);
    if !found.is_empty() {
        return Err(invalid_request(&found));
    }
    if has_api {
        return Err(RpcErr::new(
            "E_UNAUTHORIZED",
            "delegate at handshake",
            Some("api-handshake-required"),
        ));
    }
    Ok(())
}

/// A client's request under `legacy.*` (P4-12 flip A2, `docs/phase4/bridge.md`): those methods are the front door's own
/// calls to the legacy core on its control link, and no client's request under the namespace is relayed, whoever sends
/// it and whether the schema knows the method. The answer is the one a TypeScript core gives an owner for a method it
/// does not serve, after the same admission. (For an engine or a delegated API connection module-api would refuse for
/// the connection's kind before it looks the method up; here every caller gets this answer.)
fn legacy_namespace(
    front: &Arc<FrontDoor>,
    conn: &Arc<Conn>,
    id: &RawId,
    method: &str,
    mut msg: Value,
) {
    if let Err(refused) = admission(front, &mut msg) {
        return conn.error(id, refused);
    }
    conn.error(
        id,
        RpcErr::new(
            "E_INTERNAL",
            format!("method not found: {method}"),
            Some("method-not-found"),
        )
        .jsonrpc(-32601),
    );
}

/// The legacy core's authenticated bridge connection, including its opt-in audit reader.
fn bridge_call(front: &Arc<FrontDoor>, conn: &Arc<Conn>, id: &RawId, method: &str, msg: &Value) {
    match method {
        "bridge.hello" => {
            let params = without_meta(msg.get("params").unwrap_or(&json!({})));
            let found = findings(&front.checks.hello_params, &params);
            if !found.is_empty() {
                return conn.error(
                    id,
                    RpcErr::new("E_INVALID_PARAMS", "invalid params", None)
                        .detail(found.join("; ")),
                );
            }
            let result = json!({"rpc": plur1bus_rpc::RPC_VERSION, "instanceId": front.instance, "pid": front.pid});
            if !findings(&front.checks.hello_result, &result).is_empty() {
                return conn.error(
                    id,
                    RpcErr::new(
                        "E_INTERNAL",
                        "result violates schema",
                        Some("result-schema"),
                    ),
                );
            }
            conn.send_raw(id.frame("result", &result));
        }
        crate::shadow::METHOD if crate::shadow::enabled() => {
            let params = without_meta(msg.get("params").unwrap_or(&Value::Null));
            if !front.checks.request.is_valid(msg) || !front.checks.shadow_params.is_valid(&params)
            {
                return conn.error(
                    id,
                    RpcErr::new("E_INVALID_PARAMS", "invalid shadow request", None),
                );
            }
            // This branch is reachable only from the authenticated legacy-core link. It has no persistent ports.
            let result = std::panic::catch_unwind(|| crate::shadow::compare(params))
                .ok()
                .flatten();
            match result {
                Some(answer) => conn.send_raw(id.frame("result", &answer)),
                None => conn.error(
                    id,
                    RpcErr::new("E_NOT_AVAILABLE", "shadow comparison unavailable", None),
                ),
            }
        }
        #[cfg(unix)]
        "approval.decide" | "grant.create"
            if std::env::var("PLUR1BUS_INTERNAL_ATTESTATION").as_deref() == Ok("1") =>
        {
            if !front.native.audit_owner() {
                return conn.error(
                    id,
                    RpcErr::new(
                        "E_DENIED",
                        "local owner unavailable",
                        Some("attestation-owner"),
                    ),
                );
            }
            let params = without_meta(msg.get("params").unwrap_or(&Value::Null));
            if front.checks.request.is_valid(msg) {
                if let Some(result) = front.native.attestation.call(&front.native, method, params) {
                    if !front.native.audit_owner() {
                        return conn.error(
                            id,
                            RpcErr::new(
                                "E_DENIED",
                                "local owner unavailable",
                                Some("attestation-owner"),
                            ),
                        );
                    }
                    return conn.send_raw(id.frame("result", &result));
                }
            }
            conn.error(
                id,
                RpcErr::new("E_INVALID_PARAMS", "invalid attestation operation", None),
            )
        }
        // A callback on the authenticated legacy link. The public method still enters the
        // live TS guard, which owns transport selection and the successful-verify marker.
        "audit.verify" if std::env::var("PLUR1BUS_INTERNAL_AUDIT_VERIFY").as_deref() == Ok("1") => {
            use plur1bus_audit::chain::verify::{restart_required, Verification};
            let params = without_meta(msg.get("params").unwrap_or(&json!({})));
            let resume = params == json!({"continue":true});
            if !front.checks.request.is_valid(msg)
                || (!resume && !front.checks.audit_params.is_valid(&params))
            {
                return conn.error(
                    id,
                    RpcErr::new("E_INVALID_PARAMS", "invalid audit parameters", None),
                );
            }
            let prior = relock(&conn.state).audit_verify.take();
            if !front.native.audit_owner() {
                return conn.error(
                    id,
                    RpcErr::new("E_DENIED", "local owner unavailable", Some("audit-owner")),
                );
            }
            let restart = || {
                RpcErr::new(
                    "E_STORAGE",
                    "restart audit verification",
                    Some("audit-verify-restart"),
                )
            };
            let mut reader = if resume {
                let Some(reader) = prior else {
                    return conn.error(id, restart());
                };
                reader
            } else {
                // Schema-checked safe integers include the JSON spelling 1.0.
                let pin = params
                    .get("pin")
                    .and_then(|p| Some((p["seq"].as_f64()? as u64, p["hash"].as_str()?)));
                Box::new(Verification::new(&front.files.home.join("logs"), pin))
            };
            match reader.step() {
                Ok(None) => {
                    relock(&conn.state).audit_verify = Some(reader);
                    conn.send_raw(id.frame("result", &json!({"pending":true})));
                }
                Ok(Some(profile)) if front.checks.audit_result.is_valid(&profile) => {
                    let bytes = id.frame("result", &profile);
                    if bytes.len() <= frame::MAX_LINE {
                        return conn.send_raw(bytes);
                    }
                    conn.error(
                        id,
                        RpcErr::new(
                            "E_STORAGE",
                            "audit profile exceeds frame limit",
                            Some("audit-unreadable"),
                        ),
                    );
                }
                Err(e) if restart_required(&e) => conn.error(id, restart()),
                _ => conn.error(
                    id,
                    RpcErr::new(
                        "E_STORAGE",
                        "the audit chain could not be read",
                        Some("audit-unreadable"),
                    ),
                ),
            }
        }
        "core.auth" => handle_auth(front, conn, id, msg, false, None, &Value::Null),
        _ => conn.error(id, bridge_principal()),
    }
}

/// Reads the legacy core's answers and notifications for one client. Each line is peeked for its `id` and `method` only
/// (security review M1): an answer to one of the link's own ids completes that request; the legacy core's `core.state`
/// is dropped on an owner's connection; every other line goes to the client as the legacy core wrote it, whatever
/// serde_json would make of it.
fn link_loop(front: &Arc<FrontDoor>, conn: &Arc<Conn>, link: &Arc<Link>, reader: Box<dyn Stream>) {
    let mut reader = BufReader::with_capacity(64 * 1024, reader);
    while let Ok(Line::Data(bytes)) = frame::read_line(&mut reader) {
        let forward = {
            let text = String::from_utf8_lossy(&bytes);
            let [id, method] = peek::members(&text, ["id", "method"]).unwrap_or([None, None]);
            match id.and_then(peek::string_lossy).filter(|i| link.owns(i)) {
                Some(own) => {
                    let taken = relock(&conn.state).intercepts.remove(&own);
                    if let Some(intercept) = taken {
                        complete(front, conn, intercept, &text);
                    }
                    false
                }
                // The front door's own process state is what an owner subscriber sees. The legacy core's `stopping`
                // puts the front door into `stopping` first (fix round 1b F7): the legacy core sends it on this link
                // before it ends the link, this link's lines are handled in order, and `enter_stopping` returns only
                // once the front door's `stopping` is queued, so it is queued for this subscriber, and every other one
                // whose link has not ended yet, before this link's end is read.
                None => {
                    let legacy_state = id.is_none()
                        && conn.caller() == Some(Caller::Owner)
                        && method.and_then(peek::string_lossy).as_deref() == Some("core.state");
                    if legacy_state && process_state(&text).as_deref() == Some("stopping") {
                        front.enter_stopping();
                    }
                    !legacy_state
                }
            }
        };
        if forward {
            conn.send_raw(bytes);
        }
    }
    // The link is gone: so is this client's connection to the core.
    let pending: Vec<Intercept> = {
        let mut st = relock(&conn.state);
        st.intercepts.drain().map(|(_, v)| v).collect()
    };
    for intercept in pending {
        if let Intercept::Auth { done, .. } = intercept {
            let _ = done.send(false);
        }
    }
    if !relock(&conn.state).closing {
        conn.end(Duration::from_secs(1));
    }
}

/// `params.process.state` of a `core.state` notification.
fn process_state(text: &str) -> Option<String> {
    let [params] = peek::members(text, ["params"])?;
    let process = peek::member(params?, "process")?;
    peek::string_lossy(peek::member(process, "state")?)
}

/// Completes an intercepted request with the legacy core's answer `text` and sends it with the client's own id. What the
/// front door acts on is peeked from the answer, so one serde_json cannot read still completes; an answer the front door
/// changes is parsed for that ([`patched`]), every other one goes on as written with only the id replaced.
fn complete(front: &Arc<FrontDoor>, conn: &Arc<Conn>, intercept: Intercept, text: &str) {
    let [result] = peek::members(text, ["result"]).unwrap_or([None]);
    let ok = result.is_some();
    // An answer the front door patches or acts on must be an object (security review L1): anything else is refused as a
    // result-schema violation, never indexed into.
    let odd = result.is_some_and(|r| !r.get().starts_with('{'));
    let fact = |key: &str| result.and_then(|r| peek::member(r, key));
    match intercept {
        Intercept::Auth {
            id,
            caller,
            api,
            engine,
            done,
        } => {
            if odd {
                let _ = done.send(false);
                return conn.error(&id, result_schema());
            }
            let reply = patched(text, &id, |msg| {
                if ok {
                    patch_hello(front, msg);
                }
                Ok(())
            });
            if ok {
                let mut st = relock(&conn.state);
                // An answer that arrives after the handshake's wait ran out finds a connection that is ending: it
                // gets no identity any more.
                if !st.closing {
                    st.authed = true;
                    st.caller = Some(caller);
                    st.api = api;
                    st.engine_token = engine;
                }
            }
            send_or_refuse(conn, &id, reply);
            let _ = done.send(ok);
        }
        Intercept::Status { id } => {
            if odd {
                return conn.error(&id, result_schema());
            }
            let reply = patched(text, &id, |msg| {
                if ok {
                    front.patch_status(&mut msg["result"]);
                    if !findings(&front.checks.status_result, &msg["result"]).is_empty() {
                        return Err(result_schema());
                    }
                }
                Ok(())
            });
            send_or_refuse(conn, &id, reply);
        }
        Intercept::Adopt { id, nonce } => {
            if odd {
                return conn.error(&id, result_schema());
            }
            if ok {
                let supervisor = run_files::read_token(&front.files.supervisor_token)
                    .ok()
                    .flatten();
                if !auth::adoption_nonce_matches(supervisor.as_ref(), &nonce) {
                    log("warn", "adoption refused", json!({"connectionId": conn.id}));
                    return conn.error(
                        &id,
                        RpcErr::new("E_UNAUTHORIZED", "adoption refused", Some("adopt-nonce")),
                    );
                }
                front.attach_lifeline(conn.id);
                log("info", "adopted", json!({"connectionId": conn.id}));
            }
            let reply = patched(text, &id, |msg| {
                if ok {
                    if let Some(status) = msg.get_mut("result").and_then(|r| r.get_mut("status")) {
                        front.patch_status(status);
                    }
                    if !findings(&front.checks.adopt_result, &msg["result"]).is_empty() {
                        return Err(result_schema());
                    }
                }
                Ok(())
            });
            send_or_refuse(conn, &id, reply);
        }
        Intercept::Shutdown { id, budget } => {
            let accepted = fact("accepted").is_some_and(|a| a.get() == "true");
            // ADR-012 §3 (task review M2): the front door is `stopping`, and every owner subscriber has it queued, before
            // the accepted answer goes on. The legacy core has begun its own stop and may end every link right after
            // its answer; a subscriber whose link ends sees what is queued for it, then the end.
            if accepted {
                front.enter_stopping();
            }
            conn.send_raw(id.splice_into(text));
            if accepted {
                front.request_stop(budget.map(Duration::from_millis), "core.shutdown");
            }
        }
        Intercept::Subscribe { id, params } => {
            if ok && conn.caller() == Some(Caller::Owner) {
                let sub = fact("subscriptionId")
                    .and_then(peek::string_lossy)
                    .and_then(|s| Sub::from_call(&params, &json!({ "subscriptionId": s })));
                if let Some(sub) = sub {
                    relock(&conn.state).subs.push(sub);
                }
            }
            conn.send_raw(id.splice_into(text));
        }
        Intercept::Unsubscribe { id, sub } => {
            if fact("removed").is_some_and(|r| r.get() == "true") {
                relock(&conn.state).subs.retain(|s| s.id != sub);
            }
            conn.send_raw(id.splice_into(text));
        }
    }
}

/// The handshake's answer names the front door: its pid and instance, and the union of the methods served natively and
/// the relayed ones (every `x-server: "core"` method) with the legacy core's features.
fn patch_hello(front: &FrontDoor, msg: &mut Value) {
    let Some(result) = msg.get_mut("result").and_then(Value::as_object_mut) else {
        return;
    };
    result.insert("instanceId".into(), Value::from(front.instance.clone()));
    result.insert("pid".into(), Value::from(front.pid));
    let features: Vec<String> = result
        .get("capabilities")
        .and_then(|c| c.get("features"))
        .and_then(Value::as_array)
        .map(|f| {
            f.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    if result.contains_key("capabilities") {
        let refs: Vec<&str> = features.iter().map(String::as_str).collect();
        result.insert(
            "capabilities".into(),
            plur1bus_rpc::capabilities("core", &refs),
        );
    }
}

/// The legacy core's answer `text` with the client's `id`, changed by `patch` (read with lone surrogates as U+FFFD). An
/// answer serde_json cannot read (nested deeper than 128 levels, or a number out of its range such as `1e400`) goes on
/// as written with only the id replaced, unchanged (logged).
fn patched(
    text: &str,
    id: &RawId,
    patch: impl FnOnce(&mut Value) -> Result<(), RpcErr>,
) -> Result<Vec<u8>, RpcErr> {
    match peek::value_lossy(text) {
        Some(mut msg) => {
            patch(&mut msg)?;
            Ok(id.answer(msg))
        }
        None => {
            log(
                "warn",
                "an answer the front door completes cannot be read (nesting deeper than 128, or a number out of range); forwarded unchanged",
                Value::Null,
            );
            Ok(id.splice_into(text))
        }
    }
}

fn send_or_refuse(conn: &Conn, id: &RawId, reply: Result<Vec<u8>, RpcErr>) {
    match reply {
        Ok(bytes) => conn.send_raw(bytes),
        Err(e) => conn.error(id, e),
    }
}

fn result_schema() -> RpcErr {
    RpcErr::new(
        "E_INTERNAL",
        "result violates schema",
        Some("result-schema"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_outbox_disconnects_a_client_that_lets_16_mib_pile_up() {
        let out = Outbox::new();
        let chunk = vec![b'x'; 1024 * 1024];
        for _ in 0..16 {
            assert!(out.push(chunk.clone()));
        }
        assert!(!out.push(vec![b'y']), "the byte past 16 MiB disconnects");
        assert!(relock(&out.inner).dead);
        assert!(!out.push(vec![b'z']), "nothing is queued for a dead client");
    }

    #[test]
    fn a_request_names_its_delegation_as_module_api_reads_it() {
        let d = |msg: Value| {
            let found = api_delegation(&msg);
            (found.present, found.top, found.value)
        };
        let top = json!({"clientId": "harness-api"});
        let inner = json!({"clientId": "inner"});
        assert_eq!(
            d(json!({"method":"memory.list","api": top})),
            (true, Some(top.clone()), top.clone())
        );
        assert_eq!(
            d(json!({"method":"core.auth","params":{"api": inner}})),
            (true, None, inner.clone()),
            "params.api counts for core.auth"
        );
        assert_eq!(
            d(json!({"method":"memory.list","params":{"api": inner}})),
            (false, None, Value::Null),
            "and only there"
        );
        assert_eq!(
            d(json!({"method":"core.auth","api": top,"params":{"api": inner}})),
            (true, Some(top.clone()), top.clone()),
            "msg.api ?? params.api"
        );
        assert_eq!(
            d(json!({"method":"core.auth","api": null,"params":{"api": inner}})),
            (true, Some(Value::Null), inner),
            "a null api falls through to params.api"
        );
        assert_eq!(
            d(json!({"method":"memory.list","api": null})),
            (true, Some(Value::Null), Value::Null),
            "present, and refused when verified"
        );
        assert_eq!(
            d(json!([{"api": top}])),
            (false, None, Value::Null),
            "not an object"
        );
    }

    #[test]
    fn the_connection_capacity_follows_the_descriptors() {
        let at = |limit| {
            let c = Capacity::for_open_files(limit);
            (c.connections, c.unauthenticated)
        };
        assert_eq!(
            at(None),
            (MAX_CONNECTIONS, MAX_UNAUTHENTICATED),
            "no such limit"
        );
        assert_eq!(
            at(Some(184_320)),
            (512, 64),
            "a raised limit: the fixed caps"
        );
        assert_eq!(
            at(Some(256)),
            (48, 24),
            "launchd's 256 when it cannot be raised"
        );
        assert_eq!(at(Some(1024)), (240, 64));
        assert_eq!(at(Some(10)), (1, 1), "never none");
        assert_eq!(Capacity::for_open_files(Some(256)).open_files, Some(256));
    }

    #[test]
    fn the_validators_the_front_door_runs_compile_from_the_schema() {
        let checks = Checks::new().unwrap();
        assert!(findings(
            &checks.request,
            &json!({"jsonrpc":"2.0","id":1,"method":"x","params":{}})
        )
        .is_empty());
        assert!(
            !findings(
                &checks.request,
                &json!({"jsonrpc":"2.0","id":1,"method":"x","principal":"owner"})
            )
            .is_empty(),
            "a request is closed: no identity field rides on it"
        );
        assert!(findings(&checks.hello_params, &json!({})).is_empty());
        assert!(!findings(&checks.hello_params, &json!({"x":1})).is_empty());
    }

    fn status_request(id: &str) -> String {
        format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"core.status","params":{{}}}}"#)
    }

    /// Mode-V vectors recorded from module-api (`scripts/parity/export-auth.ts`, section `request-id`, fix round 1b F8):
    /// the front door's id rule is `validateRequest`'s on every case; where it answers itself (an owner connection), the
    /// answer has module-api's detail and echoes the id as module-api does; a request it cannot read (`1e400`) is left to
    /// the legacy core, which echoes `null` as module-api does. `null` is no `$defs/Id` either, and the legacy core answers
    /// it as before.
    #[test]
    fn the_request_id_rule_is_module_apis() {
        let vectors: Value = serde_json::from_str(include_str!(
            "../../../fixtures/parity/auth/module-api.json"
        ))
        .unwrap();
        let checks = Checks::new().unwrap();
        let token = Secret::fresh().unwrap();
        let cases = vectors["request-id"].as_array().unwrap();
        assert!(cases.len() >= 20);
        let (mut answered, mut relayed) = (0, 0);
        for case in cases {
            let raw = case["idJson"].as_str().unwrap();
            let valid = case["valid"].as_bool().unwrap();
            let text = status_request(raw);
            let [id] = peek::members(&text, ["id"]).unwrap();
            let id = id.unwrap();
            if raw == "null" {
                assert!(!valid && !breaks_id_rule(id), "null: the legacy core's");
                continue;
            }
            assert_eq!(breaks_id_rule(id), !valid, "{raw}");
            if valid {
                continue;
            }
            let echoed = case["echoed"].as_str().unwrap();
            match bad_id_answer(&checks, &token, Some(Caller::Owner), &text) {
                Some(answer) => {
                    assert_eq!(
                        (answer.code, answer.reason.as_deref(), answer.jsonrpc),
                        ("E_INVALID_PARAMS", Some("invalid-request"), Some(-32600)),
                        "{raw}"
                    );
                    assert_eq!(answer.detail.as_deref(), case["detail"].as_str(), "{raw}");
                    assert_eq!(
                        serde_json::from_str::<Value>(raw).unwrap(),
                        serde_json::from_str::<Value>(echoed).unwrap(),
                        "{raw}: the id goes back as written"
                    );
                    answered += 1;
                }
                None => {
                    assert!(peek::value_lossy(&text).is_none(), "{raw}: unreadable only");
                    assert_eq!(echoed, "null", "{raw}");
                    relayed += 1;
                }
            }
        }
        assert!(
            answered >= 10 && relayed == 2,
            "{answered} answered, {relayed} relayed"
        );
    }

    /// module-api's `dispatch` order before `validateRequest`, per connection (fix round 1b F8).
    #[test]
    fn a_bad_id_is_answered_where_module_apis_answer_needs_only_the_request() {
        let checks = Checks::new().unwrap();
        let token = Secret::fresh().unwrap();
        let delegation = json!({"clientId":"harness-api","token": token.expose()});
        let with = |extra: Value| {
            let mut msg = json!({"jsonrpc":"2.0","id":{"x":1},"method":"memory.list","params":{}});
            if let (Some(m), Some(e)) = (msg.as_object_mut(), extra.as_object()) {
                m.extend(e.clone());
            }
            msg.to_string()
        };
        let reason = |caller, text: &str| {
            bad_id_answer(&checks, &token, caller, text).map(|a| a.reason.unwrap_or_default())
        };
        let invalid = Some("invalid-request".to_owned());
        for caller in [Caller::Owner, Caller::Engine] {
            assert_eq!(reason(Some(caller), &with(json!({}))), invalid);
            assert_eq!(
                reason(Some(caller), &with(json!({"api": delegation}))),
                invalid,
                "a valid delegation is verified, then the request"
            );
            assert_eq!(
                reason(
                    Some(caller),
                    &with(json!({"api": {"clientId":"harness-api"}}))
                ),
                Some("api-delegation".to_owned()),
                "a bad delegation first"
            );
            assert_eq!(
                reason(Some(caller), &with(json!({"api": null}))),
                Some("api-delegation".to_owned()),
                "`api: null` is a delegation to module-api (hasOwn)"
            );
        }
        assert_eq!(reason(Some(Caller::Client), &with(json!({}))), invalid);
        assert_eq!(
            reason(Some(Caller::Client), &with(json!({"api": delegation}))),
            None,
            "E_DENIED is module-api's"
        );
        assert_eq!(
            reason(
                Some(Caller::Client),
                &with(json!({"params": {"api": delegation}}))
            ),
            None
        );
        assert_eq!(
            reason(Some(Caller::Api), &with(json!({"api": delegation}))),
            None
        );
        assert_eq!(reason(None, &with(json!({}))), None);
    }
}
