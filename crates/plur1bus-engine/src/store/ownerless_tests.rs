//! The bulk writes of upkeep: bound to the version that was read, and to two columns.
#![allow(clippy::unwrap_used, reason = "fixture assertions")]
use super::{
    plugin_store::{copy_and_hash, make_fixture, physical_row, Form, ID},
    OpenMode, Store,
};
use crate::{
    capture::row_defaults::schema_defaults,
    contract::{MemoryRow, StoreError},
    store::{RowFilter, RowPatch},
};
use std::path::Path;

const NOW: i64 = 1_800_000_000_000;

fn card(number: u128) -> MemoryRow {
    let mut row = schema_defaults(vec![0.5; 4]);
    row.id = uuid::Uuid::from_u128(number).to_string();
    row.text = format!("Fixture card {number}");
    row.stored_by = "alpha".into();
    row.created_at = (NOW - 30 * 86_400_000).into();
    row
}

fn stores(path: &Path) -> (Store, Store) {
    let identity = serde_json::from_value(serde_json::json!({
        "provider":"local-transformers", "model":"fixture-space", "revision":"1",
        "dimension":4, "normalization":"l2", "prefixScheme":"[]", "instruction":"",
        "dtype":"float32", "tokenCap":null, "pooling":"mean", "artifacts":[]
    }))
    .unwrap();
    let first = Store::create(path, &identity, 4).unwrap();
    let second = Store::open(path, OpenMode::ReadWrite, Some(&identity)).unwrap();
    (first, second)
}

/// What another process writes between the read and the write is neither overwritten nor deleted.
#[test]
fn a_change_in_between_wins() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().canonicalize().unwrap().join("alpha");
    let (store, other) = stores(&path);
    store.upsert(&[card(1), card(2)]).unwrap();
    let all = RowFilter::default();
    let read = store.ownerless_cards(&all, NOW).unwrap();
    let ids: Vec<_> = read
        .cards
        .iter()
        .map(|card| card.access.id.as_str())
        .collect();
    assert_eq!(ids.len(), 2);
    let recalled = RowPatch {
        memory_strength: Some(0.99),
        ..RowPatch::default()
    };
    other.patch(ids[0], &recalled).unwrap();
    let faded: Vec<_> = ids.iter().map(|&id| (id, 0.5)).collect();
    let refused = |result: Result<usize, StoreError>| matches!(result, Err(StoreError::Busy));
    assert!(refused(store.fade_ownerless(&read, &faded, NOW)));
    assert!(refused(store.delete_ownerless(&read, &ids)));
    let strength = |id: &str| store.get(id).unwrap().unwrap().memory_strength.as_f64();
    assert_eq!([ids[0], ids[1]].map(strength), [Some(0.99), Some(1.)]);

    // Read anew, both go through, and a card that came in between is still there.
    let read = store.ownerless_cards(&all, NOW).unwrap();
    other.upsert(&[card(3)]).unwrap();
    assert_eq!(store.fade_ownerless(&read, &faded, NOW).unwrap(), 2);
    assert_eq!(strength(ids[0]), Some(0.5));
    let read = store.ownerless_cards(&all, NOW).unwrap();
    assert_eq!(read.cards.len(), 3);
    assert_eq!(store.delete_ownerless(&read, &ids).unwrap(), 2);
    assert_eq!(store.count(&all).unwrap(), 1);
    // The other handle goes on from there.
    assert_eq!(other.count(&all).unwrap(), 1);
    other.upsert(&[card(4)]).unwrap();
    assert_eq!(store.count(&all).unwrap(), 2);
}

#[test]
fn plugin_columns_and_their_index_stay_as_they_are() {
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    for form in [
        Form::Fresh,
        Form::Migrated,
        Form::Current,
        Form::CurrentNull,
        Form::UpgradedBase,
        Form::UpgradedPrevious,
    ] {
        let path = base.join(format!("{form:?}"));
        runtime.block_on(make_fixture(&path, form, false));
        let physical = runtime.block_on(physical_row(&path, ID));
        let store = Store::open(&path, OpenMode::ReadWrite, None).unwrap();
        let read = store.ownerless_cards(&RowFilter::default(), NOW).unwrap();
        let [card] = read.cards.as_slice() else {
            unreachable!("one row");
        };
        assert_eq!(card.chat.0.as_deref(), Some("sessionKey"));
        assert_eq!(store.fade_ownerless(&read, &[(ID, 0.25)], NOW).unwrap(), 1);
        let row = store.get(ID).unwrap().unwrap();
        assert_eq!(row.memory_strength.as_f64(), Some(0.25));
        assert_eq!(row.last_dynamics_at.as_f64(), Some(NOW as f64));
        assert_eq!(runtime.block_on(physical_row(&path, ID)), physical);
        drop(store);
        assert!(!copy_and_hash(&path, None).is_empty());
    }
}
