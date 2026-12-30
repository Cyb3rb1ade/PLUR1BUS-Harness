//! R-RS27-1, R-RS27-5, R-RS27-6: which tables get the engine's origin columns, what then counts as the
//! engine's own table, and how a card from before the step stays apart from one of an unknown chat.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "physical store assertions"
)]
use super::{
    chat_evidence::before_origin,
    migration_table::MigrationAccess,
    origin_step::{refusal, warnings},
    Store,
};
use crate::{
    context::RequestContext,
    contract::{
        testing::FakeHost, Cancel, MemoryRow, MemoryShareTarget, StoreError, VectorSpaceIdentity,
    },
    store::{
        identity::canonical_identity,
        origin_stamp::OriginStamp,
        plugin_columns::{own_fields, OriginColumns},
        shared_pool::SharedPool,
        shared_row::ShareMetadata,
        OpenMode, RowFilter, RowPatch, StorePool,
    },
};
use arrow_schema::{DataType, Field, Schema};
use lancedb::table::{NewColumnTransform, OptimizeAction};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Barrier},
};

#[allow(
    clippy::duplicate_mod,
    reason = "each unit suite mounts its own fixture"
)]
#[path = "../../tests/support/plugin_7293.rs"]
mod plugin_7293;

const DIM: usize = 4;
const COLUMNS: [&str; 3] = ["sessionKey", "sensitivity", "sensitivitySource"];

fn identity() -> VectorSpaceIdentity {
    serde_json::from_value(json!({
        "provider":"local-transformers", "model":"fixture-space", "revision":"1",
        "dimension":DIM, "normalization":"l2", "prefixScheme":"[]", "instruction":"",
        "dtype":"float32", "tokenCap":null, "pooling":"mean", "artifacts":[]
    }))
    .unwrap()
}
fn scratch() -> tempfile::TempDir {
    tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap()
}
fn row(text: &str) -> MemoryRow {
    let mut row = crate::capture::row_defaults::schema_defaults(vec![0.5; DIM]);
    row.id = uuid::Uuid::new_v4().to_string();
    row.text = text.into();
    row.stored_by = "agent".into();
    row
}
fn stamp() -> OriginStamp {
    OriginStamp {
        session_key: "agent:agent:telegram:group:garden".into(),
        sensitivity: "banal".into(),
        sensitivity_source: "rules".into(),
        ..OriginStamp::default()
    }
}
fn run<T>(work: impl std::future::Future<Output = T>) -> T {
    tokio::runtime::Runtime::new().unwrap().block_on(work)
}
async fn table(path: &Path) -> lancedb::Table {
    let database = lancedb::connect(path.to_str().unwrap()).execute();
    let database = database.await.unwrap();
    database.open_table("memories").execute().await.unwrap()
}
fn schema(path: &Path) -> Arc<Schema> {
    run(async { table(path).await.schema().await.unwrap() })
}
fn append(path: &Path, columns: &[&str]) {
    run(async {
        let table = table(path).await;
        for name in columns {
            let added = vec![((*name).to_owned(), "''".to_owned())];
            let added = NewColumnTransform::SqlExpressions(added);
            table.add_columns(added, None).await.unwrap();
        }
    });
}
/// A table as an engine from before the step left it, with one card in it.
fn old_table(base: &Path, agent: &str) -> (PathBuf, MemoryRow) {
    let path = base.join(agent);
    let old = row("A card from before the columns");
    let store = Store::create(&path, &identity(), DIM).unwrap();
    store.upsert(std::slice::from_ref(&old)).unwrap();
    (path, old)
}
fn pool(base: &Path, mode: OpenMode) -> StorePool {
    StorePool::open(base, mode, Some(&identity()), 8).unwrap()
}
fn columns(path: &Path) -> OriginColumns {
    let store = Store::open(path, OpenMode::ReadOnly, None).unwrap();
    assert_eq!(store.origin_columns(), store.origin_columns_now().unwrap());
    let locked = store.origin_columns() == OriginColumns::Plugin;
    assert_eq!(store.carries_unverified_origin(), locked);
    assert_eq!(store.origin_unverified_now().unwrap(), locked);
    store.origin_columns()
}
fn version(store: &Store, id: &str) -> Value {
    store.versions(&[id]).unwrap().remove(0)
}

