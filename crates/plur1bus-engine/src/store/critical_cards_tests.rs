//! The rule of `critical_review` and the SQL beside it take the same cards, whatever made the table.
#![allow(clippy::unwrap_used, reason = "fixture assertions")]
use super::Answer;
use crate::{
    capture::{critical_review as rule, row_defaults::schema_defaults},
    contract::{MemoryRow, StoreError},
    recall::lifecycle::is_recall_entry_live,
    store::{grown_columns::tests::grown, OpenMode, RowFilter, RowPatch, Store},
};

const NOW: i64 = 1_800_000_000_000;
const HOUR: i64 = 3_600_000;

/// A table of the engine and the tables of older plugins, in some of which `confirmed` is a number.
fn tables(root: &std::path::Path) -> Vec<(String, Store)> {
    let (identity, grown) = grown(root);
    let own = Store::create_own(&root.join("own"), &identity, 4).unwrap();
    let grown = grown.into_iter().map(|table| {
        let store = Store::open(&table.path, OpenMode::ReadWrite, Some(&identity)).unwrap();
        (table.stage, store)
    });
    std::iter::once(("own".to_owned(), own))
        .chain(grown)
        .collect()
}

fn card(id: usize, kind: &str) -> MemoryRow {
    let mut row = schema_defaults(vec![0.5; 4]);
    row.id = format!("00000000-0000-4000-9000-{id:012}");
    row.type_ = kind.into();
    row.text = format!("Card {id}");
    row.agent_id = "agent".into();
    row.stored_by = "agent".into();
    row.source_message_role = "user".into();
    row.created_at = (NOW - HOUR).into();
    row
}

/// Cards of each type, and beside each the same with one thing changed.
fn cards() -> Vec<(String, MemoryRow)> {
    type Change = (&'static str, fn(&mut MemoryRow));
    let changes: [Change; 20] = [
        ("as it is", |_| {}),
        ("confirmed", |row| row.confirmed = true),
        ("a reminder", |row| row.memory_kind = "reminder".into()),
        ("without a kind", |row| row.memory_kind.clear()),
        ("archived", |row| row.status = "archived".into()),
        ("superseded", |row| row.status = "superseded".into()),
        ("deleted", |row| row.status = "deleted".into()),
        ("without a status", |row| row.status.clear()),
        ("refuted", |row| row.epistemic_status = "invalidated".into()),
        ("not quite refuted", |row| {
            row.epistemic_status = " Invalidated ".into()
        }),
        ("disputed", |row| row.epistemic_status = "disputed".into()),
        ("trusted", |row| row.epistemic_status = "trusted".into()),
        ("past its expiry", |row| row.expires_at = NOW.into()),
        ("before its expiry", |row| row.expires_at = (NOW + 1).into()),
        ("told in a dream", |row| row.origin = "dream".into()),
        ("a dream", |row| row.memory_class = "dream".into()),
        ("a day old", |row| {
            row.created_at = (NOW - rule::ANSWER_MS).into()
        }),
        ("almost a day old", |row| {
            row.created_at = (NOW - rule::ANSWER_MS + 1).into()
        }),
        ("very old", |row| row.created_at = 1.into()),
        ("without a time", |row| row.created_at = 0.into()),
    ];
    let mut cards = Vec::new();
    for kind in ["person", "zugang_passwort", "memory", "", "fakt", "note"] {
        for (name, change) in changes {
            let mut row = card(cards.len() + 1, kind);
            change(&mut row);
            cards.push((format!("{kind:?} {name}"), row));
        }
    }
    cards
}

#[test]
fn a_table_brings_exactly_the_cards_the_rule_takes() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    let cards = cards();
    let rows = cards.iter().map(|(_, row)| row.clone()).collect::<Vec<_>>();
    let reviews = rule::Reviews::new(&root);
    for (table, store) in tables(&root) {
        store.upsert(&rows).unwrap();
        let scope = RowFilter {
            agent_id: Some("agent".into()),
            ..RowFilter::default()
        };
        let names = |found: Vec<MemoryRow>| {
            let mut names = cards
                .iter()
                .filter(|(_, row)| found.iter().any(|it| it.id == row.id))
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>();
            assert_eq!(names.len(), found.len(), "{table}");
            names.sort_unstable();
            names
        };
        let taken = |takes: &dyn Fn(&MemoryRow) -> bool| {
            names(rows.iter().filter(|row| takes(row)).cloned().collect())
        };
        let undecided = names(store.undecided_cards(&scope, NOW).unwrap());
        assert_eq!(
            undecided,
            taken(&|row| rule::is_undecided(row, NOW)),
            "{table}"
        );
        assert_eq!(undecided.len(), 26, "{table}");
        let classifiable = names(store.classifiable_cards(&scope, NOW).unwrap());
        assert_eq!(
            classifiable,
            taken(&|row| rule::is_classifiable(row, NOW)),
            "{table}"
        );
        assert_eq!(classifiable.len(), 22, "{table}");
        // A search leaves out what waits for certain, and nothing else that recall could show.
        let search = RowFilter {
            unless_waiting_at: Some(NOW),
            ..scope.clone()
        };
        let searched = names(store.scan(&search, 1000).unwrap());
        for (name, row) in &cards {
            let shown = is_recall_entry_live(row, NOW, None) && !reviews.is_waiting(row, NOW);
            let brought = searched.contains(&name.as_str());
            assert!(brought || !shown, "{table}: {name}");
            assert!(!brought || !reviews.is_waiting(row, NOW), "{table}: {name}");
        }
    }
}

