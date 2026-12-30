//! Another generation than the last one is brought into use at the start, in both directions.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "fixture errors are fatal"
)]
use super::*;
use crate::{
    contract::{EmbedError, MemoryRow},
    store::{
        lance::migration_table::MigrationAccess, tombstone::TombstoneRegistry, RowFilter, Store,
    },
};
use std::sync::atomic::{AtomicBool, Ordering};

const NEXT: &str = "next";
const FINGERPRINT: &str = "synthetic-fingerprint";
const NOW: i64 = 1_800_000_000_000;

/// A model whose vectors tell the text and the model apart.
struct Model {
    identity: VectorSpaceIdentity,
    width: usize,
    asked: Mutex<Vec<String>>,
    down: AtomicBool,
}
impl Model {
    fn new(name: &str, width: usize) -> Arc<Self> {
        let identity = json!({"provider":"openai","model":name,"dimensions":width});
        Arc::new(Self {
            identity: crate::embedding::identity::identity_from_value(&identity).unwrap(),
            width,
            asked: Mutex::default(),
            down: AtomicBool::new(false),
        })
    }
    fn vector(&self, text: &str) -> Vec<f32> {
        let mut vector = vec![0.0; self.width];
        vector[text.len() % self.width] = 1.0;
        vector
    }
    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut self.asked.lock().unwrap())
    }
}
impl EmbeddingProvider for Model {
    fn identity(&self) -> &VectorSpaceIdentity {
        &self.identity
    }
    fn embed(
        &self,
        texts: &[String],
        kind: EmbedKind,
        _: &Cancel,
    ) -> Result<Vec<Vec<f32>>, EmbedError> {
        assert_eq!(kind, EmbedKind::Passage);
        if self.down.load(Ordering::Acquire) {
            return Err(EmbedError::Unavailable);
        }
        self.asked.lock().unwrap().extend(texts.iter().cloned());
        Ok(texts.iter().map(|text| self.vector(text)).collect())
    }
}

fn card(card: usize) -> String {
    format!("00000000-0000-4000-8000-{card:012}")
}
fn text(id: usize) -> String {
    format!("card {}", "x".repeat(id))
}
fn row(id: usize, model: &Model) -> MemoryRow {
    let schema: Value =
        serde_json::from_str(include_str!("../../../schema/engine-contract.schema.json")).unwrap();
    let mut fields = serde_json::Map::new();
    let known = schema["$defs"]["MemoryRow"]["properties"].as_object();
    for (name, definition) in known.unwrap() {
        let empty = match definition["type"].as_str().unwrap() {
            "string" => json!(""),
            "number" => json!(0),
            "boolean" => json!(false),
            "array" => json!([]),
            _ => Value::Null,
        };
        fields.insert(name.clone(), empty);
    }
    let mut row: MemoryRow = serde_json::from_value(Value::Object(fields)).unwrap();
    row.id = card(id);
    row.text = text(id);
    row.agent_id = "agent".into();
    row.scope = "agent-private".into();
    row.status = "active".into();
    row.epistemic_status = "confirmed".into();
    row.vector = model.vector(&row.text);
    row
}