/// A table of the engine gets the columns when a pool opens it for writing, a new one has them from its
/// first commit. Its cards stay, and stay apart from what is written from now on.
#[test]
fn a_writable_pool_gives_the_columns_to_its_own_tables() {
    let scratch = scratch();
    let base = scratch.path();
    let (path, old) = old_table(base, "old");
    assert_eq!(columns(&path), OriginColumns::Absent);
    let pool = pool(base, OpenMode::ReadWrite);
    for agent in ["old", "new"] {
        let store = pool.get(agent).unwrap();
        assert_eq!(store.origin_columns(), OriginColumns::Own, "{agent}");
        assert_eq!(columns(&base.join(agent)), OriginColumns::Own, "{agent}");
        let known = row("A card of a known chat");
        store.upsert_stamped(&known, &stamp()).unwrap();
        let unknown = row("A card of an unknown chat");
        store
            .upsert_stamped(&unknown, &OriginStamp::default())
            .unwrap();
        let derived = row("A card of another writer");
        store.upsert(std::slice::from_ref(&derived)).unwrap();
        assert_eq!(
            version(&store, &known.id)["sessionKey"],
            stamp().session_key
        );
        for new in [&known, &unknown, &derived] {
            assert!(!before_origin(&version(&store, &new.id)), "{}", new.text);
        }
    }
    assert_eq!(
        run(async { table(&base.join("new")).await.version().await.unwrap() }),
        4
    );
    let store = pool.get("old").unwrap();
    assert!(before_origin(&version(&store, &old.id)));
    assert_eq!(store.get(&old.id).unwrap().unwrap().text, old.text);
}

/// What only looks never changes a table: a read-only pool, a plain open, an adoption probe.
#[test]
fn reading_takes_no_step() {
    let scratch = scratch();
    let (path, old) = old_table(scratch.path(), "agent");
    let before = schema(&path);
    let store = pool(scratch.path(), OpenMode::ReadOnly)
        .get("agent")
        .unwrap();
    assert!(store.get(&old.id).unwrap().is_some());
    Store::open(&path, OpenMode::ReadWrite, None).unwrap();
    assert_eq!(schema(&path), before);
}

fn setup<'a>(json: &'a str, id: &'a str) -> plugin_7293::Setup<'a> {
    plugin_7293::Setup {
        identity_json: json,
        identity_id: id,
        dimension: DIM,
        workspace_identity: "workspace:v1:fixture",
        user_principal: "user:v1:fixture",
    }
}

/// R-RS27-5: a plugin's table stays a plugin's, in the form 7.29.3 creates, in the one it extends and in
/// every grown one. The engine adds nothing to it and marks nothing.
#[test]
fn a_plugin_table_is_never_marked() {
    let scratch = scratch();
    let root = scratch.path();
    let (_, json, id) = canonical_identity(&identity()).unwrap();
    let fixture = plugin_7293::build(root, &setup(&json, &id));
    let grown = plugin_7293::build_grown(root, &setup(&json, &id));
    let paths = fixture
        .partitions
        .iter()
        .map(|partition| fixture.base.join(&partition.relative))
        .chain(grown.iter().map(|table| table.path.clone()));
    let mut seen = 0;
    for path in paths {
        let before = schema(&path);
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        // As the pools do it; a grown table's directory is no agent name.
        let mut store = Store::open(&path, OpenMode::ReadWrite, None).unwrap();
        store.ensure_origin_columns();
        assert_eq!(store.origin_columns(), OriginColumns::Plugin, "{name}");
        assert_eq!(schema(&path), before, "{name}");
        assert_eq!(warnings::about(&path), 0, "{name}");
        assert_eq!(columns(&path), OriginColumns::Plugin, "{name}");
        seen += 1;
    }
    assert_eq!(seen, 8);
}

