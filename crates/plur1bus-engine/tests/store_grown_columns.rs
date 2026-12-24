//! Tables whose baseline columns an older plugin version appended with `addColumns`: the store
//! reads and writes exactly the proven forms and refuses every other one.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "fixture assertions"
)]

#[path = "support/plugin_7293.rs"]
mod plugin_7293;
use arrow_schema::{DataType, Field, Schema};
use lancedb::table::NewColumnTransform;
use plugin_7293::{Grown, Setup, GROWN_ACTIVE, GROWN_ROWS};
use plur1bus_engine::{
    contract::{Cancel, StoreError, VectorSpaceIdentity},
    ops::reembedding::backend::{BackendConfig, GenerationBackend},
    store::{
        fragment_compactor::OptimizePlan, identity::canonical_identity,
        lance::fragment_optimize::OptimizeRun, OpenMode, RowFilter, RowPatch, Store,
    },
};
use serde_json::json;
use std::{path::Path, sync::Arc};

const DIM: usize = 4;

struct Built {
    scratch: tempfile::TempDir,
    identity: VectorSpaceIdentity,
    tables: Vec<Grown>,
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
    let tables = plugin_7293::build_grown(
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
        scratch,
        identity,
        tables,
    }
}

impl Built {
    fn table(&self, stage: &str) -> &Grown {
        self.tables.iter().find(|t| t.stage == stage).unwrap()
    }
    fn open(&self, path: &Path, mode: OpenMode) -> Result<Store, StoreError> {
        Store::open(path, mode, Some(&self.identity))
    }
}

const ID_OLD: &str = "00000000-0000-4000-8000-000000000051";
const ID_NEW: &str = "00000000-0000-4000-8000-000000000052";

fn schema_text(store: &Store) -> String {
    store.schema_text()
}

#[test]
fn every_grown_form_is_read_and_keeps_the_origin_lock() {
    let built = built();
    for table in &built.tables {
        let store = built
            .open(&table.path, OpenMode::ReadOnly)
            .unwrap_or_else(|e| panic!("{}: {e:?}", table.stage));
        let all = RowFilter::default();
        assert_eq!(store.count(&all).unwrap(), GROWN_ROWS, "{}", table.stage);
        let active = RowFilter {
            status: Some("active".into()),
            ..Default::default()
        };
        assert_eq!(
            store.count(&active).unwrap(),
            GROWN_ACTIVE,
            "{}",
            table.stage
        );
        assert_eq!(store.scan(&all, 10).unwrap().len(), GROWN_ROWS);
        let old = store.get(ID_OLD).unwrap().unwrap();
        assert!(!old.confirmed);
        let new = store.get(ID_NEW).unwrap().unwrap();
        assert!(new.confirmed, "{}", table.stage);
        assert_eq!(new.half_life_days.as_f64(), Some(45.), "{}", table.stage);
        assert!(store.carries_unverified_origin(), "{}", table.stage);
        assert!(store.origin_unverified_now().unwrap(), "{}", table.stage);
        let text = schema_text(&store);
        // The two 7.x seed rows already had every number column; they only lack text columns.
        let half_life = if table.stage.starts_with("v7") {
            "halfLifeDays\tFloat64\ttrue"
        } else {
            "halfLifeDays\tInt64\tfalse"
        };
        assert!(text.contains(half_life), "{}: {text}", table.stage);
        assert!(text.contains("chunkGroupId\tUtf8\tfalse"), "{text}");
        let confirmed = if table.adapter_first {
            "confirmed\tInt64\tfalse"
        } else if table.stage == "stock" {
            "confirmed\tBoolean\tfalse"
        } else {
            "confirmed\tBoolean\ttrue"
        };
        assert!(text.contains(confirmed), "{}: {text}", table.stage);
    }
}

