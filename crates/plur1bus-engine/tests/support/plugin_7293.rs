//! A synthetic PLUR1BUS plugin 7.29.3 installation, built at test time from
//! `tests/fixtures/plugin-7293/schema.json` (provenance there and in the README beside it).
//!
//! Self-contained on purpose: it uses no engine code, so it stays an independent statement of
//! the plugin's format and can be mounted by integration tests and by unit tests alike.
//! Every value is invented.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::needless_pass_by_value,
    dead_code,
    reason = "test fixture builder; not every mounting test uses every item"
)]

use arrow_array::{
    builder::{FixedSizeListBuilder, Float32Builder},
    ArrayRef, BooleanArray, Float64Array, Int64Array, RecordBatch, RecordBatchIterator,
    StringArray,
};
use arrow_schema::{DataType, Field, Schema};
use lancedb::{
    index::{
        scalar::{BTreeIndexBuilder, BitmapIndexBuilder},
        Index,
    },
    table::NewColumnTransform,
    Table,
};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

/// The schema file this builder is driven by.
pub const SCHEMA_JSON: &str = include_str!("../fixtures/plugin-7293/schema.json");

/// An agent whose table 7.29.3 created: seed order, every column nullable, numbers `Float64`.
pub const FRESH_AGENT: &str = "agent-alpha";
/// An agent whose table an older version created and 7.29.3 extended with `addColumns`.
pub const MIGRATED_AGENT: &str = "agent-beta";
pub const PLUGIN_VERSION: &str = "7.29.3";
/// `sourceMessageId` of the chunk group of [`FRESH_AGENT`].
pub const SOURCE_MESSAGE_ID: &str =
    "msg-0000000000000000000000000000000000000000000000000000000000000001";
/// Id of the forgotten card of [`FRESH_AGENT`], recorded in its tombstone registry.
pub const DELETED_ID: &str = "00000000-0000-4000-8000-000000000008";
pub const PROPOSAL_ID: &str = "00000000-0000-4000-8000-0000000000f1";
/// `sessionKey` of the direct chat the private cards below come from: Telegram, account `bot`,
/// peer `peer-1`.
pub const DIRECT_SESSION: &str = "agent:agent-alpha:telegram:bot:direct:peer-1";
/// One card of [`FRESH_AGENT`] (or a shared copy of one) per way 7.29.3 writes a row, by number
/// (see [`card_id`]).
pub const AUTO_CAPTURED: u32 = 9;
pub const TOOL_SAVED: u32 = 10;
pub const REMINDER: u32 = 2;
pub const WORKSPACE_SHARED: u32 = 21;
pub const USER_SHARED: u32 = 33;
/// The three partitions a REM or light dream is bound to.
pub const DREAM_PRIVATE: u32 = 61;
pub const DREAM_WORKSPACE: u32 = 62;
pub const DREAM_USER: u32 = 63;
const CHUNK_GROUP: &str = "00000000-0000-4000-8000-0000000000c1";
/// 2026-12-01T00:00:00Z.
const T0: f64 = 1_796_083_200_000.;
const MEDIA_DIM: usize = 768;

/// What the caller's engine decides: the stored embedding identity and the principal that owns
/// the shared pools.
pub struct Setup<'a> {
    /// `JSON.stringify(embeddingIdentity(..))`, as the identity table stores it.
    pub identity_json: &'a str,
    /// SHA-256 of `identity_json`.
    pub identity_id: &'a str,
    pub dimension: usize,
    pub workspace_identity: &'a str,
    pub user_principal: &'a str,
}

/// The rows one physical table holds after the build.
#[derive(Debug, Clone)]
pub struct Partition {
    /// The importer's store id, as `report.json` names it.
    pub store_id: String,
    /// Directory of the table, relative to the base path.
    pub relative: PathBuf,
    /// `true`: created by 7.29.3; `false`: an older table extended by it.
    pub fresh: bool,
    pub physical: usize,
    pub active: usize,
    pub archived: usize,
    pub superseded: usize,
    pub deleted: usize,
}

pub struct Fixture {
    /// The directory that holds the base path, `_tombstones` and `_proposals`.
    pub memory: PathBuf,
    /// The plugin's `baseDbPath`.
    pub base: PathBuf,
    /// One agent workspace with `memory/episodes` and `.adaptive-learning`.
    pub workspace: PathBuf,
    /// Sorted by `store_id`.
    pub partitions: Vec<Partition>,
}