/// A plugin that opens a table of the engine appends what it misses. The marks are still there then, and
/// the table is a plugin's from its first column on. It can still be opened, for reading and writing.
#[test]
fn a_table_a_plugin_has_extended_is_a_plugin_table() {
    // The order in which 7.29.3 appends what a table with the engine's columns lacks.
    let missing = [
        "sourceMessageId",
        "reminderDeliveryChannel",
        "reminderQuestionText",
        "embeddingTextMode",
        "embeddingContextHeader",
        "speakerName",
        "speakerId",
        "speakerKind",
        "groupTitle",
        "threadId",
        "replyToId",
        "addressedToAgent",
    ];
    let scratch = scratch();
    let base = scratch.path();
    drop(pool(base, OpenMode::ReadWrite).get("agent").unwrap());
    let path = base.join("agent");
    for name in missing {
        append(&path, &[name]);
        if name == "embeddingContextHeader" {
            // Its number comes right behind it, in a commit of its own.
            run(async {
                let added = vec![("embeddingContextVersion".to_owned(), "0".to_owned())];
                let added = NewColumnTransform::SqlExpressions(added);
                table(&path).await.add_columns(added, None).await.unwrap();
            });
        }
        let marked = schema(&path)
            .fields()
            .iter()
            .filter(|field| !field.metadata().is_empty())
            .count();
        assert_eq!(marked, 3, "{name}");
        assert_eq!(columns(&path), OriginColumns::Plugin, "{name}");
        let store = pool(base, OpenMode::ReadWrite).get("agent").unwrap();
        store.upsert_stamped(&row(name), &stamp()).unwrap();
        assert_eq!(columns(&path), OriginColumns::Plugin, "{name}");
    }
}

/// Everything short of the exact three marked columns is a plugin's table.
#[test]
fn an_incomplete_or_unmarked_set_is_a_plugin_table() {
    let plain = |name: &str, kind: DataType| Field::new(name, kind, true);
    let unmarked = COLUMNS.map(|name| plain(name, DataType::Utf8)).to_vec();
    let mut half_marked = own_fields();
    half_marked[1] = plain("sensitivity", DataType::Utf8);
    let mut other_mark = own_fields();
    for field in &mut other_mark {
        *field = plain(field.name(), DataType::Utf8)
            .with_metadata([("plur1bus.origin-columns".to_owned(), "2".to_owned())].into());
    }
    let cases = [
        ("unmarked", unmarked),
        ("half marked", half_marked),
        ("other mark", other_mark),
        ("two of three", own_fields()[..2].to_vec()),
        ("one of three", own_fields()[2..].to_vec()),
    ];
    for (case, fields) in cases {
        let scratch = scratch();
        let (path, _) = old_table(scratch.path(), "agent");
        run(async {
            let added = NewColumnTransform::AllNulls(Arc::new(Schema::new(fields)));
            table(&path).await.add_columns(added, None).await.unwrap();
        });
        let before = schema(&path);
        let store = pool(scratch.path(), OpenMode::ReadWrite)
            .get("agent")
            .unwrap();
        assert_eq!(store.origin_columns(), OriginColumns::Plugin, "{case}");
        assert_eq!(schema(&path), before, "{case}");
        assert_eq!(columns(&path), OriginColumns::Plugin, "{case}");
    }
}

/// The layout rules give way for the three marked columns only, and only behind the seed row.
#[test]
fn a_marked_column_inside_the_seed_row_is_no_layout() {
    let base = crate::store::row::arrow_schema(DIM).unwrap();
    for at in [0, 5, base.fields().len() - 1, base.fields().len()] {
        let mut fields = base.fields().to_vec();
        for (offset, field) in own_fields().into_iter().enumerate() {
            fields.insert(at + offset, Arc::new(field));
        }
        let valid = crate::store::row::validate_open_schema(&Schema::new(fields), false);
        assert_eq!(valid.is_ok(), at == base.fields().len(), "{at}: {valid:?}");
    }
    let mut twice = base.fields().to_vec();
    twice.extend(own_fields().into_iter().map(Arc::new));
    twice.push(Arc::new(own_fields().remove(0)));
    let valid = crate::store::row::validate_open_schema(&Schema::new(twice), false);
    assert_eq!(valid, Err(StoreError::Corrupt));
}

