//! The forms a `memories` table has once the PLUR1BUS plugin 7.29.5, 7.29.6 or 7.29.7 has opened it for
//! writing, built from `tests/fixtures/plugin-7297/schema.json` with the builder of the 7.29.3
//! installation, which the mounting test has beside this one. No engine code; every value is invented.
#![allow(
    clippy::unwrap_used,
    dead_code,
    reason = "test fixture builder; not every mounting test uses every item"
)]

use super::plugin_7293::{
    add_columns, append, card, card_id, create, fields, finish, pool_key, sql_columns, Setup,
    SCHEMA_JSON,
};
use arrow_array::{Array, StringArray};
use arrow_schema::{DataType, Field};
use futures::TryStreamExt;
use lancedb::{
    query::{ExecutableQuery, QueryBase, Select},
    table::NewColumnTransform,
    Table,
};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

/// What 7.29.5 changed of the table, and where that was read.
pub const DELTA_JSON: &str = include_str!("../fixtures/plugin-7297/schema.json");
/// The receipt of the last update of the retrieval counter.
pub const RECEIPT: &str = "retrievalOperationId";
/// The hash of a message that is stored shortened.
pub const HASH: &str = "sourceTextHash";
/// Which copy a card got when `migrate-legacy-shared --apply` shared it.
pub const MARKER: &str = "legacyShareMigrationMarker";
pub const LATE: [&str; 3] = [RECEIPT, HASH, MARKER];

/// Written before a version that knows the new columns opened the table.
pub const OLD: u32 = 71;
/// Two cards written since that have a value in each of them.
pub const FULL: [u32; 2] = [72, 73];
/// Written since, with nothing in them.
pub const PLAIN: u32 = 74;

#[derive(Clone, Copy, Debug)]
enum Seed {
    /// 7.29.5 and later: the seed row has both new columns.
    Newest,
    /// 7.29.3: it has the sixteen older plugin columns.
    Previous,
    /// Before 7.21.2: the 69 baseline columns.
    Baseline,
    /// An even older version, without some of those (`grownForms`).
    Grown(&'static str),
}

#[derive(Clone, Copy, Debug)]
enum Step {
    /// The four columns of a shared pool.
    Share,
    /// 7.29.3 appends what it misses.
    Previous,
    /// 7.29.5 does.
    Newest,
    /// `lib/db-adapter.js` came first.
    Adapter,
    /// The upgrade was cut off between the two columns.
    HashAlone,
    /// `migrate-legacy-shared --apply`.
    Marker,
    /// The table is the copy a re-embedding was making when its source got the columns.
    Copy,
}

/// How a table came about: which version created it, and what was appended since.
#[derive(Debug)]
pub struct Form {
    /// Also the agent whose table it is.
    pub name: &'static str,
    seed: Seed,
    steps: &'static [Step],
}

const fn form(name: &'static str, seed: Seed, steps: &'static [Step]) -> Form {
    Form { name, seed, steps }
}

pub const FORMS: [Form; 17] = [
    form("created", Seed::Newest, &[]),
    form("created-marked", Seed::Newest, &[Step::Marker]),
    form("created-shared", Seed::Newest, &[Step::Share]),
    form("extended", Seed::Previous, &[Step::Newest]),
    form(
        "extended-marked",
        Seed::Previous,
        &[Step::Adapter, Step::Newest, Step::Marker],
    ),
    form(
        "extended-shared",
        Seed::Previous,
        &[Step::Share, Step::Newest],
    ),
    form("extended-receipt-alone", Seed::Previous, &[Step::Adapter]),
    form("extended-hash-alone", Seed::Previous, &[Step::HashAlone]),
    form("baseline", Seed::Baseline, &[Step::Newest]),
    form(
        "baseline-twice",
        Seed::Baseline,
        &[Step::Previous, Step::Newest, Step::Marker],
    ),
    form(
        "baseline-shared",
        Seed::Baseline,
        &[Step::Share, Step::Newest],
    ),
    form(
        "baseline-shared-late",
        Seed::Baseline,
        &[Step::Previous, Step::Newest, Step::Share],
    ),
    form(
        "grown-stock",
        Seed::Grown("stock"),
        &[Step::Newest, Step::Marker],
    ),
    form(
        "grown-v1",
        Seed::Grown("v1"),
        &[Step::Adapter, Step::Newest],
    ),
    form(
        "grown-v7-12-63",
        Seed::Grown("v7.12.63"),
        &[Step::Previous, Step::Newest, Step::Marker],
    ),
    form("grown-v7-20-10", Seed::Grown("v7.20.10"), &[Step::Newest]),
    form("copied", Seed::Previous, &[Step::Copy]),
];

impl Form {
    fn has(&self, wanted: fn(&Step) -> bool) -> bool {
        self.steps.iter().any(wanted)
    }
    /// A pool of shared cards.
    pub fn shared(&self) -> bool {
        self.has(|step| matches!(step, Step::Share))
    }
    /// What is done before the first card is in the table: a pool has its columns before anything is shared.
    fn first(&self) -> usize {
        let share = self
            .steps
            .iter()
            .position(|step| matches!(step, Step::Share));
        share.map_or(0, |at| at + 1)
    }
    /// Whether [`OLD`] is older than the new columns, so that it holds NULL in them.
    fn upgraded(&self) -> bool {
        !matches!(self.seed, Seed::Newest) && self.first() < self.steps.len()
    }
    /// Whether the version that wrote [`OLD`] noted the chat.
    pub fn old_card_names_its_chat(&self) -> bool {
        let seed = self.seed_fields(1);
        seed.iter().any(|field| field.name() == "sessionKey")
    }
    fn seed_fields(&self, dimension: usize) -> Vec<Arc<Field>> {
        match self.seed {
            Seed::Newest => newest_fields(dimension),
            Seed::Previous => fields(dimension, false),
            Seed::Baseline => fields(dimension, true),
            Seed::Grown(stage) => {
                let all = fields(dimension, false);
                let names = grown_forms()["seeds"][stage]["columns"].clone();
                let field = |name: &Value| all.iter().find(|f| *name == f.name().as_str());
                let names = names.as_array().unwrap().iter();
                names.map(|name| field(name).unwrap().clone()).collect()
            }
        }
    }
    /// The columns of [`LATE`] the table has.
    pub fn columns(&self) -> Vec<&'static str> {
        let both = matches!(self.seed, Seed::Newest)
            || self.has(|step| matches!(step, Step::Newest | Step::Copy));
        let has = |name: &&str| match *name {
            RECEIPT => both || self.has(|step| matches!(step, Step::Adapter)),
            HASH => both || self.has(|step| matches!(step, Step::HashAlone)),
            _ => self.has(|step| matches!(step, Step::Marker | Step::Copy)),
        };
        LATE.into_iter().filter(has).collect()
    }
    /// What [`OLD`] holds in the column.
    pub fn before(&self, column: &str) -> Value {
        match column {
            // Added with a value, except to a copy.
            MARKER if !self.has(|step| matches!(step, Step::Copy)) => json!("{}"),
            _ if self.upgraded() => Value::Null,
            _ => json!(""),
        }
    }
    /// Where the table lies in a store.
    pub fn place(&self) -> PathBuf {
        if self.shared() {
            let pool = pool_key('w', self.name);
            return PathBuf::from(".plur1bus-shared/workspaces").join(pool);
        }
        self.name.into()
    }
}

