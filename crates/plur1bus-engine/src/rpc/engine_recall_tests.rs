//! Exercise normal recall through real process dispatch, Lance stores and the mood store.
#![allow(clippy::unwrap_used, reason = "isolated fixture errors are fatal")]

use super::*;
use crate::{
    contract::testing::FakeHost,
    rpc::methods,
    store::{OpenMode, RowFilter, Store},
};
use std::{fs, path::Path};

fn params(query: &str, origin: &str) -> Value {
    json!({"query": {"query":query,
        "principal":{"agentId":"agent","workspace":"workspace:v1:fixture","channel":"cli",
            "accountId":"fixture","chat":{"id":"fixture","kind":"direct"},"trust":"inferred"},
        "agent":{"origin":origin,"background":false}}, "options":{"reranker":"off"}})
}

fn host(root: &Path, temporal: bool) -> Arc<FakeHost> {
    host_with(root, &json!({"temporalContext":{"enabled":temporal}}))
}

fn host_with(root: &Path, extra: &Value) -> Arc<FakeHost> {
    let mut config = json!({
        "baseDbPath":root.join("db"),
        "neo":{"enabled":false},
        "namespaces":{"activeWriteNamespace":"current"}
    });
    for (key, value) in extra.as_object().unwrap() {
        config[key] = value.clone();
    }
    let host = Arc::new(FakeHost::new(
        root.join("state"),
        serde_json::from_value(config).unwrap(),
    ));
    // 2026-01-13T12:00:00Z, the parity clock.
    host.set_now_ms(1_768_305_600_000);
    let workspace = root.join("workspace");
    fs::create_dir(&workspace).unwrap();
    host.set_workspace(&"agent".parse().unwrap(), workspace);
    host
}

fn seeded(root: &Path, engine: &ProcessEngine) -> (Arc<Store>, MemoryRow) {
    let identity = engine.embedding().identities().remove(0);
    let vector = engine
        .embedding()
        .embed(
            &["synthetic project archive".into()],
            EmbedKind::Query,
            &identity,
            &Cancel::never(),
        )
        .unwrap()
        .remove(0);
    seeded_with(root, engine, vector)
}

fn seeded_with(root: &Path, engine: &ProcessEngine, vector: Vec<f32>) -> (Arc<Store>, MemoryRow) {
    let space = engine.embedding().identities().remove(0).space.unwrap();
    let width = space.dimension.as_u64().unwrap() as usize;
    let store = Arc::new(Store::create(&root.join("db/current/agent"), &space, width).unwrap());
    let mut row = adopt_tests::row(vector);
    row.category = "decision".into();
    row.text = "The synthetic project archive keeps one fixture decision.".into();
    store.upsert(std::slice::from_ref(&row)).unwrap();
    (store, row)
}

fn recall(engine: &ProcessEngine, params: &Value) -> Value {
    methods::dispatch(engine, "engine.recall", params, &Cancel::never()).unwrap()
}

fn block<'a>(value: &'a Value, name: &str) -> &'a Value {
    value["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|block| block["name"] == name)
        .unwrap()
}

#[test]
fn normal_recall_renders_the_selected_memory_and_records_mood_through_the_process() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let host = host(root, false);
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    let (store, row) = seeded(root, &engine);
    let before = serde_json::to_value(store.get(&row.id).unwrap()).unwrap();

    let result = recall(&engine, &params("synthetic project archive", "user"));
    let names = result["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|block| block["name"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        ["neo", "start", "memories", "time", "temporal", "reminder"],
        "{result}"
    );
    assert_eq!(result["degraded"], Value::Null, "{result}");
    assert_eq!(result["capChars"], json!(17000));
    assert_eq!(result["deferrals"], json!([]));
    // The pinned Node recall never returns its internal decision trace.
    assert!(result.get("trace").is_none());
    let memories = block(&result, "memories")["text"].as_str().unwrap();
    assert!(
        memories.contains(&format!("id=\"{}\"", row.id)),
        "{memories}"
    );
    assert!(memories.contains("<relevant-memories untrusted=\"true\""));
    assert_eq!(
        block(&result, "time")["text"],
        "<time-context>\nFirst activity. Current time: 2026-01-13 13:00 Europe/Zurich (UTC 2026-01-13 12:00).\n</time-context>"
    );
    assert_eq!(block(&result, "temporal")["text"], "");
    // Recall reads rows; it does not rewrite them.
    assert_eq!(
        serde_json::to_value(store.get(&row.id).unwrap()).unwrap(),
        before
    );
    // The bound mood store persists the turn's emotion in the caller's workspace.
    assert!(root.join("workspace/.emotional-state.json").is_file());
    let events = host.events();
    assert!(events
        .iter()
        .any(|(name, payload)| name == "recall.completed"
            && payload["agentId"] == "agent"
            && payload["degraded"].is_null()));
    // Recall is served and every status source is composed (RE-D157).
    assert!(engine.status().ready);
    // Counter-case: a schema marker the store refuses makes every store open fail (RE-D160).
    let marker = root.join("db/_schema.json");
    let kept = fs::read(&marker).ok();
    fs::write(&marker, br#"{"schemaVersion":"2"}"#).unwrap();
    let degraded = engine.status().degraded.unwrap();
    assert!(!engine.status().ready);
    assert_eq!(
        (degraded.reason.as_str(), degraded.capability.as_str()),
        ("schema-unsupported", "store")
    );
    match kept {
        Some(bytes) => fs::write(&marker, bytes).unwrap(),
        None => fs::remove_file(&marker).unwrap(),
    }
    assert!(engine.status().ready);
    // A1 counts exactly the rendered card.
    let stats = crate::store::recall_stats::RecallStats::new(&root.join("db"))
        .unwrap()
        .read("agent", None, &Cancel::never())
        .unwrap();
    assert_eq!(
        stats
            .iter()
            .map(|counter| (counter.id.as_str(), counter.recalls))
            .collect::<Vec<_>>(),
        [(row.id.as_str(), 1)]
    );
}

#[test]
fn the_temporal_block_follows_configuration() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let engine = ProcessEngine::new(host(root, true), Some(Seam::FlatEmbedder)).unwrap();
    seeded(root, &engine);
    let result = recall(&engine, &params("synthetic project archive", "user"));
    let temporal = block(&result, "temporal")["text"].as_str().unwrap();
    assert!(temporal.starts_with("<temporal-context>\nCurrent local time: "));
    assert!(temporal.contains("Previous user-visible turn: none\nGap bucket: new_session"));
}

#[test]
fn disabled_workspace_internal_turns_and_short_prompts_answer_empty_without_store_work() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let host = host(root, false);
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    for params in [
        params("synthetic project archive", "system"),
        params("hey", "user"),
    ] {
        let result = recall(&engine, &params);
        assert_eq!(result["blocks"], json!([]));
        assert_eq!(result["degraded"], Value::Null);
    }
    assert!(!root.join("db").exists());
    assert!(!root.join("workspace/.emotional-state.json").exists());

    let context = crate::context::RequestContext::build(
        &serde_json::from_value(params("x", "user")["query"]["principal"].clone()).unwrap(),
        &serde_json::from_value(params("x", "user")["query"]["agent"].clone()).unwrap(),
        host.as_ref(),
    )
    .unwrap();
    crate::ops::workspace_policy::PolicyStore::new(&root.join("db"))
        .unwrap()
        .set(
            &json!({"agentId":"agent","workspaceIdentity":context.workspace_key,
            "expectedRevision":0,"enabled":false,"actorId":"system"}),
            10_000,
        )
        .unwrap();
    // A corrupt private root would fail any lease. The policy must decide first.
    fs::write(root.join("db/current"), "not a directory").unwrap();
    let announced = host.events().len();
    let result = recall(&engine, &params("synthetic project archive", "user"));
    assert_eq!(result["blocks"], json!([]));
    assert_eq!(result["degraded"], Value::Null);
    assert!(!root.join("workspace/.emotional-state.json").exists());
    // The pin returns before its scheduler: a disabled workspace announces nothing.
    assert_eq!(host.events().len(), announced);
}

#[test]
fn cancelled_and_closed_normal_recall_never_reads_or_writes() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let host = host(root, false);
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    seeded(root, &engine);
    let cancelled = Cancel::never();
    cancelled.cancel();
    let result = methods::dispatch(
        &engine,
        "engine.recall",
        &params("synthetic project archive", "user"),
        &cancelled,
    )
    .unwrap();
    assert_eq!(result["degraded"]["reason"], "aborted");
    assert_eq!(result["blocks"], json!([]));
    assert!(!root.join("workspace/.emotional-state.json").exists());
    // The pin's entry abort announces only the degradation, and nothing is counted.
    let names = host
        .events()
        .into_iter()
        .map(|(name, _)| name)
        .collect::<Vec<_>>();
    assert_eq!(names, ["recall.degraded"]);
    assert!(!root.join("db/_recall-stats").exists());
    engine.close(None).unwrap();
    let error = methods::dispatch(
        &engine,
        "engine.recall",
        &params("synthetic project archive", "user"),
        &Cancel::never(),
    )
    .unwrap_err();
    assert_eq!((error.error, error.reason), ("E_NOT_AVAILABLE", "closed"));
}

fn params_for(agent: &str, query: &str) -> Value {
    let mut params = params(query, "user");
    params["query"]["principal"]["agentId"] = json!(agent);
    params
}

