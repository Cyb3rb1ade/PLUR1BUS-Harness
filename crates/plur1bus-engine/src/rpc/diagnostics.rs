//! Content-free process diagnostics on stderr, validated by the shared D111 catalogue.
//!
//! Callers supply only closed categories and OS errors; foreign error text, request
//! parameters, credentials and memory content cannot enter a record. The only path is that of
//! a deletion registry that must be repaired.
//!
//! Failures of the running engine ([`capture_failed`], [`degraded`]) are bounded: the first
//! report of a kind is written at once, then at most one per [`REPORT_WINDOW`]; the others are
//! counted and named by a `log.suppressed` record when the window ends or the engine stops.
//! No caller ever waits for stderr. The engine installs no logger: a `log` warning or error
//! would reach nobody, so the sources use these functions instead.

use std::collections::HashMap;
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{json, Value};

/// Process lifecycle transitions, separate from model/memory readiness.
#[derive(Clone, Copy)]
pub enum Lifecycle {
    /// Endpoint and identity files are ready.
    Started,
    /// The active parent connection or stdin lifeline was lost.
    Orphaned,
    /// A proved supervisor connection replaced the lifeline.
    Adopted,
    /// The common shutdown deadline has started.
    Stopping,
    /// The serving scope closed its run files.
    Stopped,
}

impl Lifecycle {
    fn as_str(self) -> &'static str {
        match self {
            Self::Started => "started",
            Self::Orphaned => "orphaned",
            Self::Adopted => "adopted",
            Self::Stopping => "stopping",
            Self::Stopped => "stopped",
        }
    }
}

/// Fixed causes; never substitute a provider or operation's message.
#[derive(Clone, Copy)]
pub enum Reason {
    /// Endpoint startup completed.
    Ready,
    /// The parent stdin pipe closed.
    StdinClosed,
    /// The currently adopted connection closed.
    ConnectionClosed,
    /// Supervisor adoption succeeded.
    Adopted,
    /// An authenticated shutdown request was accepted.
    Shutdown,
    /// No replacement parent arrived before the orphan grace.
    GraceExpired,
    /// An OS shutdown signal was received.
    Signal,
    /// The local listener suffered a permanent failure.
    TransportFatal,
    /// The common shutdown budget expired.
    Deadline,
    /// Startup could not finish.
    StartupFailed,
    /// The nonce identifies a live process with the same start identity.
    StampOwnerLive,
    /// The job-lock age rule still protects an unproven nonce stamp.
    StampAgeRule,
    /// Another process holds the primary OS lock for this home.
    ProcessLockHeld,
    /// A live listener already owns the configured local endpoint.
    EndpointLive,
}

impl Reason {
    fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::StdinClosed => "stdin-closed",
            Self::ConnectionClosed => "connection-closed",
            Self::Adopted => "adopted",
            Self::Shutdown => "shutdown",
            Self::GraceExpired => "grace-expired",
            Self::Signal => "signal",
            Self::TransportFatal => "transport-fatal",
            Self::Deadline => "deadline",
            Self::StartupFailed => "startup-failed",
            Self::StampOwnerLive => "stamp-owner-live",
            Self::StampAgeRule => "stamp-age-rule",
            Self::ProcessLockHeld => "process-lock-held",
            Self::EndpointLive => "endpoint-live",
        }
    }
}

/// The local boundary that failed, without any operation arguments.
#[derive(Clone, Copy)]
pub enum Stage {
    /// Process initialization.
    Startup,
    /// Listener creation.
    Listen,
    /// Native accept/poll boundary.
    Accept,
    /// A bounded worker could not start.
    Spawn,
    /// Resource shutdown.
    Close,
    /// A local peer's transport boundary.
    Peer,
}

impl Stage {
    fn as_str(self) -> &'static str {
        match self {
            Self::Startup => "startup",
            Self::Listen => "listen",
            Self::Accept => "accept",
            Self::Spawn => "spawn",
            Self::Close => "close",
            Self::Peer => "peer",
        }
    }
}

#[derive(Serialize)]
struct Source {
    kind: &'static str,
    id: &'static str,
    version: &'static str,
}

// Field order follows record.schema.json's x-key-order, including omitted optional fields.
#[derive(Serialize)]
struct Record {
    ts: String,
    level: &'static str,
    source: Source,
    event: &'static str,
    msg: &'static str,
    attrs: Value,
}

