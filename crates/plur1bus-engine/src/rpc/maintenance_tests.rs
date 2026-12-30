//! RE-D166 in one process: re-embedding beside the composed engine over the same store base.
#![allow(clippy::unwrap_used, reason = "isolated fixture errors are fatal")]

use super::*;
use crate::{
    contract::{testing::FakeHost, *},
    rpc::{engine::ProcessEngine, methods},
};
use serde_json::json;
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

fn host(root: &Path) -> Arc<FakeHost> {
    let config = json!({
        "baseDbPath":root.join("db"),
        "neo":{"enabled":false},
        "namespaces":{"activeWriteNamespace":"current"},
        "duplicateThreshold":1.01
    });
    let host = Arc::new(FakeHost::new(
        root.join("state"),
        serde_json::from_value(config).unwrap(),
    ));
    host.set_now_ms(1_768_305_600_000);
    let workspace = root.join("workspace-agent");
    fs::create_dir_all(&workspace).unwrap();
    host.set_workspace(&"agent".parse().unwrap(), workspace);
    host
}

fn principal() -> Value {
    json!({"agentId":"agent","workspace":"workspace:v1:fixture","channel":"cli",
        "accountId":"fixture","chat":{"id":"fixture","kind":"direct"},"trust":"inferred"})
}

fn capture(engine: &ProcessEngine, run: &str, text: &str) -> Value {
    let turn: TurnRecord =
        serde_json::from_value(json!({"agentId":"agent","principal":principal(),
        "agent":{"origin":"user","background":false},"sessionKey":"agent:agent:main",
        "runId":run,"incognito":false,"messages":[{"role":"user","content":text},
        {"role":"assistant","content":"I recorded that."}]}))
        .unwrap();
    let handle = engine
        .capture(turn, serde_json::from_value(json!({})).unwrap())
        .unwrap();
    serde_json::to_value(handle.done.recv_timeout(Duration::from_secs(60)).unwrap()).unwrap()
}

fn plan_request() -> Value {
    json!({"id":"held","target":{"fingerprint":{
        "provider":"openai","model":"synthetic-target","dimensions":8
    }}})
}

fn code(error: &EngineError) -> Option<MemoryOpErrorCode> {
    match error {
        EngineError::MemoryOp(error) => Some(error.code),
        _ => None,
    }
}

#[test]
fn checkpoint_rechecks_its_grant_after_creating_the_state_directory() {
    let root = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let host = host(root.path());
    let state = host.state_dir().to_owned();
    crate::store::paths::secure_dir(&state).unwrap();
    crate::store::schema_version::guard_base(&state).unwrap();
    let maintenance = ProcessMaintenance::new(host);
    let revoked = Cancel::never();
    let grant = MaintenanceGrant::for_test(revoked.clone());
    // The fresh store writes its marker when the first put creates the reembed directory.
    let marker = crate::store::durability_probe::Probe::start(&state.join("_schema.json"));
    marker.after_sync("atomic-file", move || revoked.cancel());
    let checkpoint = json!({"id":"fixture","v":1});
    let failed = maintenance.checkpoint_put(&grant, None, &checkpoint, &Cancel::never());
    assert!(
        matches!(failed, Err(EngineError::Cancelled(_))),
        "{failed:?}"
    );
    assert_eq!(marker.counts().get("atomic-file"), Some(&1));
    assert!(!state.join("reembed/migration.json").exists());
    assert!(!state.join("engine-maintenance.jsonl").exists());
    let live = MaintenanceGrant::for_test(Cancel::never());
    let retry = maintenance
        .checkpoint_put(&live, None, &checkpoint, &Cancel::never())
        .unwrap();
    assert!(retry["revision"].is_string());
}