/// R-RS27-6: NULL stays with the old cards and the empty text with the new ones, through every way the
/// engine rewrites a row.
#[test]
fn old_and_unknown_cards_stay_apart_through_every_rewrite() {
    let scratch = scratch();
    let base = scratch.path();
    let (path, old) = old_table(base, "agent");
    let store = pool(base, OpenMode::ReadWrite).get("agent").unwrap();
    let new = row("A card of an unknown chat");
    store.upsert_stamped(&new, &OriginStamp::default()).unwrap();
    let check = |store: &Store, at: &str| {
        for (id, expected) in [(&old.id, true), (&new.id, false)] {
            let found = version(store, id);
            assert_eq!(before_origin(&found), expected, "{at}: {found}");
        }
    };
    check(&store, "as written");
    for card in [&old, &new] {
        let current = store.get(&card.id).unwrap().unwrap();
        // A new version of the card.
        let mut next = current.clone();
        next.id = uuid::Uuid::new_v4().to_string();
        next.previous_version = card.id.clone();
        next.text.push_str(", corrected");
        store.upsert_successor(&current, &next).unwrap();
        let found = version(&store, &next.id);
        assert_eq!(before_origin(&found), card.id == old.id, "{found}");
        // The row written over, its text patched, one field patched.
        let mut over = current.clone();
        over.summary = "Another summary".into();
        store.upsert(std::slice::from_ref(&over)).unwrap();
        for patch in [
            RowPatch {
                text: Some(format!("{}, edited", card.text)),
                ..RowPatch::default()
            },
            RowPatch {
                retrieval_count: Some(3.0),
                ..RowPatch::default()
            },
        ] {
            store.patch(&card.id, &patch).unwrap();
        }
    }
    check(&store, "rewritten");
    run(async {
        let table = table(&path).await;
        table.optimize(OptimizeAction::All).await.unwrap();
    });
    check(&store, "compacted");
    let count = store.count(&RowFilter::default()).unwrap();
    // A generation copies the rows as JSON into a table made from the schema of the source.
    let (access, cancel) = (MigrationAccess::new().unwrap(), Cancel::never());
    let source = access
        .open(&path, "memories", OpenMode::ReadOnly, &cancel)
        .unwrap();
    let rows = source.read(0, 100, None, &cancel).unwrap();
    assert_eq!(rows.len(), count);
    let copy = base.join("generation").join("agent");
    let target = access
        .create(&copy, "memories", source.schema(&cancel).unwrap(), &cancel)
        .unwrap();
    target.add(rows, &cancel).unwrap();
    assert_eq!(columns(&copy), OriginColumns::Own);
    check(
        &Store::open(&copy, OpenMode::ReadOnly, None).unwrap(),
        "copied",
    );
}

/// A row that a judgment stands beside is not from before the columns, whatever its key says.
#[test]
fn only_a_row_nothing_is_said_about_is_an_old_one() {
    for (version, old) in [
        (json!({}), true),
        (json!({"sensitivity":"","sensitivitySource":""}), true),
        (json!({"sessionKey":""}), false),
        (json!({"sessionKey":"agent:a:telegram:group:g"}), false),
        (json!({"sensitivity":"confidential"}), false),
        (json!({"sensitivitySource":"llm"}), false),
    ] {
        assert_eq!(before_origin(&version), old, "{version}");
    }
}

/// The rows of a turn that was cut off before the step are taken back after it.
#[test]
fn a_row_from_before_the_step_is_taken_back() {
    let scratch = scratch();
    let (_, old) = old_table(scratch.path(), "agent");
    let store = pool(scratch.path(), OpenMode::ReadWrite)
        .get("agent")
        .unwrap();
    assert!(store.delete_capture_admission_row(&old, &stamp()).is_err());
    store
        .delete_capture_admission_row(&old, &OriginStamp::default())
        .unwrap();
    assert!(store.get(&old.id).unwrap().is_none());
}

/// Several writers open the same table at once: it gets the columns once, and every handle can write.
#[test]
fn many_writers_take_the_step_once() {
    let scratch = scratch();
    let base = scratch.path().to_owned();
    let (path, _) = old_table(&base, "agent");
    let before = run(async { table(&path).await.version().await.unwrap() });
    let start = Arc::new(Barrier::new(8));
    let writers = (0..8)
        .map(|_| {
            let (base, start) = (base.clone(), start.clone());
            std::thread::spawn(move || {
                let pool = pool(&base, OpenMode::ReadWrite);
                start.wait();
                let store = pool.get("agent").unwrap();
                assert_eq!(store.origin_columns(), OriginColumns::Own);
                store.upsert_stamped(&row("One each"), &stamp()).unwrap();
            })
        })
        .collect::<Vec<_>>();
    for writer in writers {
        writer.join().unwrap();
    }
    assert_eq!(columns(&path), OriginColumns::Own);
    let store = Store::open(&path, OpenMode::ReadOnly, None).unwrap();
    assert_eq!(store.count(&RowFilter::default()).unwrap(), 9);
    // One commit for the columns, one for each card.
    let after = run(async { table(&path).await.version().await.unwrap() });
    assert_eq!(after, before + 1 + 8);
}