impl Fixture {
    pub fn partition(&self, store_id: &str) -> &Partition {
        self.partitions
            .iter()
            .find(|p| p.store_id == store_id)
            .unwrap()
    }
    pub fn path(&self, store_id: &str) -> PathBuf {
        self.base.join(&self.partition(store_id).relative)
    }
}

/// `w-` / `u-` plus the first 62 hex characters of the SHA-256 of the identity.
pub fn pool_key(prefix: char, identity: &str) -> String {
    format!("{prefix}-{}", &sha256(identity.as_bytes())[..62])
}

/// The plugin's Neo directory name of a workspace key.
pub fn neo_workspace_dir(key: &str) -> String {
    let hash = sha256(
        json!(["neo-stable-id-v1", "workspace", key])
            .to_string()
            .as_bytes(),
    );
    format!("{key}--{}", &hash[..20])
}

/// The id of card `number`.
pub fn card_id(number: u32) -> String {
    format!("00000000-0000-4000-8000-{number:012}")
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn schema_file() -> Value {
    serde_json::from_str(SCHEMA_JSON).unwrap()
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap()
}

/// The fresh column list, or its 69-column baseline without the plugin columns.
pub fn fields(dimension: usize, baseline_only: bool) -> Vec<Arc<Field>> {
    schema_file()["columns"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|column| !(baseline_only && column["plugin"] == true))
        .map(|column| {
            let kind = match text(&column["type"]) {
                "Utf8" => DataType::Utf8,
                "Float64" => DataType::Float64,
                "Boolean" => DataType::Boolean,
                "Vector" => DataType::FixedSizeList(
                    Arc::new(Field::new("item", DataType::Float32, true)),
                    i32::try_from(dimension).unwrap(),
                ),
                other => panic!("unknown fixture type {other}"),
            };
            Arc::new(Field::new(text(&column["name"]), kind, true))
        })
        .collect()
}

/// `(column, SQL default)` pairs of one list in the schema file.
pub fn sql_columns(list: &str) -> Vec<(String, String)> {
    schema_file()[list]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (text(&c["name"]).to_owned(), text(&c["valueSql"]).to_owned()))
        .collect()
}

/// The values the plugin writes when a caller gives none (`normalizeEntry`).
fn defaults(id: &str, agent: &str, vector_slot: usize) -> Map<String, Value> {
    let Value::Object(map) = json!({
        "id": id, "type": "memory", "origin": "dm", "category": "other", "mergedFrom": "[]",
        "agentId": agent, "storedBy": agent, "scope": "agent-private",
        "emotionalDominant": "neutral", "emotionStatus": "final", "importanceStatus": "final",
        "memoryStrength": 1.0, "halfLifeDays": 180.0, "memoryClass": "standard",
        "versionNumber": 1.0, "status": "active", "memoryKind": "memory",
        "embeddingTextMode": "raw", "importance": 0.5, "createdAt": T0, "updatedAt": T0,
        "versionCreatedAt": T0, "vector": vector_slot,
    }) else {
        unreachable!()
    };
    map
}

/// A row of `agent` with invented text; `extra` overrides the defaults.
pub fn card(number: u32, agent: &str, body: &str, extra: Value) -> Map<String, Value> {
    let id = card_id(number);
    let mut row = defaults(&id, agent, number as usize);
    row.insert("text".into(), body.into());
    for (key, value) in extra.as_object().unwrap() {
        row.insert(key.clone(), value.clone());
    }
    row
}

