//! Cross-runtime store compatibility and persistence invariants.
#![allow(clippy::unwrap_used, clippy::expect_used)]
use plur1bus_engine::contract::{StoreError, VectorSpaceIdentity};
use plur1bus_engine::store::{
    IdentityStatus, OpenMode, RowFilter, Store, StorePool, StoreSchemaVersion,
};
use std::path::PathBuf;
fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/store-v1")
}
struct Scratch {
    _guard: tempfile::TempDir,
    path: PathBuf,
}
impl Scratch {
    fn path(&self) -> &std::path::Path {
        &self.path
    }
}
fn copied_fixture(name: &str) -> Scratch {
    fn copy(source: &std::path::Path, target: &std::path::Path) {
        std::fs::create_dir_all(target).unwrap();
        for entry in std::fs::read_dir(source).unwrap() {
            let entry = entry.unwrap();
            let destination = target.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy(&entry.path(), &destination);
            } else {
                std::fs::copy(entry.path(), destination).unwrap();
            }
        }
    }
    let temporary = tempfile::tempdir().unwrap();
    copy(&fixture().with_file_name(name), temporary.path());
    let path = temporary.path().canonicalize().unwrap();
    Scratch {
        _guard: temporary,
        path,
    }
}
fn identity() -> VectorSpaceIdentity {
    serde_json::from_str(&std::fs::read_to_string(fixture().join("identity.json")).unwrap())
        .unwrap()
}
#[test]
fn the_fixture_opens_and_lists_twelve_rows() {
    let temporary = copied_fixture("store-v1");
    let store = Store::open(temporary.path(), OpenMode::ReadOnly, Some(&identity())).unwrap();
    assert_eq!(store.schema_version(), StoreSchemaVersion::V1);
    assert!(matches!(store.identity_status(), IdentityStatus::Verified));
    assert_eq!(store.count(&RowFilter::default()).unwrap(), 12);
    assert_eq!(store.scan(&RowFilter::default(), 100).unwrap().len(), 12);
    assert_eq!(
        store.schema_text(),
        std::fs::read_to_string(fixture().join("schema.txt")).unwrap()
    );
}
#[test]
fn a_node_row_cut_inside_an_emoji_reads_back_as_u_fffd() {
    let temporary = copied_fixture("store-surrogate");
    let store = Store::open(temporary.path(), OpenMode::ReadOnly, None).unwrap();
    let rows = store.scan(&RowFilter::default(), 2).unwrap();
    assert_eq!(rows.len(), 1);
    assert!(
        rows[0].text.ends_with('\u{fffd}'),
        "captured text must end at the Arrow UTF-8 replacement boundary"
    );
}

