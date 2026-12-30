//! Tables the plugin 7.29.5, 7.29.6 or 7.29.7 has opened for writing, moved into the Harness as a user moves
//! them: taken over, read, changed, shared, forgotten, and the same after a backup in another home. One agent
//! for every form such a table can have (`tests/support/plugin_7297.rs`).
use super::{whole_move::restored, *};
use crate::{context::harness_user_principal, store::paths::secure_dir};
use plugin_7297::{full, words, Form, FORMS, FULL, HASH, LATE, MARKER, OLD, PLAIN, RECEIPT};

#[allow(
    clippy::duplicate_mod,
    reason = "each unit suite mounts its own fixture"
)]
#[path = "../../tests/support/plugin_7297.rs"]
mod plugin_7297;

const BOT: &str = "100001";
const ANN: &str = "7001";
const FERRY: &str = "Please remember that the fixture ferry always leaves at nine in the morning.";

struct Moved {
    scratch: tempfile::TempDir,
}

fn private() -> impl Iterator<Item = &'static Form> {
    FORMS.iter().filter(|form| !form.shared())
}
fn block_on<T>(future: impl std::future::Future<Output = T>) -> T {
    tokio::runtime::Runtime::new().unwrap().block_on(future)
}

impl Moved {
    /// The tables of the plugin, all in the direct chat of one person, copied and what it forgot taken over.
    fn new() -> Self {
        let scratch =
            tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let moved = Self { scratch };
        let (plugin, home) = (moved.at("plugin"), moved.at("home"));
        let base = plugin.join("memory/lancedb-namespaced");
        let workspace = home.join("workspace");
        fs::create_dir_all(&workspace).unwrap();
        with_setup(&plugin, &workspace, |setup| {
            for form in private() {
                let key = format!("agent:{}:telegram:{BOT}:direct:{ANN}", form.name);
                let more = json!({"sessionKey":key});
                block_on(plugin_7297::write(
                    &base.join(form.name),
                    setup,
                    form,
                    &more,
                ));
            }
        });
        // One card was forgotten there without a ban on its words.
        let notes = plugin.join("memory/_tombstones");
        fs::create_dir_all(&notes).unwrap();
        for form in private() {
            let note = json!({"schemaVersion":1,"memoryId":card_id(PLAIN),"agentId":form.name,
                "status":"removed","source":"memory_forget","at":"2026-12-03T00:00:00.000Z",
                "previousVersions":[]});
            let file = notes.join(format!("{}.removals.log", form.name));
            fs::write(file, format!("{note}\n")).unwrap();
        }
        // As the import leaves it: nobody else can write there.
        secure_dir(&moved.store()).unwrap();
        copy(&base, &moved.store());
        let request = Request {
            root: moved.store(),
            from: base,
            apply: true,
            skip_unreadable: false,
            now_ms: NOW,
        };
        let done = run(&request).unwrap_or_else(|failure| panic!("{}", failure.message));
        assert_eq!(done.value["removed"]["cards"], private().count());
        moved
    }
    fn at(&self, name: &str) -> PathBuf {
        self.scratch.path().join(name)
    }
    fn store(&self) -> PathBuf {
        self.at("home/state/lancedb")
    }
}

