//! The composed insert and merge on a grown table. A configured half-life of zero or less
//! passes the row formula unrounded, the only way these paths compute a fraction.
use super::insert_tests::{reopen, Reopened};
use super::*;

#[path = "grown_ops.rs"]
mod grown_ops;

const ID: &str = "33333333-3333-4333-8333-333333333333";

fn params() -> plur1bus_engine::text::json::TolerantJsonValue {
    parse_json(r#"{"text":"A synthetic decision","category":"decision","ttl":"session"}"#).unwrap()
}

fn configured(root: &Path) -> Reopened {
    let p = reopen(root);
    p.host.config.lock().unwrap()["recall"] = json!({"halfLifeDaysMap":{
        "transient":-0.5,"longContext":-0.5,"project":-0.5,"episodic":-0.5
    }});
    *p.host.answer.lock().unwrap() = Ok(
        r#"{"merge":true,"reason":"fixture","mergedText":"A synthetic decision with additional context"}"#
            .into(),
    );
    p
}

/// The fixture table, grown; for an insert without the rows that would make it a duplicate.
fn grown(insert: bool) -> Fixture {
    let f = setup();
    if insert {
        f.base
            .store
            .delete(&[SOURCE, "00000000-0000-4000-8000-000000000002"])
            .unwrap();
    }
    grown_ops::grow(&f.base.root.path().join("store/alpha"));
    f
}

fn native(p: &Reopened, cut: Option<&'static str>) -> NativeMerge {
    NativeMerge::new(p.reader.clone(), p.journal.clone()).with_observer(Arc::new(move |stage| {
        if Some(stage) == cut {
            Err(StoreError::Unavailable.into())
        } else {
            Ok(())
        }
    }))
}

fn insert(p: &Reopened, merge: &NativeMerge) -> Result<bool, EngineError> {
    let selected = merge.select_normal(
        &params(),
        &p.base.principal,
        &p.base.agent,
        &Cancel::never(),
    )?;
    merge
        .store_selected(
            &selected,
            uuid::Uuid::parse_str(ID).unwrap(),
            &p.base.principal,
            &p.base.agent,
            &Cancel::never(),
        )
        .map(|stored| stored.replayed)
}

/// The one row the operation added. It is the row its receipt planned, apart from the half-life
/// the receipt holds, which is returned.
fn stored_once(p: &Reopened, root: &Path, prefix: &str, row: &str, total: usize) -> Value {
    let rows = p
        .base
        .store
        .scan(&plur1bus_engine::store::RowFilter::default(), 10)
        .unwrap();
    assert_eq!(rows.len(), total);
    let added: Vec<_> = rows
        .iter()
        .filter(|row| row.id != SOURCE && row.id != "00000000-0000-4000-8000-000000000002")
        .collect();
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].half_life_days.as_f64(), Some(1.));
    let planned = grown_ops::read(&grown_ops::receipt(root, prefix))["plan"][row].clone();
    let mut stored = serde_json::to_value(added[0]).unwrap();
    stored["halfLifeDays"] = planned["halfLifeDays"].clone();
    assert_eq!(planned, stored);
    planned["halfLifeDays"].clone()
}

const INSERT: &str = "native-normal-store-";
const MERGE: &str = "native-durable-merge-";

#[test]
fn an_insert_on_a_grown_table_runs_through_and_resumes_after_a_reopen() {
    for cut in [None, Some("normal-prepared"), Some("normal-row-write")] {
        let f = grown(true);
        let root = f.base.root.path();
        let p = configured(root);
        let merge = native(&p, cut);
        let first = insert(&p, &merge);
        assert_eq!(first.is_err(), cut.is_some(), "{cut:?}: {first:?}");
        drop((merge, p));
        let p = configured(root);
        let opened = NativeMerge::open(p.reader.clone(), p.journal.clone()).unwrap();
        NativeMerge::open(p.reader.clone(), p.journal.clone()).unwrap();
        drop(opened);
        assert_eq!(
            stored_once(&p, root, INSERT, "row", 1),
            json!(1.0),
            "{cut:?}"
        );
    }
}

#[test]
fn an_insert_prepared_with_the_unrounded_half_life_still_resolves() {
    let f = grown(true);
    let root = f.base.root.path();
    let p = configured(root);
    assert!(insert(&p, &native(&p, Some("normal-prepared"))).is_err());
    drop(p);
    grown_ops::unround(&grown_ops::receipt(root, INSERT), "row", -0.5);
    let p = configured(root);
    NativeMerge::open(p.reader.clone(), p.journal.clone()).unwrap();
    NativeMerge::open(p.reader.clone(), p.journal.clone()).unwrap();
    assert_eq!(stored_once(&p, root, INSERT, "row", 1), json!(-0.5));
}

fn merge_source(p: &Reopened, merge: &NativeMerge) -> Result<bool, EngineError> {
    merge
        .merge_normal(
            SOURCE,
            &params(),
            &p.base.principal,
            &p.base.agent,
            &Cancel::never(),
        )
        .map(|done| done.is_some())
}

#[test]
fn a_composed_merge_on_a_grown_table_runs_through_and_resumes_after_a_reopen() {
    for cut in [None, Some("prepared"), Some("replacement-write")] {
        let f = grown(false);
        let root = f.base.root.path();
        let p = configured(root);
        let merge = native(&p, cut);
        let first = merge_source(&p, &merge);
        assert_eq!(first.is_err(), cut.is_some(), "{cut:?}: {first:?}");
        drop((merge, p));
        let p = configured(root);
        NativeMerge::open(p.reader.clone(), p.journal.clone()).unwrap();
        NativeMerge::open(p.reader.clone(), p.journal.clone()).unwrap();
        assert!(p.base.store.get(SOURCE).unwrap().is_none(), "{cut:?}");
        assert_eq!(
            stored_once(&p, root, MERGE, "replacement", 2),
            json!(1.0),
            "{cut:?}"
        );
        assert_eq!(p.embed.calls.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn a_composed_merge_prepared_with_the_unrounded_half_life_still_resolves() {
    let f = grown(false);
    let root = f.base.root.path();
    let p = configured(root);
    assert!(merge_source(&p, &native(&p, Some("prepared"))).is_err());
    drop(p);
    grown_ops::unround(&grown_ops::receipt(root, MERGE), "replacement", -0.5);
    let p = configured(root);
    NativeMerge::open(p.reader.clone(), p.journal.clone()).unwrap();
    NativeMerge::open(p.reader.clone(), p.journal.clone()).unwrap();
    assert!(p.base.store.get(SOURCE).unwrap().is_none());
    assert_eq!(stored_once(&p, root, MERGE, "replacement", 2), json!(-0.5));
}
