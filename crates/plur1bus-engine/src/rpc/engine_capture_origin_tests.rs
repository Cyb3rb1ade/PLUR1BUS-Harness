//! RS2-7a: a new card carries the chat of the request that made it, in the columns a plugin table has.
//!
//! Every case runs a real capture on a table a plugin has extended and reads the stored columns back.
//! The take-back of an unfinished turn compares them, so its cases from `abort` run here on such a table.
use super::*;
use crate::rpc::engine::capture_tests::sync::sync_failed;
use crate::store::{
    durability_probe::{fail_full_syncs, Probe},
    lance::{origin_step::refusal, without_read_lock},
    plugin_columns::OriginColumns,
};

const PLUGIN: [(&str, &str); 4] = [
    ("sessionKey", "''"),
    ("embeddingTextMode", "'raw'"),
    ("sensitivity", "''"),
    ("sensitivitySource", "''"),
];

/// A chat as the Core names it, and what a card made in it stores.
#[derive(Clone, Copy, Debug)]
struct Chat {
    channel: &'static str,
    account: &'static str,
    id: &'static str,
    kind: &'static str,
    key: &'static str,
    origin: &'static str,
}
const DIRECT: Chat = Chat {
    channel: "telegram",
    account: "Bot",
    id: "Alpha",
    kind: "direct",
    key: "agent:agent:telegram:bot:direct:alpha",
    origin: "dm",
};
const GROUP: Chat = Chat {
    channel: "telegram",
    account: "Bot",
    id: "-100:garden",
    kind: "group",
    key: "agent:agent:telegram:group:-100:garden",
    origin: "group",
};
const CHANNEL: Chat = Chat {
    kind: "channel",
    key: "agent:agent:telegram:channel:-100:garden",
    ..GROUP
};
const TERMINAL: Chat = Chat {
    channel: "cli",
    account: "machine",
    id: "cli:os-user",
    kind: "direct",
    key: "agent:agent:cli:machine:direct:cli:os-user",
    origin: "dm",
};
const CHATS: [Chat; 4] = [DIRECT, GROUP, CHANNEL, TERMINAL];

/// A Telegram group and two of its topics, as the adapter names them. They are one chat.
const FORUM: Chat = Chat {
    id: "-100777",
    key: "agent:agent:telegram:group:-100777",
    ..GROUP
};
const TOPIC: Chat = Chat {
    id: "-100777:4",
    key: "agent:agent:telegram:group:-100777:4",
    ..GROUP
};
const OTHER_TOPIC: Chat = Chat {
    id: "-100777:5",
    key: "agent:agent:telegram:group:-100777:5",
    ..GROUP
};
/// A topic with the same number in another group.
const OTHER_FORUM: Chat = Chat {
    id: "-100778:4",
    key: "agent:agent:telegram:group:-100778:4",
    ..GROUP
};
/// The direct chat with a Matrix bot, a thread in it, and the same room with another bot.
const MATRIX: Chat = Chat {
    channel: "matrix",
    account: "@Bot:example.org:8448",
    id: "!Room:example.org:8448",
    kind: "direct",
    key: "agent:agent:matrix:@bot%3aexample.org%3a8448:direct:!room:example.org:8448",
    origin: "dm",
};
const MATRIX_THREAD: Chat = Chat {
    id: "!Room:example.org:8448:$Event",
    key: "agent:agent:matrix:@bot%3aexample.org%3a8448:direct:!room:example.org:8448:$event",
    ..MATRIX
};
const OTHER_MATRIX_BOT: Chat = Chat {
    account: "@Bot:example.org:844",
    key: "agent:agent:matrix:@bot%3aexample.org%3a844:direct:!room:example.org:8448",
    ..MATRIX
};

impl Chat {
    /// The same person says `messages` in this chat.
    fn turn(self, root: &Path, run: &str, messages: &Value) -> Value {
        let mut value = user_turn_value(root, "local-owner", run);
        value["principal"]["channel"] = json!(self.channel);
        value["principal"]["accountId"] = json!(self.account);
        value["principal"]["chat"] = json!({"id":self.id,"kind":self.kind});
        if !messages.is_null() {
            value["messages"] = messages.clone();
        }
        value
    }
    /// The turn the cases of `abort` cut off, in this chat.
    fn line(self, root: &Path) -> TurnRecord {
        serde_json::from_value(self.turn(root, "journal:line", &Value::Null)).unwrap()
    }
    fn long_line(self, root: &Path) -> TurnRecord {
        let mut value = serde_json::to_value(self.line(root)).unwrap();
        value["messages"] = serde_json::to_value(long(root, live)).unwrap()["messages"].clone();
        serde_json::from_value(value).unwrap()
    }
}