#[test]
fn capture_and_recall_run_during_a_held_apply_and_the_capture_is_carried_over() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let host = host(root);
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    for (run, text) in [
        (
            "source-1",
            "Please remember that the archive project uses green labels.",
        ),
        (
            "source-2",
            "Please remember that the release train leaves on Thursdays.",
        ),
    ] {
        assert!(capture(&engine, run, text)["stored"].as_u64().unwrap() >= 1);
    }
    let hold = root.join("hook");
    fs::create_dir_all(&hold).unwrap();
    let maintenance = Arc::new(ProcessMaintenance::compose(
        host.clone(),
        Some(Seam::FlatEmbedder),
        Some(hold.clone()),
    ));
    let grant = MaintenanceGrant::for_test(Cancel::never());
    let cancel = Cancel::never();
    let planned = maintenance.plan(&grant, plan_request(), &cancel).unwrap();
    // The named writer namespace is the inventoried source; the target lies beside it.
    let tables = planned["plan"]["source"]["tables"].as_array().unwrap();
    assert_eq!(tables.len(), 1, "{planned}");
    assert_eq!(tables[0]["tableId"], "agent/memories");
    let token = planned["confirmation"]["token"]
        .as_str()
        .unwrap()
        .to_owned();

    fs::write(hold.join("hold"), b"").unwrap();
    let worker = {
        let maintenance = maintenance.clone();
        let token = token.clone();
        std::thread::spawn(move || {
            let grant = MaintenanceGrant::for_test(Cancel::never());
            maintenance.apply(&grant, json!({"id":"held","token":token}), &Cancel::never())
        })
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    while !hold.join("held").exists() {
        assert!(
            Instant::now() < deadline,
            "the apply never reached its hook"
        );
        std::thread::sleep(Duration::from_millis(5));
    }

    // One apply/resume per engine: the coordinator's busy refusal, typed on the wire.
    let busy = maintenance
        .resume(&grant, json!({"id":"held","token":token}), &cancel)
        .unwrap_err();
    assert_eq!(code(&busy), Some(MemoryOpErrorCode::LockBusy), "{busy:?}");
    assert_eq!(
        maintenance.status(&grant, "held", &cancel).unwrap()["state"],
        "running"
    );
    // Capture and recall work against the active generation while the batch is held.
    let during = capture(&engine, "during", "Please remember the blue deploy window.");
    assert!(during["stored"].as_u64().unwrap() >= 1, "{during}");
    let recalled = methods::dispatch(
        &engine,
        "engine.recall",
        &json!({"query":{"query":"deploy window","principal":principal(),
            "agent":{"origin":"user","background":false}}}),
        &cancel,
    )
    .unwrap();
    assert!(recalled["blocks"].is_array(), "{recalled}");

    fs::remove_file(hold.join("hold")).unwrap();
    let mut record = worker.join().unwrap().unwrap();
    // Ü78: the capture changed the source. The run goes on and carries it over.
    while record["state"] == "running" {
        record = maintenance
            .resume(&grant, json!({"id":"held","token":token}), &cancel)
            .unwrap();
    }
    assert_eq!(record["state"], "validating", "{record}");
    let validated = maintenance.validate(&grant, "held", &cancel).unwrap();
    assert_eq!(validated["state"], "ready_to_switch", "{validated}");
    assert!(!crate::store::fragment_compactor::paused(
        &root.join("db/current/agent"),
        Instant::now()
    ));
    let texts = |path: &str| {
        let store =
            crate::store::Store::open(&root.join(path), crate::store::OpenMode::ReadOnly, None)
                .unwrap();
        let rows = store
            .scan(&crate::store::RowFilter::default(), 100)
            .unwrap();
        let mut texts: Vec<_> = rows.into_iter().map(|row| row.text).collect();
        texts.sort();
        texts
    };
    let moved = texts("db/generations/generation-held/current/agent");
    assert_eq!(moved, texts("db/current/agent"));
    assert!(
        moved.iter().any(|text| text.contains("blue deploy window")),
        "{moved:?}"
    );
    let audit = fs::read_to_string(root.join("state/engine-maintenance.jsonl")).unwrap();
    assert!(!audit.contains(&token));
    assert!(!audit.contains("deploy window"));
    engine.close(Some(Duration::from_secs(10))).unwrap();
}

/// The cards of one table that a recall could find.
fn open_texts(root: &Path, table: &str) -> Vec<String> {
    use crate::store::{OpenMode, RowFilter, Store};
    let store = Store::open(&root.join("db").join(table), OpenMode::ReadOnly, None).unwrap();
    let rows = store.scan(&RowFilter::default(), 100).unwrap();
    let open = rows.into_iter().filter(|row| row.status != "deleted");
    let mut texts: Vec<_> = open.map(|row| row.text).collect();
    texts.sort();
    texts
}

