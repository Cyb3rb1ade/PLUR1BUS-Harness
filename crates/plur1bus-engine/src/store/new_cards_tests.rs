//! A new card beside the columns of a plugin, and reading back what was written just now.
#![allow(clippy::unwrap_used, reason = "physical store assertions")]
use super::{
    super::{
        plugin_store::{make_fixture, physical_row, Form, ID},
        OpenMode, Store,
    },
    NEWER, WHOLE_TABLE,
};
use crate::{
    contract::MemoryRow,
    store::{origin_stamp::OriginStamp, RowPatch},
};
use std::path::PathBuf;

const FORMS: [Form; 3] = [Form::Current, Form::CurrentNull, Form::UpgradedBase];

/// A table with columns of a plugin and one card in it, opened for writing.
fn plugin(scratch: &tempfile::TempDir, form: Form) -> (PathBuf, Store) {
    let path = scratch.path().canonicalize().unwrap();
    let path = path.join(format!("{form:?}"));
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(make_fixture(&path, form, false));
    let store = Store::open(&path, OpenMode::ReadWrite, None).unwrap();
    (path, store)
}
fn new(store: &Store, text: &str) -> MemoryRow {
    let width = store.get(ID).unwrap().unwrap().vector.len();
    let mut card = crate::capture::row_defaults::schema_defaults(vec![0.25; width]);
    card.id = uuid::Uuid::new_v4().to_string();
    card.text = text.into();
    card.stored_by = "agent".into();
    store.fitted(card).unwrap()
}

/// A card with every column, its numbers as a table has them.
fn whole(card: &MemoryRow) -> serde_json::Value {
    let mut card = serde_json::to_value(card).unwrap();
    for value in card.as_object_mut().unwrap().values_mut() {
        if let Some(number) = value.as_f64() {
            *value = number.into();
        }
    }
    card
}
fn read_back(store: &Store, id: &str) -> serde_json::Value {
    whole(&store.get(id).unwrap().unwrap())
}

/// What the plugin's columns hold for a new card, and all the rest of it, is what the ordinary write makes
/// of it, which looks for an earlier row first.
#[test]
fn a_new_card_beside_plugin_columns_is_as_the_ordinary_write_makes_it() {
    let scratch = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    for form in FORMS {
        let (path, store) = plugin(&scratch, form);
        let ordinary = new(&store, "The archive uses green labels.");
        store.upsert(std::slice::from_ref(&ordinary)).unwrap();
        let mut card = ordinary.clone();
        card.id = uuid::Uuid::new_v4().to_string();
        let blank = OriginStamp::default();
        store.upsert_stamped(&card, &blank).unwrap();
        let (ordinary, new) = runtime.block_on(async {
            (
                physical_row(&path, &ordinary.id).await,
                physical_row(&path, &card.id).await,
            )
        });
        assert!(!new.1.is_empty(), "{form:?}");
        assert_eq!(new, ordinary, "{form:?}");
        assert_eq!(read_back(&store, &card.id), whole(&card), "{form:?}");
    }
}

/// An ID that is taken: the card is written as an ordinary one is, so what the plugin put into its columns
/// stays, and there is one row of the ID as before.
#[test]
fn a_card_whose_id_is_taken_keeps_what_the_plugin_wrote() {
    let scratch = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    for form in FORMS {
        let (path, store) = plugin(&scratch, form);
        let before = runtime.block_on(physical_row(&path, ID));
        let mut card = store.get(ID).unwrap().unwrap();
        let count = store.count(&crate::store::RowFilter::default()).unwrap();
        card.importance = serde_json::Number::from_f64(0.875).unwrap();
        store
            .upsert_stamped(&card, &OriginStamp::default())
            .unwrap();
        assert!(!before.1.is_empty(), "{form:?}");
        assert_eq!(
            runtime.block_on(physical_row(&path, ID)),
            before,
            "{form:?}"
        );
        assert_eq!(read_back(&store, ID), whole(&card), "{form:?}");
        let now = store.count(&crate::store::RowFilter::default()).unwrap();
        assert_eq!(now, count, "{form:?}");
    }
}

/// Two handles of one table insert at the same time. Whoever comes second looks at the table again, and no
/// card is lost or there twice.
#[test]
fn cards_inserted_side_by_side_are_all_there() {
    const CARDS: usize = 8;
    let scratch = tempfile::tempdir().unwrap();
    let (path, one) = plugin(&scratch, Form::Current);
    let two = Store::open(&path, OpenMode::ReadWrite, None).unwrap();
    let everything = crate::store::RowFilter::default();
    let before = one.count(&everything).unwrap();
    let ids: Vec<String> = std::thread::scope(|scope| {
        let writers = [&one, &two].map(|store| {
            scope.spawn(move || {
                let write = |n| {
                    let card = new(store, &format!("Card {n}."));
                    let blank = OriginStamp::default();
                    store.upsert_stamped(&card, &blank).unwrap();
                    card.id
                };
                (0..CARDS).map(write).collect::<Vec<_>>()
            })
        });
        writers
            .into_iter()
            .flat_map(|w| w.join().unwrap())
            .collect()
    });
    let after = Store::open(&path, OpenMode::ReadWrite, None).unwrap();
    assert_eq!(after.count(&everything).unwrap(), before + 2 * CARDS);
    let ids: Vec<_> = ids.iter().map(String::as_str).collect();
    assert_eq!(after.get_many(&ids).unwrap().len(), 2 * CARDS);
}

/// Cards that were written just now are read without the rest of the table. What happened to them since
/// counts: one that was changed is read as it is now, one that is gone is missing, and one below newer
/// cards is found in the whole table.
#[test]
fn cards_written_just_now_are_read_from_the_newest_fragments() {
    let scratch = tempfile::tempdir().unwrap();
    for form in FORMS {
        let (_, store) = plugin(&scratch, form);
        let write = |text: &str| {
            let card = new(&store, text);
            store
                .upsert_stamped(&card, &OriginStamp::default())
                .unwrap();
            card
        };
        let read = |ids: &[&str]| {
            WHOLE_TABLE.set(0);
            let found = store.get_stored(ids).unwrap();
            let fell_back = WHOLE_TABLE.get();
            let expected = store.get_many(ids).unwrap();
            assert_eq!(
                serde_json::to_value(&found).unwrap(),
                serde_json::to_value(&expected).unwrap(),
                "{form:?}"
            );
            (found.len(), fell_back)
        };
        let (one, two) = (write("One."), write("Two."));
        let ids = [one.id.as_str(), two.id.as_str()];
        assert_eq!(read(&[]), (0, 0));
        assert_eq!(read(&ids), (2, 0), "{form:?}");
        let patch = RowPatch {
            importance: Some(0.875),
            ..RowPatch::default()
        };
        store.patch(&one.id, &patch).unwrap();
        assert_eq!(read(&ids), (2, 0), "{form:?}");
        let known = store.get_stored(&ids).unwrap();
        assert_eq!(known[&one.id].importance.as_f64(), Some(0.875));
        assert_eq!(whole(&known[&two.id]), whole(&two));
        store.delete(&[&two.id]).unwrap();
        assert_eq!(read(&ids), (1, 1), "{form:?}");
        for n in 0..=NEWER {
            write(&format!("Newer {n}."));
        }
        assert_eq!(read(&[&one.id]), (1, 1), "{form:?}");
        assert_eq!(read(&[ID, "00000000-0000-4000-8000-0000000000ff"]), (1, 1));
    }
}
