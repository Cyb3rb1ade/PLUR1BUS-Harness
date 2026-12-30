//! A turn cut off while the engine captures it, and its redelivery by the Core's journal.
//!
//! `memory add` hands the live capture and its journal line the same run ID, but not always the
//! same person key. The live turn acts as the local owner (`user:v2:`), and so does the replayed
//! line; where it may be somebody else's, on Windows and from an earlier Core it acts as the CLI
//! caller (`user:v1:`, ADR-012 §7). The Core's stop cancels a live capture, the CLI then journals
//! the turn, and the next Core replays it. Whatever the first attempt left must neither refuse
//! that line for good nor store the turn twice.
//!
//! Neo is off except where a test needs it: its projection memos are shared by the whole
//! test process and hold 64 workspaces, and other tests count on finding theirs again.
use super::*;
use crate::capture::pipeline::{at_post_points, PostPoint};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// What the Core answers to one host call of the engine.
enum Fate {
    Alive,
    /// This one call fails; the Core lives on.
    Fails(HostError),
    /// The Core is gone: this call and every later one fail until the next Core is there.
    Gone,
}
type Plan = Box<dyn Fn(&Path) -> Fate + Send + Sync>;
type AtDeath = Box<dyn FnOnce() + Send>;

/// A Core that goes away in the middle of a turn, and the next one that replaces it.
struct DyingCore {
    inner: Arc<FakeHost>,
    root: PathBuf,
    plan: Plan,
    /// The turn's own cancellation, raised when the Core goes; `None`: only the calls fail.
    turn: Option<Cancel>,
    /// What happens in the instant the Core goes away.
    at_death: Mutex<Option<AtDeath>>,
    dead: AtomicBool,
    replaced: AtomicBool,
    /// What the next Core answers instead, if anything.
    next: Mutex<Option<Arc<Plan>>>,
}
impl HostServices for DyingCore {
    fn state_dir(&self) -> &Path {
        self.inner.state_dir()
    }
    fn config(&self) -> EngineConfig {
        self.inner.config()
    }
    fn workspace_dir(&self, agent: &AgentId) -> Result<Option<PathBuf>, HostError> {
        if self.replaced.load(Ordering::SeqCst) {
            // Not under the lock: a plan may block its own caller only.
            let plan = self.next.lock().unwrap().clone();
            if let Some(plan) = plan {
                if let Fate::Fails(error) = plan(&self.root) {
                    return Err(error);
                }
            }
            return self.inner.workspace_dir(agent);
        }
        if !self.dead.load(Ordering::SeqCst) {
            match (self.plan)(&self.root) {
                Fate::Alive => return self.inner.workspace_dir(agent),
                Fate::Fails(error) => return Err(error),
                Fate::Gone => {}
            }
        }
        self.dead.store(true, Ordering::SeqCst);
        let at_death = self.at_death.lock().unwrap().take();
        if let Some(act) = at_death {
            act();
        }
        if let Some(turn) = &self.turn {
            turn.cancel();
        }
        Err(HostError::Unavailable)
    }
    fn llm(&self) -> Option<&dyn LlmPort> {
        self.inner.llm()
    }
    fn secrets(&self) -> Option<&dyn SecretPort> {
        self.inner.secrets()
    }
    fn egress(&self) -> &dyn EgressGate {
        self.inner.egress()
    }
    fn emit(&self, event: &str, payload: Value) {
        self.inner.emit(event, payload);
    }
    fn now_ms(&self) -> i64 {
        self.inner.now_ms()
    }
    fn platform(&self) -> &PlatformCapabilities {
        self.inner.platform()
    }
    fn journal_backlog(&self) -> Option<JournalBacklog> {
        self.inner.journal_backlog()
    }
}

impl DyingCore {
    /// What the next Core answers from now on.
    fn answer(&self, plan: impl Fn(&Path) -> Fate + Send + Sync + 'static) {
        *self.next.lock().unwrap() = Some(Arc::new(Box::new(plan)));
    }
}

/// How many rows the agent's table holds, for plans that look at every host call. A long
/// turn makes hundreds of them: reading the table each time cost more than the capture that
/// was watched, and counted against the capture's deadline. So the table is read again only
/// after a commit, which adds or rewrites a version manifest.
fn row_count(root: &Path) -> usize {
    type Versions = Vec<(std::ffi::OsString, u64, Option<std::time::SystemTime>)>;
    static SEEN: Mutex<BTreeMap<PathBuf, (Versions, usize)>> = Mutex::new(BTreeMap::new());
    let table = root.join("db/current/agent/memories.lance/_versions");
    // Listed before the rows are read: a commit in between is read by the next look.
    let mut versions: Versions = fs::read_dir(table)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| {
            let file = entry.metadata().ok();
            let length = file.as_ref().map_or(0, fs::Metadata::len);
            let written = file.and_then(|file| file.modified().ok());
            (entry.file_name(), length, written)
        })
        .collect();
    versions.sort();
    if let Some((seen, count)) = SEEN.lock().unwrap().get(root) {
        if *seen == versions && !versions.is_empty() {
            return *count;
        }
    }
    let count = rows(root, "agent").len();
    SEEN.lock()
        .unwrap()
        .insert(root.to_path_buf(), (versions, count));
    count
}

/// The Core goes away once `after` rows are committed.
fn after_rows(after: usize) -> Plan {
    Box::new(move |root| {
        if row_count(root) < after {
            Fate::Alive
        } else {
            Fate::Gone
        }
    })
}
/// One failed host call after the first row makes the second fail, and the turn's result
/// `capture-incomplete`; then the Core goes as soon as `gone` says so.
fn second_row_fails(gone: impl Fn(&Path) -> bool + Send + Sync + 'static) -> Plan {
    let failed = AtomicBool::new(false);
    Box::new(move |root| {
        if row_count(root) == 0 {
            Fate::Alive
        } else if !failed.swap(true, Ordering::SeqCst) {
            Fate::Fails(HostError::Unavailable)
        } else if gone(root) {
            Fate::Gone
        } else {
            Fate::Alive
        }
    })
}

/// A Core that stays, and answers as `plan` says.
fn living(
    inner: Arc<FakeHost>,
    root: &Path,
    plan: impl Fn(&Path) -> Fate + Send + Sync + 'static,
) -> Arc<DyingCore> {
    let core = DyingCore {
        inner,
        root: root.to_path_buf(),
        plan: Box::new(|_| Fate::Alive),
        turn: None,
        at_death: Mutex::new(None),
        dead: AtomicBool::new(false),
        replaced: AtomicBool::new(true),
        next: Mutex::new(None),
    };
    core.answer(plan);
    Arc::new(core)
}

/// Capture `turn` with a Core that goes away as `plan` says; the engine lives on and the
/// next Core answers from here on.
fn cut_off_with(
    root: &Path,
    turn: &TurnRecord,
    plan: Plan,
    cancelled: bool,
    at_death: Option<AtDeath>,
) -> (ProcessEngine, Arc<DyingCore>, Value) {
    cut_off_on(host(root), root, turn, plan, cancelled, at_death)
}
fn cut_off_on(
    inner: Arc<FakeHost>,
    root: &Path,
    turn: &TurnRecord,
    plan: Plan,
    cancelled: bool,
    at_death: Option<AtDeath>,
) -> (ProcessEngine, Arc<DyingCore>, Value) {
    // These tests look at what waits, however slow the machine is.
    crate::capture::accept::hold_back(root.join("state"));
    let core = Arc::new(DyingCore {
        inner,
        root: root.to_path_buf(),
        plan,
        turn: cancelled.then(|| turn.cancel.clone()),
        at_death: Mutex::new(at_death),
        dead: AtomicBool::new(false),
        replaced: AtomicBool::new(false),
        next: Mutex::new(None),
    });
    let engine = ProcessEngine::new(core.clone(), Some(Seam::FlatEmbedder)).unwrap();
    let first = capture(&engine, turn.clone());
    core.replaced.store(true, Ordering::SeqCst);
    assert!(core.dead.load(Ordering::SeqCst), "{first}");
    (engine, core, first)
}
/// [`cut_off_reporting`] for a turn that is not reported as stored, so the CLI journals it.
fn cut_off(root: &Path, turn: &TurnRecord, after: usize, cancelled: bool) -> ProcessEngine {
    cut_off_reporting(root, turn, after, cancelled, 0)
}
/// Cut `turn` off after `after` rows; its caller is told that `stored` rows are kept.
fn cut_off_reporting(
    root: &Path,
    turn: &TurnRecord,
    after: usize,
    cancelled: bool,
    stored: usize,
) -> ProcessEngine {
    let (engine, _, first) = cut_off_with(root, turn, after_rows(after), cancelled, None);
    assert_eq!(first["stored"], stored, "{first}");
    // A turn that is kept whole carries no reason: in particular it is not `aborted`.
    assert!(stored == 0 || first.get("reason").is_none(), "{first}");
    engine
}
fn scratch() -> tempfile::TempDir {
    // As the Core does before its first turn: without it a `cli` caller proves nobody.
    crate::context::RouteVocabulary::shared()
        .register("cli")
        .unwrap();
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    // The workspaces exist before a turn names one.
    drop(host(scratch.path()));
    scratch
}
fn reopen(root: &Path) -> ProcessEngine {
    ProcessEngine::new(host(root), Some(Seam::FlatEmbedder)).unwrap()
}