/// An empty agent table with `columns`, as a plugin leaves it after its open. Returns a vector for it.
fn plugin_table(root: &Path, columns: &[(&str, &str)]) -> Vec<f32> {
    plugin_table_for(&reopen(root), root, columns)
}
fn plugin_table_for(engine: &ProcessEngine, root: &Path, columns: &[(&str, &str)]) -> Vec<f32> {
    let identity = engine.embedding().identities().remove(0);
    let vector = engine
        .embedding()
        .embed(
            &[USER.into()],
            EmbedKind::Query,
            &identity,
            &Cancel::never(),
        )
        .unwrap()
        .remove(0);
    let path = root.join("db/current/agent");
    drop(Store::create(&path, &identity.space.unwrap(), vector.len()).unwrap());
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let table = lancedb::connect(path.to_str().unwrap())
            .execute()
            .await
            .unwrap()
            .open_table("memories")
            .execute()
            .await
            .unwrap();
        for (name, value) in columns {
            let added = vec![((*name).to_owned(), (*value).to_owned())];
            table
                .add_columns(
                    lancedb::table::NewColumnTransform::SqlExpressions(added),
                    None,
                )
                .await
                .unwrap();
        }
    });
    vector
}
fn plugin_scratch() -> tempfile::TempDir {
    let scratch = scratch();
    plugin_table(scratch.path(), &PLUGIN);
    scratch
}
/// `sessionKey`, `origin`, `sensitivity`, `sensitivitySource` of every row, by text.
fn stored(root: &Path) -> Vec<(String, [String; 4])> {
    let rows = rows(root, "agent");
    let ids = rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>();
    let store = Store::open(&root.join("db/current/agent"), OpenMode::ReadOnly, None).unwrap();
    let mut found = store
        .versions(&ids)
        .unwrap()
        .iter()
        .map(|row| {
            let text = |name: &str| row[name].as_str().unwrap_or("absent").to_owned();
            (
                text("text"),
                ["sessionKey", "origin", "sensitivity", "sensitivitySource"].map(text),
            )
        })
        .collect::<Vec<_>>();
    found.sort();
    found
}
fn stamp(key: &str, origin: &str, sensitivity: &str, source: &str) -> [String; 4] {
    [key, origin, sensitivity, source].map(str::to_owned)
}
/// Both texts of the turn are there once and name `chat`.
fn assert_stored_in(case: &str, root: &Path, chat: Chat) {
    let expected = stamp(chat.key, chat.origin, "banal", "rules");
    assert_eq!(
        stored(root),
        [
            (ASSISTANT.to_owned(), expected.clone()),
            (USER.to_owned(), expected)
        ],
        "{case}"
    );
}

/// A card is served in the chat it was made in and in no other, through every read entry.
#[test]
fn a_new_card_is_readable_in_its_own_chat_and_in_no_other() {
    let scratch = plugin_scratch();
    let root = scratch.path();
    let host = host(root);
    let mut config = serde_json::to_value(host.config()).unwrap();
    config["temporalContext"] = json!({"enabled":false});
    config["recall"] = json!({"dedup":false,"contextWeighting":{"mode":"active"}});
    host.set_config(serde_json::from_value(config).unwrap());
    let engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
    for (at, chat) in CHATS.into_iter().enumerate() {
        let said = json!([{"role":"user","content":format!("The orchard gate number {at} is painted green.")}]);
        let turn = chat.turn(root, &format!("run-{at}"), &said);
        let done = capture(&engine, serde_json::from_value(turn).unwrap());
        assert_eq!(done, json!({"stored":1,"skipped":0}), "{chat:?}");
    }
    let id_of = |at: usize| {
        rows(root, "agent")
            .into_iter()
            .find(|row| row.text.contains(&format!("number {at} ")))
            .unwrap()
            .id
    };
    let ids = [0, 1, 2, 3].map(id_of);
    for (at, chat) in CHATS.into_iter().enumerate() {
        let turn = chat.turn(root, "read", &Value::Null);
        let (p, a) = (&turn["principal"], &turn["agent"]);
        let call = |method: &str, request: &Value| {
            without_read_lock(|| methods::dispatch(&engine, method, request, &Cancel::never()))
                .map_err(|error| error.reason)
        };
        let listed = call(
            "engine.memory.list",
            &json!({"p":p,"a":a,"q":{"since":0,"limit":50}}),
        )
        .unwrap();
        let recalled = call(
            "engine.recall",
            &json!({"query":{"query":"orchard gate","principal":p,"agent":a},
                "options":{"reranker":"off"}}),
        )
        .unwrap();
        for (other, id) in ids.iter().enumerate() {
            let own = other == at;
            assert_eq!(
                listed.to_string().contains(id),
                own,
                "list {chat:?} {other}"
            );
            assert_eq!(
                recalled.to_string().contains(id),
                own,
                "recall {chat:?} {other}"
            );
            let shown = call("engine.memory.show", &json!({"p":p,"a":a,"id":id}));
            assert_eq!(shown.is_ok(), own, "show {chat:?} {other}");
        }
    }
}