/// The Harness in this home with all these agents.
fn engine(home: &Path) -> ProcessEngine {
    let (engine, host) = engine_in(home);
    for form in private() {
        host.set_workspace(&form.name.parse().unwrap(), home.join("workspace"));
    }
    engine
}
/// The direct chat in which all the cards were made.
fn principal(form: &Form, home: &Path) -> Value {
    let workspace = format!("workspace-dir:v1:{}", home.join("workspace").display());
    json!({"agentId":form.name,"workspace":workspace,"channel":"telegram",
        "user":harness_user_principal("ann"),"accountId":BOT,
        "chat":{"id":ANN,"kind":"direct"},"trust":"proved"})
}
fn call(
    engine: &ProcessEngine,
    form: &Form,
    home: &Path,
    method: &str,
    more: &Value,
) -> Result<Value, methods::WireError> {
    let (principal, agent) = (
        principal(form, home),
        json!({"origin":"user","background":false}),
    );
    let mut params = match method {
        "engine.recall" => {
            let query = "What about the fixture lantern, boat, harbour, crane and ferry?";
            json!({"query":{"query":query,"principal":principal,"agent":agent},
                "options":{"reranker":"off"}})
        }
        _ => json!({"p":principal,"a":agent}),
    };
    for (name, value) in more.as_object().unwrap() {
        params[name] = value.clone();
    }
    methods::dispatch(engine, method, &params, &Cancel::never())
}
/// Somebody says this in the chat, and it becomes a card.
fn says(engine: &ProcessEngine, form: &Form, home: &Path, text: &str) {
    let turn = json!({"agentId":form.name,"principal":principal(form, home),
        "agent":{"origin":"user","background":false},"sessionKey":"session:fixture",
        "runId":format!("run-{}", form.name),"incognito":false,
        "messages":[{"role":"user","content":text}]});
    let turn = serde_json::from_value(turn).unwrap();
    let options = serde_json::from_value(json!({})).unwrap();
    let handle = engine.capture(turn, options).unwrap();
    let done = handle.done.recv_timeout(Duration::from_secs(180)).unwrap();
    let done = serde_json::to_value(done).unwrap();
    assert_eq!(done["stored"], 1, "{}: {done}", form.name);
}
/// The cards a recall brings up, as text. What stands around them depends on the mood and the hour.
fn recalled(engine: &ProcessEngine, form: &Form, home: &Path) -> String {
    let answer = call(engine, form, home, "engine.recall", &json!({}));
    let answer = answer.unwrap_or_else(|error| panic!("{}: {error:?}", form.name));
    let text = answer["blocks"].to_string();
    let cards = text.split("<relevant-memories").nth(1).unwrap_or_default();
    let end = cards.find("</relevant-memories").unwrap_or(cards.len());
    cards[..end].to_owned()
}
fn held(table: &Path, id: &str) -> Value {
    Value::Object(block_on(plugin_7297::held(table, id)))
}

#[test]
fn every_form_is_moved_read_changed_forgotten_and_backed_up() {
    let moved = Moved::new();
    let (home, elsewhere) = (moved.at("home"), moved.at("elsewhere"));
    let engine_here = engine(&home);
    let mut before = Vec::new();
    for form in private() {
        let (name, table) = (form.name, moved.store().join(form.name));
        let ask = |method, more: Value| call(&engine_here, form, &home, method, &more);
        let shown = recalled(&engine_here, form, &home);
        // A card from before the plugin noted chats is of an unknown one.
        let old = form.old_card_names_its_chat();
        assert_eq!(shown.contains(words(OLD)), old, "{name}: {shown}");
        for number in FULL {
            assert!(shown.contains(words(number)), "{name}: {shown}");
        }
        assert!(!shown.contains(words(PLAIN)), "{name}: {shown}");

        says(&engine_here, form, &home, FERRY);
        let store = Store::open(&table, OpenMode::ReadOnly, None).unwrap();
        let rows = store.scan(&Default::default(), 20).unwrap();
        let new = rows.into_iter().find(|row| row.text == FERRY).unwrap();
        for (column, value) in held(&table, &new.id).as_object().unwrap() {
            let nothing = if column == MARKER { "{}" } else { "" };
            assert_eq!(value, nothing, "{name} {column}");
        }
        assert!(
            recalled(&engine_here, form, &home).contains(FERRY),
            "{name}"
        );
        ask("engine.memory.forget", json!({"id":card_id(FULL[0])})).unwrap();
        let corrected =
            json!({"id":card_id(FULL[1]),"newText":"The fixture harbour never closes."});
        let corrected = ask("engine.memory.correct", corrected).unwrap();
        let next = corrected["id"].as_str().unwrap();
        assert_ne!(next, card_id(FULL[1]), "{name}");
        for column in form.columns() {
            // The rows that were there keep what they had, and the new version has nothing of it.
            for number in FULL {
                assert_eq!(
                    held(&table, &card_id(number))[column],
                    full(column),
                    "{name}"
                );
            }
            let nothing = if column == MARKER { "{}" } else { "" };
            assert_eq!(held(&table, next)[column], nothing, "{name} {column}");
        }
        let shown = recalled(&engine_here, form, &home);
        assert!(
            shown.contains("The fixture harbour never closes."),
            "{name}: {shown}"
        );
        for gone in [FULL[0], FULL[1], PLAIN] {
            assert!(!shown.contains(words(gone)), "{name} {gone}: {shown}");
        }
        before.push((shown, held(&table, next), held(&table, &card_id(OLD))));
    }
    engine_here.close(None).unwrap();

    restored(&home, &elsewhere);
    let engine_there = engine(&elsewhere);
    for (form, (shown, next, old)) in private().zip(&before) {
        assert_eq!(
            recalled(&engine_there, form, &elsewhere),
            *shown,
            "{}",
            form.name
        );
        let table = elsewhere.join("state/lancedb").join(form.name);
        assert_eq!(held(&table, &card_id(OLD)), *old, "{}", form.name);
        let store = Store::open(&table, OpenMode::ReadOnly, None).unwrap();
        let versions = store.scan(&Default::default(), 20).unwrap();
        let version = versions
            .iter()
            .find(|row| row.text.contains("never closes"));
        assert_eq!(held(&table, &version.unwrap().id), *next, "{}", form.name);
    }
    engine_there.close(None).unwrap();
}