/// What a card of [`FULL`] holds in the column.
pub fn full(column: &str) -> Value {
    let hash = |text: &str| format!("{:x}", Sha256::digest(text));
    match column {
        RECEIPT => json!(card_id(9_001)),
        HASH => json!(hash(
            "A long fixture message, of which the card keeps the beginning."
        )),
        _ => json!(
            json!({"schemaVersion":1, "action":"legacy_workspace_shared_migration",
            "sharedId":card_id(9_002), "shareIdempotencyKey":hash("fixture copy"),
            "migratedAt":1_796_083_200_000_u64})
            .to_string()
        ),
    }
}

fn delta() -> Value {
    serde_json::from_str(DELTA_JSON).unwrap()
}
fn pairs(list: &Value) -> Vec<(String, String)> {
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    let list = list.as_array().unwrap().iter();
    list.map(|column| (text(&column["name"]), text(&column["valueSql"])))
        .collect()
}
fn grown_forms() -> Value {
    serde_json::from_str::<Value>(SCHEMA_JSON).unwrap()["grownForms"].clone()
}

/// The seed row of 7.29.5: that of 7.29.3 with the two new columns in their place.
pub fn newest_fields(dimension: usize) -> Vec<Arc<Field>> {
    let mut all = fields(dimension, false);
    for column in delta()["seedColumns"].as_array().unwrap() {
        let after = all
            .iter()
            .position(|field| column["after"] == field.name().as_str());
        let name = column["name"].as_str().unwrap();
        all.insert(
            after.unwrap() + 1,
            Arc::new(Field::new(name, DataType::Utf8, true)),
        );
    }
    all
}

/// All 7.29.5 appends to a table that lacks it, in its order.
fn newest_columns() -> Vec<(String, String)> {
    let mut all = pairs(&grown_forms()["addColumns"]);
    let new = delta()["addColumns"].clone();
    for (column, pair) in new.as_array().unwrap().iter().zip(pairs(&new)) {
        let after = all
            .iter()
            .position(|(name, _)| column["after"] == name.as_str());
        all.insert(after.unwrap() + 1, pair);
    }
    all
}

async fn add_missing(table: &Table, columns: &[(String, String)]) {
    for column in columns {
        if table.schema().await.unwrap().index_of(&column.0).is_err() {
            add_columns(table, std::slice::from_ref(column)).await;
        }
    }
}