/// The columns come from the proved request: a session key the caller sends changes nothing.
#[test]
fn the_callers_session_key_names_no_chat() {
    let forged = [
        "agent:agent:telegram:bot:direct:somebody",
        "agent:agent:telegram:group:somewhere",
        "agent:agent:discord:channel:somewhere",
    ];
    for chat in CHATS {
        let scratch = plugin_scratch();
        let root = scratch.path();
        let engine = reopen(root);
        for (at, key) in forged.into_iter().enumerate() {
            let said = json!([{"role":"user","content":format!("The orchard gate number {at} is painted green.")}]);
            let mut turn = chat.turn(root, &format!("run-{at}"), &said);
            turn["sessionKey"] = json!(key);
            capture(&engine, serde_json::from_value(turn).unwrap());
        }
        let found = stored(root);
        assert_eq!(found.len(), forged.len(), "{chat:?}");
        for (_, columns) in found {
            assert_eq!(columns, stamp(chat.key, chat.origin, "banal", "rules"));
        }
    }
}

/// Nobody proved where an inferred request comes from, whatever it says about itself.
#[test]
fn an_inferred_request_leaves_the_columns_empty() {
    for chat in CHATS {
        let scratch = plugin_scratch();
        let root = scratch.path();
        let mut turn = chat.turn(root, "run", &Value::Null);
        turn["principal"]["trust"] = json!("inferred");
        turn["sessionKey"] = json!(chat.key);
        let engine = reopen(root);
        assert_eq!(
            capture(&engine, serde_json::from_value(turn).unwrap())["stored"],
            2
        );
        for (_, columns) in stored(root) {
            assert_eq!(columns, stamp("", "", "", ""), "{chat:?}");
        }
    }
}

/// The level of the plugin's rules is stored under its own source, so it never counts as a release.
#[test]
fn the_level_of_the_rules_is_stored_as_theirs() {
    let scratch = plugin_scratch();
    let root = scratch.path();
    let said = [
        ("The orchard gate is painted in dark green.", "banal"),
        ("Ich fahre mit meiner Schwester in den Urlaub.", "personal"),
        ("Die Diagnose kommt am Montag per Post.", "confidential"),
    ];
    let messages = said.map(|(text, _)| json!({"role":"user","content":text}));
    let turn = GROUP.turn(root, "run", &json!(messages));
    let engine = reopen(root);
    assert_eq!(
        capture(&engine, serde_json::from_value(turn).unwrap())["stored"],
        3
    );
    let found = stored(root);
    for (text, level) in said {
        let (_, columns) = found.iter().find(|(stored, _)| stored == text).unwrap();
        assert_eq!(*columns, stamp(GROUP.key, "group", level, "rules"));
    }
}

/// The engine's own table names the chat of its new cards too, and stays its own.
#[test]
fn a_table_of_the_harness_names_the_chat() {
    for chat in CHATS {
        let scratch = scratch();
        let root = scratch.path();
        let engine = cut_off(root, &chat.line(root), 1, true);
        assert!(rows(root, "agent").is_empty(), "{chat:?}");
        assert_drained_once("own table", root, &engine, &chat.line(root));
        assert_stored_in("own table", root, chat);
        let store = Store::open(&root.join("db/current/agent"), OpenMode::ReadOnly, None).unwrap();
        assert_eq!(store.origin_columns_now().unwrap(), OriginColumns::Own);
        assert!(!store.carries_unverified_origin());
    }
}

