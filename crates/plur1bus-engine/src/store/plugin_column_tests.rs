//! Exercise physical tables through the same guarded updates used by Capture.
#![allow(clippy::unwrap_used, reason = "physical store assertions")]
use super::{plugin_store, RowPatch, Store};
#[test]
fn d139_private_successor_uses_only_the_verified_original_and_same_owner() {
    use super::OpenMode;
    use plugin_store::{make_fixture, physical_row, Form, ID};
    let temp = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    for form in [Form::Current, Form::CurrentNull, Form::UpgradedBase] {
        let base = temp
            .path()
            .canonicalize()
            .unwrap()
            .join(format!("{form:?}"));
        rt.block_on(make_fixture(&base, form, false));
        let store = Store::open(&base, OpenMode::ReadWrite, None).unwrap();
        let old = store.get(ID).unwrap().unwrap();
        let before = rt.block_on(physical_row(&base, ID));
        let mut next = old.clone();
        next.previous_version = ID.into();
        next.id = "00000000-0000-4000-8000-000000000031".into();
        next.version_number = 2.into();
        store.upsert_successor(&old, &next).unwrap();
        assert_eq!(rt.block_on(physical_row(&base, &next.id)), before);
        for (index, field) in ["text", "summary"].into_iter().enumerate() {
            let mut changed = next.clone();
            changed.id = format!("00000000-0000-4000-8000-00000000004{index}");
            if field == "text" {
                changed.text = "revision".into();
            } else {
                changed.summary = "revision".into();
            }
            store.upsert_successor(&old, &changed).unwrap();
            let after = rt.block_on(physical_row(&base, &changed.id));
            assert_eq!(after.0, before.0);
            for (i, (a, b)) in after.1.iter().zip(&before.1).enumerate() {
                if i == 10 {
                    assert_eq!(
                        a.as_ref(),
                        &arrow_array::StringArray::from(vec![""]) as &dyn arrow_array::Array
                    );
                } else if field == "text" && plugin_store::CONTEXT_SLOTS.contains(&i) {
                    // R-Ü9-7: a rewritten text carries no context header.
                    assert!(plugin_store::cleared_context(a), "{form:?} column {i}");
                } else {
                    assert_eq!(a, b, "{form:?} column {i}");
                }
            }
        }
        // An ordinary insert carrying a previousVersion string has no authority.
        let mut forged = next.clone();
        forged.id = "00000000-0000-4000-8000-000000000032".into();
        store.upsert(std::slice::from_ref(&forged)).unwrap();
        let fresh = rt.block_on(physical_row(&base, &forged.id));
        assert_ne!(fresh, before);
        assert!(store.upsert_successor(&old, &forged).is_err());
        assert_eq!(rt.block_on(physical_row(&base, &forged.id)), fresh);
        assert_eq!(rt.block_on(physical_row(&base, ID)), before);
    }
}

#[test]
fn d139_private_successor_refuses_stale_content_and_foreign_bindings() {
    use super::OpenMode;
    use plugin_store::{make_fixture, Form, ID};
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(make_fixture(&base, Form::Current, false));
    let store = Store::open(&base, OpenMode::ReadWrite, None).unwrap();
    let old = store.get(ID).unwrap().unwrap();
    let mut next = old.clone();
    next.previous_version = ID.into();
    next.id = "00000000-0000-4000-8000-000000000033".into();
    for field in [
        "scope",
        "agentId",
        "storedBy",
        "workspaceId",
        "workspaceKey",
        "ownerUserId",
        "previousVersion",
    ] {
        let mut foreign = serde_json::to_value(&next).unwrap();
        foreign[field] = serde_json::json!("other");
        assert!(
            store
                .upsert_successor(&old, &serde_json::from_value(foreign).unwrap())
                .is_err(),
            "{field}"
        );
        assert!(store.get(&next.id).unwrap().is_none());
    }
    let mut stale = old.clone();
    stale.text = "older".into();
    assert!(store.upsert_successor(&stale, &next).is_err());
    assert!(store.get(&next.id).unwrap().is_none());
    let mut cycle = next.clone();
    cycle.id = ID.into();
    assert_eq!(
        store.upsert_successor(&old, &cycle),
        Err(crate::contract::StoreError::InvalidInput)
    );
    let mut source = old.clone();
    let mut target = next.clone();
    source.scope = "workspace".into();
    target.scope = "agent-private".into();
    assert_eq!(
        store.upsert_successor(&source, &target),
        Err(crate::contract::StoreError::InvalidInput)
    );
    assert!(store.get(&next.id).unwrap().is_none());
    let shared = base.join("shared-fixture");
    tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(make_fixture(&shared, Form::Current, true));
    let shared = Store::open_shared_write(&shared).unwrap();
    assert_eq!(
        shared.upsert_successor(&old, &next),
        Err(crate::contract::StoreError::InvalidInput)
    );
    assert!(shared.get(&next.id).unwrap().is_none());
}