#[test]
fn whole_numbers_are_written_and_the_table_keeps_its_form() {
    let built = built();
    for table in &built.tables {
        let store = built.open(&table.path, OpenMode::ReadWrite).unwrap();
        let before = schema_text(&store);
        store
            .patch(
                ID_NEW,
                &RowPatch {
                    half_life_days: Some(90.),
                    confirmed: Some(false),
                    summary: Some("red door".into()),
                    ..Default::default()
                },
            )
            .unwrap_or_else(|e| panic!("{}: {e:?}", table.stage));
        let mut row = store.get(ID_NEW).unwrap().unwrap();
        assert_eq!(row.half_life_days.as_f64(), Some(90.));
        assert!(!row.confirmed);
        // Merge: rewrite the row and add a new one.
        row.confirmed = true;
        row.half_life_days = serde_json::Number::from_f64(120.).unwrap();
        let mut added = row.clone();
        added.id = "00000000-0000-4000-8000-000000000055".into();
        store.upsert(&[row, added]).unwrap();
        assert_eq!(store.count(&RowFilter::default()).unwrap(), GROWN_ROWS + 1);
        assert!(store.get(ID_NEW).unwrap().unwrap().confirmed);
        assert_eq!(store.delete(&[ID_OLD]).unwrap(), 1);
        let plan = OptimizePlan {
            cleanup_ago_ms: 3_600_000,
            timeout_ms: 20_000,
            max_attempts: 1,
            retry_delay_ms: 1,
        };
        assert_eq!(
            store.optimize_fragments(&plan, &Cancel::never()),
            OptimizeRun::Compacted,
            "{}",
            table.stage
        );
        let compacted = store.get(ID_NEW).unwrap().unwrap();
        assert!(compacted.confirmed);
        assert_eq!(compacted.half_life_days.as_f64(), Some(120.));
        drop(store);
        let again = built.open(&table.path, OpenMode::ReadOnly).unwrap();
        assert_eq!(schema_text(&again), before, "{}", table.stage);
    }
}

/// `halfLifeDays` in an integer column is rounded to the nearest whole day, at least one, for
/// an upsert and for a patch alike. A decimal column keeps the value.
#[test]
fn half_life_is_stored_in_whole_days_where_the_column_is_an_integer() {
    let built = built();
    for table in &built.tables {
        let store = built.open(&table.path, OpenMode::ReadWrite).unwrap();
        let before = schema_text(&store);
        let decimal = table.stage.starts_with("v7");
        for (given, whole) in [(40.5, 41.), (40.4, 40.), (0.2, 1.), (600., 600.)] {
            let expected = if decimal { given } else { whole };
            let patch = RowPatch {
                half_life_days: Some(given),
                ..Default::default()
            };
            store.patch(ID_NEW, &patch).unwrap();
            let row = store.get(ID_NEW).unwrap().unwrap();
            assert_eq!(
                row.half_life_days.as_f64(),
                Some(expected),
                "{} patch {given}",
                table.stage
            );
            let mut row = row;
            row.half_life_days = serde_json::Number::from_f64(given).unwrap();
            store.upsert(&[row]).unwrap();
            assert_eq!(
                store.get(ID_NEW).unwrap().unwrap().half_life_days.as_f64(),
                Some(expected),
                "{} upsert {given}",
                table.stage
            );
        }
        assert_eq!(schema_text(&store), before, "{}", table.stage);
    }
}

#[test]
fn a_fraction_for_another_integer_column_is_refused_by_name_and_changes_nothing() {
    let built = built();
    let table = built.table("stock");
    let store = built.open(&table.path, OpenMode::ReadWrite).unwrap();
    let before = store.get(ID_NEW).unwrap().unwrap();
    let refused = Err(StoreError::FractionalValue {
        column: "retrievalCount",
    });
    let patch = RowPatch {
        retrieval_count: Some(1.5),
        ..Default::default()
    };
    assert_eq!(store.patch(ID_NEW, &patch), refused);
    let mut row = before.clone();
    row.retrieval_count = serde_json::Number::from_f64(1.5).unwrap();
    assert_eq!(store.upsert(&[row]), refused);
    let after = store.get(ID_NEW).unwrap().unwrap();
    assert_eq!(
        serde_json::to_value(after).unwrap(),
        serde_json::to_value(before).unwrap()
    );
}

/// Changes one column of a grown table and expects the store to refuse it.
fn refused_after(stage: &str, change: impl FnOnce(&lancedb::Table, &tokio::runtime::Runtime)) {
    let built = built();
    let path = built.table(stage).path.clone();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let table = runtime.block_on(async {
        lancedb::connect(path.to_str().unwrap())
            .execute()
            .await
            .unwrap()
            .open_table("memories")
            .execute()
            .await
            .unwrap()
    });
    change(&table, &runtime);
    assert!(matches!(
        built.open(&path, OpenMode::ReadOnly),
        Err(StoreError::Corrupt)
    ));
    drop(built.scratch);
}

fn replace(table: &lancedb::Table, runtime: &tokio::runtime::Runtime, name: &str, sql: &str) {
    runtime.block_on(async {
        table.drop_columns(&[name]).await.unwrap();
        table
            .add_columns(
                NewColumnTransform::SqlExpressions(vec![(name.into(), sql.into())]),
                None,
            )
            .await
            .unwrap();
    });
}

