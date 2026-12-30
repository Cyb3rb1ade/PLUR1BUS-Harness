//! A migration that follows its source, over real Lance tables: what changes meanwhile is carried
//! over, and a run that is cut off anywhere is made up for by the next one.
#![allow(clippy::unwrap_used, reason = "real Lance reembedding fixtures")]
use super::super::{backend::BackendConfig, validation};
use super::*;
use crate::{
    contract::{EmbedKind, EngineError, VectorSpaceIdentity},
    store::lance::{
        migration_table::{MigrationAccess, MigrationTable},
        OpenMode,
    },
};
use arrow_schema::{DataType, Field, Schema};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    path::Path,
    sync::atomic::{AtomicU64, AtomicUsize},
};

const WIDTH: usize = 8;
const ID: &str = "follows";

/// The vector of a text under the new model. Every text has its own.
fn vector(text: &str) -> Vec<f64> {
    let bytes: Vec<f64> = Sha256::digest(text)
        .iter()
        .take(WIDTH)
        .map(|byte| f64::from(*byte) + 1.0)
        .collect();
    let length = bytes.iter().map(|n| n * n).sum::<f64>().sqrt();
    bytes
        .iter()
        .map(|n| f64::from((n / length) as f32))
        .collect()
}
fn card(card: usize) -> String {
    format!("00000000-0000-4000-8000-{card:012}")
}
fn row(id: usize, text: &str) -> Value {
    json!({"id":card(id),"text":text,"vector":[0.5,0.5,0.5],"status":"active"})
}
fn never() -> Cancel {
    Cancel::never()
}
fn grant() -> MaintenanceGrant {
    MaintenanceGrant::for_test(never())
}
fn table(path: &Path, rows: Vec<Value>) -> MigrationTable {
    let item = Arc::new(Field::new("item", DataType::Float32, true));
    let schema = Schema::new(vec![
        Field::new("id", DataType::Utf8, false),
        Field::new("text", DataType::Utf8, false),
        Field::new("vector", DataType::FixedSizeList(item, 3), false),
        Field::new("status", DataType::Utf8, false),
    ]);
    let table = MigrationAccess::new()
        .unwrap()
        .create(path, "memories", Arc::new(schema), &never())
        .unwrap();
    table.add(rows, &never()).unwrap();
    table
}