/// The turn as the live `memory add` delivers it: the local owner's.
fn live(root: &Path) -> TurnRecord {
    user_turn(root, "local-owner", "journal:line")
}
/// The same turn as the Core's journal replay delivers it: the CLI caller's.
fn journaled(root: &Path) -> TurnRecord {
    let mut value = serde_json::to_value(live(root)).unwrap();
    let caller = crate::context::principal_key("cli", "local", "os-user");
    value["principal"]["user"] = json!(caller);
    value["principal"]["channel"] = json!("cli");
    value["principal"]["accountId"] = json!("local");
    value["principal"]["chat"] = json!({"id":"cli:os-user","kind":"direct"});
    let turn: TurnRecord = serde_json::from_value(value).unwrap();
    // The fixture is only worth something if the engine really proves this other person.
    let context =
        crate::context::RequestContext::build(&turn.principal, &turn.agent, host(root).as_ref())
            .unwrap();
    assert_eq!(context.owner_user_id, caller);
    turn
}
/// The same run and text from another linked person.
fn other_person(root: &Path) -> TurnRecord {
    user_turn(root, "somebody-else", "journal:line")
}
/// A turn whose rows carry no owner.
fn ownerless(_root: &Path) -> TurnRecord {
    turn("agent", "journal:line")
}
type Line = fn(&Path) -> TurnRecord;
const LINES: [(&str, Line); 3] = [
    ("journal", journaled),
    ("same owner", live),
    ("other person", other_person),
];

