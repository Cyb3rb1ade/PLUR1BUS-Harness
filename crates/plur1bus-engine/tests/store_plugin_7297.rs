//! Tables the plugin 7.29.5, 7.29.6 or 7.29.7 has opened for writing (`fixtures/plugin-7297`): every form is
//! read and written, what it holds in the new columns stays or goes by a rule, and no other arrangement of
//! them is taken for one of these forms.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "fixture assertions"
)]

#[path = "support/plugin_7293.rs"]
mod plugin_7293;
#[path = "support/plugin_7297.rs"]
mod plugin_7297;
use arrow_schema::{DataType, Field};
use plugin_7293::{card_id, Setup};
use plugin_7297::{full, words, Form, FORMS, FULL, HASH, LATE, MARKER, OLD, PLAIN, RECEIPT};
use plur1bus_engine::{
    contract::{Cancel, MemoryRow, StoreError, VectorSpaceIdentity},
    ops::reembedding::backend::{BackendConfig, GenerationBackend},
    store::{
        fragment_compactor::OptimizePlan,
        identity::canonical_identity,
        lance::{adopt_probe, fragment_optimize::OptimizeRun},
        shared_row::ShareMetadata,
        OpenMode, RowFilter, RowPatch, Store,
    },
};
use serde_json::{json, Map, Value};
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};

const DIM: usize = 4;
const CARDS: [u32; 4] = [OLD, FULL[0], FULL[1], PLAIN];

struct Built {
    _scratch: tempfile::TempDir,
    base: PathBuf,
    identity: VectorSpaceIdentity,
}

fn block_on<T>(future: impl std::future::Future<Output = T>) -> T {
    tokio::runtime::Runtime::new().unwrap().block_on(future)
}