/// A store with a finished copy: cards 1 and 2 are in both generations, and the old one is in use.
struct World {
    temp: tempfile::TempDir,
    base: PathBuf,
    old: Arc<Model>,
    new: Arc<Model>,
}
impl World {
    fn new() -> Self {
        let temp = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        let temp = tempfile::tempdir_in(temp).unwrap();
        let base = temp.path().join("db");
        let world = Self {
            temp,
            base,
            old: Model::new("synthetic-old", 6),
            new: Model::new("synthetic-new", 9),
        };
        let store = Store::create(&world.agent(LEGACY), &world.old.identity, 6).unwrap();
        store
            .upsert(&[row(1, &world.old), row(2, &world.old)])
            .unwrap();
        world.copy();
        note(&world.base, LEGACY, NOW).unwrap();
        world
    }
    fn copy(&self) {
        let backend = GenerationBackend::new(BackendConfig {
            state_root: self.base.clone(),
            active_root: self.base.clone(),
            active_shared_base: self.base.clone(),
            namespace: None,
            active_generation: LEGACY.into(),
            active_selection: json!({"mode":"legacy"}),
            active_fingerprint: json!({"dimensions":6}),
            active_secret_ref: None,
            config_revision: None,
        })
        .unwrap();
        let never = Cancel::never();
        let inventory = backend.inventory(&never).unwrap();
        let identity = json!({"provider":"openai","model":"synthetic-new","dimensions":9});
        backend
            .create_generation(
                NEXT,
                Some(FINGERPRINT),
                9,
                inventory[0]["tables"].as_array().unwrap(),
                Some(&identity),
                &never,
            )
            .unwrap();
        self.store(NEXT)
            .upsert(&[row(1, &self.new), row(2, &self.new)])
            .unwrap();
    }
    fn agent(&self, generation: &str) -> PathBuf {
        data_root(&self.base, generation).join("agent")
    }
    fn model(&self, generation: &str) -> &Arc<Model> {
        if generation == LEGACY {
            &self.old
        } else {
            &self.new
        }
    }
    fn store(&self, generation: &str) -> Store {
        let identity = &self.model(generation).identity;
        Store::open(&self.agent(generation), OpenMode::ReadWrite, Some(identity)).unwrap()
    }
    /// The number of the last write to a generation.
    fn version(&self, generation: &str) -> u64 {
        let never = Cancel::never();
        let table = MigrationAccess::new().unwrap().open(
            &self.agent(generation),
            "memories",
            OpenMode::ReadOnly,
            &never,
        );
        table.unwrap().version(&never).unwrap()
    }
    fn capture(&self, generation: &str, id: usize) {
        let row = row(id, self.model(generation));
        self.store(generation).upsert(&[row]).unwrap();
    }
    fn forget(&self, generation: &str, id: usize) {
        let mut row = self.store(generation).get(&card(id)).unwrap().unwrap();
        row.status = "deleted".into();
        self.store(generation).upsert(&[row]).unwrap();
    }
    /// Record a deletion as `forget` does, beside the configured base.
    fn register(&self, id: usize) {
        let registry = TombstoneRegistry::new(&self.base, "agent").unwrap();
        secure_dir(registry.path().parent().unwrap()).unwrap();
        let line = json!({"schemaVersion":1,"tombstoneId":card(id),"memoryId":card(id),
            "agentId":"agent","scope":"agent-private","contentFingerprint":"a".repeat(64),
            "status":"committed"});
        std::fs::write(registry.path(), format!("{line}\n")).unwrap();
    }
    /// A process with this generation in its configuration.
    fn start(&self, generation: &str) -> Activation {
        self.start_with(generation, Box::new(|_, _| {}))
    }
    fn start_with(&self, generation: &str, step: Step) -> Activation {
        let config = if generation == LEGACY {
            json!({})
        } else {
            json!({"reembedding":{"activeGeneration":generation,"fingerprintId":FINGERPRINT,
                "dimensions":9}})
        };
        let model = self.model(generation).clone();
        Activation::new(Selected {
            base: self.base.clone(),
            config: serde_json::from_value(config).unwrap(),
            identity: model.identity.clone(),
            embedder: model,
            clock: Arc::new(|| NOW),
            cancel: Cancel::never(),
            step,
        })
    }
    fn used(&self) -> Option<String> {
        in_use(&self.base).unwrap()
    }
    /// The cards of a generation that a recall could find, each with a vector of its model.
    fn open(&self, generation: &str) -> Vec<usize> {
        let rows = self.store(generation).scan(&RowFilter::default(), 100);
        let model = self.model(generation);
        let mut open: Vec<_> = rows
            .unwrap()
            .into_iter()
            .filter(|row| row.status != "deleted")
            .map(|row| {
                assert_eq!(row.vector, model.vector(&row.text));
                row.text.len() - text(0).len()
            })
            .collect();
        open.sort_unstable();
        open
    }
    fn state(&self) -> String {
        let store = MigrationStateStore::new(&self.base).unwrap();
        get_text(&store.get("moves").unwrap().unwrap(), "state").unwrap()
    }
    /// A record of the migration to [`NEXT`] in this state.
    fn record(&self, state: &str) {
        let store = MigrationStateStore::new(&self.base).unwrap();
        let input = json!({"id":"moves","state":"planned",
            "planDigest":format!("sha256:{}", "0".repeat(64)),
            "source":{"generation":LEGACY},"target":{"generation":NEXT}});
        let input = crate::text::json::parse_json(&input.to_string()).unwrap();
        let never = Cancel::never();
        let mut record = store.create(&input, NOW as f64, &never).unwrap();
        for to in [
            "confirmed",
            "running",
            "validating",
            "ready_to_switch",
            "switching",
            "completed",
            "rollback_planned",
            "rolling_back",
        ] {
            let from = get_text(&record, "state").unwrap();
            if from == state {
                return;
            }
            let options = Json::Object(vec![(
                "expectedRevision".into(),
                number(revision(&record).unwrap()),
            )]);
            record = store
                .transition("moves", &from, to, &options, NOW as f64, &never)
                .unwrap();
        }
        assert_eq!(get_text(&record, "state").as_deref(), Some(state));
    }
}
fn ready(activation: &Activation) -> Result<(), EngineError> {
    activation.ready(Duration::from_secs(60))
}
fn is_not_in_use(result: &Result<(), EngineError>) -> bool {
    matches!(result, Err(EngineError::NotAvailable { reason })
        if reason == "startup-recovery-incomplete")
}