/// R-Ü9-1: a correction of a user or workspace card in the agent's own store
/// keeps the predecessor's opaque values like a private one. Only a change of
/// the binding between predecessor and successor is refused.
#[test]
fn ue9_successor_in_the_same_user_or_workspace_binding_keeps_the_opaque_values() {
    use super::OpenMode;
    use plugin_store::{make_fixture, physical_row, Form, ID};
    let temp = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    for (form, scope) in [
        (Form::Current, "user"),
        (Form::Current, "workspace"),
        (Form::UpgradedBase, "workspace"),
        (Form::Fresh, "user"),
    ] {
        let base = temp
            .path()
            .canonicalize()
            .unwrap()
            .join(format!("{form:?}-{scope}"));
        rt.block_on(make_fixture(&base, form, false));
        let store = Store::open(&base, OpenMode::ReadWrite, None).unwrap();
        let mut old = store.get(ID).unwrap().unwrap();
        old.scope = scope.into();
        store.upsert(std::slice::from_ref(&old)).unwrap();
        let before = rt.block_on(physical_row(&base, ID));
        let mut next = old.clone();
        next.previous_version = ID.into();
        next.id = "00000000-0000-4000-8000-000000000051".into();
        next.version_number = 2.into();
        store.upsert_successor(&old, &next).unwrap();
        assert_eq!(
            rt.block_on(physical_row(&base, &next.id)),
            before,
            "{form:?} {scope}"
        );
        let mut moved = next.clone();
        moved.id = "00000000-0000-4000-8000-000000000052".into();
        moved.scope = "agent-private".into();
        assert_eq!(
            store.upsert_successor(&old, &moved),
            Err(crate::contract::StoreError::InvalidInput)
        );
        assert!(store.get(&moved.id).unwrap().is_none());
    }
}

#[test]
fn d139_a_stale_content_patch_cannot_detach_another_rows_source() {
    use super::OpenMode;
    use plugin_store::{make_fixture, physical_row, Form, ID};
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(make_fixture(&base, Form::Current, false));
    let store = Store::open(&base, OpenMode::ReadWrite, None).unwrap();
    let original = store.get(ID).unwrap().unwrap();
    let before = rt.block_on(physical_row(&base, ID));
    for column in ["text", "summary"] {
        let mut stale = original.clone();
        if column == "text" {
            stale.text = "earlier text".into();
        } else {
            stale.summary = "earlier summary".into();
        }
        let patch = RowPatch {
            text: Some("proposed text".into()),
            summary: Some("proposed summary".into()),
            ..Default::default()
        };
        let filter = format!("id = '{ID}'");
        assert_eq!(
            store.patch_where(filter, &patch, Some(&stale)).unwrap(),
            0,
            "{column}"
        );
        let after = store.get(ID).unwrap().unwrap();
        assert_eq!(after.text, original.text);
        assert_eq!(after.summary, original.summary);
        assert_eq!(rt.block_on(physical_row(&base, ID)), before);
    }
}