fn render(
    event: &'static str,
    level: &'static str,
    msg: &'static str,
    attrs: Value,
) -> Option<String> {
    let line = serde_json::to_string(&Record {
        ts: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        level,
        source: Source {
            kind: "harness",
            id: "engine",
            version: crate::CRATE_VERSION,
        },
        event,
        msg,
        attrs,
    })
    .ok()?;
    if line.len() > plur1bus_log_schema::limits().line_bytes {
        return None;
    }
    plur1bus_log_schema::validate_line(&line).ok()?;
    Some(line)
}

pub(super) fn dream_ledger_import(imported: crate::store::dream_ledger::Imported) {
    write(render(
        "engine.dreams.ledger_imported",
        "info",
        "engine dream ledger initialized",
        json!({"runs":imported.runs,"schedules":imported.schedules,"candidates":imported.candidates}),
    ));
}

fn deletions_line(path: &std::path::Path, cause: &'static str) -> Option<String> {
    render(
        "engine.deletions.unreadable",
        "error",
        "engine deletion registry cannot be read",
        json!({"path":path.to_string_lossy(),"cause":cause}),
    )
}

/// Name a deletion registry that stops the writes of its agent. The path is the one datum an
/// operator needs to repair it; its content never enters the record.
pub(crate) fn deletions_unreadable(path: &std::path::Path, cause: &'static str) {
    write(deletions_line(path, cause));
}

/// Say that a store knew of more deletions than there are records, and where these belong. The store stays
/// closed until they are back.
pub(crate) fn deletions_missing(directory: &std::path::Path) {
    write(render(
        "engine.deletions.missing",
        "error",
        "engine deletion records are missing; the store stays closed until they are back",
        json!({"path":directory.to_string_lossy()}),
    ));
}

fn lifecycle_line(state: Lifecycle, reason: Reason) -> Option<String> {
    render(
        "engine.process.lifecycle",
        "info",
        "engine process lifecycle changed",
        json!({"state":state.as_str(),"reason":reason.as_str(),"pid":std::process::id()}),
    )
}

fn error_kind(error: &io::Error) -> &'static str {
    #[cfg(unix)]
    if error.raw_os_error().is_some_and(|code| {
        [
            libc::EMFILE,
            libc::ENFILE,
            libc::ENOMEM,
            libc::ENOSPC,
            libc::EAGAIN,
        ]
        .contains(&code)
    }) {
        return "resource-limit";
    }
    #[cfg(windows)]
    if matches!(error.raw_os_error(), Some(4 | 8 | 14 | 1450)) {
        return "resource-limit";
    }
    match error.kind() {
        io::ErrorKind::PermissionDenied => "permission",
        io::ErrorKind::InvalidInput | io::ErrorKind::InvalidData => "invalid-input",
        io::ErrorKind::BrokenPipe
        | io::ErrorKind::UnexpectedEof
        | io::ErrorKind::ConnectionAborted
        | io::ErrorKind::ConnectionReset
        | io::ErrorKind::NotConnected
        | io::ErrorKind::WriteZero => "connection-closed",
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => "timeout",
        io::ErrorKind::Interrupted => "interrupted",
        io::ErrorKind::NotFound => "not-found",
        io::ErrorKind::Unsupported => "unsupported",
        io::ErrorKind::OutOfMemory => "resource-limit",
        _ => "other",
    }
}

fn failure_line(stage: Stage, error: &io::Error) -> Option<String> {
    let mut attrs =
        json!({"stage":stage.as_str(),"error_kind":error_kind(error),"pid":std::process::id()});
    if let Some(code) = error.raw_os_error() {
        attrs["os_error"] = json!(code);
    }
    render(
        "engine.process.error",
        "warn",
        "engine local boundary failed",
        attrs,
    )
}

/// A repeated report of one kind is written at most once in this time.
const REPORT_WINDOW: Duration = Duration::from_secs(60);
/// How often the writer looks for counts of windows that have ended.
const SWEEP: Duration = Duration::from_secs(1);
/// How long a panic of the main thread waits for its record before the process ends.
const PANIC_FLUSH: Duration = Duration::from_millis(100);

/// What a bounded report is about. Both parts are literals of this crate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Key {
    capture: bool,
    subject: &'static str,
    reason: &'static str,
}