#[test]
fn without_a_migration_a_start_reads_and_writes_nothing() {
    let temp = std::fs::canonicalize(std::env::temp_dir()).unwrap();
    let temp = tempfile::tempdir_in(temp).unwrap();
    let model = Model::new("synthetic-old", 6);
    let activation = Activation::new(Selected {
        base: temp.path().join("db"),
        config: serde_json::from_value(json!({})).unwrap(),
        identity: model.identity.clone(),
        embedder: model,
        clock: Arc::new(|| NOW),
        cancel: Cancel::never(),
        step: Box::new(|step, _| panic!("{step}")),
    });
    // Not even a waiting call is needed.
    activation.ready(Duration::ZERO).unwrap();
    assert!(!temp.path().join("db").exists());
}

#[test]
fn the_first_start_after_a_switch_gets_what_came_after_the_last_look() {
    let world = World::new();
    world.record("ready_to_switch");
    world.capture(LEGACY, 3);
    world.forget(LEGACY, 1);
    // The configuration was not written, and the old generation goes on as before.
    ready(&world.start(LEGACY)).unwrap();
    assert_eq!(world.state(), "ready_to_switch");
    assert_eq!(world.open(LEGACY), [2, 3]);
    assert_eq!(world.open(NEXT), [1, 2]);

    ready(&world.start(NEXT)).unwrap();
    assert_eq!(world.open(NEXT), [2, 3]);
    assert_eq!(world.used().as_deref(), Some(NEXT));
    assert_eq!(world.state(), "completed");
    assert_eq!(world.new.asked(), [text(3)]);
    // The next start has nothing to do, and the old generation is as it was.
    world.capture(NEXT, 4);
    ready(&world.start(NEXT)).unwrap();
    assert!(world.new.asked().is_empty());
    assert_eq!(world.open(NEXT), [2, 3, 4]);
    assert_eq!(world.open(LEGACY), [2, 3]);
}

#[test]
fn a_way_back_gets_new_cards_and_brings_nothing_forgotten_back() {
    let world = World::new();
    world.record("ready_to_switch");
    ready(&world.start(NEXT)).unwrap();
    // In the new generation one card is captured, one forgotten, and one of both.
    world.capture(NEXT, 3);
    world.capture(NEXT, 4);
    world.forget(NEXT, 2);
    world.forget(NEXT, 4);
    assert_eq!(world.open(LEGACY), [1, 2]);
    ready(&world.start(LEGACY)).unwrap();
    assert_eq!(world.open(LEGACY), [1, 3]);
    assert_eq!(world.used().as_deref(), Some(LEGACY));
    assert_eq!(world.state(), "rolled_back");
    assert_eq!(world.old.asked(), [text(3)]);
    // And forward once more: what happened after the way back is there as well.
    world.capture(LEGACY, 5);
    world.forget(LEGACY, 1);
    ready(&world.start(NEXT)).unwrap();
    assert_eq!(world.open(NEXT), [3, 5]);
}

#[test]
fn a_deletion_that_only_the_registry_knows_holds_in_both_directions() {
    let world = World::new();
    // Forgotten and cleared away since: neither side has a trace of it but the other's open card.
    world.register(1);
    ready(&world.start(NEXT)).unwrap();
    assert_eq!(world.open(NEXT), [2]);
    ready(&world.start(LEGACY)).unwrap();
    assert_eq!(world.open(LEGACY), [2]);
}