#[test]
fn origin_step_child() {
    let Some(base) = std::env::var_os("PLUR1BUS_RX_ORIGIN_STEP_ROOT") else {
        return;
    };
    let _ = pool(Path::new(&base), OpenMode::ReadWrite).get("agent");
}
/// Killed next to its commit, the step has happened or not. The next open finishes it.
#[test]
fn a_crash_leaves_all_columns_or_none() {
    for (at, found) in [
        ("before", OriginColumns::Absent),
        ("after", OriginColumns::Own),
    ] {
        let scratch = scratch();
        let (path, old) = old_table(scratch.path(), "agent");
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "store::lance::origin_step_tests::origin_step_child",
            ])
            .env("PLUR1BUS_RX_ORIGIN_STEP_ROOT", scratch.path())
            .env("PLUR1BUS_RX_ORIGIN_STEP_CRASH", at)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(!status.success(), "{at}");
        assert_eq!(columns(&path), found, "{at}");
        let store = pool(scratch.path(), OpenMode::ReadWrite)
            .get("agent")
            .unwrap();
        assert_eq!(store.origin_columns(), OriginColumns::Own, "{at}");
        assert!(before_origin(&version(&store, &old.id)), "{at}");
    }
}

fn shared_card() -> (MemoryRow, ShareMetadata) {
    let mut card = row("A shared card");
    card.scope = "workspace".into();
    card.agent_id = "agent".into();
    let sharing = ShareMetadata {
        source_memory_id: uuid::Uuid::new_v4().to_string(),
        source_agent_id: "agent".into(),
        share_idempotency_key: card.id.clone(),
        share_provenance: "{}".into(),
    };
    (card, sharing)
}

/// A shared table takes the columns beside its sharing ones, whichever came first.
#[test]
fn a_shared_table_takes_the_columns_too() {
    let scratch = scratch();
    let shared = scratch.path().join("shared");
    drop(Store::create_shared(&shared, &identity(), DIM).unwrap());
    let mut store = Store::open_shared_write(&shared).unwrap();
    store.ensure_shared_columns().unwrap();
    store.ensure_origin_columns();
    assert_eq!(columns(&shared), OriginColumns::Own);
    let fresh = scratch.path().join("fresh");
    let mut store = Store::create_own(&fresh, &identity(), DIM).unwrap();
    store.ensure_shared_columns().unwrap();
    assert_eq!(columns(&fresh), OriginColumns::Own);
    for path in [shared, fresh] {
        let store = Store::open_shared_write(&path).unwrap();
        let (card, sharing) = shared_card();
        store
            .upsert_shared(&[(card.clone(), sharing.clone())], scratch.path())
            .unwrap();
        let record = store.get_record(&card.id).unwrap().unwrap();
        assert_eq!(record.sharing, Some(sharing));
        assert!(!before_origin(&version(&store, &card.id)));
    }
}

