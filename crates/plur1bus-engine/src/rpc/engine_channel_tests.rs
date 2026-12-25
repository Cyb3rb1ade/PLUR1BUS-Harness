//! RS2-12a: a card from a topic, a thread or a Matrix chat through the methods of the process.
use super::handover::{asks, call, core, id_of};
use super::*;

const SAID: &str = "The orchard gate is painted in dark green.";

fn say(root: &Path, engine: &ProcessEngine, chat: Chat) -> String {
    let turn = chat.turn(root, "run", &json!([{"role":"user","content":SAID}]));
    let done = capture(engine, serde_json::from_value(turn).unwrap());
    assert_eq!(done, json!({"stored":1,"skipped":0}), "{chat:?}");
    id_of(root, SAID)
}
/// Whether `list`, `show` and `recall` give the card in this chat. They have to agree.
fn seen(root: &Path, engine: &ProcessEngine, chat: Chat, id: &str) -> bool {
    let ask = |method: &str, more: &Value| call(engine, method, &asks(root, chat, more));
    let list = json!({"q":{"since":0,"limit":50}});
    let listed = ask("engine.memory.list", &list).unwrap();
    let listed = listed.to_string().contains(id);
    let shown = ask("engine.memory.show", &json!({ "id": id })).is_ok();
    let request = asks(root, chat, &json!({}));
    let query = json!({"query":"orchard gate","principal":request["p"],"agent":request["a"]});
    let query = json!({"query":query,"options":{"reranker":"off"}});
    let recalled = call(engine, "engine.recall", &query).unwrap();
    let recalled = recalled.to_string().contains(id);
    assert_eq!([shown, recalled], [listed; 2], "{chat:?}");
    listed
}
fn set_key(root: &Path, key: &str) {
    let path = root.join("db/current/agent");
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let database = lancedb::connect(path.to_str().unwrap()).execute().await;
        let table = database.unwrap().open_table("memories").execute().await;
        let update = table.unwrap().update();
        let update = update.column("sessionKey", format!("'{key}'"));
        update.execute().await.unwrap();
    });
}

/// A card that was stored with a topic behind the chat, by the Harness or by the plugin, is read in the
/// whole group and in no other. Nothing rewrites it.
#[test]
fn a_stored_card_with_a_topic_is_read_in_its_group() {
    for key in [
        TOPIC.key,
        FORUM.key,
        "agent:agent:telegram:group:-100777:topic:9",
        "agent:agent:telegram:group:-100777:topic:9:thread:3",
    ] {
        let scratch = plugin_scratch();
        let root = scratch.path();
        let engine = ProcessEngine::new(core(root, "active"), Some(Seam::FlatEmbedder)).unwrap();
        let card = say(root, &engine, TOPIC);
        drop(engine);
        set_key(root, key);
        let engine = ProcessEngine::new(core(root, "active"), Some(Seam::FlatEmbedder)).unwrap();
        without_read_lock(|| {
            for (chat, own) in [
                (TOPIC, true),
                (OTHER_TOPIC, true),
                (FORUM, true),
                (OTHER_FORUM, false),
                (DIRECT, false),
            ] {
                assert_eq!(seen(root, &engine, chat, &card), own, "{key} in {chat:?}");
            }
        });
        assert_eq!(stored(root)[0].1[0], key);
    }
}

/// The direct chat with a Matrix bot, whose account has colons in it, is known like any other.
#[test]
fn a_card_from_a_matrix_direct_chat_names_it() {
    for made in [MATRIX, MATRIX_THREAD] {
        let scratch = scratch();
        let root = scratch.path();
        let engine = ProcessEngine::new(core(root, "active"), Some(Seam::FlatEmbedder)).unwrap();
        let card = say(root, &engine, made);
        assert_eq!(
            stored(root),
            [(SAID.to_owned(), stamp(made.key, "dm", "banal", "rules"))]
        );
        for (chat, own) in [
            (MATRIX, true),
            (MATRIX_THREAD, true),
            (OTHER_MATRIX_BOT, false),
            (TERMINAL, false),
        ] {
            assert_eq!(seen(root, &engine, chat, &card), own, "{made:?} {chat:?}");
        }
    }
}
