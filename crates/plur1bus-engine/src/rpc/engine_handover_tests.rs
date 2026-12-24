//! RS2-7c: what a copy and a new version keep of the chat of their card, through the methods of the
//! process, and that the chat a shared copy notes is in nothing anybody gets to see.
use super::*;
use std::sync::{Mutex, PoisonError};

const PLAIN: &str = "The orchard gate is painted in dark green.";
const PRIVATE: &str = "Die Diagnose kommt am Montag per Post.";

/// A core whose two agents share one workspace, so that both read its shared cards.
fn core(root: &Path, mode: &str) -> Arc<FakeHost> {
    let host = host(root);
    let mut config = serde_json::to_value(host.config()).unwrap();
    config["temporalContext"] = json!({"enabled":false});
    config["recall"] = json!({"dedup":false,"contextWeighting":{"mode":mode}});
    host.set_config(serde_json::from_value(config).unwrap());
    host.set_workspace(&"other".parse().unwrap(), root.join("workspace-agent"));
    host
}
fn engine_over(host: Arc<FakeHost>) -> ProcessEngine {
    ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap()
}
/// A request of the person in `chat`, with `more` beside the caller.
fn asks(root: &Path, chat: Chat, more: &Value) -> Value {
    let turn = chat.turn(root, "ask", &Value::Null);
    let mut request = json!({"p":turn["principal"],"a":turn["agent"]});
    for (name, value) in more.as_object().unwrap() {
        request[name] = value.clone();
    }
    request
}
fn call(engine: &ProcessEngine, method: &str, request: &Value) -> Result<Value, String> {
    methods::dispatch(engine, method, request, &Cancel::never())
        .map_err(|error| format!("{error:?}"))
}
/// Say `text` in `chat` and return the id of its card.
fn say(root: &Path, engine: &ProcessEngine, chat: Chat, run: &str, text: &str) -> String {
    let turn = chat.turn(root, run, &json!([{"role":"user","content":text}]));
    let done = capture(engine, serde_json::from_value(turn).unwrap());
    assert_eq!(done["stored"], 1, "{done}");
    id_of(root, text)
}
fn id_of(root: &Path, text: &str) -> String {
    let mut found = rows(root, "agent")
        .into_iter()
        .filter(|row| row.text == text && row.status == "active");
    let id = found.next().unwrap().id;
    assert!(found.next().is_none(), "{text}");
    id
}
fn share(root: &Path, engine: &ProcessEngine, chat: Chat, id: &str, target: &str) -> String {
    let more = json!({"id":id,"target":target,"opts":{"allowSensitive":true}});
    let shared = call(engine, "engine.memory.share", &asks(root, chat, &more)).unwrap();
    shared["sharedId"].as_str().unwrap().to_owned()
}
/// `sessionKey`, `origin`, `sensitivity`, `sensitivitySource` of a row wherever it lies. Every column
/// is there and none of them NULL.
fn noted(root: &Path, id: &str) -> [String; 4] {
    let shared = root.join("db/.plur1bus-shared");
    let mut tables = vec![root.join("db/current/agent")];
    for kind in ["users", "workspaces"] {
        if let Ok(pools) = fs::read_dir(shared.join(kind)) {
            tables.extend(pools.map(|pool| pool.unwrap().path()));
        }
    }
    let found = tables
        .iter()
        .filter(|path| path.join("memories.lance").is_dir())
        .flat_map(|path| {
            let store = Store::open(path, OpenMode::ReadOnly, None).unwrap();
            store.versions(&[id]).unwrap()
        })
        .collect::<Vec<_>>();
    let [row] = found.as_slice() else {
        panic!("{id}: {found:?}");
    };
    ["sessionKey", "origin", "sensitivity", "sensitivitySource"]
        .map(|name| row[name].as_str().unwrap().to_owned())
}

/// A shared copy has the chat and the level of its original, and has them again after the card was
/// corrected at the terminal: the new version stays in the chat of the old one and its level is gone.
#[test]
fn a_shared_copy_and_a_new_version_keep_the_chat_of_the_card() {
    for chat in [GROUP, DIRECT] {
        for target in ["user", "workspace"] {
            let scratch = scratch();
            let root = scratch.path();
            let engine = engine_over(core(root, "shadow"));
            for (run, text, level) in [("a", PLAIN, "banal"), ("b", PRIVATE, "confidential")] {
                let id = say(root, &engine, chat, run, text);
                let copy = share(root, &engine, chat, &id, target);
                let expected = stamp(chat.key, chat.origin, level, "rules");
                assert_eq!(noted(root, &copy), expected, "{target}");
            }
            let copy = share(root, &engine, chat, &id_of(root, PLAIN), target);
            let more = json!({"id":copy,"newText":"The orchard gate is painted in light blue."});
            let request = asks(root, TERMINAL, &more);
            let corrected = call(&engine, "engine.memory.correct", &request).unwrap();
            let expected = stamp(chat.key, chat.origin, "", "");
            let corrected = corrected["id"].as_str().unwrap();
            assert_ne!(corrected, copy);
            assert_eq!(noted(root, corrected), expected, "{target}");
            let version = id_of(root, "The orchard gate is painted in light blue.");
            assert_eq!(noted(root, &version), expected, "{target}");
        }
    }
}