/// A table that could not take the columns when the turn began and gets them between two of its rows:
/// no row is lost, neither for the caller nor after a recovery, and the later ones name their chat.
#[test]
fn a_turn_keeps_every_row_when_its_table_gets_the_columns_meanwhile() {
    let whole = scratch_whole();
    let scratch = scratch();
    let root = scratch.path();
    plugin_table(root, &[]);
    let path = root.join("db/current/agent");
    refusal::begin(&path);
    let stepped = Arc::new(AtomicBool::new(false));
    let seen = stepped.clone();
    let core = living(host(root), root, move |root| {
        if row_count(root) == 1 && !seen.swap(true, Ordering::SeqCst) {
            refusal::end(&path);
            let mut store = Store::open(&path, OpenMode::ReadWrite, None).unwrap();
            store.ensure_origin_columns();
            assert_eq!(store.origin_columns_now().unwrap(), OriginColumns::Own);
        }
        Fate::Alive
    });
    let engine = ProcessEngine::new(core, Some(Seam::FlatEmbedder)).unwrap();
    let first = capture(&engine, GROUP.long_line(root));
    assert!(stepped.load(Ordering::SeqCst), "{first}");
    let pending = pending_admissions(root);
    engine.close(None).unwrap();
    drop(engine);
    let engine = reopen(root);
    engine.open(&"agent".parse().unwrap()).unwrap();
    recovery_settled(&engine);
    assert_eq!(texts(root), texts(whole.path()), "{first}, {pending} left");
    assert!(handled(&first), "{first}");
    let again = capture(&engine, GROUP.long_line(root));
    assert_eq!(again["reason"], "duplicate-turn");
    let mut chats = stored(root)
        .into_iter()
        .map(|(_, [chat, ..])| chat)
        .collect::<Vec<_>>();
    chats.sort();
    // The row from before the step names none.
    assert_eq!(chats.remove(0), "absent");
    assert!(!chats.is_empty() && chats.iter().all(|chat| chat == GROUP.key));
}

/// The table gets its columns between two rows of the turn, and then the turn's full sync fails
/// too. The caller hears the store failure, every row is there, and no delivery is called a
/// duplicate before a sync has succeeded.
#[test]
fn a_turn_whose_table_got_the_columns_still_owes_its_failed_sync() {
    let whole = scratch_whole();
    for neo in [false, true] {
        let scratch = scratch();
        let root = scratch.path();
        plugin_table(root, &[]);
        let path = root.join("db/current/agent");
        refusal::begin(&path);
        let stepped = Arc::new(AtomicBool::new(false));
        let seen = stepped.clone();
        let inner = if neo { neo_host(root) } else { host(root) };
        let core = living(inner, root, move |root| {
            // After the two rows of the turn before and the first one of this turn.
            if row_count(root) == 3 && !seen.swap(true, Ordering::SeqCst) {
                refusal::end(&path);
                let mut store = Store::open(&path, OpenMode::ReadWrite, None).unwrap();
                store.ensure_origin_columns();
                assert_eq!(store.origin_columns_now().unwrap(), OriginColumns::Own);
            }
            Fate::Alive
        });
        let engine = ProcessEngine::new(core, Some(Seam::FlatEmbedder)).unwrap();
        recovery_settled(&engine);
        // The agent owes nothing when the turn begins: this duplicate has paid.
        let before = || user_turn(root, "local-owner", "run-before");
        assert_eq!(capture(&engine, before())["stored"], 2, "neo {neo}");
        assert_eq!(capture(&engine, before())["reason"], "duplicate-turn");
        fail_full_syncs(root, 2);
        sync_failed(&capture(&engine, GROUP.long_line(root)));
        assert!(stepped.load(Ordering::SeqCst), "neo {neo}");
        let mut expected = texts(whole.path());
        expected.extend([ASSISTANT.to_owned(), USER.to_owned()]);
        expected.sort();
        assert_eq!(texts(root), expected, "neo {neo}");
        // Only the three rows from before the step name no chat.
        let named = stored(root)
            .into_iter()
            .filter(|(_, [chat, ..])| chat == GROUP.key)
            .count();
        assert_eq!(named, expected.len() - 3, "neo {neo}");
        let committed = snapshot(root);
        let probe = Probe::start(root);
        let synced = || probe.counts().get("full-file").copied().unwrap_or(0);
        // The sync is owed: the second one fails as well, and only the third settles it.
        sync_failed(&capture(&engine, GROUP.long_line(root)));
        assert_eq!(synced(), 0, "neo {neo}");
        for _ in 0..2 {
            let again = capture(&engine, GROUP.long_line(root));
            assert_eq!(again["reason"], "duplicate-turn", "neo {neo}");
            assert_eq!(synced(), 1, "neo {neo}");
        }
        assert_eq!(snapshot(root), committed, "neo {neo}");
        assert_eq!(pending_admissions(root), 0, "neo {neo}");
        engine.close(None).unwrap();
    }
}