/// One batch in the table's own schema. A missing value takes the type's zero, as the plugin
/// does for its columns; `vector` holds the slot of the unit vector, or the numbers themselves.
fn batch(schema: &Arc<Schema>, rows: &[Map<String, Value>]) -> RecordBatch {
    let columns = schema
        .fields()
        .iter()
        .map(|field| -> ArrayRef {
            let values = rows.iter().map(|row| row.get(field.name()));
            match field.data_type() {
                DataType::Utf8 => Arc::new(StringArray::from_iter_values(
                    values.map(|v| v.and_then(Value::as_str).unwrap_or_default()),
                )),
                DataType::Float64 => Arc::new(Float64Array::from_iter_values(
                    values.map(|v| v.and_then(Value::as_f64).unwrap_or_default()),
                )),
                // `addColumns` with an integer literal; the plugin's JS numbers go in whole.
                DataType::Int64 => Arc::new(Int64Array::from_iter_values(values.map(|v| {
                    v.and_then(|v| {
                        v.as_i64()
                            .or_else(|| v.as_bool().map(i64::from))
                            .or_else(|| v.as_f64().filter(|n| n.fract() == 0.).map(|n| n as i64))
                    })
                    .unwrap_or_default()
                }))),
                DataType::Boolean => Arc::new(BooleanArray::from_iter(
                    values.map(|v| Some(v.and_then(Value::as_bool).unwrap_or_default())),
                )),
                DataType::FixedSizeList(child, width) => {
                    let mut list = FixedSizeListBuilder::new(Float32Builder::new(), *width)
                        .with_field(child.clone());
                    for value in values {
                        if let Some(numbers) = value.and_then(Value::as_array) {
                            for number in numbers {
                                list.values().append_value(number.as_f64().unwrap() as f32);
                            }
                            list.append(true);
                            continue;
                        }
                        let slot = value.and_then(Value::as_u64).map(|n| n as usize);
                        for i in 0..*width as usize {
                            let one = slot.is_some_and(|n| n % *width as usize == i);
                            list.values().append_value(if one { 1. } else { 0. });
                        }
                        list.append(true);
                    }
                    Arc::new(list.finish())
                }
                other => panic!("unexpected column type {other:?}"),
            }
        })
        .collect();
    RecordBatch::try_new(schema.clone(), columns).unwrap()
}

/// A table as 7.29.3 creates it, with `rows` (see [`card`]).
pub fn write_table(directory: &Path, setup: &Setup<'_>, shared: bool, rows: &[Map<String, Value>]) {
    tokio::runtime::Runtime::new().unwrap().block_on(table(
        directory,
        setup,
        true,
        shared,
        &[],
        rows,
    ));
}

pub async fn append(table: &Table, rows: &[Map<String, Value>]) {
    let schema = table.schema().await.unwrap();
    let data = batch(&schema, rows);
    table
        .add(Box::new(RecordBatchIterator::new([Ok(data)], schema)))
        .execute()
        .await
        .unwrap();
}

/// The plugin's create path: a table from one `__schema__` seed row, which it then deletes.
pub async fn create(directory: &Path, fields: Vec<Arc<Field>>) -> Table {
    fs::create_dir_all(directory).unwrap();
    let schema = Arc::new(Schema::new(fields));
    let mut seed = defaults("__schema__", "", 0);
    seed.remove("vector");
    let data = batch(&schema, &[seed]);
    let table = lancedb::connect(directory.to_str().unwrap())
        .execute()
        .await
        .unwrap()
        .create_table("memories", RecordBatchIterator::new([Ok(data)], schema))
        .execute()
        .await
        .unwrap();
    table.delete("id = '__schema__'").await.unwrap();
    table
}

/// One `addColumns` call per column, as the plugin migrates.
pub async fn add_columns(table: &Table, columns: &[(String, String)]) {
    for column in columns {
        table
            .add_columns(
                NewColumnTransform::SqlExpressions(vec![column.clone()]),
                None,
            )
            .await
            .unwrap();
    }
}