#[test]
fn a_way_back_that_fails_is_none() {
    let world = World::new();
    ready(&world.start(NEXT)).unwrap();
    world.capture(NEXT, 3);
    world.forget(NEXT, 2);
    let version = world.version(NEXT);
    // The former model does not answer.
    world.old.down.store(true, Ordering::Release);
    let back = world.start(LEGACY);
    assert!(is_not_in_use(&ready(&back)));
    assert_eq!(world.used().as_deref(), Some(NEXT));
    // Nobody asks again at once, and maintenance waits as well.
    assert!(is_not_in_use(&back.ready(Duration::ZERO)));
    assert!(is_not_in_use(&assert_in_use(&world.base, LEGACY)));
    drop(back);
    // The new generation is selected again: it is whole, and in use at once.
    world.start(NEXT).ready(Duration::ZERO).unwrap();
    assert_eq!(world.open(NEXT), [1, 3]);
    assert_eq!(world.version(NEXT), version);
    // A registry of deletions that cannot be read ends a way back in the same way.
    world.old.down.store(false, Ordering::Release);
    let registry = TombstoneRegistry::new(&world.base, "agent").unwrap();
    secure_dir(registry.path().parent().unwrap()).unwrap();
    std::fs::write(registry.path(), b"broken-record\n").unwrap();
    let refused = ready(&world.start(LEGACY)).unwrap_err();
    assert!(catch_up::is_refusal(&refused), "{refused:?}");
    assert_eq!(world.used().as_deref(), Some(NEXT));
    std::fs::remove_file(registry.path()).unwrap();
    ready(&world.start(LEGACY)).unwrap();
    assert_eq!(world.open(LEGACY), [1, 3]);
}

#[test]
fn a_start_cut_off_at_any_step_is_made_up_for_by_the_next_one() {
    for step in [
        "activate", "aligned", "embedded", "deleted", "noted", "recorded",
    ] {
        for back in [false, true] {
            let world = World::new();
            world.record("ready_to_switch");
            let (from, to) = if back { (NEXT, LEGACY) } else { (LEGACY, NEXT) };
            if back {
                ready(&world.start(NEXT)).unwrap();
            }
            for id in 3..25 {
                world.capture(from, id);
            }
            world.forget(from, 1);
            let cut = world.start_with(
                to,
                Box::new(move |at, cancel| {
                    if at == step {
                        cancel.cancel();
                    }
                }),
            );
            let ended = ready(&cut);
            // The note is the turning point: before it the one side is whole, and behind it the other.
            let turned = matches!(step, "noted" | "recorded");
            let used = if turned { to } else { from };
            assert_eq!(world.used().as_deref(), Some(used), "{step} {back}");
            assert!(turned || ended.is_err(), "{step} {back}");
            cut.stop(Duration::from_secs(10));
            let whole: Vec<_> = (2..25).collect();
            assert_eq!(world.open(used), whole, "{step} {back}");
            ready(&world.start(to)).unwrap();
            assert_eq!(world.open(to), whole, "{step} {back}");
            let state = if back { "rolled_back" } else { "completed" };
            assert_eq!(world.state(), state, "{step} {back}");
        }
    }
}

#[test]
fn records_that_a_cut_switch_or_way_back_left_are_settled_at_the_start() {
    for (state, selected, settled) in [
        ("switching", NEXT, "completed"),
        ("switching", LEGACY, "failed"),
        ("rollback_planned", NEXT, "completed"),
        ("rolling_back", NEXT, "completed"),
        ("rollback_planned", LEGACY, "rolled_back"),
        ("rolling_back", LEGACY, "rolled_back"),
        ("running", LEGACY, "running"),
        ("ready_to_switch", LEGACY, "ready_to_switch"),
    ] {
        let world = World::new();
        world.record(state);
        note(&world.base, selected, NOW).unwrap();
        ready(&world.start(selected)).unwrap();
        assert_eq!(world.state(), settled, "{state} {selected}");
        // Nothing was carried over: the selected generation was in use before.
        assert!(world.new.asked().is_empty() && world.old.asked().is_empty());
    }
}

#[test]
fn a_store_without_a_note_is_taken_as_it_is() {
    let world = World::new();
    world.record("ready_to_switch");
    std::fs::remove_file(world.base.join("control").join(NOTE)).unwrap();
    // In use for long already: its new cards are not in the old generation, and stay.
    world.capture(NEXT, 3);
    world.register(2);
    ready(&world.start(NEXT)).unwrap();
    assert_eq!(world.open(NEXT), [1, 3]);
    assert_eq!(world.used().as_deref(), Some(NEXT));
    assert_eq!(world.state(), "completed");
}

