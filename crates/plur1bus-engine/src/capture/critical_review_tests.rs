#![allow(clippy::unwrap_used, reason = "fixture assertions")]
use super::*;
use crate::{capture::row_defaults::schema_defaults, rpc::diagnostics::reported};

const NOW: i64 = 1_800_000_000_000;

fn scratch() -> tempfile::TempDir {
    tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap()
}

/// A card with a type its person has to confirm, made `hours` ago.
fn card(id: u128, hours: i64) -> MemoryRow {
    let mut row = schema_defaults(vec![0.; 4]);
    row.id = uuid::Uuid::from_u128(id).to_string();
    row.type_ = "person".into();
    row.agent_id = "alpha".into();
    row.created_at = (NOW - hours * HOUR_MS).into();
    row
}

fn begin(reviews: &Reviews, rows: &[&MemoryRow], now: i64) {
    reviews
        .begin(rows, "person", now, &Cancel::never())
        .unwrap();
}

#[test]
fn a_card_waits_a_day_from_its_classification_and_not_from_its_making() {
    let base = scratch();
    let (row, part) = (card(1, 100), card(2, 100));
    let before = Reviews::new(base.path());
    // Nothing says when it got its type, so it counts from its making, and that is long ago.
    assert_eq!(before.answer_by(&row), NOW - 76 * HOUR_MS);
    assert!(is_undecided(&row, NOW) && !before.is_waiting(&row, NOW));
    begin(&before, &[&row, &part], NOW);
    for reviews in [before, Reviews::new(base.path())] {
        for row in [&row, &part] {
            assert_eq!(reviews.answer_by(row), NOW + ANSWER_MS);
            assert!(reviews.is_waiting(row, NOW));
            assert!(reviews.is_waiting(row, NOW + ANSWER_MS - 1));
            assert!(!reviews.is_waiting(row, NOW + ANSWER_MS));
        }
        // Nobody is asked about a card past its own expiry.
        let mut brief = row.clone();
        brief.expires_at = (NOW + HOUR_MS).into();
        assert_eq!(reviews.answer_by(&brief), NOW + HOUR_MS);
        assert!(!reviews.is_waiting(&brief, NOW + HOUR_MS));
        // An answer ends it at once.
        let mut confirmed = row.clone();
        confirmed.confirmed = true;
        assert!(!reviews.is_waiting(&confirmed, NOW));
        // The time is that of this version of the card with this type.
        for change in [
            (|row| row.type_ = "beziehung".into()) as fn(&mut MemoryRow),
            |row| row.created_at = (NOW - 90 * HOUR_MS).into(),
            |row| row.id = uuid::Uuid::from_u128(3).to_string(),
        ] {
            let mut other = row.clone();
            change(&mut other);
            assert!(!reviews.is_waiting(&other, NOW));
        }
    }
    // Two agents know nothing of each other's cards.
    let mut foreign = row.clone();
    foreign.agent_id = "beta".into();
    assert!(!Reviews::new(base.path()).is_waiting(&foreign, NOW));
    assert_eq!(reported::take(), []);
}

/// A file that a plugin left beside the tables can be read, and one of ours by a plugin.
#[test]
fn the_times_are_kept_as_a_plugin_keeps_them() {
    let base = scratch();
    let mut row = card(0, 0);
    row.id = "00000000-0000-4000-8000-000000000001".into();
    begin(&Reviews::new(base.path()), &[&row], NOW);
    let file = base.path().join("_critical-review/alpha.json");
    let kept: serde_json::Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    // createHash("sha256").update(JSON.stringify([id, String(createdAt), type])).digest("hex")
    let name = "e467da901760f17760e95ef658212d6e830d42053a982979db4cb05819e9e5f2";
    assert_eq!(kept, serde_json::json!({ name: NOW }));
}

#[test]
fn times_nobody_needs_any_more_are_dropped() {
    let base = scratch();
    let reviews = Reviews::new(base.path());
    begin(&reviews, &[&card(1, 0)], NOW - KEEP_MS);
    begin(&reviews, &[&card(2, 0)], NOW - KEEP_MS + 1);
    begin(&reviews, &[&card(3, 0)], NOW);
    let kept = reviews.times("alpha").unwrap();
    let rows = [card(1, 0), card(2, 0), card(3, 0)];
    let kept = rows.map(|row| kept.contains_key(&name(&row, "person")));
    assert_eq!(kept, [false, true, true]);
}

/// Without the times nobody knows whether a card had its day. It keeps waiting, never longer than it can
/// have to, and it is said.
#[test]
fn a_damaged_file_takes_no_card_its_day() {
    for damage in [
        "{broken",
        "[]",
        r#"{"short":1}"#,
        r#"{"0000000000000000000000000000000000000000000000000000000000000001":0}"#,
        r#"{"0000000000000000000000000000000000000000000000000000000000000001":"soon"}"#,
    ] {
        let base = scratch();
        let (row, old) = (card(1, 100), card(2, 300));
        begin(&Reviews::new(base.path()), &[&row, &old], NOW);
        let file = base.path().join("_critical-review/alpha.json");
        std::fs::write(&file, damage).unwrap();
        assert_eq!(reported::take(), []);

        let reviews = Reviews::new(base.path());
        assert!(reviews.is_waiting(&row, NOW), "{damage}");
        let longest = NOW + (MAX_LOOKBACK_HOURS + 1 + 24 - 100) * HOUR_MS;
        assert_eq!(reviews.answer_by(&row), longest);
        assert!(
            !reviews.is_waiting(&old, NOW),
            "no card gets a type so late"
        );
        assert_eq!(reported::take(), [("critical-review", "times-unusable")]);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), damage);

        // The next classification makes the file usable again. What it held counts from now.
        let later = NOW + 5 * HOUR_MS;
        let new = card(3, 1);
        begin(&reviews, &[&new], later);
        assert_eq!(reported::take(), [("critical-review", "times-replaced")]);
        for reviews in [reviews, Reviews::new(base.path())] {
            for row in [&row, &new] {
                assert_eq!(reviews.answer_by(row), later + ANSWER_MS, "{damage}");
            }
            assert!(!reviews.is_waiting(&old, NOW));
        }
        // Later ones have a time of their own again.
        let reviews = Reviews::new(base.path());
        begin(&reviews, &[&card(4, 0)], later + HOUR_MS);
        assert_eq!(reviews.answer_by(&card(4, 0)), later + HOUR_MS + ANSWER_MS);
        assert_eq!(reviews.answer_by(&row), later + ANSWER_MS);
        assert_eq!(reported::take(), []);
    }
}

#[test]
fn without_a_place_for_the_time_there_is_none() {
    let base = scratch();
    std::fs::write(base.path().join("_critical-review"), "a file").unwrap();
    let reviews = Reviews::new(base.path());
    let row = card(1, 1);
    let kept = reviews.begin(&[&row], "person", NOW, &Cancel::never());
    assert!(kept.is_err());
    assert!(reviews.is_waiting(&row, NOW));
    assert_eq!(reported::take(), [("critical-review", "times-unusable")]);
}

/// A clock that was wrong once must not hide a card for years.
#[test]
fn a_time_that_cannot_be_right_holds_no_card_back_for_long() {
    let base = scratch();
    let reviews = Reviews::new(base.path());
    let row = card(1, 1);
    begin(&reviews, &[&row], NOW + 9000 * 24 * HOUR_MS);
    assert!(reviews.is_waiting(&row, NOW));
    assert_eq!(reviews.answer_by(&row), NOW - HOUR_MS + LONGEST_MS);
}
