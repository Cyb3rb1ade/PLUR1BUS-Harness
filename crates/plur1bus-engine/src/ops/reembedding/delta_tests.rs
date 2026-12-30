//! Both sides of a re-embedding compared and carried over on real Lance tables.
#![allow(clippy::unwrap_used, reason = "real Lance reembedding fixtures")]
use super::*;
use crate::{
    ops::reembedding::backend::BackendConfig, store::lance::migration_table::MigrationAccess,
};
use arrow_schema::{DataType, Field, Schema, SchemaRef};
use std::{path::PathBuf, sync::Arc};

const TABLE: &str = "agent-a/memories";
const OLD: [f64; 2] = [1.0, 0.0];
const NEW: [f64; 2] = [0.0, 1.0];
/// The number of a card is also the time when it was written.
const CLOSE: Gone = Gone::Close { before: 1000 };

fn root() -> tempfile::TempDir {
    tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap()
}
fn never() -> Cancel {
    Cancel::never()
}
fn schema(width: i32) -> SchemaRef {
    let item = Arc::new(Field::new("item", DataType::Float32, true));
    Arc::new(Schema::new(vec![
        Field::new("id", DataType::Utf8, false),
        Field::new("text", DataType::Utf8, false),
        Field::new("vector", DataType::FixedSizeList(item, width), false),
        Field::new("status", DataType::Utf8, false),
        Field::new("epistemicStatus", DataType::Utf8, false),
        Field::new("createdAt", DataType::Float64, false),
    ]))
}
fn id(card: usize) -> String {
    format!("00000000-0000-4000-8000-{card:012}")
}
fn row(card: usize, text: &str) -> Value {
    json!({"id":id(card),"text":text,"vector":[0.5,0.5,0.5],"status":"active",
        "epistemicStatus":"confirmed","createdAt":card as f64})
}
fn with(mut row: Value, field: &str, value: Value) -> Value {
    row[field] = value;
    row
}
fn forgotten(row: Value) -> Value {
    with(row, "status", json!("deleted"))
}
fn ids(cards: &VecDeque<String>) -> Vec<usize> {
    cards
        .iter()
        .map(|id| id.rsplit('-').next().unwrap().parse().unwrap())
        .collect()
}
fn table(path: PathBuf, width: i32, rows: Vec<Value>) -> MigrationTable {
    let access = MigrationAccess::new().unwrap();
    let table = access
        .create(&path, "memories", schema(width), &never())
        .unwrap();
    if !rows.is_empty() {
        table.add(rows, &never()).unwrap();
    }
    table
}
fn all_empty(parts: &[Difference]) -> bool {
    parts.iter().all(Difference::is_empty)
}