/// Forget every card of `table` that says this, as its owner would.
fn forget(engine: &ProcessEngine, root: &Path, table: &str, says: &str) {
    use crate::store::{OpenMode, RowFilter, Store};
    let store = Store::open(&root.join("db").join(table), OpenMode::ReadOnly, None).unwrap();
    let rows = store.scan(&RowFilter::default(), 100).unwrap();
    let cards: Vec<_> = rows
        .into_iter()
        .filter(|row| row.text.contains(says))
        .collect();
    assert!(!cards.is_empty(), "{says}");
    for card in cards {
        let request = json!({"id":card.id,"p":principal(),
            "a":{"origin":"user","background":false}});
        let forgotten =
            methods::dispatch(engine, "engine.memory.forget", &request, &Cancel::never());
        assert!(forgotten.is_ok(), "{forgotten:?}");
    }
}

fn recalled(engine: &ProcessEngine, query: &str) -> String {
    let request = json!({"query":{"query":query,"principal":principal(),
        "agent":{"origin":"user","background":false}}});
    methods::dispatch(engine, "engine.recall", &request, &Cancel::never())
        .unwrap()
        .to_string()
}

/// Ü78 and Ü117 with the real capture and forget: during the copy, between the last look and the
/// restart, and after the switch before the way back. Nothing is lost, and nothing comes back.
#[test]
fn what_is_captured_stays_and_what_is_forgotten_stays_away_through_a_switch_and_the_way_back() {
    const OLD: &str = "current/agent";
    const NEW: &str = "generations/generation-held/current/agent";
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let old = host(root);
    let says = |engine: &ProcessEngine, run: &str, fact: &str| {
        let stored = capture(engine, run, &format!("Please remember that {fact}."));
        assert!(stored["stored"].as_u64().unwrap() >= 1, "{stored}");
    };
    let engine = ProcessEngine::new(old.clone(), Some(Seam::FlatEmbedder)).unwrap();
    says(&engine, "one", "the archive uses green labels");
    says(&engine, "two", "the release train leaves on Thursdays");
    says(&engine, "three", "the harbour office closes at noon");
    says(&engine, "four", "the lighthouse has a blue door");

    let hold = root.join("hook");
    fs::create_dir_all(&hold).unwrap();
    let maintenance = Arc::new(ProcessMaintenance::compose(
        old.clone(),
        Some(Seam::FlatEmbedder),
        Some(hold.clone()),
    ));
    let grant = MaintenanceGrant::for_test(Cancel::never());
    let cancel = Cancel::never();
    let planned = maintenance.plan(&grant, plan_request(), &cancel).unwrap();
    let token = planned["confirmation"]["token"].as_str().unwrap();
    let request = json!({"id":"held","token":token});
    fs::write(hold.join("hold"), b"").unwrap();
    let worker = {
        let (maintenance, request) = (maintenance.clone(), request.clone());
        std::thread::spawn(move || {
            let grant = MaintenanceGrant::for_test(Cancel::never());
            maintenance.apply(&grant, request, &Cancel::never())
        })
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    while !hold.join("held").exists() {
        assert!(Instant::now() < deadline, "the batch never came");
        std::thread::sleep(Duration::from_millis(5));
    }
    // During the copy, with the first batch at the provider.
    says(&engine, "during", "the ferry has a new captain");
    forget(&engine, root, OLD, "green labels");
    fs::remove_file(hold.join("hold")).unwrap();
    let mut record = worker.join().unwrap().unwrap();
    while record["state"] == "running" {
        record = maintenance
            .resume(&grant, request.clone(), &cancel)
            .unwrap();
    }
    maintenance.validate(&grant, "held", &cancel).unwrap();
    let selection = maintenance
        .switch_selection(&grant, "held", token, &cancel)
        .unwrap();
    // The Core has the selection, and this process still serves the old generation.
    says(&engine, "late", "the bakery moved to the market");
    forget(&engine, root, OLD, "release train");
    let whole = open_texts(root, OLD);
    engine.close(Some(Duration::from_secs(10))).unwrap();

    let mut config = serde_json::to_value(old.config()).unwrap();
    config["embedding"] = json!({"provider":"openai","model":"synthetic-target",
        "dimensions":8,"apiKeyRef":"RE_FIXTURE_KEY"});
    config["reembedding"] = json!({"activeGeneration":selection["generation"],
        "fingerprintId":selection["fingerprintId"],"dimensions":8});
    let new = Arc::new(FakeHost::new(
        root.join("state"),
        serde_json::from_value(config).unwrap(),
    ));
    new.set_now_ms(1_768_305_700_000);
    new.set_workspace(&"agent".parse().unwrap(), root.join("workspace-agent"));
    let engine = ProcessEngine::new(new.clone(), Some(Seam::FlatEmbedder)).unwrap();
    engine.open(&"agent".parse().unwrap()).unwrap();
    assert_eq!(open_texts(root, NEW), whole);
    for (fact, there) in [
        ("new captain", true),
        ("moved to the market", true),
        ("green labels", false),
        ("release train", false),
    ] {
        assert_eq!(recalled(&engine, fact).contains(fact), there, "{fact}");
    }
    // After the switch, in the new generation only.
    says(&engine, "after", "the choir sings on Sundays");
    forget(&engine, root, NEW, "harbour office");
    let whole = open_texts(root, NEW);
    assert_ne!(open_texts(root, OLD), whole);
    engine.close(Some(Duration::from_secs(10))).unwrap();
    let next = ProcessMaintenance::compose(new, Some(Seam::FlatEmbedder), None);
    let moved = next.status(&grant, "held", &cancel).unwrap();
    assert_eq!(moved["state"], "completed", "{moved}");

    // The former selection is configured again.
    let engine = ProcessEngine::new(old, Some(Seam::FlatEmbedder)).unwrap();
    engine.open(&"agent".parse().unwrap()).unwrap();
    assert_eq!(open_texts(root, OLD), whole);
    for (fact, there) in [
        ("sings on Sundays", true),
        ("blue door", true),
        ("harbour office", false),
        ("green labels", false),
    ] {
        assert_eq!(recalled(&engine, fact).contains(fact), there, "{fact}");
    }
    engine.close(Some(Duration::from_secs(10))).unwrap();
    let back = maintenance.status(&grant, "held", &cancel).unwrap();
    assert_eq!(back["state"], "rolled_back", "{back}");
}

/// The store base names the active namespace itself, so the generations lie beside it. They are made
/// where the start looks for them.
#[test]
fn a_generation_beside_a_store_base_that_is_a_namespace_is_found_by_the_next_start() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let mut config = serde_json::to_value(host(root).config()).unwrap();
    config["baseDbPath"] = json!(root.join("db/current"));
    let start = |config: &Value| {
        let config = serde_json::from_value(config.clone()).unwrap();
        let host = Arc::new(FakeHost::new(root.join("state"), config));
        host.set_now_ms(1_768_305_600_000);
        host.set_workspace(&"agent".parse().unwrap(), root.join("workspace-agent"));
        let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
        (host, engine)
    };
    let (host, engine) = start(&config);
    let stored = capture(&engine, "one", "Please remember the green labels.");
    assert!(stored["stored"].as_u64().unwrap() >= 1, "{stored}");
    let maintenance = ProcessMaintenance::compose(host, Some(Seam::FlatEmbedder), None);
    let grant = MaintenanceGrant::for_test(Cancel::never());
    let cancel = Cancel::never();
    let planned = maintenance.plan(&grant, plan_request(), &cancel).unwrap();
    let token = planned["confirmation"]["token"].as_str().unwrap();
    let request = json!({"id":"held","token":token});
    let mut record = maintenance.apply(&grant, request.clone(), &cancel).unwrap();
    while record["state"] == "running" {
        record = maintenance
            .resume(&grant, request.clone(), &cancel)
            .unwrap();
    }
    maintenance.validate(&grant, "held", &cancel).unwrap();
    let selection = maintenance
        .switch_selection(&grant, "held", token, &cancel)
        .unwrap();
    let whole = open_texts(root, "current/agent");
    engine.close(Some(Duration::from_secs(10))).unwrap();
    config["embedding"] = json!({"provider":"openai","model":"synthetic-target",
        "dimensions":8,"apiKeyRef":"RE_FIXTURE_KEY"});
    config["reembedding"] = json!({"activeGeneration":selection["generation"],
        "fingerprintId":selection["fingerprintId"],"dimensions":8});
    let (_, engine) = start(&config);
    engine.open(&"agent".parse().unwrap()).unwrap();
    assert_eq!(
        open_texts(root, "generations/generation-held/current/agent"),
        whole
    );
    assert!(recalled(&engine, "labels").contains("green labels"));
    engine.close(Some(Duration::from_secs(10))).unwrap();
}