fn writable() -> (Scratch, Store) {
    let temporary = copied_fixture("store-v1");
    let store = Store::open(temporary.path(), OpenMode::ReadWrite, Some(&identity())).unwrap();
    (temporary, store)
}
fn appended_rows(store: &Store) -> Vec<plur1bus_engine::contract::MemoryRow> {
    let prototype = store.scan(&RowFilter::default(), 1).unwrap().remove(0);
    (0..5)
        .map(|index| {
            let mut row = prototype.clone();
            row.id = format!("10000000-0000-4000-8000-{:012}", index + 1);
            row.text = format!("Rust committed fact {index}");
            row
        })
        .collect()
}
fn node(arguments: &[&str]) -> serde_json::Value {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let result = std::process::Command::new("node")
        .arg(root.join("crates/plur1bus-engine/tests/node/roundtrip-check.mjs"))
        .args(arguments)
        .current_dir(root.join("packages/core"))
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "Node round trip failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    serde_json::from_slice(&result.stdout).unwrap()
}
#[test]
fn rust_appends_and_node_reads_them_back() {
    let (temporary, store) = writable();
    let rows = appended_rows(&store);
    store.upsert(&rows).unwrap();
    let result = node(&[temporary.path().to_str().unwrap(), "17"]);
    assert_eq!(result["identityStatus"], "verified");
    for row in rows {
        assert!(result["ids"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!(row.id)));
    }
}
#[test]
fn node_appends_and_rust_reads_them_back() {
    let (temporary, store) = writable();
    store.upsert(&appended_rows(&store)).unwrap();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let status = std::process::Command::new("node")
        .arg(root.join("crates/plur1bus-engine/tests/fixtures/store-v1/make.mjs"))
        .args(["--append", temporary.path().to_str().unwrap()])
        .current_dir(root.join("packages/core"))
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(store.count(&RowFilter::default()).unwrap(), 22);
    assert!(store
        .get("20000000-0000-4000-8000-000000000005")
        .unwrap()
        .is_some());
}
/// The origin columns the engine gives a table (R-RS27-1) stand in nobody's way: the pinned Node engine
/// reads and writes a table it made itself after the step, and the table stays the engine's own.
#[test]
fn node_reads_and_writes_a_table_with_the_engines_origin_columns() {
    let copied = copied_fixture("store-v1");
    let scratch = tempfile::tempdir().unwrap();
    let base = scratch.path().canonicalize().unwrap();
    let path = base.join("agent");
    std::fs::rename(copied.path(), &path).unwrap();
    let pool = StorePool::open(&base, OpenMode::ReadWrite, Some(&identity()), 2).unwrap();
    let store = pool.get("agent").unwrap();
    assert_eq!(store.arrow_schema().fields().len(), 72);
    store.upsert(&appended_rows(&store)).unwrap();
    assert_eq!(node(&[path.to_str().unwrap(), "17"])["count"], 17);
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let status = std::process::Command::new("node")
        .arg(root.join("crates/plur1bus-engine/tests/fixtures/store-v1/make.mjs"))
        .args(["--append", path.to_str().unwrap()])
        .current_dir(root.join("packages/core"))
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(store.count(&RowFilter::default()).unwrap(), 22);
    assert!(!store.origin_unverified_now().unwrap());
    let written = store.get("20000000-0000-4000-8000-000000000005").unwrap();
    store.upsert(&[written.unwrap()]).unwrap();
}
#[test]
fn a_write_is_visible_only_after_commit() {
    let (temporary, first) = writable();
    let second = Store::open(temporary.path(), OpenMode::ReadOnly, None).unwrap();
    assert_eq!(second.count(&RowFilter::default()).unwrap(), 12);
    first.upsert(&appended_rows(&first)).unwrap();
    assert_eq!(second.count(&RowFilter::default()).unwrap(), 17);
}
#[test]
fn read_only_refuses_writes() {
    let temporary = copied_fixture("store-v1");
    let store = Store::open(temporary.path(), OpenMode::ReadOnly, None).unwrap();
    assert!(matches!(
        store.upsert(&appended_rows(&store)),
        Err(StoreError::ReadOnly)
    ));
    assert!(matches!(
        store.delete(&["10000000-0000-4000-8000-000000000001"]),
        Err(StoreError::ReadOnly)
    ));
}
#[test]
fn an_identity_mismatch_refuses_read_write_and_allows_read_only() {
    let temporary = copied_fixture("store-v1");
    let mut wrong = identity();
    wrong.model.push_str("-wrong");
    assert!(matches!(
        Store::open(temporary.path(), OpenMode::ReadWrite, Some(&wrong)),
        Err(StoreError::IdentityMismatch)
    ));
    assert!(matches!(
        Store::open(temporary.path(), OpenMode::ReadOnly, Some(&wrong))
            .unwrap()
            .identity_status(),
        IdentityStatus::Mismatch { .. }
    ));
}
#[test]
fn the_distance_is_the_squared_l2_of_lance() {
    let (_temporary, store) = writable();
    let mut rows = appended_rows(&store);
    rows.truncate(2);
    rows[0].vector = vec![0.; 384];
    rows[0].vector[1] = 1.;
    rows[1].vector = vec![0.; 384];
    rows[1].vector[0] = -1.;
    store.upsert(&rows).unwrap();
    let filter = RowFilter {
        ids: Some(rows.iter().map(|row| row.id.clone()).collect()),
        ..RowFilter::default()
    };
    let mut query = vec![0.; 384];
    query[0] = 1.;
    let found = store.search(&query, 2, &filter).unwrap();
    assert_eq!(found[0].row.id, rows[0].id);
    assert_eq!(found[0].distance, 2.);
    assert_eq!(found[1].row.id, rows[1].id);
    assert_eq!(found[1].distance, 4.);
}
#[test]
fn workspace_filter_matches_the_exact_windows_path() {
    let (_temporary, store) = writable();
    let mut rows = appended_rows(&store);
    rows.truncate(2);
    let workspace = r"workspace-dir:v1:C:\Users\O'Brien\agent";
    rows[0].workspace_id = workspace.into();
    rows[1].workspace_id = workspace.replace('\\', "\\\\");
    store.upsert(&rows).unwrap();
    let filter = RowFilter {
        workspace_id: Some(workspace.into()),
        ..RowFilter::default()
    };
    let found = store.scan(&filter, 2).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, rows[0].id);
    assert_eq!(store.count(&filter).unwrap(), 1);
}