type Meanwhile = Box<dyn FnOnce(&World) + Send>;
/// What the test decides, and what it wants to know afterwards.
#[derive(Default)]
struct Script {
    /// Every text that the provider was asked for, in order.
    embedded: Mutex<Vec<String>>,
    probes: AtomicUsize,
    /// The run is cut off at this step, after it passed so many times.
    cut: Mutex<Option<(&'static str, usize)>>,
    /// What happens to the store at a step.
    meanwhile: Mutex<Vec<(&'static str, Meanwhile)>>,
    outage: AtomicBool,
    /// The disk is full.
    full: AtomicBool,
    policy: AtomicU64,
}
/// What outlives a process.
struct World {
    root: tempfile::TempDir,
    script: Script,
}
struct Runtime {
    world: Arc<World>,
    backend: Arc<GenerationBackend>,
}
struct Provider {
    world: Arc<World>,
    identity: VectorSpaceIdentity,
}
impl MigrationProvider for Provider {
    fn identity(&self) -> &VectorSpaceIdentity {
        &self.identity
    }
    fn embed(
        &self,
        texts: &[String],
        kind: EmbedKind,
        _: &Cancel,
    ) -> Result<Vec<Vec<f64>>, CoordinatorError> {
        if self.world.script.outage.load(Ordering::Acquire) {
            return Err(CoordinatorError::Outage);
        }
        if kind == EmbedKind::Passage {
            let mut embedded = self.world.script.embedded.lock().unwrap();
            embedded.extend(texts.iter().cloned());
        }
        Ok(texts.iter().map(|text| vector(text)).collect())
    }
    fn close(&self) -> Result<(), CoordinatorError> {
        Ok(())
    }
}
impl MigrationRuntime for Runtime {
    fn now_ms(&self) -> i64 {
        1_800_000_000_000
    }
    fn free_bytes(&self, _: &Cancel) -> Result<u64, CoordinatorError> {
        let full = self.world.script.full.load(Ordering::Acquire);
        Ok(if full { 0 } else { 1 << 40 })
    }
    fn artifacts_verified(&self, _: &Json, _: &Cancel) -> Result<bool, CoordinatorError> {
        unreachable!("a remote target has no artifacts")
    }
    fn plan_probe(&self, _: &Json, _: &Cancel) -> Result<Vec<f64>, CoordinatorError> {
        self.world.script.probes.fetch_add(1, Ordering::AcqRel);
        Ok(vector("probe"))
    }
    fn create_provider(
        &self,
        target: &Json,
        _: &Cancel,
    ) -> Result<Box<dyn MigrationProvider>, CoordinatorError> {
        let fingerprint = write_json(field(target, "fingerprint").unwrap());
        let fingerprint: Value = serde_json::from_str(&fingerprint).unwrap();
        Ok(Box::new(Provider {
            world: self.world.clone(),
            identity: crate::embedding::identity::identity_from_value(&fingerprint).unwrap(),
        }))
    }
    fn policy_snapshot(&self, _: &Cancel) -> Result<Option<Json>, CoordinatorError> {
        let revision = self.world.script.policy.load(Ordering::Acquire);
        Ok(Some(obj(vec![("revision", number(revision))])))
    }
    fn validate_probes(
        &self,
        record: &Json,
        provider: &dyn MigrationProvider,
        cancel: &Cancel,
    ) -> Result<Json, CoordinatorError> {
        let probes = validation::validate(record, &self.backend, provider, cancel)?;
        Ok(raw(&probes)?)
    }
    fn step(&self, name: &'static str, _: &Cancel) -> Result<(), CoordinatorError> {
        loop {
            let mut meanwhile = self.world.script.meanwhile.lock().unwrap();
            let Some(at) = meanwhile.iter().position(|(step, _)| *step == name) else {
                break;
            };
            let (_, change) = meanwhile.remove(at);
            drop(meanwhile);
            change(&self.world);
        }
        let mut cut = self.world.script.cut.lock().unwrap();
        match &mut *cut {
            Some((step, 0)) if *step == name => {
                *cut = None;
                Err(CoordinatorError::Host)
            }
            Some((step, left)) if *step == name => {
                *left -= 1;
                Ok(())
            }
            _ => Ok(()),
        }
    }
}
struct Audit;
impl MaintenanceAudit for Audit {
    fn append(&self, _: &Value) -> Result<(), EngineError> {
        Ok(())
    }
}

/// One process: everything that is not on disk is lost with it.
struct Process(ReembeddingCoordinator);
impl World {
    fn new(rows: Vec<Value>) -> Arc<Self> {
        let root = tempfile::tempdir_in(std::fs::canonicalize(std::env::temp_dir()).unwrap());
        let root = root.unwrap();
        table(&root.path().join("active/agent-a"), rows);
        Arc::new(Self {
            root,
            script: Script::default(),
        })
    }
    fn of(cards: usize) -> Arc<Self> {
        Self::new((1..=cards).map(|n| row(n, &format!("card {n}"))).collect())
    }
    fn process(self: &Arc<Self>, limits: &Json) -> Process {
        let active = self.root.path().join("active");
        let backend = GenerationBackend::new(BackendConfig {
            state_root: self.root.path().to_owned(),
            active_root: active.clone(),
            active_shared_base: active,
            namespace: None,
            active_generation: "active".into(),
            active_selection: json!({"mode":"generation","generation":"active"}),
            active_fingerprint: json!({"provider":"openai","model":"synthetic-source",
                "dimensions":3}),
            active_secret_ref: Some(json!({"source":"env","provider":"default","id":"SOURCE"})),
            config_revision: None,
        });
        let other = self.root.path().join("other-namespace");
        let backend = Arc::new(backend.unwrap().with_unmoved(vec![other]));
        let runtime = Runtime {
            world: self.clone(),
            backend: backend.clone(),
        };
        let mut limits = limits.clone();
        put(&mut limits, "batchSize", number(2)).unwrap();
        Process(ReembeddingCoordinator::new(
            Arc::new(MigrationStateStore::new(self.root.path()).unwrap()),
            backend,
            Arc::new(runtime),
            Arc::new(Audit),
            MigrationLimits::from_json(&limits).unwrap(),
        ))
    }
    fn start(self: &Arc<Self>) -> Process {
        self.process(&obj(vec![]))
    }
    fn table(&self, path: &str) -> MigrationTable {
        let path = self.root.path().join(path);
        MigrationAccess::new()
            .unwrap()
            .open(&path, "memories", OpenMode::ReadWrite, &never())
            .unwrap()
    }
    fn write(&self, rows: Vec<Value>) {
        self.table("active/agent-a").upsert(rows, &never()).unwrap();
    }
    fn forget(&self, id: usize, text: &str) {
        let mut row = row(id, text);
        row["status"] = json!("deleted");
        self.write(vec![row]);
    }
    fn remove(&self, id: usize) {
        let filter = format!("id = '{}'", card(id));
        self.table("active/agent-a")
            .delete(filter, &never())
            .unwrap();
    }
    fn meanwhile(&self, step: &'static str, change: impl FnOnce(&Self) + Send + 'static) {
        let mut meanwhile = self.script.meanwhile.lock().unwrap();
        meanwhile.push((step, Box::new(change)));
    }
    fn embedded(&self) -> Vec<String> {
        self.script.embedded.lock().unwrap().clone()
    }
    /// What the runtime takes for a record, whatever the process that asks.
    fn record(&self) -> Json {
        let store = MigrationStateStore::new(self.root.path()).unwrap();
        store.get(ID).unwrap().unwrap()
    }
    fn state(&self) -> String {
        get_text(&self.record(), "state").unwrap()
    }
    /// The new generation has every card that is not forgotten, once and with the vector of its text,
    /// and nothing that was forgotten or removed.
    fn assert_whole(&self) {
        let open = |table: &str| -> BTreeMap<String, Value> {
            let rows = self.table(table).read(0, 1000, None, &never()).unwrap();
            let count = rows.len();
            let ids: BTreeSet<_> = rows.iter().map(|row| row["id"].to_string()).collect();
            assert_eq!(ids.len(), count, "{table} has a card twice");
            rows.into_iter()
                .filter(|row| row["status"] != "deleted")
                .map(|row| (row["id"].as_str().unwrap().to_owned(), row))
                .collect()
        };
        for agent in std::fs::read_dir(self.root.path().join("active")).unwrap() {
            let agent = agent.unwrap().file_name().into_string().unwrap();
            let source = open(&format!("active/{agent}"));
            let target = open(&format!("generations/generation-{ID}/{agent}"));
            assert_eq!(
                source.keys().collect::<Vec<_>>(),
                target.keys().collect::<Vec<_>>(),
                "{agent}"
            );
            for (id, row) in &source {
                assert_eq!(target[id]["text"], row["text"], "{agent}");
                let text = row["text"].as_str().unwrap();
                assert_eq!(target[id]["vector"], json!(vector(text)), "{agent}: {text}");
            }
        }
    }
    /// The source is as it was, to the byte.
    fn source_version(&self) -> u64 {
        self.table("active/agent-a").version(&never()).unwrap()
    }
}
impl Process {
    fn plan(&self) -> Result<String, CoordinatorError> {
        let request = json!({"id":ID,"target":{"fingerprint":{"provider":"openai",
            "model":"synthetic-target","dimensions":WIDTH}}});
        let request = parse_json(&request.to_string()).unwrap();
        let planned = self.0.plan(&grant(), &request, &never())?;
        Ok(planned.plan().confirmation().expose_token().to_owned())
    }
    /// One run of the Core's driver (`driver.ts`, `body`): batches while the record is running, each
    /// of which has to move the cursor, and then one validation.
    fn run(&self, token: &str) -> Result<Json, CoordinatorError> {
        let mut record = self.0.status(&grant(), ID, &never())?.unwrap();
        loop {
            let state = text(&record, "state")?;
            let next = match state.as_str() {
                "planned" | "confirmed" => self.0.apply(&grant(), ID, token, &never())?,
                "running" => self.0.resume(&grant(), ID, token, &never())?,
                "validating" => self.0.validate(&grant(), ID, &never())?,
                _ => return Ok(record),
            };
            if text(&next, "state")? == "running" {
                assert_ne!(field(&next, "cursor"), field(&record, "cursor"));
            }
            record = next;
        }
    }
    fn switch(&self, token: &str) -> Result<Json, CoordinatorError> {
        self.0.switch_selection(&grant(), ID, token, &never())
    }
}

#[test]
fn what_happens_to_the_store_during_the_copy_reaches_the_new_generation() {
    let world = World::of(7);
    let process = world.start();
    let token = process.plan().unwrap();
    // The first batch is written: cards 1 and 2 are copied, the others wait for their turn.
    world.meanwhile("written", |world| {
        world.write(vec![row(8, "captured"), row(2, "corrected")]);
        world.forget(1, "card 1");
        world.forget(5, "card 5");
        world.remove(6);
        let other = world.root.path().join("active/agent-b");
        table(&other, vec![row(21, "of a new agent")]);
    });
    // And once more while that is carried over.
    world.meanwhile("followed", |world| {
        world.write(vec![row(9, "captured late")]);
        world.forget(8, "captured");
    });
    let record = process.run(&token).unwrap();
    assert_eq!(text(&record, "state").unwrap(), "ready_to_switch");
    assert_eq!(world.state(), "ready_to_switch");
    process.switch(&token).unwrap();
    world.assert_whole();
    // Every text once, and none that was forgotten or removed before its turn.
    let embedded = world.embedded();
    let once: BTreeSet<_> = embedded.iter().collect();
    assert_eq!(once.len(), embedded.len(), "{embedded:?}");
    for unasked in ["card 5", "card 6"] {
        assert!(!once.contains(&unasked.to_owned()), "{embedded:?}");
    }
    assert_eq!(
        field(&record, "source")
            .and_then(|source| field(source, "tables"))
            .map(|tables| array(tables).unwrap().len()),
        Some(2)
    );
}

#[test]
fn what_comes_between_validation_and_switch_is_carried_over_by_the_switch() {
    let world = World::of(3);
    let process = world.start();
    let token = process.plan().unwrap();
    process.run(&token).unwrap();
    world.write(vec![row(4, "captured after the validation")]);
    world.forget(1, "card 1");
    let selection = process.switch(&token).unwrap();
    assert_eq!(
        text(&selection, "generation").unwrap(),
        format!("generation-{ID}")
    );
    world.assert_whole();
    // The configuration could not be written: the old generation is in use as before, nothing about
    // the migration changed, and the switch is asked for again.
    assert_eq!(world.state(), "ready_to_switch");
    world.write(vec![row(5, "captured after the failed switch")]);
    let again = world.start().switch(&token).unwrap();
    assert_eq!(again, selection);
    world.assert_whole();
}

#[test]
fn a_run_cut_off_at_any_step_is_made_up_for_by_the_next_one() {
    for (step, before) in [
        ("embedded", 0),
        ("embedded", 1),
        ("written", 0),
        ("written", 2),
        ("carried", 0),
        ("followed", 0),
        ("followed", 1),
        ("declared", 0),
        ("validated", 0),
        ("switch", 0),
    ] {
        let world = World::of(5);
        let token = world.start().plan().unwrap();
        world.meanwhile("written", |world| {
            world.write(vec![row(6, "captured"), row(7, "captured too")]);
            world.write(vec![row(8, "and a third")]);
            world.forget(1, "card 1");
        });
        world.meanwhile("validated", |world| {
            world.write(vec![row(9, "captured late")]);
            world.forget(6, "captured");
        });
        *world.script.cut.lock().unwrap() = Some((step, before));
        let first = world.start();
        let cut = first.run(&token).and_then(|_| first.switch(&token));
        assert_eq!(cut, Err(CoordinatorError::Host), "{step} {before}");
        drop(first);
        // Another process goes on, and what was captured meanwhile is there as well.
        world.write(vec![row(10, "captured while nothing ran")]);
        let next = world.start();
        next.run(&token).unwrap();
        next.switch(&token).unwrap();
        assert_eq!(world.state(), "ready_to_switch", "{step} {before}");
        world.assert_whole();
        // At most the batch that was cut off between its embedding and its write is paid twice.
        let embedded = world.embedded();
        let once: BTreeSet<_> = embedded.iter().collect();
        let twice = embedded.len() - once.len();
        let allowed = if step == "embedded" { 2 } else { 0 };
        assert!(twice <= allowed, "{step} {before}: {embedded:?}");
    }
}

#[test]
fn two_cards_under_one_id_are_refused_before_the_provider_is_asked() {
    let world = World::of(2);
    let twice = vec![row(3, "one of two"), row(3, "two of two")];
    world.table("active/agent-a").add(twice, &never()).unwrap();
    let process = world.start();
    assert_eq!(process.plan(), Err(invalid(notice::DUPLICATE_IDS)));
    assert_eq!(world.script.probes.load(Ordering::Acquire), 0);
    assert!(world.embedded().is_empty());
    assert!(!world.root.path().join("generations").exists());
    world.remove(3);
    let token = process.plan().unwrap();
    // They come up again during the run: it stops, and goes on once they are repaired.
    world.meanwhile("written", |world| {
        let twice = vec![row(4, "one of two"), row(4, "two of two")];
        world.table("active/agent-a").add(twice, &never()).unwrap();
    });
    assert_eq!(
        process.run(&token),
        Err(CoordinatorError::Backend(BackendError::Duplicate))
    );
    assert_eq!(world.state(), "running");
    world.remove(4);
    process.run(&token).unwrap();
    world.assert_whole();
}

#[test]
fn a_namespace_that_would_be_left_behind_refuses_the_plan() {
    let world = World::of(1);
    let process = world.start();
    let other = world.root.path().join("other-namespace/agent-a");
    table(&other, vec![row(2, "read by recall, and not moved")]);
    assert_eq!(process.plan(), Err(invalid(notice::OTHER_NAMESPACES)));
    assert_eq!(world.script.probes.load(Ordering::Acquire), 0);
    std::fs::remove_dir_all(other).unwrap();
    process.plan().unwrap();
}

#[test]
fn an_outage_a_full_disk_and_the_end_of_the_time_leave_a_run_to_go_on_with() {
    let world = World::of(5);
    let process = world.start();
    let token = process.plan().unwrap();
    let untouched = world.source_version();
    process.0.apply(&grant(), ID, &token, &never()).unwrap();
    let begun = world.record();
    let stopped = |process: &Process| {
        let error = process.run(&token).unwrap_err();
        assert_eq!(world.state(), "running");
        assert_eq!(field(&world.record(), "cursor"), field(&begun, "cursor"));
        assert_eq!(world.source_version(), untouched);
        error
    };
    world.script.outage.store(true, Ordering::Release);
    assert_eq!(stopped(&process), CoordinatorError::Outage);
    world.script.outage.store(false, Ordering::Release);
    world.script.full.store(true, Ordering::Release);
    assert_eq!(stopped(&process), invalid(notice::DISK));
    world.script.full.store(false, Ordering::Release);
    let hurried = world.process(&obj(vec![("deadlineMs", number(1))]));
    let ended = stopped(&hurried);
    assert!(
        matches!(
            ended,
            CoordinatorError::Cancelled | CoordinatorError::Backend(BackendError::Cancelled)
        ),
        "{ended:?}"
    );
    assert_eq!(world.embedded().len(), 2);
    // Another workspace policy is no reason to give up either.
    world.script.policy.store(7, Ordering::Release);
    world.meanwhile("written", |world| {
        world.script.policy.store(8, Ordering::Release);
    });
    process.run(&token).unwrap();
    process.switch(&token).unwrap();
    world.assert_whole();
    assert_eq!(world.embedded().len(), 5);
}

#[test]
fn a_copy_that_the_validation_finds_different_is_repaired_by_the_next_run() {
    let world = World::of(4);
    let process = world.start();
    let token = process.plan().unwrap();
    let mut record = process.0.apply(&grant(), ID, &token, &never()).unwrap();
    while text(&record, "state").unwrap() == "running" {
        record = process.0.resume(&grant(), ID, &token, &never()).unwrap();
    }
    // Behind the last write, the copy loses a card and gets another text for one.
    let copy = world.table(&format!("generations/generation-{ID}/agent-a"));
    copy.delete(format!("id = '{}'", card(2)), &never())
        .unwrap();
    let mut other = row(3, "not what the source says");
    other["vector"] = json!(vector("not what the source says"));
    copy.upsert(vec![other], &never()).unwrap();

    let refused = process.0.validate(&grant(), ID, &never());
    assert_eq!(refused, Err(invalid(notice::COPY_DIFFERS)));
    assert_eq!(world.state(), "running");
    let next = world.start();
    next.run(&token).unwrap();
    next.switch(&token).unwrap();
    world.assert_whole();
    assert_eq!(world.embedded()[4..], ["card 2", "card 3"]);
}

#[test]
fn a_planned_version_that_was_cleared_away_is_found_again_by_comparison() {
    let world = World::of(5);
    let token = world.start().plan().unwrap();
    let begun = world.start();
    begun.0.apply(&grant(), ID, &token, &never()).unwrap();
    // As after a cleanup of old versions: the record names one that is not there any more.
    let record = world.record();
    let mut source = field(&record, "source").unwrap().clone();
    let mut tables = array(field(&source, "tables").unwrap()).unwrap().to_vec();
    put(&mut tables[0], "version", string("999")).unwrap();
    put(&mut source, "tables", Json::Array(tables)).unwrap();
    let options = obj(vec![
        ("expectedRevision", number(revision(&record).unwrap())),
        ("patch", obj(vec![("source", source)])),
    ]);
    MigrationStateStore::new(world.root.path())
        .unwrap()
        .update(ID, &options, 1_800_000_000_000.0, &never())
        .unwrap();
    let process = world.start();
    process.run(&token).unwrap();
    process.switch(&token).unwrap();
    world.assert_whole();
    // The first batch was there already.
    assert_eq!(world.embedded().len(), 5);
}

#[test]
fn a_store_whose_cards_are_all_forgotten_is_moved_all_the_same() {
    let world = World::of(2);
    let process = world.start();
    let token = process.plan().unwrap();
    world.meanwhile("written", |world| {
        world.forget(1, "card 1");
        world.forget(2, "card 2");
        world.forget(3, "never copied");
    });
    let record = process.run(&token).unwrap();
    assert_eq!(text(&record, "state").unwrap(), "ready_to_switch");
    process.switch(&token).unwrap();
    world.assert_whole();
}