#[test]
fn person_bound_reembedding_ports_stay_fail_closed() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let engine = ProcessEngine::new(host(scratch.path()), Some(Seam::FlatEmbedder)).unwrap();
    let person: Principal = serde_json::from_value(principal()).unwrap();
    let agent: AgentContext =
        serde_json::from_value(json!({"origin":"user","background":false})).unwrap();
    let ops = engine.admin().reembedding();
    for result in [
        ops.plan(&person, &agent),
        ops.apply(&person, &agent),
        ops.resume(&person, &agent),
        ops.validate(&person, &agent),
        ops.status(&person, &agent),
        ops.rollback(&person, &agent),
        ops.switch(&person, &agent),
    ] {
        assert!(
            matches!(result, Err(EngineError::NotAvailable { .. })),
            "{result:?}"
        );
    }
}

#[test]
fn without_a_store_base_reembedding_stays_composition_pending() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let host = Arc::new(FakeHost::new(
        scratch.path().join("state"),
        serde_json::from_value(json!({})).unwrap(),
    ));
    let maintenance = ProcessMaintenance::new(host);
    let grant = MaintenanceGrant::for_test(Cancel::never());
    let error = maintenance
        .status(&grant, "any", &Cancel::never())
        .unwrap_err();
    assert!(
        matches!(&error, EngineError::NotAvailable { reason } if reason == "composition-pending"),
        "{error:?}"
    );
    assert!(!scratch.path().join("state").exists());
}

