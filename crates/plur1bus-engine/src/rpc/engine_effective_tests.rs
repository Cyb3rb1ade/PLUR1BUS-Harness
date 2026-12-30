//! What an installation without a setting does: the five switches the pin has off stay off,
//! the user's own setting reaches its reader, and the composed view is the pin's list.
#![allow(clippy::unwrap_used, reason = "isolated fixture errors are fatal")]

use super::*;
use crate::{
    capture::row_defaults::schema_defaults,
    context::{harness_user_principal, RouteVocabulary},
    contract::{testing::FakeHost, LlmResult},
    jobs::authority::JobAuthority,
    neo::merged::Layout,
    ops::write::MutationStores,
    rpc::methods,
};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

/// 2026-01-13T12:00:00Z, the parity clock.
const NOW: i64 = 1_768_305_600_000;
const DAY: i64 = 86_400_000;

struct Fixture {
    temp: tempfile::TempDir,
    base: PathBuf,
    host: Arc<FakeHost>,
    engine: ProcessEngine,
    calls: Arc<AtomicUsize>,
}

impl Fixture {
    /// The host configuration comes from the process's own loader: `None` is a home without
    /// `config.json`, otherwise the value is that file's `engine` section.
    fn new(section: Option<Value>) -> Self {
        let temp = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let home = temp.path().join("home");
        if let Some(section) = section {
            fs::create_dir_all(&home).unwrap();
            fs::write(
                home.join("config.json"),
                json!({"schemaVersion":1,"engine":section}).to_string(),
            )
            .unwrap();
        }
        let (config, _) = crate::rpc::config::load(&home).unwrap();
        let base = PathBuf::from(config.base_db_path.clone().unwrap());
        let host = Arc::new(FakeHost::new(temp.path().join("state"), config));
        host.set_now_ms(NOW);
        host.set_workspace(&alpha(), temp.path().to_owned());
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = calls.clone();
        let completion: Arc<crate::jobs::llm::CompleteFor> = Arc::new(move |_, _, _| {
            counted.fetch_add(1, Ordering::SeqCst);
            Ok(LlmResult {
                text: "{}".into(),
                model: None,
                usage: None,
            })
        });
        let engine =
            ProcessEngine::with_job_completion(host.clone(), Some(Seam::FlatEmbedder), &completion)
                .unwrap();
        Self {
            temp,
            base,
            host,
            engine,
            calls,
        }
    }

    fn workspace(&self) -> String {
        format!("workspace-dir:v1:{}", self.temp.path().display())
    }

    fn principal(&self) -> Value {
        json!({"agentId":"alpha","workspace":self.workspace(),
            "user":harness_user_principal("default-owner"),"channel":"telegram",
            "accountId":"fixture","chat":{"id":"fixture","kind":"direct"},"trust":"proved"})
    }

    fn grant(&self, job: JobName) -> JobAuthority {
        JobAuthority::from_host(
            self.host.as_ref(),
            job,
            &alpha(),
            serde_json::from_value(self.principal()).unwrap(),
            serde_json::from_value(json!({"origin":"cron","background":true})).unwrap(),
            RouteVocabulary::shared(),
        )
        .unwrap()
    }

    /// Stores cards of the owner; the first is the closest to every query.
    fn store(&self, cards: &[(&str, String)]) -> Vec<String> {
        let _opened = self.engine.open(&alpha()).unwrap();
        let identity = self.engine.embedding().identities().remove(0);
        let query = self
            .engine
            .embedding()
            .embed(
                &[QUERY.into()],
                EmbedKind::Query,
                &identity,
                &Cancel::never(),
            )
            .unwrap()
            .remove(0);
        let rows: Vec<_> = cards
            .iter()
            .enumerate()
            .map(|(index, (category, text))| {
                let mut vector = query.clone();
                // Each later card lies a little further from the query.
                let width = vector.len();
                vector[(index * 7 + 1) % width] += 0.05 * index as f32;
                let mut row = schema_defaults(vector);
                row.id = uuid::Uuid::from_u128(index as u128 + 1).to_string();
                row.agent_id = "alpha".into();
                row.stored_by = row.agent_id.clone();
                row.owner_user_id = harness_user_principal("default-owner");
                row.workspace_id = self.workspace();
                row.workspace_key = self.workspace();
                row.category = (*category).into();
                row.text = text.clone();
                row.summary = text.clone();
                row.created_at = (NOW - 7 * DAY).into();
                row
            })
            .collect();
        self.engine
            .live_stores
            .existing_private(self.grant(JobName::RemDream).request())
            .unwrap()
            .unwrap()
            .upsert(&rows)
            .unwrap();
        rows.into_iter().map(|row| row.id).collect()
    }