/// An engine over `root` that applies the origin check in `mode`.
fn checking(root: &Path, mode: &str) -> ProcessEngine {
    let host = host(root);
    let mut config = serde_json::to_value(host.config()).unwrap();
    config["temporalContext"] = json!({"enabled":false});
    config["recall"] = json!({"dedup":false,"contextWeighting":{"mode":mode}});
    host.set_config(serde_json::from_value(config).unwrap());
    ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap()
}
/// The texts `chat` reads through list and show, which have to agree, and that recall holds.
fn readable(root: &Path, engine: &ProcessEngine, chat: Chat) -> Vec<String> {
    let turn = chat.turn(root, "read", &Value::Null);
    let (p, a) = (&turn["principal"], &turn["agent"]);
    let call = |method: &str, request: &Value| {
        methods::dispatch(engine, method, request, &Cancel::never()).map_err(|error| error.reason)
    };
    let listed = json!({"p":p,"a":a,"q":{"since":0,"limit":50}});
    let listed = call("engine.memory.list", &listed).unwrap().to_string();
    let asked = json!({"query":{"query":"orchard gate","principal":p,"agent":a},
        "options":{"reranker":"off"}});
    let recalled = call("engine.recall", &asked).unwrap().to_string();
    let mut texts = Vec::new();
    for row in rows(root, "agent") {
        if row.status != "active" {
            continue;
        }
        let served = listed.contains(&row.id);
        assert_eq!(recalled.contains(&row.id), served, "recall: {}", row.text);
        let shown = call("engine.memory.show", &json!({"p":p,"a":a,"id":row.id}));
        assert_eq!(shown.is_ok(), served, "show: {}", row.text);
        if served {
            texts.push(row.text);
        }
    }
    texts.sort();
    texts
}

/// R-RS27-6 and O1 on a table of the engine: a card from before the columns is served as ever, a new one
/// in its own chat only, and one of an unknown chat nowhere, not even after it was corrected. In shadow
/// nothing changes. Correcting an old card leaves it an old one.
#[test]
fn an_old_card_is_served_as_before_and_a_new_one_in_its_chat() {
    const OLD: [&str; 2] = [
        "The orchard gate was once painted blue.",
        "The orchard gate was once painted white.",
    ];
    const UNKNOWN: [&str; 2] = [
        "The orchard gate was seen open yesterday.",
        "The orchard gate was seen shut yesterday.",
    ];
    let scratch = scratch();
    let root = scratch.path();
    let vector = plugin_table(root, &[]);
    let ids = {
        // As an engine from before the step left them: one stored as `dm`, one as `group`.
        let path = root.join("db/current/agent");
        let store = Store::open(&path, OpenMode::ReadWrite, None).unwrap();
        let mut ids = Vec::new();
        for (text, origin) in OLD.into_iter().zip(["dm", "group"]) {
            let mut row = crate::capture::row_defaults::schema_defaults(vector.clone());
            row.id = uuid::Uuid::new_v4().to_string();
            row.text = text.into();
            row.origin = origin.into();
            row.stored_by = "agent".into();
            row.agent_id = "agent".into();
            row.created_at = 1_768_305_000_000_i64.into();
            row.epistemic_status = "observed".into();
            store.upsert(std::slice::from_ref(&row)).unwrap();
            ids.push(row.id);
        }
        ids
    };
    let engine = checking(root, "active");
    let mut own = Vec::new();
    for (at, chat) in CHATS.into_iter().enumerate() {
        let text = format!("The orchard gate number {at} is painted green.");
        let turn = chat.turn(
            root,
            &format!("run-{at}"),
            &json!([{"role":"user","content":text}]),
        );
        assert_eq!(
            capture(&engine, serde_json::from_value(turn).unwrap())["stored"],
            1
        );
        own.push(text);
    }
    for (at, text) in UNKNOWN.into_iter().enumerate() {
        let said = json!([{"role":"user","content":text}]);
        let mut turn = DIRECT.turn(root, &format!("unknown-{at}"), &said);
        turn["principal"]["trust"] = json!("inferred");
        assert_eq!(
            capture(&engine, serde_json::from_value(turn).unwrap())["stored"],
            1
        );
    }
    let expected = |old: &[&str], own: &str| {
        let mut texts = old
            .iter()
            .map(|text| (*text).to_owned())
            .collect::<Vec<_>>();
        texts.push(own.to_owned());
        texts.sort();
        texts
    };
    for (chat, own) in CHATS.into_iter().zip(&own) {
        assert_eq!(
            readable(root, &engine, chat),
            expected(&OLD, own),
            "{chat:?}"
        );
    }
    // One old and one unknown card get a new version.
    let unknown = rows(root, "agent")
        .into_iter()
        .find(|row| row.text == UNKNOWN[0])
        .unwrap();
    let path = root.join("db/current/agent");
    let store = Store::open(&path, OpenMode::ReadWrite, None).unwrap();
    for id in [&ids[0], &unknown.id] {
        let old = store.get(id).unwrap().unwrap();
        let mut next = old.clone();
        next.id = uuid::Uuid::new_v4().to_string();
        next.previous_version.clone_from(id);
        next.text.push_str(" Corrected.");
        store.upsert_successor(&old, &next).unwrap();
        let replaced = crate::store::RowPatch {
            status: Some("superseded".into()),
            ..Default::default()
        };
        store.patch(id, &replaced).unwrap();
    }
    drop(store);
    let corrected = format!("{} Corrected.", OLD[0]);
    let old = [corrected.as_str(), OLD[1]];
    for (chat, own) in CHATS.into_iter().zip(&own) {
        assert_eq!(
            readable(root, &engine, chat),
            expected(&old, own),
            "{chat:?}"
        );
    }
    engine.close(None).unwrap();
    drop(engine);
    let engine = checking(root, "shadow");
    for chat in CHATS {
        assert_eq!(readable(root, &engine, chat).len(), 8, "{chat:?}");
    }
}