/// The indexes of all tables in a process are sorted in one pool of memory, and a few at a time use it up.
static INDEXING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub async fn finish(directory: &Path, table: &Table, setup: &Setup<'_>, dimension: usize) {
    let alone = INDEXING.lock().await;
    let schema = table.schema().await.unwrap();
    for (column, index) in [
        ("id", Index::BTree(BTreeIndexBuilder::default())),
        ("memoryKind", Index::Bitmap(BitmapIndexBuilder::default())),
        (
            "sourceMessageId",
            Index::BTree(BTreeIndexBuilder::default()),
        ),
    ] {
        if schema.field_with_name(column).is_ok() {
            table
                .create_index(&[column], index)
                .execute()
                .await
                .unwrap();
        }
    }
    drop(alone);
    let (identity, id) = if dimension == setup.dimension {
        (setup.identity_json.to_owned(), setup.identity_id.to_owned())
    } else {
        let identity = json!({
            "provider":"local-transformers","model":"fixture-media-space","revision":"1",
            "dimension":dimension,"normalization":"l2","prefixScheme":"[]","instruction":"",
            "dtype":"float32","tokenCap":null,"pooling":"mean","artifacts":[]
        })
        .to_string();
        let id = sha256(identity.as_bytes());
        (identity, id)
    };
    let schema = Arc::new(Schema::new(vec![
        Field::new("identity", DataType::Utf8, true),
        Field::new("identityId", DataType::Utf8, true),
    ]));
    let data = RecordBatch::try_new(
        schema.clone(),
        vec![
            Arc::new(StringArray::from(vec![identity])),
            Arc::new(StringArray::from(vec![id])),
        ],
    )
    .unwrap();
    lancedb::connect(directory.to_str().unwrap())
        .execute()
        .await
        .unwrap()
        .create_table(
            "_embedding_identity",
            RecordBatchIterator::new([Ok(data)], schema),
        )
        .execute()
        .await
        .unwrap();
}

/// A table either created by 7.29.3 (`older` rows are unused) or by an older version that held
/// `older` rows before 7.29.3 added its columns and wrote `current` ones.
async fn table(
    directory: &Path,
    setup: &Setup<'_>,
    fresh: bool,
    shared: bool,
    older: &[Map<String, Value>],
    current: &[Map<String, Value>],
) {
    let table = create(directory, fields(setup.dimension, !fresh)).await;
    if shared {
        add_columns(&table, &sql_columns("sharedColumns")).await;
    }
    if !fresh {
        append(&table, older).await;
        add_columns(&table, &sql_columns("migrationAppend")).await;
    }
    append(&table, current).await;
    finish(directory, &table, setup, setup.dimension).await;
}

fn group_turn(speaker: &str) -> Value {
    json!({
        "sessionKey":"agent:agent-alpha:fixture:group:room-1", "speakerName":speaker,
        "speakerId":"fixture-speaker-1", "speakerKind":"human", "groupTitle":"Fixture Room",
        "threadId":"", "replyToId":"", "origin":"group", "sensitivity":"personal",
        "sensitivitySource":"rules", "sourceMessageRole":"user", "sourceTurnId":"turn-1",
    })
}

fn merged(mut base: Value, extra: Value) -> Value {
    for (key, value) in extra.as_object().unwrap() {
        base[key] = value.clone();
    }
    base
}

/// A dream narrative as `storeDreamAsMemory` writes it into the agent's table. `scope`,
/// `workspace` and `person` are the dream partition's bindings.
fn dream(number: u32, scope: &str, workspace: &str, person: &str) -> Map<String, Value> {
    card(
        number,
        FRESH_AGENT,
        "In the fixture dream the garden grows lanterns.",
        json!({"origin":"dream", "memoryClass":"dream", "halfLifeDays":30.0, "scope":scope,
            "workspaceId":workspace, "workspaceKey":workspace, "ownerUserId":person,
            "evidenceQuote":"rem-dream, Stimmung: ruhig"}),
    )
}