fn setup<T>(run: impl FnOnce(VectorSpaceIdentity, &Setup<'_>) -> T) -> T {
    let space = json!({
        "provider":"local-transformers", "model":"fixture-space", "revision":"1",
        "dimension":DIM, "normalization":"l2", "prefixScheme":"[]", "instruction":"",
        "dtype":"float32", "tokenCap":null, "pooling":"mean", "artifacts":[]
    });
    let space = serde_json::from_value(space).unwrap();
    let (identity, json, id) = canonical_identity(&space).unwrap();
    let setup = Setup {
        identity_json: &json,
        identity_id: &id,
        dimension: DIM,
        workspace_identity: "workspace:v1:fixture",
        user_principal: "user:v1:fixture",
    };
    run(identity, &setup)
}

/// A store with a table of every form.
fn built() -> Built {
    let scratch = tempfile::tempdir().unwrap();
    let base = scratch.path().canonicalize().unwrap().join("store");
    let identity = setup(|identity, setup| {
        block_on(async {
            for form in &FORMS {
                let directory = base.join(form.place());
                plugin_7297::write(&directory, setup, form, &json!({})).await;
            }
        });
        identity
    });
    Built {
        _scratch: scratch,
        base,
        identity,
    }
}

impl Built {
    fn path(&self, form: &Form) -> PathBuf {
        self.base.join(form.place())
    }
    fn open(&self, form: &Form, mode: OpenMode) -> Store {
        Store::open(&self.path(form), mode, Some(&self.identity))
            .unwrap_or_else(|error| panic!("{}: {error:?}", form.name))
    }
}

fn held(directory: &Path, number: u32) -> Map<String, Value> {
    block_on(plugin_7297::held(directory, &card_id(number)))
}
fn everything(directory: &Path) -> Vec<Map<String, Value>> {
    CARDS.map(|number| held(directory, number)).to_vec()
}
fn card(store: &Store, number: u32) -> MemoryRow {
    store.get(&card_id(number)).unwrap().unwrap()
}
/// The whole row again, as a job writes it.
fn upsert(store: &Store, row: &MemoryRow, base: &Path) {
    match store.get_record(&row.id).unwrap().and_then(|r| r.sharing) {
        Some(sharing) => store.upsert_shared(&[(row.clone(), sharing)], base),
        None => store.upsert(std::slice::from_ref(row)),
    }
    .unwrap();
}

#[test]
fn every_form_is_read_and_holds_what_the_plugin_wrote() {
    let built = built();
    for form in &FORMS {
        let (name, path) = (form.name, built.path(form));
        for mode in [OpenMode::ReadOnly, OpenMode::ReadWrite] {
            let store = built.open(form, mode);
            assert_eq!(store.count(&RowFilter::default()).unwrap(), 4, "{name}");
            assert_eq!(store.scan(&RowFilter::default(), 9).unwrap().len(), 4);
            for number in CARDS {
                assert_eq!(card(&store, number).text, words(number), "{name}");
            }
            assert!(store.carries_unverified_origin(), "{name}");
            assert!(store.origin_unverified_now().unwrap(), "{name}");
        }
        let probed = adopt_probe::read(&path, &Cancel::never()).unwrap();
        assert_eq!(probed.len(), 4, "{name}");
        for column in form.columns() {
            assert_eq!(held(&path, OLD)[column], form.before(column), "{name}");
            for number in FULL {
                assert_eq!(held(&path, number)[column], full(column), "{name}");
            }
        }
        assert_eq!(held(&path, OLD).len(), form.columns().len(), "{name}");
    }
}

/// NULL stays NULL and a value stays a value, whichever way the rest of the row is written.
#[test]
fn a_write_that_leaves_the_text_alone_leaves_the_new_columns_alone() {
    let built = built();
    for form in &FORMS {
        let (name, path) = (form.name, built.path(form));
        let store = built.open(form, OpenMode::ReadWrite);
        let (before, schema) = (everything(&path), store.schema_text());
        for number in CARDS {
            let mut row = card(&store, number);
            let patches = [
                RowPatch {
                    confirmed: Some(true),
                    ..Default::default()
                },
                // The same words once more.
                RowPatch {
                    text: Some(row.text.clone()),
                    summary: Some(row.summary.clone()),
                    ..Default::default()
                },
                RowPatch {
                    summary: Some("A lantern.".into()),
                    ..Default::default()
                },
            ];
            for patch in &patches {
                store.patch(&row.id, patch).unwrap();
            }
            row = card(&store, number);
            assert!(row.confirmed && row.summary == "A lantern.", "{name}");
            row.retrieval_count = 3.into();
            row.summary = "Another summary.".into();
            upsert(&store, &row, &built.base);
            assert_eq!(card(&store, number).summary, "Another summary.", "{name}");
        }
        assert_eq!(everything(&path), before, "{name}");
        let plan = OptimizePlan {
            cleanup_ago_ms: 3_600_000,
            timeout_ms: 20_000,
            max_attempts: 1,
            retry_delay_ms: 1,
        };
        let done = store.optimize_fragments(&plan, &Cancel::never());
        assert_eq!(done, OptimizeRun::Compacted, "{name}");
        assert_eq!(
            store.delete(&[card_id(PLAIN).as_str()]).unwrap(),
            1,
            "{name}"
        );
        drop(store);
        let store = built.open(form, OpenMode::ReadOnly);
        assert_eq!(store.schema_text(), schema, "{name}");
        assert_eq!(store.count(&RowFilter::default()).unwrap(), 3, "{name}");
        assert_eq!(everything_but_plain(&path), before[..3], "{name}");
    }
}
fn everything_but_plain(directory: &Path) -> Vec<Map<String, Value>> {
    let left = CARDS[..3].iter();
    left.map(|number| held(directory, *number)).collect()
}

/// The hash is the one of the message the text was made from.
#[test]
fn a_new_text_has_no_hash_and_keeps_the_rest() {
    let built = built();
    for form in &FORMS {
        let (name, path) = (form.name, built.path(form));
        let store = built.open(form, OpenMode::ReadWrite);
        let patch = RowPatch {
            text: Some("The lantern hangs in the shed now.".into()),
            ..Default::default()
        };
        store.patch(&card_id(FULL[0]), &patch).unwrap();
        for number in [OLD, FULL[1]] {
            let mut row = card(&store, number);
            row.text = "The lantern hangs in the shed now.".into();
            upsert(&store, &row, &built.base);
        }
        for number in [OLD, FULL[0], FULL[1]] {
            let now = held(&path, number);
            for column in form.columns() {
                let expected = match column {
                    HASH => json!(""),
                    _ if number == OLD => form.before(column),
                    _ => full(column),
                };
                assert_eq!(now[column], expected, "{name} {number} {column}");
            }
        }
    }
}

/// A new card, and a copy somebody shares, attests nothing that was done with another one.
#[test]
fn a_new_card_and_a_shared_copy_say_nothing() {
    let built = built();
    for form in &FORMS {
        let (name, path) = (form.name, built.path(form));
        let store = built.open(form, OpenMode::ReadWrite);
        let mut row = card(&store, FULL[0]);
        row.id = card_id(90);
        if form.shared() {
            let sharing = ShareMetadata {
                source_memory_id: card_id(FULL[0]),
                source_agent_id: form.name.into(),
                share_idempotency_key: "fixture-copy".into(),
                share_provenance: "{}".into(),
            };
            store.upsert_shared(&[(row, sharing)], &built.base).unwrap();
        } else {
            store.upsert(&[row]).unwrap();
        }
        assert_eq!(card(&store, 90).text, words(FULL[0]), "{name}");
        let new = held(&path, 90);
        assert_eq!(new.len(), form.columns().len(), "{name}");
        for (column, value) in new {
            let nothing = if column == MARKER { "{}" } else { "" };
            assert_eq!(value, nothing, "{name} {column}");
        }
    }
}

/// Embedding a table anew copies every column but the vector.
#[test]
fn a_new_generation_keeps_the_form_and_every_value() {
    let built = built();
    let root = built.base.parent().unwrap();
    let cancel = Cancel::never();
    for form in FORMS.iter().filter(|form| !form.shared()) {
        let name = form.name;
        let active = root.join(format!("active-{name}"));
        std::fs::create_dir(&active).unwrap();
        std::fs::rename(built.path(form), active.join(name)).unwrap();
        let state = root.join(format!("state-{name}"));
        let backend = GenerationBackend::new(BackendConfig {
            state_root: state.clone(),
            active_root: active.clone(),
            active_shared_base: active.clone(),
            namespace: None,
            active_generation: "active".into(),
            active_selection: json!({"mode":"generation","generation":"active"}),
            active_fingerprint: json!({"provider":"openai","model":"fixture","dimensions":DIM}),
            active_secret_ref: None,
            config_revision: None,
        })
        .unwrap();
        let inventory = backend.inventory(&cancel).unwrap();
        let tables = inventory[0]["tables"].as_array().unwrap();
        let id = format!("{name}/memories");
        let mut rows = backend.read_source(&id, 0, 10, &cancel).unwrap();
        for row in &mut rows {
            row["vector"] = json!([0.6, 0.8]);
        }
        backend
            .create_generation("g1", Some("fixture"), 2, tables, None, &cancel)
            .unwrap();
        backend.write_target("g1", &id, &rows, &cancel).unwrap();
        backend.validate("g1", &cancel).unwrap();
        let target = state.join("generations/g1").join(name);
        let store = Store::open(&target, OpenMode::ReadWrite, None);
        let store = store.unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert_eq!(store.count(&RowFilter::default()).unwrap(), 4, "{name}");
        assert!(store.origin_unverified_now().unwrap(), "{name}");
        let source = everything(&active.join(name));
        assert_eq!(everything(&target), source, "{name}");
    }
}

/// A table of the Harness that a newer plugin has opened is the plugin's from then on, and is still used.
#[test]
fn a_table_of_the_harness_stays_usable_after_a_newer_plugin_opened_it() {
    let scratch = tempfile::tempdir().unwrap();
    let path = scratch.path().canonicalize().unwrap().join("agent");
    let built = built();
    let model = card(&built.open(&FORMS[0], OpenMode::ReadOnly), PLAIN);
    let store = Store::create_own(&path, &built.identity, DIM).unwrap();
    store.upsert(std::slice::from_ref(&model)).unwrap();
    assert!(!store.carries_unverified_origin());
    drop(store);
    block_on(plugin_7297::opens_for_writing(&path));
    let store = Store::open(&path, OpenMode::ReadWrite, Some(&built.identity)).unwrap();
    assert!(store.carries_unverified_origin());
    let null = [RECEIPT, HASH].map(|name| (name.to_owned(), Value::Null));
    assert_eq!(held(&path, PLAIN), null.into_iter().collect());
    let mut row = card(&store, PLAIN);
    row.text = "Changed since.".into();
    store.upsert(std::slice::from_ref(&row)).unwrap();
    assert_eq!(card(&store, PLAIN).text, "Changed since.");
    let held = held(&path, PLAIN);
    assert_eq!((&held[RECEIPT], &held[HASH]), (&Value::Null, &json!("")));
}

/// Where the new columns may stand and what they are is read from the plugin. Everything else is refused, by
/// whoever opens the table and before anything is written.
#[test]
fn every_other_arrangement_is_refused() {
    let field =
        |name: &str, kind: DataType, nullable: bool| Arc::new(Field::new(name, kind, nullable));
    let text = |name: &str| field(name, DataType::Utf8, true);
    let previous = || plugin_7293::fields(DIM, false);
    let appended = |new: Vec<Arc<Field>>| [previous(), new].concat();
    let inserted = |before: &str, new: Vec<Arc<Field>>| {
        let mut all = previous();
        let at = all.iter().position(|field| field.name() == before).unwrap();
        all.splice(at..at, new);
        all
    };
    let int = DataType::Int64;
    let cases = [
        (
            "a required receipt",
            appended(vec![field(RECEIPT, DataType::Utf8, false)]),
        ),
        (
            "a required hash",
            appended(vec![field(HASH, DataType::Utf8, false)]),
        ),
        (
            "a receipt that is a number",
            appended(vec![field(RECEIPT, int.clone(), true)]),
        ),
        (
            "a hash that is a number",
            appended(vec![field(HASH, DataType::Float64, true)]),
        ),
        (
            "a marker that is a number",
            appended(vec![field(MARKER, int, false)]),
        ),
        (
            "a receipt before its counter",
            inserted("retrievalCount", vec![text(RECEIPT)]),
        ),
        (
            "a hash before the counter",
            inserted("lastReplayed", vec![text(HASH)]),
        ),
        (
            "both behind the time",
            inserted("memoryStrength", vec![text(RECEIPT), text(HASH)]),
        ),
        (
            "the hash first in a seed row",
            inserted("lastRetrievedAt", vec![text(HASH), text(RECEIPT)]),
        ),
        (
            "a marker in a seed row",
            inserted("lastRetrievedAt", vec![text(MARKER)]),
        ),
        (
            "a required marker in a seed row",
            inserted("status", vec![field(MARKER, DataType::Utf8, false)]),
        ),
        (
            "a shared column in a seed row",
            inserted(
                "status",
                vec![field("sourceAgentId", DataType::Utf8, false)],
            ),
        ),
    ];
    let scratch = tempfile::tempdir().unwrap();
    let base = scratch.path().canonicalize().unwrap();
    let refused = |name: &str, fields: Vec<Arc<Field>>| {
        let path = base.join(name.replace(' ', "-"));
        drop(block_on(plugin_7293::create(&path, fields)));
        let probed = adopt_probe::read(&path, &Cancel::never()).map(drop);
        for mode in [OpenMode::ReadOnly, OpenMode::ReadWrite] {
            let opened = Store::open(&path, mode, None).map(drop);
            assert_eq!(opened, probed, "{name}");
        }
        probed
    };
    for (name, fields) in cases {
        assert_eq!(refused(name, fields), Err(StoreError::Corrupt), "{name}");
    }
    let unknown = appended(vec![text(HASH), text(RECEIPT), text("futureColumn")]);
    assert_eq!(refused("unknown", unknown), Err(StoreError::NewerSchema));
}

/// `import verify` reads every form, and lists what a plugin added.
#[test]
fn verify_store_knows_every_form() {
    let built = built();
    let mut command = Command::new(env!("CARGO_BIN_EXE_plur1bus-engine"));
    let command = command.arg("verify-store").arg("--root").arg(&built.base);
    let output = command.output().unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_eq!(output.status.code(), Some(0), "{stdout}");
    let envelope: Value = serde_json::from_str(stdout.lines().last().unwrap()).unwrap();
    assert_eq!(envelope["value"]["verdict"], "ok", "{stdout}");
    let stores = envelope["value"]["checked"]["stores"].as_array().unwrap();
    assert_eq!(stores.len(), FORMS.len());
    for form in &FORMS {
        let id = match form.shared() {
            true => format!(
                "shared:workspaces:{}",
                plugin_7293::pool_key('w', form.name)
            ),
            false => format!("agent:{}", form.name),
        };
        let found = stores.iter().find(|store| store["storeId"] == *id).unwrap();
        assert_eq!(found["status"], "ok", "{found}");
        assert_eq!(found["rows"]["physical"], 4, "{found}");
        for problem in ["unknown", "mismatched"] {
            assert_eq!(found["columns"][problem], json!([]), "{found}");
        }
        let plugin = found["columns"]["plugin"].as_array().unwrap();
        let new = LATE
            .into_iter()
            .filter(|name| plugin.contains(&json!(name)));
        assert_eq!(new.collect::<Vec<_>>(), form.columns(), "{found}");
    }
}
