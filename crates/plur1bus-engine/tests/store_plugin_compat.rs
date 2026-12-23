//! D139: both physical plugin layouts remain usable and stable.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "fixture assertions"
)]

#[path = "support/plugin_store.rs"]
mod plugin_store;
use plugin_store::{copy_and_hash, make_fixture, physical_row, Form, ID};
use plur1bus_engine::{
    contract::{Cancel, StoreError},
    store::{
        fragment_compactor::OptimizePlan,
        lance::{adopt_probe, fragment_optimize::OptimizeRun},
        row::arrow_schema,
        OpenMode, RowPatch, Store,
    },
};

const NEW_ID: &str = "00000000-0000-4000-8000-000000000002";

#[test]
fn d139_existing_lance_layout_round_trips_updates_and_optimize() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    for (form, shared) in [
        (Form::Legacy, false),
        (Form::Legacy, true),
        (Form::Fresh, false),
        (Form::Fresh, true),
        (Form::Migrated, false),
        (Form::Migrated, true),
        (Form::MigratedThenShared, true),
    ] {
        let source = base.join(format!("{form:?}-{shared}"));
        let copy = base.join(format!("copy-{form:?}-{shared}"));
        rt.block_on(make_fixture(&source, form, shared));
        let original = copy_and_hash(&source, Some(&copy));
        let (schema, metadata) = rt.block_on(physical_row(&copy, ID));
        let read = Store::open(&copy, OpenMode::ReadOnly, None).unwrap();
        let mut row = read.get(ID).unwrap().unwrap();
        assert_eq!(read.arrow_schema(), schema);
        drop(read);
        assert_eq!(adopt_probe::read(&copy, &Cancel::never()).unwrap().len(), 1);
        let store = Store::open(&copy, OpenMode::ReadWrite, None).unwrap();
        row.text = "Updated without replacing provenance".into();
        let mut new = row.clone();
        new.id = NEW_ID.into();
        if shared {
            let metadata = store.get_record(ID).unwrap().unwrap().sharing.unwrap();
            store
                .upsert_shared(&[(row, metadata.clone()), (new, metadata)], &base)
                .unwrap();
        } else {
            store.upsert(&[row, new]).unwrap();
        }
        store
            .patch(
                ID,
                &RowPatch {
                    owner_user_id: Some("user-owned-after-rebind".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(
            store.get(NEW_ID).unwrap().unwrap().text,
            "Updated without replacing provenance"
        );
        assert_eq!(
            store.get(ID).unwrap().unwrap().owner_user_id,
            "user-owned-after-rebind"
        );
        let plan = OptimizePlan {
            cleanup_ago_ms: 3_600_000,
            timeout_ms: 20_000,
            max_attempts: 1,
            retry_delay_ms: 1,
        };
        assert_eq!(
            store.optimize_fragments(&plan, &Cancel::never()),
            OptimizeRun::Compacted
        );
        drop(store);
        let (observed, retained) = rt.block_on(physical_row(&copy, ID));
        assert_eq!(observed, schema);
        assert_eq!(retained, metadata);
        if form != Form::Legacy {
            assert_eq!(rt.block_on(fts_ids(&copy)), [ID, NEW_ID]);
            let (_, inserted) = rt.block_on(physical_row(&copy, NEW_ID));
            for (index, column) in inserted[..10].iter().enumerate() {
                let text = column
                    .as_any()
                    .downcast_ref::<arrow_array::StringArray>()
                    .unwrap();
                assert_eq!(text.value(0), if index == 1 { "raw" } else { "" });
            }
        }
        assert_eq!(copy_and_hash(&source, None), original);
    }
}

#[test]
fn d139_current_provenance_survives_metadata_and_detaches_only_on_content_change() {
    use arrow_array::{Array, Float64Array, Int64Array, StringArray};
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    for (form, shared) in [
        (Form::Current, false),
        (Form::Current, true),
        (Form::CurrentNull, false),
        (Form::UpgradedBase, false),
        (Form::UpgradedBase, true),
        (Form::UpgradedPrevious, false),
        (Form::UpgradedPrevious, true),
    ] {
        let source = base.join(format!("original-{form:?}-{shared}"));
        let copy = base.join(format!("copy-{form:?}-{shared}"));
        rt.block_on(make_fixture(&source, form, shared));
        let hash = copy_and_hash(&source, Some(&copy));
        let before = rt.block_on(physical_row(&copy, ID));
        assert_eq!(before.1.len(), if shared { 20 } else { 16 });
        assert_eq!(before.1[10].is_null(0), form == Form::CurrentNull);
        assert_eq!(before.1[15].is_null(0), form == Form::CurrentNull);
        assert_eq!(adopt_probe::read(&copy, &Cancel::never()).unwrap().len(), 1);
        let reader = Store::open(&copy, OpenMode::ReadOnly, None).unwrap();
        let mut row = reader.get(ID).unwrap().unwrap();
        let serialized = serde_json::to_value(&row).unwrap();
        for name in plugin_store::NEW_FIELDS {
            assert!(serialized.get(name).is_none(), "{name}");
        }
        drop(reader);
        let store = Store::open(&copy, OpenMode::ReadWrite, None).unwrap();
        let upsert = |row: &plur1bus_engine::contract::MemoryRow| {
            if shared {
                let sharing = store.get_record(ID).unwrap().unwrap().sharing.unwrap();
                store
                    .upsert_shared(&[(row.clone(), sharing)], &base)
                    .unwrap();
            } else {
                store.upsert(std::slice::from_ref(row)).unwrap();
            }
        };
        // Preserve edits that change no content, including a resubmitted body
        // and a full-row upsert with a changed counter.
        store
            .patch(
                ID,
                &RowPatch {
                    text: Some(row.text.clone()),
                    summary: Some(row.summary.clone()),
                    confirmed: Some(true),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(rt.block_on(physical_row(&copy, ID)), before);
        row.importance = serde_json::Number::from_f64(0.7).unwrap();
        upsert(&row);
        assert_eq!(rt.block_on(physical_row(&copy, ID)), before);
        let mut new = row.clone();
        new.id = NEW_ID.into();
        upsert(&new);
        let inserted = rt.block_on(physical_row(&copy, NEW_ID)).1;
        for column in &inserted[10..15] {
            assert!(!column.is_null(0));
            assert_eq!(
                column
                    .as_any()
                    .downcast_ref::<StringArray>()
                    .unwrap()
                    .value(0),
                ""
            );
        }
        let version = &inserted[15];
        assert!(!version.is_null(0));
        if matches!(form, Form::Current | Form::CurrentNull) {
            assert_eq!(
                version
                    .as_any()
                    .downcast_ref::<Float64Array>()
                    .unwrap()
                    .value(0),
                0.
            );
        } else {
            assert_eq!(
                version
                    .as_any()
                    .downcast_ref::<Int64Array>()
                    .unwrap()
                    .value(0),
                0
            );
        }
        // Exercise text and summary independently on both write paths.
        let replacement = "Synthetic owner's amended note";
        let update_text = matches!(form, Form::Current | Form::CurrentNull) != shared;
        if update_text {
            row.text = replacement.into();
        } else {
            row.summary = replacement.into();
        }
        if shared {
            upsert(&row);
        } else {
            store
                .patch(
                    ID,
                    &RowPatch {
                        text: update_text.then(|| replacement.into()),
                        summary: (!update_text).then(|| replacement.into()),
                        ..Default::default()
                    },
                )
                .unwrap();
        }
        let changed = store.get(ID).unwrap().unwrap();
        assert_eq!(changed.text, row.text);
        assert_eq!(changed.summary, row.summary);
        let plan = OptimizePlan {
            cleanup_ago_ms: 3_600_000,
            timeout_ms: 20_000,
            max_attempts: 1,
            retry_delay_ms: 1,
        };
        assert_eq!(
            store.optimize_fragments(&plan, &Cancel::never()),
            OptimizeRun::Compacted
        );
        drop(store);
        let (schema, after) = rt.block_on(physical_row(&copy, ID));
        assert_eq!(schema, before.0);
        for (index, column) in after.iter().enumerate() {
            if update_text && plugin_store::CONTEXT_SLOTS.contains(&index) {
                // R-Ü9-7: a rewritten text carries no context header.
                assert!(
                    plugin_store::cleared_context(column),
                    "{form:?} column {index}"
                );
            } else if index == 10 {
                assert!(!column.is_null(0));
                assert_eq!(
                    column
                        .as_any()
                        .downcast_ref::<StringArray>()
                        .unwrap()
                        .value(0),
                    ""
                );
            } else {
                assert_eq!(column, &before.1[index], "{form:?} column {index}");
            }
        }
        assert_eq!(copy_and_hash(&source, None), hash);
    }
}

async fn fts_ids(path: &std::path::Path) -> Vec<String> {
    use futures::TryStreamExt;
    use lancedb::{
        index::scalar::FullTextSearchQuery,
        query::{ExecutableQuery, QueryBase, Select},
    };
    let db = lancedb::connect(path.to_str().unwrap())
        .execute()
        .await
        .unwrap();
    let table = db.open_table("memories").execute().await.unwrap();
    let query = FullTextSearchQuery::new("provenance".into())
        .with_columns(&["text".into()])
        .unwrap();
    let batches = table
        .query()
        .select(Select::columns(&["id"]))
        .full_text_search(query)
        .execute()
        .await
        .unwrap()
        .try_collect::<Vec<_>>()
        .await
        .unwrap();
    let mut ids = Vec::new();
    for batch in batches {
        let ids_in_batch = batch
            .column(0)
            .as_any()
            .downcast_ref::<arrow_array::StringArray>()
            .unwrap();
        ids.extend(ids_in_batch.iter().flatten().map(str::to_owned));
    }
    ids.sort();
    ids
}

#[test]
fn d139_unknown_and_malformed_schema_fail_identically_at_open_and_probe() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    for (form, expected) in [
        (Form::Unknown, "newer store schema"),
        (Form::Corrupt, "invalid persisted metadata"),
        (Form::BadPluginType, "invalid persisted metadata"),
        (Form::BadPluginNullability, "invalid persisted metadata"),
        (Form::BadPluginOrder, "invalid persisted metadata"),
        (Form::BadMessageOrder, "invalid persisted metadata"),
        (Form::BadContextType, "invalid persisted metadata"),
        (Form::BadAddressNullability, "invalid persisted metadata"),
        (Form::BadMixed, "invalid persisted metadata"),
        (Form::BadReminderType, "invalid persisted metadata"),
        (Form::BadAppendedVersionType, "invalid persisted metadata"),
        (Form::BadContextOrder, "invalid persisted metadata"),
        (Form::BadReminderPair, "invalid persisted metadata"),
    ] {
        let path = base.join(format!("{form:?}"));
        rt.block_on(make_fixture(&path, form, false));
        let before = copy_and_hash(&path, None);
        for mode in [OpenMode::ReadOnly, OpenMode::ReadWrite] {
            let error = Store::open(&path, mode, None)
                .err()
                .expect("schema refused");
            assert_eq!(error.to_string(), expected);
        }
        let error = adopt_probe::read(&path, &Cancel::never()).unwrap_err();
        assert_eq!(error.to_string(), expected);
        assert_eq!(copy_and_hash(&path, None), before);
    }
}

#[test]
fn d139_already_open_handle_rejects_an_unknown_schema_before_writing() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let source = base.join("original");
    let copy = base.join("copy");
    rt.block_on(make_fixture(&source, Form::Fresh, false));
    let original = copy_and_hash(&source, Some(&copy));
    let store = Store::open(&copy, OpenMode::ReadWrite, None).unwrap();
    rt.block_on(async {
        use lancedb::table::NewColumnTransform;
        let db = lancedb::connect(copy.to_str().unwrap())
            .execute()
            .await
            .unwrap();
        let table = db.open_table("memories").execute().await.unwrap();
        table
            .add_columns(
                NewColumnTransform::SqlExpressions(vec![("futureMetadata".into(), "''".into())]),
                None,
            )
            .await
            .unwrap();
    });
    let before_write = copy_and_hash(&copy, None);
    assert!(matches!(
        store.patch(
            ID,
            &RowPatch {
                owner_user_id: Some("new-owner".into()),
                ..Default::default()
            }
        ),
        Err(StoreError::NewerSchema)
    ));
    assert_eq!(copy_and_hash(&copy, None), before_write);
    assert_eq!(copy_and_hash(&source, None), original);
}
