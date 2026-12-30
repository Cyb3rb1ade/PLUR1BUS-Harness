//! Ü109: more than one row under one ID, as an old version of the plugin left them. Which row every
//! reader takes, what is refused, and that forgetting reaches all, through the methods of the process.
use super::handover::{asks, call, core, files_under, id_of, share, user_pool};
use super::*;
use std::collections::BTreeMap;

const SAID: &str = "The orchard gate is painted in dark green.";
const OTHERWISE: &str = "The orchard gate is painted in pale yellow.";
const NEW: &str = "The orchard gate is painted in light blue.";
const APART: &str = "The pump behind the barn runs at night.";
const SPARE: &str = "00000000-0000-4000-8000-00000000abcd";
const DAY: i64 = 86_400_000;
/// Later than anything the engine writes at the fixture's clock.
const LATER: i64 = 1_768_305_600_000 + DAY;

fn table(root: &Path) -> PathBuf {
    root.join("db/current/agent")
}
fn engine_with(root: &Path, recall: &Value) -> ProcessEngine {
    let host = core(root, "shadow");
    let mut config = serde_json::to_value(host.config()).unwrap();
    for (name, value) in recall.as_object().unwrap() {
        config["recall"][name] = value.clone();
    }
    host.set_config(serde_json::from_value(config).unwrap());
    ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap()
}
fn engine(root: &Path) -> ProcessEngine {
    engine_with(root, &json!({}))
}
fn hear(root: &Path, engine: &ProcessEngine, text: &str) -> Value {
    let turn = DIRECT.turn(
        root,
        &format!("run-{}", uuid::Uuid::new_v4()),
        &json!([{"role":"user","content":text}]),
    );
    capture(engine, serde_json::from_value(turn).unwrap())
}
fn say(root: &Path, engine: &ProcessEngine, text: &str) -> String {
    assert_eq!(hear(root, engine, text)["stored"], 1, "{text}");
    id_of(root, text)
}

/// One SQL statement on a table, as a writer outside the engine runs it.
fn sql(table: &Path, rows: &str, column: &str, value: &str) {
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let done = lancedb::connect(table.to_str().unwrap())
            .execute()
            .await
            .unwrap()
            .open_table("memories")
            .execute()
            .await
            .unwrap()
            .update()
            .only_if(rows)
            .column(column, value)
            .execute()
            .await
            .unwrap();
        assert!(done.rows_updated > 0, "{rows}");
    });
}

/// Put a second row under the ID of `card`; `edit` says how it differs. `first` is whether a scan
/// comes to it first. The engine is not running: a table is taken over before that.
pub(super) fn double(table: &Path, card: &str, first: bool, edit: &dyn Fn(&mut MemoryRow)) {
    let store = Store::open(table, OpenMode::ReadWrite, None).unwrap();
    let mut twin = store.get(card).unwrap().unwrap();
    twin.id = SPARE.into();
    twin.source_url = "twin".into();
    edit(&mut twin);
    // The shared tables hold provenance that no plain row may be written without.
    if store.arrow_schema().index_of("shareProvenance").is_ok() {
        let record = store.get_record(card).unwrap().unwrap();
        let rows = [(twin, record.sharing.unwrap())];
        let base = table.ancestors().nth(3).unwrap();
        store.upsert_shared(&rows, base).unwrap();
    } else {
        store.upsert(std::slice::from_ref(&twin)).unwrap();
    }
    drop(store);
    let key = format!("'{}'", DIRECT.key);
    sql(table, &format!("id = '{SPARE}'"), "sessionKey", &key);
    sql(
        table,
        &format!("id = '{SPARE}'"),
        "id",
        &format!("'{card}'"),
    );
    if first {
        // A row that is changed is written anew, behind the others.
        let original = format!("id = '{card}' AND sourceUrl != 'twin'");
        sql(table, &original, "sourceUrl", "''");
    }
}
/// Text and status of every row under this ID.
fn rows_with(table: &Path, id: &str) -> Vec<(String, String)> {
    let store = Store::open(table, OpenMode::ReadOnly, None).unwrap();
    let rows = store.all_versions().unwrap().into_iter();
    let text = |row: &Value, name: &str| row[name].as_str().unwrap_or_default().to_owned();
    let mut rows = rows
        .filter(|row| row["id"] == id)
        .map(|row| (text(&row, "text"), text(&row, "status")))
        .collect::<Vec<_>>();
    rows.sort();
    rows
}
/// Every file below the root with its bytes: tables, registries, archive, audit and proposals.
fn everything(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = Vec::new();
    files_under(root, &mut files);
    let read = |path: PathBuf| (path.clone(), fs::read(path).unwrap());
    files.into_iter().map(read).collect()
}