/// The copy of a card nobody knows the chat of names none, and that of a card from before the columns
/// is of an unknown chat too, never an old card itself (R-RS27-6).
#[test]
fn a_shared_copy_of_an_old_or_unknown_card_is_of_an_unknown_chat() {
    let scratch = scratch();
    let root = scratch.path();
    let vector = plugin_table(root, &[]);
    let mut old = crate::capture::row_defaults::schema_defaults(vector);
    old.id = uuid::Uuid::new_v4().to_string();
    old.text = PLAIN.into();
    old.origin = "group".into();
    old.stored_by = "agent".into();
    old.agent_id = "agent".into();
    old.created_at = 1_768_305_000_000_i64.into();
    let store = Store::open(&root.join("db/current/agent"), OpenMode::ReadWrite, None).unwrap();
    store.upsert(std::slice::from_ref(&old)).unwrap();
    drop(store);
    let engine = engine_over(core(root, "shadow"));
    let said = json!([{"role":"user","content":PRIVATE}]);
    let mut turn = DIRECT.turn(root, "run", &said);
    turn["principal"]["trust"] = json!("inferred");
    capture(&engine, serde_json::from_value(turn).unwrap());
    for (id, origin) in [(old.id, "group"), (id_of(root, PRIVATE), "")] {
        let copy = share(root, &engine, DIRECT, &id, "user");
        assert_eq!(noted(root, &copy), stamp("", origin, "", ""));
    }
}

/// What the origin check does today with a shared copy that names its chat, for the owner's open question
/// whether sharing lets a card out of its chat: nothing in `shadow`; in `active` it is served in its own
/// chat only, whoever asks there. Before the copy named one, `active` served it nowhere.
#[test]
fn an_active_check_serves_a_shared_copy_in_its_own_chat_only() {
    for (mode, elsewhere) in [("shadow", true), ("active", false)] {
        let scratch = scratch();
        let root = scratch.path();
        let engine = engine_over(core(root, mode));
        let id = say(root, &engine, GROUP, "run", PLAIN);
        let copy = share(root, &engine, GROUP, &id, "workspace");
        for person in ["local-owner", "somebody-else"] {
            for (chat, expected) in [(GROUP, true), (DIRECT, elsewhere), (TERMINAL, elsewhere)] {
                let mut request = asks(root, chat, &json!({"id":copy}));
                // The other agent has the shared table only.
                request["p"]["agentId"] = json!("other");
                request["p"]["user"] = json!(crate::context::harness_user_principal(person));
                let shown = call(&engine, "engine.memory.show", &request);
                assert_eq!(
                    shown.is_ok(),
                    expected,
                    "{mode} {person} {chat:?}: {shown:?}"
                );
            }
        }
    }
}

/// Every line the process logs, from whatever test.
struct Lines(Mutex<Vec<String>>);
impl log::Log for Lines {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }
    fn log(&self, record: &log::Record<'_>) {
        let line = format!("{} {}", record.target(), record.args());
        let mut lines = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        // Only lines this file could ask about are worth keeping.
        if line.contains(PEER) || line.contains("handover log probe") {
            lines.push(line);
        }
    }
    fn flush(&self) {}
}
static LINES: Lines = Lines(Mutex::new(Vec::new()));

/// Part of every chat id below, and of nothing else.
const PEER: &str = "peer7731leak";
const NOTED: [Chat; 2] = [
    Chat {
        id: "-100:peer7731leak",
        key: "agent:agent:telegram:group:-100:peer7731leak",
        ..GROUP
    },
    Chat {
        id: "peer7731leak",
        key: "agent:agent:telegram:bot:direct:peer7731leak",
        ..DIRECT
    },
];

fn files_under(path: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(path).into_iter().flatten() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files_under(&path, found);
        } else {
            found.push(path);
        }
    }
}