/// A copy other people read says nothing about the private message its card was made from, nor about anything
/// that was done with the card. Sharing from a table of a plugin is locked; only this test lifts that.
#[test]
fn a_shared_copy_says_nothing_about_its_card() {
    let moved = Moved::new();
    let home = moved.at("home");
    let workspace = format!("workspace-dir:v1:{}", home.join("workspace").display());
    let pool = moved.store().join(".plur1bus-shared/workspaces");
    secure_dir(&pool).unwrap();
    let pool = pool.join(plugin_7293::pool_key('w', &workspace));
    let kinds = FORMS.iter().filter(|form| form.shared()).zip(private());
    for (kind, form) in kinds {
        let _ = fs::remove_dir_all(&pool);
        with_setup(&moved.at("probe"), &home.join("workspace"), |setup| {
            block_on(plugin_7297::write(&pool, setup, kind, &json!({})));
        });
        let engine = engine(&home);
        let share = json!({"id":card_id(FULL[0]),"target":"workspace",
            "opts":{"allowSensitive":true}});
        let shared = call(&engine, form, &home, "engine.memory.share", &share);
        assert_eq!(
            shared.unwrap_err().reason,
            "native-recall-origin-unverified"
        );
        let shared =
            without_read_lock(|| call(&engine, form, &home, "engine.memory.share", &share));
        let shared = shared.unwrap_or_else(|error| panic!("{}: {error:?}", kind.name));
        engine.close(None).unwrap();
        let copy = held(&pool, shared["sharedId"].as_str().unwrap());
        assert_eq!(copy, json!({(RECEIPT):"",(HASH):""}), "{}", kind.name);
        let card = held(&moved.store().join(form.name), &card_id(FULL[0]));
        assert_eq!(card[RECEIPT], full(RECEIPT), "{}", form.name);
    }
}

/// Without the word about the deletions a table with the new columns is as shut as any other of a plugin.
#[test]
fn the_new_columns_open_nothing() {
    let moved = Moved::new();
    let home = moved.at("home");
    fs::remove_file(moved.store().join(NOTE)).unwrap();
    let engine = engine(&home);
    for form in private() {
        assert!(form.columns().iter().any(|name| LATE.contains(name)));
        let refused = call(&engine, form, &home, "engine.recall", &json!({})).unwrap_err();
        assert_eq!(
            refused.reason, "native-recall-deletions-unverified",
            "{}",
            form.name
        );
    }
    engine.close(None).unwrap();
}