#[test]
fn the_newest_cards_come_first_and_the_scope_counts() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    let (_, store) = tables(&root).remove(0);
    let mut rows = [card(1, "memory"), card(2, "memory"), card(3, "memory")];
    rows[1].created_at = NOW.into();
    rows[2].agent_id = "another".into();
    store.upsert(&rows).unwrap();
    let scope = RowFilter {
        agent_id: Some("agent".into()),
        ..RowFilter::default()
    };
    let found = store.classifiable_cards(&scope, NOW).unwrap();
    assert_eq!(
        found.iter().map(|row| &row.id).collect::<Vec<_>>(),
        [&rows[1].id, &rows[0].id]
    );
}

#[test]
fn a_type_and_an_answer_are_written_once_and_only_to_the_card_that_was_read() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    for (table, store) in tables(&root) {
        let scope = RowFilter::default();
        let get = |row: &MemoryRow| store.get(&row.id).unwrap().unwrap();
        let state = |row: &MemoryRow| {
            let row = get(row);
            (row.type_, row.confirmed)
        };
        let mut whole = card(1, "memory");
        // A writer set this. Nobody has seen the card as a critical one.
        whole.confirmed = true;
        let part = card(2, "");
        let changed = card(3, "memory");
        let plain = card(4, "memory");
        store
            .upsert(&[whole.clone(), part.clone(), changed.clone(), plain.clone()])
            .unwrap();
        let text = RowPatch {
            text: Some("Said differently".into()),
            ..RowPatch::default()
        };
        store.patch(&changed.id, &text).unwrap();
        let group = [&whole, &part, &changed];
        let written = store.classify_cards(&scope, NOW, &group, "person");
        assert_eq!(written, Ok(2), "{table}");
        assert_eq!(state(&whole), ("person".into(), false), "{table}");
        assert_eq!(state(&part), ("person".into(), false), "{table}");
        assert_eq!(state(&changed), ("memory".into(), false), "{table}");
        let again = store.classify_cards(&scope, NOW, &[&whole], "geburtstag");
        assert_eq!(again, Ok(0), "{table}");
        let ordinary = store.classify_cards(&scope, NOW, &[&plain], "fakt");
        assert_eq!(ordinary, Ok(1), "{table}");
        assert_eq!(state(&plain), ("fakt".into(), false), "{table}");
        for kind in ["memory", "", "Person"] {
            let refused = store.classify_cards(&scope, NOW, &[&changed], kind);
            assert_eq!(refused, Err(StoreError::InvalidInput), "{table} {kind:?}");
        }

        let (yes, no) = (get(&whole), get(&part));
        let settle = |row, answer| store.settle_cards(&scope, NOW, &[row], answer);
        assert_eq!(settle(&yes, Answer::Accepted), Ok(1), "{table}");
        assert_eq!(settle(&no, Answer::Note), Ok(1), "{table}");
        assert_eq!(state(&whole), ("person".into(), true), "{table}");
        assert_eq!(state(&part), ("note".into(), true), "{table}");
        // Each answer is the last one.
        assert_eq!(settle(&yes, Answer::Note), Ok(0), "{table}");
        assert_eq!(settle(&no, Answer::Accepted), Ok(0), "{table}");
        assert_eq!(state(&whole), ("person".into(), true), "{table}");
        assert_eq!(state(&part), ("note".into(), true), "{table}");
    }
}