/// A pool over a shared table from before the step whose first lease could not add the columns; the
/// obstacle is gone again.
struct RefusedOnce {
    base: tempfile::TempDir,
    ctx: RequestContext,
    pool: SharedPool,
}
impl RefusedOnce {
    fn new() -> Self {
        let base = scratch();
        let workspace = base.path().join("workspace");
        std::fs::create_dir_all(&workspace).unwrap();
        let db = base.path().join("db");
        crate::store::paths::secure_dir(&db).unwrap();
        let config = serde_json::from_value(json!({"baseDbPath":db})).unwrap();
        let host = FakeHost::new(base.path().join("state"), config);
        host.set_workspace(&"agent".parse().unwrap(), workspace.clone());
        let workspace = workspace.canonicalize().unwrap();
        let principal = serde_json::from_value(json!({
            "agentId":"agent", "workspace":format!("workspace-dir:v1:{}", workspace.display()),
            "channel":"cli", "accountId":"fixture", "chat":{"id":"fixture","kind":"direct"},
            "trust":"inferred"
        }))
        .unwrap();
        let agent = serde_json::from_value(json!({"origin":"user","background":false})).unwrap();
        let ctx = RequestContext::build(&principal, &agent, &host).unwrap();
        let path = {
            let store = Self::lease(&Self::pool(base.path()), &ctx);
            store.location().to_owned()
        };
        run(async { super::origin_step::without_own_columns(&table(&path).await).await });
        let pool = Self::pool(base.path());
        refusal::begin(&path);
        let store = Self::lease(&pool, &ctx);
        refusal::end(&path);
        // Served as it is meanwhile.
        assert_eq!(store.origin_columns(), OriginColumns::Absent);
        store.upsert_shared(&[shared_card()], base.path()).unwrap();
        Self { base, ctx, pool }
    }
    fn pool(base: &Path) -> SharedPool {
        SharedPool::open(&base.join("db"), &identity(), 4).unwrap()
    }
    fn lease(pool: &SharedPool, ctx: &RequestContext) -> Arc<Store> {
        pool.writable(ctx, MemoryShareTarget::Workspace).unwrap()
    }
    /// The next lease of the same pool can write, and its cards are no old ones.
    fn assert_heals(&self) {
        let store = Self::lease(&self.pool, &self.ctx);
        let card = shared_card();
        let written = store.upsert_shared(std::slice::from_ref(&card), self.base.path());
        assert_eq!(written, Ok(()));
        assert_eq!(store.origin_columns(), OriginColumns::Own);
        assert!(!before_origin(&version(&store, &card.0.id)));
        // Now it is kept.
        assert!(Arc::ptr_eq(&store, &Self::lease(&self.pool, &self.ctx)));
    }
}

/// The shared pool does not keep a handle whose table could not take the columns: the next lease tries
/// again, as in the private pool.
#[test]
fn a_shared_table_gets_its_columns_at_the_next_lease() {
    RefusedOnce::new().assert_heals();
}

/// Nor is it left with a handle nobody can write through once another pool has added them.
#[test]
fn a_shared_table_can_be_written_after_another_pool_took_the_step() {
    let table = RefusedOnce::new();
    let other = RefusedOnce::lease(&RefusedOnce::pool(table.base.path()), &table.ctx);
    assert_eq!(other.origin_columns(), OriginColumns::Own);
    table.assert_heals();
}

/// A table in Lance's first file format cannot take columns without data. It is served and written as
/// before, and the log says so once.
#[test]
fn a_table_in_the_first_file_format_keeps_its_form() {
    let scratch = scratch();
    let path = scratch.path().join("agent");
    std::fs::create_dir_all(&path).unwrap();
    run(async {
        lancedb::connect(path.to_str().unwrap())
            .execute()
            .await
            .unwrap()
            .create_empty_table("memories", crate::store::row::arrow_schema(DIM).unwrap())
            .storage_option("new_table_data_storage_version", "legacy")
            .execute()
            .await
            .unwrap();
    });
    for _ in 0..3 {
        let store = pool(scratch.path(), OpenMode::ReadWrite)
            .get("agent")
            .unwrap();
        assert_eq!(store.origin_columns(), OriginColumns::Absent);
        let card = row("A card without its chat");
        store.upsert_stamped(&card, &stamp()).unwrap();
        assert_eq!(store.get(&card.id).unwrap().unwrap().text, card.text);
    }
    assert_eq!(warnings::about(&path), 1);
    assert_eq!(columns(&path), OriginColumns::Absent);
}

/// The way back: without the three columns the table has the form it had, and an engine that does not
/// know them reads and writes it.
#[test]
fn dropping_the_columns_restores_the_table() {
    let scratch = scratch();
    let (path, old) = old_table(scratch.path(), "agent");
    let before = schema(&path);
    let store = pool(scratch.path(), OpenMode::ReadWrite)
        .get("agent")
        .unwrap();
    let new = row("A card of a known chat");
    store.upsert_stamped(&new, &stamp()).unwrap();
    drop(store);
    run(async { table(&path).await.drop_columns(&COLUMNS).await.unwrap() });
    assert_eq!(schema(&path), before);
    let store = Store::open(&path, OpenMode::ReadWrite, None).unwrap();
    assert_eq!(store.origin_columns(), OriginColumns::Absent);
    for card in [&old, &new] {
        assert_eq!(store.get(&card.id).unwrap().unwrap().text, card.text);
    }
    store.upsert(&[row("And written again")]).unwrap();
}