/// A copy in the making, with every planned card in it.
struct Copy {
    root: tempfile::TempDir,
    source: MigrationTable,
    backend: GenerationBackend,
}
impl Copy {
    fn of(rows: Vec<Value>) -> Self {
        let root = root();
        let active = root.path().join("active");
        let source = table(active.join("agent-a"), 3, rows.clone());
        let backend = GenerationBackend::new(BackendConfig {
            state_root: root.path().join("state"),
            active_root: active.clone(),
            active_shared_base: active,
            namespace: None,
            active_generation: "active".into(),
            active_selection: json!({"mode":"generation","generation":"active"}),
            active_fingerprint: json!({"dimensions":3}),
            active_secret_ref: None,
            config_revision: None,
        })
        .unwrap();
        let inventory = backend.inventory(&never()).unwrap();
        let tables = inventory[0]["tables"].as_array().unwrap();
        let identity = json!({"provider":"openai","model":"synthetic-target","dimensions":2});
        backend
            .create_generation(
                "target",
                Some("synthetic"),
                2,
                tables,
                Some(&identity),
                &never(),
            )
            .unwrap();
        let rows: Vec<_> = rows
            .into_iter()
            .map(|row| with(row, "vector", json!(OLD)))
            .collect();
        if !rows.is_empty() {
            backend
                .write_target("target", TABLE, &rows, &never())
                .unwrap();
        }
        Self {
            root,
            source,
            backend,
        }
    }
    fn write(&self, rows: Vec<Value>) {
        self.source.upsert(rows, &never()).unwrap();
    }
    fn compare(&self, known: &BTreeMap<String, String>) -> Vec<Difference> {
        let space = self.backend.space("target").unwrap();
        self.backend
            .compare("target", &space, known, Gone::Remove, &never())
            .unwrap()
    }
    /// Carry over everything as the coordinator does, and return the texts that were embedded.
    fn follow(&self) -> Vec<String> {
        let mut texts = Vec::new();
        let mut parts = self.compare(&BTreeMap::new());
        for part in &mut parts {
            self.backend
                .carry_over("target", part, Gone::Remove, &never())
                .unwrap();
            while !part.embed.is_empty() {
                let rows = self.backend.next_batch(part, 2, &never()).unwrap();
                texts.extend(rows.iter().map(|r| r["text"].as_str().unwrap().to_owned()));
                let vectors = vec![NEW.to_vec(); rows.len()];
                self.backend
                    .put("target", part, rows, vectors, &never())
                    .unwrap();
            }
        }
        self.backend.declare("target", &parts, &never()).unwrap();
        texts
    }
    fn target(&self, table: &str, cards: &[usize]) -> Vec<Value> {
        let cards: Vec<_> = cards.iter().map(|card| id(*card)).collect();
        self.backend
            .read_target("target", table, &cards, &never())
            .unwrap()
    }
}

#[test]
fn a_comparison_finds_what_the_source_got_changed_and_lost() {
    let copy = Copy::of(vec![
        row(1, "stays"),
        row(2, "is reworded"),
        row(3, "gets another date"),
        row(4, "is forgotten"),
        row(5, "is removed"),
    ]);
    copy.source
        .delete(format!("id = '{}'", id(5)), &never())
        .unwrap();
    copy.write(vec![
        row(2, "says something else"),
        with(row(3, "gets another date"), "createdAt", json!(33.0)),
        forgotten(row(4, "is forgotten")),
        row(6, "is new"),
    ]);
    let mut found = copy.compare(&BTreeMap::new());
    assert_eq!(found.len(), 1);
    let part = found.remove(0);
    assert_eq!(ids(&part.embed), [2, 6]);
    assert_eq!(ids(&part.carry), [3, 4]);
    assert_eq!(ids(&part.gone), [5]);
    assert_eq!(part.rows, 5);

    assert_eq!(copy.follow(), ["says something else", "is new"]);
    let rows = copy.target(TABLE, &[1, 2, 3, 4, 5, 6]);
    let of = |field: &str| -> Vec<Value> { rows.iter().map(|row| row[field].clone()).collect() };
    // Only a new text gets a new vector, and the removed card is gone.
    assert_eq!(
        of("vector"),
        [OLD, NEW, OLD, OLD, NEW].map(|vector| json!(vector))
    );
    assert_eq!(of("createdAt"), [1.0, 2.0, 33.0, 4.0, 6.0].map(Value::from));
    assert_eq!(rows[3]["status"], "deleted");
    assert_eq!(
        copy.backend.validate("target", &never()).unwrap(),
        json!({"tables":1,"rows":5,"dimensions":2})
    );
    // A version that was carried over is not compared again, and a comparison finds nothing.
    let version = copy.source.version(&never()).unwrap().to_string();
    let known = BTreeMap::from([(TABLE.to_owned(), version)]);
    assert!(copy.compare(&known).is_empty());
    assert!(all_empty(&copy.compare(&BTreeMap::new())));
}