#[test]
fn d139_capture_replay_matches_all_plugin_defaults_and_preserves_foreign_edits() {
    use super::OpenMode;
    use plugin_store::{make_fixture, Form, ID};
    const NEW: &str = "00000000-0000-4000-8000-000000000019";
    let temp = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    for form in [Form::Fresh, Form::Current, Form::UpgradedBase] {
        let base = temp
            .path()
            .canonicalize()
            .unwrap()
            .join(format!("{form:?}"));
        rt.block_on(make_fixture(&base, form, false));
        let store = Store::open(&base, OpenMode::ReadWrite, None).unwrap();
        let mut row = store.get(ID).unwrap().unwrap();
        row.id = NEW.into();
        row.stored_by = "agent".into();
        row.agent_id.clear();
        row.owner_user_id.clear();
        row.workspace_id.clear();
        row.workspace_key.clear();
        row.source_turn_id = "capture-run".into();
        for legacy in [false, true] {
            let rollback = || {
                if legacy {
                    store.delete_capture_replay_row(NEW, "agent", "capture-run")
                } else {
                    store.delete_capture_admission_row(&row)
                }
            };
            store.upsert(std::slice::from_ref(&row)).unwrap();
            rollback().unwrap();
            assert!(store.get(NEW).unwrap().is_none());
            store.upsert(std::slice::from_ref(&row)).unwrap();
            let column = if form == Form::Fresh {
                "sessionKey"
            } else {
                "sourceMessageId"
            };
            let edit = |column: &str, value: &str| {
                rt.block_on(async {
                    let table = lancedb::connect(base.to_str().unwrap())
                        .execute()
                        .await
                        .unwrap()
                        .open_table("memories")
                        .execute()
                        .await
                        .unwrap();
                    table
                        .update()
                        .only_if(format!("id = '{NEW}'"))
                        .column(column, value)
                        .execute()
                        .await
                        .unwrap();
                });
            };
            edit(column, "'another-source'");
            assert!(
                rollback().is_err(),
                "external edit {form:?}, legacy {legacy}"
            );
            assert!(store.get(NEW).unwrap().is_some());
            edit(column, "''");
            if form != Form::Fresh {
                edit("embeddingContextVersion", "7");
                assert!(rollback().is_err(), "version {form:?}, legacy {legacy}");
                assert!(store.get(NEW).unwrap().is_some());
                if form == Form::Current {
                    edit("embeddingContextVersion", "NULL");
                    assert!(rollback().is_err(), "missing version, legacy {legacy}");
                    assert!(store.get(NEW).unwrap().is_some());
                }
                edit("embeddingContextVersion", "0");
            }
            rollback().unwrap();
        }
    }
}

#[test]
fn d139_concurrent_metadata_retries_without_rebinding_stale_content() {
    use plugin_store::{make_fixture, Form, ID};
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        make_fixture(&base, Form::Current, false).await;
        let open = || async {
            lancedb::connect(base.to_str().unwrap())
                .execute()
                .await
                .unwrap()
                .open_table("memories")
                .execute()
                .await
                .unwrap()
        };
        for (field, replacement, affected) in [
            ("status", "'archived'", 1),
            ("summary", "'externally revised'", 0),
        ] {
            // Open without automatic refresh to deterministically reproduce an
            // intervening commit after the writer obtained its snapshot.
            let writer = open().await;
            let schema = writer.schema().await.unwrap();
            let prior = writer.version().await.unwrap();
            open()
                .await
                .update()
                .only_if(format!("id = '{ID}'"))
                .column(field, replacement)
                .execute()
                .await
                .unwrap();
            assert_eq!(writer.version().await.unwrap(), prior);
            let update = super::super::plugin_columns::patch_content(
                writer,
                schema,
                format!("id = '{ID}' AND summary = 'summary'"),
                vec![
                    ("text".into(), format!("'changed after {field}'")),
                    ("sourceMessageId".into(), "''".into()),
                ],
                (Some(format!("changed after {field}")), None),
            )
            .await;
            assert_eq!(update, Ok(affected), "{field}");
        }
    });
    let store = Store::open(&base, super::OpenMode::ReadOnly, None).unwrap();
    let row = store.get(ID).unwrap().unwrap();
    assert_eq!(row.text, "changed after status");
    assert_eq!(row.summary, "externally revised");
    assert_eq!(row.status, "archived");
}

