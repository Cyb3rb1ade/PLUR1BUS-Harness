#![allow(clippy::unwrap_used, clippy::panic, reason = "fixture assertions")]

#[allow(
    clippy::duplicate_mod,
    reason = "each unit suite mounts its own fixture"
)]
#[path = "../../tests/support/plugin_7293.rs"]
mod plugin_7293;
use crate::store::{OpenMode, RowFilter, RowPatch, Store};
use plugin_7293::Setup;
use serde_json::json;

/// A planned row is compared with the stored one: both carry the rounded half-life, so the
/// take-back removes an unchanged row and the daily decay still finds it.
#[test]
fn comparisons_expect_the_rounded_half_life() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    let (identity, tables) = grown(&root);
    for table in tables {
        let store = Store::open(&table.path, OpenMode::ReadWrite, Some(&identity)).unwrap();
        let mut planned = crate::capture::row_defaults::schema_defaults(vec![0.5; 4]);
        planned.id = "00000000-0000-4000-8000-000000000061".into();
        planned.text = "A planned note".into();
        planned.agent_id = "agent-grown".into();
        planned.stored_by = "agent-grown".into();
        planned.scope = "agent-private".into();
        planned.half_life_days = serde_json::Number::from_f64(40.5).unwrap();
        let planned = store.fitted(planned).unwrap();
        store.upsert(std::slice::from_ref(&planned)).unwrap();
        let stored = store.get(&planned.id).unwrap().unwrap();
        assert_eq!(
            stored.half_life_days.as_f64(),
            planned.half_life_days.as_f64(),
            "{}",
            table.stage
        );
        assert_eq!(
            crate::store::row::persisted_projection(&planned)
                .unwrap()
                .half_life_days,
            stored.half_life_days
        );
        assert_eq!(
            store
                .write_daily_decay(&stored, 0.5, 1_800_000_000_000)
                .unwrap(),
            1,
            "{}",
            table.stage
        );
        let decayed = store.get(&planned.id).unwrap().unwrap();
        store
            .delete_capture_admission_row(&decayed, &Default::default())
            .unwrap();
        assert!(store.get(&planned.id).unwrap().is_none());
    }
}

#[test]
fn rounding_is_noted_once_per_table_and_only_where_it_happens() {
    use crate::store::grown_columns::note_rounding;
    use arrow_schema::{DataType, Field, Schema};
    let of = |kind| Schema::new(vec![Field::new("halfLifeDays", kind, false)]);
    let (integer, decimal) = (of(DataType::Int64), of(DataType::Float64));
    let table = std::path::Path::new("/nowhere/note-once");
    let other = std::path::Path::new("/nowhere/note-other");
    assert!(!note_rounding(table, &decimal, [40.5]));
    assert!(!note_rounding(table, &integer, [40.]));
    assert!(note_rounding(table, &integer, [40., 40.5]));
    assert!(!note_rounding(table, &integer, [41.5]));
    assert!(note_rounding(other, &integer, [41.5]));
}

