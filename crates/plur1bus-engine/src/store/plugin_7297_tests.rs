//! What a card holds in the columns the plugin added in 7.29.5 after the engine gave it a new version or took
//! it back. The writes everybody can call are in `tests/store_plugin_7297.rs`.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "physical store assertions"
)]
use super::Store;
use crate::store::{identity::canonical_identity, OpenMode};
use plugin_7293::{card_id, Setup};
use plugin_7297::{full, Form, FORMS, FULL, HASH, MARKER, OLD, RECEIPT};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

#[allow(
    clippy::duplicate_mod,
    reason = "each unit suite mounts its own fixture"
)]
#[path = "../../tests/support/plugin_7293.rs"]
mod plugin_7293;
#[allow(
    clippy::duplicate_mod,
    reason = "each unit suite mounts its own fixture"
)]
#[path = "../../tests/support/plugin_7297.rs"]
mod plugin_7297;

fn block_on<T>(future: impl std::future::Future<Output = T>) -> T {
    tokio::runtime::Runtime::new().unwrap().block_on(future)
}
fn held(directory: &Path, id: &str) -> Map<String, Value> {
    block_on(plugin_7297::held(directory, id))
}

/// Every private form in a store of its own.
fn each(run: impl Fn(&Form, &Path, &Store)) {
    let scratch = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let space = json!({
        "provider":"local-transformers", "model":"fixture-space", "revision":"1",
        "dimension":4, "normalization":"l2", "prefixScheme":"[]", "instruction":"",
        "dtype":"float32", "tokenCap":null, "pooling":"mean", "artifacts":[]
    });
    let space = serde_json::from_value(space).unwrap();
    let (identity, json, id) = canonical_identity(&space).unwrap();
    let setup = Setup {
        identity_json: &json,
        identity_id: &id,
        dimension: 4,
        workspace_identity: "workspace:v1:fixture",
        user_principal: "user:v1:fixture",
    };
    for form in FORMS.iter().filter(|form| !form.shared()) {
        let path: PathBuf = scratch.path().join("store").join(form.name);
        block_on(plugin_7297::write(&path, &setup, form, &json!({})));
        let store = Store::open(&path, OpenMode::ReadWrite, Some(&identity));
        let store = store.unwrap_or_else(|error| panic!("{}: {error:?}", form.name));
        run(form, &path, &store);
    }
}

/// The receipt is about an update of the card it stands on, and the marker about its copy. The hash goes with
/// the text.
#[test]
fn a_new_version_attests_nothing_that_was_done_with_the_old_one() {
    each(|form, path, store| {
        for (at, number) in [OLD, FULL[0]].into_iter().enumerate() {
            let old = store.get(&card_id(number)).unwrap().unwrap();
            let before = held(path, &old.id);
            for (nth, text) in [old.text.as_str(), "Another text."].into_iter().enumerate() {
                let mut next = old.clone();
                next.id = card_id(80 + 10 * at as u32 + nth as u32);
                next.previous_version.clone_from(&old.id);
                next.version_number = 2.into();
                next.text = text.into();
                next.summary = "Another summary.".into();
                store.upsert_successor(&old, &next).unwrap();
                let now = held(path, &next.id);
                for column in form.columns() {
                    let expected = match column {
                        RECEIPT => json!(""),
                        MARKER => json!("{}"),
                        _ if nth == 1 => json!(""),
                        _ if number == OLD => form.before(HASH),
                        _ => full(HASH),
                    };
                    assert_eq!(now[column], expected, "{} {number} {column}", form.name);
                }
            }
            assert_eq!(held(path, &old.id), before, "{}", form.name);
        }
    });
}

/// A capture that is taken back finds its card with what a new one holds there, also when a plugin has added
/// the columns in between; a card somebody has used since is left alone.
#[test]
fn a_capture_takes_back_its_own_card_only() {
    each(|form, path, store| {
        let mut row = store.get(&card_id(OLD)).unwrap().unwrap();
        row.id = card_id(99);
        let back = || store.delete_capture_admission_row(&row, &Default::default());
        store.upsert(std::slice::from_ref(&row)).unwrap();
        for column in form.columns() {
            let edit = |value: &str| block_on(plugin_7297::edit(path, &row.id, column, value));
            edit("'another'");
            assert!(back().is_err(), "{} {column}", form.name);
            assert!(store.get(&row.id).unwrap().is_some());
            // What the column holds on a card that is older than it.
            edit(if column == MARKER { "'{}'" } else { "NULL" });
        }
        back().unwrap();
        assert!(store.get(&row.id).unwrap().is_none(), "{}", form.name);
    });
}