#[test]
fn d139_patch_refuses_a_layout_change_after_preflight() {
    use super::OpenMode;
    use lancedb::table::NewColumnTransform;
    use plugin_store::{make_fixture, Form, ID};
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(make_fixture(&base, Form::Fresh, false));
    let store = Store::open(&base, OpenMode::ReadWrite, None).unwrap();
    store.writable().unwrap();
    let previous = store.get(ID).unwrap().unwrap();
    rt.block_on(async {
        let table = lancedb::connect(base.to_str().unwrap())
            .execute()
            .await
            .unwrap()
            .open_table("memories")
            .execute()
            .await
            .unwrap();
        table
            .add_columns(
                NewColumnTransform::SqlExpressions(vec![(
                    "sourceMessageId".into(),
                    "'later-source'".into(),
                )]),
                None,
            )
            .await
            .unwrap();
    });
    let patch = RowPatch {
        text: Some("new text".into()),
        ..RowPatch::default()
    };
    let result = store.patch_where(format!("id = '{ID}'"), &patch, Some(&previous));
    assert!(matches!(result, Err(crate::contract::StoreError::Busy)));
    let rollback = store
        .executor
        .run(super::super::plugin_columns::delete_capture(
            store.table.clone(),
            store.schema.clone(),
            format!("id = '{ID}'"),
        ));
    assert_eq!(rollback, Err(crate::contract::StoreError::Busy));
    let reopened = Store::open(&base, OpenMode::ReadOnly, None).unwrap();
    assert_eq!(reopened.get(ID).unwrap().unwrap().text, previous.text);
}

#[test]
fn d139_patch_and_batch_lookup_do_not_confuse_backslash_ids() {
    use super::OpenMode;
    use plugin_store::{make_fixture, Form, ID};
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(make_fixture(&base, Form::Current, false));
    let store = Store::open(&base, OpenMode::ReadWrite, None).unwrap();
    let mut row = store.get(ID).unwrap().unwrap();
    row.id = r"back\slash".into();
    let mut other = row.clone();
    other.id = r"back\\slash".into();
    store.upsert(&[row.clone(), other.clone()]).unwrap();
    store
        .patch(
            &row.id,
            &RowPatch {
                text: Some("replacement".into()),
                ..RowPatch::default()
            },
        )
        .unwrap();
    let rows = store.get_many(&[&row.id, &other.id]).unwrap();
    assert_eq!(rows[&row.id].text, "replacement");
    assert_eq!(rows[&other.id].text, other.text);
    assert_eq!(store.get(&row.id).unwrap().unwrap().id, row.id);
}

/// The six newer plugin columns of one row, as stored.
fn newer_values(path: &std::path::Path, id: &str) -> serde_json::Value {
    use futures::TryStreamExt;
    use lancedb::query::{ExecutableQuery, QueryBase, Select};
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
            .select(Select::columns(&plugin_store::NEW_FIELDS))
            .only_if(format!("id = '{id}'"))
            .execute()
            .await
            .unwrap()
            .try_collect::<Vec<_>>()
            .await
            .unwrap();
        let mut rows = Vec::new();
        for batch in &batches {
            rows.extend(super::row::json_rows(batch).unwrap());
        }
        assert_eq!(rows.len(), 1);
        rows.pop().unwrap()
    })
}

fn assert_header_cleared(after: &serde_json::Value, before: &serde_json::Value, label: &str) {
    assert_eq!(after["embeddingContextHeader"], "", "{label}");
    assert_eq!(
        after["embeddingContextVersion"].as_f64(),
        Some(0.),
        "{label}"
    );
    for name in [
        "reminderDeliveryChannel",
        "reminderQuestionText",
        "addressedToAgent",
    ] {
        assert_eq!(after[name], before[name], "{label} {name}");
    }
}

