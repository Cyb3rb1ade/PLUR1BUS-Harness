#![allow(clippy::unwrap_used, reason = "fixture assertions")]

#[allow(
    clippy::duplicate_mod,
    reason = "each unit suite mounts its own fixture"
)]
#[path = "../../tests/support/plugin_7293.rs"]
mod plugin_7293;
use crate::store::{OpenMode, RowFilter, Store};
use plugin_7293::Setup;
use serde_json::json;

/// The job paths that read and write `confirmed` work where it is `Boolean` and where the
/// database adapter made it a number.
#[test]
fn stale_criticals_and_their_expiry_work_on_every_grown_form() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    let (identity, json, id) = crate::store::identity::canonical_identity(
        &serde_json::from_value(json!({
            "provider":"local-transformers", "model":"fixture-space", "revision":"1",
            "dimension":4, "normalization":"l2", "prefixScheme":"[]", "instruction":"",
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
            dimension: 4,
            workspace_identity: "workspace:v1:fixture",
            user_principal: "user:v1:fixture",
        },
    );
    for table in tables {
        let store = Store::open(&table.path, OpenMode::ReadWrite, Some(&identity)).unwrap();
        // Make the old card a critical kind; it is unconfirmed.
        store
            .patch(
                "00000000-0000-4000-8000-000000000051",
                &crate::store::RowPatch {
                    type_: Some(crate::capture::critical::TYPES[0].into()),
                    ..Default::default()
                },
            )
            .unwrap();
        let scope = RowFilter::default();
        let stale = store.stale_criticals(&scope, i64::MAX / 2).unwrap();
        assert_eq!(stale.len(), 1, "{}", table.stage);
        assert_eq!(
            store
                .expire_critical(&scope, i64::MAX / 2, &stale[0])
                .unwrap(),
            1,
            "{}",
            table.stage
        );
        assert!(store.get(&stale[0].id).unwrap().unwrap().confirmed);
    }
}