fn fresh_agent_rows(setup: &Setup<'_>) -> Vec<Map<String, Value>> {
    let a = FRESH_AGENT;
    // The reminder path writes the workspace directory as it is, without the identity prefix.
    let bare_path = setup
        .workspace_identity
        .strip_prefix("workspace-dir:v1:")
        .unwrap_or(setup.workspace_identity);
    let chunk = merged(
        group_turn("Fixture Speaker"),
        json!({"chunkGroupId":CHUNK_GROUP, "sourceMessageId":SOURCE_MESSAGE_ID,
            "addressedToAgent":a}),
    );
    vec![
        card(
            1,
            a,
            "The fixture garden has three raised beds.",
            json!({"sessionKey":DIRECT_SESSION}),
        ),
        // `saveReminder`: no `agentId` and no `workspaceId`, the bare path in `workspaceKey`.
        card(
            REMINDER,
            a,
            "Water the fixture garden.",
            json!({"memoryKind":"reminder", "category":"reminder", "reminderStatus":"scheduled",
                "remindAt":T0 + 30. * 86_400_000., "reminderKey":"fixture-reminder-1",
                "reminderDeliveryChannel":"fixture", "memoryClass":"working",
                "halfLifeDays":30.0, "agentId":"", "workspaceKey":bare_path,
                "ownerUserId":setup.user_principal, "sessionKey":DIRECT_SESSION,
                "sourceMessageRole":"user"}),
        ),
        card(3, a, "First half of a long fixture note,", chunk.clone()),
        card(4, a, "second half of the same fixture note.", chunk),
        card(
            5,
            a,
            "An archived fixture note.",
            json!({"status":"archived"}),
        ),
        card(
            6,
            a,
            "The fixture meeting is on Monday.",
            json!({"status":"superseded", "supersededBy":"00000000-0000-4000-8000-000000000007"}),
        ),
        card(
            7,
            a,
            "The fixture meeting is on Tuesday.",
            json!({"previousVersion":"00000000-0000-4000-8000-000000000006",
                "versionNumber":2.0}),
        ),
        card(
            8,
            a,
            "A forgotten fixture detail.",
            json!({"status":"deleted", "epistemicStatus":"invalidated"}),
        ),
        // The capture path: `storedBy` alone; `agentId` is filled with "" on the way in.
        card(
            AUTO_CAPTURED,
            a,
            "The fixture shed key hangs behind the door.",
            json!({"agentId":"", "sessionKey":DIRECT_SESSION, "sourceTurnId":"turn-2",
                "sourceMessageRole":"user", "sensitivity":"banal", "sensitivitySource":"rules"}),
        ),
        // The store tool with the default scope: the agent, and neither workspace nor person.
        card(
            TOOL_SAVED,
            a,
            "The fixture watering can is green.",
            json!({"sessionKey":DIRECT_SESSION}),
        ),
        dream(DREAM_PRIVATE, "agent-private", "", ""),
        dream(DREAM_WORKSPACE, "workspace", setup.workspace_identity, ""),
        dream(DREAM_USER, "user", "", setup.user_principal),
    ]
}

type Rows = Vec<Map<String, Value>>;

/// What the older version wrote, then what 7.29.3 wrote.
fn migrated_agent_rows() -> (Rows, Rows) {
    let b = MIGRATED_AGENT;
    let older = vec![
        card(11, b, "The fixture library opens at nine.", json!({})),
        card(
            12,
            b,
            "An archived library note.",
            json!({"status":"archived"}),
        ),
        card(
            13,
            b,
            "A forgotten library note.",
            json!({"status":"deleted", "epistemicStatus":"invalidated"}),
        ),
    ];
    let current = vec![
        card(
            14,
            b,
            "The fixture library closes at six.",
            json!({"sourceMessageId":SOURCE_MESSAGE_ID.replace("01", "02"),
                "sessionKey":"agent:agent-beta:fixture:direct:peer-1",
                "embeddingContextHeader":"Fixture context", "embeddingContextVersion":1,
                "sensitivity":"banal", "sensitivitySource":"rules"}),
        ),
        card(
            15,
            b,
            "The fixture library closes at five.",
            json!({"status":"superseded", "supersededBy":"00000000-0000-4000-8000-000000000014"}),
        ),
    ];
    (older, current)
}

fn share(source: u32, key: &str) -> Value {
    json!({"sourceMemoryId":format!("00000000-0000-4000-8000-{source:012}"),
        "sourceAgentId":FRESH_AGENT, "shareIdempotencyKey":key, "shareProvenance":"{}"})
}