#[test]
fn search_orders_by_distance_and_honours_the_filter() {
    let (_temporary, store) = writable();
    let mut rows = appended_rows(&store);
    rows.truncate(2);
    rows[0].agent_id = "filtered".into();
    rows[1].agent_id = "filtered".into();
    rows[0].vector = vec![0.; 384];
    rows[0].vector[1] = 1.;
    rows[1].vector = vec![0.; 384];
    rows[1].vector[0] = 1.;
    store.upsert(&rows).unwrap();
    let filter = RowFilter {
        agent_id: Some("filtered".into()),
        ..RowFilter::default()
    };
    let mut query = vec![0.; 384];
    query[0] = 1.;
    let found = store.search(&query, 20, &filter).unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].row.id, rows[1].id);
    let patch = plur1bus_engine::store::RowPatch {
        text: Some("Patched Rust text".into()),
        ..Default::default()
    };
    store.patch(&rows[1].id, &patch).unwrap();
    assert_eq!(
        store.get(&rows[1].id).unwrap().unwrap().text,
        "Patched Rust text"
    );
    assert_eq!(store.delete(&[&rows[1].id]).unwrap(), 1);
    assert_eq!(store.count(&filter).unwrap(), 1);
}

#[test]
fn a_derived_lexical_table_and_index_do_not_change_the_node_reader() {
    use std::sync::Arc;
    let (temporary, store) = writable();
    store.upsert(&appended_rows(&store)).unwrap();
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let connection = lancedb::connect(temporary.path().to_str().unwrap())
            .execute()
            .await
            .unwrap();
        let schema = Arc::new(arrow_schema::Schema::new(vec![
            arrow_schema::Field::new("id", arrow_schema::DataType::Utf8, true),
            arrow_schema::Field::new("terms", arrow_schema::DataType::Utf8, true),
        ]));
        let batch = arrow_array::RecordBatch::try_new(
            schema.clone(),
            vec![
                Arc::new(arrow_array::StringArray::from(vec!["derived"])),
                Arc::new(arrow_array::StringArray::from(vec![
                    "fixture lexical terms",
                ])),
            ],
        )
        .unwrap();
        let table = connection
            .create_table(
                "_lexical",
                arrow_array::RecordBatchIterator::new(vec![Ok(batch)], schema),
            )
            .execute()
            .await
            .unwrap();
        table
            .create_index(&["terms"], lancedb::index::Index::FTS(Default::default()))
            .execute()
            .await
            .unwrap();
    });
    assert_eq!(
        node(&[temporary.path().to_str().unwrap(), "17"])["identityStatus"],
        "verified"
    );
    assert_eq!(store.arrow_schema().fields().len(), 69);
}
#[test]
fn the_sync_store_boundary_is_safe_inside_another_tokio_runtime() {
    let temporary = copied_fixture("store-v1");
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let store = Store::open(temporary.path(), OpenMode::ReadOnly, None).unwrap();
        assert_eq!(store.count(&RowFilter::default()).unwrap(), 12);
        drop(store);
    });
}
#[test]
fn filters_quote_node_literals_and_parse_the_same_suffix_grammar() {
    use plur1bus_engine::store::filter::sql_string;
    assert_eq!(sql_string("O'Brien\\archive"), "'O''Brien\\archive'");
    let parsed=RowFilter::parse("Projekt Müller cat:Work aus:chat wichtig:0.7junk seit:2026-01-01 bis:2026-01-02 mood:neutral");
    assert!(parsed.errors.is_empty());
    assert_eq!(parsed.topic, "Projekt Müller");
    assert_eq!(parsed.filter.category.as_deref(), Some("work"));
    assert_eq!(parsed.filter.source.as_deref(), Some("dm"));
    assert_eq!(parsed.filter.min_importance, Some(0.7));
    assert_eq!(parsed.filter.since, Some(1767225600000));
    assert_eq!(parsed.filter.until, Some(1767398399999));
    let ambiguous = RowFilter::parse("topic from:chat cat:work");
    assert_eq!(ambiguous.topic, "topic from:chat");
    assert_eq!(ambiguous.errors.len(), 1);
    assert_eq!(
        RowFilter {
            ids: Some(vec!["bad' OR true".into()]),
            ..Default::default()
        }
        .to_sql()
        .unwrap(),
        "false"
    );
}