fn memories(result: &Value) -> String {
    block(result, "memories")["text"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// RE-D230: the reply waits for the durable mood commit of its turn. Whenever a recall has
/// returned, the state file on disk is the one of that turn, the display companion is
/// there, and no temporary sibling of an unfinished replacement is left.
#[test]
fn a_returned_recall_has_committed_the_mood_of_its_turn() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let host = host(root, false);
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    seeded(root, &engine);
    let workspace = root.join("workspace");
    for turn in 0..12_i64 {
        let now = 1_768_305_600_000 + turn * 60_000;
        host.set_now_ms(now);
        let result = recall(&engine, &params("synthetic project archive", "user"));
        assert_eq!(result["degraded"], Value::Null, "{result}");
        let state: Value =
            serde_json::from_slice(&fs::read(workspace.join(".emotional-state.json")).unwrap())
                .unwrap();
        assert_eq!(state["ts"], json!(now), "turn {turn}");
        assert!(workspace.join(".current-mood.txt").is_file());
        let unfinished = fs::read_dir(&workspace)
            .unwrap()
            .filter_map(|entry| entry.unwrap().file_name().into_string().ok())
            .filter(|name| name.ends_with(".tmp"))
            .collect::<Vec<_>>();
        assert!(unfinished.is_empty(), "turn {turn}: {unfinished:?}");
    }
}

#[test]
fn a_foreign_or_corrupt_mood_file_is_neither_used_nor_overwritten() {
    for contents in [
        "not json".to_owned(),
        json!({"agentId":"other","ownership":{"version":1},"state":{"current":{}}}).to_string(),
    ] {
        let scratch =
            tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let root = scratch.path();
        let host = host(root, false);
        let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
        let (_, row) = seeded(root, &engine);
        let file = root.join("workspace/.emotional-state.json");
        fs::write(&file, &contents).unwrap();
        let result = recall(&engine, &params("synthetic project archive", "user"));
        assert_eq!(result["degraded"], Value::Null);
        let text = memories(&result);
        assert!(text.contains(&row.id), "{text}");
        // No mood, so no style directive; the file stays exactly as it was.
        assert!(!text.contains("Schreibe"), "{text}");
        assert_eq!(fs::read_to_string(&file).unwrap(), contents);
        assert!(!root.join("workspace/.current-mood.txt").exists());
    }
}

#[test]
fn rows_of_other_agents_owners_and_workspaces_are_never_rendered() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let host = host(root, false);
    let second = root.join("second");
    fs::create_dir(&second).unwrap();
    host.set_workspace(&"agent2".parse().unwrap(), second);
    let engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
    let (store, visible) = seeded(root, &engine);
    let derive = |id: &str, edit: &dyn Fn(&mut MemoryRow)| {
        let mut row = visible.clone();
        row.id = id.into();
        edit(&mut row);
        row
    };
    let other_agent = derive("22222222-2222-4222-8222-222222222222", &|row| {
        row.agent_id = "agent2".into();
    });
    let other_owner = derive("33333333-3333-4333-8333-333333333333", &|row| {
        row.scope = "user".into();
        row.owner_user_id = format!("user:v1:{}", "c".repeat(64));
    });
    let other_workspace = derive("44444444-4444-4444-8444-444444444444", &|row| {
        row.scope = "workspace".into();
        row.workspace_key = format!("workspace:v1:{}", "d".repeat(64));
    });
    store
        .upsert(&[
            other_agent.clone(),
            other_owner.clone(),
            other_workspace.clone(),
        ])
        .unwrap();
    let text = memories(&recall(
        &engine,
        &params("synthetic project archive", "user"),
    ));
    assert!(text.contains(&visible.id), "{text}");
    for hidden in [&other_agent, &other_owner, &other_workspace] {
        assert!(!text.contains(&hidden.id), "{text}");
    }

    // A second agent of the same caller reads its own writer table only, and still
    // never sees a row that table holds for the first agent.
    let space = engine.embedding().identities().remove(0).space.unwrap();
    let width = space.dimension.as_u64().unwrap() as usize;
    let foreign = Store::create(&root.join("db/current/agent2"), &space, width).unwrap();
    let planted = derive("55555555-5555-4555-8555-555555555555", &|_| {});
    foreign.upsert(std::slice::from_ref(&planted)).unwrap();
    let result = recall(&engine, &params_for("agent2", "synthetic project archive"));
    let text = memories(&result);
    for hidden in [&visible, &planted, &other_agent] {
        assert!(!text.contains(&hidden.id), "{text}");
    }
}

#[test]
fn a_forgotten_card_is_not_rendered() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let host = host(root, false);
    let engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
    let (_, row) = seeded(root, &engine);
    let query = params("synthetic project archive", "user");
    assert!(memories(&recall(&engine, &query)).contains(&row.id));
    let forget = json!({"id":row.id,"p":query["query"]["principal"],"a":query["query"]["agent"]});
    methods::dispatch(&engine, "engine.memory.forget", &forget, &Cancel::never()).unwrap();
    let result = recall(&engine, &query);
    assert_eq!(result["degraded"], Value::Null);
    assert!(!memories(&result).contains(&row.id));
}

#[test]
fn a_clipped_memories_block_announces_its_deferral() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let host = host_with(root, &json!({"recall":{"memoriesMaxChars":200}}));
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    seeded(root, &engine);
    let result = recall(&engine, &params("synthetic project archive", "user"));
    let deferral = result["deferrals"][0].clone();
    assert_eq!(deferral["kind"], "clipped", "{result}");
    assert_eq!(deferral["reason"], "memories-cap");
    let clipped = host
        .events()
        .into_iter()
        .filter(|(name, _)| name == "recall.block-clipped")
        .map(|(_, payload)| payload)
        .collect::<Vec<_>>();
    let mut expected = deferral.as_object().unwrap().clone();
    expected.insert("agentId".into(), json!("agent"));
    assert_eq!(clipped, [Value::Object(expected)]);
}

#[test]
fn store_and_neo_failures_after_admission_degrade_with_events() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let host = host(root, false);
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    let (_, row) = seeded(root, &engine);
    // A Neo state root that is not a directory is a failed source, not an absent one.
    fs::write(root.join("db/_neo"), "not a directory").unwrap();
    let result = recall(&engine, &params("synthetic project archive", "user"));
    assert_eq!(
        result["degraded"],
        json!({"reason":"error","capability":"recall","detail":"recall failed"})
    );
    assert_eq!(result["blocks"], json!([]));
    assert!(!result.to_string().contains(&row.id));
    let names = host
        .events()
        .into_iter()
        .map(|(name, _)| name)
        .collect::<Vec<_>>();
    assert_eq!(names, ["recall.degraded", "recall.completed"]);
}

fn phases(result: &Value) -> Vec<String> {
    result["timing"]["namespacePhases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|phase| phase["phase"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn an_empty_table_is_refined_and_answers_without_memories() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let engine = ProcessEngine::new(host(root, false), Some(Seam::FlatEmbedder)).unwrap();
    let space = engine.embedding().identities().remove(0).space.unwrap();
    let width = space.dimension.as_u64().unwrap() as usize;
    Store::create(&root.join("db/current/agent"), &space, width).unwrap();
    let result = recall(&engine, &params("synthetic project archive", "user"));
    assert_eq!(result["degraded"], Value::Null, "{result}");
    assert!(!memories(&result).contains("<memory-record"));
    assert!(phases(&result).contains(&"query_refinement".to_owned()));
}

#[test]
fn a_weak_original_query_finds_the_card_through_the_refined_query() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    // Unit hash vectors score at least 0.2; this floor makes the unrelated original miss.
    let host = host_with(root, &json!({"autoRecallMinScore":0.5}));
    let engine = ProcessEngine::new(host, Some(Seam::HashEmbedder)).unwrap();
    let query = "Wie konfiguriere ich den Docker?";
    let refined = crate::recall::query_refiner::refine_query(query, None);
    assert_eq!(refined, "konfiguriere Docker Container");
    let identity = engine.embedding().identities().remove(0);
    let vector = |text: &str| {
        engine
            .embedding()
            .embed(
                &[text.into()],
                EmbedKind::Query,
                &identity,
                &Cancel::never(),
            )
            .unwrap()
            .remove(0)
    };
    let original = vector(query);
    let target = vector(&refined);
    let distance: f32 = original
        .iter()
        .zip(&target)
        .map(|(left, right)| (left - right).powi(2))
        .sum();
    assert!(1.0 / (1.0 + f64::from(distance)) < 0.5);
    let (_, row) = seeded_with(root, &engine, target);
    let result = recall(&engine, &params(query, "user"));
    assert_eq!(result["degraded"], Value::Null, "{result}");
    assert!(memories(&result).contains(&row.id), "{result}");

    // With refinement disabled the same request finds nothing.
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let host = host_with(
        root,
        &json!({"autoRecallMinScore":0.5,"recall":{"queryRefinement":{"enabled":false}}}),
    );
    let engine = ProcessEngine::new(host, Some(Seam::HashEmbedder)).unwrap();
    let (_, row) = seeded_with(root, &engine, vector(&refined));
    let result = recall(&engine, &params(query, "user"));
    assert!(!memories(&result).contains(&row.id), "{result}");
}

#[test]
fn a_german_prompt_renders_the_german_time_block() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let engine = ProcessEngine::new(host(root, false), Some(Seam::FlatEmbedder)).unwrap();
    seeded(root, &engine);
    let result = recall(&engine, &params("Wie geht es dir mit dem Archiv?", "user"));
    assert_eq!(
        block(&result, "time")["text"],
        "<time-context>\nErste Aktivität. Aktuelle Zeit: 2026-01-13 13:00 Europe/Zurich (UTC 2026-01-13 12:00).\n</time-context>"
    );
}

fn legacy_host(root: &Path, extra: &Value) -> Arc<FakeHost> {
    let mut config = json!({"namespaces":{"activeWriteNamespace":"current",
        "legacyReadOnlyNamespaces":["legacy"],"crossNamespaceRecall":true}});
    for (key, value) in extra.as_object().unwrap() {
        config[key] = value.clone();
    }
    host_with(root, &config)
}

fn legacy_copy(root: &Path, engine: &ProcessEngine, rows: &[MemoryRow]) {
    let space = engine.embedding().identities().remove(0).space.unwrap();
    let width = space.dimension.as_u64().unwrap() as usize;
    let legacy = Store::create(&root.join("db/legacy/agent"), &space, width).unwrap();
    legacy.upsert(rows).unwrap();
}

fn forget(engine: &ProcessEngine, id: &str) {
    let query = params("x", "user");
    let request = json!({"id":id,"p":query["query"]["principal"],"a":query["query"]["agent"]});
    methods::dispatch(engine, "engine.memory.forget", &request, &Cancel::never()).unwrap();
}

#[test]
fn a_forgotten_card_never_returns_through_a_legacy_copy() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let engine =
        ProcessEngine::new(legacy_host(root, &json!({})), Some(Seam::FlatEmbedder)).unwrap();
    let (_, row) = seeded(root, &engine);
    // A different, never forgotten legacy card stays visible.
    let mut kept = row.clone();
    kept.id = "66666666-6666-4666-8666-666666666666".into();
    kept.text = "A legacy card that was never forgotten.".into();
    legacy_copy(root, &engine, &[row.clone(), kept.clone()]);
    forget(&engine, &row.id);
    let result = recall(&engine, &params("synthetic project archive", "user"));
    assert_eq!(result["degraded"], Value::Null, "{result}");
    let text = memories(&result);
    assert!(!text.contains(&row.id), "{text}");
    assert!(text.contains(&kept.id), "{text}");
    // A1 never counts the masked card.
    let stats = crate::store::recall_stats::RecallStats::new(&root.join("db"))
        .unwrap()
        .read("agent", None, &Cancel::never())
        .unwrap();
    assert!(stats.iter().all(|counter| counter.id != row.id));
}