    /// The time limits are generous: over the default soft budget of 400 ms a recall leaves
    /// optional work out, and a slow machine would then look like a switch that is off.
    fn recall(&self) -> String {
        let result = methods::dispatch(
            &self.engine,
            "engine.recall",
            &json!({"query":{"query":QUERY,"principal":self.principal(),
                "agent":{"origin":"user","background":false},
                "budget":{"softMs":60_000,"hardMs":120_000}},"options":{"reranker":"off"}}),
            &Cancel::never(),
        )
        .unwrap();
        result["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|block| block["text"].as_str())
            .collect()
    }

    /// The reason of one manual run; a completed run has none.
    fn run(&self, job: JobName) -> Option<String> {
        self.engine
            .run_authorized_job(
                self.grant(job),
                serde_json::from_value(json!({"trigger":"manual"})).unwrap(),
                &Cancel::never(),
            )
            .unwrap()
            .reason
    }
}

const QUERY: &str = "What about the synthetic garden?";

fn alpha() -> AgentId {
    serde_json::from_value(json!("alpha")).unwrap()
}

/// A review with only a time of its own. The defaults stand beside it at one of its two places, and every reader that
/// materialized them again refused the configuration: no card was taken in any more.
#[test]
fn a_review_named_in_part_does_not_keep_cards_out() {
    let review = json!({"cron":"0 3 * * *","timezone":"Europe/Berlin"});
    for section in [
        json!({"morningReview":review}),
        json!({"eveningReview":review}),
        json!({"morningReview":review,"obsidianBridge":{"morningReview":review}}),
        json!({"obsidianBridge":{"eveningReview":review}}),
    ] {
        let fixture = Fixture::new(Some(section.clone()));
        let turn = json!({"agentId":"alpha","principal":fixture.principal(),
            "agent":{"origin":"user","background":false},"sessionKey":"agent:alpha:main",
            "runId":"run-1","incognito":false,"messages":[
                {"role":"user","content":"Please remember that the synthetic garden is watered on Thursday."},
                {"role":"assistant","content":"I recorded when the garden is watered."}]});
        let handle = fixture
            .engine
            .capture(
                serde_json::from_value(turn).unwrap(),
                serde_json::from_value(json!({})).unwrap(),
            )
            .unwrap();
        let result = handle.done.recv_timeout(Duration::from_secs(180)).unwrap();
        let result = serde_json::to_value(result).unwrap();
        assert!(result["stored"].as_u64() > Some(0), "{section}: {result}");
        assert!(
            fixture.recall().contains("watered on Thursday"),
            "{section}"
        );
    }
}

/// Every leaf of `value` as a JSON pointer.
fn leaves(value: &Value, path: String, out: &mut Vec<(String, Value)>) {
    match value.as_object() {
        Some(object) if !object.is_empty() => {
            for (key, child) in object {
                leaves(child, format!("{path}/{key}"), out);
            }
        }
        _ => out.push((path, value.clone())),
    }
}

fn same(left: &Value, right: &Value) -> bool {
    match (left.as_f64(), right.as_f64()) {
        (Some(left), Some(right)) => (left - right).abs() < f64::EPSILON,
        _ => left == right,
    }
}

#[test]
fn every_default_the_pin_materializes_reaches_the_composed_view() {
    let pin: Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/config/effective/empty.json"
    ))
    .unwrap();
    let mut expected = Vec::new();
    leaves(&pin["output"], String::new(), &mut expected);
    // Retired: the engine's configuration type has no such field.
    expected.retain(|(path, _)| path != "/forgetThreshold");
    assert!(expected.len() > 250, "{}", expected.len());
    let fixture = Fixture::new(None);
    let own = serde_json::to_value(fixture.host.config()).unwrap();
    let view = serde_json::to_value(fixture.engine.operations.host().config()).unwrap();
    let wrong: Vec<_> = expected
        .iter()
        .filter_map(|(path, pinned)| {
            // What the host names wins over the manifest default.
            let wanted = own.pointer(path).unwrap_or(pinned);
            let actual = view.pointer(path).unwrap_or(&Value::Null);
            (!same(actual, wanted)).then(|| format!("{path}: {actual} instead of {wanted}"))
        })
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
    // The consumers that materialize on their own see the same as before.
    assert_eq!(
        crate::config::effective_config(&view).unwrap(),
        crate::config::effective_config(&own).unwrap()
    );
}