/// More ids than a filter takes are refused by every read. Leaving some out would look like rows that are
/// not there.
#[test]
fn a_filter_with_too_many_ids_is_an_error() {
    let (_temporary, store) = writable();
    let filter = |count: u128| RowFilter {
        ids: Some(
            (1..=count)
                .map(|n| uuid::Uuid::from_u128(n).to_string())
                .collect(),
        ),
        ..RowFilter::default()
    };
    assert_eq!(filter(100).to_sql().unwrap().matches('-').count(), 400);
    assert_eq!(store.count(&filter(100)), Ok(0));
    assert_eq!(filter(101).to_sql(), Err(StoreError::InvalidInput));
    assert_eq!(store.count(&filter(101)), Err(StoreError::InvalidInput));
    assert!(store.scan(&filter(101), 1).is_err());
    assert!(store.search(&vec![0.; 384], 1, &filter(101)).is_err());
}

#[test]
fn create_writes_the_identity_row_the_node_engine_expects() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().canonicalize().unwrap().join("base/a1");
    let store = Store::create(&path, &identity(), 384).unwrap();
    assert_eq!(store.count(&RowFilter::default()).unwrap(), 0);
    assert_eq!(store.schema_version(), StoreSchemaVersion::V1);
    assert_eq!(
        node(&[path.to_str().unwrap(), "0"])["identityStatus"],
        "verified"
    );
    let fixture = copied_fixture("store-v1");
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        for table in ["memories.lance", "_embedding_identity.lance"] {
            let rust = lance::Dataset::open(path.join(table).to_str().unwrap())
                .await
                .unwrap();
            let node = lance::Dataset::open(fixture.path().join(table).to_str().unwrap())
                .await
                .unwrap();
            assert_eq!(
                rust.manifest().data_storage_format,
                node.manifest().data_storage_format,
                "storage version differs for {table}"
            );
            assert_eq!(
                rust.manifest_location().naming_scheme,
                node.manifest_location().naming_scheme,
                "manifest naming differs for {table}"
            );
            assert_eq!(
                rust.manifest().reader_feature_flags,
                node.manifest().reader_feature_flags,
                "reader flags differ for {table}"
            );
            assert_eq!(
                rust.manifest().writer_feature_flags,
                node.manifest().writer_feature_flags,
                "writer flags differ for {table}"
            );
            let rust_connection = lancedb::connect(path.to_str().unwrap())
                .execute()
                .await
                .unwrap();
            let node_connection = lancedb::connect(fixture.path().to_str().unwrap())
                .execute()
                .await
                .unwrap();
            let name = table.trim_end_matches(".lance");
            assert_eq!(
                rust_connection
                    .open_table(name)
                    .execute()
                    .await
                    .unwrap()
                    .list_indices()
                    .await
                    .unwrap()
                    .len(),
                node_connection
                    .open_table(name)
                    .execute()
                    .await
                    .unwrap()
                    .list_indices()
                    .await
                    .unwrap()
                    .len(),
                "index options differ for {table}"
            );
        }
    });
}
#[test]
fn a_legacy_store_without_version_reports_legacy0() {
    let temporary = copied_fixture("store-v1");
    std::fs::remove_file(temporary.path().join("_schema.json")).unwrap();
    assert_eq!(
        Store::open(temporary.path(), OpenMode::ReadOnly, None)
            .unwrap()
            .schema_version(),
        StoreSchemaVersion::Legacy0
    );
}
#[test]
fn a_missing_read_only_store_is_not_created() {
    let temporary = tempfile::tempdir().unwrap();
    let missing = temporary.path().join("absent");
    assert!(Store::open(&missing, OpenMode::ReadOnly, None).is_err());
    assert!(!missing.exists());
}
#[cfg(unix)]
#[test]
fn a_symlinked_store_directory_is_refused() {
    let fixture = copied_fixture("store-v1");
    let temporary = tempfile::tempdir().unwrap();
    let alias = temporary.path().join("alias");
    std::os::unix::fs::symlink(fixture.path(), &alias).unwrap();
    assert!(matches!(
        Store::open(&alias, OpenMode::ReadOnly, None),
        Err(StoreError::UntrustedPath)
    ));
}