fn report_line(key: Key) -> Option<String> {
    if key.capture {
        render(
            "engine.capture.failed",
            "error",
            "capture failed",
            json!({"operation":key.subject,"reason":key.reason}),
        )
    } else {
        render(
            "engine.status.degraded",
            "warn",
            "engine degraded",
            json!({"status":"degraded","component":key.subject,"reason":key.reason}),
        )
    }
}

fn suppressed_line(dropped: u64, window: Option<Duration>, reason: &str) -> Option<String> {
    let mut attrs = json!({"dropped":dropped,"reason":reason});
    if let Some(window) = window {
        attrs["window_ms"] = json!(u64::try_from(window.as_millis()).unwrap_or(u64::MAX));
    }
    render("log.suppressed", "warn", "log records suppressed", attrs)
}

/// The count of one kind's reports that were not written.
fn held_line(key: Key, held: u64, window: Duration) -> Option<String> {
    let reason = format!("{}:{}", key.subject, key.reason);
    suppressed_line(held, Some(window), &reason)
}

struct Window {
    since: Instant,
    held: u64,
}

/// One window per kind; the kinds are literals, so the map stays small.
#[derive(Default)]
struct Throttle(HashMap<Key, Window>);

impl Throttle {
    /// `Some` when this report is to be written now, with the count an ended window still holds.
    fn admit(&mut self, key: Key, now: Instant) -> Option<(u64, Duration)> {
        if let Some(window) = self.0.get_mut(&key) {
            let age = now.saturating_duration_since(window.since);
            if age < REPORT_WINDOW {
                window.held = window.held.saturating_add(1);
                return None;
            }
            let held = std::mem::take(&mut window.held);
            window.since = now;
            return Some((held, REPORT_WINDOW));
        }
        self.0.insert(
            key,
            Window {
                since: now,
                held: 0,
            },
        );
        Some((0, Duration::ZERO))
    }

    /// The counts of ended windows, or of every window with `all`; each count is returned once.
    fn take(&mut self, now: Instant, all: bool) -> Vec<(Key, u64, Duration)> {
        let mut counts = Vec::new();
        self.0.retain(|key, window| {
            let age = now.saturating_duration_since(window.since);
            let ended = age >= REPORT_WINDOW;
            if window.held > 0 && (ended || all) {
                let held = std::mem::take(&mut window.held);
                counts.push((*key, held, age.min(REPORT_WINDOW)));
            }
            !ended || window.held > 0
        });
        counts
    }
}

/// What producers and the writer share. The lock is never held across a write.
#[derive(Default)]
struct Shared {
    throttle: Mutex<Throttle>,
    /// Records a full queue did not take.
    lost: AtomicU64,
    /// Whether the writer has been given anything, so that it may be busy on stderr.
    used: AtomicBool,
}

impl Shared {
    fn throttle(&self) -> MutexGuard<'_, Throttle> {
        self.throttle.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Write what is owed: counts of ended windows (all of them with `all`) and lost records.
    fn settle(&self, sink: &mut impl Write, all: bool) {
        let counts = self.throttle().take(Instant::now(), all);
        for line in counts
            .into_iter()
            .filter_map(|(key, held, window)| held_line(key, held, window))
        {
            let _ = writeln!(sink, "{line}");
        }
        let lost = self.lost.swap(0, Ordering::Relaxed);
        if lost > 0 {
            if let Some(line) = suppressed_line(lost, None, "queue-full") {
                let _ = writeln!(sink, "{line}");
            }
        }
    }
}