const ENTRIES: [&str; 4] = ["recall", "topic", "window", "show"];

fn ask(root: &Path, engine: &ProcessEngine, entry: &str, more: &Value) -> Result<Value, String> {
    let asked = asks(root, DIRECT, more);
    let recall = json!({"query":{"query":"orchard gate","principal":asked["p"],"agent":asked["a"]},
        "options":{"reranker":"off"}});
    match entry {
        "recall" => call(engine, "engine.recall", &recall),
        "show" => call(engine, "engine.memory.show", &asked),
        _ => {
            let query = if entry == "topic" {
                json!({"topic":"orchard gate","limit":50})
            } else {
                json!({"since":0,"limit":50})
            };
            let request = asks(root, DIRECT, &json!({ "q": query }));
            call(engine, "engine.memory.list", &request)
        }
    }
}

type Edit = &'static dyn Fn(&mut MemoryRow);
/// How the second row differs beside its text, and whether it is the card then.
const TWINS: [(&str, Edit, bool); 9] = [
    ("deleted", &|row| row.status = "deleted".into(), false),
    // A newer state that cannot be recalled does not hide the older one that can.
    (
        "deleted later",
        &|row| {
            row.status = "deleted".into();
            row.last_dynamics_at = LATER.into();
        },
        false,
    ),
    ("superseded", &|row| row.status = "superseded".into(), false),
    ("expired", &|row| row.expires_at = 1.into(), false),
    ("older", &|row| row.last_dynamics_at = 1.into(), false),
    ("newer", &|row| row.last_dynamics_at = LATER.into(), true),
    (
        "strengthened",
        &|row| row.last_strengthened_at = LATER.into(),
        true,
    ),
    ("changed", &|row| row.updated_at = LATER.into(), true),
    ("recalled", &|row| row.retrieval_count = 7.into(), true),
];