#[test]
fn concurrent_patches_of_different_columns_preserve_both_changes() {
    use plur1bus_engine::store::RowPatch;
    let (temporary, first) = writable();
    let second = Store::open(temporary.path(), OpenMode::ReadWrite, None).unwrap();
    let prototype = appended_rows(&first).remove(0);
    for iteration in 0..8 {
        first.upsert(std::slice::from_ref(&prototype)).unwrap();
        let barrier = std::sync::Barrier::new(2);
        let text = format!("Concurrent partial update {iteration}");
        std::thread::scope(|scope| {
            let a = scope.spawn(|| {
                barrier.wait();
                first.patch(
                    &prototype.id,
                    &RowPatch {
                        text: Some(text.clone()),
                        ..Default::default()
                    },
                )
            });
            let b = scope.spawn(|| {
                barrier.wait();
                second.patch(
                    &prototype.id,
                    &RowPatch {
                        status: Some("archived".into()),
                        ..Default::default()
                    },
                )
            });
            a.join().unwrap().unwrap();
            b.join().unwrap().unwrap();
        });
        let row = first.get(&prototype.id).unwrap().unwrap();
        assert_eq!(row.text, text);
        assert_eq!(row.status, "archived");
    }
}

#[test]
fn a_promoted_large_utf8_column_remains_readable_and_writable() {
    let temporary = copied_fixture("store-v1");
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let connection = lancedb::connect(temporary.path().to_str().unwrap())
            .execute()
            .await
            .unwrap();
        let table = connection.open_table("memories").execute().await.unwrap();
        table
            .alter_columns(&[lancedb::table::ColumnAlteration::new("text".into())
                .cast_to(arrow_schema::DataType::LargeUtf8)])
            .await
            .unwrap();
    });
    let store = Store::open(temporary.path(), OpenMode::ReadWrite, None).unwrap();
    store.upsert(&appended_rows(&store)).unwrap();
    assert_eq!(
        node(&[temporary.path().to_str().unwrap(), "17"])["textType"],
        "LargeUtf8"
    );
}
#[test]
fn a_node_row_with_null_columns_reads_with_the_node_defaults() {
    // Every Lance column is nullable and Node treats NULL as the column's default. One such row
    // must neither fail every read nor drop out of the active filter.
    let temporary = copied_fixture("store-v1");
    let active = RowFilter {
        status: Some("active".into()),
        memory_kind: Some("memory".into()),
        ..Default::default()
    };
    let store = Store::open(temporary.path(), OpenMode::ReadOnly, None).unwrap();
    let before = store.count(&active).unwrap();
    let row = store.scan(&active, 1).unwrap().remove(0);
    drop(store);
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let connection = lancedb::connect(temporary.path().to_str().unwrap())
            .execute()
            .await
            .unwrap();
        let table = connection.open_table("memories").execute().await.unwrap();
        let mut update = table.update().only_if(format!("id = '{}'", row.id));
        for column in [
            "importance",
            "category",
            "status",
            "memoryKind",
            "createdAt",
            "confirmed",
        ] {
            update = update.column(column, "NULL");
        }
        update.execute().await.unwrap();
    });
    let store = Store::open(temporary.path(), OpenMode::ReadOnly, None).unwrap();
    assert_eq!(store.scan(&RowFilter::default(), 100).unwrap().len(), 12);
    let read = store.get(&row.id).unwrap().unwrap();
    assert_eq!(read.importance.as_f64(), Some(0.5));
    assert_eq!(read.category, "");
    assert_eq!(read.status, "active");
    assert_eq!(read.memory_kind, "memory");
    assert_eq!(read.created_at.as_f64(), Some(0.0));
    assert!(!read.confirmed);
    assert_eq!(store.count(&active).unwrap(), before);
    let found = store.search(&row.vector, 12, &active).unwrap();
    assert!(found.iter().any(|scored| scored.row.id == row.id));
}
#[test]
fn delete_refuses_a_non_uuid_and_deletes_more_than_one_hundred_ids() {
    let (_temporary, store) = writable();
    let prototype = store.scan(&RowFilter::default(), 1).unwrap().remove(0);
    let rows = (0..150)
        .map(|index| {
            let mut row = prototype.clone();
            row.id = format!("30000000-0000-4000-8000-{index:012}");
            row.text = format!("Rust deletable fact {index}");
            row
        })
        .collect::<Vec<_>>();
    store.upsert(&rows).unwrap();
    assert_eq!(store.count(&RowFilter::default()).unwrap(), 162);
    let ids = rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>();
    assert_eq!(
        store.delete(&[ids[0], "not-a-uuid"]),
        Err(StoreError::InvalidInput)
    );
    assert_eq!(store.count(&RowFilter::default()).unwrap(), 162);
    assert_eq!(store.delete(&ids).unwrap(), 150);
    assert_eq!(store.count(&RowFilter::default()).unwrap(), 12);
}
#[test]
fn filter_dates_require_ascii_digits_and_source_and_origin_remain_independent() {
    for input in ["topic seit:2026-+1-01", "topic bis:2026-01-+1"] {
        let parsed = RowFilter::parse(input);
        assert_eq!(parsed.errors.len(), 1);
        assert!(parsed.filter.since.is_none() && parsed.filter.until.is_none());
    }
    let (_temporary, store) = writable();
    let parsed = RowFilter::parse("topic source:chat origin:voice");
    assert!(parsed.errors.is_empty());
    assert_eq!(store.count(&parsed.filter).unwrap(), 0);
}