/// One message long enough to be stored as a whole and in parts.
fn long(root: &Path, line: Line) -> TurnRecord {
    let mut value = serde_json::to_value(line(root)).unwrap();
    let text = (1..=12)
        .map(|n| {
            format!(
                "Project fact number {n} says the archive label is colour {}.",
                n * 7
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    value["messages"] = json!([{"role":"user","content":text}]);
    serde_json::from_value(value).unwrap()
}
fn texts(root: &Path) -> Vec<String> {
    let mut texts = rows(root, "agent")
        .into_iter()
        .map(|row| row.text)
        .collect::<Vec<_>>();
    texts.sort();
    texts
}
fn snapshot(root: &Path) -> Value {
    let mut rows = rows(root, "agent");
    rows.sort_by(|a, b| a.id.cmp(&b.id));
    serde_json::to_value(rows).unwrap()
}
/// What the Core's journal replay counts as handled; anything else keeps the line.
fn handled(result: &Value) -> bool {
    result["reason"] == "duplicate-turn"
        || (result.get("reason").is_none()
            && result["stored"].as_u64().unwrap() + result["skipped"].as_u64().unwrap() > 0)
}
/// Redeliver: the line drains at the first delivery and the turn is there exactly once.
fn assert_drained_once(case: &str, root: &Path, engine: &ProcessEngine, line: &TurnRecord) {
    let redelivered = capture(engine, line.clone());
    assert!(handled(&redelivered), "{case}: kept: {redelivered}");
    assert_eq!(capture(engine, line.clone())["reason"], "duplicate-turn");
    assert_eq!(texts(root), [ASSISTANT, USER], "{case}");
    assert_eq!(pending_admissions(root), 0, "{case}");
}

/// The caller gives up once every row is committed: the result is known, so the turn is
/// reported as stored, not as `aborted`, and its redelivery is a duplicate.
#[test]
fn a_turn_cancelled_after_its_last_row_reports_what_it_stored() {
    let scratch = scratch();
    let root = scratch.path();
    let turn = live(root);
    let (cancel, hit) = (turn.cancel.clone(), Arc::new(AtomicBool::new(false)));
    let seen = hit.clone();
    let core = living(host(root), root, move |root| {
        if row_count(root) == 2 {
            seen.store(true, Ordering::SeqCst);
            cancel.cancel();
        }
        Fate::Alive
    });
    let engine = ProcessEngine::new(core, Some(Seam::FlatEmbedder)).unwrap();
    let first = capture(&engine, turn);
    assert!(hit.load(Ordering::SeqCst), "{first}");
    assert_eq!(first, json!({"stored":2,"skipped":0}));
    assert_drained_once("cancelled late", root, &engine, &journaled(root));
}

/// The hanging line of the kill soak: every row is committed, only its acknowledgement was
/// cut off. The turn is captured, whoever redelivers it, and keeps its rows and its owner.
#[test]
fn a_turn_cut_off_after_its_last_row_is_captured_whoever_redelivers_it() {
    for (case, line) in LINES {
        let scratch = scratch();
        let root = scratch.path();
        let plan = after_rows(2);
        let (engine, _, first) = cut_off_on(neo_host(root), root, &live(root), plan, true, None);
        // Only the caller gave up, after the last row: the known result stands.
        assert_eq!(first, json!({"stored":2,"skipped":0}), "{case}");
        assert_eq!(pending_admissions(root), 0, "{case}");
        let committed = snapshot(root);
        assert_drained_once(case, root, &engine, &line(root));
        assert_eq!(snapshot(root), committed, "{case}");
    }
}

/// Cut off between two rows, the turn is incomplete: the engine takes its own unchanged
/// rows back while it still holds their digests. Whoever redelivers the turn captures it
/// whole and as their own; nothing of the first attempt is left beside it.
#[test]
fn a_turn_cut_off_between_its_rows_takes_them_back_and_is_captured_whole() {
    for (case, line) in LINES.into_iter().chain([("ownerless", ownerless as Line)]) {
        let scratch = scratch();
        let root = scratch.path();
        let first: Line = if case == "ownerless" { ownerless } else { live };
        let engine = cut_off(root, &first(root), 1, true);
        // Ownerless rows wait for the redelivery, which takes them back itself.
        let left = usize::from(case == "ownerless");
        assert_eq!(rows(root, "agent").len(), left, "{case}");
        assert_eq!(pending_admissions(root), 0, "{case}");
        assert_drained_once(case, root, &engine, &line(root));
    }
}

/// The messages in Neo and the queue entries that still wait for a vector. A message whose vector
/// is there has a second line with the same ID.
fn in_neo(root: &Path) -> (Vec<String>, usize) {
    let (mut said, mut entries) = (BTreeMap::new(), BTreeMap::new());
    for workspace in fs::read_dir(root.join("db/_neo/workspaces")).unwrap() {
        let read = |name: &str| {
            let text = fs::read_to_string(workspace.as_ref().unwrap().path().join(name));
            let text = text.unwrap_or_default();
            // The last line may be half written while the engine runs.
            let whole = text.rfind('\n').map_or("", |end| &text[..end]);
            whole
                .lines()
                .map(|line| serde_json::from_str::<Value>(line).unwrap())
                .collect::<Vec<_>>()
        };
        for row in read("turn-journal.jsonl") {
            said.insert(
                row["id"].to_string(),
                row["content"].as_str().unwrap().to_owned(),
            );
        }
        for row in read("embedding-queue.jsonl") {
            entries.insert(row["id"].to_string(), row["status"] == "pending");
        }
    }
    let mut said: Vec<_> = said.into_values().collect();
    said.sort();
    (
        said,
        entries.into_values().filter(|pending| *pending).count(),
    )
}

/// Neo gets a turn before its cards are stored. Cut off in between, the turn is not stored for
/// its caller, so the CLI journals it. Whoever redelivers it: Neo has each message once, and
/// nothing of the first attempt waits for a vector that nobody makes. `written`: the Core goes
/// once Neo is done with the turn; otherwise while its plan is still open.
#[test]
fn a_turn_cut_off_after_neo_has_it_is_said_there_once() {
    for written in [true, false] {
        for (key, line) in LINES {
            let case = format!("written {written}, {key}");
            let scratch = scratch();
            let root = scratch.path();
            let inner = neo_host(root);
            let mut config = serde_json::to_value(inner.config()).unwrap();
            config["neo"]["embeddingDrain"] = json!({"enabled":true,"impact":"all"});
            inner.set_config(serde_json::from_value(config).unwrap());
            let plan: Plan = Box::new(move |root| {
                let workspaces = fs::read_dir(root.join("db/_neo/workspaces"));
                let reached = workspaces.into_iter().flatten().flatten().any(|workspace| {
                    let size = |name: &str| {
                        fs::metadata(workspace.path().join(name)).map_or(0, |file| file.len())
                    };
                    // A closed plan stays as a file without rows.
                    let open = fs::read_dir(workspace.path())
                        .unwrap()
                        .flatten()
                        .any(|file| {
                            file.file_name()
                                .to_string_lossy()
                                .starts_with("native-capture-pending-")
                                && fs::read_to_string(file.path())
                                    .is_ok_and(|plan| plan.contains("\"targetId\""))
                        });
                    size("embedding-queue.jsonl") > 0 && !(written && open)
                });
                if reached {
                    Fate::Gone
                } else {
                    Fate::Alive
                }
            });
            let (engine, _, first) = cut_off_on(inner, root, &live(root), plan, true, None);
            assert_eq!(first["stored"], 0, "{case}: {first}");
            assert_eq!(rows(root, "agent").len(), 0, "{case}");
            assert_drained_once(&case, root, &engine, &line(root));
            let end = std::time::Instant::now() + Duration::from_secs(60);
            while in_neo(root).1 > 0 {
                assert!(
                    std::time::Instant::now() < end,
                    "{case}: entries stay pending"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
            let expected = [ASSISTANT.to_owned(), USER.to_owned()];
            assert_eq!(in_neo(root).0, expected, "{case}");
        }
    }
}

/// Only the caller gives up; the host goes on answering, so nothing but the cancellation
/// itself ends the turn. Wherever it falls between the first row's record and the second row,
/// no part of the turn is reported as stored, and the redelivery captures it whole.
#[test]
fn a_turn_cancelled_between_its_rows_reports_nothing_as_stored() {
    for at in 1..=40 {
        let scratch = scratch();
        let root = scratch.path();
        let turn = live(root);
        let (cancel, calls) = (turn.cancel.clone(), AtomicUsize::new(0));
        let core = living(host(root), root, move |root| {
            let recorded = admission_files(root).iter().any(|file| {
                fs::read_to_string(file).is_ok_and(|record| !record.contains("\"rows\":{}"))
            });
            if recorded && calls.fetch_add(1, Ordering::SeqCst) + 1 == at {
                cancel.cancel();
            }
            Fate::Alive
        });
        let engine = ProcessEngine::new(core, Some(Seam::FlatEmbedder)).unwrap();
        let first = capture(&engine, turn);
        if first.get("reason").is_some() {
            assert_eq!(first["stored"], 0, "{at}: {first}");
        } else {
            assert_eq!(first["stored"], 2, "{at}: {first}");
        }
        assert_drained_once(&format!("call {at}"), root, &engine, &journaled(root));
    }
}

/// An ordinary `memory add` of a longer text is stored in many rows, so it is cut off
/// between two of them far more easily than a short one.
#[test]
fn one_long_message_cut_off_at_any_row_drains_from_the_journal() {
    let whole = {
        let scratch = scratch();
        let root = scratch.path();
        let engine = reopen(root);
        assert!(handled(&capture(&engine, long(root, live))));
        texts(root)
    };
    assert!(whole.len() > 3, "{whole:?}");
    for after in [1, whole.len() / 2, whole.len() - 1, whole.len()] {
        for cancelled in [true, false] {
            let case = format!("after {after} of {}, cancelled {cancelled}", whole.len());
            let scratch = scratch();
            let root = scratch.path();
            // Cancelled after its last row, the turn is whole and is reported so; a Core
            // that went away is a failed attempt, and a cut before the last row stores none.
            let stored = if cancelled && after == whole.len() {
                after
            } else {
                0
            };
            let engine = cut_off_reporting(root, &long(root, live), after, cancelled, stored);
            let redelivered = capture(&engine, long(root, journaled));
            assert!(handled(&redelivered), "{case}: {redelivered}");
            assert_eq!(texts(root), whole, "{case}");
            assert_eq!(pending_admissions(root), 0, "{case}");
        }
    }
}

/// Rows without an owner stay planned until the turn itself has acknowledged them: any
/// redelivery takes them back and captures anew, with the post-store steps an acknowledgement
/// by the cleanup would drop.
#[test]
fn a_complete_ownerless_turn_is_captured_anew() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = cut_off(root, &ownerless(root), 2, true);
    assert_eq!(
        capture(&engine, ownerless(root)),
        json!({"stored":2,"skipped":0})
    );
    assert_eq!(texts(root), [ASSISTANT, USER]);
}

/// The caller gives up, and the capture has seen it when this returns.
fn give_up(caller: &Cancel, attempt: &Cancel) {
    caller.cancel();
    // The engine passes the caller's cancellation on to the attempt on its own threads.
    let end = std::time::Instant::now() + Duration::from_secs(60);
    while !attempt.is_cancelled() {
        assert!(std::time::Instant::now() < end, "never passed on");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The caller of a turn without an owner gives up after its last row. Up to the
/// acknowledgement the redelivery replaces the rows. From then on the turn is stored: the
/// rows stay and the redelivery is a duplicate, also where the caller still heard `aborted`.
#[test]
fn an_ownerless_turn_is_stored_once_its_rows_are_acknowledged() {
    let aborted = json!({"stored":0,"skipped":1,"reason":"aborted"});
    let stored = json!({"stored":2,"skipped":0});
    for (point, heard, acknowledged) in [
        (PostPoint::Unacknowledged, &aborted, false),
        (PostPoint::Acknowledged, &aborted, true),
        (PostPoint::Answering, &stored, true),
    ] {
        let scratch = scratch();
        let root = scratch.path();
        let turn = ownerless(root);
        let (cancel, hit) = (turn.cancel.clone(), Arc::new(AtomicBool::new(false)));
        let seen = hit.clone();
        at_post_points(root.join("state"), move |at, attempt| {
            if at == point && !seen.swap(true, Ordering::SeqCst) {
                give_up(&cancel, attempt);
            }
        });
        let engine = reopen(root);
        let first = capture(&engine, turn);
        assert!(hit.load(Ordering::SeqCst), "{point:?}: {first}");
        assert_eq!(&first, heard, "{point:?}");
        assert_eq!(pending_admissions(root), 0, "{point:?}");
        let committed = snapshot(root);
        let again = capture(&engine, ownerless(root));
        assert_eq!(texts(root), [ASSISTANT, USER], "{point:?}");
        if acknowledged {
            assert_eq!(again["reason"], "duplicate-turn", "{point:?}");
            assert_eq!(snapshot(root), committed, "{point:?}");
        } else {
            assert_eq!(again, stored, "{point:?}");
        }
    }
}

/// The same at every host call after the last row. How fast the cancellation arrives is the
/// machine's business; whether the redelivery is a duplicate depends only on whether the
/// capture got to its acknowledgement.
#[test]
fn an_ownerless_turn_is_stored_once_wherever_its_caller_gives_up() {
    for at in 1.. {
        let scratch = scratch();
        let root = scratch.path();
        let turn = ownerless(root);
        let (cancel, calls) = (turn.cancel.clone(), Arc::new(AtomicUsize::new(0)));
        let seen = calls.clone();
        let core = living(host(root), root, move |root| {
            if row_count(root) == 2 && seen.fetch_add(1, Ordering::SeqCst) + 1 == at {
                cancel.cancel();
            }
            Fate::Alive
        });
        let acknowledged = Arc::new(AtomicBool::new(false));
        let reached = acknowledged.clone();
        at_post_points(root.join("state"), move |point, _| {
            if point == PostPoint::Acknowledged {
                reached.store(true, Ordering::SeqCst);
            }
        });
        let engine = ProcessEngine::new(core, Some(Seam::FlatEmbedder)).unwrap();
        let first = capture(&engine, turn);
        if calls.load(Ordering::SeqCst) < at {
            assert!(at > 1, "no host call after the last row");
            break;
        }
        let acknowledged = acknowledged.load(Ordering::SeqCst);
        assert_eq!(pending_admissions(root), 0, "call {at}");
        let committed = snapshot(root);
        let again = capture(&engine, ownerless(root));
        assert_eq!(texts(root), [ASSISTANT, USER], "call {at}");
        let told = first == json!({"stored":2,"skipped":0});
        assert!(told || first == json!({"stored":0,"skipped":1,"reason":"aborted"}));
        // Nobody hears `stored` for a turn that the redelivery replaces.
        assert!(acknowledged || !told, "call {at}: {first}");
        if acknowledged {
            assert_eq!(again["reason"], "duplicate-turn", "call {at}: {again}");
            assert_eq!(snapshot(root), committed, "call {at}");
        } else {
            assert_eq!(again, json!({"stored":2,"skipped":0}), "call {at}");
        }
    }
}

/// How somebody else changes the first row of a retained turn.
#[derive(Clone, Copy, Debug)]
enum Change {
    Forgotten,
    Archived,
    Edited,
    Superseded,
    Retrieved,
}
fn change(root: &Path, engine: &ProcessEngine, change: Change) -> String {
    let row = rows(root, "agent")
        .into_iter()
        .find(|row| row.text == USER)
        .unwrap();
    if matches!(change, Change::Forgotten) {
        let turn = serde_json::to_value(live(root)).unwrap();
        let request = json!({"id":row.id,"p":turn["principal"],"a":turn["agent"]});
        methods::dispatch(engine, "engine.memory.forget", &request, &Cancel::never())
            .map_err(|error| error.reason)
            .unwrap();
        return row.id;
    }
    let store = Store::open(&root.join("db/current/agent"), OpenMode::ReadWrite, None).unwrap();
    if matches!(change, Change::Archived) {
        // The garbage collection's own write: a status, no `updatedAt`.
        let filter = RowFilter {
            owner_user_id: Some(row.owner_user_id.clone()),
            ..RowFilter::default()
        };
        assert_eq!(store.archive_gc_row(&filter, &row).unwrap(), 1);
        return row.id;
    }
    let later = row.updated_at.as_f64().unwrap() + 1.0;
    let patch = match change {
        Change::Edited => crate::store::RowPatch {
            text: Some(format!("{} Human revision.", row.text)),
            updated_at: Some(later),
            ..Default::default()
        },
        Change::Superseded => crate::store::RowPatch {
            status: Some("superseded".into()),
            superseded_by: Some("11111111-1111-4111-8111-111111111111".into()),
            updated_at: Some(later),
            ..Default::default()
        },
        _ => crate::store::RowPatch {
            retrieval_count: Some(3.0),
            last_retrieved_at: Some(later),
            ..Default::default()
        },
    };
    store.patch(&row.id, &patch).unwrap();
    row.id
}

/// The rows of `now` that `before` does not hold; every row of `before` is there unchanged.
fn added(case: &str, before: &Value, now: &Value) -> Vec<String> {
    let (before, now) = (before.as_array().unwrap(), now.as_array().unwrap());
    for row in before {
        assert!(now.contains(row), "{case}: changed or gone: {}", row["id"]);
    }
    now.iter()
        .filter(|row| !before.contains(row))
        .map(|row| row["text"].as_str().unwrap().to_owned())
        .collect()
}

/// A row that somebody forgot, archived, edited, superseded or read since is not this turn's
/// any more: it stays exactly as it is and no redelivery writes its text anew. The rest of
/// the turn is captured, and the line leaves the journal.
#[test]
fn a_row_changed_since_is_never_taken_back_or_written_anew() {
    for changed in [
        Change::Forgotten,
        Change::Archived,
        Change::Edited,
        Change::Superseded,
        Change::Retrieved,
    ] {
        for after in [1, 2] {
            for (key, line) in LINES {
                let case = format!("{changed:?}, after {after}, {key}");
                let scratch = scratch();
                let root = scratch.path();
                // The record is retained, so the change can come before anything settles it.
                let engine = cut_off(root, &live(root), after, false);
                let id = change(root, &engine, changed);
                let stored = |root: &Path| {
                    let mut all = rows(root, "agent");
                    let at = all.iter().position(|row| row.id == id).unwrap();
                    let row = serde_json::to_value(all.remove(at)).unwrap();
                    (row, all.into_iter().map(|row| row.text).collect::<Vec<_>>())
                };
                let (before, _) = stored(root);
                let mut last = Value::Null;
                for _ in 0..2 {
                    last = capture(&engine, line(root));
                }
                assert!(handled(&last), "{case}: {last}");
                assert_eq!(stored(root), (before, vec![ASSISTANT.into()]), "{case}");
                assert_eq!(pending_admissions(root), 0, "{case}");
            }
        }
    }
}

/// The abort itself meets a row that was forgotten a moment before: nothing is removed,
/// nothing comes back.
#[test]
fn an_abort_leaves_a_row_forgotten_during_the_turn() {
    for (case, line) in LINES {
        let scratch = scratch();
        let root = scratch.path();
        let forgotten = root.to_path_buf();
        let forget: AtDeath = Box::new(move || {
            let store = Store::open(
                &forgotten.join("db/current/agent"),
                OpenMode::ReadWrite,
                None,
            )
            .unwrap();
            // What `forget` writes into the row.
            let patch = crate::store::RowPatch {
                status: Some("deleted".into()),
                epistemic_status: Some("invalidated".into()),
                ..Default::default()
            };
            let row = rows(&forgotten, "agent").remove(0);
            store.patch(&row.id, &patch).unwrap();
        });
        let (engine, _, _) = cut_off_with(root, &live(root), after_rows(1), true, Some(forget));
        let kept = snapshot(root);
        assert_eq!(kept[0]["status"], "deleted", "{case}");
        assert!(handled(&capture(&engine, line(root))), "{case}");
        assert_eq!(added(case, &kept, &snapshot(root)), [ASSISTANT], "{case}");
        assert_eq!(capture(&engine, line(root))["reason"], "duplicate-turn");
    }
}

/// How a row without an owner, planned by a turn whose record is gone, differs from what
/// the capture wrote. Only the replay WAL still names it; no digest is left.
fn retirements() -> Vec<(&'static str, bool, Option<crate::store::RowPatch>)> {
    use crate::store::RowPatch;
    let status = |status: &str| RowPatch {
        status: Some(status.into()),
        ..RowPatch::default()
    };
    vec![
        ("forgotten", true, None),
        // A restored backup brings the row back while its deletion record stays.
        (
            "forgotten and restored",
            true,
            Some(RowPatch {
                status: Some("active".into()),
                epistemic_status: Some("observed".into()),
                ..RowPatch::default()
            }),
        ),
        ("archived", false, Some(status("archived"))),
        ("deleted", false, Some(status("deleted"))),
        ("superseded", false, Some(status("superseded"))),
        (
            "invalidated",
            false,
            Some(RowPatch {
                epistemic_status: Some("invalidated".into()),
                ..RowPatch::default()
            }),
        ),
        (
            "edited text",
            false,
            Some(RowPatch {
                text: Some("Somebody wrote this instead.".into()),
                ..RowPatch::default()
            }),
        ),
        (
            "edited importance",
            false,
            Some(RowPatch {
                importance: Some(0.95),
                ..RowPatch::default()
            }),
        ),
        (
            "moved to another scope",
            false,
            Some(RowPatch {
                scope: Some("workspace".into()),
                ..RowPatch::default()
            }),
        ),
        (
            "moved to another run",
            false,
            Some(RowPatch {
                source_turn_id: Some("another-run".into()),
                ..RowPatch::default()
            }),
        ),
        (
            "stored by another agent",
            false,
            Some(RowPatch {
                stored_by: Some("other".into()),
                ..RowPatch::default()
            }),
        ),
        (
            "bound to a workspace",
            false,
            Some(RowPatch {
                workspace_key: Some("workspace:v1:fixture".into()),
                ..RowPatch::default()
            }),
        ),
        (
            "touched",
            false,
            Some(RowPatch {
                updated_at: Some(1_768_305_600_001.0),
                ..RowPatch::default()
            }),
        ),
        (
            "refined",
            false,
            Some(RowPatch {
                importance_status: Some("done".into()),
                ..RowPatch::default()
            }),
        ),
    ]
}
/// Reopen the settled turn in the replay journal, as an earlier interruption left it.
fn unsettle(root: &Path, ids: &[String]) {
    let path = root.join("db/_capture-turns/agent.json");
    let mut journal: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let entries = journal["entries"].as_array_mut().unwrap();
    assert_eq!(entries.len(), 1);
    entries[0]["pending"] = json!(ids);
    fs::write(&path, serde_json::to_vec(&journal).unwrap()).unwrap();
}

/// Without an owner and without a record only the replay WAL names the rows of an unsettled
/// turn. Untouched ones are replaced; a changed one stays as it is, its text is left out, and
/// the turn is finished at once instead of being refused until its entry expires.
#[test]
fn a_replay_leaves_every_ownerless_row_changed_since() {
    for (name, forget, patch) in retirements() {
        for changed in [USER, ASSISTANT] {
            for present in [true, false] {
                let case = format!("{name}, {changed}, other row there: {present}");
                let scratch = scratch();
                let root = scratch.path();
                // No row is ever a duplicate: only the planned rows can keep a text out.
                let engine =
                    ProcessEngine::new(host_with_threshold(root, 1.01), Some(Seam::FlatEmbedder))
                        .unwrap();
                assert_eq!(capture(&engine, ownerless(root))["stored"], 2, "{case}");
                let all = rows(root, "agent");
                let ids = all.iter().map(|row| row.id.clone()).collect::<Vec<_>>();
                let row = all.iter().find(|row| row.text == changed).unwrap();
                let other = all.iter().find(|row| row.text != changed).unwrap();
                assert!(row.owner_user_id.is_empty() && row.agent_id.is_empty());
                if forget {
                    let turn = serde_json::to_value(ownerless(root)).unwrap();
                    let request = json!({"id":row.id,"p":turn["principal"],"a":turn["agent"]});
                    methods::dispatch(&engine, "engine.memory.forget", &request, &Cancel::never())
                        .map_err(|error| error.reason)
                        .unwrap();
                }
                let store =
                    Store::open(&root.join("db/current/agent"), OpenMode::ReadWrite, None).unwrap();
                if let Some(patch) = &patch {
                    store.patch(&row.id, patch).unwrap();
                }
                if !present {
                    store.delete(&[other.id.as_str()]).unwrap();
                }
                let before = serde_json::to_value(store.get(&row.id).unwrap().unwrap()).unwrap();
                drop(store);
                unsettle(root, &ids);

                let replay = capture(&engine, ownerless(root));
                assert_eq!(replay, json!({"stored":1,"skipped":1}), "{case}");
                let now = rows(root, "agent");
                assert_eq!(now.len(), 2, "{case}: {:?}", texts(root));
                let kept = now.iter().find(|now| now.id == row.id).unwrap();
                assert_eq!(serde_json::to_value(kept).unwrap(), before, "{case}");
                let new = now.iter().find(|now| now.id != row.id).unwrap();
                assert_eq!(new.text, other.text, "{case}");
                assert_eq!(new.status, "active", "{case}");
                assert_eq!(
                    capture(&engine, ownerless(root))["reason"],
                    "duplicate-turn"
                );
                assert_eq!(pending_admissions(root), 0, "{case}");
            }
        }
    }
}

/// A table the plugin has extended holds a column that no `MemoryRow` shows. Only the delete
/// itself sees that somebody edited it; the row then stays like every other changed one.
#[test]
fn a_replay_leaves_a_row_edited_in_a_plugin_column() {
    let scratch = scratch();
    let root = scratch.path();
    let host = || host_with_threshold(root, 1.01);
    let engine = ProcessEngine::new(host(), Some(Seam::FlatEmbedder)).unwrap();
    assert_eq!(capture(&engine, ownerless(root))["stored"], 2);
    engine.close(None).unwrap();
    drop(engine);
    let all = rows(root, "agent");
    let edited = all.iter().find(|row| row.text == USER).unwrap();
    let path = root.join("db/current/agent");
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let table = lancedb::connect(path.to_str().unwrap())
            .execute()
            .await
            .unwrap()
            .open_table("memories")
            .execute()
            .await
            .unwrap();
        // The engine's own table has a `sessionKey` already; this makes it a plugin's.
        let added = vec![("embeddingTextMode".into(), "'raw'".into())];
        table
            .add_columns(
                lancedb::table::NewColumnTransform::SqlExpressions(added),
                None,
            )
            .await
            .unwrap();
        let written = table
            .update()
            .only_if(format!("id = '{}'", edited.id))
            .column("sessionKey", "'somebody'")
            .execute()
            .await
            .unwrap();
        assert_eq!(written.rows_updated, 1);
    });
    unsettle(
        root,
        &all.iter().map(|row| row.id.clone()).collect::<Vec<_>>(),
    );
    let engine = ProcessEngine::new(host(), Some(Seam::FlatEmbedder)).unwrap();
    assert_eq!(
        capture(&engine, ownerless(root)),
        json!({"stored":1,"skipped":1})
    );
    let now = rows(root, "agent");
    assert_eq!(texts(root), [ASSISTANT, USER]);
    assert!(now.iter().any(|row| row.id == edited.id));
    assert_eq!(
        capture(&engine, ownerless(root))["reason"],
        "duplicate-turn"
    );
}

/// What was deleted is only known from the registry. While it cannot be read, nothing is
/// replaced and nothing written; the turn stays planned.
#[test]
fn a_replay_waits_for_a_readable_deletion_registry() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = cut_off(root, &ownerless(root), 1, true);
    let before = snapshot(root);
    let registry = crate::store::tombstone::TombstoneRegistry::new(&root.join("db"), "agent")
        .unwrap()
        .path()
        .to_path_buf();
    fs::create_dir_all(registry.parent().unwrap()).unwrap();
    fs::write(&registry, "not a record\n{}\n").unwrap();
    assert!(!handled(&capture(&engine, ownerless(root))));
    assert_eq!(snapshot(root), before);
    fs::remove_file(&registry).unwrap();
    assert_drained_once("readable again", root, &engine, &ownerless(root));
}

/// Of a message stored in parts, one changed part keeps the others: none is removed, and a
/// part that was never written is captured now. Only where the changed row no longer tells
/// which part it was, a missing part is left out rather than the changed one brought back.
#[test]
fn a_replay_leaves_the_rows_of_a_message_with_a_changed_part() {
    const REWRITTEN: &str = "Somebody wrote this instead.";
    for rewritten in [false, true] {
        for missing in [false, true] {
            let case = format!("rewritten {rewritten}, last part missing {missing}");
            let scratch = scratch();
            let root = scratch.path();
            let engine =
                ProcessEngine::new(host_with_threshold(root, 1.01), Some(Seam::FlatEmbedder))
                    .unwrap();
            assert!(handled(&capture(&engine, long(root, ownerless))), "{case}");
            let all = rows(root, "agent");
            let mut parts = all.iter().filter(|row| !row.chunk_group_id.is_empty());
            let (changed, gone) = (parts.next().unwrap(), parts.next().unwrap());
            let store =
                Store::open(&root.join("db/current/agent"), OpenMode::ReadWrite, None).unwrap();
            let patch = crate::store::RowPatch {
                status: Some("archived".into()),
                text: rewritten.then(|| REWRITTEN.into()),
                ..Default::default()
            };
            store.patch(&changed.id, &patch).unwrap();
            if missing {
                store.delete(&[gone.id.as_str()]).unwrap();
            }
            drop(store);
            let before = snapshot(root);
            unsettle(
                root,
                &all.iter().map(|row| row.id.clone()).collect::<Vec<_>>(),
            );
            let replay = capture(&engine, long(root, ownerless));
            assert!(handled(&replay), "{case}: {replay}");
            let new = added(&case, &before, &snapshot(root));
            if missing && !rewritten {
                assert_eq!(new, [gone.text.as_str()], "{case}");
            } else {
                assert!(new.is_empty(), "{case}: {new:?}");
            }
        }
    }
}

/// The same when the abort itself finds the changed part: it takes none of that message's
/// rows back, and the redelivery adds the parts that were never written.
#[test]
fn an_abort_leaves_the_rows_of_a_message_with_a_changed_part() {
    let whole = texts(scratch_whole().path());
    for (case, line) in LINES {
        let scratch = scratch();
        let root = scratch.path();
        let archived = root.to_path_buf();
        let archive: AtDeath = Box::new(move || {
            let store = Store::open(
                &archived.join("db/current/agent"),
                OpenMode::ReadWrite,
                None,
            )
            .unwrap();
            let patch = crate::store::RowPatch {
                status: Some("archived".into()),
                ..Default::default()
            };
            store
                .patch(&rows(&archived, "agent").remove(0).id, &patch)
                .unwrap();
        });
        let turn = long(root, live);
        let (engine, _, first) = cut_off_with(root, &turn, after_rows(3), true, Some(archive));
        assert_eq!(first["stored"], 0, "{case}: {first}");
        let kept = snapshot(root);
        assert_eq!(kept.as_array().unwrap().len(), 3, "{case}");
        assert!(handled(&capture(&engine, long(root, line))), "{case}");
        let new = added(case, &kept, &snapshot(root));
        assert_eq!(new.len(), whole.len() - 3, "{case}: {new:?}");
        assert_eq!(texts(root), whole, "{case}");
    }
}

/// A finished turn of the same run, whatever became of its rows, is nobody's obstacle.
#[test]
fn a_changed_row_of_another_turn_with_the_same_run_does_not_block() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = reopen(root);
    let mut value = serde_json::to_value(ownerless(root)).unwrap();
    value["messages"] = json!([{"role":"user","content":"An earlier turn of the very same run."}]);
    assert_eq!(
        capture(&engine, serde_json::from_value(value).unwrap())["stored"],
        1
    );
    let finished = rows(root, "agent").remove(0);
    let store = Store::open(&root.join("db/current/agent"), OpenMode::ReadWrite, None).unwrap();
    let patch = crate::store::RowPatch {
        status: Some("archived".into()),
        ..Default::default()
    };
    store.patch(&finished.id, &patch).unwrap();
    drop(store);
    engine.close(None).unwrap();
    drop(engine);
    let engine = {
        let (engine, _, _) = cut_off_with(root, &ownerless(root), after_rows(2), true, None);
        engine
    };
    assert_eq!(rows(root, "agent").len(), 2);
    assert!(handled(&capture(&engine, ownerless(root))));
    assert_eq!(rows(root, "agent").len(), 3);
    assert_eq!(
        capture(&engine, ownerless(root))["reason"],
        "duplicate-turn"
    );
}

/// What an earlier version left behind: rows that name their owner, planned by a turn whose
/// record is gone. They stay their owner's; whoever repeats the turn only adds what is missing.
#[test]
fn rows_an_earlier_version_left_planned_no_longer_hold_the_line() {
    for missing in [false, true] {
        for (key, line) in LINES {
            let case = format!("{key}, second row missing: {missing}");
            let scratch = scratch();
            let root = scratch.path();
            let engine =
                ProcessEngine::new(host_with_threshold(root, 1.01), Some(Seam::FlatEmbedder))
                    .unwrap();
            assert_eq!(capture(&engine, live(root))["stored"], 2);
            let all = rows(root, "agent");
            if missing {
                let gone = all.iter().find(|row| row.text == ASSISTANT).unwrap();
                Store::open(&root.join("db/current/agent"), OpenMode::ReadWrite, None)
                    .unwrap()
                    .delete(&[gone.id.as_str()])
                    .unwrap();
            }
            let before = snapshot(root);
            unsettle(
                root,
                &all.iter().map(|row| row.id.clone()).collect::<Vec<_>>(),
            );
            assert!(handled(&capture(&engine, line(root))), "{case}");
            let rest: &[&str] = if missing { &[ASSISTANT] } else { &[] };
            assert_eq!(added(&case, &before, &snapshot(root)), rest, "{case}");
            assert_eq!(capture(&engine, line(root))["reason"], "duplicate-turn");
        }
    }
}

/// The Core is gone without a cancellation: the owner's record waits for recovery. A
/// redelivery under any key first has that very turn recovered, for its owner.
#[test]
fn a_retained_turn_is_recovered_for_its_owner_before_any_redelivery() {
    for after in [1, 2] {
        for (key, line) in LINES {
            let case = format!("after {after}, {key}");
            let scratch = scratch();
            let root = scratch.path();
            let engine = cut_off(root, &live(root), after, false);
            assert_eq!(pending_admissions(root), 1, "{case}");
            assert_drained_once(&case, root, &engine, &line(root));
            // Nothing waits any more, so nothing is reported as waiting.
            assert!(engine.capture.degradation().is_none(), "{case}");
            let owner = crate::context::harness_user_principal("local-owner");
            assert!(
                rows(root, "agent")
                    .iter()
                    .all(|row| row.owner_user_id == owner),
                "{case}"
            );
        }
    }
}

/// An update between two replays of one line: the earlier Core replayed it as the CLI caller's and
/// was cut off, the next one replays it as the local owner's and changes nothing else about it. It
/// drains, once. What the first attempt had finished, or left for recovery, stays without a person;
/// otherwise the note is the owner's, and never partly the one and partly the other.
#[test]
fn a_replay_cut_off_before_an_update_drains_once_and_whole() {
    let owner = crate::context::harness_user_principal("local-owner");
    for after in [1, 2] {
        for cancelled in [true, false] {
            let case = format!("after {after}, cancelled {cancelled}");
            let scratch = scratch();
            let root = scratch.path();
            let plan = after_rows(after);
            let engine = cut_off_with(root, &journaled(root), plan, cancelled, None).0;
            let mut value = serde_json::to_value(journaled(root)).unwrap();
            value["principal"]["user"] = json!(owner);
            let line: TurnRecord = serde_json::from_value(value).unwrap();
            assert_drained_once(&case, root, &engine, &line);
            assert!(engine.capture.degradation().is_none(), "{case}");
            let anew = after == 1 && cancelled;
            let whose = if anew { owner.as_str() } else { "" };
            for row in rows(root, "agent") {
                assert_eq!(row.owner_user_id, whose, "{case}: {}", row.text);
            }
        }
    }
}

/// Sets the mode of a directory and of the directories in it.
#[cfg(unix)]
fn modes(top: PathBuf) -> impl Fn(u32) + Clone + Send + Sync {
    use std::os::unix::fs::PermissionsExt;
    move |mode: u32| {
        let below = fs::read_dir(&top).into_iter().flatten().flatten();
        let mut all = vec![top.clone()];
        all.extend(below.map(|entry| entry.path()).filter(|path| path.is_dir()));
        for path in all {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        }
    }
}
#[cfg(unix)]
const TABLE: &str = "db/current/agent/memories.lance";

/// An acknowledgement or a take-back that fails keeps the record and marks its scope,
/// so the next delivery finishes the turn.
#[cfg(unix)]
#[test]
fn a_failed_release_keeps_the_record_for_the_next_delivery() {
    for (after, locked) in [(2, "db/_capture-turns"), (1, TABLE)] {
        for (key, line) in LINES {
            let case = format!("{locked}, {key}");
            let scratch = scratch();
            let root = scratch.path();
            let modes = modes(root.join(locked));
            let lock: AtDeath = {
                let modes = modes.clone();
                Box::new(move || modes(0o500))
            };
            let (engine, _, _) =
                cut_off_with(root, &live(root), after_rows(after), true, Some(lock));
            modes(0o700);
            assert_eq!(pending_admissions(root), 1, "{case}");
            assert_drained_once(&case, root, &engine, &line(root));
        }
    }
}

/// A record that recovery closes for good leaves no planned rows behind either.
#[test]
fn a_record_closed_by_a_configuration_change_leaves_no_hanging_line() {
    for after in [1, 2] {
        for (key, line) in LINES {
            let case = format!("after {after}, {key}");
            let scratch = scratch();
            let root = scratch.path();
            let engine = cut_off(root, &live(root), after, false);
            engine.close(None).unwrap();
            drop(engine);
            let committed = snapshot(root);
            let engine =
                ProcessEngine::new(changed_config(root), Some(Seam::FlatEmbedder)).unwrap();
            assert_drained_once(&case, root, &engine, &line(root));
            if after == 2 {
                assert_eq!(snapshot(root), committed, "{case}");
            }
        }
    }
}

/// The owner switched capture off while a turn waited half stored: its retained input is
/// discarded, and no table is touched any more, neither to finish nor to take back.
#[test]
fn a_record_closed_by_a_revoked_policy_leaves_its_rows_alone() {
    // A second attempt plans its rows beside those of the first, which are gone by then.
    for attempts in [1, 2] {
        let scratch = scratch();
        let root = scratch.path();
        let engine = cut_off(root, &live(root), 1, false);
        engine.close(None).unwrap();
        drop(engine);
        let written = snapshot(root);
        assert_eq!(written.as_array().unwrap().len(), 1);
        if attempts == 2 {
            let path = root.join("db/_capture-turns/agent.json");
            let mut journal: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            journal["entries"][0]["pending"]
                .as_array_mut()
                .unwrap()
                .insert(0, json!("11111111-1111-4111-8111-111111111111"));
            fs::write(&path, serde_json::to_vec(&journal).unwrap()).unwrap();
        }
        revoke_for(root, &live(root));
        let engine = reopen(root);
        engine.open(&"agent".parse().unwrap()).unwrap();
        recovery_settled(&engine);
        assert_eq!(pending_admissions(root), 0, "{attempts}");
        assert_eq!(snapshot(root), written, "{attempts}");
    }
}

/// Switched off in the middle of a turn: the rows already written stay as they are.
#[test]
fn a_policy_revoked_between_two_rows_leaves_the_first() {
    let scratch = scratch();
    let root = scratch.path();
    let revoked = AtomicBool::new(false);
    let core = living(host(root), root, move |root| {
        if row_count(root) != 0 && !revoked.swap(true, Ordering::SeqCst) {
            revoke_for(root, &live(root));
        }
        Fate::Alive
    });
    let engine = ProcessEngine::new(core, Some(Seam::FlatEmbedder)).unwrap();
    let first = capture(&engine, live(root));
    assert_eq!(first["reason"], "not_captured", "{first}");
    assert_eq!(first["stored"], 0, "{first}");
    assert_eq!(rows(root, "agent").len(), 1);
    assert_eq!(pending_admissions(root), 0);
}

/// Switched off while a recovery replaces the rows of the first attempt: it stops at once,
/// and the row it has not reached yet stays.
#[test]
fn a_policy_revoked_while_rows_are_replaced_stops_the_replacement() {
    let scratch = scratch();
    let root = scratch.path();
    let (engine, core, _) = cut_off_with(root, &live(root), after_rows(2), false, None);
    let written = snapshot(root);
    let revoked = AtomicBool::new(false);
    core.answer(move |root| {
        if row_count(root) == 1 && !revoked.swap(true, Ordering::SeqCst) {
            revoke_for(root, &live(root));
        }
        Fate::Alive
    });
    assert!(!handled(&capture(&engine, live(root))));
    let left = snapshot(root);
    assert_eq!(left.as_array().unwrap().len(), 1);
    assert!(written.as_array().unwrap().contains(&left[0]));
    assert_eq!(pending_admissions(root), 0);
}

/// A row that an attempt left alone because its deletion is on record is not taken back
/// either when that attempt fails for good, although it looks as the turn wrote it.
#[test]
fn a_row_an_attempt_left_alone_is_not_taken_back_when_the_attempt_fails() {
    let scratch = scratch();
    let root = scratch.path();
    let (engine, core, _) = cut_off_with(root, &live(root), after_rows(1), false, None);
    let written = rows(root, "agent").remove(0);
    change(root, &engine, Change::Forgotten);
    let restored = crate::store::RowPatch {
        status: Some(written.status.clone()),
        epistemic_status: Some(written.epistemic_status.clone()),
        ..Default::default()
    };
    Store::open(&root.join("db/current/agent"), OpenMode::ReadWrite, None)
        .unwrap()
        .patch(&written.id, &restored)
        .unwrap();
    let before = snapshot(root);
    assert_eq!(before, serde_json::to_value([&written]).unwrap());
    let failed = Arc::new(AtomicBool::new(false));
    let fired = failed.clone();
    core.answer(move |root| {
        // The attempt has looked at the old row and has not written one of its own yet.
        let looked = admission_files(root)
            .iter()
            .any(|file| fs::read_to_string(file).is_ok_and(|r| r.contains("\"rows\":{}")));
        if looked && !fired.swap(true, Ordering::SeqCst) {
            return Fate::Fails(HostError::InvalidResponse);
        }
        Fate::Alive
    });
    let result = capture(&engine, live(root));
    assert!(failed.load(Ordering::SeqCst));
    assert!(handled(&result), "{result}");
    assert_eq!(
        added("restored", &before, &snapshot(root)),
        [ASSISTANT],
        "{result}"
    );
    assert_eq!(pending_admissions(root), 0);
}

/// A recovery that has replaced the rows of a whole turn and then fails for good, before it
/// wrote one of its own, leaves nothing that could pass for the turn: it is captured anew.
#[test]
fn a_whole_turn_whose_replacement_fails_for_good_is_captured_anew() {
    for (key, line) in LINES {
        let scratch = scratch();
        let root = scratch.path();
        let (engine, core, _) = cut_off_with(root, &live(root), after_rows(2), false, None);
        let failed = Arc::new(AtomicBool::new(false));
        let fired = failed.clone();
        core.answer(move |root| {
            if row_count(root) == 0
                && admission_files(root)
                    .iter()
                    .any(|file| fs::read_to_string(file).is_ok_and(|r| r.contains("\"rows\":{}")))
                && !fired.swap(true, Ordering::SeqCst)
            {
                return Fate::Fails(HostError::InvalidResponse);
            }
            Fate::Alive
        });
        let result = capture(&engine, line(root));
        assert!(failed.load(Ordering::SeqCst), "{key}");
        assert!(handled(&result), "{key}: {result}");
        assert_eq!(texts(root), [ASSISTANT, USER], "{key}");
        assert_eq!(pending_admissions(root), 0, "{key}");
    }
}

/// A foreign delivery whose own time runs out during the recovery gives the attempt back
/// all the same: the owner never pays for it.
#[test]
fn a_foreign_delivery_that_runs_out_of_time_gives_the_attempt_back() {
    let scratch = scratch();
    let root = scratch.path();
    let inner = host(root);
    let mut config = serde_json::to_value(inner.config()).unwrap();
    config["runtime"]["captureTimeoutMs"] = json!(6_000);
    inner.set_config(serde_json::from_value(config).unwrap());
    let (engine, core, _) = cut_off_on(inner, root, &live(root), after_rows(1), false, None);
    // Not the temporary file of a write that is just going on.
    let record = || {
        let whole = |file: &PathBuf| file.extension().is_some_and(|end| end == "json");
        fs::read(admission_files(root).into_iter().find(whole).unwrap()).unwrap()
    };
    let before = record();
    let counted = Arc::new(AtomicBool::new(false));
    let (seen, release) = (counted.clone(), root.join("release"));
    let gate = release.clone();
    core.answer(move |root| {
        if std::thread::current().name() == Some("capture-recovery") && !gate.exists() {
            let now = fs::read_to_string(admission_files(root).remove(0)).unwrap();
            seen.fetch_or(now.contains("recoveryAttempts"), Ordering::SeqCst);
            while !gate.exists() {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        Fate::Alive
    });
    assert!(!handled(&capture(&engine, journaled(root))));
    assert!(counted.load(Ordering::SeqCst), "counted before it ran");
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while record() != before {
        assert!(std::time::Instant::now() < end, "the attempt was kept");
        std::thread::sleep(Duration::from_millis(20));
    }
    fs::write(&release, "").unwrap();
    assert_drained_once("released", root, &engine, &journaled(root));
}

/// Somebody else's delivery recovers only the one turn it repeats, and a failure it
/// runs into does not spend the owner's attempts.
#[test]
fn a_foreign_delivery_neither_spends_attempts_nor_touches_other_records() {
    for (key, line) in [LINES[0], LINES[2]] {
        let scratch = scratch();
        let root = scratch.path();
        let (engine, core, _) = cut_off_with(root, &live(root), after_rows(1), false, None);
        // A second retained turn of the same owner.
        engine
            .capture
            .pipeline_for_test()
            .retain_for_test(&user_turn(root, "local-owner", "run-other"));
        assert_eq!(pending_admissions(root), 2, "{key}");
        core.answer(|_| {
            if std::thread::current().name() == Some("capture-recovery") {
                Fate::Fails(HostError::Unavailable)
            } else {
                Fate::Alive
            }
        });
        let records = |root: &Path| {
            let mut all = admission_files(root)
                .iter()
                .map(|path| fs::read(path).unwrap())
                .collect::<Vec<_>>();
            all.sort();
            all
        };
        let before = records(root);
        for _ in 0..7 {
            assert!(!handled(&capture(&engine, line(root))), "{key}");
        }
        assert_eq!(records(root), before, "{key}");
        *core.next.lock().unwrap() = None;
        assert_eq!(capture(&engine, line(root))["reason"], "duplicate-turn");
        // Only the repeated turn was recovered; the other one still waits for its owner.
        assert_eq!(pending_admissions(root), 1, "{key}");
        assert!(engine.capture.degradation().is_some(), "{key}");
        assert_eq!(
            capture(&engine, user_turn(root, "local-owner", "run-next"))["stored"],
            2
        );
        assert_eq!(pending_admissions(root), 0, "{key}");
    }
}

/// Killed at any point of the take-back, the next start finishes the turn once.
#[test]
fn a_take_back_killed_half_way_is_finished_by_the_next_start() {
    // The child cuts the long turn off after four rows and dies after the first deletion.
    for (key, line) in LINES {
        let scratch = scratch();
        let root = scratch.path();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "rpc::engine::capture_tests::abort::take_back_child",
                "--nocapture",
            ])
            .env("PLUR1BUS_RX_TAKE_BACK_ROOT", root)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(!status.success(), "{key}");
        assert_eq!(rows(root, "agent").len(), 3, "{key}");
        assert_eq!(pending_admissions(root), 1, "{key}");
        let whole = {
            let other = scratch_whole();
            texts(other.path())
        };
        let engine = reopen(root);
        assert!(handled(&capture(&engine, long(root, line))), "{key}");
        assert_eq!(texts(root), whole, "{key}");
        assert_eq!(pending_admissions(root), 0, "{key}");
    }
}
fn scratch_whole() -> tempfile::TempDir {
    let scratch = scratch();
    let engine = reopen(scratch.path());
    assert!(handled(&capture(&engine, long(scratch.path(), live))));
    scratch
}
#[test]
fn take_back_child() {
    let Some(root) = std::env::var_os("PLUR1BUS_RX_TAKE_BACK_ROOT") else {
        return;
    };
    let root = PathBuf::from(root);
    crate::context::RouteVocabulary::shared()
        .register("cli")
        .unwrap();
    crate::capture::pipeline::abort_after_take_backs(1);
    let _ = cut_off(&root, &long(&root, live), 4, true);
}

/// The abort meets a turn one of whose messages failed: it is not complete although its
/// result is known, so nothing is acknowledged and the redelivery captures both.
#[test]
fn a_turn_with_a_failed_message_is_not_acknowledged_by_its_abort() {
    for (case, line) in LINES {
        let scratch = scratch();
        let root = scratch.path();
        let plan = second_row_fails(|_| true);
        let (engine, _, _) = cut_off_with(root, &live(root), plan, true, None);
        assert_drained_once(case, root, &engine, &line(root));
    }
}

fn changed_config(root: &Path) -> Arc<FakeHost> {
    let host = host(root);
    let mut config = serde_json::to_value(host.config()).unwrap();
    config["summaryMaxWords"] = json!(77);
    host.set_config(serde_json::from_value(config).unwrap());
    host
}

/// A turn that was answered as partly stored keeps those rows (the pin's `onRowsKept`),
/// also when its record, still open for the post-store steps, is closed for good.
#[test]
fn rows_answered_as_stored_stay_when_their_record_is_closed() {
    let scratch = scratch();
    let root = scratch.path();
    // The Core goes during the Neo step: past the two host calls of the check that ends the
    // save announcing it.
    let calls = AtomicUsize::new(0);
    let plan = second_row_fails(move |root| {
        admission_files(root)
            .iter()
            .any(|file| fs::read_to_string(file).is_ok_and(|r| r.contains("\"neoStarted\":true")))
            && calls.fetch_add(1, Ordering::SeqCst) >= 2
    });
    let (engine, _, first) = cut_off_on(neo_host(root), root, &live(root), plan, false, None);
    assert_eq!(first["reason"], "capture-incomplete", "{first}");
    assert_eq!(first["stored"], 1, "{first}");
    assert_eq!(pending_admissions(root), 1);
    engine.close(None).unwrap();
    drop(engine);
    let answered = snapshot(root);
    let engine = ProcessEngine::new(changed_config(root), Some(Seam::FlatEmbedder)).unwrap();
    engine.open(&"agent".parse().unwrap()).unwrap();
    recovery_settled(&engine);
    assert_eq!(pending_admissions(root), 0);
    assert_eq!(snapshot(root), answered);
}

/// A recovery that wrote rows of its own and then can neither go on nor take them back
/// keeps the record as that attempt left it; the next delivery finishes the turn.
#[cfg(unix)]
#[test]
fn a_recovery_that_fails_twice_keeps_its_own_rows_accounted_for() {
    let scratch = scratch();
    let root = scratch.path();
    let (engine, core, _) = cut_off_with(root, &live(root), after_rows(1), false, None);
    let modes = modes(root.join(TABLE));
    let old = rows(root, "agent").remove(0).id;
    let lock = modes.clone();
    // Once the attempt has replaced the old row by its own, the host refuses for good and
    // the table cannot be written.
    core.answer(move |root| {
        let now = rows(root, "agent");
        if now.is_empty() || now[0].id == old {
            return Fate::Alive;
        }
        lock(0o500);
        Fate::Fails(HostError::InvalidResponse)
    });
    assert!(!handled(&capture(&engine, journaled(root))));
    modes(0o700);
    *core.next.lock().unwrap() = None;
    assert_eq!(pending_admissions(root), 1);
    assert_drained_once("twice", root, &engine, &journaled(root));
}

/// Past seven days a retained turn is discarded, never resumed, whoever comes first.
#[test]
fn an_expired_turn_is_discarded_and_not_resumed_by_a_redelivery() {
    let scratch = scratch();
    let root = scratch.path();
    let (engine, core, _) = cut_off_with(root, &live(root), after_rows(1), false, None);
    let kept = rows(root, "agent").remove(0).id;
    core.inner
        .set_now_ms(1_768_305_600_000 + 7 * 86_400_000 + 1);
    assert!(handled(&capture(&engine, journaled(root))));
    assert_eq!(pending_admissions(root), 0);
    // The old row stays as it was; the redelivered turn is the CLI caller's own.
    let all = rows(root, "agent");
    assert!(all.iter().any(|row| row.id == kept), "{:?}", texts(root));
    assert_eq!(all.len(), 3, "{:?}", texts(root));
}

/// The seven days hold for the retained text whatever else is broken: here the replay
/// journal cannot be read, so the turn's rows cannot be released.
#[test]
fn an_expired_turn_is_discarded_even_if_its_rows_cannot_be_released() {
    for redelivered in [false, true] {
        let scratch = scratch();
        let root = scratch.path();
        let (engine, core, _) = cut_off_with(root, &live(root), after_rows(1), false, None);
        let written = snapshot(root);
        fs::write(root.join("db/_capture-turns/agent.json"), "damaged").unwrap();
        let expired = 1_768_305_600_000 + 7 * 86_400_000 + 1;
        core.inner.set_now_ms(expired);
        if redelivered {
            assert!(!handled(&capture(&engine, journaled(root))));
        } else {
            engine.close(None).unwrap();
            drop(engine);
            let later = host(root);
            later.set_now_ms(expired);
            let engine = ProcessEngine::new(later, Some(Seam::FlatEmbedder)).unwrap();
            engine.open(&"agent".parse().unwrap()).unwrap();
            recovery_settled(&engine);
        }
        assert_eq!(pending_admissions(root), 0, "redelivered {redelivered}");
        assert_eq!(snapshot(root), written, "redelivered {redelivered}");
    }
}

/// One of two messages could not be embedded, so no row was ever planned for it. The turn is
/// then not whole, although every planned row is there when its record is closed, also after
/// a second attempt that dies before its result. An attempt that stores every message notes
/// that with its last row, and its rows stay.
#[test]
fn a_message_that_was_never_planned_keeps_the_turn_open() {
    use crate::embedding::seam::{REFUSES_MARKED, UNEMBEDDABLE};
    let refused = format!("The provider refuses this message once {UNEMBEDDABLE}.");
    let whole = |root: &Path| {
        let record = fs::read_to_string(admission_files(root).remove(0)).unwrap();
        record.contains("\"whole\":true")
    };
    // Whether a second attempt runs, and whether the provider still refuses then.
    for second in [None, Some(true), Some(false)] {
        for (key, line) in LINES {
            let case = format!("{key}, second attempt refused: {second:?}");
            let scratch = scratch();
            let root = scratch.path();
            let turn = |line: Line| {
                let mut value = serde_json::to_value(line(root)).unwrap();
                value["messages"][1]["content"] = json!(refused);
                serde_json::from_value::<TurnRecord>(value).unwrap()
            };
            REFUSES_MARKED.store(true, Ordering::SeqCst);
            // The Core goes with the one planned row written, before any result is recorded.
            let (engine, core, _) = cut_off_with(root, &turn(live), after_rows(1), false, None);
            assert_eq!(texts(root), [USER], "{case}");
            assert!(!whole(root), "{case}");
            if let Some(still) = second {
                REFUSES_MARKED.store(still, Ordering::SeqCst);
                let old = rows(root, "agent").remove(0).id;
                let planned = if still { 1 } else { 2 };
                core.answer(move |root| {
                    let now = rows(root, "agent");
                    if now.len() == planned && now.iter().all(|row| row.id != old) {
                        Fate::Fails(HostError::Unavailable)
                    } else {
                        Fate::Alive
                    }
                });
                assert!(!handled(&capture(&engine, turn(line))), "{case}");
                assert_eq!(rows(root, "agent").len(), planned, "{case}");
                assert_eq!(whole(root), !still, "{case}");
            }
            engine.close(None).unwrap();
            drop(engine);
            REFUSES_MARKED.store(false, Ordering::SeqCst);
            assert_eq!(pending_admissions(root), 1, "{case}");
            let before = snapshot(root);
            let engine =
                ProcessEngine::new(changed_config(root), Some(Seam::FlatEmbedder)).unwrap();
            let result = capture(&engine, turn(line));
            assert!(handled(&result), "{case}: {result}");
            assert_eq!(texts(root), [USER, refused.as_str()], "{case}");
            if second == Some(false) {
                // Stored whole by the second attempt: it keeps its rows and their owner.
                assert_eq!(snapshot(root), before, "{case}");
            }
            assert_eq!(capture(&engine, turn(line))["reason"], "duplicate-turn");
            assert_eq!(pending_admissions(root), 0, "{case}");
        }
    }
}

/// The owner's turn meets an attempt that only recovers the one record somebody else's
/// delivery repeats: it waits for it and then has the rest of its own work recovered.
#[test]
fn an_owner_who_joins_a_foreign_recovery_still_recovers_the_rest() {
    let scratch = scratch();
    let root = scratch.path();
    let (engine, core, _) = cut_off_with(root, &live(root), after_rows(1), false, None);
    let pipeline = engine.capture.pipeline_for_test();
    pipeline.retain_for_test(&user_turn(root, "local-owner", "run-other"));
    let (entered, release) = (root.join("entered"), root.join("release"));
    let (enter, gate) = (entered.clone(), release.clone());
    core.answer(move |_| {
        if std::thread::current().name() == Some("capture-recovery") && !enter.exists() {
            fs::write(&enter, "").unwrap();
            while !gate.exists() {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        Fate::Alive
    });
    let wait = |ready: &dyn Fn() -> bool| {
        let end = std::time::Instant::now() + Duration::from_secs(30);
        while !ready() {
            assert!(std::time::Instant::now() < end);
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let foreign = engine.capture(journaled(root), options()).ok().unwrap();
    wait(&|| entered.exists());
    let own = engine
        .capture(user_turn(root, "local-owner", "run-next"), options())
        .ok()
        .unwrap();
    wait(&|| pipeline.recovery_joining_for_test() == 2);
    fs::write(&release, "").unwrap();
    assert_eq!(done(&foreign)["reason"], "duplicate-turn");
    assert_eq!(done(&own)["stored"], 2);
    assert_eq!(pending_admissions(root), 0);
}

#[path = "engine_capture_origin_tests.rs"]
mod card_origin;
