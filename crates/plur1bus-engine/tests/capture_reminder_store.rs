//! Actual Lance rows and fail-closed reminder reuse; no dispatch or external API.
#![allow(clippy::unwrap_used, clippy::panic, reason = "integration assertions")]
#[allow(dead_code)]
mod capture_pipeline_support;
use plur1bus_engine::{
    capture::{
        reminder_request::Why,
        reminder_store::{reminder_key, ReminderCapture, ReminderInput, ReminderStore},
        row_builder,
    },
    context::harness_user_principal,
    contract::{AgentContext, Cancel, EmbedKind, EngineError, MemoryRow, Principal, StoreError},
    embedding::EmbeddingProvider,
    store::{
        tombstone::{content_fingerprint, TombstoneRegistry},
        OpenMode, RowFilter, StorePool,
    },
    text::{js::JsString, json::parse_json},
};
use serde_json::{json, Value};
use std::{fs, sync::Arc};
const TEXT: &str = "Bitte erinnere mich in 2 Minuten an den Testbericht.";
/// Node takes any sentence with a length of time in it for a reminder, and so its recorded case is one
/// nobody asked for.
const NODE_TEXT: &str = "Bitte Testbericht in 2 Minuten prüfen.";
const NOW: i64 = 1_710_000_000_000;
struct Fixture {
    dir: tempfile::TempDir,
    principal: Principal,
    stores: Arc<StorePool>,
    service: ReminderStore,
}
fn fixture() -> Fixture {
    configured(json!({}))
}
fn configured(config: Value) -> Fixture {
    let dir = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let workspace = dir.path().join("workspace");
    fs::create_dir(&workspace).unwrap();
    let host = Arc::new(capture_pipeline_support::Host::new(
        dir.path().join("state"),
        workspace.clone(),
        serde_json::from_value(config).unwrap(),
    ));
    let embedder = Arc::new(capture_pipeline_support::HashEmbedder::new(false));
    let stores = Arc::new(
        StorePool::open(
            &dir.path().join("stores"),
            OpenMode::ReadWrite,
            Some(embedder.identity()),
            8,
        )
        .unwrap(),
    );
    let principal=serde_json::from_value(json!({"agentId":"alpha","workspace":format!("workspace-dir:v1:{}",workspace.display()),"user":harness_user_principal("fixture-user"),"channel":"telegram","accountId":"fixture","chat":{"id":"fixture","kind":"direct"},"trust":"proved"})).unwrap();
    let service = ReminderStore::new(host, stores.clone(), embedder);
    Fixture {
        dir,
        principal,
        stores,
        service,
    }
}
fn agent() -> AgentContext {
    serde_json::from_value(json!({"origin":"user","background":false})).unwrap()
}
fn capture(f: &Fixture) -> Result<ReminderCapture, EngineError> {
    f.service.capture(
        &JsString::from(TEXT),
        "user",
        true,
        &f.principal,
        &agent(),
        &Cancel::never(),
    )
}
fn stored(result: ReminderCapture) -> (MemoryRow, bool) {
    match result {
        ReminderCapture::Stored { row, created } => (*row, created),
        _ => panic!("expected reminder"),
    }
}
/// The row as Node would have stored it: it leaves out whose reminder it is (R3 of the delivery) and where it
/// goes, and what follows from the text is that of its own case.
fn normalized(f: &Fixture, mut row: MemoryRow) -> String {
    let workspace = format!(
        "workspace-dir:v1:{}",
        f.dir.path().join("workspace").display()
    );
    assert_eq!(row.owner_user_id, harness_user_principal("fixture-user"));
    assert_eq!(row.agent_id, "alpha");
    assert_eq!([&row.workspace_id, &row.workspace_key], [&workspace; 2]);
    assert_eq!(row.source_url, r#"chat:["telegram","fixture","fixture"]"#);
    assert_eq!(row.text, TEXT);
    row.owner_user_id.clear();
    row.agent_id.clear();
    row.workspace_id.clear();
    row.source_url.clear();
    row.id = "volatile-id".into();
    row.workspace_key = "/fixture-workspace".into();
    row.text = NODE_TEXT.into();
    row.vector = capture_pipeline_support::HashEmbedder::new(false)
        .embed(&[NODE_TEXT.into()], EmbedKind::Query, &Cancel::never())
        .unwrap()
        .remove(0);
    row.reminder_key = reminder_key(
        "alpha",
        "/fixture-workspace",
        &JsString::from(NODE_TEXT),
        NOW + 120_000,
    );
    row_builder::to_node_json(&row).unwrap()
}
fn node() -> Value {
    serde_json::from_str(include_str!("fixtures/capture/golden/reminder-store.json")).unwrap()
}
#[test]
fn a_reminder_sentence_yields_actual_node_lance_columns_and_reuses_active_rows() {
    let golden = node();
    for kind in ["new", "duplicate", "terminal"] {
        let f = fixture();
        let first = stored(capture(&f).unwrap());
        assert!(first.1);
        if kind == "duplicate" {
            let second = stored(capture(&f).unwrap());
            assert!(!second.1);
            assert_eq!(second.0.id, first.0.id);
        }
        if kind == "terminal" {
            let mut row = first.0;
            row.reminder_status = "acknowledged".into();
            f.stores.get("alpha").unwrap().upsert(&[row]).unwrap();
            assert!(stored(capture(&f).unwrap()).1);
        }
        let case = golden["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["kind"] == kind)
            .unwrap();
        let mut actual = f
            .stores
            .get("alpha")
            .unwrap()
            .scan(&RowFilter::default(), 20)
            .unwrap()
            .into_iter()
            .map(|row| normalized(&f, row))
            .collect::<Vec<_>>();
        let mut expected = case["rowLines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        actual.sort();
        expected.sort();
        assert_eq!(actual, expected, "{kind}");
    }
}
#[test]
fn source_key_matches_node_and_parallel_native_captures_commit_only_one_row() {
    let golden = node();
    let case = golden["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["kind"] == "concurrent")
        .unwrap();
    assert_eq!(case["rowLines"].as_array().unwrap().len(), 2);
    let expected: Value = serde_json::from_str(case["rowLines"][0].as_str().unwrap()).unwrap();
    assert_eq!(
        reminder_key(
            "alpha",
            "/fixture-workspace",
            &JsString::from(NODE_TEXT),
            NOW + 120_000
        ),
        expected["reminderKey"]
    );
    let f = fixture();
    let results = std::thread::scope(|scope| {
        let workers = (0..4)
            .map(|_| scope.spawn(|| stored(capture(&f).unwrap())))
            .collect::<Vec<_>>();
        workers
            .into_iter()
            .map(|t| t.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert_eq!(results.iter().filter(|(_, created)| *created).count(), 1);
    assert!(results.iter().all(|(row, _)| row.id == results[0].0.id));
    assert_eq!(
        f.stores
            .get("alpha")
            .unwrap()
            .count(&RowFilter::default())
            .unwrap(),
        1
    );
}
#[test]
fn foreign_shared_and_invalidated_existing_rows_are_not_returned_or_replaced() {
    for kind in ["foreign-owner", "own-shared", "invalidated"] {
        let f = fixture();
        let (mut row, _) = stored(capture(&f).unwrap());
        match kind {
            "foreign-owner" => row.owner_user_id = harness_user_principal("somebody-else"),
            "own-shared" => row.scope = "user".into(),
            _ => row.epistemic_status = "invalidated".into(),
        }
        let store = f.stores.get("alpha").unwrap();
        store.upsert(std::slice::from_ref(&row)).unwrap();
        // The key names no person, so the same one of somebody else stands beside the own.
        let beside = kind == "foreign-owner";
        match capture(&f) {
            Ok(own) => assert!(beside && stored(own).1, "{kind}"),
            Err(_) => assert!(!beside, "{kind}"),
        }
        assert_eq!(
            row_builder::to_node_json(&store.get(&row.id).unwrap().unwrap()).unwrap(),
            row_builder::to_node_json(&row).unwrap()
        );
        let count = store.count(&RowFilter::default()).unwrap();
        assert_eq!(count, 1 + usize::from(beside), "{kind}");
    }
}
#[test]
fn tombstone_blocks_both_new_reminder_writes_and_reuse_of_an_unreconciled_row() {
    for existing in [false, true] {
        let f = fixture();
        if existing {
            capture(&f).unwrap();
        }
        let base = f.dir.path().join("stores");
        fs::create_dir_all(&base).unwrap();
        let marker = json!({"schemaVersion":1,"memoryId":"10000000-0000-4000-8000-000000000001","canonicalOriginId":"reminder-fixture","agentId":"alpha","scope":"agent-private","workspaceId":"","ownerUserId":"","status":"committed","contentFingerprint":content_fingerprint(TEXT)});
        TombstoneRegistry::new(&base, "alpha")
            .unwrap()
            .append(&parse_json(&marker.to_string()).unwrap())
            .unwrap();
        assert!(capture(&f).is_err());
        assert_eq!(
            f.stores
                .get("alpha")
                .unwrap()
                .count(&RowFilter::default())
                .unwrap(),
            usize::from(existing)
        );
    }
}
#[test]
fn failed_identity_cancel_and_ineligible_items_do_not_create_a_store() {
    let f = fixture();
    for role in ["assistant", "system"] {
        assert!(matches!(
            f.service
                .capture(
                    &JsString::from(TEXT),
                    role,
                    true,
                    &f.principal,
                    &agent(),
                    &Cancel::never()
                )
                .unwrap(),
            ReminderCapture::Skipped("not_from_a_person")
        ));
    }
    let cancel = Cancel::never();
    cancel.cancel();
    assert!(f
        .service
        .capture(
            &JsString::from(TEXT),
            "user",
            true,
            &f.principal,
            &agent(),
            &cancel
        )
        .is_err());
    let mut foreign = f.principal.clone();
    foreign.workspace = serde_json::from_value(json!("workspace-dir:v1:/foreign")).unwrap();
    assert!(f
        .service
        .capture(
            &JsString::from(TEXT),
            "user",
            true,
            &foreign,
            &agent(),
            &Cancel::never()
        )
        .is_err());
    assert!(!f.dir.path().join("stores").exists());
}

/// Only a clear request that a person makes alone with the agent sets a reminder, and a store is not even
/// opened for anything else.
#[test]
fn nothing_but_a_clear_request_of_a_person_alone_with_the_agent_is_stored() {
    let f = fixture();
    let capture = |text: &str, chat: &str, origin: &str| {
        let mut principal = serde_json::to_value(&f.principal).unwrap();
        principal["chat"]["kind"] = json!(chat);
        let agent = json!({"origin":origin,"background":origin != "user"});
        f.service
            .capture(
                &JsString::from(text),
                "user",
                true,
                &serde_json::from_value(principal).unwrap(),
                &serde_json::from_value(agent).unwrap(),
                &Cancel::never(),
            )
            .unwrap()
    };
    for (text, chat, origin, reason) in [
        (NODE_TEXT, "direct", "user", "no_request"),
        (
            "Ich hab dich gestern in 2 Minuten erinnert.",
            "direct",
            "user",
            "no_request",
        ),
        (TEXT, "group", "user", "group"),
        (TEXT, "channel", "user", "group"),
        (TEXT, "direct", "cron", "not_from_a_person"),
        (TEXT, "direct", "heartbeat", "not_from_a_person"),
    ] {
        match capture(text, chat, origin) {
            ReminderCapture::Skipped(why) => assert_eq!(why, reason, "{text} {chat} {origin}"),
            _ => panic!("{text} {chat} {origin}"),
        }
    }
    for (text, open, suggested) in [
        ("Erinnere mich an den Testbericht.", Why::Time, None),
        (
            "Erinnere mich in 2 Minuten.",
            Why::Topic,
            Some(NOW + 120_000),
        ),
        (
            "Erinnere mich in 2 Minuten an den Testbericht, falls ich da bin.",
            Why::Condition,
            Some(NOW + 120_000),
        ),
    ] {
        match capture(text, "direct", "user") {
            ReminderCapture::Asked { why, at } => {
                assert_eq!((why, at), (open, suggested), "{text}")
            }
            _ => panic!("{text}"),
        }
    }
    assert!(!f.dir.path().join("stores").exists());
}

/// Lengths of time count from the message and not from the end of the turn, and days are those of the
/// configured time zone. It is 2024-03-09 16:00 UTC; New York changes its clocks in the night that follows.
#[test]
fn a_reminder_is_due_when_the_person_who_wrote_the_message_expects_it() {
    const MINUTE: i64 = 60_000;
    let morning = "Erinnere mich morgen um 9 an den Testbericht.";
    for (zone, text, said_at, due) in [
        (
            "Europe/Zurich",
            TEXT,
            Some(NOW - 10 * MINUTE),
            Some(NOW - 8 * MINUTE),
        ),
        ("Europe/Zurich", TEXT, None, Some(NOW + 2 * MINUTE)),
        // A clock that runs ahead proves nothing.
        (
            "Europe/Zurich",
            TEXT,
            Some(NOW + 60 * MINUTE),
            Some(NOW + 2 * MINUTE),
        ),
        ("Europe/Zurich", morning, None, Some(NOW + 16 * 60 * MINUTE)),
        (
            "America/New_York",
            morning,
            None,
            Some(NOW + 21 * 60 * MINUTE),
        ),
        // An old conversation that is only now taken in sets off nothing.
        (
            "Europe/Zurich",
            TEXT,
            Some(NOW - 8 * 24 * 60 * MINUTE),
            None,
        ),
    ] {
        let f = configured(json!({ "timezone": zone }));
        let mut journal = EffectJournal {
            at: NOW,
            effects: Default::default(),
            stop_after_plan: false,
        };
        let input = ReminderInput {
            text: &JsString::from(text),
            role: "user",
            enabled: true,
            said_at,
            principal: &f.principal,
            agent: &agent(),
        };
        let found = f
            .service
            .capture_recoverable(input, 0, &mut journal, &Cancel::never())
            .unwrap();
        match (found, due) {
            (ReminderCapture::Stored { row, .. }, Some(due)) => {
                assert_eq!(
                    row.remind_at.as_i64(),
                    Some(due),
                    "{zone} {text} {said_at:?}"
                );
            }
            (ReminderCapture::Skipped("long_past"), None) => {}
            _ => panic!("{zone} {text} {said_at:?}"),
        }
    }
}

struct EffectJournal {
    at: i64,
    effects: std::collections::BTreeMap<usize, plur1bus_engine::capture::pipeline::ReminderEffect>,
    stop_after_plan: bool,
}
impl plur1bus_engine::capture::pipeline::CapturePostStore for EffectJournal {
    fn reference_time(&self) -> i64 {
        self.at
    }
    fn reminder(
        &self,
        position: usize,
    ) -> Option<plur1bus_engine::capture::pipeline::ReminderEffect> {
        self.effects.get(&position).cloned()
    }
    fn plan_reminder(
        &mut self,
        position: usize,
        effect: plur1bus_engine::capture::pipeline::ReminderEffect,
        _: &Cancel,
    ) -> Result<(), EngineError> {
        self.effects.insert(position, effect);
        if self.stop_after_plan {
            return Err(StoreError::Unavailable.into());
        }
        Ok(())
    }
    fn check(&self, cancel: &Cancel) -> Result<(), EngineError> {
        cancel.check()?;
        Ok(())
    }
}
#[test]
fn prepared_reminder_replays_one_original_id_and_preserves_terminal_acknowledgement() {
    for terminal in [
        "scheduled",
        "pending",
        "dispatching",
        "failed",
        "presented",
        "acknowledged",
        "cancelled",
    ] {
        let f = fixture();
        let mut journal = EffectJournal {
            at: NOW - 60_000,
            effects: Default::default(),
            stop_after_plan: true,
        };
        let call = |journal: &mut EffectJournal| {
            f.service.capture_recoverable(
                ReminderInput {
                    text: &JsString::from(TEXT),
                    role: "user",
                    enabled: true,
                    said_at: None,
                    principal: &f.principal,
                    agent: &agent(),
                },
                0,
                journal,
                &Cancel::never(),
            )
        };
        assert!(call(&mut journal).is_err());
        assert_eq!(
            f.stores
                .get("alpha")
                .unwrap()
                .count(&RowFilter::default())
                .unwrap(),
            0
        );
        let expected = journal.effects[&0].row.clone();
        assert_eq!(expected.remind_at.as_i64(), Some(NOW + 60_000));
        journal.stop_after_plan = false;
        let (row, created) = stored(call(&mut journal).unwrap());
        assert!(created);
        assert_eq!(row.id, expected.id);
        let mut current = row;
        current.reminder_status = terminal.into();
        if terminal == "acknowledged" {
            current.acknowledged_at = (NOW + 5_000).into();
        }
        if terminal == "cancelled" {
            current.cancelled_at = (NOW + 5_000).into();
        }
        f.stores.get("alpha").unwrap().upsert(&[current]).unwrap();
        let (replayed, created) = stored(call(&mut journal).unwrap());
        assert!(!created);
        assert_eq!(replayed.id, expected.id);
        assert_eq!(replayed.reminder_status, terminal);
        assert_eq!(
            f.stores
                .get("alpha")
                .unwrap()
                .count(&RowFilter::default())
                .unwrap(),
            1
        );
    }
}

/// A reminder an earlier version prepared, without its person, is written as it was prepared.
#[test]
fn a_prepared_reminder_without_a_person_is_finished_as_it_was_prepared() {
    let f = fixture();
    let mut journal = EffectJournal {
        at: NOW,
        effects: Default::default(),
        stop_after_plan: true,
    };
    let call = |journal: &mut EffectJournal| {
        f.service.capture_recoverable(
            ReminderInput {
                text: &JsString::from(TEXT),
                role: "user",
                enabled: true,
                said_at: None,
                principal: &f.principal,
                agent: &agent(),
            },
            0,
            journal,
            &Cancel::never(),
        )
    };
    assert!(call(&mut journal).is_err());
    journal.stop_after_plan = false;
    let row = &mut journal.effects.get_mut(&0).unwrap().row;
    row.owner_user_id.clear();
    row.agent_id.clear();
    row.workspace_id.clear();
    row.workspace_key = f.dir.path().join("workspace").display().to_string();
    let prepared = row_builder::to_node_json(row).unwrap();
    for created in [true, false] {
        let (row, new) = stored(call(&mut journal).unwrap());
        assert_eq!(new, created);
        assert_eq!(row_builder::to_node_json(&row).unwrap(), prepared);
    }
}

/// What was prepared for somebody else is not finished by this person's request.
#[test]
fn a_reminder_prepared_for_somebody_else_is_refused() {
    let f = fixture();
    let mut journal = EffectJournal {
        at: NOW,
        effects: Default::default(),
        stop_after_plan: true,
    };
    let call = |journal: &mut EffectJournal| {
        f.service.capture_recoverable(
            ReminderInput {
                text: &JsString::from(TEXT),
                role: "user",
                enabled: true,
                said_at: None,
                principal: &f.principal,
                agent: &agent(),
            },
            0,
            journal,
            &Cancel::never(),
        )
    };
    assert!(call(&mut journal).is_err());
    journal.stop_after_plan = false;
    let row = &mut journal.effects.get_mut(&0).unwrap().row;
    row.owner_user_id = harness_user_principal("somebody-else");
    assert!(matches!(
        call(&mut journal),
        Err(EngineError::Store(StoreError::Corrupt))
    ));
    let store = f.stores.get("alpha").unwrap();
    assert_eq!(store.count(&RowFilter::default()).unwrap(), 0);
}

fn registry(f: &Fixture, text: &str) -> std::path::PathBuf {
    let base = f.dir.path().join("stores");
    fs::create_dir_all(&base).unwrap();
    let marker = json!({"schemaVersion":1,"memoryId":"10000000-0000-4000-8000-000000000001","agentId":"alpha","scope":"agent-private","status":"committed","contentFingerprint":content_fingerprint(text)});
    TombstoneRegistry::new(&base, "alpha")
        .unwrap()
        .append(&parse_json(&marker.to_string()).unwrap())
        .unwrap()
}

/// The replay of a prepared reminder neither writes a forgotten one nor reuses its row.
#[test]
fn a_forgotten_reminder_is_neither_replayed_nor_reused() {
    for present in [false, true] {
        let f = fixture();
        let mut journal = EffectJournal {
            at: NOW - 60_000,
            effects: Default::default(),
            stop_after_plan: !present,
        };
        let call = |journal: &mut EffectJournal| {
            f.service.capture_recoverable(
                ReminderInput {
                    text: &JsString::from(TEXT),
                    role: "user",
                    enabled: true,
                    said_at: None,
                    principal: &f.principal,
                    agent: &agent(),
                },
                0,
                journal,
                &Cancel::never(),
            )
        };
        assert_eq!(call(&mut journal).is_ok(), present);
        journal.stop_after_plan = false;
        registry(&f, TEXT);
        assert!(matches!(
            call(&mut journal),
            Err(EngineError::Store(StoreError::TombstoneBlocked))
        ));
        let store = f.stores.get("alpha").unwrap();
        assert_eq!(
            store.count(&RowFilter::default()).unwrap(),
            usize::from(present)
        );
    }
}

/// A registry that cannot be read is an error of its own, not a forgotten reminder.
#[test]
fn an_unreadable_registry_refuses_a_reminder_with_a_store_error() {
    for existing in [false, true] {
        let f = fixture();
        if existing {
            capture(&f).unwrap();
        }
        let file = registry(&f, "Another forgotten text");
        fs::write(&file, "{}\n").unwrap();
        assert!(matches!(
            capture(&f),
            Err(EngineError::Store(StoreError::Corrupt))
        ));
    }
}

const PLUGIN: [&str; 4] = [
    "sessionKey",
    "embeddingTextMode",
    "sensitivity",
    "sensitivitySource",
];
/// `sessionKey`, `origin`, `sensitivity`, `sensitivitySource` of the only row.
async fn chat_columns(path: &std::path::Path) -> Vec<String> {
    use futures::TryStreamExt;
    use lancedb::query::{ExecutableQuery, QueryBase, Select};
    let names = ["sessionKey", "origin", "sensitivity", "sensitivitySource"];
    let batches = lancedb::connect(path.to_str().unwrap())
        .execute()
        .await
        .unwrap()
        .open_table("memories")
        .execute()
        .await
        .unwrap()
        .query()
        .select(Select::columns(&names))
        .execute()
        .await
        .unwrap()
        .try_collect::<Vec<_>>()
        .await
        .unwrap();
    let rows = batches
        .iter()
        .filter(|batch| batch.num_rows() > 0)
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].num_rows(), 1);
    names
        .map(|name| {
            let column = rows[0].column_by_name(name).unwrap();
            let texts = column.as_any().downcast_ref::<arrow_array::StringArray>();
            texts.unwrap().value(0).to_owned()
        })
        .to_vec()
}

/// On a table with plugin columns the prepared effect holds the chat columns too: what its replay
/// writes is what the first attempt would have written, not what could be worked out by then.
#[test]
fn a_prepared_reminder_replays_the_chat_it_was_prepared_with() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    for interrupted in [false, true] {
        let mut f = fixture();
        drop(f.stores.get("alpha").unwrap());
        let path = f.dir.path().join("stores/alpha");
        runtime.block_on(async {
            let table = lancedb::connect(path.to_str().unwrap())
                .execute()
                .await
                .unwrap()
                .open_table("memories")
                .execute()
                .await
                .unwrap();
            // The engine's own columns of these names go first: this is to be a plugin's table.
            table
                .drop_columns(&["sessionKey", "sensitivity", "sensitivitySource"])
                .await
                .unwrap();
            for name in PLUGIN {
                let value = if name == "embeddingTextMode" {
                    "'raw'"
                } else {
                    "''"
                };
                let added = vec![(name.to_owned(), value.to_owned())];
                table
                    .add_columns(
                        lancedb::table::NewColumnTransform::SqlExpressions(added),
                        None,
                    )
                    .await
                    .unwrap();
            }
        });
        let embedder = Arc::new(capture_pipeline_support::HashEmbedder::new(false));
        let root = f.dir.path();
        let host = Arc::new(capture_pipeline_support::Host::new(
            root.join("state"),
            root.join("workspace"),
            serde_json::from_value(json!({})).unwrap(),
        ));
        f.stores = Arc::new(
            StorePool::open(
                &root.join("stores"),
                OpenMode::ReadWrite,
                Some(embedder.identity()),
                8,
            )
            .unwrap(),
        );
        f.service = ReminderStore::new(host, f.stores.clone(), embedder);
        let mut journal = EffectJournal {
            at: NOW,
            effects: Default::default(),
            stop_after_plan: interrupted,
        };
        let call = |principal: &Principal, journal: &mut EffectJournal| {
            f.service.capture_recoverable(
                ReminderInput {
                    text: &JsString::from(TEXT),
                    role: "user",
                    enabled: true,
                    said_at: None,
                    principal,
                    agent: &agent(),
                },
                0,
                journal,
                &Cancel::never(),
            )
        };
        assert_eq!(call(&f.principal, &mut journal).is_err(), interrupted);
        if interrupted {
            journal.stop_after_plan = false;
            // As the admission record keeps it, and with the chat it could be recomputed to changed.
            let saved = serde_json::to_string(&journal.effects[&0]).unwrap();
            journal
                .effects
                .insert(0, serde_json::from_str(&saved).unwrap());
            let mut elsewhere = serde_json::to_value(&f.principal).unwrap();
            elsewhere["chat"]["id"] = json!("elsewhere");
            let elsewhere = serde_json::from_value(elsewhere).unwrap();
            assert!(stored(call(&elsewhere, &mut journal).unwrap()).1);
        }
        assert_eq!(
            runtime.block_on(chat_columns(&path)),
            [
                "agent:alpha:telegram:fixture:direct:fixture",
                "dm",
                "banal",
                "rules"
            ],
            "{interrupted}"
        );
    }
}