#[test]
fn purging_expired_rows_keeps_the_boundary_and_protected_memories() {
    let (_temporary, store) = writable();
    let mut rows = appended_rows(&store);
    for row in &mut rows {
        row.expires_at = 99.into();
        row.never_forget = 0.into();
        row.memory_class = "standard".into();
    }
    rows[1].never_forget = 1.into();
    rows[2].memory_class = "core".into();
    rows[3].expires_at = 100.into();
    rows[4].expires_at = 0.into();
    store.upsert(&rows).unwrap();
    assert_eq!(store.purge_expired(100).unwrap(), 1);
    assert!(store.get(&rows[0].id).unwrap().is_none());
    for row in &rows[1..] {
        assert!(store.get(&row.id).unwrap().is_some());
    }
}
#[test]
fn purge_throttling_is_shared_by_handles_for_the_same_physical_database() {
    let (temporary, first) = writable();
    let second = Store::open(temporary.path(), OpenMode::ReadWrite, None).unwrap();
    let mut row = appended_rows(&first).remove(0);
    row.expires_at = 99.into();
    row.never_forget = 0.into();
    row.memory_class = "standard".into();
    first.upsert(std::slice::from_ref(&row)).unwrap();
    assert_eq!(first.purge_expired_throttled(100).unwrap(), 1);
    first.upsert(std::slice::from_ref(&row)).unwrap();
    assert_eq!(second.purge_expired_throttled(101).unwrap(), 0);
    assert!(first.get(&row.id).unwrap().is_some());
    assert_eq!(second.purge_expired_throttled(300100).unwrap(), 1);
}
#[test]
fn the_phase_one_distance_score_matches_the_pins_unmodified_formula() {
    use plur1bus_engine::store::row::distance_to_score;
    assert_eq!(distance_to_score(None), 1.0);
    assert_eq!(distance_to_score(Some(0.0)), 1.0);
    assert_eq!(distance_to_score(Some(2.0)), 1.0 / 3.0);
    assert_eq!(distance_to_score(Some(4.0)), 0.2);
    assert_eq!(distance_to_score(Some(f64::INFINITY)), 0.0);
    assert!(distance_to_score(Some(f64::NAN)).is_nan());
    assert_eq!(distance_to_score(Some(-1.0)), f64::INFINITY);
}

