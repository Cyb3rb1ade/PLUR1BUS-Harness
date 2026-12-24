//! The synthetic 7.29.3 installation (`fixtures/plugin-7293`) as the Rust store reads it.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "fixture assertions"
)]

#[path = "support/plugin_7293.rs"]
mod plugin_7293;
use plugin_7293::{Fixture, Partition, Setup, FRESH_AGENT, MIGRATED_AGENT};
use plur1bus_engine::{
    contract::VectorSpaceIdentity,
    store::{
        identity::canonical_identity, row::arrow_schema, tombstone::TombstoneRegistry,
        IdentityStatus, OpenMode, RowFilter, Store,
    },
};
use serde_json::{json, Value};
use std::{fs, path::Path};

const DIM: usize = 4;

struct Built {
    _scratch: tempfile::TempDir,
    identity: VectorSpaceIdentity,
    fixture: Fixture,
}

fn built() -> Built {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    let (identity, json, id) = canonical_identity(
        &serde_json::from_value(json!({
            "provider":"local-transformers", "model":"fixture-space", "revision":"1",
            "dimension":DIM, "normalization":"l2", "prefixScheme":"[]", "instruction":"",
            "dtype":"float32", "tokenCap":null, "pooling":"mean", "artifacts":[]
        }))
        .unwrap(),
    )
    .unwrap();
    let fixture = plugin_7293::build(
        &root,
        &Setup {
            identity_json: &json,
            identity_id: &id,
            dimension: DIM,
            workspace_identity: "workspace:v1:fixture",
            user_principal: "user:v1:fixture",
        },
    );
    Built {
        _scratch: scratch,
        identity,
        fixture,
    }
}

fn open(built: &Built, partition: &Partition) -> Store {
    Store::open(
        &built.fixture.base.join(&partition.relative),
        OpenMode::ReadOnly,
        Some(&built.identity),
    )
    .unwrap_or_else(|error| panic!("{}: {error:?}", partition.store_id))
}

fn count(store: &Store, status: Option<&str>) -> usize {
    store
        .count(&RowFilter {
            status: status.map(str::to_owned),
            ..Default::default()
        })
        .unwrap()
}

fn schema_file() -> Value {
    serde_json::from_str(plugin_7293::SCHEMA_JSON).unwrap()
}

fn names(list: &str) -> Vec<String> {
    schema_file()[list]
        .as_array()
        .unwrap()
        .iter()
        .map(|column| column["name"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn every_partition_opens_with_the_expected_rows_and_the_unverified_origin_mark() {
    let built = built();
    assert_eq!(built.fixture.partitions.len(), 4);
    for partition in &built.fixture.partitions {
        let store = open(&built, partition);
        let id = &partition.store_id;
        assert!(
            matches!(store.identity_status(), IdentityStatus::Verified),
            "{id}"
        );
        assert!(store.carries_unverified_origin(), "{id}");
        assert_eq!(count(&store, None), partition.physical, "{id}");
        assert_eq!(count(&store, Some("active")), partition.active, "{id}");
        assert_eq!(count(&store, Some("archived")), partition.archived, "{id}");
        assert_eq!(
            count(&store, Some("superseded")),
            partition.superseded,
            "{id}"
        );
        assert_eq!(count(&store, Some("deleted")), partition.deleted, "{id}");
    }
}

#[test]
fn the_reminder_and_the_chunk_group_decode() {
    let built = built();
    let store = open(
        &built,
        built.fixture.partition(&format!("agent:{FRESH_AGENT}")),
    );
    let reminder = store
        .get("00000000-0000-4000-8000-000000000002")
        .unwrap()
        .unwrap();
    assert_eq!(reminder.text, "Water the fixture garden.");
    let chunk = store
        .get_record("00000000-0000-4000-8000-000000000003")
        .unwrap()
        .unwrap();
    assert_eq!(chunk.row.agent_id, FRESH_AGENT);
}

#[test]
fn the_two_layout_forms_differ_in_order_and_nullability() {
    let built = built();
    let baseline = arrow_schema(DIM).unwrap();
    let appended = names("migrationAppend");
    let fresh = open(
        &built,
        built.fixture.partition(&format!("agent:{FRESH_AGENT}")),
    )
    .arrow_schema();
    let migrated = open(
        &built,
        built.fixture.partition(&format!("agent:{MIGRATED_AGENT}")),
    )
    .arrow_schema();

    // Fresh: the seed order of the schema file, all nullable, the baseline interleaved.
    let order: Vec<_> = fresh.fields().iter().map(|f| f.name().clone()).collect();
    assert_eq!(order, names("columns"));
    assert!(fresh.fields().iter().all(|f| f.is_nullable()));
    let without_plugin: Vec<_> = fresh
        .fields()
        .iter()
        .filter(|f| !appended.contains(f.name()))
        .cloned()
        .collect();
    assert_eq!(without_plugin, baseline.fields().to_vec());

    // Migrated: the baseline first, then the appended columns, not nullable.
    let (head, tail) = migrated.fields().split_at(baseline.fields().len());
    assert_eq!(head, &baseline.fields()[..]);
    assert_eq!(
        tail.iter().map(|f| f.name().clone()).collect::<Vec<_>>(),
        appended
    );
    assert!(tail.iter().all(|f| !f.is_nullable()));
}

fn json_lines(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn the_companion_data_is_in_the_plugins_places() {
    let built = built();
    let fixture = &built.fixture;
    let tombstones = TombstoneRegistry::new(&fixture.base, FRESH_AGENT).unwrap();
    assert_eq!(
        tombstones.path(),
        fixture
            .memory
            .join("_tombstones")
            .join(format!("{FRESH_AGENT}.jsonl"))
    );
    let read = tombstones.read(false).unwrap();
    assert_eq!(
        (read.tombstones.len(), read.corrupt_lines, read.invalid),
        (1, 0, 0)
    );

    assert!(fixture
        .memory
        .join("_proposals")
        .join(FRESH_AGENT)
        .join(format!("{}.json", plugin_7293::PROPOSAL_ID))
        .is_file());
    let neo = fixture
        .base
        .join("_neo/workspaces")
        .join(plugin_7293::neo_workspace_dir("fixture-workspace"));
    assert_eq!(json_lines(&neo.join("turn-journal.jsonl")).len(), 2);
    assert_eq!(json_lines(&neo.join("memory-candidates.jsonl")).len(), 1);
    assert!(fixture
        .base
        .join("_media")
        .join(FRESH_AGENT)
        .join("memories.lance")
        .is_dir());
    assert_eq!(
        fs::read_dir(fixture.base.join("_semantic-lens"))
            .unwrap()
            .count(),
        2
    );
    assert!(fixture
        .workspace
        .join("memory/episodes/2026/12/2026-12-01-fixture-episode.md")
        .is_file());
    assert_eq!(
        json_lines(
            &fixture
                .workspace
                .join(".adaptive-learning/merge-proposals.jsonl")
        )
        .len(),
        1
    );
}