enum Command {
    Line(String),
    /// A panic in the named subject; the writer renders it, the panic hook does not.
    Panic(&'static str),
    Flush(mpsc::SyncSender<()>),
}

struct Queue {
    sender: mpsc::SyncSender<Command>,
    shared: Arc<Shared>,
}

static QUEUE: OnceLock<Option<Queue>> = OnceLock::new();

impl Queue {
    fn new(mut sink: impl Write + Send + 'static) -> Option<Self> {
        let (sender, receiver) = mpsc::sync_channel(64);
        let shared = Arc::new(Shared::default());
        let writer = shared.clone();
        let _worker = std::thread::Builder::new()
            .name("engine-diagnostics".into())
            .spawn(move || loop {
                // Only an open window needs the clock; otherwise the writer sleeps.
                let waiting = !writer.throttle().0.is_empty();
                let command = if waiting {
                    receiver.recv_timeout(SWEEP)
                } else {
                    receiver
                        .recv()
                        .map_err(|_| mpsc::RecvTimeoutError::Disconnected)
                };
                match command {
                    Ok(Command::Line(line)) => {
                        let _ = writeln!(sink, "{line}");
                    }
                    Ok(Command::Panic(subject)) => {
                        let key = Key {
                            capture: false,
                            subject,
                            reason: "panic",
                        };
                        let admitted = writer.throttle().admit(key, Instant::now());
                        if let Some((held, window)) = admitted {
                            let before = (held > 0).then(|| held_line(key, held, window));
                            for line in before.into_iter().chain([report_line(key)]).flatten() {
                                let _ = writeln!(sink, "{line}");
                            }
                        }
                    }
                    Ok(Command::Flush(done)) => {
                        writer.settle(&mut sink, true);
                        let _ = sink.flush();
                        let _ = done.try_send(());
                        continue;
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        writer.settle(&mut sink, true);
                        break;
                    }
                }
                writer.settle(&mut sink, false);
            })
            .ok()?;
        Some(Self { sender, shared })
    }

    /// Never blocks: a full queue counts `stands_for` records as lost.
    fn send(&self, command: Command, stands_for: u64) {
        self.shared.used.store(true, Ordering::Relaxed);
        // A slow or abandoned stderr cannot stall serving or the shutdown deadline.
        // Never allocate unbounded buffers or spawn per line.
        if self.sender.try_send(command).is_err() {
            self.shared.lost.fetch_add(stands_for, Ordering::Relaxed);
        }
    }

    fn write(&self, line: String) {
        self.send(Command::Line(line), 1);
    }

    fn report(&self, key: Key, now: Instant) {
        let admitted = self.shared.throttle().admit(key, now);
        let Some((held, window)) = admitted else {
            return;
        };
        if held > 0 {
            if let Some(line) = held_line(key, held, window) {
                self.send(Command::Line(line), held);
            }
        }
        if let Some(line) = report_line(key) {
            self.write(line);
        }
    }

    /// Takes no lock and renders nothing: the panicking thread may hold either.
    fn panicked(&self, file: Option<&str>) {
        self.send(Command::Panic(panic_subject(file)), 1);
    }

    fn flush(&self, timeout: Duration) {
        let end = Instant::now() + timeout;
        let (sender, receiver) = mpsc::sync_channel(1);
        let mut command = Command::Flush(sender);
        loop {
            match self.sender.try_send(command) {
                Ok(()) => break,
                Err(mpsc::TrySendError::Full(back)) if Instant::now() < end => {
                    command = back;
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(_) => return,
            }
        }
        let _ = receiver.recv_timeout(end.saturating_duration_since(Instant::now()));
    }
}

/// A panic in this workspace's sources (compiled with relative paths) is told apart from one in
/// a dependency. Neither the path nor the panic's text is kept: the event has no field for them.
fn panic_subject(file: Option<&str>) -> &'static str {
    match file {
        Some(file)
            if file.starts_with("crates/plur1bus") || file.starts_with("crates\\plur1bus") =>
        {
            "engine"
        }
        _ => "dependency",
    }
}

fn queue() -> Option<&'static Queue> {
    QUEUE.get_or_init(|| Queue::new(io::stderr())).as_ref()
}

/// Whether a record has been handed to the writer, or the writer could not be started.
/// Runtime exit paths must not fall back to a blocking stderr write then: the diagnostic
/// worker may already be blocked on that same stream's lock or pipe. A writer that was only
/// started (for the panic hook) has written nothing, so a refused start still says why.
pub fn initialized() -> bool {
    match QUEUE.get() {
        None => false,
        Some(None) => true,
        Some(Some(queue)) => queue.shared.used.load(Ordering::Relaxed),
    }
}

fn write(line: Option<String>) {
    if let (Some(line), Some(queue)) = (line, queue()) {
        queue.write(line);
    }
}

/// What this thread reported, for the tests of the places that report.
#[cfg(test)]
pub(crate) mod reported {
    use std::cell::RefCell;

    thread_local! {
        static PAIRS: RefCell<Vec<(&'static str, &'static str)>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) fn note(subject: &'static str, reason: &'static str) {
        PAIRS.with_borrow_mut(|pairs| pairs.push((subject, reason)));
    }