#[test]
fn typed_lance_reads_preserve_adjacent_float64_values_exactly() {
    let (_temporary, store) = writable();
    let mut row = store.scan(&RowFilter::default(), 1).unwrap().remove(0);
    let center = 0.417_332_800_851_630_44_f64.to_bits();
    for (index, bits) in [center - 1, center, center + 1, 1, 0x0010_0000_0000_0000]
        .into_iter()
        .enumerate()
    {
        row.id = format!("20000000-0000-4000-8000-{:012}", index + 1);
        row.emotional_intensity = serde_json::Number::from_f64(f64::from_bits(bits)).unwrap();
        store.upsert(std::slice::from_ref(&row)).unwrap();
        let read = store.get(&row.id).unwrap().unwrap();
        assert_eq!(read.emotional_intensity.as_f64().unwrap().to_bits(), bits);
        assert_eq!(
            plur1bus_engine::capture::row_builder::to_node_json(&read).unwrap(),
            plur1bus_engine::capture::row_builder::to_node_json(&row).unwrap()
        );
    }
}

#[test]
fn an_exact_id_query_finds_the_row_without_a_vector_hit() {
    let (_temp, store) = writable();
    let mut row = appended_rows(&store).remove(0);
    row.source_url = "https://archive.fixture.invalid/scan-2.txt".into();
    store.upsert(std::slice::from_ref(&row)).unwrap();
    let filter = RowFilter::default();
    let found = store.exact_recall(&row.id, &filter, 1).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, row.id);
    assert_eq!(
        store.exact_recall(&row.source_url, &filter, 1).unwrap()[0].id,
        row.id
    );
    assert!(store
        .exact_recall("scan-2.txt", &filter, 5)
        .unwrap()
        .is_empty());

    assert!(store
        .exact_recall("absent' OR true --", &filter, 5)
        .unwrap()
        .is_empty());
}

#[test]
fn a_rare_token_is_found_lexically_and_forgotten_terms_leave_the_table() {
    let (temp, store) = writable();
    let mut row = appended_rows(&store).remove(0);
    row.text = "Turbinenkalibrierung".into();
    row.status = "active".into();
    store.ensure_text_index().unwrap();
    store.upsert(std::slice::from_ref(&row)).unwrap();
    assert_eq!(
        store.lexical_ids("Turbinenkalibrierung", 5).unwrap(),
        [row.id.clone()]
    );
    assert_eq!(node(&[temp.path().to_str().unwrap(), "13"])["count"], 13);
    store.delete(&[&row.id]).unwrap();
    assert!(store
        .lexical_ids("Turbinenkalibrierung", 5)
        .unwrap()
        .is_empty());
}

#[test]
fn node_edits_and_tombstones_are_repaired_even_without_an_updated_at_change() {
    let (temp, store) = writable();
    let mut row = appended_rows(&store).remove(0);
    row.text = "Turbinenkalibrierung".into();
    row.status = "active".into();
    store.upsert(std::slice::from_ref(&row)).unwrap();
    store.ensure_text_index().unwrap();
    drop(store);
    for change in ["edit", "delete"] {
        node(&[
            temp.path().to_str().unwrap(),
            "--lexical-update",
            &row.id,
            change,
        ]);
        let store = Store::open(temp.path(), OpenMode::ReadWrite, Some(&identity())).unwrap();
        assert!(store
            .lexical_ids("Turbinenkalibrierung", 5)
            .unwrap()
            .is_empty());
        let expected: Vec<_> = (change == "edit")
            .then_some(row.id.clone())
            .into_iter()
            .collect();
        assert_eq!(
            store.lexical_ids("Isotopenkalibrierung", 5).unwrap(),
            expected
        );
    }
}