#[test]
fn a_forgotten_text_does_not_go_to_the_provider() {
    let copy = Copy::of(vec![]);
    let planned = vec![
        row(1, "is copied"),
        row(2, "is forgotten before its turn"),
        row(3, "is removed before its turn"),
        row(4, "waits for its turn"),
        forgotten(row(5, "was forgotten before the plan")),
    ];
    let made = with(planned[0].clone(), "vector", json!(OLD));
    copy.source.add(planned, &never()).unwrap();
    let version = copy.source.version(&never()).unwrap().to_string();
    // The first card is in the target. Two more are forgotten and removed while the copy runs.
    let target = copy.backend.table(TABLE, Some("target"), &never()).unwrap();
    target.add(vec![made], &never()).unwrap();
    copy.write(vec![forgotten(row(2, "is forgotten before its turn"))]);
    copy.source
        .delete(format!("id = '{}'", id(3)), &never())
        .unwrap();
    let batch = copy
        .backend
        .read_version(TABLE, &version, 0, 8, &never())
        .unwrap();
    assert_eq!(batch.len(), 5);
    let left = copy
        .backend
        .outstanding("target", TABLE, batch, &never())
        .unwrap();
    let left: Vec<_> = left.iter().map(|row| row["id"].clone()).collect();
    assert_eq!(left, [json!(id(4)), json!(id(5))]);

    // Captured and forgotten between two looks: nothing is made of it, and nothing is missing.
    copy.write(vec![forgotten(row(6, "came and went"))]);
    assert_eq!(copy.follow(), ["waits for its turn"]);
    assert_eq!(copy.target(TABLE, &[1, 2, 3, 4, 5, 6]).len(), 2);
    assert_eq!(
        copy.backend.validate("target", &never()).unwrap()["rows"],
        2
    );
}

#[test]
fn a_new_table_and_new_columns_reach_the_copy() {
    let copy = Copy::of(vec![row(1, "stays"), row(2, "gets a note")]);
    let other = copy.root.path().join("active/agent-b");
    table(other, 3, vec![row(11, "of another agent")]);
    let fields = vec![
        Arc::new(Field::new("note", DataType::Utf8, true)),
        Arc::new(Field::new("rank", DataType::Int64, false)),
    ];
    copy.source.grow(fields, &never()).unwrap();
    let noted = with(row(2, "gets a note"), "note", json!("a note"));
    copy.write(vec![with(noted, "rank", json!(7))]);
    assert_eq!(copy.follow(), ["of another agent"]);
    let rows = copy.target(TABLE, &[1, 2]);
    assert_eq!(
        (&rows[0]["note"], &rows[0]["rank"]),
        (&Value::Null, &json!(0))
    );
    assert_eq!(
        (&rows[1]["note"], &rows[1]["rank"]),
        (&json!("a note"), &json!(7))
    );
    assert_eq!(rows[1]["vector"], json!(OLD));
    assert_eq!(copy.target("agent-b/memories", &[11]).len(), 1);
    // The new table belongs to the model of the generation, as the planned ones do.
    let access = MigrationAccess::new().unwrap();
    let path = copy.root.path().join("state/generations/target/agent-b");
    let named = access
        .open(&path, "_embedding_identity", OpenMode::ReadOnly, &never())
        .unwrap()
        .read(0, 2, None, &never())
        .unwrap();
    let manifest = copy.backend.describe("target", &never()).unwrap();
    assert_eq!(named.len(), 1);
    assert_eq!(named[0]["identityId"], manifest["identityId"]);
    assert_eq!(
        copy.backend.validate("target", &never()).unwrap(),
        json!({"tables":2,"rows":3,"dimensions":2})
    );
}