#[test]
fn forms_the_history_does_not_show_stay_refused() {
    // A decimal column appended as an integer.
    refused_after("stock", |t, r| replace(t, r, "memoryStrength", "1"));
    // A text column appended as a number.
    refused_after("stock", |t, r| replace(t, r, "summary", "0"));
    // An integer column appended as a boolean.
    refused_after("stock", |t, r| replace(t, r, "expiresAt", "false"));
    // A column no version ever appended.
    refused_after("stock", |t, r| replace(t, r, "category", "'other'"));
    // A missing baseline column.
    refused_after("stock", |t, r| {
        r.block_on(t.drop_columns(&["validFrom"])).unwrap();
    });
    // A nullable integer column: `addColumns` with a literal never yields one.
    refused_after("v7.12.63", |t, r| {
        r.block_on(async {
            t.drop_columns(&["replayCount"]).await.unwrap();
            let nullable = Schema::new(vec![Field::new("replayCount", DataType::Int64, true)]);
            t.add_columns(NewColumnTransform::AllNulls(Arc::new(nullable)), None)
                .await
                .unwrap();
        });
    });
}

#[test]
fn confirmed_as_an_integer_takes_only_zero_and_one() {
    let built = built();
    let path = built.table("v1").path.clone();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        lancedb::connect(path.to_str().unwrap())
            .execute()
            .await
            .unwrap()
            .open_table("memories")
            .execute()
            .await
            .unwrap()
            .update()
            .only_if(format!("id = '{ID_NEW}'"))
            .column("confirmed", "2")
            .execute()
            .await
            .unwrap();
    });
    let store = built.open(&path, OpenMode::ReadOnly).unwrap();
    assert_eq!(store.get(ID_NEW).map(drop), Err(StoreError::Corrupt));
}

/// Re-embedding copies every column but the vector: the new generation keeps the grown form,
/// the values and the origin lock.
#[test]
fn reembedding_keeps_the_grown_form_and_the_origin_lock() {
    for stage in ["stock", "v1", "v7.12.63", "v7.20.10"] {
        let built = built();
        let root = built.scratch.path().canonicalize().unwrap();
        let active = root.join("active");
        std::fs::create_dir(&active).unwrap();
        std::fs::rename(&built.table(stage).path, active.join("agent-grown")).unwrap();
        let cancel = Cancel::never();
        let backend = GenerationBackend::new(BackendConfig {
            state_root: root.join("state"),
            active_root: active.clone(),
            active_shared_base: active.clone(),
            namespace: None,
            active_generation: "active".into(),
            active_selection: json!({"mode":"generation","generation":"active"}),
            active_fingerprint: json!({"provider":"openai","model":"fixture","dimensions":DIM}),
            active_secret_ref: None,
            config_revision: None,
        })
        .unwrap();
        let inventory = backend.inventory(&cancel).unwrap();
        let id = "agent-grown/memories";
        let mut rows = backend.read_source(id, 0, 10, &cancel).unwrap();
        for row in &mut rows {
            row["vector"] = json!([0.6, 0.8]);
        }
        backend
            .create_generation(
                "target",
                Some("fixture-fingerprint"),
                2,
                inventory[0]["tables"].as_array().unwrap(),
                None,
                &cancel,
            )
            .unwrap();
        backend
            .write_target("target", id, &rows, &cancel)
            .unwrap_or_else(|e| panic!("{stage}: {e:?}"));
        backend.validate("target", &cancel).unwrap();
        let source = Store::open(
            &active.join("agent-grown"),
            OpenMode::ReadOnly,
            Some(&built.identity),
        )
        .unwrap();
        let target = Store::open(
            &root.join("state/generations/target/agent-grown"),
            OpenMode::ReadOnly,
            None,
        )
        .unwrap_or_else(|e| panic!("{stage}: {e:?}"));
        // The new generation here was made without an identity table.
        let memories = |text: String| {
            text.lines()
                .take_while(|line| *line != "[_embedding_identity]")
                .filter(|line| !line.starts_with("vector\t"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        assert_eq!(
            memories(target.schema_text()),
            memories(source.schema_text()),
            "{stage}"
        );
        let new = target.get(ID_NEW).unwrap().unwrap();
        assert!(new.confirmed);
        assert_eq!(new.half_life_days.as_f64(), Some(45.));
        assert!(target.origin_unverified_now().unwrap(), "{stage}");
    }
}