/// Only the columns a table has are filled, and only they are compared.
#[test]
fn a_table_with_some_of_the_columns_is_filled_and_taken_back() {
    let both = [("sensitivity", "''"), ("sensitivitySource", "''")];
    for columns in [&PLUGIN[..1], &both[..]] {
        let scratch = scratch();
        let root = scratch.path();
        plugin_table(root, columns);
        let engine = cut_off(root, &GROUP.line(root), 1, true);
        assert!(rows(root, "agent").is_empty(), "{columns:?}");
        assert_drained_once("partial", root, &engine, &GROUP.line(root));
        let has = |name: &str| columns.iter().any(|(column, _)| *column == name);
        for (_, found) in stored(root) {
            let of = |name: &str, value: &'static str| if has(name) { value } else { "absent" };
            let expected = stamp(
                of("sessionKey", GROUP.key),
                "group",
                of("sensitivity", "banal"),
                of("sensitivitySource", "rules"),
            );
            assert_eq!(found, expected, "{columns:?}");
        }
    }
}

/// #1033 on a plugin table: cut off between its rows the turn takes them back, whatever chat they
/// name. The redelivery writes the chat of whoever redelivers it.
#[test]
fn a_cut_off_turn_leaves_no_stamped_row() {
    for chat in CHATS {
        let scratch = plugin_scratch();
        let root = scratch.path();
        let engine = cut_off(root, &chat.line(root), 1, true);
        assert!(rows(root, "agent").is_empty(), "{chat:?}");
        assert_eq!(pending_admissions(root), 0, "{chat:?}");
        assert_drained_once("same chat", root, &engine, &chat.line(root));
        assert_stored_in("same chat", root, chat);
        // Another chat delivers what the first one could not finish.
        let scratch = plugin_scratch();
        let root = scratch.path();
        let engine = cut_off(root, &chat.line(root), 1, true);
        assert_drained_once("terminal", root, &engine, &TERMINAL.line(root));
        assert_stored_in("terminal", root, TERMINAL);
        // Cut off after its last row the turn is complete, is reported so, and keeps its chat.
        let scratch = plugin_scratch();
        let root = scratch.path();
        let engine = cut_off_reporting(root, &chat.line(root), 2, true, 2);
        assert_stored_in("reported", root, chat);
        assert_drained_once("complete", root, &engine, &TERMINAL.line(root));
        assert_stored_in("complete", root, chat);
    }
}