#[test]
fn a_table_that_is_taken_away_leaves_the_copy() {
    let copy = Copy::of(vec![row(1, "of an agent that goes")]);
    let other = copy.root.path().join("active/agent-b");
    table(other, 3, vec![row(11, "of an agent that stays")]);
    copy.follow();
    fs::remove_dir_all(copy.root.path().join("active/agent-a")).unwrap();
    assert_eq!(
        copy.backend.read_version(TABLE, "1", 0, 8, &never()),
        Err(BackendError::Drift)
    );
    assert!(copy.follow().is_empty());
    assert_eq!(
        copy.backend.validate("target", &never()).unwrap(),
        json!({"tables":1,"rows":1,"dimensions":2})
    );
    // The agent comes back with another card, under the same name.
    let again = copy.root.path().join("active/agent-a");
    table(again, 3, vec![row(2, "of the agent that came back")]);
    assert_eq!(copy.follow(), ["of the agent that came back"]);
    assert_eq!(copy.target(TABLE, &[1, 2]).len(), 1);
}

#[test]
fn a_version_that_was_cleared_away_is_told_from_a_failure() {
    let copy = Copy::of(vec![row(1, "stays")]);
    let read = |version: &str| copy.backend.read_version(TABLE, version, 0, 8, &never());
    let version = copy.source.version(&never()).unwrap().to_string();
    assert_eq!(read(&version).unwrap().len(), 1);
    for unknown in ["0", "999", "none"] {
        assert_eq!(read(unknown), Err(BackendError::Drift), "{unknown}");
    }
    // The shared handle still shows the table as it is now.
    copy.write(vec![row(2, "is new")]);
    assert_eq!(read(&version).unwrap().len(), 1);
    let now = copy.backend.read_source(TABLE, 0, 8, &never()).unwrap();
    assert_eq!(now.len(), 2);
}

#[test]
fn two_cards_under_one_id_hold_up_a_copy_but_never_an_opening() {
    let copy = Copy::of(vec![row(1, "stays")]);
    assert!(!copy.backend.has_duplicates(&never()).unwrap());
    let twice = vec![row(2, "one of two"), forgotten(row(2, "two of two"))];
    copy.source.add(twice, &never()).unwrap();
    assert!(copy.backend.has_duplicates(&never()).unwrap());
    let space = copy.backend.space("target").unwrap();
    let compare = |gone| {
        copy.backend
            .compare("target", &space, &BTreeMap::new(), gone, &never())
    };
    assert_eq!(compare(Gone::Remove), Err(BackendError::Duplicate));
    // Of the two the forgotten one counts, so it does not come back.
    assert!(all_empty(&compare(CLOSE).unwrap()));
}

#[test]
fn a_cut_off_creation_is_made_anew_and_a_damaged_table_stays() {
    let copy = Copy::of(vec![row(1, "stays")]);
    let generation = copy.root.path().join("state/generations/target");
    for agent in ["agent-b", "agent-c"] {
        let source = copy.root.path().join("active").join(agent);
        table(source, 3, vec![row(11, "of another agent")]);
        crate::store::paths::secure_dir(&generation.join(agent)).unwrap();
    }
    let begun = generation.join("agent-b/memories.lance");
    fs::create_dir_all(begun.join("_versions")).unwrap();
    fs::create_dir_all(begun.join("_transactions")).unwrap();
    fs::write(begun.join("_transactions/0-begun.txn"), b"begun").unwrap();
    let named = generation.join("agent-b/_embedding_identity.lance/_versions");
    fs::create_dir_all(named).unwrap();
    let damaged = generation.join("agent-c/memories.lance/data");
    fs::create_dir_all(&damaged).unwrap();
    fs::write(damaged.join("rows.lance"), b"rows").unwrap();

    let space = copy.backend.space("target").unwrap();
    let ensure = |table: &str| copy.backend.ensure_table("target", table, &space, &never());
    ensure("agent-b/memories").unwrap();
    let made = copy
        .backend
        .table("agent-b/memories", Some("target"), &never())
        .unwrap();
    assert_eq!(made.count(&never()).unwrap(), 0);
    assert_eq!(ensure("agent-c/memories"), Err(BackendError::Storage));
    assert_eq!(fs::read(damaged.join("rows.lance")).unwrap(), b"rows");
}