/// R-Ü9-7: a vector this engine writes (re-embedding patch, full-row upsert,
/// correction successor) or a text rewrite clears the context header and
/// version. Metadata edits keep them, and the other four columns stay.
#[test]
fn ue9_a_new_vector_or_text_clears_the_context_header_and_metadata_keeps_it() {
    use super::OpenMode;
    use plugin_store::{make_fixture, Form, ID};
    let temp = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    for form in [Form::Current, Form::UpgradedBase, Form::UpgradedPrevious] {
        for case in ["patch-vector", "upsert-vector", "patch-text", "successor"] {
            let base = temp
                .path()
                .canonicalize()
                .unwrap()
                .join(format!("{form:?}-{case}"));
            rt.block_on(make_fixture(&base, form, false));
            let store = Store::open(&base, OpenMode::ReadWrite, None).unwrap();
            let before = newer_values(&base, ID);
            assert_ne!(before["embeddingContextHeader"], "", "{form:?}");
            // Metadata only: everything stays.
            store
                .patch(
                    ID,
                    &RowPatch {
                        confirmed: Some(true),
                        ..RowPatch::default()
                    },
                )
                .unwrap();
            let mut counted = store.get(ID).unwrap().unwrap();
            counted.importance = serde_json::Number::from_f64(0.9).unwrap();
            store.upsert(std::slice::from_ref(&counted)).unwrap();
            assert_eq!(newer_values(&base, ID), before, "{form:?} metadata");
            let label = format!("{form:?} {case}");
            let changed = match case {
                "patch-vector" => {
                    store
                        .patch(
                            ID,
                            &RowPatch {
                                vector: Some(vec![0., 1., 0., 0.]),
                                ..RowPatch::default()
                            },
                        )
                        .unwrap();
                    ID.to_owned()
                }
                "upsert-vector" => {
                    let mut next = store.get(ID).unwrap().unwrap();
                    next.vector = vec![0., 0., 1., 0.];
                    store.upsert(std::slice::from_ref(&next)).unwrap();
                    ID.to_owned()
                }
                "patch-text" => {
                    store
                        .patch(
                            ID,
                            &RowPatch {
                                text: Some("A rewritten synthetic text".into()),
                                ..RowPatch::default()
                            },
                        )
                        .unwrap();
                    ID.to_owned()
                }
                _ => {
                    let old = store.get(ID).unwrap().unwrap();
                    let mut next = old.clone();
                    next.id = "00000000-0000-4000-8000-000000000061".into();
                    next.previous_version = ID.into();
                    next.vector = vec![0., 0., 0., 1.];
                    store.upsert_successor(&old, &next).unwrap();
                    assert_eq!(newer_values(&base, ID), before, "{label} predecessor");
                    next.id
                }
            };
            let after = newer_values(&base, &changed);
            assert_header_cleared(&after, &before, &label);
            let message = if case == "patch-text" {
                serde_json::json!("")
            } else {
                before["sourceMessageId"].clone()
            };
            assert_eq!(after["sourceMessageId"], message, "{label}");
        }
    }
}

/// Only tables that carry a plugin column take the snapshot-bound content patch
/// and capture rollback; a table without one keeps the backend's own update and
/// delete with their default conflict retries, as on `main`. No result differs
/// between the two paths without a concurrent writer, so the routing predicate
/// is pinned here.
#[test]
fn ue9_only_tables_with_plugin_columns_take_the_snapshot_bound_paths() {
    use super::OpenMode;
    use plugin_store::{make_fixture, Form};
    let root = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let identity = serde_json::from_value(serde_json::json!({
        "provider": "fixture", "model": "plain-patch", "revision": "1", "dimension": 384,
        "normalization": "l2", "prefixScheme": "fixture", "instruction": "", "dtype": "f32",
        "tokenCap": null, "pooling": "mean", "artifacts": [],
    }))
    .unwrap();
    let plain = Store::create(&root.path().join("agent"), &identity, 384).unwrap();
    let text = RowPatch {
        text: Some("changed".into()),
        ..RowPatch::default()
    };
    let metadata = RowPatch {
        category: Some("changed".into()),
        ..RowPatch::default()
    };
    assert!(!plain.has_plugin_columns());
    assert!(!plain.snapshot_bound_content(&text));
    let rt = tokio::runtime::Runtime::new().unwrap();
    for form in [Form::Current, Form::CurrentNull, Form::UpgradedBase] {
        let base = root
            .path()
            .canonicalize()
            .unwrap()
            .join(format!("{form:?}"));
        rt.block_on(make_fixture(&base, form, false));
        let store = Store::open(&base, OpenMode::ReadWrite, None).unwrap();
        assert!(store.has_plugin_columns(), "{form:?}");
        assert!(store.snapshot_bound_content(&text), "{form:?}");
        assert!(!store.snapshot_bound_content(&metadata), "{form:?}");
    }
}