/// Build the installation under `root`, which must exist and be empty.
pub fn build(root: &Path, setup: &Setup<'_>) -> Fixture {
    let memory = root.join("memory");
    let base = memory.join("lancedb-namespaced");
    let workspace = root.join("workspace");
    fs::create_dir_all(&base).unwrap();
    fs::create_dir_all(&workspace).unwrap();
    let workspace_key = pool_key('w', setup.workspace_identity);
    let user_key = pool_key('u', setup.user_principal);
    let shared_workspace = PathBuf::from(".plur1bus-shared/workspaces").join(&workspace_key);
    let shared_user = PathBuf::from(".plur1bus-shared/users").join(&user_key);
    let partitions = vec![
        partition(
            format!("agent:{FRESH_AGENT}"),
            FRESH_AGENT.into(),
            true,
            [13, 10, 1, 1, 1],
        ),
        partition(
            format!("agent:{MIGRATED_AGENT}"),
            MIGRATED_AGENT.into(),
            false,
            [5, 2, 1, 1, 1],
        ),
        partition(
            format!("shared:users:{user_key}"),
            shared_user.clone(),
            false,
            [3, 3, 0, 0, 0],
        ),
        partition(
            format!("shared:workspaces:{workspace_key}"),
            shared_workspace.clone(),
            true,
            [2, 1, 0, 0, 1],
        ),
    ];

    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        table(
            &base.join(FRESH_AGENT),
            setup,
            true,
            false,
            &[],
            &fresh_agent_rows(setup),
        )
        .await;
        let (older, current) = migrated_agent_rows();
        table(
            &base.join(MIGRATED_AGENT),
            setup,
            false,
            false,
            &older,
            &current,
        )
        .await;

        let in_workspace = |extra: Value| {
            merged(
                json!({"scope":"workspace", "workspaceId":setup.workspace_identity,
                    "workspaceKey":setup.workspace_identity}),
                extra,
            )
        };
        let shared_rows = [
            card(
                21,
                FRESH_AGENT,
                "The fixture garden has three raised beds.",
                in_workspace(merged(
                    share(1, "fixture-share-1"),
                    json!({"sessionKey":DIRECT_SESSION}),
                )),
            ),
            card(
                22,
                FRESH_AGENT,
                "A retracted fixture share.",
                in_workspace(merged(
                    share(5, "fixture-share-2"),
                    json!({"status":"deleted", "epistemicStatus":"invalidated"}),
                )),
            ),
        ];
        table(
            &base.join(&shared_workspace),
            setup,
            true,
            true,
            &[],
            &shared_rows,
        )
        .await;

        let in_user = |extra: Value| {
            merged(
                json!({"scope":"user", "ownerUserId":setup.user_principal}),
                extra,
            )
        };
        let older = [card(
            31,
            FRESH_AGENT,
            "The fixture user prefers green tea.",
            in_user(share(1, "fixture-share-3")),
        )];
        let current = [
            card(
                32,
                FRESH_AGENT,
                "The fixture user waters plants at dusk.",
                in_user(merged(
                    share(7, "fixture-share-4"),
                    group_turn("Fixture Speaker"),
                )),
            ),
            card(
                USER_SHARED,
                FRESH_AGENT,
                "The fixture watering can is green.",
                in_user(merged(
                    share(TOOL_SAVED, "fixture-share-5"),
                    json!({"sessionKey":DIRECT_SESSION}),
                )),
            ),
        ];
        table(
            &base.join(&shared_user),
            setup,
            false,
            true,
            &older,
            &current,
        )
        .await;
        media(&base, setup).await;
    });

    write(
        &base.join("_schema.json"),
        &serde_json::to_string_pretty(&json!({
            "schemaVersion":"1", "writtenAt":"2026-12-01T00:00:00.000Z",
            "engineVersion":PLUGIN_VERSION
        }))
        .unwrap(),
    );
    sidecars(&memory, &base, &workspace, setup, &workspace_key);
    let mut partitions = partitions;
    partitions.sort_by(|a, b| a.store_id.cmp(&b.store_id));
    Fixture {
        memory,
        base,
        workspace,
        partitions,
    }
}

fn partition(store_id: String, relative: PathBuf, fresh: bool, counts: [usize; 5]) -> Partition {
    let [physical, active, archived, superseded, deleted] = counts;
    Partition {
        store_id,
        relative,
        fresh,
        physical,
        active,
        archived,
        superseded,
        deleted,
    }
}