/// Five canonical cards of sixty words each. A canonical card is never shown in full, and
/// sixty short words fit the 400 characters an ordinary record may show.
fn sixty_word_cards() -> Vec<(&'static str, String)> {
    ["a", "b", "c", "d", "e"]
        .into_iter()
        .map(|card| {
            let words: Vec<_> = (0..60).map(|n| format!("{card}{n:02}")).collect();
            ("canonical", words.join(" "))
        })
        .collect()
}

#[test]
fn recall_compresses_only_when_the_user_switches_it_on_and_with_the_users_budget() {
    let shown = |section: Option<Value>| {
        let fixture = Fixture::new(section);
        fixture.store(&sixty_word_cards());
        fixture.recall()
    };
    let untouched = shown(None);
    assert!(untouched.contains("a59"), "{untouched}");
    // The default budget of 240 words leaves 48 to each of the five cards.
    let switched_on = shown(Some(
        json!({"recall":{"semanticCompression":{"enabled":true}}}),
    ));
    assert!(switched_on.contains("a47"), "{switched_on}");
    assert!(!switched_on.contains("a48"), "{switched_on}");
    let small = shown(Some(
        json!({"recall":{"semanticCompression":{"enabled":true,"tokenBudget":20}}}),
    ));
    assert!(small.contains("a03"), "{small}");
    assert!(!small.contains("a04"), "{small}");
}

#[test]
fn model_dreams_run_only_when_the_user_switches_merging_on() {
    for job in [JobName::LightDream, JobName::RemDream] {
        let untouched = Fixture::new(None);
        assert_eq!(untouched.run(job).as_deref(), Some("no_llm_config"));
        assert_eq!(untouched.calls.load(Ordering::SeqCst), 0);
        let switched_on = Fixture::new(Some(json!({"merging":{"enabled":true}})));
        assert_ne!(switched_on.run(job).as_deref(), Some("no_llm_config"));
    }
}

#[test]
fn nightly_consolidation_runs_only_when_the_user_switches_it_on() {
    let skipped = Some("dailyConsolidation_disabled");
    let expired = |fixture: &Fixture| {
        let ids = fixture.store(&[("decision", "An expired synthetic note.".into())]);
        let store = fixture
            .engine
            .live_stores
            .existing_private(fixture.grant(JobName::ConsolidateDaily).request())
            .unwrap()
            .unwrap();
        let mut row = store.get(&ids[0]).unwrap().unwrap();
        row.expires_at = (NOW - DAY).into();
        store.upsert(std::slice::from_ref(&row)).unwrap();
        (store, row.id)
    };
    let untouched = Fixture::new(None);
    let (store, id) = expired(&untouched);
    assert_eq!(untouched.run(JobName::ConsolidateDaily).as_deref(), skipped);
    assert!(store.get(&id).unwrap().is_some());
    let switched_on = Fixture::new(Some(json!({"dailyConsolidation":{"enabled":true}})));
    let (store, id) = expired(&switched_on);
    assert_ne!(
        switched_on.run(JobName::ConsolidateDaily).as_deref(),
        skipped
    );
    assert!(store.get(&id).unwrap().is_none());
}