#[test]
fn the_refined_search_never_finds_a_forgotten_legacy_copy() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let host = legacy_host(root, &json!({"autoRecallMinScore":0.5}));
    let engine = ProcessEngine::new(host, Some(Seam::HashEmbedder)).unwrap();
    let query = "Wie konfiguriere ich den Docker?";
    let refined = crate::recall::query_refiner::refine_query(query, None);
    let identity = engine.embedding().identities().remove(0);
    let target = engine
        .embedding()
        .embed(&[refined], EmbedKind::Query, &identity, &Cancel::never())
        .unwrap()
        .remove(0);
    let (_, row) = seeded_with(root, &engine, target);
    legacy_copy(root, &engine, std::slice::from_ref(&row));
    assert!(memories(&recall(&engine, &params(query, "user"))).contains(&row.id));
    forget(&engine, &row.id);
    let result = recall(&engine, &params(query, "user"));
    assert_eq!(result["degraded"], Value::Null, "{result}");
    assert!(!memories(&result).contains(&row.id), "{result}");
}

#[test]
fn an_unreadable_registry_answers_degraded_without_data() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let host = host(root, false);
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    let (_, row) = seeded(root, &engine);
    // The startup tombstone gate has run; the registry becomes unreadable afterwards.
    assert!(memories(&recall(
        &engine,
        &params("synthetic project archive", "user")
    ))
    .contains(&row.id));
    let registry =
        crate::store::tombstone::TombstoneRegistry::new(&root.join("db"), "agent").unwrap();
    fs::create_dir_all(registry.path()).unwrap();
    let result = recall(&engine, &params("synthetic project archive", "user"));
    assert_eq!(
        result["degraded"],
        json!({"reason":"error","capability":"recall","detail":"recall failed"})
    );
    assert_eq!(result["blocks"], json!([]));
    assert!(!result.to_string().contains(&row.id));
}

fn record_flat_reranker(engine: &mut ProcessEngine) -> Arc<Mutex<Vec<String>>> {
    use crate::embedding::{RerankError, Reranker};

    struct Recorder(Arc<Mutex<Vec<String>>>);
    impl Reranker for Recorder {
        fn empty_result_is_valid(&self) -> bool {
            false
        }
        fn rerank(
            &self,
            _: &str,
            docs: &[String],
            _: usize,
            _: &Cancel,
        ) -> Result<Vec<RerankHit>, RerankError> {
            self.0.lock().unwrap().extend_from_slice(docs);
            Ok(vec![RerankHit {
                index: 0.into(),
                score: 1.into(),
            }])
        }
    }
    let identity = engine.embedding().identities().remove(0);
    let space = identity.space.clone().unwrap();
    let width = space.dimension.as_u64().unwrap() as usize;
    let seen = Arc::new(Mutex::new(Vec::new()));
    engine.embedding = Arc::new(
        Service::new(
            Seam::FlatEmbedder.embedder(width, &space).unwrap(),
            Some(Box::new(Recorder(seen.clone()))),
            identity,
            None,
            ServiceOptions::default(),
        )
        .unwrap(),
    );
    seen
}

#[test]
fn warm_reranking_never_receives_a_forgotten_legacy_copy() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let mut engine =
        ProcessEngine::new(legacy_host(root, &json!({})), Some(Seam::FlatEmbedder)).unwrap();
    let (_, row) = seeded(root, &engine);
    let mut kept = row.clone();
    kept.id = "66666666-6666-4666-8666-666666666666".into();
    kept.text = "A legacy card that was never forgotten.".into();
    let mut second = kept.clone();
    second.id = "77777777-7777-4777-8777-777777777777".into();
    second.text = "A second live legacy card.".into();
    legacy_copy(root, &engine, &[row.clone(), kept.clone(), second]);
    forget(&engine, &row.id);
    let seen = record_flat_reranker(&mut engine);
    let mut warm = params("synthetic project archive", "user");
    warm["query"]["warmOnly"] = json!(true);
    warm["options"]["reranker"] = json!("on");
    let reply = recall(&engine, &warm);
    assert_eq!(reply["degraded"], Value::Null, "{reply}");
    let seen = seen.lock().unwrap().clone();
    assert!(seen.contains(&kept.text), "{seen:?}");
    assert!(!seen.contains(&row.text), "{seen:?}");
}

fn stats(root: &Path) -> Vec<(String, i64)> {
    crate::store::recall_stats::RecallStats::new(&root.join("db"))
        .unwrap()
        .read("agent", None, &Cancel::never())
        .unwrap()
        .into_iter()
        .map(|counter| (counter.id, counter.recalls))
        .collect()
}

#[test]
fn an_unreadable_registry_on_the_refined_search_degrades_and_counts_nothing() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let host = host_with(root, &json!({"autoRecallMinScore":0.5}));
    let engine = ProcessEngine::new(host.clone(), Some(Seam::HashEmbedder)).unwrap();
    let query = "Wie konfiguriere ich den Docker?";
    let refined = crate::recall::query_refiner::refine_query(query, None);
    let identity = engine.embedding().identities().remove(0);
    let target = engine
        .embedding()
        .embed(&[refined], EmbedKind::Query, &identity, &Cancel::never())
        .unwrap()
        .remove(0);
    let (_, row) = seeded_with(root, &engine, target.clone());
    // Only the refined query reaches the minimum score: with refinement off, the same
    // store and query find nothing (the original query alone misses the floor).
    let control = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let unrefined = ProcessEngine::new(
        host_with(
            control.path(),
            &json!({"autoRecallMinScore":0.5,"recall":{"queryRefinement":{"enabled":false}}}),
        ),
        Some(Seam::HashEmbedder),
    )
    .unwrap();
    let (_, copy) = seeded_with(control.path(), &unrefined, target);
    assert!(!memories(&recall(&unrefined, &params(query, "user"))).contains(&copy.id));
    assert!(memories(&recall(&engine, &params(query, "user"))).contains(&row.id));
    let before = stats(root);
    let registry =
        crate::store::tombstone::TombstoneRegistry::new(&root.join("db"), "agent").unwrap();
    fs::create_dir_all(registry.path()).unwrap();
    let announced = host.events().len();
    let result = recall(&engine, &params(query, "user"));
    assert_eq!(
        result["degraded"],
        json!({"reason":"error","capability":"recall","detail":"recall failed"}),
        "{result}"
    );
    assert_eq!(result["blocks"], json!([]));
    assert!(!result.to_string().contains(&row.id));
    let names = host.events()[announced..]
        .iter()
        .map(|(name, _)| name.clone())
        .collect::<Vec<_>>();
    assert_eq!(names, ["recall.degraded", "recall.completed"]);
    // A degraded error result counts nothing (A1).
    assert_eq!(stats(root), before);
}

#[test]
fn degraded_store_and_registry_failures_count_nothing() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let engine = ProcessEngine::new(host(root, false), Some(Seam::FlatEmbedder)).unwrap();
    let (_, row) = seeded(root, &engine);
    assert!(memories(&recall(
        &engine,
        &params("synthetic project archive", "user")
    ))
    .contains(&row.id));
    let before = stats(root);
    assert_eq!(before, [(row.id.clone(), 1)]);
    let registry =
        crate::store::tombstone::TombstoneRegistry::new(&root.join("db"), "agent").unwrap();
    fs::create_dir_all(registry.path()).unwrap();
    let result = recall(&engine, &params("synthetic project archive", "user"));
    assert_eq!(result["degraded"]["reason"], "error");
    assert_eq!(stats(root), before);
    fs::remove_dir(registry.path()).unwrap();
    fs::write(root.join("db/_neo"), "not a directory").unwrap();
    let result = recall(&engine, &params("synthetic project archive", "user"));
    assert_eq!(result["degraded"]["reason"], "error");
    assert_eq!(stats(root), before);
}

#[test]
fn an_interrupted_forget_masks_normal_recall_like_warm_recall() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let engine = ProcessEngine::new(host(root, false), Some(Seam::FlatEmbedder)).unwrap();
    let (_, row) = seeded(root, &engine);
    // The startup gate runs on the first recall; the attempt is recorded afterwards.
    assert!(memories(&recall(
        &engine,
        &params("synthetic project archive", "user")
    ))
    .contains(&row.id));
    let registry =
        crate::store::tombstone::TombstoneRegistry::new(&root.join("db"), "agent").unwrap();
    let attempt = json!({"schemaVersion":1,"tombstoneId":"fixture-attempt","memoryId":row.id,
        "agentId":"agent","scope":"agent-private","status":"attempted","deletedAt":1,
        "contentFingerprint":crate::store::tombstone::content_fingerprint(&row.text)});
    registry
        .append(&crate::text::json::parse_json(&attempt.to_string()).unwrap())
        .unwrap();
    assert!(registry.blocks_warm_read(&row.id).unwrap());
    let result = recall(&engine, &params("synthetic project archive", "user"));
    assert_eq!(result["degraded"], Value::Null, "{result}");
    assert!(!memories(&result).contains(&row.id), "{result}");
}

#[test]
fn the_prompt_trace_does_not_count_a_masked_card() {
    // The same forget with and without a retained legacy copy: the summary must not differ.
    let summary = |retain: bool| {
        let scratch =
            tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let root = scratch.path();
        let host = legacy_host(
            root,
            &json!({"recall":{"decisionTrace":{"enabled":true,"includeInPrompt":true}}}),
        );
        let engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
        let (_, row) = seeded(root, &engine);
        let mut kept = row.clone();
        kept.id = "66666666-6666-4666-8666-666666666666".into();
        kept.text = "A legacy card that was never forgotten.".into();
        let legacy = if retain {
            vec![row.clone(), kept.clone()]
        } else {
            vec![kept.clone()]
        };
        legacy_copy(root, &engine, &legacy);
        forget(&engine, &row.id);
        let text = memories(&recall(
            &engine,
            &params("synthetic project archive", "user"),
        ));
        assert!(text.contains(&kept.id), "{text}");
        assert!(!text.contains(&row.id), "{text}");
        let start = text.find("<trace-summary").unwrap();
        text[start..].split("/>").next().unwrap().to_owned()
    };
    assert_eq!(summary(true), summary(false));
}