fn write(path: &Path, content: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn lines(values: &[Value]) -> String {
    values.iter().map(|v| format!("{v}\n")).collect()
}

/// The per-agent media store: the text columns, the media columns added to them, one blob.
async fn media(base: &Path, setup: &Setup<'_>) {
    // A 1x1 transparent PNG.
    const PNG: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, 0x49, 0x48, 0x44, 0x52, 0,
        0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1f, 0x15, 0xc4, 0x89, 0, 0, 0, 0x0d, 0x49, 0x44,
        0x41, 0x54, 0x78, 0x9c, 0x62, 0, 1, 0, 0, 5, 0, 1, 0x0d, 0x0a, 0x2d, 0xb4, 0, 0, 0, 0,
        0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    let digest = sha256(PNG);
    let relative = format!("blobs/{}/{digest}.png", &digest[..2]);
    let store = base.join("_media").join(FRESH_AGENT);
    let table = create(&store, fields(MEDIA_DIM, false)).await;
    add_columns(&table, &sql_columns("mediaColumns")).await;
    append(
        &table,
        &[card(
            41,
            FRESH_AGENT,
            "A fixture picture of a garden.",
            json!({"modality":"image", "mime":"image/png", "blobSha256":digest.clone(),
                "mediaSha256":digest.clone(), "blobPath":relative.clone(),
                "blobState":"ok", "blobBytes":PNG.len()}),
        )],
    )
    .await;
    finish(&store, &table, setup, MEDIA_DIM).await;
    let blob = store.join(relative);
    fs::create_dir_all(blob.parent().unwrap()).unwrap();
    fs::write(blob, PNG).unwrap();
}

fn sidecars(memory: &Path, base: &Path, workspace: &Path, setup: &Setup<'_>, pool: &str) {
    let forgotten = "a forgotten fixture detail.";
    write(
        &memory
            .join("_tombstones")
            .join(format!("{FRESH_AGENT}.jsonl")),
        &lines(&[json!({
            "schemaVersion":1, "tombstoneId":"00000000-0000-4000-8000-0000000000e1",
            "memoryId":DELETED_ID, "canonicalOriginId":DELETED_ID, "agentId":FRESH_AGENT,
            "scope":"agent-private", "workspaceId":"", "workspaceKey":"", "ownerUserId":"",
            "storedBy":FRESH_AGENT, "deletedAt":"2026-12-01T00:00:00.000Z", "actor":FRESH_AGENT,
            "actorType":"human", "reason":"fixture", "sourceOp":"forget", "archiveRef":"",
            "previousVersion":"", "contentFingerprint":sha256(forgotten.as_bytes()),
            "sourceFingerprint":"", "refs":{}, "status":"committed"
        })]),
    );
    write(
        &memory
            .join("_proposals")
            .join(FRESH_AGENT)
            .join(format!("{PROPOSAL_ID}.json")),
        &json!({
            "id":PROPOSAL_ID, "sharedId":"00000000-0000-4000-8000-000000000021",
            "sourceId":"00000000-0000-4000-8000-000000000001", "target":"workspace",
            "sharerAgentId":FRESH_AGENT, "proposerAgentId":MIGRATED_AGENT,
            "oldText":"The fixture garden has three raised beds.",
            "newText":"The fixture garden has four raised beds.", "note":"fixture",
            "createdAt":T0, "status":"pending", "resolvedAt":null, "resultId":null,
            "resolutionNote":null, "poolKey":pool
        })
        .to_string(),
    );

    let neo = base
        .join("_neo/workspaces")
        .join(neo_workspace_dir("fixture-workspace"));
    let turn = |id: &str, role: &str, content: &str| {
        json!({
            "id":id, "workspaceKey":"fixture-workspace", "agentId":FRESH_AGENT,
            "sessionId":"fixture-session", "turnIndex":0, "role":role, "content":content,
            "categories":[], "createdAt":"2026-12-01T00:00:00.000Z"
        })
    };
    write(
        &neo.join("turn-journal.jsonl"),
        &lines(&[
            turn("turn-1", "user", "How many raised beds are there?"),
            turn("turn-2", "assistant", "The fixture garden has three."),
        ]),
    );
    let candidate = json!({
        "id":"candidate-1", "workspaceKey":"fixture-workspace", "agentId":FRESH_AGENT,
        "status":"candidate", "content":"The fixture garden has raised beds.",
        "createdAt":"2026-12-01T00:00:00.000Z", "updatedAt":"2026-12-01T00:00:00.000Z"
    });
    write(
        &neo.join("memory-candidates.jsonl"),
        &lines(std::slice::from_ref(&candidate)),
    );
    write(&neo.join("candidate-index.jsonl"), &lines(&[candidate]));
    write(
        &neo.join("workspace-manifest.json"),
        &json!({"workspaceKey":"fixture-workspace"}).to_string(),
    );

    let binding = sha256(
        json!([FRESH_AGENT, setup.workspace_identity])
            .to_string()
            .as_bytes(),
    );
    let lens = base.join("_semantic-lens");
    write(
        &lens.join(format!("{binding}.json")),
        &json!({"version":1, "generatedAt":"2026-12-01T00:00:00.000Z", "workspaceId":"",
            "memoryToCommunity":{}, "communities":{}, "binding":binding,
            "stats":{"memories":0,"linkedMemories":0,"edges":0,"communities":0,"members":0}})
        .to_string(),
    );
    write(
        &lens.join(format!("{binding}.links.json")),
        &json!({"version":1, "entries":{}, "binding":binding}).to_string(),
    );

    write(
        &workspace.join("memory/episodes/2026/12/2026-12-01-fixture-episode.md"),
        "---\nepisode_id: fixture-episode-1\ndate: 2026-12-01\nturn_count: 2\n---\n\n\
         # Fixture episode\n\nA short invented conversation about a garden.\n",
    );
    write(
        &workspace.join(".adaptive-learning/merge-proposals.jsonl"),
        &lines(&[json!({
            "proposedAt":T0, "actions":[], "aclBindings":null, "aclPartitions":[],
            "status":"pending"
        })]),
    );
}

/// One table an older plugin version created and 7.29.3 then extended to all its columns.
pub struct Grown {
    /// `stock`, `v1`, `v7.12.63` or `v7.20.10`: the version whose seed row created it.
    pub stage: String,
    pub path: PathBuf,
    /// Whether `lib/db-adapter.js` added `type` and `confirmed` first, so `confirmed` is `Int64`.
    pub adapter_first: bool,
}

/// Rows of every grown table: one written before the upgrade, three after it.
pub const GROWN_ROWS: usize = 4;
pub const GROWN_ACTIVE: usize = 3;

/// The grown forms of `schemaFile.grownForms`, one agent table each, under `root/grown`.
pub fn build_grown(root: &Path, setup: &Setup<'_>) -> Vec<Grown> {
    let grown = schema_file()["grownForms"].clone();
    let pairs = |list: &Value| -> Vec<(String, String)> {
        list.as_array()
            .unwrap()
            .iter()
            .map(|c| (text(&c["name"]).to_owned(), text(&c["valueSql"]).to_owned()))
            .collect()
    };
    let all = pairs(&grown["addColumns"]);
    let adapter = pairs(&grown["dbAdapterFirst"]);
    let by_name = fields(setup.dimension, false);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    ["stock", "v1", "v7.12.63", "v7.20.10"]
        .into_iter()
        .map(|stage| {
            // The 11-column plugin table is the one the adapter reached first.
            let adapter_first = stage == "v1";
            let seed = grown["seeds"][stage]["columns"]
                .as_array()
                .unwrap()
                .iter()
                .map(|name| {
                    by_name
                        .iter()
                        .find(|f| f.name() == text(name))
                        .unwrap()
                        .clone()
                })
                .collect::<Vec<_>>();
            let path = root.join("grown").join(stage);
            runtime.block_on(async {
                let table = create(&path, seed).await;
                let a = "agent-grown";
                append(
                    &table,
                    &[card(
                        51,
                        a,
                        "An old fixture note about a lighthouse.",
                        json!({}),
                    )],
                )
                .await;
                if adapter_first {
                    add_columns(&table, &adapter).await;
                }
                for (name, sql) in &all {
                    if table.schema().await.unwrap().field_with_name(name).is_err() {
                        add_columns(&table, &[(name.clone(), sql.clone())]).await;
                    }
                }
                append(
                    &table,
                    &[
                        card(
                            52,
                            a,
                            "The fixture lighthouse has a red door.",
                            json!({"confirmed":true, "halfLifeDays":45}),
                        ),
                        card(
                            53,
                            a,
                            "An archived lighthouse note.",
                            json!({"status":"archived"}),
                        ),
                        card(
                            54,
                            a,
                            "Paint the fixture door.",
                            json!({"memoryKind":"reminder", "category":"reminder",
                                "reminderStatus":"scheduled", "remindAt":T0 + 86_400_000.,
                                "reminderKey":"fixture-reminder-grown"}),
                        ),
                    ],
                )
                .await;
                finish(&path, &table, setup, setup.dimension).await;
            });
            Grown {
                stage: stage.into(),
                path,
                adapter_first,
            }
        })
        .collect()
}