/// A message in many rows, cut off at each kind of place, by cancellation and by a lost Core.
#[test]
fn a_long_message_on_a_plugin_table_drains_whole() {
    let whole = texts(scratch_whole().path());
    for after in [1, whole.len() / 2, whole.len() - 1, whole.len()] {
        for cancelled in [true, false] {
            let case = format!("after {after} of {}, cancelled {cancelled}", whole.len());
            let scratch = plugin_scratch();
            let root = scratch.path();
            // As in `abort`: only a turn cancelled after its last row is reported as stored.
            let reported = if cancelled && after == whole.len() {
                after
            } else {
                0
            };
            let line = GROUP.long_line(root);
            let engine = cut_off_reporting(root, &line, after, cancelled, reported);
            if cancelled {
                // What was reported is what is there: the rows of an unfinished turn are gone. A
                // turn whose Core went away keeps them for its recovery.
                assert_eq!(rows(root, "agent").len(), reported, "{case}");
            }
            let redelivered = capture(&engine, GROUP.long_line(root));
            assert!(handled(&redelivered), "{case}: {redelivered}");
            assert_eq!(texts(root), whole, "{case}");
            assert_eq!(pending_admissions(root), 0, "{case}");
            for (_, columns) in stored(root) {
                assert_eq!(columns[..2], [GROUP.key, "group"], "{case}");
            }
        }
    }
}

/// The turn has its result, one of its messages failed, and then it is cut off.
#[test]
fn a_partly_stored_turn_on_a_plugin_table_is_taken_back() {
    for chat in CHATS {
        let scratch = plugin_scratch();
        let root = scratch.path();
        let plan = second_row_fails(|_| true);
        let (engine, _, _) = cut_off_with(root, &chat.line(root), plan, true, None);
        assert!(rows(root, "agent").is_empty(), "{chat:?}");
        assert_drained_once("partly", root, &engine, &chat.line(root));
        assert_stored_in("partly", root, chat);
    }
}

/// Rows without an owner stay until the redelivery, which knows them by the replay WAL only.
#[test]
fn an_ownerless_stamped_row_is_replaced_by_its_redelivery() {
    let ownerless = |root: &Path| {
        let mut turn = GROUP.turn(root, "journal:line", &Value::Null);
        turn["principal"].as_object_mut().unwrap().remove("user");
        serde_json::from_value::<TurnRecord>(turn).unwrap()
    };
    let scratch = plugin_scratch();
    let root = scratch.path();
    let engine = cut_off(root, &ownerless(root), 1, true);
    let left = rows(root, "agent");
    assert_eq!(left.len(), 1);
    assert_eq!(stored(root)[0].1[0], GROUP.key);
    assert_drained_once("ownerless", root, &engine, &ownerless(root));
    assert_stored_in("ownerless", root, GROUP);
    assert!(rows(root, "agent").iter().all(|row| row.id != left[0].id));
}

/// A stored chat or level that somebody changed since makes the row theirs.
#[test]
fn a_row_with_another_chat_or_level_is_not_taken_back() {
    for (column, value) in [
        ("sessionKey", "''"),
        ("sessionKey", "'agent:agent:telegram:bot:direct:somebody'"),
        ("sensitivity", "'confidential'"),
        ("sensitivitySource", "'llm'"),
    ] {
        let scratch = plugin_scratch();
        let root = scratch.path();
        let path = root.join("db/current/agent");
        let edit: AtDeath = Box::new(move || {
            tokio::runtime::Runtime::new().unwrap().block_on(async {
                let table = lancedb::connect(path.to_str().unwrap())
                    .execute()
                    .await
                    .unwrap()
                    .open_table("memories")
                    .execute()
                    .await
                    .unwrap();
                let edit = table.update().column(column, value);
                assert_eq!(edit.execute().await.unwrap().rows_updated, 1);
            });
        });
        let (engine, _, _) = cut_off_with(root, &GROUP.line(root), after_rows(1), true, Some(edit));
        let kept = stored(root);
        assert_eq!(kept.len(), 1, "{column} {value}");
        assert!(handled(&capture(&engine, GROUP.line(root))));
        let now = stored(root);
        assert_eq!(texts(root), [ASSISTANT, USER], "{column} {value}");
        assert!(now.contains(&kept[0]), "{column} {value}: {now:?}");
    }
}