    pub(crate) fn take() -> Vec<(&'static str, &'static str)> {
        PAIRS.take()
    }
}

fn report(key: Key) {
    #[cfg(test)]
    reported::note(key.subject, key.reason);
    if let Some(queue) = queue() {
        queue.report(key, Instant::now());
    }
}

/// A capture, or a part of one, failed. `operation` is the stage, `reason` a fixed code.
pub(crate) fn capture_failed(operation: &'static str, reason: &'static str) {
    report(Key {
        capture: true,
        subject: operation,
        reason,
    });
}

/// A part of the engine cannot do its work. Both arguments are fixed categories.
pub(crate) fn degraded(component: &'static str, reason: &'static str) {
    report(Key {
        capture: false,
        subject: component,
        reason,
    });
}

/// Replace the default panic output of the serving process: a panic's text can quote data.
/// Unwinding and `catch_unwind` behave as before.
pub fn install_panic_hook() {
    // Started here, so that the hook never has to start the writer.
    let _ = queue();
    std::panic::set_hook(Box::new(|info| {
        let Some(queue) = QUEUE.get().and_then(Option::as_ref) else {
            return;
        };
        queue.panicked(info.location().map(std::panic::Location::file));
        // Only the main thread's panic ends the process before the writer has run.
        if std::thread::current().name() == Some("main") {
            queue.flush(PANIC_FLUSH);
        }
    }));
}

/// Emit one fixed lifecycle category; stdout remains exclusively the readiness protocol.
pub fn lifecycle(state: Lifecycle, reason: Reason) {
    write(lifecycle_line(state, reason));
}

/// Emit only the OS error class/number; `error.to_string()` is deliberately never evaluated.
pub fn failure(stage: Stage, error: &io::Error) {
    write(failure_line(stage, error));
}

/// Best-effort flush bounded by the caller's remaining shutdown budget.
pub fn flush(timeout: Duration) {
    if let Some(queue) = queue() {
        queue.flush(timeout);
    }
}

#[cfg(test)]
mod tests {
    // Synthetic diagnostics must validate; failed fixture setup is a failing test.
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;

