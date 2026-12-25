//! The synthetic 7.29.3 installation behind the running engine: it opens, and recall refuses
//! with the named reason (R-RS2-0) until the engine evaluates chat origin and confidentiality.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "isolated fixture errors are fatal"
)]

#[allow(
    clippy::duplicate_mod,
    reason = "each unit suite mounts its own fixture"
)]
#[path = "../../tests/support/plugin_7293.rs"]
pub(super) mod plugin_7293;

use super::*;
use crate::{
    contract::testing::FakeHost,
    rpc::methods,
    store::{identity::canonical_identity, OpenMode, Store},
};
use std::{fs, path::Path};

/// Has no store of its own and reaches the installation only through the shared workspace pool.
const SHARED_ONLY_AGENT: &str = "agent-gamma";
const AGENTS: [&str; 3] = [
    plugin_7293::FRESH_AGENT,
    plugin_7293::MIGRATED_AGENT,
    SHARED_ONLY_AGENT,
];

/// An engine configured like the plugin installation, all agents in one workspace.
fn engine(root: &Path) -> (Arc<FakeHost>, ProcessEngine) {
    let host = Arc::new(FakeHost::new(
        root.join("state"),
        serde_json::from_value(json!({
            "baseDbPath":root.join("memory/lancedb-namespaced"),
            "neo":{"enabled":false}
        }))
        .unwrap(),
    ));
    host.set_now_ms(1_796_169_600_000);
    let workspace = root.join("workspace");
    fs::create_dir_all(&workspace).unwrap();
    for agent in AGENTS {
        host.set_workspace(&agent.parse().unwrap(), workspace.clone());
    }
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    (host, engine)
}

fn params(agent: &str) -> Value {
    json!({"query": {"query":"fixture garden raised beds",
        "principal":{"agentId":agent,"workspace":"workspace:v1:fixture","channel":"cli","accountId":"fixture",
            "chat":{"id":"fixture","kind":"direct"},"trust":"inferred"},
        "agent":{"origin":"user","background":false}}, "options":{"reranker":"off"}})
}

#[test]
fn the_engine_opens_the_installation_and_recall_refuses_by_name() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let (_host, engine) = engine(root);
    let space = engine.embedding().identities().remove(0).space.unwrap();
    let (identity, identity_json, identity_id) = canonical_identity(&space).unwrap();
    let workspace_identity = format!("workspace-dir:v1:{}", root.join("workspace").display());
    let fixture = plugin_7293::build(
        root,
        &plugin_7293::Setup {
            identity_json: &identity_json,
            identity_id: &identity_id,
            dimension: usize::try_from(identity.dimension.as_u64().unwrap()).unwrap(),
            workspace_identity: &workspace_identity,
            user_principal: "user:v1:fixture",
        },
    );
    for partition in &fixture.partitions {
        let store = Store::open(
            &fixture.base.join(&partition.relative),
            OpenMode::ReadOnly,
            Some(&identity),
        )
        .unwrap();
        assert!(store.carries_unverified_origin(), "{}", partition.store_id);
    }

    for agent in AGENTS {
        let refusal = methods::dispatch(&engine, "engine.recall", &params(agent), &Cancel::never())
            .unwrap_err();
        assert_eq!(
            (refusal.error, refusal.reason),
            ("E_NOT_AVAILABLE", "native-recall-origin-unverified"),
            "{agent}"
        );
    }
    assert!(!fixture.base.join(SHARED_ONLY_AGENT).exists());
}

/// Control: the same engine setup over a table the engine created itself is served, so the
/// refusal above comes from the plugin installation and not from the setup.
#[test]
fn the_same_setup_without_plugin_stores_is_served() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let (_host, engine) = engine(root);
    let space = engine.embedding().identities().remove(0).space.unwrap();
    let width = usize::try_from(space.dimension.as_u64().unwrap()).unwrap();
    let base = root.join("memory/lancedb-namespaced");
    drop(Store::create(&base.join(plugin_7293::FRESH_AGENT), &space, width).unwrap());
    for agent in AGENTS {
        methods::dispatch(&engine, "engine.recall", &params(agent), &Cancel::never())
            .unwrap_or_else(|error| panic!("{agent}: {}", error.reason));
    }
}