#[test]
fn a_restored_store_without_a_lexical_table_rebuilds_from_current_text() {
    let (temp, store) = writable();
    let mut row = appended_rows(&store).remove(0);
    row.text = "Oszillographenprüfung".into();
    row.status = "active".into();
    store.upsert(std::slice::from_ref(&row)).unwrap();
    store.ensure_text_index().unwrap();
    drop(store);
    std::fs::remove_dir_all(temp.path().join("_lexical.lance")).unwrap();
    let store = Store::open(temp.path(), OpenMode::ReadWrite, Some(&identity())).unwrap();
    store.ensure_text_index().unwrap();
    assert_eq!(
        store.lexical_ids("Oszillographenprüfung", 10).unwrap(),
        [row.id]
    );
}

#[test]
fn open_restores_a_missing_fts_index_without_a_memories_change() {
    let (temp, store) = writable();
    let mut row = appended_rows(&store).remove(0);
    row.status = "active".into();
    row.text = "Oszillographenprüfung".into();
    store.upsert(std::slice::from_ref(&row)).unwrap();
    store.ensure_text_index().unwrap();
    drop(store);

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let table = runtime.block_on(async {
        let table = lancedb::connect(temp.path().to_str().unwrap())
            .read_consistency_interval(std::time::Duration::ZERO)
            .execute()
            .await
            .unwrap()
            .open_table("_lexical")
            .execute()
            .await
            .unwrap();
        let removed = table.list_indices().await.unwrap().remove(0);
        table.drop_index(&removed.name).await.unwrap();
        assert_eq!(table.list_indices().await.unwrap().len(), 1);
        table
    });
    let marker = temp.path().join("lexical-state.json");
    let before = std::fs::read(&marker).unwrap();
    let read_only = Store::open(temp.path(), OpenMode::ReadOnly, Some(&identity())).unwrap();
    assert_eq!(read_only.get(&row.id).unwrap().unwrap().id, row.id);
    drop(read_only);
    runtime.block_on(async {
        assert_eq!(table.list_indices().await.unwrap().len(), 1);
    });
    assert_eq!(std::fs::read(&marker).unwrap(), before);

    let store = Store::open(temp.path(), OpenMode::ReadWrite, Some(&identity())).unwrap();
    runtime.block_on(async {
        let indices = table.list_indices().await.unwrap();
        for expected in ["de", "en"] {
            assert!(indices.iter().any(|index| index.columns == [expected]));
        }
    });
    assert_eq!(std::fs::read(marker).unwrap(), before);
    assert_eq!(store.lexical_ids(&row.text, 10).unwrap(), [row.id]);
}

#[test]
fn an_analyzer_id_change_rebuilds_the_terms_even_at_the_same_memories_version() {
    let (temp, store) = writable();
    let mut row = appended_rows(&store).remove(0);
    row.status = "active".into();
    row.text = "Ultraschallmessung".into();
    store.upsert(std::slice::from_ref(&row)).unwrap();
    store.ensure_text_index().unwrap();
    drop(store);

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let table = lancedb::connect(temp.path().to_str().unwrap())
            .execute()
            .await
            .unwrap()
            .open_table("_lexical")
            .execute()
            .await
            .unwrap();
        table
            .update()
            .only_if(format!("id = '{}'", row.id))
            .column("analyzer_id", "'previous'")
            .column("de", "'staleterm'")
            .column("en", "'staleterm'")
            .execute()
            .await
            .unwrap();
    });
    let watermark = temp.path().join("lexical-state.json");
    let mut marker: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&watermark).unwrap()).unwrap();
    marker["analyzerId"] = "previous".into();
    std::fs::write(&watermark, serde_json::to_vec(&marker).unwrap()).unwrap();

    let store = Store::open(temp.path(), OpenMode::ReadWrite, Some(&identity())).unwrap();
    assert_eq!(
        store.lexical_ids("Ultraschallmessung", 5).unwrap(),
        [row.id]
    );
    assert!(store.lexical_ids("staleterm", 5).unwrap().is_empty());
}