#[test]
fn recall_comparison_uses_the_same_acl_and_leaves_the_store_byte_identical() {
    use crate::embedding::{RerankError, Reranker};

    struct RerankRecorder(Arc<Mutex<Vec<Vec<String>>>>);
    impl Reranker for RerankRecorder {
        fn empty_result_is_valid(&self) -> bool {
            false
        }

        fn rerank(
            &self,
            _: &str,
            docs: &[String],
            _: usize,
            _: &Cancel,
        ) -> Result<Vec<RerankHit>, RerankError> {
            self.0.lock().unwrap().push(docs.to_vec());
            Ok((0..docs.len())
                .rev()
                .map(|index| RerankHit {
                    index: index.into(),
                    score: (index + 1).into(),
                })
                .collect())
        }
    }

    fn snapshot(root: &Path) -> BTreeMap<std::path::PathBuf, Option<Vec<u8>>> {
        fn collect(
            root: &Path,
            path: &Path,
            files: &mut BTreeMap<std::path::PathBuf, Option<Vec<u8>>>,
        ) {
            for entry in fs::read_dir(path).unwrap() {
                let entry = entry.unwrap();
                let child = entry.path();
                let relative = child.strip_prefix(root).unwrap().to_owned();
                if entry.file_type().unwrap().is_dir() {
                    files.insert(relative, None);
                    collect(root, &child, files);
                } else {
                    files.insert(relative, Some(fs::read(child).unwrap()));
                }
            }
        }
        let mut files = BTreeMap::new();
        collect(root, root, &mut files);
        files
    }

    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let host = host(root, false);
    let mut engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let identity = engine.embedding().identities().remove(0);
    let space = identity.space.as_ref().unwrap();
    let width = space.dimension.as_u64().unwrap() as usize;
    let provider = Seam::FlatEmbedder.embedder(width, space).unwrap();
    let cache =
        crate::store::sqlite::EmbeddingCache::open(&root.join("embedding-cache.sqlite")).unwrap();
    engine.embedding = Arc::new(
        Service::new(
            provider,
            Some(Box::new(RerankRecorder(seen.clone()))),
            identity,
            Some(cache),
            ServiceOptions::default(),
        )
        .unwrap(),
    );
    let (store, first) = seeded(root, &engine);
    let mut second = first.clone();
    second.id = "22222222-2222-4222-8222-222222222222".into();
    second.text = "A second distinct archive record.".into();
    let mut foreign = first.clone();
    foreign.id = "33333333-3333-4333-8333-333333333333".into();
    foreign.scope = "workspace".into();
    foreign.workspace_key = format!("workspace:v1:{}", "a".repeat(64));
    foreign.text = "Private material from a foreign workspace.".into();
    store.upsert(&[second.clone(), foreign.clone()]).unwrap();
    let knowledge = root.join("workspace/memory");
    fs::create_dir(&knowledge).unwrap();
    fs::write(
        knowledge.join("KNOWLEDGE.md"),
        "## Reference\n\nLocal documentation belongs to this project.\n",
    )
    .unwrap();

    let input = params("synthetic project archive comparison", "user");
    let mut query: RecallQuery = serde_json::from_value(input["query"].clone()).unwrap();
    let options: RecallOptions = serde_json::from_value(json!({"reranker":"on"})).unwrap();
    let before = snapshot(root);
    let events = host.events();
    let comparison = engine
        .compare_recall(&query, &options, &Cancel::never())
        .unwrap();
    let wire = serde_json::to_value(comparison).unwrap();
    let cases = wire["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 3);
    for (case, width) in cases.iter().zip([40, 50, 100]) {
        assert_eq!(case["candidatePool"], width, "{case}");
        assert_eq!(case["candidateCount"], 2, "{case}");
        let order = case["orderedIds"].as_array().unwrap();
        assert_eq!(order.len(), 2, "{case}");
        assert!(order.contains(&json!(first.id)));
        assert!(order.contains(&json!(second.id)));
        assert!(!order.contains(&json!(foreign.id)));
        assert_eq!(
            case["difference"],
            if width == 40 {
                "baseline"
            } else {
                "same-order"
            }
        );
    }
    let inputs = seen.lock().unwrap().clone();
    assert_eq!(inputs.len(), 3);
    for docs in &inputs {
        assert_eq!(docs.len(), 2);
        assert!(docs.contains(&first.text));
        assert!(docs.contains(&second.text));
        assert!(!docs.contains(&foreign.text));
    }
    assert!(
        snapshot(root) == before,
        "the recall comparison changed store files"
    );
    assert_eq!(host.events(), events);

    // A proved requester cannot replace the host's workspace binding.
    let mut principal = serde_json::to_value(&query.principal).unwrap();
    principal["trust"] = json!("proved");
    principal["channel"] = json!("telegram");
    principal["user"] = json!(crate::context::harness_user_principal("comparison-owner"));
    principal["workspace"] = json!("workspace:v1:unbound-probe");
    query.principal = serde_json::from_value(principal).unwrap();
    assert!(engine
        .compare_recall(&query, &options, &Cancel::never())
        .is_err());
    assert_eq!(*seen.lock().unwrap(), inputs);
    assert!(
        snapshot(root) == before,
        "the recall comparison changed store files"
    );
}

#[test]
fn recall_comparison_retrieves_a_wider_pool_and_explains_a_changed_selection() {
    use crate::embedding::{RerankError, Reranker};

    struct PrioritizeWideMatch;
    impl Reranker for PrioritizeWideMatch {
        fn empty_result_is_valid(&self) -> bool {
            false
        }

        fn rerank(
            &self,
            _: &str,
            docs: &[String],
            _: usize,
            _: &Cancel,
        ) -> Result<Vec<RerankHit>, RerankError> {
            let mut rank = (0..docs.len()).collect::<Vec<_>>();
            rank.sort_by_key(|index| !docs[*index].starts_with("Preferred match"));
            Ok(rank
                .into_iter()
                .enumerate()
                .map(|(place, index)| RerankHit {
                    index: index.into(),
                    score: (docs.len() - place).into(),
                })
                .collect())
        }
    }

    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let host = host_with(
        root,
        &json!({"recall":{
            "maxPromptMemories":5, "adaptiveBudget":{"enabled":false}, "dedup":false
        }}),
    );
    let mut engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
    let identity = engine.embedding().identities().remove(0);
    let space = identity.space.clone().unwrap();
    let width = space.dimension.as_u64().unwrap() as usize;
    engine.embedding = Arc::new(
        Service::new(
            Seam::FlatEmbedder.embedder(width, &space).unwrap(),
            Some(Box::new(PrioritizeWideMatch)),
            identity,
            None,
            ServiceOptions::default(),
        )
        .unwrap(),
    );
    let store = Store::create(&root.join("db/current/agent"), &space, width).unwrap();
    let rows = (0..60)
        .map(|index| {
            let mut vector = vec![0.; width];
            vector[0] = 1.;
            vector[1] = index as f32 / 100.;
            let mut row = adopt_tests::row(vector);
            row.id = format!("10000000-0000-4000-8000-{index:012}");
            row.text = if index == 55 {
                "Preferred match from the larger candidate pool".into()
            } else {
                format!("Comparable project archive record {index}")
            };
            row
        })
        .collect::<Vec<_>>();
    store.upsert(&rows).unwrap();

    let input = params("synthetic project archive", "user");
    let mut raw_query = input["query"].clone();
    raw_query["budget"] = json!({"softMs":4000,"hardMs":6000});
    let query: RecallQuery = serde_json::from_value(raw_query).unwrap();
    let options: RecallOptions = serde_json::from_value(json!({"reranker":"on"})).unwrap();
    let result = serde_json::to_value(
        engine
            .compare_recall(&query, &options, &Cancel::never())
            .unwrap(),
    )
    .unwrap();
    let cases = result["cases"].as_array().unwrap();
    assert_eq!(
        cases
            .iter()
            .map(|case| case["candidateCount"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        [40, 50, 60]
    );
    for case in cases {
        assert_eq!(case["orderedIds"].as_array().unwrap().len(), 5);
        assert!(
            case["elapsedMs"]
                .as_f64()
                .is_some_and(|ms| ms.is_finite() && ms > 0.0),
            "{case}"
        );
    }
    assert!(!cases[0]["orderedIds"]
        .as_array()
        .unwrap()
        .contains(&json!(rows[55].id)));
    assert_eq!(cases[1]["difference"], "same-order");
    assert_eq!(cases[2]["orderedIds"][0], rows[55].id);
    assert_eq!(cases[2]["difference"], "selected-ids-changed");
}

#[test]
fn recall_comparison_does_not_create_a_missing_store() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let host = host(root, false);
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    let input = params("synthetic project archive", "user");
    let query: RecallQuery = serde_json::from_value(input["query"].clone()).unwrap();
    let options: RecallOptions = serde_json::from_value(input["options"].clone()).unwrap();
    assert!(!root.join("db").exists());
    let result = serde_json::to_value(
        engine
            .compare_recall(&query, &options, &Cancel::never())
            .unwrap(),
    )
    .unwrap();
    let cases = result["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 3);
    assert!(cases.iter().all(|case| case["difference"] == "no-store"));
    assert!(cases.iter().all(|case| case["elapsedMs"] == 0.0));
    assert!(!root.join("db").exists());
    assert!(host.events().is_empty());
}

#[test]
fn a_configured_cosine_floor_filters_the_native_recall_pipeline() {
    for (scale, keeps_weaker) in [("legacy", true), ("cosine", false)] {
        let scratch =
            tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let root = scratch.path();
        let host = host_with(
            root,
            &json!({
                "recall":{"scoreScale":scale,"cosineMinScore":0.8,"canonicalFirst":false}
            }),
        );
        let mut engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
        let (store, relevant) = seeded(root, &engine);
        let path = store.location().to_owned();
        let mut weaker = relevant.clone();
        weaker.id = "22222222-2222-4222-8222-222222222222".into();
        weaker.text = "Another archived review, about a different topic.".into();
        weaker.vector[0] = 0.6;
        weaker.vector[1] = 0.8;
        let mut non_unit = relevant.clone();
        non_unit.id = "44444444-4444-4444-8444-444444444444".into();
        non_unit.text = "A fixture card with an off-scale stored vector.".into();
        non_unit.vector[0] = 1.1;
        store.upsert(&[weaker.clone(), non_unit.clone()]).unwrap();
        let answer = recall(&engine, &params("synthetic project archive", "user"));
        assert_eq!(answer["degraded"], Value::Null, "{answer}");
        let text = memories(&answer);
        assert!(text.contains(&relevant.id), "{text}");
        assert_eq!(text.contains(&weaker.id), keeps_weaker, "{scale}: {text}");
        assert_eq!(text.contains(&non_unit.id), keeps_weaker, "{scale}: {text}");

        // Warm recall invokes the reranker only when at least two candidates qualify.
        let mut second = relevant.clone();
        second.id = "33333333-3333-4333-8333-333333333333".into();
        second.text = "A separate fixture decision in the synthetic project archive.".into();
        // The engine has opened the table for writing since and given it its origin columns.
        let store = Store::open(&path, OpenMode::ReadWrite, None).unwrap();
        store.upsert(std::slice::from_ref(&second)).unwrap();
        let seen = record_flat_reranker(&mut engine);
        let mut warm = params("synthetic project archive", "user");
        warm["query"]["warmOnly"] = json!(true);
        warm["options"]["reranker"] = json!("on");
        let warm_reply = recall(&engine, &warm);
        assert_eq!(warm_reply["degraded"], Value::Null, "{warm_reply}");
        let seen = seen.lock().unwrap();
        assert!(seen.contains(&relevant.text), "{scale}: {seen:?}");
        assert!(seen.contains(&second.text), "{scale}: {seen:?}");
        assert_eq!(
            seen.contains(&non_unit.text),
            keeps_weaker,
            "{scale}: {seen:?}"
        );
        assert_eq!(
            seen.contains(&weaker.text),
            keeps_weaker,
            "{scale}: {seen:?}"
        );
    }
}

#[test]
fn the_native_config_discards_the_retired_forget_threshold() {
    use crate::config;
    let raw = json!({"forgetThreshold":0.4,"recall":{"scoreScale":"cosine","cosineMinScore":0.8}});
    let config = serde_json::to_value(config::validate(&raw).unwrap()).unwrap();
    assert!(config.get("forgetThreshold").is_none());
    assert_eq!(config["recall"], raw["recall"]);
    assert!(config::validate(&json!({"recall":{"cosineMinScore":1.2}})).is_err());
    assert_eq!(
        config::effective_config(&raw).unwrap()["forgetThreshold"],
        0.4
    );
}

fn recall_ab_corpus(cache_dir: Option<&Path>) -> Value {
    let corpus: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/engine-parity/corpus/recall-ab/corpus.json"
    )))
    .unwrap();
    let cards = corpus["cards"].as_array().unwrap();
    let queries = corpus["queries"].as_array().unwrap();
    let texts = cards
        .iter()
        .map(|card| card["text"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    let memory_ids = cards
        .iter()
        .enumerate()
        .map(|(index, card)| {
            (
                format!("00000000-0000-4000-8000-{:012}", index + 1),
                card["id"].as_str().unwrap(),
            )
        })
        .collect::<Vec<_>>();
    let now = chrono::DateTime::parse_from_rfc3339(corpus["now"].as_str().unwrap())
        .unwrap()
        .timestamp_millis();
    let profile = if cache_dir.is_some() { "e5" } else { "flat" };
    let mut scales = Vec::new();
    for scale in ["legacy", "cosine"] {
        let scratch =
            tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let root = scratch.path();
        let mut config = json!({
            "autoRecallMinScore":0.3,
            "recall":{"scoreScale":scale,"maxPromptMemories":cards.len(),"canonicalFirst":false,
                "adaptiveBudget":{"enabled":false},"dedup":false,"memoriesMaxChars":60_000},
            "continuityEngine":{"enabled":false},
            "reranker":{"enabled":false}
        });
        if scale == "cosine" && cache_dir.is_none() {
            config["recall"]["cosineMinScore"] = json!(1.0);
        }
        if let Some(cache_dir) = cache_dir {
            config["embedding"] = json!({"provider":"local-transformers",
                "local":{"model":"intfloat/multilingual-e5-small","dimensions":384,"cacheDir":cache_dir}});
        }
        let host = host_with(root, &config);
        host.set_now_ms(now);
        let seam = cache_dir.is_none().then_some(Seam::FlatEmbedder);
        let engine = ProcessEngine::new(host, seam).unwrap();
        let identity = engine.embedding().identities().remove(0);
        let scale_id = crate::recall::score::ScoreScale::configured(
            &config["recall"],
            identity.space.as_ref().unwrap(),
        )
        .unwrap();
        let vectors = engine
            .embedding()
            .embed(&texts, EmbedKind::Passage, &identity, &Cancel::never())
            .unwrap();
        let space = identity.space.unwrap();
        let width = space.dimension.as_u64().unwrap() as usize;
        let store = Store::create(&root.join("db/current/agent"), &space, width).unwrap();
        let rows = vectors
            .into_iter()
            .enumerate()
            .map(|(index, vector)| {
                let mut row = adopt_tests::row(vector);
                row.id = memory_ids[index].0.clone();
                row.text = texts[index].clone();
                row.category = "general".into();
                row.created_at = (now - 86_400_000 - (index as i64) * 60_000).into();
                row.memory_strength = 1.into();
                row.importance = serde_json::Number::from_f64(0.5).unwrap();
                row.epistemic_status = "observed".into();
                row
            })
            .collect::<Vec<_>>();
        store.upsert(&rows).unwrap();
        let results = queries
            .iter()
            .map(|query| {
                let mut input = params(query["text"].as_str().unwrap(), "user");
                input["query"]["budget"] =
                    json!({"softMs":30_000,"hardMs":60_000,"capChars":65_536});
                let answer = recall(&engine, &input);
                assert_eq!(
                    answer["degraded"],
                    Value::Null,
                    "{profile} {scale} {}: {answer}",
                    query["id"]
                );
                let text = memories(&answer);
                let mut ids = memory_ids
                    .iter()
                    .filter_map(|(id, label)| {
                        text.find(&format!("id=\"{id}\""))
                            .map(|position| (position, *label))
                    })
                    .collect::<Vec<_>>();
                ids.sort_unstable_by_key(|(position, _)| *position);
                let ordered = ids.into_iter().map(|(_, label)| label).collect::<Vec<_>>();
                json!({"query":query["id"],"expectedIds":query["expectedIds"],"orderedIds":ordered})
            })
            .collect::<Vec<_>>();
        scales.push(json!({"scale":scale,"threshold":scale_id.threshold(0.3),"queries":results}));
    }
    json!({"schema":"recall-ab.rust/1","profile":profile,"scales":scales})
}

#[test]
#[allow(clippy::print_stdout, reason = "frozen corpus recorder output")]
fn flat_recall_ab_keeps_the_frozen_control_corpus() {
    let result = recall_ab_corpus(None);
    let scales = result["scales"].as_array().unwrap();
    assert_eq!(scales.len(), 2);
    for (legacy, cosine) in scales[0]["queries"]
        .as_array()
        .unwrap()
        .iter()
        .zip(scales[1]["queries"].as_array().unwrap())
    {
        let selected = |case: &Value| {
            let mut ids = case["orderedIds"].as_array().unwrap().clone();
            ids.sort_by(|left, right| left.as_str().cmp(&right.as_str()));
            ids
        };
        assert_eq!(selected(legacy).len(), 16, "{}", legacy["query"]);
        assert_eq!(selected(legacy), selected(cosine), "{}", legacy["query"]);
    }
    println!("RECALL_AB {}", result);
}

#[cfg(feature = "real-models")]
#[test]
#[ignore = "explicit corpus recording with the fixed E5 model and verified ONNX Runtime"]
#[allow(clippy::print_stdout, reason = "frozen corpus recorder output")]
fn e5_recall_ab_records_frozen_queries() {
    let cache = std::path::PathBuf::from(std::env::var_os("PLUR1BUS_MODELS_CACHE").unwrap());
    let runtime = std::path::PathBuf::from(std::env::var_os("ORT_DYLIB_PATH").unwrap());
    embedding::local_ort::initialize_runtime(&runtime).unwrap();
    let result = recall_ab_corpus(Some(&cache));
    let cosine = &result["scales"][1];
    assert_eq!(cosine["threshold"], 0.82);
    for case in cosine["queries"].as_array().unwrap() {
        let expected = case["expectedIds"].as_array().unwrap();
        let ordered = case["orderedIds"].as_array().unwrap();
        assert!(expected.iter().all(|id| ordered.contains(id)), "{case}");
        if expected.is_empty() {
            assert!(ordered.is_empty(), "{case}");
        }
    }
    println!("RECALL_AB {}", result);
}

#[test]
fn hybrid_sources_survive_an_empty_vector_pool_in_normal_recall() {
    let temp = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let host = host_with(
        temp.path(),
        &json!({"autoRecallMinScore":1.01,"recall":{"hybridEnabled":true}}),
    );
    let engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
    let (_store, row) = seeded(temp.path(), &engine);
    for query in [row.id.as_str(), "archive"] {
        let answer = recall(&engine, &params(query, "user"));
        assert!(
            block(&answer, "memories")["text"]
                .as_str()
                .unwrap()
                .contains(&row.id),
            "{answer}"
        );
    }
}

#[test]
fn the_acl_runs_on_the_fused_pool_before_the_reranker() {
    use crate::context::RequestContext;
    use crate::recall::{acl::DenialSink, stages::*};

    struct Denials;
    impl DenialSink for Denials {
        fn denied(&self, _: &str, _: &'static str, _: &RequestContext) {}
    }

    let temp = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = temp.path();
    let host = host_with(
        root,
        &json!({"autoRecallMinScore":1.01,"recall":{"hybridEnabled":true,"dedup":false}}),
    );
    let mut engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    let (store, mut first) = seeded(root, &engine);
    first.text = "Fusioncheck: a turbine is commissioned.".into();
    let mut second = first.clone();
    second.id = "88888888-8888-4888-8888-888888888888".into();
    second.text = "Fusioncheck: the station uses solar power.".into();
    let mut foreign = first.clone();
    foreign.id = "99999999-9999-4999-8999-999999999999".into();
    foreign.scope = "workspace".into();
    foreign.workspace_key = format!("workspace:v1:{}", "d".repeat(64));
    foreign.text = "Fusioncheck: restricted foreign workspace information.".into();
    store
        .upsert(&[first.clone(), second.clone(), foreign.clone()])
        .unwrap();

    let seen = record_flat_reranker(&mut engine);
    let mut input = params("Fusioncheck", "user");
    input["options"]["reranker"] = json!("on");
    // A later ACL pass also precedes reranking. Observe the rejection at the
    // first pass so that dropping the foreign row only at the second pass fails.
    let query: RecallQuery = serde_json::from_value(input["query"].clone()).unwrap();
    let context = RequestContext::build(&query.principal, &query.agent, host.as_ref()).unwrap();
    let embedder = engine.embedding.pipeline_embedder();
    let stages = run_through_stage_7(
        &StageInput {
            query: &query.query,
            store: &store,
            embedder: embedder.as_ref(),
            context: &context,
            workspace_dir: None,
            edges: &[],
            bound_graph: None,
            tombstones: None,
            origin: None,
            limits: StageLimits {
                score_scale: crate::recall::score::ScoreScale::Legacy,
                top_n: 12,
                candidate_top_k: 40,
                candidate_hard_limit: 100,
                recall_min_score: 1.01,
                canonical_min_score: 0.3,
                canonical_max_items: 5,
            },
            flags: StageFlags {
                hybrid: true,
                canonical: false,
                associative: false,
                defer_final_cap: true,
                query_refiner: false,
                persist_knowledge: false,
            },
            clocks: StageClocks {
                now_ms: host.now_ms(),
                temporal_now_ms: host.now_ms(),
                valid_at: None,
            },
        },
        &Denials,
    )
    .unwrap();
    assert!(store
        .lexical_ids(&query.query, 40)
        .unwrap()
        .contains(&foreign.id));
    assert!(
        stages
            .rejections
            .iter()
            .any(|r| r.memory_id == foreign.id && r.stage == "initial-acl"),
        "{:?}",
        stages.rejections
    );
    assert!(!stages.candidate_ids.contains(&foreign.id));
    let result = recall(&engine, &input);
    assert_eq!(result["degraded"], Value::Null);
    let seen = seen.lock().unwrap();
    assert!(
        seen.contains(&first.text) && seen.contains(&second.text),
        "{seen:?}"
    );
    assert!(
        !seen.iter().any(|text| text.contains("restricted foreign")),
        "{seen:?}"
    );
    let hidden = recall(&engine, &params(&foreign.id, "user"));
    assert!(!memories(&hidden).contains(&foreign.id));
}

/// The 7.21.11 columns and the six newer ones, as a writable plugin open appends
/// them to an older table (string literals, a numeric literal for the version).
const OLDER_PLUGIN_COLUMNS: [&str; 10] = [
    "sessionKey",
    "embeddingTextMode",
    "sensitivity",
    "sensitivitySource",
    "speakerName",
    "speakerId",
    "speakerKind",
    "groupTitle",
    "threadId",
    "replyToId",
];
const NEWER_PLUGIN_COLUMNS: [&str; 6] = [
    "sourceMessageId",
    "reminderDeliveryChannel",
    "reminderQuestionText",
    "addressedToAgent",
    "embeddingContextHeader",
    "embeddingContextVersion",
];

/// What the plugin appends since 7.29.5, the last one only where old shared cards were moved.
const LATEST_PLUGIN_COLUMNS: [&str; 3] = [
    "retrievalOperationId",
    "sourceTextHash",
    "legacyShareMigrationMarker",
];

fn append_plugin_columns(root: &Path, names: &[&str]) {
    let values = names
        .iter()
        .map(|name| {
            let value = match *name {
                "embeddingContextVersion" => "0",
                "embeddingTextMode" => "'raw'",
                "retrievalOperationId" | "sourceTextHash" => "nullif('', '')",
                "legacyShareMigrationMarker" => "'{}'",
                _ => "''",
            };
            (*name, value)
        })
        .collect::<Vec<_>>();
    append_plugin_values(&root.join("db/current/agent"), &values);
}

/// Append columns with SQL literals, as a writable plugin open does.
fn append_plugin_values(path: &Path, values: &[(&str, &str)]) {
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let table = lancedb::connect(path.to_str().unwrap())
            .execute()
            .await
            .unwrap()
            .open_table("memories")
            .execute()
            .await
            .unwrap();
        crate::store::lance::origin_step::without_own_columns(&table).await;
        for (name, value) in values {
            table
                .add_columns(
                    lancedb::table::NewColumnTransform::SqlExpressions(vec![(
                        (*name).to_owned(),
                        (*value).to_owned(),
                    )]),
                    None,
                )
                .await
                .unwrap();
        }
    });
}

/// A seeded store carrying only the `newer` columns, behind a fresh engine.
fn origin_fixture(newer: &[&str]) -> (tempfile::TempDir, ProcessEngine, MemoryRow) {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path().to_owned();
    let host = host(&root, false);
    let engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
    let (store, row) = seeded(&root, &engine);
    drop(store);
    append_plugin_columns(&root, newer);
    (scratch, engine, row)
}

fn query_of(params: &Value) -> (RecallQuery, RecallOptions) {
    (
        serde_json::from_value(params["query"].clone()).unwrap(),
        serde_json::from_value(params["options"].clone()).unwrap(),
    )
}

fn assert_origin_refusal(error: &EngineError, label: &str) {
    assert!(
        matches!(error, EngineError::NotAvailable { reason } if reason == "native-recall-origin-unverified"),
        "{label}: {error:?}"
    );
}

/// R-Ü9-5 leaves the store usable for writing and counting.
fn assert_store_still_writable(root: &Path, row: &MemoryRow) {
    let store = Store::open(&root.join("db/current/agent"), OpenMode::ReadWrite, None).unwrap();
    assert!(store.carries_unverified_origin());
    let mut next = row.clone();
    next.id = "00000000-0000-4000-8000-0000000000f9".into();
    store.upsert(std::slice::from_ref(&next)).unwrap();
    assert_eq!(store.count(&RowFilter::default()).unwrap(), 2);
}

#[test]
fn ue9_recall_refuses_a_store_with_any_newer_plugin_column() {
    for column in NEWER_PLUGIN_COLUMNS {
        let (scratch, engine, row) = origin_fixture(&[column]);
        let refusal = methods::dispatch(
            &engine,
            "engine.recall",
            &params("synthetic project archive", "user"),
            &Cancel::never(),
        )
        .unwrap_err();
        assert_eq!(refusal.error, "E_NOT_AVAILABLE", "{column}");
        assert_eq!(
            refusal.reason, "native-recall-origin-unverified",
            "{column}"
        );
        let (query, options) = query_of(&params("synthetic project archive", "user"));
        let error = engine.recall(query, options, &Cancel::never()).unwrap_err();
        assert_origin_refusal(&error, column);
        assert_store_still_writable(scratch.path(), &row);
    }
}

#[test]
fn ue9_warm_up_refuses_a_store_with_any_newer_plugin_column() {
    for column in NEWER_PLUGIN_COLUMNS {
        let (scratch, engine, row) = origin_fixture(&[column]);
        let mut warm = params("synthetic project archive", "user");
        warm["query"]["warmOnly"] = json!(true);
        let refusal =
            methods::dispatch(&engine, "engine.recall", &warm, &Cancel::never()).unwrap_err();
        assert_eq!(
            refusal.reason, "native-recall-origin-unverified",
            "{column}"
        );
        assert_store_still_writable(scratch.path(), &row);
    }
}

#[test]
fn ue9_comparison_refuses_a_store_with_any_newer_plugin_column() {
    for column in NEWER_PLUGIN_COLUMNS {
        let (scratch, engine, row) = origin_fixture(&[column]);
        let (query, options) = query_of(&params("synthetic project archive", "user"));
        // RecallComparison has no Debug; a served comparison fails the unwrap.
        let error = engine
            .compare_recall(&query, &options, &Cancel::never())
            .err()
            .unwrap();
        assert_origin_refusal(&error, column);
        assert_store_still_writable(scratch.path(), &row);
    }
}

#[test]
fn ue9_expand_refuses_a_store_with_any_newer_plugin_column() {
    for column in NEWER_PLUGIN_COLUMNS {
        let (scratch, engine, row) = origin_fixture(&[column]);
        let request = &params("synthetic project archive", "user")["query"];
        let call = json!({"p": request["principal"], "a": request["agent"], "id": row.id});
        let error = engine.expand_origin_refusal(&call).unwrap();
        assert_origin_refusal(&error, column);
        let wire = methods::WireError::from(error);
        assert_eq!(wire.error, "E_NOT_AVAILABLE");
        assert_eq!(wire.reason, "native-recall-origin-unverified");
        assert_store_still_writable(scratch.path(), &row);
    }
}

/// Counter-test (R-RS2-0): a store without any plugin column reads exactly as
/// before on every entry and expand keeps its previous answer. A 7.21.11 table
/// (the ten older columns, none of the six newer ones) refuses on every entry.
#[test]
fn rs2_0_only_stores_without_plugin_columns_stay_readable_on_every_entry() {
    let (scratch, engine, row) = plugin_fixture(&OLDER_PLUGIN_COLUMNS);
    for entry in GATED_ENTRIES {
        assert_eq!(
            refusal_reason(&engine, entry, &row).as_deref(),
            Some(ORIGIN_REASON),
            "7.21.11 table: {entry}"
        );
    }
    assert_store_still_writable(scratch.path(), &row);
    {
        let older = false;
        let scratch =
            tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let root = scratch.path();
        let engine = ProcessEngine::new(host(root, false), Some(Seam::FlatEmbedder)).unwrap();
        let (store, row) = seeded(root, &engine);
        drop(store);
        let input = params("synthetic project archive", "user");
        let result = recall(&engine, &input);
        assert_eq!(result["degraded"], Value::Null, "{result}");
        let memories = block(&result, "memories")["text"].as_str().unwrap();
        assert!(memories.contains(&format!("id=\"{}\"", row.id)), "{older}");
        let mut warm = input.clone();
        warm["query"]["warmOnly"] = json!(true);
        if let Err(error) = methods::dispatch(&engine, "engine.recall", &warm, &Cancel::never()) {
            assert_ne!(error.reason, "native-recall-origin-unverified", "{older}");
        }
        let (query, options) = query_of(&input);
        let comparison = serde_json::to_value(
            engine
                .compare_recall(&query, &options, &Cancel::never())
                .unwrap(),
        )
        .unwrap();
        assert_eq!(comparison["cases"].as_array().unwrap().len(), 3);
        let call = json!({"p": input["query"]["principal"], "a": input["query"]["agent"]});
        assert!(engine.expand_origin_refusal(&call).is_none(), "{older}");
        // R-Ü9-5a: the reading memory entries are unchanged too.
        let listed = memory_call(&engine, "engine.memory.list", &row).unwrap();
        assert!(listed["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["id"] == row.id));
        let shown = memory_call(&engine, "engine.memory.show", &row).unwrap();
        assert_eq!(shown["text"], row.text);
        for method in [
            "engine.memory.proposals.list",
            "engine.memory.curation.list",
            "engine.memory.promote",
        ] {
            if let Err(error) = memory_call(&engine, method, &row) {
                assert_ne!(error.reason, "native-recall-origin-unverified", "{method}");
            }
        }
        let reopened =
            Store::open(&root.join("db/current/agent"), OpenMode::ReadOnly, None).unwrap();
        assert!(!reopened.carries_unverified_origin());
    }
}

const ORIGIN_REASON: &str = "native-recall-origin-unverified";

/// Every native entry the read lock covers (R-Ü9-5, R-Ü9-5a, R-Ü9-8).
const GATED_ENTRIES: [&str; 9] = [
    "recall",
    "warm",
    "compare",
    "expand",
    "engine.memory.list",
    "engine.memory.show",
    "engine.memory.proposals.list",
    "engine.memory.curation.list",
    "engine.memory.promote",
];

/// R-RS27-2 replaces R-Ü9-6 here: every origin column makes a merge ask for the chat, the ten older ones
/// too. The merge tests in `tests/` need the `testkit` feature; this one runs without it.
#[test]
fn rs2_7c_merges_ask_for_the_chat_on_every_plugin_table() {
    let mut layouts = vec![OLDER_PLUGIN_COLUMNS.to_vec()];
    for column in NEWER_PLUGIN_COLUMNS {
        let mut columns = OLDER_PLUGIN_COLUMNS.to_vec();
        columns.push(column);
        layouts.push(columns);
    }
    for columns in layouts {
        let (scratch, _engine, row) = plugin_fixture(&columns);
        let store = Store::open(
            &scratch.path().join("db/current/agent"),
            OpenMode::ReadOnly,
            None,
        )
        .unwrap();
        let asked = store.merge_columns(&[&row.id]).unwrap();
        assert!(asked.is_some(), "{:?}", columns.last());
    }
}

/// R-RS2-0: a seeded store carrying exactly `columns`, behind a fresh engine.
fn plugin_fixture(columns: &[&str]) -> (tempfile::TempDir, ProcessEngine, MemoryRow) {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path().to_owned();
    let engine = ProcessEngine::new(host(&root, false), Some(Seam::FlatEmbedder)).unwrap();
    let (store, row) = seeded(&root, &engine);
    drop(store);
    append_plugin_columns(&root, columns);
    (scratch, engine, row)
}

/// The typed reason a gated entry refused with, `None` when it answered.
fn refusal_reason(engine: &ProcessEngine, entry: &str, row: &MemoryRow) -> Option<String> {
    let input = params("synthetic project archive", "user");
    let wire = |result: Result<Value, methods::WireError>| {
        result.err().map(|error| {
            assert_eq!(error.error, "E_NOT_AVAILABLE", "{entry}");
            error.reason.to_string()
        })
    };
    match entry {
        "recall" => wire(methods::dispatch(
            engine,
            "engine.recall",
            &input,
            &Cancel::never(),
        )),
        "warm" => {
            let mut warm = input.clone();
            warm["query"]["warmOnly"] = json!(true);
            wire(methods::dispatch(
                engine,
                "engine.recall",
                &warm,
                &Cancel::never(),
            ))
        }
        "compare" => {
            let (query, options) = query_of(&input);
            engine
                .compare_recall(&query, &options, &Cancel::never())
                .err()
                .map(|error| methods::WireError::from(error).reason.to_string())
        }
        "expand" => {
            let call = json!({"p": input["query"]["principal"], "a": input["query"]["agent"],
                "id": row.id});
            engine
                .expand_origin_refusal(&call)
                .map(|error| methods::WireError::from(error).reason.to_string())
        }
        method => wire(memory_call(engine, method, row)),
    }
}

/// Each of the ten older columns alone, then the full 7.21.11 set.
fn older_layouts() -> Vec<Vec<&'static str>> {
    let mut layouts = OLDER_PLUGIN_COLUMNS
        .iter()
        .map(|column| vec![*column])
        .collect::<Vec<_>>();
    layouts.push(OLDER_PLUGIN_COLUMNS.to_vec());
    layouts
}

/// R-RS2-0: the entry refuses every store that carries only older plugin
/// columns, and the store stays writable and countable.
fn assert_older_layouts_refuse(entry: &str) {
    for layout in older_layouts() {
        let (scratch, engine, row) = plugin_fixture(&layout);
        assert_eq!(
            refusal_reason(&engine, entry, &row).as_deref(),
            Some(ORIGIN_REASON),
            "{entry} {layout:?}"
        );
        assert_store_still_writable(scratch.path(), &row);
    }
}

/// R-RS2-0d: each of the nineteen columns alone refuses every gated entry.
#[test]
fn rs2_0a_every_single_plugin_column_refuses_every_entry() {
    let columns = OLDER_PLUGIN_COLUMNS
        .into_iter()
        .chain(NEWER_PLUGIN_COLUMNS)
        .chain(LATEST_PLUGIN_COLUMNS);
    for column in columns {
        let (scratch, engine, row) = plugin_fixture(&[column]);
        for entry in GATED_ENTRIES {
            assert_eq!(
                refusal_reason(&engine, entry, &row).as_deref(),
                Some(ORIGIN_REASON),
                "{entry} {column}"
            );
        }
        assert_store_still_writable(scratch.path(), &row);
    }
}

#[test]
fn rs2_0_recall_refuses_a_store_with_only_older_plugin_columns() {
    assert_older_layouts_refuse("recall");
}

#[test]
fn rs2_0_warm_up_refuses_a_store_with_only_older_plugin_columns() {
    assert_older_layouts_refuse("warm");
}

#[test]
fn rs2_0_comparison_refuses_a_store_with_only_older_plugin_columns() {
    assert_older_layouts_refuse("compare");
}

#[test]
fn rs2_0_expand_refuses_a_store_with_only_older_plugin_columns() {
    assert_older_layouts_refuse("expand");
}

#[test]
fn rs2_0_memory_list_refuses_a_store_with_only_older_plugin_columns() {
    assert_older_layouts_refuse("engine.memory.list");
}

#[test]
fn rs2_0_memory_show_refuses_a_store_with_only_older_plugin_columns() {
    assert_older_layouts_refuse("engine.memory.show");
}

#[test]
fn rs2_0_proposal_list_refuses_a_store_with_only_older_plugin_columns() {
    assert_older_layouts_refuse("engine.memory.proposals.list");
}

#[test]
fn rs2_0_curation_list_refuses_a_store_with_only_older_plugin_columns() {
    assert_older_layouts_refuse("engine.memory.curation.list");
}

#[test]
fn rs2_0_memory_promote_refuses_a_store_with_only_older_plugin_columns() {
    assert_older_layouts_refuse("engine.memory.promote");
}

/// Counting and status stay available on a store with only older columns.
#[test]
fn rs2_0_state_and_stats_stay_available_on_a_store_with_only_older_plugin_columns() {
    let (_scratch, engine, row) = plugin_fixture(&OLDER_PLUGIN_COLUMNS);
    let query = &params("synthetic project archive", "user")["query"];
    let request = json!({"p": query["principal"], "a": query["agent"]});
    let state =
        methods::dispatch(&engine, "engine.memory.state", &request, &Cancel::never()).unwrap();
    assert_eq!(state["agentId"], "agent");
    let mut stats = request.clone();
    stats["ids"] = json!([row.id]);
    if let Err(error) = methods::dispatch(&engine, "engine.memory.stats", &stats, &Cancel::never())
    {
        assert_ne!(error.reason, ORIGIN_REASON);
    }
}

/// A memory entry with the recall fixture's caller and the parameters it needs.
fn memory_call(
    engine: &ProcessEngine,
    method: &str,
    row: &MemoryRow,
) -> Result<Value, methods::WireError> {
    let query = &params("synthetic project archive", "user")["query"];
    let mut request = json!({"p": query["principal"], "a": query["agent"]});
    match method {
        "engine.memory.list" => request["q"] = json!({"since":0}),
        "engine.memory.show" => request["id"] = json!(row.id),
        "engine.memory.proposals.list" => request["q"] = json!({"status":"pending"}),
        "engine.memory.promote" => request["req"] = json!({"ids":[row.id]}),
        _ => request["q"] = json!({}),
    }
    methods::dispatch(engine, method, &request, &Cancel::never())
}

/// R-Ü9-5a: every memory entry that returns card text, summaries or excerpts
/// refuses a store with a newer column, one test per entry.
fn assert_memory_entry_locked(method: &str) {
    for column in NEWER_PLUGIN_COLUMNS {
        let (scratch, engine, row) = origin_fixture(&[column]);
        let refusal = memory_call(&engine, method, &row).unwrap_err();
        assert_eq!(refusal.error, "E_NOT_AVAILABLE", "{method} {column}");
        assert_eq!(
            refusal.reason, "native-recall-origin-unverified",
            "{method} {column}"
        );
        assert_store_still_writable(scratch.path(), &row);
    }
}

#[test]
fn ue9_memory_list_refuses_a_store_with_any_newer_plugin_column() {
    assert_memory_entry_locked("engine.memory.list");
}

#[test]
fn ue9_memory_show_refuses_a_store_with_any_newer_plugin_column() {
    assert_memory_entry_locked("engine.memory.show");
}

#[test]
fn ue9_proposal_list_refuses_a_store_with_any_newer_plugin_column() {
    assert_memory_entry_locked("engine.memory.proposals.list");
}

#[test]
fn ue9_curation_list_refuses_a_store_with_any_newer_plugin_column() {
    assert_memory_entry_locked("engine.memory.curation.list");
}

/// R-Ü9-8: a promotion would write card text into KNOWLEDGE.md.
#[test]
fn ue9_memory_promote_refuses_a_store_with_any_newer_plugin_column() {
    assert_memory_entry_locked("engine.memory.promote");
}

/// Counting and status stay available on such a store (R-Ü9-5a).
#[test]
fn ue9_state_and_stats_stay_available_on_a_store_with_newer_plugin_columns() {
    let (_scratch, engine, row) = origin_fixture(&NEWER_PLUGIN_COLUMNS);
    let query = &params("synthetic project archive", "user")["query"];
    let request = json!({"p": query["principal"], "a": query["agent"]});
    let state =
        methods::dispatch(&engine, "engine.memory.state", &request, &Cancel::never()).unwrap();
    assert_eq!(state["agentId"], "agent");
    let mut stats = request.clone();
    stats["ids"] = json!([row.id]);
    if let Err(error) = methods::dispatch(&engine, "engine.memory.stats", &stats, &Cancel::never())
    {
        assert_ne!(error.reason, "native-recall-origin-unverified");
    }
}

/// All sixteen plugin columns of every row, as stored.
fn plugin_values(path: &Path) -> Vec<Value> {
    use futures::TryStreamExt;
    use lancedb::query::{ExecutableQuery, QueryBase, Select};
    let columns = std::iter::once("id")
        .chain(OLDER_PLUGIN_COLUMNS)
        .chain(NEWER_PLUGIN_COLUMNS)
        .collect::<Vec<_>>();
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let table = lancedb::connect(path.to_str().unwrap())
            .execute()
            .await
            .unwrap()
            .open_table("memories")
            .execute()
            .await
            .unwrap();
        let batches = table
            .query()
            .select(Select::columns(&columns))
            .execute()
            .await
            .unwrap()
            .try_collect::<Vec<_>>()
            .await
            .unwrap();
        let mut rows = Vec::new();
        for batch in &batches {
            rows.extend(arrow_json_rows(batch));
        }
        rows.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
        rows
    })
}