#[test]
fn origin_crash_child() {
    let Some(root) = std::env::var_os("PLUR1BUS_RX_ORIGIN_CRASH_ROOT") else {
        return;
    };
    let root = PathBuf::from(root);
    let phase = std::env::var("PLUR1BUS_RX_ORIGIN_CRASH_PHASE").unwrap();
    crate::context::RouteVocabulary::shared()
        .register("cli")
        .unwrap();
    if phase == "take-back" {
        crate::capture::pipeline::abort_after_take_backs(1);
        let _ = cut_off(&root, &GROUP.long_line(&root), 4, true);
        return;
    }
    let host = Arc::new(CrashHost {
        inner: host(&root),
        root: root.clone(),
        phase,
    });
    let engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
    let handle = engine.capture(GROUP.line(&root), options()).unwrap();
    let _ = handle.done.recv();
}
fn child(root: &Path, phase: &str) -> std::process::Child {
    std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "rpc::engine::capture_tests::abort::card_origin::origin_crash_child",
            "--nocapture",
        ])
        .env("PLUR1BUS_RX_ORIGIN_CRASH_ROOT", root)
        .env("PLUR1BUS_RX_ORIGIN_CRASH_PHASE", phase)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap()
}

/// Killed before its first row and after it, the turn is resumed by the next start alone and names the
/// same chat.
#[test]
fn a_killed_turn_is_resumed_with_the_same_chat() {
    for (phase, left) in [("admitted", 0), ("first-row", 1)] {
        let scratch = plugin_scratch();
        let root = scratch.path();
        let mut child = child(root, phase);
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while !root.join("checkpoint").exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        child.kill().unwrap();
        assert!(!child.wait().unwrap().success());
        assert!(root.join("checkpoint").exists(), "{phase}");
        let before = rows(root, "agent");
        assert_eq!(before.len(), left, "{phase}");
        for (_, columns) in stored(root) {
            assert_eq!(columns, stamp(GROUP.key, "group", "banal", "rules"));
        }
        let engine = reopen(root);
        engine.open(&"agent".parse().unwrap()).unwrap();
        recovery_settled(&engine);
        assert_stored_in(phase, root, GROUP);
        assert!(rows(root, "agent")
            .iter()
            .all(|row| before.iter().all(|old| old.id != row.id)));
        assert_eq!(pending_admissions(root), 0, "{phase}");
        assert_eq!(
            capture(&engine, GROUP.line(root))["reason"],
            "duplicate-turn"
        );
    }
}

/// Killed in the middle of the take-back, the next start finishes it.
#[test]
fn a_take_back_of_stamped_rows_killed_half_way_is_finished() {
    let whole = texts(scratch_whole().path());
    let scratch = plugin_scratch();
    let root = scratch.path();
    assert!(!child(root, "take-back").wait().unwrap().success());
    assert_eq!(rows(root, "agent").len(), 3);
    assert_eq!(pending_admissions(root), 1);
    let engine = reopen(root);
    assert!(handled(&capture(&engine, GROUP.long_line(root))));
    assert_eq!(texts(root), whole);
    assert_eq!(pending_admissions(root), 0);
}

/// A reminder names the chat it was asked for in, beside the card of the same message.
#[test]
fn a_reminder_names_its_chat() {
    const TEXT: &str = "Bitte Testbericht in 2 Minuten prüfen.";
    for chat in CHATS {
        let scratch = plugin_scratch();
        let root = scratch.path();
        let engine = reopen(root);
        let turn = chat.turn(root, "run", &json!([{"role":"user","content":TEXT}]));
        capture(&engine, serde_json::from_value(turn).unwrap());
        let reminders = rows(root, "agent")
            .iter()
            .filter(|row| row.memory_kind == "reminder")
            .count();
        assert_eq!(reminders, 1, "{chat:?}");
        let found = stored(root);
        assert_eq!(found.len(), 2, "{chat:?}");
        for (_, columns) in found {
            assert_eq!(columns, stamp(chat.key, chat.origin, "banal", "rules"));
        }
    }
}

#[path = "engine_change_tests.rs"]
mod changes;
#[path = "engine_channel_tests.rs"]
mod channels;
#[path = "engine_doubled_tests.rs"]
mod doubled;
#[path = "engine_duplicate_tests.rs"]
mod duplicates;
#[path = "engine_forecast_tests.rs"]
mod forecasts;
#[path = "engine_handover_tests.rs"]
mod handover;
#[path = "engine_history_tests.rs"]
mod history;
#[path = "engine_knowledge_move_tests.rs"]
mod knowledge_moves;
#[path = "engine_learned_tests.rs"]
mod learned;
#[path = "engine_reminder_tests.rs"]
mod reminders;
#[path = "engine_system_tests.rs"]
mod system;