/// The way back: the generation was in use since the switch, and the tables without one get what
/// happened there.
#[test]
fn a_former_generation_gets_new_cards_and_closes_forgotten_ones() {
    let root = root();
    let base = root.path().join("db");
    let generation = base.join("generations/next");
    let before = vec![
        row(1, "stays"),
        row(2, "is forgotten later"),
        row(3, "is removed later"),
        forgotten(row(4, "was forgotten before")),
    ];
    let legacy = table(base.join("agent-a"), 3, before.clone());
    let alone = table(base.join("agent-b"), 3, vec![row(11, "never moved")]);
    let untouched = alone.version(&never()).unwrap();
    let moved = |row: Value| with(row, "vector", json!(NEW));
    let next = table(
        generation.join("agent-a"),
        2,
        before.into_iter().map(moved).collect(),
    );
    table(
        generation.join("agent-c"),
        2,
        vec![moved(row(21, "of a new agent"))],
    );
    next.delete(format!("id = '{}'", id(3)), &never()).unwrap();
    next.upsert(
        vec![
            moved(forgotten(row(2, "is forgotten later"))),
            moved(row(5, "came after the switch")),
            moved(forgotten(row(6, "came and went after the switch"))),
        ],
        &never(),
    )
    .unwrap();
    let backend = GenerationBackend::new(BackendConfig {
        state_root: base.clone(),
        active_root: generation.clone(),
        active_shared_base: generation,
        namespace: None,
        active_generation: "next".into(),
        active_selection: json!({"mode":"generation","generation":"next"}),
        active_fingerprint: json!({"dimensions":2}),
        active_secret_ref: None,
        config_revision: None,
    })
    .unwrap()
    .as_owner(base)
    .unwrap();
    let space = |model: &str| Space {
        dimensions: 3,
        identity: Some((format!(r#"{{"model":"{model}"}}"#), model.to_owned())),
    };
    let compare = |space: &Space| backend.compare(LEGACY, space, &BTreeMap::new(), CLOSE, &never());
    let former = space("former");
    let mut texts = Vec::new();
    for part in &mut compare(&former).unwrap() {
        backend.carry_over(LEGACY, part, CLOSE, &never()).unwrap();
        while !part.embed.is_empty() {
            let rows = backend.next_batch(part, 8, &never()).unwrap();
            texts.extend(rows.iter().map(|r| r["text"].as_str().unwrap().to_owned()));
            let vectors = vec![vec![0.25; 3]; rows.len()];
            backend.put(LEGACY, part, rows, vectors, &never()).unwrap();
        }
    }
    assert_eq!(texts, ["came after the switch", "of a new agent"]);
    let rows = legacy.read(0, 100, None, &never()).unwrap();
    let states: BTreeMap<_, _> = rows
        .iter()
        .map(|row| {
            let card = row["id"].as_str().unwrap().to_owned();
            (card, (row["status"].clone(), row["vector"].clone()))
        })
        .collect();
    let (kept, made) = (json!([0.5, 0.5, 0.5]), json!([0.25, 0.25, 0.25]));
    let expected = [
        (1, "active", &kept),
        (2, "deleted", &kept),
        (3, "deleted", &kept),
        (4, "deleted", &kept),
        (5, "active", &made),
    ]
    .map(|(card, status, vector)| (id(card), (json!(status), vector.clone())));
    assert_eq!(states, BTreeMap::from(expected));
    // A closed card keeps its text, as after a forget, and nothing touched the other agent.
    let third = rows.iter().find(|row| row["id"] == id(3)).unwrap();
    assert_eq!(third["text"], "is removed later");
    assert_eq!(third["epistemicStatus"], "invalidated");
    assert_eq!(alone.version(&never()).unwrap(), untouched);
    assert!(all_empty(&compare(&former).unwrap()));
    // The tables of another model are no target.
    assert_eq!(compare(&space("another")), Err(BackendError::Conflict));
}