/// Decode one Arrow batch to JSON rows (NULLs omitted, as Arrow JSON does).
fn arrow_json_rows(batch: &arrow_array::RecordBatch) -> Vec<Value> {
    let mut writer = arrow_json::ArrayWriter::new(Vec::new());
    writer.write(batch).unwrap();
    writer.finish().unwrap();
    let bytes = writer.into_inner();
    if bytes.is_empty() {
        return Vec::new();
    }
    serde_json::from_slice(&bytes).unwrap()
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// F5: an engine snapshot of a store whose six newer columns all carry values,
/// restored over the configured base, keeps every value, and the read lock
/// still holds on the restored store.
#[test]
fn ue9_snapshot_and_restore_keep_all_plugin_values_and_the_read_lock() {
    use crate::ops::snapshot::{
        snapshot_create::{prepare, CreateRequest, SnapshotRoots},
        verify_snapshot,
    };
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let state = root.join("state");
    let base = state.join("lancedb");
    let host = host_with(root, &json!({"baseDbPath": base}));
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    let space = engine.embedding().identities().remove(0).space.unwrap();
    let width = space.dimension.as_u64().unwrap() as usize;
    let table = base.join("current/agent");
    let store = Store::create(&table, &space, width).unwrap();
    let mut row = adopt_tests::row(vec![1.; width]);
    row.text = "The synthetic project archive keeps one fixture decision.".into();
    store.upsert(std::slice::from_ref(&row)).unwrap();
    drop(store);
    drop(engine);
    let older = OLDER_PLUGIN_COLUMNS
        .iter()
        .map(|name| {
            (
                *name,
                if *name == "embeddingTextMode" {
                    "'raw'"
                } else {
                    "'synthetic-value'"
                },
            )
        })
        .collect::<Vec<_>>();
    append_plugin_values(&table, &older);
    append_plugin_values(
        &table,
        &[
            ("sourceMessageId", "'synthetic-message-1'"),
            ("reminderDeliveryChannel", "'synthetic-channel'"),
            ("reminderQuestionText", "'Synthetic question?'"),
            ("addressedToAgent", "'agent'"),
            ("embeddingContextHeader", "'Synthetic header'"),
            ("embeddingContextVersion", "3"),
        ],
    );
    let before = plugin_values(&table);
    assert_eq!(before.len(), 1);
    assert_eq!(before[0]["embeddingContextVersion"], json!(3));

    let roots = SnapshotRoots::new(&state);
    let out = state.join("memory/.snapshots");
    let report = prepare(
        &roots,
        CreateRequest {
            state_dir: &state,
            base: &base,
            out: &out,
            label: None,
            now_ms: host.now_ms(),
            free_bytes: None,
            progress: None,
            stopped: None,
        },
    )
    .unwrap()
    .execute(&Cancel::never())
    .unwrap();
    verify_snapshot(&report.dir).unwrap();
    // Restore: the configured base is replaced by the snapshot's store copy.
    fs::remove_dir_all(&base).unwrap();
    copy_tree(&report.dir.join("store"), &base);
    assert_eq!(plugin_values(&table), before);

    let engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
    let refusal = methods::dispatch(
        &engine,
        "engine.recall",
        &params("synthetic project archive", "user"),
        &Cancel::never(),
    )
    .unwrap_err();
    assert_eq!(refusal.reason, "native-recall-origin-unverified");
    let refusal = memory_call(&engine, "engine.memory.show", &row).unwrap_err();
    assert_eq!(refusal.reason, "native-recall-origin-unverified");
    assert_eq!(plugin_values(&table), before);
}

const PERSONA_FILE: &str = "# Voice\n\nA line outside the block.\n\n<!-- persona:begin -->\n<!-- managed -->\n- trocken und knapp.\n<!-- persona:seed-end -->\n- gelernte Wendung aus dem Direktchat;\n<!-- persona:end -->\n";
const PERSONA_ALL: &str = "Deine Grundstimme (befolge sie, ohne sie zu benennen): trocken und knapp; gelernte Wendung aus dem Direktchat.";
const PERSONA_SEED: &str =
    "Deine Grundstimme (befolge sie, ohne sie zu benennen): trocken und knapp.";

fn prompt_text(result: &Value) -> String {
    result["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|block| block["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn in_chat(root: &Path, kind: &str) -> Value {
    let mut params = params("synthetic project archive", "user");
    params["query"]["principal"]["chat"]["kind"] = json!(kind);
    // Only a proved principal has a chat kind at all.
    params["query"]["principal"]["trust"] = json!("proved");
    params["query"]["principal"]["channel"] = json!("telegram");
    // A proved workspace claim has to name the host's own binding.
    params["query"]["principal"]["workspace"] = json!(format!(
        "workspace-dir:v1:{}",
        root.join("workspace").display()
    ));
    params
}

#[test]
fn recall_carries_the_workspace_persona_block_in_every_chat() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let engine = ProcessEngine::new(host(root, false), Some(Seam::FlatEmbedder)).unwrap();
    seeded(root, &engine);
    fs::write(root.join("workspace/persona-voice.md"), PERSONA_FILE).unwrap();

    let direct = prompt_text(&recall(&engine, &in_chat(root, "direct")));
    assert!(direct.contains(PERSONA_ALL), "{direct}");
    assert!(!direct.contains("outside the block"), "{direct}");
    // Learned lines may come from private chats and stay there.
    let group = prompt_text(&recall(&engine, &in_chat(root, "group")));
    assert!(group.contains(PERSONA_SEED), "{group}");
    assert!(!group.contains("gelernte Wendung"), "{group}");
}

#[test]
fn the_workspace_persona_stands_before_the_learned_profile() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let host = host(root, false);
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    seeded(root, &engine);
    fs::write(root.join("workspace/persona-voice.md"), PERSONA_FILE).unwrap();
    let mut params = in_chat(root, "direct");
    params["query"]["principal"]["user"] =
        json!(crate::context::harness_user_principal("persona-owner"));
    let context = crate::context::RequestContext::build(
        &serde_json::from_value(params["query"]["principal"].clone()).unwrap(),
        &serde_json::from_value(params["query"]["agent"].clone()).unwrap(),
        host.as_ref(),
    )
    .unwrap();
    let profile = root
        .join("db/_reflection")
        .join(crate::recall::knowledge::private_key(&context).unwrap());
    fs::create_dir_all(&profile).unwrap();
    fs::write(
        profile.join("persona-voice.json"),
        r#"{"seed":["- knappe Antworten"],"learned":[]}"#,
    )
    .unwrap();

    let text = prompt_text(&recall(&engine, &params));
    let expected = format!("{PERSONA_ALL}\n\nStimm-Profil:\n- knappe Antworten");
    assert!(text.contains(&expected), "{text}");
}

#[test]
fn the_persona_directive_is_cut_and_split_like_node() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let extra = json!({"personaVoice":{"maxDirectiveChars":200}});
    let engine = ProcessEngine::new(host_with(root, &extra), Some(Seam::FlatEmbedder)).unwrap();
    seeded(root, &engine);
    let path = root.join("workspace/persona-voice.md");

    // A block from before the seed marker: the first three bullets are the seed.
    fs::write(
        &path,
        "<!-- persona:begin -->\n- eins\n- zwei .;\n- drei\n- vier\n<!-- persona:end -->\n",
    )
    .unwrap();
    let group = prompt_text(&recall(&engine, &in_chat(root, "group")));
    assert!(
        group.contains("ohne sie zu benennen): eins; zwei; drei."),
        "{group}"
    );

    let long = "wort ".repeat(60);
    fs::write(
        &path,
        format!("<!-- persona:begin -->\n- {long}\n<!-- persona:end -->\n"),
    )
    .unwrap();
    // `loadPersonaDirective(dir, {maxChars: 200})` of the pinned plugin.
    let expected = format!(
        "Deine Grundstimme (befolge sie, ohne sie zu benennen): {}wort…",
        "wort ".repeat(28)
    );
    let direct = prompt_text(&recall(&engine, &in_chat(root, "direct")));
    assert!(direct.contains(&expected), "{direct}");
}