#[test]
fn a_former_generation_that_was_taken_away_closes_nothing() {
    let world = World::new();
    ready(&world.start(NEXT)).unwrap();
    std::fs::remove_dir_all(world.base.join("generations")).unwrap();
    ready(&world.start(LEGACY)).unwrap();
    assert_eq!(world.open(LEGACY), [1, 2]);
    assert_eq!(world.used().as_deref(), Some(LEGACY));
}

/// An older version writes no note, and a restore brings an older one back. What was written into the
/// selected generation since the note is new there, and nothing that the other one lost or knows better.
#[test]
fn what_is_newer_than_the_note_stays_as_it_is() {
    for selected in [NEXT, LEGACY] {
        let world = World::new();
        let last = if selected == NEXT { LEGACY } else { NEXT };
        note(&world.base, last, NOW).unwrap();
        // Cards 3 and 4 are only here, and the other generation has 1 and 2 without a category.
        for (id, time) in [(1, NOW - 1), (2, NOW + 1), (3, NOW - 1), (4, NOW + 1)] {
            let mut row = row(id, world.model(selected));
            row.category = "changed".into();
            row.updated_at = time.into();
            world.store(selected).upsert(&[row]).unwrap();
        }
        ready(&world.start(selected)).unwrap();
        assert_eq!(world.open(selected), [1, 2, 4], "{selected}");
        let store = world.store(selected);
        let categories = [1, 2].map(|id| store.get(&card(id)).unwrap().unwrap().category);
        assert_eq!(categories, ["", "changed"], "{selected}");
    }
}

/// Whoever cannot read the records does not know of a migration. That holds up captures and
/// maintenance, as before, and nobody who reads.
#[test]
fn records_that_cannot_be_read_hold_up_no_reader() {
    let world = World::new();
    let control = world.base.join("control");
    std::fs::remove_file(control.join(NOTE)).unwrap();
    std::fs::write(control.join("reembedding-state.json"), b"{").unwrap();
    world.start(LEGACY).ready(Duration::ZERO).unwrap();
    assert_eq!(world.used(), None);
    note(&world.base, LEGACY, NOW).unwrap();
    world.start(LEGACY).ready(Duration::ZERO).unwrap();
}

#[test]
fn another_model_than_that_of_the_selected_tables_is_refused_before_a_write() {
    let world = World::new();
    world.capture(LEGACY, 3);
    let version = world.version(NEXT);
    let mut other = World::new();
    std::mem::swap(&mut other.new, &mut Model::new("synthetic-third", 9));
    other.base = world.base.clone();
    let refused = ready(&other.start(NEXT));
    assert!(matches!(
        refused,
        Err(EngineError::Store(StoreError::IdentityMismatch))
    ));
    assert_eq!(world.version(NEXT), version);
    assert_eq!(world.used().as_deref(), Some(LEGACY));
    assert!(other.temp.path().exists());
}

#[test]
fn a_note_that_cannot_be_read_keeps_the_store_closed() {
    let world = World::new();
    let path = world.base.join("control").join(NOTE);
    for broken in [
        "",
        "{}",
        r#"{"schemaVersion":1,"generation":"next"}"#,
        r#"{"schemaVersion":1,"generation":"../next","at":1}"#,
    ] {
        std::fs::write(&path, broken).unwrap();
        let refused = ready(&world.start(LEGACY));
        assert!(matches!(
            refused,
            Err(EngineError::Store(StoreError::Corrupt))
        ));
        assert!(note_in_use(&world.base, LEGACY, NOW).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), broken.as_bytes());
    }
}

#[test]
fn a_caller_waits_no_longer_than_it_wants_to() {
    let world = World::new();
    let held = Arc::new(AtomicBool::new(true));
    let gate = held.clone();
    let activation = world.start_with(
        NEXT,
        Box::new(move |step, _| {
            while step == "activate" && gate.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(2));
            }
        }),
    );
    let begun = Instant::now();
    assert!(is_not_in_use(&activation.ready(Duration::ZERO)));
    assert!(is_not_in_use(&activation.ready(Duration::from_millis(80))));
    assert!(begun.elapsed() < Duration::from_secs(20));
    held.store(false, Ordering::Release);
    ready(&activation).unwrap();
}