/// Of two rows with one ID every entry shows the newest usable one, once, wherever it lies in the table.
#[test]
fn every_reader_takes_the_newest_usable_row_once() {
    let scratch = scratch();
    let root = scratch.path();
    let first_engine = engine(root);
    let mut cases = Vec::new();
    for first in [false, true] {
        for (name, edit, counts) in TWINS {
            let text = |colour: &str| format!("Gate {} is painted {colour}.", cases.len());
            let (said, otherwise) = (text("green"), text("yellow"));
            let card = say(root, &first_engine, &said);
            cases.push((
                format!("{name}, first: {first}"),
                card,
                said,
                otherwise,
                counts,
                edit,
                first,
            ));
        }
    }
    first_engine.close(None).unwrap();
    drop(first_engine);
    for (_, card, _, otherwise, _, edit, first) in &cases {
        double(&table(root), card, *first, &|row| {
            row.text = otherwise.clone();
            row.summary = otherwise.clone();
            edit(row);
        });
    }
    let engine = engine_with(root, &json!({"candidateTopK":50,"maxPromptMemories":50}));
    let mut wrong = Vec::new();
    for (name, card, said, otherwise, counts, ..) in &cases {
        let (right, outdated) = if *counts {
            (otherwise, said)
        } else {
            (said, otherwise)
        };
        for entry in ENTRIES {
            let answer = match ask(root, &engine, entry, &json!({ "id": card })) {
                Ok(answer) => answer.to_string(),
                Err(error) => error,
            };
            let named = answer.matches(card.as_str()).count();
            if named != 1 || !answer.contains(right) || answer.contains(outdated) {
                wrong.push(format!("{entry}, {name}: named {named} times"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Outdated rows take no place: neither among the candidates of a recall nor in a list.
#[test]
fn outdated_rows_take_no_place() {
    let scratch = scratch();
    let root = scratch.path();
    let first = engine(root);
    let card = say(root, &first, SAID);
    first.close(None).unwrap();
    drop(first);
    // They lie before the other cards, and all texts are equally near to every question.
    for number in 1..5 {
        double(&table(root), &card, false, &|row| {
            row.text = OTHERWISE.into();
            row.last_dynamics_at = number.into();
        });
    }
    let engine = engine_with(root, &json!({"candidateTopK":4,"maxPromptMemories":4}));
    let others = [NEW, APART, "The well is covered with a grey lid."];
    let others = others.map(|text| say(root, &engine, text));
    let recalled = ask(root, &engine, "recall", &json!({}))
        .unwrap()
        .to_string();
    for card in others.iter().chain([&card]) {
        assert_eq!(recalled.matches(card.as_str()).count(), 1, "{recalled}");
    }
    let request = asks(root, DIRECT, &json!({"q":{"since":0,"limit":4}}));
    let listed = call(&engine, "engine.memory.list", &request).unwrap();
    assert_eq!(listed["items"].as_array().unwrap().len(), 4, "{listed}");
    assert_eq!(listed["truncated"], false, "{listed}");
}

/// Compacting a table gives its rows other numbers. An open handle leaves out the same rows as before.
#[test]
fn a_table_that_is_compacted_meanwhile_reads_the_same() {
    let scratch = scratch();
    let root = scratch.path();
    let first = engine(root);
    let card = say(root, &first, SAID);
    say(root, &first, APART);
    first.close(None).unwrap();
    drop(first);
    double(&table(root), &card, true, &|row| {
        row.text = OTHERWISE.into();
        row.last_dynamics_at = 1.into();
    });
    let store = Store::open(&table(root), OpenMode::ReadOnly, None).unwrap();
    let read = || {
        let rows = store.scan(&RowFilter::default(), 100).unwrap();
        let mut texts: Vec<_> = rows.into_iter().map(|row| row.text).collect();
        texts.sort();
        texts
    };
    assert_eq!(read(), [SAID, APART]);
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let path = table(root);
        let connection = lancedb::connect(path.to_str().unwrap()).execute().await;
        let memories = connection.unwrap().open_table("memories").execute().await;
        let compacting = lancedb::table::OptimizeAction::Compact {
            options: Default::default(),
            remap_options: None,
        };
        let done = memories.unwrap().optimize(compacting).await.unwrap();
        assert!(done.compaction.unwrap().fragments_removed > 1);
    });
    assert_eq!(read(), [SAID, APART]);
}

/// Nobody can say which row a change means, so it is refused in words, and not a byte changes.
#[test]
fn a_card_with_two_rows_is_not_changed() {
    let scratch = scratch();
    let root = scratch.path();
    let first = engine(root);
    let (card, single) = (say(root, &first, SAID), say(root, &first, APART));
    first.close(None).unwrap();
    drop(first);
    double(&table(root), &card, true, &|row| {
        row.text = OTHERWISE.into();
        row.status = "deleted".into();
    });
    let engine = engine(root);
    let ways = [
        ("correct", json!({"id":card,"newText":NEW})),
        ("share", json!({"id":card,"target":"user"})),
    ];
    let before = everything(root);
    for (how, more) in &ways {
        let method = format!("engine.memory.{how}");
        let refused = call(&engine, &method, &asks(root, DIRECT, more)).unwrap_err();
        for word in [
            "E_CONFLICT",
            "duplicate-id",
            "cannot be changed",
            "can be forgotten",
        ] {
            assert!(refused.contains(word), "{how}, {word}: {refused}");
        }
        assert!(everything(root) == before, "{how}");
    }
    // Only this card is refused.
    let more = json!({"id":single,"newText":NEW});
    let corrected = call(&engine, "engine.memory.correct", &asks(root, DIRECT, &more));
    assert!(corrected.is_ok(), "{corrected:?}");
}

/// Forgetting never refuses and leaves no row: whatever the rows are, afterwards all are deleted, no
/// entry shows the card, and none of its texts is stored again.
#[test]
fn forgetting_reaches_every_row() {
    let archived: Edit = &|row| row.status = "archived".into();
    let theirs: Edit = &|row| row.owner_user_id = "user:v2:somebody-else".into();
    let kinds = TWINS
        .iter()
        .map(|(name, edit, _)| (*name, *edit, "active"))
        .chain([
            ("archived", archived, "active"),
            ("of another person", theirs, "active"),
            // The row that is known is deleted already; another one is left.
            ("archived beside a deleted one", archived, "deleted"),
            ("deleted beside a deleted one", TWINS[0].1, "deleted"),
        ]);
    for (name, edit, original) in kinds {
        for order in [false, true] {
            let case = format!("{name}, first: {order}");
            let scratch = scratch();
            let root = scratch.path();
            let first = engine(root);
            let card = say(root, &first, SAID);
            first.close(None).unwrap();
            drop(first);
            double(&table(root), &card, order, &|row| {
                row.text = OTHERWISE.into();
                row.summary = OTHERWISE.into();
                edit(row);
            });
            if original == "deleted" {
                let row = format!("id = '{card}' AND sourceUrl != 'twin'");
                sql(&table(root), &row, "status", "'deleted'");
            }
            let engine = engine(root);
            let request = asks(root, DIRECT, &json!({ "id": card }));
            let forgotten = call(&engine, "engine.memory.forget", &request).unwrap();
            assert_eq!(
                forgotten["alreadyForgotten"],
                original == "deleted",
                "{case}"
            );
            let left = rows_with(&table(root), &card);
            assert_eq!(left.len(), 2, "{case}: {left:?}");
            assert!(
                left.iter().all(|(_, status)| status == "deleted"),
                "{case}: {left:?}"
            );
            for entry in ENTRIES {
                let answer = ask(root, &engine, entry, &json!({ "id": card }));
                let answer = format!("{answer:?}");
                let shown = [SAID, OTHERWISE].iter().any(|text| answer.contains(text));
                assert!(!shown, "{case}, {entry}: {answer}");
            }
            for text in [SAID, OTHERWISE] {
                assert_eq!(hear(root, &engine, text)["stored"], 0, "{case}: {text}");
            }
            let again = call(&engine, "engine.memory.forget", &request).unwrap();
            assert_eq!(again["alreadyForgotten"], true, "{case}");
        }
    }
}

/// The same for a shared copy that its agent takes back.
#[test]
fn a_shared_copy_with_two_rows_is_taken_back_whole() {
    for order in [false, true] {
        let scratch = scratch();
        let root = scratch.path();
        let first = engine(root);
        let card = say(root, &first, SAID);
        let copy = share(root, &first, DIRECT, &card, "user");
        first.close(None).unwrap();
        drop(first);
        double(&user_pool(root), &copy, order, &|row| {
            row.text = OTHERWISE.into();
            row.status = "deleted".into();
            row.last_dynamics_at = LATER.into();
        });
        let engine = engine(root);
        let request = asks(root, DIRECT, &json!({ "id": copy }));
        call(&engine, "engine.memory.forget", &request).unwrap();
        let left = rows_with(&user_pool(root), &copy);
        assert_eq!(left.len(), 2, "{left:?}");
        assert!(
            left.iter().all(|(_, status)| status == "deleted"),
            "{left:?}"
        );
    }
}

/// A deletion that a restore brings back a row of is done again for every row, and the check behind it
/// does not take a deleted row for the card.
#[test]
fn a_deletion_is_made_up_for_in_every_row() {
    use crate::ops::tombstone_reapply::{reapply, GenerationReapplyTarget};
    for order in [false, true] {
        let scratch = scratch();
        let root = scratch.path();
        let first = engine(root);
        let card = say(root, &first, SAID);
        let request = asks(root, DIRECT, &json!({ "id": card }));
        call(&first, "engine.memory.forget", &request).unwrap();
        let identity = first.embedding().identities().remove(0).space.unwrap();
        first.close(None).unwrap();
        drop(first);
        double(&table(root), &card, order, &|row| {
            row.status = "active".into();
            row.epistemic_status = "observed".into();
        });
        let (base, tables) = (root.join("db"), root.join("db/current"));
        let open = |mode| GenerationReapplyTarget::open(&tables, &identity, mode).unwrap();
        let done = reapply(&base, &open(OpenMode::ReadWrite), true, &Cancel::never()).unwrap();
        assert!(!done.failed(), "{done:?}");
        assert_eq!(done.applied.len(), 1, "{done:?}");
        let left = rows_with(&table(root), &card);
        assert!(
            left.iter().all(|(_, status)| status == "deleted"),
            "{left:?}"
        );
    }
}

/// The index of terms holds one text for each ID. With two it would be written anew each time, and two
/// that changed at once would fail every write after them.
#[test]
fn the_index_of_terms_takes_one_text_for_each_card() {
    let scratch = scratch();
    let root = scratch.path();
    let hybrid = json!({"hybridEnabled":true});
    let first = engine_with(root, &hybrid);
    let card = say(root, &first, SAID);
    first.close(None).unwrap();
    drop(first);
    double(&table(root), &card, false, &|row| {
        row.text = OTHERWISE.into();
        row.summary = OTHERWISE.into();
        row.last_dynamics_at = 1.into();
    });
    let recalled = |engine: &ProcessEngine| {
        let answer = ask(root, engine, "recall", &json!({})).unwrap();
        assert_eq!(answer["degraded"], Value::Null, "{answer}");
        let answer = answer.to_string();
        assert_eq!(answer.matches(card.as_str()).count(), 1, "{answer}");
        assert!(!answer.contains(OTHERWISE), "{answer}");
    };
    let engine = engine_with(root, &hybrid);
    recalled(&engine);
    // Both rows change behind the index, and the next capture brings it up to date.
    for (rows, text) in [
        ("sourceUrl = 'twin'", OTHERWISE),
        ("sourceUrl != 'twin'", SAID),
    ] {
        let rows = format!("id = '{card}' AND {rows}");
        sql(&table(root), &rows, "summary", &format!("'{text} Still.'"));
    }
    assert_eq!(hear(root, &engine, APART)["stored"], 1);
    recalled(&engine);
}