/// The hint of `import verify` promises only what the pinned plugin list really appends.
#[test]
fn every_appendable_column_is_appended_by_the_current_plugin() {
    let schema: serde_json::Value =
        serde_json::from_str(include_str!("../../tests/fixtures/plugin-7293/schema.json")).unwrap();
    let appended = schema["grownForms"]["addColumns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|column| column["name"].as_str().unwrap())
        .collect::<std::collections::HashSet<_>>();
    let columns = crate::store::row::arrow_schema(4).unwrap();
    let appendable = columns
        .fields()
        .iter()
        .map(|field| field.name().as_str())
        .filter(|name| crate::store::grown_columns::appendable(name))
        .collect::<Vec<_>>();
    assert_eq!(appendable.len(), 63);
    for name in appendable {
        assert!(appended.contains(name), "{name}");
    }
}

/// Every write that first compares a row read from the store finds it again on a grown table:
/// Lance refuses a decimal literal against an `Int64` column.
#[test]
fn compare_and_write_operations_find_their_row_on_every_grown_form() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    let (identity, tables) = grown(&root);
    let id = |n: u8| format!("00000000-0000-4000-8000-0000000000{n}");
    for table in tables {
        let store = Store::open(&table.path, OpenMode::ReadWrite, Some(&identity)).unwrap();
        let scope = RowFilter::default();
        let get = |n: u8| store.get(&id(n)).unwrap().unwrap();
        let stage = &table.stage;
        // Numbers that are not zero, so that each comparison has a value to match.
        for n in [51, 52, 54] {
            let patch = RowPatch {
                updated_at: Some(1_768_305_600_000.),
                ..Default::default()
            };
            store.patch(&id(n), &patch).unwrap();
        }
        let kind = store.classify_critical_row(&scope, &get(51), "note");
        assert_eq!(kind, Ok(1), "{stage} classify");
        let due = RowPatch {
            reminder_status: Some("due".into()),
            ..Default::default()
        };
        let sent = store.dispatch_reminder(&scope, &get(54), &due, None);
        assert_eq!(sent, Ok(1), "{stage} reminder");
        let pending = RowPatch {
            emotion_status: Some("pending_t3".into()),
            ..Default::default()
        };
        store.patch(&id(52), &pending).unwrap();
        let refined = RowPatch {
            emotion_status: Some("final".into()),
            half_life_days: Some(90.),
            ..Default::default()
        };
        let done = store.refine_pending_row(&scope, &get(52), &refined);
        assert_eq!(done, Ok(1), "{stage} refine");
        let request = crate::context::RequestContext::build(
            &serde_json::from_value(json!({
                "agentId":"agent-grown", "workspace":"workspace:v1:fixture", "channel":"cli",
                "accountId":"fixture", "chat":{"id":"fixture","kind":"direct"},
                "trust":"inferred"
            }))
            .unwrap(),
            &serde_json::from_value(json!({"origin":"user","background":false})).unwrap(),
            &crate::contract::testing::FakeHost::new(
                root.join("state"),
                serde_json::from_value(json!({})).unwrap(),
            ),
        );
        if let Ok(request) = request {
            store
                .daily_decay_candidates(&request, 1_900_000_000_000, 0, 10)
                .unwrap_or_else(|e| panic!("{stage} candidates: {e:?}"));
        } else {
            panic!("{:?}", request.err());
        }
        let archived = store.archive_gc_row(&scope, &get(52));
        assert_eq!(archived, Ok(1), "{stage} archive");
        store
            .reminders_for_recall(&scope, None, 1_900_000_000_000)
            .unwrap();
        store.stale_criticals(&scope, 1_900_000_000_000).unwrap();
        store.purge_expired(1_900_000_000_000).unwrap();
        let valid = RowFilter {
            valid_at: Some(1_900_000_000_000),
            ..Default::default()
        };
        store
            .count(&valid)
            .unwrap_or_else(|e| panic!("{stage}: {e:?}"));
    }
}

fn grown(
    root: &std::path::Path,
) -> (
    crate::contract::VectorSpaceIdentity,
    Vec<plugin_7293::Grown>,
) {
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
        root,
        &Setup {
            identity_json: &json,
            identity_id: &id,
            dimension: 4,
            workspace_identity: "workspace:v1:fixture",
            user_principal: "user:v1:fixture",
        },
    );
    (identity, tables)
}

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
                &RowPatch {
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

/// Upkeep of the cards that name no person writes its two columns in the type the table has them in, and
/// leaves every other value as it is.
#[test]
fn ownerless_cards_fade_and_go_on_every_grown_form() {
    const NOW: i64 = 1_900_000_000_000;
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    let (identity, tables) = grown(&root);
    for table in tables {
        let store = Store::open(&table.path, OpenMode::ReadWrite, Some(&identity)).unwrap();
        let rows = || {
            let mut rows = store.scan(&RowFilter::default(), 100).unwrap();
            rows.sort_by(|a, b| a.id.cmp(&b.id));
            rows.iter()
                .map(|row| serde_json::to_value(row).unwrap())
                .collect::<Vec<_>>()
        };
        let mut expected = rows();
        let read = store.ownerless_cards(&RowFilter::default(), NOW).unwrap();
        let due: Vec<_> = read
            .cards
            .iter()
            .filter_map(|card| Some((card.access.id.as_str(), card.faded?)))
            .collect();
        assert_eq!(due.len(), plugin_7293::GROWN_ACTIVE, "{}", table.stage);
        assert_eq!(store.fade_ownerless(&read, &due, NOW).unwrap(), due.len());
        for row in &mut expected {
            if let Some((_, strength)) = due.iter().find(|(id, _)| row["id"] == *id) {
                row["memoryStrength"] = json!(strength);
                let whole = row["lastDynamicsAt"].is_i64() || row["lastDynamicsAt"].is_u64();
                row["lastDynamicsAt"] = if whole { json!(NOW) } else { json!(NOW as f64) };
            }
        }
        assert_eq!(rows(), expected, "{}", table.stage);
        let read = store.ownerless_cards(&RowFilter::default(), NOW).unwrap();
        assert!(read.cards.iter().all(|card| card.faded.is_none()));
        let first = read.cards[0].access.id.clone();
        assert_eq!(store.delete_ownerless(&read, &[&first]).unwrap(), 1);
        expected.retain(|row| row["id"] != *first);
        assert_eq!(rows(), expected, "{}", table.stage);
    }
}
