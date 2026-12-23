//! A turn cut off while the engine captures it, and its redelivery by the Core's journal.
//!
//! `memory add` hands the live capture and its journal line the same run ID, but not the same
//! person key: the live turn acts as the local owner (`user:v2:`), the replayed line as the
//! CLI caller (`user:v1:`). The Core's stop cancels a live capture, the CLI then journals the
//! turn, and the next Core replays it. Whatever the first attempt left must neither refuse
//! that line for good nor store the turn twice.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

/// Once `after` rows are committed, every host call fails until the next Core is there.
struct DyingCore {
    inner: Arc<FakeHost>,
    root: PathBuf,
    after: usize,
    /// The turn's own cancellation, raised with the failure; `None`: only the call fails.
    turn: Option<Cancel>,
    dead: AtomicBool,
    replaced: AtomicBool,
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
            return self.inner.workspace_dir(agent);
        }
        if !self.dead.load(Ordering::SeqCst) && rows(&self.root, "agent").len() < self.after {
            return self.inner.workspace_dir(agent);
        }
        self.dead.store(true, Ordering::SeqCst);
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

/// Capture `turn` with a Core that goes away after `after` rows; the engine lives on and the
/// next Core answers from here on.
fn cut_off(root: &Path, turn: &TurnRecord, after: usize, cancelled: bool) -> ProcessEngine {
    let core = Arc::new(DyingCore {
        inner: neo_host(root),
        root: root.to_path_buf(),
        after,
        turn: cancelled.then(|| turn.cancel.clone()),
        dead: AtomicBool::new(false),
        replaced: AtomicBool::new(false),
    });
    let engine = ProcessEngine::new(core.clone(), Some(Seam::FlatEmbedder)).unwrap();
    let first = capture(&engine, turn.clone());
    core.replaced.store(true, Ordering::SeqCst);
    assert!(core.dead.load(Ordering::SeqCst), "{first}");
    assert_eq!(first["stored"], 0, "{first}");
    assert_eq!(rows(root, "agent").len(), after, "{first}");
    // An abort observed by the turn clears its private record (RE-D67); a mere host failure
    // retains it for recovery.
    assert_eq!(pending_admissions(root), usize::from(!cancelled), "{first}");
    engine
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
    serde_json::from_value(value).unwrap()
}
/// A turn whose rows carry no owner.
fn ownerless(_root: &Path) -> TurnRecord {
    turn("agent", "journal:line")
}

/// Redeliver until the Core's journal replay would drop the line, at most once more than
/// needed, and check that the turn is there exactly once.
fn assert_drained_once(case: &str, root: &Path, engine: &ProcessEngine, line: TurnRecord) {
    let redelivered = capture(engine, line.clone());
    assert!(
        redelivered == json!({"stored":2,"skipped":0}) || redelivered["reason"] == "duplicate-turn",
        "{case}: the line is kept: {redelivered}"
    );
    assert_eq!(capture(engine, line)["reason"], "duplicate-turn", "{case}");
    let mut texts = rows(root, "agent")
        .into_iter()
        .map(|row| row.text)
        .collect::<Vec<_>>();
    texts.sort();
    assert_eq!(texts, [ASSISTANT, USER], "{case}");
    assert_eq!(pending_admissions(root), 0, "{case}");
}

fn scratch() -> tempfile::TempDir {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    // The workspaces exist before a turn names one.
    drop(host(scratch.path()));
    scratch
}

/// The hanging line of the kill soak: every row is committed, only its acknowledgement was
/// cut off. The turn is captured, whoever redelivers it.
#[test]
fn a_live_turn_cut_off_after_its_last_row_drains_from_the_journal() {
    for (case, line) in [
        ("journal", journaled as fn(&Path) -> TurnRecord),
        ("same owner", live),
    ] {
        let scratch = scratch();
        let root = scratch.path();
        let engine = cut_off(root, &live(root), 2, true);
        let ids = |rows: Vec<MemoryRow>| rows.into_iter().map(|row| row.id).collect::<Vec<_>>();
        let committed = ids(rows(root, "agent"));
        assert_drained_once(case, root, &engine, line(root));
        assert_eq!(ids(rows(root, "agent")), committed, "{case}");
        assert!(rows(root, "agent")
            .iter()
            .all(|row| row.owner_user_id.starts_with("user:v2:")));
    }
}

/// The Core is gone without a cancellation: the owner's record waits for recovery. The
/// redelivery of that very turn under the other key joins its recovery instead of being
/// refused beside it.
#[test]
fn a_live_turn_retained_for_its_owner_is_recovered_before_its_journal_line() {
    for after in [1, 2] {
        let scratch = scratch();
        let root = scratch.path();
        let engine = cut_off(root, &live(root), after, false);
        assert_drained_once(&format!("after {after}"), root, &engine, journaled(root));
    }
}

/// Cut off between two rows, the turn is incomplete: its own owner (or, without an owner,
/// its caller) takes the unsettled row back and captures the turn whole.
#[test]
fn a_turn_cut_off_between_its_rows_is_captured_whole_by_the_same_caller() {
    for (case, line) in [
        ("owned", live as fn(&Path) -> TurnRecord),
        ("ownerless", ownerless),
    ] {
        for after in [1, 2] {
            for cancelled in [false, true] {
                let case = format!("{case}, after {after}, cancelled {cancelled}");
                let scratch = scratch();
                let root = scratch.path();
                let engine = cut_off(root, &line(root), after, cancelled);
                assert_drained_once(&case, root, &engine, line(root));
            }
        }
    }
}

/// Without the record only the row speaks for itself: an edited row and another person's row
/// are never removed, and the redelivery is refused as before.
#[test]
fn a_redelivery_never_removes_an_edited_or_foreign_row_of_an_aborted_turn() {
    for (case, line) in [
        ("edited", live as fn(&Path) -> TurnRecord),
        ("foreign", journaled),
    ] {
        let scratch = scratch();
        let root = scratch.path();
        let engine = cut_off(root, &live(root), 1, true);
        engine.close(None).unwrap();
        drop(engine);
        if case == "edited" {
            let store = Store::open(&root.join("db/current/agent"), OpenMode::ReadWrite, None);
            let store = store.unwrap();
            let mut row = store.scan(&RowFilter::default(), 10).unwrap().remove(0);
            row.text.push_str(" Human revision.");
            row.updated_at = (row.updated_at.as_f64().unwrap() as i64 + 1).into();
            store.upsert(std::slice::from_ref(&row)).unwrap();
        }
        let before = serde_json::to_value(rows(root, "agent")).unwrap();
        let engine = ProcessEngine::new(neo_host(root), Some(Seam::FlatEmbedder)).unwrap();
        let redelivered = capture(&engine, line(root));
        assert_eq!(redelivered["reason"], "not_captured", "{case}");
        let after = serde_json::to_value(rows(root, "agent")).unwrap();
        assert_eq!(after, before, "{case}");
    }
}