async fn apply(table: &Table, step: Step) {
    let columns = match step {
        Step::Share => sql_columns("sharedColumns"),
        Step::Previous => pairs(&grown_forms()["addColumns"]),
        Step::Newest => newest_columns(),
        Step::Adapter => pairs(&delta()["dbAdapterFirst"]),
        Step::HashAlone => newest_columns()
            .into_iter()
            .filter(|(name, _)| name == HASH)
            .collect(),
        Step::Marker => {
            let column = &delta()["shareMigrationMarker"];
            pairs(&json!([column]))
        }
        Step::Copy => {
            let null = delta()["addedToACopy"].as_str().unwrap().to_owned();
            // In the order of the source, and in one commit.
            let added = [HASH, RECEIPT, MARKER].map(|name| (name.to_owned(), null.clone()));
            let added = NewColumnTransform::SqlExpressions(added.into());
            table.add_columns(added, None).await.unwrap();
            return;
        }
    };
    add_missing(table, &columns).await;
}

/// The words of a card.
pub fn words(number: u32) -> &'static str {
    match number {
        OLD => "The fixture lantern hangs over the pier.",
        PLAIN => "The fixture crane lifts old timber.",
        number if number == FULL[0] => "The fixture boat is painted in blue.",
        _ => "The fixture harbour closes at night.",
    }
}

/// A card of `agent` as the fixture's tables hold it; `more` overrides what it says.
pub fn row(number: u32, agent: &str, shared: bool, more: &Value) -> Map<String, Value> {
    let mut row = card(number, agent, words(number), json!({(MARKER):"{}"}));
    if shared {
        let copy = json!({"scope":"workspace", "workspaceId":"workspace:v1:fixture",
            "workspaceKey":"workspace:v1:fixture", "sourceMemoryId":card_id(number + 100),
            "sourceAgentId":agent, "shareIdempotencyKey":format!("fixture-copy-{number}"),
            "shareProvenance":"{}"});
        row.extend(copy.as_object().unwrap().clone());
    }
    row.extend(more.as_object().unwrap().clone());
    row
}

/// A table of this form in `directory`, with the cards above; `more` is in each of them.
pub async fn write(directory: &Path, setup: &Setup<'_>, form: &Form, more: &Value) {
    let table = create(directory, form.seed_fields(setup.dimension)).await;
    let row = |number, late: &Value| {
        let mut row = row(number, form.name, form.shared(), more);
        row.extend(late.as_object().unwrap().clone());
        row
    };
    let (before, after) = form.steps.split_at(form.first());
    for step in before {
        apply(&table, *step).await;
    }
    append(&table, &[row(OLD, &json!({}))]).await;
    for step in after {
        apply(&table, *step).await;
    }
    let late = Value::Object(
        LATE.map(|name| (name.to_owned(), full(name)))
            .into_iter()
            .collect(),
    );
    let since = [
        row(FULL[0], &late),
        row(FULL[1], &late),
        row(PLAIN, &json!({})),
    ];
    append(&table, &since).await;
    finish(directory, &table, setup, setup.dimension).await;
}

/// A plugin of these versions opens the table in `directory` for writing.
pub async fn opens_for_writing(directory: &Path) {
    apply(&table(directory).await, Step::Newest).await;
}

async fn table(directory: &Path) -> Table {
    let store = lancedb::connect(directory.to_str().unwrap())
        .execute()
        .await;
    let table = store.unwrap().open_table("memories").execute().await;
    table.unwrap()
}

/// What a card holds in the columns of [`LATE`] the table has; NULL is `null`.
pub async fn held(directory: &Path, id: &str) -> Map<String, Value> {
    let table = table(directory).await;
    let schema = table.schema().await.unwrap();
    let has = |name: &&str| schema.index_of(name).is_ok();
    let columns = LATE.into_iter().filter(has).collect::<Vec<_>>();
    let query = table.query().select(Select::columns(&columns));
    let rows = query
        .only_if(format!("id = '{id}'"))
        .execute()
        .await
        .unwrap();
    let rows = rows.try_collect::<Vec<_>>().await.unwrap();
    let mut rows = rows.into_iter().filter(|batch| batch.num_rows() > 0);
    let row = rows.next().unwrap();
    assert!(row.num_rows() == 1 && rows.next().is_none(), "{id} twice");
    let value = |name: &str| {
        let column = row.column_by_name(name).unwrap().as_any();
        let column = column.downcast_ref::<StringArray>().unwrap();
        (!column.is_null(0)).then(|| column.value(0))
    };
    let held = columns
        .iter()
        .map(|name| ((*name).to_owned(), json!(value(name))));
    held.collect()
}

/// Somebody writes `value`, an SQL literal, into one column of a card.
pub async fn edit(directory: &Path, id: &str, column: &str, value: &str) {
    let update = table(directory)
        .await
        .update()
        .only_if(format!("id = '{id}'"));
    let done = update.column(column, value).execute().await.unwrap();
    assert_eq!(done.rows_updated, 1);
}