#[test]
fn a_disabled_or_unusable_persona_file_leaves_recall_as_it_was() {
    let cases: &[&str] = &["disabled", "oversize", "directory", "unclosed", "link"];
    for case in cases {
        if *case == "link" && !cfg!(unix) {
            continue;
        }
        let scratch =
            tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let root = scratch.path();
        let extra = json!({"personaVoice":{"enabled":*case != "disabled"}});
        let engine = ProcessEngine::new(host_with(root, &extra), Some(Seam::FlatEmbedder)).unwrap();
        let (_, row) = seeded(root, &engine);
        let path = root.join("workspace/persona-voice.md");
        match *case {
            "disabled" => fs::write(&path, PERSONA_FILE).unwrap(),
            "oversize" => {
                let padding = " ".repeat(129 * 1024);
                fs::write(&path, format!("{PERSONA_FILE}{padding}")).unwrap();
            }
            "directory" => fs::create_dir(&path).unwrap(),
            "unclosed" => fs::write(&path, "<!-- persona:begin -->\n- offen\n").unwrap(),
            _ => {
                let elsewhere = root.join("elsewhere.md");
                fs::write(&elsewhere, PERSONA_FILE).unwrap();
                #[cfg(unix)]
                std::os::unix::fs::symlink(&elsewhere, &path).unwrap();
            }
        }

        let result = recall(&engine, &in_chat(root, "direct"));
        let text = prompt_text(&result);
        assert!(!text.contains("Grundstimme"), "{case}: {text}");
        assert!(text.contains(&row.id), "{case}: {text}");
        assert_eq!(result["degraded"], Value::Null, "{case}: {result}");
    }
}

#[path = "engine_origin_tests.rs"]
mod rs2_3;
