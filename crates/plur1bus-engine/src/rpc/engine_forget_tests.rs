//! A forgotten text stays forgotten: `engine.memory.forget` followed by every process path that
//! writes card text, in every table layout the configuration admits.
#![allow(clippy::unwrap_used, reason = "isolated fixture errors are fatal")]

use super::*;
use crate::{
    context::{harness_user_principal, RequestContext},
    contract::testing::FakeHost,
    rpc::methods::{self, WireError},
    store::{
        tombstone::{content_fingerprint, TombstoneRegistry},
        OpenMode, RowFilter, RowPatch, Store,
    },
    text::json::parse_json,
};
use std::path::{Path, PathBuf};

const SECRET: &str =
    "Please remember that the archive test project always uses green labels for completed builds.";
const OTHER: &str = "The backup of the test project runs every night at two.";
const REPLY: &str = "I recorded the green labels convention.";
const PROMOTED_ID: &str = "11111111-1111-4111-8111-111111111111";
const FOREIGN_ID: &str = "77777777-7777-4777-8777-777777777777";

/// Where one configuration keeps its tables, relative to the fixture root.
#[derive(Clone, Copy, Debug)]
struct Layout {
    base: &'static str,
    namespaced: bool,
    generation: bool,
    tables: &'static str,
}

/// One module per admitted layout, so a failure names it.
macro_rules! layouts {
    ($($(#[$doc:meta])* $name:ident: $base:literal, $namespaced:literal, $generation:literal, $tables:literal;)*) => {$(
        $(#[$doc])*
        mod $name {
            use super::*;
            const LAYOUT: Layout = Layout {
                base: $base,
                namespaced: $namespaced,
                generation: $generation,
                tables: $tables,
            };
            #[test]
            fn a_forgotten_text_is_not_captured_again() {
                not_captured_again(LAYOUT);
            }
            #[test]
            fn a_forgotten_text_is_not_imported_again() {
                not_imported_again(LAYOUT);
            }
            #[test]
            fn a_card_is_not_corrected_to_a_forgotten_text() {
                not_corrected_to(LAYOUT);
            }
            #[test]
            fn a_forgotten_card_is_not_promoted() {
                not_promoted(LAYOUT);
            }
            #[test]
            fn the_pooled_store_refuses_a_forgotten_text() {
                refused_by_the_pooled_store(LAYOUT);
            }
            #[test]
            fn every_registry_above_the_table_counts() {
                every_registry_counts(LAYOUT);
            }
            #[test]
            fn an_unrelated_deletion_never_blocks() {
                unrelated_deletion(LAYOUT);
            }
        }
    )*};
}
layouts! {
    flat: "state/db", false, false, "state/db";
    named: "state/db", true, false, "state/db/current";
    /// The configured path may already end in the writer namespace.
    named_leaf: "state/db/current", true, false, "state/db/current";
    /// What an embedding switch leaves behind: `reembedding.activeGeneration`.
    generation: "state/db", false, true, "state/db/generations/selected";
    named_generation: "state/db", true, true, "state/db/generations/selected/current";
    named_leaf_generation:
        "state/db/current", true, true, "state/db/generations/selected/current";
}
const FLAT: Layout = Layout {
    base: "state/db",
    namespaced: false,
    generation: false,
    tables: "state/db",
};

struct Fixture {
    _temp: tempfile::TempDir,
    root: PathBuf,
    layout: Layout,
    engine: ProcessEngine,
    identity: VectorSpaceIdentity,
}

fn host(root: &Path, config: &Value) -> Arc<FakeHost> {
    let host = Arc::new(FakeHost::new(
        root.join("host-state"),
        serde_json::from_value(config.clone()).unwrap(),
    ));
    let workspace = root.join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    host.set_workspace(&"agent".parse().unwrap(), workspace);
    host.set_now_ms(1_768_305_600_000);
    host
}

impl Fixture {
    fn new(layout: Layout) -> Self {
        Self::with(layout, &json!({"neo":{"enabled":false}}))
    }

    fn with(layout: Layout, extra: &Value) -> Self {
        let temp =
            tempfile::tempdir_in(std::fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let root = temp.path().to_owned();
        let base = root.join(layout.base);
        // The flat test embedder resembles every text to every other; no write is a duplicate.
        let mut config = json!({"baseDbPath":base,"duplicateThreshold":1.01});
        for (key, value) in extra.as_object().unwrap() {
            config[key] = value.clone();
        }
        if layout.namespaced {
            config["namespaces"] = json!({"activeWriteNamespace":"current"});
        }
        let control = ProcessEngine::new(host(&root, &config), Some(Seam::FlatEmbedder)).unwrap();
        let envelope = control.embedding().identities().remove(0);
        drop(control);
        if layout.generation {
            let generation = if layout.tables.ends_with("/current") {
                root.join(layout.tables).parent().unwrap().to_owned()
            } else {
                root.join(layout.tables)
            };
            std::fs::create_dir_all(&base).unwrap();
            std::fs::create_dir_all(&generation).unwrap();
            std::fs::write(
                generation.join("generation.json"),
                serde_json::to_vec(&json!({"schemaVersion":1,"generation":"selected",
                    "fingerprintId":envelope.fingerprint_id,"dimensions":envelope.dimensions,
                    "tables":{"agent/memories":{"sourceVersion":"1","sourceRows":0,"writtenRows":0}}}))
                .unwrap(),
            )
            .unwrap();
            config["reembedding"] = json!({"activeGeneration":"selected",
                "fingerprintId":envelope.fingerprint_id,"dimensions":envelope.dimensions});
        }
        let engine = ProcessEngine::new(host(&root, &config), Some(Seam::FlatEmbedder)).unwrap();
        Self {
            _temp: temp,
            root,
            layout,
            engine,
            identity: envelope.space.unwrap(),
        }
    }

    fn store(&self) -> Store {
        Store::open(
            &self.root.join(self.layout.tables).join("agent"),
            OpenMode::ReadWrite,
            Some(&self.identity),
        )
        .unwrap()
    }

    fn rows(&self, text: &str) -> Vec<MemoryRow> {
        self.store()
            .scan(&RowFilter::default(), 100)
            .unwrap()
            .into_iter()
            .filter(|row| row.text == text)
            .collect()
    }

    /// Every persisted column of one row.
    fn stored(&self, id: &str) -> Value {
        serde_json::to_value(self.store().get(id).unwrap().unwrap()).unwrap()
    }

    fn live(&self, text: &str) -> usize {
        self.rows(text)
            .iter()
            .filter(|row| row.status == "active")
            .count()
    }

    fn call(&self, method: &str, request: &Value) -> Result<Value, WireError> {
        methods::dispatch(&self.engine, method, request, &Cancel::never())
    }

    fn capture(&self, run: &str, messages: &Value) -> Value {
        let turn = serde_json::from_value(json!({"agentId":"agent","principal":caller()["p"],
            "agent":caller()["a"],"sessionKey":"agent:agent:main","runId":run,
            "incognito":false,"messages":messages}))
        .unwrap();
        let handle = self
            .engine
            .capture(turn, serde_json::from_value(json!({})).unwrap())
            .unwrap();
        let result = handle.done.recv_timeout(Duration::from_secs(60)).unwrap();
        serde_json::to_value(result).unwrap()
    }

    fn forget(&self, id: &str) {
        let mut request = caller();
        request["id"] = json!(id);
        let receipt = self.call("engine.memory.forget", &request).unwrap();
        assert_eq!(receipt["alreadyForgotten"], false, "{:?}", self.layout);
    }

    /// A proved caller with a Neo partition, as promotion requires.
    fn owner(&self) -> Value {
        let mut request = caller();
        let context = RequestContext::build(
            &serde_json::from_value(request["p"].clone()).unwrap(),
            &serde_json::from_value(request["a"].clone()).unwrap(),
            host(&self.root, &json!({})).as_ref(),
        )
        .unwrap();
        request["p"]["workspace"] = json!(context.workspace_key);
        request["p"]["trust"] = json!("proved");
        request["p"]["channel"] = json!("telegram");
        request["p"]["user"] = json!(harness_user_principal("synthetic-owner"));
        request
    }

    fn import(&self, text: &str) -> Value {
        let mut request = caller();
        request["a"]["origin"] = json!("system");
        request["req"] = json!({"agentId":"agent","principal":request["p"],"dryRun":false,
            "importRunId":"fixture-run","cards":[{"idempotencyKey":"note-1","text":text,
            "kind":"fact","provenance":"imported","sourceRef":"fixture:note","createdAt":5_000}]});
        self.call("engine.memory.import", &request).unwrap()
    }

    fn correct(&self, id: &str, text: &str) -> Result<Value, WireError> {
        let mut request = caller();
        request["id"] = json!(id);
        request["newText"] = json!(text);
        self.call("engine.memory.correct", &request)
    }
}

fn caller() -> Value {
    json!({"p":{"agentId":"agent","workspace":"workspace:v1:fixture","channel":"cli",
        "accountId":"fixture","chat":{"id":"fixture","kind":"direct"},"trust":"inferred"},
        "a":{"origin":"user","background":false}})
}

fn said(user: &str) -> Value {
    json!([{"role":"user","content":user},{"role":"assistant","content":REPLY}])
}

/// A committed deletion of `text` in the registry beside `base`, as `forget` records it.
fn bury(base: &Path, text: &str) -> PathBuf {
    let registry = TombstoneRegistry::new(base, "agent").unwrap();
    let row = json!({"schemaVersion":1,"tombstoneId":uuid::Uuid::new_v4(),"memoryId":FOREIGN_ID,
        "canonicalOriginId":FOREIGN_ID,"agentId":"agent","scope":"agent-private",
        "status":"committed","deletedAt":"2026-01-01T00:00:00.000Z",
        "contentFingerprint":content_fingerprint(text)});
    registry
        .append(&parse_json(&row.to_string()).unwrap())
        .unwrap()
}

/// A fixture whose only card with [`SECRET`] was captured and then forgotten.
fn forgotten(layout: Layout) -> Fixture {
    let f = Fixture::new(layout);
    assert_eq!(f.capture("run-1", &said(SECRET))["stored"], 2);
    assert_eq!(f.capture("run-other", &said(OTHER))["stored"], 2);
    let id = f.rows(SECRET).remove(0).id;
    f.forget(&id);
    assert_eq!(f.live(SECRET), 0);
    f
}

fn not_captured_again(layout: Layout) {
    let f = forgotten(layout);
    // The reply was not forgotten and is stored; the forgotten text is not.
    assert_eq!(
        f.capture("run-2", &said(SECRET)),
        json!({"stored":1,"skipped":1})
    );
    assert_eq!(f.live(SECRET), 0);
    f.engine.close(None).unwrap();
}

fn not_imported_again(layout: Layout) {
    let f = forgotten(layout);
    let imported = f.import(SECRET);
    assert_eq!(imported["created"], 0.0, "{imported}");
    assert_eq!(imported["cards"][0]["reason"], "tombstone-blocked");
    assert_eq!(f.live(SECRET), 0);
    assert_eq!(f.import("The office opens at eight.")["created"], 1.0);
    f.engine.close(None).unwrap();
}

fn not_corrected_to(layout: Layout) {
    let f = forgotten(layout);
    let other = f.rows(OTHER).remove(0).id;
    assert!(f.correct(&other, SECRET).is_err());
    assert_eq!(f.live(SECRET), 0);
    assert_eq!(f.live(OTHER), 1, "the refused correction changes nothing");
    assert!(f.correct(&other, "The backup runs at three.").is_ok());
    f.engine.close(None).unwrap();
}

fn not_promoted(layout: Layout) {
    let f = Fixture::with(layout, &json!({"neo":{},"schicht15":{"enabled":true}}));
    f.capture("run-1", &said(OTHER));
    let mut row = f.rows(OTHER).remove(0);
    row.id = PROMOTED_ID.into();
    row.text = SECRET.into();
    row.summary = SECRET.into();
    f.store().upsert(&[row]).unwrap();
    let mut request = f.owner();
    request["id"] = json!(PROMOTED_ID);
    f.call("engine.memory.forget", &request).unwrap();
    request["req"] = json!({"ids":[PROMOTED_ID]});
    let promoted = f.call("engine.memory.promote", &request).unwrap();
    assert_eq!(promoted["items"][0]["outcome"], "skipped", "{promoted}");
    assert_eq!(promoted["items"][0]["reason"], "not-found", "{promoted}");
    let knowledge = f.root.join("workspace/memory/KNOWLEDGE.md");
    assert!(!knowledge.exists() || !std::fs::read_to_string(knowledge).unwrap().contains(SECRET));
    f.engine.close(None).unwrap();
}

/// The write guard of the store itself, which jobs and merges rely on.
fn refused_by_the_pooled_store(layout: Layout) {
    let f = forgotten(layout);
    let row = f.rows(SECRET).remove(0);
    let store = f
        .engine
        .live_stores
        .recall_pools()
        .unwrap()
        .write_store("agent")
        .unwrap();
    let mut again = row.clone();
    again.id = uuid::Uuid::new_v4().to_string();
    assert_eq!(
        store.upsert(&[again.clone()]),
        Err(StoreError::TombstoneBlocked)
    );
    again.text = "An unrelated note.".into();
    again.summary = again.text.clone();
    store.upsert(&[again.clone()]).unwrap();
    let rewrite = RowPatch {
        text: Some(SECRET.into()),
        ..RowPatch::default()
    };
    assert_eq!(
        store.patch(&again.id, &rewrite),
        Err(StoreError::TombstoneBlocked)
    );
    // A patch that leaves the text alone still reaches the forgotten row.
    let deleted = RowPatch {
        status: Some("deleted".into()),
        ..RowPatch::default()
    };
    store.patch(&row.id, &deleted).unwrap();
    f.engine.close(None).unwrap();
}

/// A registry that an earlier layout of the same tables wrote keeps its effect: every
/// `_tombstones` directory from the table up to the sibling of the store root counts.
fn every_registry_counts(layout: Layout) {
    let tables = Path::new(layout.tables);
    let bases = tables
        .ancestors()
        .take_while(|path| *path != Path::new("state"));
    for base in bases {
        let f = Fixture::new(layout);
        f.capture("run-1", &said(OTHER));
        let file = bury(&f.root.join(base), SECRET);
        assert_eq!(
            f.capture("run-2", &said(SECRET)),
            json!({"stored":1,"skipped":1}),
            "{}",
            base.display()
        );
        assert_eq!(f.live(SECRET), 0);
        // A registry that cannot be read as a whole refuses every text.
        std::fs::write(&file, "{\"schemaVersion\":1}\n").unwrap();
        assert_eq!(
            f.capture("run-3", &said(SECRET))["stored"],
            0,
            "{}",
            base.display()
        );
        f.engine.close(None).unwrap();
    }
}

fn unrelated_deletion(layout: Layout) {
    let f = Fixture::new(layout);
    bury(&f.root.join(layout.base), OTHER);
    assert_eq!(f.capture("run-1", &said(SECRET))["stored"], 2);
    assert_eq!(f.live(SECRET), 1);
    f.engine.close(None).unwrap();
}

/// Reopen the settled turn in the replay journal, as an earlier interruption left it.
fn unsettle(f: &Fixture, ids: &[String]) {
    let path = f.root.join(f.layout.base).join("_capture-turns/agent.json");
    let mut journal: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let entries = journal["entries"].as_array_mut().unwrap();
    assert_eq!(entries.len(), 1);
    entries[0]["pending"] = json!(ids);
    std::fs::write(&path, serde_json::to_vec(&journal).unwrap()).unwrap();
}

/// Rows without an owner of an unsettled turn are replaced by its replay, but only while no
/// row of the turn was forgotten, archived, deleted or replaced.
#[test]
fn a_replay_never_revives_a_retired_row() {
    let status = |status: &str| {
        Some(RowPatch {
            status: Some(status.into()),
            ..RowPatch::default()
        })
    };
    let restored = Some(RowPatch {
        status: Some("active".into()),
        epistemic_status: Some("observed".into()),
        ..RowPatch::default()
    });
    let invalidated = Some(RowPatch {
        epistemic_status: Some("invalidated".into()),
        ..RowPatch::default()
    });
    for (name, forget, patch) in [
        ("untouched", false, None),
        ("forgotten", true, None),
        // A restored backup brings the row back while its deletion record stays.
        ("forgotten and restored", true, restored),
        ("archived", false, status("archived")),
        ("deleted", false, status("deleted")),
        ("superseded", false, status("superseded")),
        ("invalidated", false, invalidated),
    ] {
        for retired in [REPLY, SECRET] {
            let f = Fixture::new(FLAT);
            assert_eq!(f.capture("run-1", &said(SECRET))["stored"], 2);
            let kept = if retired == REPLY { SECRET } else { REPLY };
            let (kept, retired) = (f.rows(kept).remove(0), f.rows(retired).remove(0));
            assert!(retired.owner_user_id.is_empty() && retired.agent_id.is_empty());
            if forget {
                f.forget(&retired.id);
            }
            if let Some(patch) = &patch {
                f.store().patch(&retired.id, patch).unwrap();
            }
            let before = f.stored(&retired.id);
            unsettle(&f, &[kept.id.clone(), retired.id.clone()]);

            let replay = f.capture("run-1", &said(SECRET));
            if name == "untouched" {
                assert_eq!(replay, json!({"stored":2,"skipped":0}));
                assert!(f.store().get(&retired.id).unwrap().is_none());
                assert_eq!((f.live(SECRET), f.live(REPLY)), (1, 1));
            } else {
                assert_eq!(replay["stored"], 0, "{name}: {replay}");
                assert!(!replay["reason"].is_null(), "{name}: {replay}");
                assert_eq!(f.stored(&retired.id), before, "{name}");
                assert_eq!(f.rows(&retired.text).len(), 1, "{name}");
                // The other row of the turn is not lost either.
                assert_eq!(
                    f.stored(&kept.id),
                    serde_json::to_value(&kept).unwrap(),
                    "{name}"
                );
            }
            f.engine.close(None).unwrap();
        }
    }
}