/// Other people read the shared table. The chat its copies note names a peer or a group and is in no
/// answer, no refusal, no event, no log line and no file written next to the stores.
#[test]
fn the_chat_a_shared_copy_notes_is_in_nothing_anybody_sees() {
    log::set_logger(&LINES).unwrap();
    log::set_max_level(log::LevelFilter::Trace);
    log::warn!("handover log probe");
    for mode in ["shadow", "active"] {
        for chat in NOTED {
            let scratch = scratch();
            let root = scratch.path();
            let host = core(root, mode);
            let engine = engine_over(host.clone());
            let mut said = Vec::new();
            let mut copies = Vec::new();
            for (at, text) in [PLAIN, PRIVATE].into_iter().enumerate() {
                let id = say(root, &engine, chat, &format!("run-{at}"), text);
                for target in ["user", "workspace"] {
                    let copy = share(root, &engine, chat, &id, target);
                    assert_eq!(noted(root, &copy)[0], chat.key);
                    copies.push(copy);
                }
            }
            // The owner in the same chat and at the terminal, the other agent for the same person, and
            // somebody else in the same workspace.
            let mut readers = Vec::new();
            for (agent, person, place) in [
                ("agent", "local-owner", chat),
                ("agent", "local-owner", TERMINAL),
                ("other", "local-owner", TERMINAL),
                ("other", "somebody-else", TERMINAL),
            ] {
                let mut reader = asks(root, place, &json!({}));
                reader["p"]["agentId"] = json!(agent);
                reader["p"]["user"] = json!(crate::context::harness_user_principal(person));
                readers.push(reader);
            }
            let mut answers = 0;
            let mut worked = std::collections::BTreeSet::new();
            for (at, reader) in readers.iter().enumerate() {
                let mut ask = |method: &str, more: &Value| {
                    let mut request = reader.clone();
                    for (name, value) in more.as_object().unwrap() {
                        request[name] = value.clone();
                    }
                    let answer = call(&engine, method, &request);
                    said.push(format!("{method}: {answer:?}"));
                    if answer.is_ok() {
                        worked.insert(method.to_owned());
                    }
                    answer.is_ok_and(|answer| {
                        [PLAIN, PRIVATE]
                            .iter()
                            .any(|text| answer.to_string().contains(text))
                    })
                };
                answers += usize::from(ask(
                    "engine.memory.list",
                    &json!({"q":{"since":0,"limit":50}}),
                ));
                ask("engine.memory.list", &json!({"q":{"topic":"orchard gate"}}));
                ask("engine.memory.list", &json!({"q":{"since":"never"}}));
                for id in copies.iter().map(String::as_str).chain(["no-such-id"]) {
                    answers += usize::from(ask("engine.memory.show", &json!({"id":id})));
                    ask(
                        "engine.memory.share",
                        &json!({"id":id,"target":"workspace"}),
                    );
                    let new = format!("The orchard gate number {at} is gone.");
                    ask(
                        "engine.memory.propose",
                        &json!({"sharedId":id,"newText":new}),
                    );
                }
                let query =
                    json!({"query":"orchard gate","principal":reader["p"],"agent":reader["a"]});
                for options in [json!({"reranker":"off"}), json!({"debug":true})] {
                    let asked = json!({"query":query,"options":options});
                    answers += usize::from(ask("engine.recall", &asked));
                }
                ask("engine.memory.proposals.list", &json!({"q":{}}));
                ask("engine.memory.state", &json!({}));
                ask("engine.memory.curation.list", &json!({"q":{}}));
                // The core's own link is needed for this one, so it is asked past the wire.
                let query = serde_json::from_value(query).unwrap();
                let options = serde_json::from_value(json!({"reranker":"off"})).unwrap();
                let compared = engine.compare_recall(&query, &options, &Cancel::never());
                said.push(serde_json::to_string(&compared.unwrap()).unwrap());
            }
            assert!(answers > 0, "somebody reads a copy");
            for method in [
                "engine.memory.list",
                "engine.memory.show",
                "engine.memory.propose",
                "engine.memory.proposals.list",
                "engine.recall",
            ] {
                assert!(worked.contains(method), "{mode}: {method} {said:#?}");
            }
            // Correcting and forgetting a copy archives it.
            let owner = &readers[1];
            for (method, more) in [
                (
                    "engine.memory.correct",
                    json!({"id":copies[0],"newText":"The orchard gate is gone."}),
                ),
                ("engine.memory.forget", json!({"id":copies[2]})),
            ] {
                let mut request = owner.clone();
                for (name, value) in more.as_object().unwrap() {
                    request[name] = value.clone();
                }
                let answer = call(&engine, method, &request);
                assert!(answer.is_ok(), "{method}: {answer:?}");
                said.push(format!("{method}: {answer:?}"));
            }
            for line in &said {
                assert!(!line.contains(PEER), "{mode}: {line}");
            }
            let events = format!("{:?}", host.events());
            assert!(!events.contains(PEER), "{mode}: {events}");
            let mut files = Vec::new();
            files_under(&root.join("state"), &mut files);
            files_under(&root.join("workspace-agent"), &mut files);
            let archived = |path: &PathBuf| path.to_string_lossy().contains("_archive");
            assert!(files.iter().any(archived));
            for path in files {
                let bytes = fs::read(&path).unwrap();
                let text = String::from_utf8_lossy(&bytes);
                assert!(!text.contains(PEER), "{mode}: {}", path.display());
            }
        }
    }
    let lines = LINES.0.lock().unwrap_or_else(PoisonError::into_inner);
    assert!(lines.iter().any(|line| line.contains("handover log probe")));
    let leaked = lines.iter().filter(|line| line.contains(PEER));
    assert_eq!(leaked.collect::<Vec<_>>(), Vec::<&String>::new());
}
