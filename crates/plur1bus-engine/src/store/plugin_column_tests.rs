//! Exercise physical tables through the same guarded updates used by Capture.
#![allow(clippy::unwrap_used, reason = "physical store assertions")]
use super::{plugin_store, RowPatch, Store};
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