    #[test]
    fn blocked_stderr_never_blocks_producers_or_grows_the_queue() {
        struct BlockedSink {
            started: Option<mpsc::Sender<()>>,
            release: mpsc::Receiver<()>,
        }
        impl Write for BlockedSink {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                if let Some(started) = self.started.take() {
                    started.send(()).map_err(io::Error::other)?;
                    self.release.recv().map_err(io::Error::other)?;
                }
                Ok(bytes.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        struct Release(Option<mpsc::Sender<()>>);
        impl Drop for Release {
            fn drop(&mut self) {
                if let Some(sender) = self.0.take() {
                    let _ = sender.send(());
                }
            }
        }
        let (started, waiting) = mpsc::channel();
        let (release, resume) = mpsc::channel();
        let release = Release(Some(release));
        let queue = Queue::new(BlockedSink {
            started: Some(started),
            release: resume,
        })
        .unwrap();
        queue.write("first record".into());
        waiting.recv_timeout(Duration::from_secs(5)).unwrap();
        let producer = Queue {
            sender: queue.sender.clone(),
            shared: queue.shared.clone(),
        };
        let (done, finished) = mpsc::channel();
        let producer = std::thread::Builder::new()
            .spawn(move || {
                for _ in 0..256 {
                    producer.write("bounded record".into());
                }
                // The sink has not been released; the queue must now be full, not growing.
                assert!(matches!(
                    producer.sender.try_send(Command::Line("extra".into())),
                    Err(mpsc::TrySendError::Full(_))
                ));
                done.send(()).unwrap();
            })
            .unwrap();
        finished
            .recv_timeout(Duration::from_secs(5))
            .expect("blocked stderr must not block the engine");
        drop(release);
        producer.join().unwrap();
    }

    #[test]
    fn lifecycle_records_validate_and_keep_the_shared_key_order() {
        for (state, reason) in [
            (Lifecycle::Started, Reason::Ready),
            (Lifecycle::Orphaned, Reason::StdinClosed),
            (Lifecycle::Adopted, Reason::Adopted),
            (Lifecycle::Stopping, Reason::Signal),
            (Lifecycle::Stopped, Reason::Shutdown),
            (Lifecycle::Stopped, Reason::StampOwnerLive),
            (Lifecycle::Stopped, Reason::StampAgeRule),
            (Lifecycle::Stopped, Reason::ProcessLockHeld),
            (Lifecycle::Stopped, Reason::EndpointLive),
        ] {
            let line = lifecycle_line(state, reason).expect("registered lifecycle record");
            assert!(plur1bus_log_schema::validate_line(&line).is_ok());
            assert!(line.starts_with("{\"ts\":"));
            assert!(line.len() < 512);
        }
    }

    #[test]
    fn an_unreadable_deletion_registry_is_a_registered_record_for_every_cause() {
        for cause in ["damaged", "io", "untrusted-path"] {
            let line = deletions_line(
                std::path::Path::new("/home/fixture/state/_tombstones/agent.jsonl"),
                cause,
            )
            .expect("registered record");
            let value: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(value["attrs"]["cause"], cause);
            assert_eq!(value["attrs"].as_object().unwrap().len(), 2);
        }
    }

    #[test]
    fn injected_error_content_is_absent_from_the_diagnostic() {
        let error = io::Error::other("PRIVATE-MEMORY credential=FAKE-value Bearer FAKE-token");
        let line = failure_line(Stage::Peer, &error).expect("registered error record");
        assert!(
            !line.contains("PRIVATE") && !line.contains("credential") && !line.contains("FAKE")
        );
        assert!(plur1bus_log_schema::validate_line(&line).is_ok());
        let value: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(value["attrs"]["error_kind"], "other");
        assert_eq!(value["attrs"].as_object().unwrap().len(), 3);
    }

    #[cfg(unix)]
    #[test]
    fn descriptor_exhaustion_has_a_fixed_class_and_the_errno() {
        let line =
            failure_line(Stage::Accept, &io::Error::from_raw_os_error(libc::EMFILE)).unwrap();
        let value: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(value["attrs"]["error_kind"], "resource-limit");
        assert_eq!(value["attrs"]["os_error"], libc::EMFILE);
    }

    fn key(subject: &'static str, reason: &'static str) -> Key {
        Key {
            capture: false,
            subject,
            reason,
        }
    }

    /// A sink the test can read after the writer has answered a flush.
    #[derive(Clone, Default)]
    struct Kept(Arc<Mutex<Vec<u8>>>);
    impl Write for Kept {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    impl Kept {
        fn records(&self) -> Vec<Value> {
            String::from_utf8(self.0.lock().unwrap().clone())
                .unwrap()
                .lines()
                .map(|line| {
                    plur1bus_log_schema::validate_line(line).expect("registered record");
                    serde_json::from_str(line).unwrap()
                })
                .collect()
        }
    }

    #[test]
    fn one_report_per_window_and_kind_and_every_other_one_is_counted_once() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let (one, other) = (
            key("neo", "drain-panicked"),
            key("recall", "mood-unavailable"),
        );
        let mut throttle = Throttle::default();
        assert_eq!(throttle.admit(one, at(0)), Some((0, Duration::ZERO)));
        assert_eq!(throttle.admit(one, at(1)), None);
        assert_eq!(throttle.admit(one, at(59)), None);
        assert_eq!(throttle.admit(other, at(59)), Some((0, Duration::ZERO)));
        assert!(throttle.take(at(59), false).is_empty());
        // The next report of an ended window carries what that window held.
        assert_eq!(throttle.admit(one, at(60)), Some((2, REPORT_WINDOW)));
        // Without a next report the writer's look finds the count, once.
        assert_eq!(throttle.admit(one, at(61)), None);
        assert!(throttle.take(at(119), false).is_empty());
        assert_eq!(throttle.take(at(120), false), [(one, 1, REPORT_WINDOW)]);
        assert!(throttle.take(at(121), true).is_empty());
        assert!(throttle.0.is_empty(), "ended windows are dropped");
        // At a stop an open window gives up its count too.
        assert!(throttle.admit(one, at(200)).is_some());
        assert_eq!(throttle.admit(one, at(201)), None);
        assert_eq!(
            throttle.take(at(210), true),
            [(one, 1, Duration::from_secs(10))]
        );
        assert_eq!(throttle.admit(one, at(211)), None, "the window stays");
    }

    #[test]
    fn a_flush_writes_the_count_of_the_window_that_is_still_open() {
        let sink = Kept::default();
        let queue = Queue::new(sink.clone()).unwrap();
        for _ in 0..4 {
            queue.report(key("jobs", "root-not-bound"), Instant::now());
        }
        queue.flush(Duration::from_secs(5));
        let records = sink.records();
        assert_eq!(records.len(), 2, "{records:?}");
        assert_eq!(records[0]["event"], "engine.status.degraded");
        assert_eq!(records[0]["attrs"]["component"], "jobs");
        assert_eq!(records[1]["event"], "log.suppressed");
        assert_eq!(records[1]["attrs"]["dropped"], 3);
        assert_eq!(records[1]["attrs"]["reason"], "jobs:root-not-bound");
    }

    #[test]
    fn records_a_full_queue_did_not_take_are_counted() {
        struct Held {
            release: mpsc::Receiver<()>,
            waiting: Option<mpsc::Sender<()>>,
            kept: Kept,
        }
        impl Write for Held {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                if let Some(waiting) = self.waiting.take() {
                    waiting.send(()).map_err(io::Error::other)?;
                    self.release.recv().map_err(io::Error::other)?;
                }
                self.kept.write(bytes)
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let (release, resume) = mpsc::channel();
        let (started, waiting) = mpsc::channel();
        let kept = Kept::default();
        let queue = Queue::new(Held {
            release: resume,
            waiting: Some(started),
            kept: kept.clone(),
        })
        .unwrap();
        let line = report_line(key("neo", "drain-panicked")).unwrap();
        queue.write(line.clone());
        waiting.recv_timeout(Duration::from_secs(5)).unwrap();
        for _ in 0..70 {
            queue.write(line.clone());
        }
        release.send(()).unwrap();
        queue.flush(Duration::from_secs(5));
        let records = kept.records();
        let lost: Vec<_> = records
            .iter()
            .filter(|record| record["attrs"]["reason"] == "queue-full")
            .collect();
        assert_eq!(lost.len(), 1, "{records:?}");
        // 64 waited in the queue behind the one being written.
        assert_eq!(lost[0]["attrs"]["dropped"], 6);
        assert_eq!(records.len(), 1 + 64 + 1);
    }

    fn sources(dir: &std::path::Path, out: &mut Vec<(std::path::PathBuf, String)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                sources(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let text = std::fs::read_to_string(&path).unwrap();
                out.push((path, text));
            }
        }
    }

    fn engine_sources() -> Vec<(std::path::PathBuf, String)> {
        let mut out = Vec::new();
        sources(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut out,
        );
        assert!(out.len() > 100, "the sources were read");
        out
    }

    #[test]
    fn no_warning_or_error_goes_to_a_logger_nobody_installs() {
        // Split, so that this list does not match itself.
        let forbidden = [
            concat!("log::", "warn!"),
            concat!("log::", "error!"),
            concat!("log::", "log!"),
            concat!("use ", "log::"),
        ];
        let found: Vec<String> = engine_sources()
            .iter()
            .filter(|(_, text)| forbidden.iter().any(|word| text.contains(word)))
            .map(|(path, _)| path.display().to_string())
            .collect();
        assert!(
            found.is_empty(),
            "the engine installs no logger; use rpc::diagnostics: {found:?}"
        );
    }

    #[test]
    fn every_literal_category_of_the_sources_is_a_registered_record() {
        let call = regex::Regex::new(r#"degraded\(\s*"([^"]*)",\s*"([^"]*)""#).unwrap();
        let mut pairs: Vec<(String, String)> = engine_sources()
            .iter()
            .flat_map(|(_, text)| {
                call.captures_iter(text)
                    .map(|found| (found[1].to_owned(), found[2].to_owned()))
                    .collect::<Vec<_>>()
            })
            .collect();
        assert!(pairs.len() >= 21, "{pairs:?}");
        // Reasons that reach a call through a variable.
        for (component, reasons) in [
            (
                "capture",
                &["recovery-first-pass-panicked", "recovery-sweep-panicked"][..],
            ),
            (
                "neo-plans",
                &[
                    "recovery-exhausted",
                    "workspace-identity-changed",
                    "workspace-policy-disabled",
                    "identity-mismatch",
                    "store-refused",
                    "store-fractional-value",
                    "untrusted-path",
                    "tombstone-blocked",
                    "embedding-refused",
                    "host-refused",
                    "operation-refused",
                    "invalid-input",
                ],
            ),
            (
                "correction-neo",
                &[
                    "neo-root-unavailable",
                    "edges-and-event-deferred",
                    "edges-failed",
                    "event-failed",
                ],
            ),
            (
                "store",
                &[
                    "chat-not-stored-old-format",
                    "chat-not-stored-columns-not-added",
                ],
            ),
            (
                "store-compaction",
                &[
                    "conflict-streak",
                    "timeout",
                    "backend",
                    "open",
                    "conflict",
                    "other",
                ],
            ),
            (
                "workspace-keys",
                &[
                    "file-gone",
                    "untrusted-file",
                    "unreadable",
                    "damaged",
                    "unknown-version",
                    "agent-listed-twice",
                    "sharing-not-declared",
                    "store-not-listed",
                    "key-of-another-agent",
                    "entry-gone",
                    "entry-changed",
                    "note-unreadable",
                    "earlier-key-found",
                    "cards-under-the-directory",
                    "search-incomplete",
                    "not-recorded",
                ],
            ),
            ("root-id", &["root-id-missing", "root-id-damaged"]),
            (
                "neo-root",
                &["earlier-file-left", "earlier-plan-superseded"],
            ),
            ("mood", &["earlier-file-left", "earlier-file-unreadable"]),
            ("neo-revision", &["given-up"]),
            ("memory", &["export-incomplete", "break-glass-incomplete"]),
            ("knowledge", &["card-without-proved-person"]),
            (
                "reembedding",
                &[
                    "selected-generation-not-in-use",
                    "former-generation-missing",
                    "migration-record-not-settled",
                ],
            ),
            (
                "store",
                &[
                    "deletions-not-counted",
                    "deletions-wait-in-other-generation",
                    "deletions-wait-in-unreadable-table",
                    "shared-copies-not-closed",
                    "withdrawal-not-written",
                ],
            ),
            ("engine", &["panic"]),
            ("dependency", &["panic"]),
        ] {
            pairs.extend(
                reasons
                    .iter()
                    .map(|r| (component.to_owned(), (*r).to_owned())),
            );
        }
        for (component, reason) in pairs {
            let fixed = key(component.leak(), reason.leak());
            assert!(report_line(fixed).is_some(), "{fixed:?}");
            assert!(held_line(fixed, 1, REPORT_WINDOW).is_some(), "{fixed:?}");
        }
        let longest = Key {
            capture: true,
            subject: "late-capture-settlement",
            reason: "memory-operation-failure",
        };
        assert!(report_line(longest).is_some());
        assert!(held_line(longest, u64::MAX, REPORT_WINDOW).is_some());
    }

    #[test]
    fn the_panic_hook_writes_a_category_and_never_the_text() {
        const CHILD: &str = "PLUR1BUS_PANIC_HOOK_CHILD";
        const SECRET: &str = "PRIVATE-PANIC-TEXT";
        if std::env::var_os(CHILD).is_some() {
            install_panic_hook();
            let caught = std::panic::catch_unwind(|| panic!("{SECRET}"));
            assert!(caught.is_err(), "unwinding still happens");
            flush(Duration::from_secs(5));
            return;
        }
        let name = std::thread::current().name().unwrap().to_owned();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([name.as_str(), "--exact", "--nocapture"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&child.stderr);
        assert!(child.status.success(), "{stderr}");
        assert!(!stderr.contains(SECRET), "{stderr}");
        assert!(!stderr.contains("diagnostics.rs"), "{stderr}");
        let record: Value = stderr
            .lines()
            .find_map(|line| serde_json::from_str(line).ok())
            .unwrap_or_else(|| panic!("no record: {stderr}"));
        assert_eq!(record["attrs"]["component"], "engine", "{record}");
        assert_eq!(record["attrs"]["reason"], "panic");
    }

    #[test]
    fn a_dependency_is_told_apart_by_its_path() {
        assert_eq!(panic_subject(Some(file!())), "engine");
        assert_eq!(
            panic_subject(Some("/home/u/.cargo/registry/src/x/lance-1.0.0/src/lib.rs")),
            "dependency"
        );
        assert_eq!(panic_subject(None), "dependency");
    }
}