#[test]
fn a_revoked_grant_admits_no_method_and_audits_nothing() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let maintenance = ProcessMaintenance::compose(host(root), Some(Seam::FlatEmbedder), None);
    let link = Cancel::never();
    let grant = MaintenanceGrant::for_test(link.clone());
    link.cancel();
    let cancel = Cancel::never();
    let request = json!({"id":"revoked","token":"no-proof"});
    for result in [
        maintenance.plan(&grant, plan_request(), &cancel),
        maintenance.apply(&grant, request.clone(), &cancel),
        maintenance.resume(&grant, request, &cancel),
        maintenance.status(&grant, "revoked", &cancel),
        maintenance.validate(&grant, "revoked", &cancel),
    ] {
        assert!(
            matches!(result, Err(EngineError::Cancelled(_))),
            "{result:?}"
        );
    }
    assert!(!root.join("state/engine-maintenance.jsonl").exists());
    assert!(!root.join("db/control/reembedding-state.json").exists());
}

#[test]
fn an_incomplete_apply_request_is_audited_and_refused_by_the_library() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let maintenance = ProcessMaintenance::compose(host(root), Some(Seam::FlatEmbedder), None);
    let grant = MaintenanceGrant::for_test(Cancel::never());
    let cancel = Cancel::never();
    for request in [json!({}), json!({"id":"incomplete"}), json!({"token":"x"})] {
        assert!(maintenance.apply(&grant, request, &cancel).is_err());
    }
    let audit = fs::read_to_string(root.join("state/engine-maintenance.jsonl")).unwrap();
    let entries: Vec<Value> = audit
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(entries.len(), 3, "{audit}");
    assert_eq!(entries[0]["target"], json!({"invalid":true}));
    assert_eq!(entries[1]["target"], json!({"id":"incomplete"}));
    assert_eq!(entries[2]["target"], json!({"invalid":true}));
    assert!(entries
        .iter()
        .all(|entry| entry["method"] == "engine.admin.reembedding.apply"));
}

#[test]
fn planning_the_active_vector_space_answers_the_pins_unchanged_fingerprint_text() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let host = host(root);
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    assert!(
        capture(&engine, "source", "Please remember the green labels.")["stored"]
            .as_u64()
            .unwrap()
            >= 1
    );
    let maintenance = ProcessMaintenance::compose(host, Some(Seam::FlatEmbedder), None);
    let grant = MaintenanceGrant::for_test(Cancel::never());
    let cancel = Cancel::never();
    let planned = maintenance.plan(&grant, plan_request(), &cancel).unwrap();
    let source = planned["plan"]["source"]["fingerprint"].clone();
    let same = maintenance
        .plan(
            &grant,
            json!({"id":"same","target":{"fingerprint":source}}),
            &cancel,
        )
        .unwrap_err();
    assert!(
        matches!(&same, EngineError::Invalid { field, message }
            if field == "engine.reembedding"
                && message == "reembedding plan does not change the embedding fingerprint"),
        "{same:?}"
    );
    engine.close(Some(Duration::from_secs(10))).unwrap();
}