/// What the switch above leaves alone all the same: a card whose time is up is deleted in every nightly run,
/// without a model, and only with the grant of its person.
#[test]
fn a_card_whose_time_is_up_is_deleted_without_any_setting() {
    let fixture = Fixture::new(None);
    let cards = [
        "over",
        "protected",
        "of somebody else",
        "later",
        "without end",
    ];
    let ids = fixture.store(&cards.map(|what| ("decision", format!("A note, {what}."))));
    let store = fixture
        .engine
        .live_stores
        .existing_private(fixture.grant(JobName::AutoAcceptStale).request())
        .unwrap()
        .unwrap();
    let mut rows: Vec<_> = ids
        .iter()
        .map(|id| store.get(id).unwrap().unwrap())
        .collect();
    for row in &mut rows[..3] {
        row.expires_at = (NOW - 1).into();
    }
    rows[1].never_forget = 1.into();
    rows[2].owner_user_id = harness_user_principal("somebody-else");
    rows[3].expires_at = NOW.into();
    store.upsert(&rows).unwrap();
    for _ in 0..2 {
        assert_eq!(fixture.run(JobName::AutoAcceptStale), None);
        let there = ids.iter().map(|id| store.get(id).unwrap().is_some());
        assert_eq!(
            there.collect::<Vec<_>>(),
            [false, true, true, true, true],
            "{cards:?}"
        );
    }
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 0);
}

#[test]
fn recall_surfaces_patterns_only_when_the_user_switches_them_on() {
    let shown = |section: Option<Value>| {
        let fixture = Fixture::new(section);
        // A pattern is surfaced when at least two of its cards are recalled.
        let ids = fixture.store(&[
            ("decision", "The synthetic garden has a wall.".into()),
            ("fact", "Rainwater collects in a green barrel.".into()),
        ]);
        let file = fixture
            .base
            .join("_neo/workspaces")
            .join(Layout::for_key(&fixture.workspace()).canonical)
            .join("pattern-analysis.jsonl");
        crate::store::paths::secure_dir(file.parent().unwrap()).unwrap();
        let pattern = json!({"id":"Trellis","scope":"agent_private","agentId":"alpha",
            "workspaceKey":fixture.workspace(),
            "ownerUserId":harness_user_principal("default-owner"),"patternName":"Trellis",
            "description":"Trellis description","patternKey":"Trellis",
            "relatedTopics":["garden"],"participants":[],"memberCount":2,"memberIds":ids,
            "confidence":1,"trend":"neu","previousPatternId":null,
            "createdAt":"2026-01-12T12:00:00Z"});
        fs::write(file, format!("{pattern}\n")).unwrap();
        fixture.recall()
    };
    let untouched = shown(None);
    assert!(untouched.contains("synthetic garden"), "{untouched}");
    assert!(!untouched.contains("Trellis"), "{untouched}");
    let switched_on = shown(Some(
        json!({"continuityEngine":{"patternSurfacing":{"enabled":true}}}),
    ));
    assert!(switched_on.contains("Trellis"), "{switched_on}");
}

#[test]
fn the_tier_budget_reorders_recall_only_when_the_user_switches_it_on() {
    // The tier budget puts a project card before an ordinary note that matches better.
    let note_first = |section: Option<Value>| {
        let fixture = Fixture::new(section);
        fixture.store(&[
            ("fact", "Tomatoes grow beside the southern wall.".into()),
            ("project", "Rainwater collects in a green barrel.".into()),
        ]);
        let shown = fixture.recall();
        shown.find("Tomatoes").unwrap() < shown.find("Rainwater").unwrap()
    };
    assert!(note_first(None));
    assert!(!note_first(Some(
        json!({"recall":{"adaptiveBudget":{"enabled":true}}})
    )));
}