#[test]
fn a_due_compaction_waits_for_a_running_migration_and_catches_up_after_it() {
    use crate::store::{
        fragment_compactor::{self, CompactionSettings, CompactorCore},
        OpenMode, RowFilter, Store, StorePool,
    };
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let host = host(root);
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    assert!(
        capture(&engine, "source", "Please remember the green labels.")["stored"]
            .as_u64()
            .unwrap()
            >= 1
    );
    // Eight single-row writes: enough fragments for a due compaction of the active table.
    let table = root.join("db/current/agent");
    let store = Store::open(&table, OpenMode::ReadWrite, None).unwrap();
    let prototype = store.scan(&RowFilter::default(), 1).unwrap().remove(0);
    for index in 0..8 {
        let mut row = prototype.clone();
        row.id = format!("40000000-0000-4000-8000-{index:012}");
        row.text = format!("Synthetic fragment row {index}");
        store.upsert(&[row]).unwrap();
    }
    drop(store);
    // The production tables and check, as the compactor's worker runs them.
    let pool =
        Arc::new(StorePool::open(&root.join("db/current"), OpenMode::ReadWrite, None, 4).unwrap());
    let tables = fragment_compactor::pool_tables_for_test(pool);
    let settings = CompactionSettings {
        fragment_threshold: 8,
        ..CompactionSettings::default()
    };
    let core = std::sync::Mutex::new(CompactorCore::new(settings, 24.0));
    let check = || fragment_compactor::check(&core, tables.as_ref(), "agent", &Cancel::never()).0;

    let maintenance = ProcessMaintenance::compose(host, Some(Seam::FlatEmbedder), None);
    let grant = MaintenanceGrant::for_test(Cancel::never());
    let cancel = Cancel::never();
    let planned = maintenance.plan(&grant, plan_request(), &cancel).unwrap();
    let token = planned["confirmation"]["token"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut record = maintenance
        .apply(&grant, json!({"id":"held","token":token}), &cancel)
        .unwrap();
    assert_eq!(record["state"], "running", "{record}");
    // Due, but the run reads this table: skipped as busy, nothing optimized.
    assert!(fragment_compactor::paused(&table, Instant::now()));
    let skipped = check();
    assert_eq!(skipped.action, "skipped", "{skipped:?}");
    assert_eq!(skipped.reason.as_deref(), Some("busy"));
    while record["state"] == "running" {
        record = maintenance
            .resume(&grant, json!({"id":"held","token":token}), &cancel)
            .unwrap();
    }
    assert_eq!(record["state"], "validating", "{record}");
    // The source never moved: the run ends without a conflict.
    let validated = maintenance.validate(&grant, "held", &cancel).unwrap();
    assert_eq!(validated["state"], "ready_to_switch", "{validated}");
    // The pause ended with validate; the next due check compacts.
    assert!(!fragment_compactor::paused(&table, Instant::now()));
    let compacted = check();
    assert_eq!(compacted.action, "compacted", "{compacted:?}");
    engine.close(Some(Duration::from_secs(10))).unwrap();
}

#[test]
fn a_refused_step_does_not_end_the_admitted_migrations_pause() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let host = host(root);
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    for run in ["one", "two", "three", "four", "five"] {
        capture(
            &engine,
            run,
            &format!("Please remember fact {run} of the archive."),
        );
    }
    let maintenance = ProcessMaintenance::compose(host, Some(Seam::FlatEmbedder), None);
    let grant = MaintenanceGrant::for_test(Cancel::never());
    let cancel = Cancel::never();
    let planned = maintenance.plan(&grant, plan_request(), &cancel).unwrap();
    let token = planned["confirmation"]["token"]
        .as_str()
        .unwrap()
        .to_owned();
    let applied = maintenance
        .apply(&grant, json!({"id":"held","token":token}), &cancel)
        .unwrap();
    assert!(
        applied["state"] == "running" || applied["state"] == "validating",
        "{applied}"
    );
    let table = root.join("db/current/agent");
    assert!(crate::store::fragment_compactor::paused(
        &table,
        Instant::now()
    ));
    // Neither an unrelated migration nor a caller with an invalid proof owns this pause.
    assert!(maintenance.validate(&grant, "unknown", &cancel).is_err());
    assert!(maintenance
        .resume(
            &grant,
            json!({"id":"held","token":"not-this-proof"}),
            &cancel
        )
        .is_err());
    assert!(crate::store::fragment_compactor::paused(
        &table,
        Instant::now()
    ));
    engine.close(Some(Duration::from_secs(10))).unwrap();
}
