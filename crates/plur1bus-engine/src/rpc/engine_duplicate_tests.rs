//! RS2-7d: when a text counts as stored already, and what `propose` says about a card this chat may not
//! know of, through the methods of the process.
use super::handover::{asks, call, core, share};
use super::*;
use crate::store::lance::chat_evidence::faults;

pub(super) const SAID: &str = "The orchard gate is painted in dark green.";
const MODES: [&str; 2] = ["shadow", "active"];

/// The two rules (Ü96).
const POLICIES: [&str; 2] = ["exact", "semantic"];

/// An engine that tells texts apart, with the threshold of a normal configuration.
fn telling(host: &Arc<FakeHost>) -> ProcessEngine {
    telling_from(host, 0.95)
}
fn follow(host: &FakeHost, policy: &str) {
    let mut config = serde_json::to_value(host.config()).unwrap();
    config["merging"]["policy"] = json!(policy);
    host.set_config(serde_json::from_value(config).unwrap());
}
pub(super) fn telling_from(host: &Arc<FakeHost>, threshold: f64) -> ProcessEngine {
    let mut config = serde_json::to_value(host.config()).unwrap();
    config["duplicateThreshold"] = json!(threshold);
    host.set_config(serde_json::from_value(config).unwrap());
    ProcessEngine::new(host.clone(), Some(Seam::HashEmbedder)).unwrap()
}
pub(super) fn said_by(root: &Path, chat: Chat, run: &str, role: &str, text: &str) -> Value {
    chat.turn(root, run, &json!([{"role":role,"content":text}]))
}
pub(super) fn hear(engine: &ProcessEngine, turn: Value) -> Value {
    capture(engine, serde_json::from_value(turn).unwrap())
}
pub(super) fn say(root: &Path, engine: &ProcessEngine, chat: Chat, run: &str) -> Value {
    hear(engine, said_by(root, chat, run, "user", SAID))
}
pub(super) fn stored_once() -> Value {
    json!({"stored":1,"skipped":0})
}
pub(super) fn skipped() -> Value {
    json!({"stored":0,"skipped":1})
}
pub(super) fn count(root: &Path) -> usize {
    rows(root, "agent")
        .iter()
        .filter(|row| row.text == SAID)
        .count()
}
/// Whether `list` gives the speaker of this turn the sentence, in its chat.
fn lists(engine: &ProcessEngine, turn: &Value) -> bool {
    let request = json!({"p":turn["principal"],"a":turn["agent"],"q":{"since":0,"limit":100}});
    let listed = call(engine, "engine.memory.list", &request).unwrap();
    listed.to_string().contains(SAID)
}
/// A card past the engine: `edit` sets what the case is about.
pub(super) fn plant(
    root: &Path,
    engine: &ProcessEngine,
    own: bool,
    edit: impl FnOnce(&mut MemoryRow),
) {
    let identity = engine.embedding().identities().remove(0);
    let texts = [SAID.to_owned()];
    let vector = engine
        .embedding()
        .embed(&texts, EmbedKind::Passage, &identity, &Cancel::never())
        .unwrap()
        .remove(0);
    let path = root.join("db/current/agent");
    let space = identity.space.unwrap();
    let store = if own {
        Store::create_own(&path, &space, vector.len()).unwrap()
    } else {
        Store::create(&path, &space, vector.len()).unwrap()
    };
    let mut row = crate::capture::row_defaults::schema_defaults(vector);
    row.id = uuid::Uuid::new_v4().to_string();
    row.text = SAID.into();
    row.stored_by = "agent".into();
    row.agent_id = "agent".into();
    row.created_at = 1_768_305_000_000_i64.into();
    row.epistemic_status = "observed".into();
    edit(&mut row);
    store.upsert(std::slice::from_ref(&row)).unwrap();
}

/// Set a column of the card with the sentence past the engine.
fn update(root: &Path, column: &str, value: &str) {
    let path = root.join("db/current/agent");
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let database = lancedb::connect(path.to_str().unwrap()).execute().await;
        let table = database.unwrap().open_table("memories").execute().await;
        let table = table.unwrap();
        let update = table.update().only_if(format!("text = '{SAID}'"));
        update.column(column, value).execute().await.unwrap();
    });
}

/// Two chats that are certainly known and different each keep the sentence, once, however many chats
/// said it before. The terminal and Telegram count as different until the owner has decided.
#[test]
fn every_known_chat_keeps_the_same_sentence_once() {
    for mode in MODES {
        let scratch = scratch();
        let root = scratch.path();
        let engine = telling(&core(root, mode));
        let ids = [
            "-1", "-2", "-3", "-4", "-5", "-6", "-7", "-8", "-9", "-10", "-11",
        ];
        let mut chats = ids.map(|id| Chat { id, ..GROUP }).to_vec();
        chats.extend([DIRECT, TERMINAL]);
        for (at, chat) in chats.iter().enumerate() {
            let first = say(root, &engine, *chat, &format!("first-{at}"));
            assert_eq!(first, stored_once(), "{mode} {chat:?}");
        }
        for (at, chat) in chats.iter().enumerate() {
            let again = say(root, &engine, *chat, &format!("again-{at}"));
            assert_eq!(again, skipped(), "{mode} {chat:?}");
        }
        assert_eq!(count(root), chats.len(), "{mode}");
        // What the assistant says is no word of the person's (Ü96).
        let answer = said_by(root, GROUP, "answer", "assistant", SAID);
        assert_eq!(hear(&engine, answer)["stored"], 1, "a chat of its own");
        let answer = said_by(root, GROUP, "answer again", "assistant", SAID);
        assert_eq!(hear(&engine, answer), skipped(), "{mode}");
        assert_eq!(say(root, &engine, GROUP, "user"), stored_once(), "{mode}");
        assert_eq!(say(root, &engine, GROUP, "user again"), skipped(), "{mode}");
    }
}

/// The topics of a group are one chat, so what was said in one of them is known in the others. The same
/// holds for a direct chat with a Matrix bot and its threads.
#[test]
fn a_sentence_said_in_two_topics_is_stored_once() {
    for mode in MODES {
        for (first, same, other) in [
            (TOPIC, [OTHER_TOPIC, FORUM], OTHER_FORUM),
            (FORUM, [TOPIC, OTHER_TOPIC], OTHER_FORUM),
            (MATRIX_THREAD, [MATRIX, MATRIX_THREAD], OTHER_MATRIX_BOT),
        ] {
            let scratch = scratch();
            let root = scratch.path();
            let engine = telling(&core(root, mode));
            assert_eq!(say(root, &engine, first, "first"), stored_once());
            for (at, chat) in same.into_iter().enumerate() {
                let again = say(root, &engine, chat, &format!("again-{at}"));
                assert_eq!(again, skipped(), "{mode} {first:?} {chat:?}");
            }
            let there = say(root, &engine, other, "other");
            assert_eq!(there, stored_once(), "{mode} {other:?}");
            assert_eq!(count(root), 2, "{mode} {first:?}");
        }
    }
}

/// At the highest threshold only the very same vector is near enough, and it still is.
#[test]
fn the_same_vector_is_found_at_a_threshold_of_one() {
    for (threshold, second) in [(1.0, skipped()), (1.01, stored_once())] {
        let scratch = scratch();
        let root = scratch.path();
        let engine = telling_from(&core(root, "shadow"), threshold);
        assert_eq!(say(root, &engine, GROUP, "first"), stored_once());
        assert_eq!(say(root, &engine, GROUP, "again"), second, "{threshold}");
    }
}

/// In `shadow` a card or a speaker nobody knows the chat of changes nothing under `semantic`: one card. With
/// `exact` such a card is never of the same chat, and costs one more card for a text that is said again.
#[test]
fn in_shadow_an_unknown_chat_makes_no_second_card() {
    let unproved = |root: &Path, run: &str| {
        let mut turn = said_by(root, DIRECT, run, "user", SAID);
        turn["principal"]["trust"] = json!("inferred");
        turn
    };
    for policy in POLICIES {
        let wider = policy == "semantic";
        let expected = || if wider { skipped() } else { stored_once() };
        // From before the columns, and written since for a chat that is not known.
        for own in [false, true] {
            let scratch = scratch();
            let root = scratch.path();
            let host = core(root, "shadow");
            follow(&host, policy);
            let engine = telling(&host);
            plant(root, &engine, own, |_| {});
            assert_eq!(say(root, &engine, GROUP, "known"), expected(), "{own}");
            assert_eq!(say(root, &engine, GROUP, "again"), skipped(), "{own}");
            let unknown = hear(&engine, unproved(root, "unknown"));
            assert_eq!(unknown, expected(), "{own}");
            assert_eq!(count(root), if wider { 1 } else { 3 }, "{own}");
        }
        let scratch = scratch();
        let root = scratch.path();
        let host = core(root, "shadow");
        follow(&host, policy);
        let engine = telling(&host);
        plant(root, &engine, true, |_| {});
        assert_eq!(hear(&engine, unproved(root, "unknown")), expected());
    }
}

/// In `active` whoever just said something finds it again, whatever card has the same text already. A
/// card the speaker cannot read is no reason to skip, and the answer does not tell that there is one.
#[test]
fn in_active_what_was_just_said_can_always_be_found() {
    let other = crate::context::harness_user_principal("somebody-else");
    type Edit = Box<dyn FnOnce(&mut MemoryRow)>;
    let cases: Vec<(&str, bool, bool, Edit)> = vec![
        // Old cards of the engine's own table are served everywhere, so one is enough.
        ("old", false, true, Box::new(|_| {})),
        ("unknown", true, false, Box::new(|_| {})),
        (
            "of another person",
            false,
            false,
            Box::new(move |row| {
                row.scope = "user".into();
                row.owner_user_id = other;
            }),
        ),
        (
            "expired",
            false,
            false,
            Box::new(|row| row.expires_at = 1_768_305_000_001_i64.into()),
        ),
    ];
    for (case, own, duplicate, edit) in cases {
        let scratch = scratch();
        let root = scratch.path();
        let host = core(root, "active");
        follow(&host, "semantic");
        let engine = telling(&host);
        plant(root, &engine, own, edit);
        let turn = said_by(root, GROUP, "run", "user", SAID);
        let expected = if duplicate { skipped() } else { stored_once() };
        assert_eq!(hear(&engine, turn.clone()), expected, "{case}");
        assert!(lists(&engine, &turn), "{case}");
        // Said again, it is there.
        assert_eq!(say(root, &engine, GROUP, "again"), skipped(), "{case}");
    }
}

/// A card that was forgotten and came back with a restored table is still forgotten for every reader, so
/// it stands for nothing that is said in other words.
#[test]
fn in_active_a_forgotten_card_that_came_back_is_no_duplicate() {
    const TURNED: &str = "The orchard gate, is painted in dark green!";
    for (mode, expected) in [("active", stored_once()), ("shadow", skipped())] {
        let scratch = scratch();
        let root = scratch.path();
        // The fixture's vectors know no likeness of texts, so every card is near enough here.
        let host = core(root, mode);
        follow(&host, "semantic");
        let engine = telling_from(&host, 0.2);
        assert_eq!(say(root, &engine, GROUP, "run"), stored_once());
        let id = rows(root, "agent").remove(0).id;
        let request = asks(root, GROUP, &json!({"id":id}));
        call(&engine, "engine.memory.forget", &request).unwrap();
        update(root, "status", "'active'");
        update(root, "epistemicStatus", "'observed'");
        let turn = said_by(root, GROUP, "again", "user", TURNED);
        assert_eq!(hear(&engine, turn), expected, "{mode}");
    }
}

/// Every table of the request is asked, as at a recall: beside a plugin's table an old card is held back,
/// so it stands for nothing there.
#[test]
fn in_active_an_old_card_beside_a_plugin_table_is_no_duplicate() {
    let scratch = scratch();
    let root = scratch.path();
    plugin_table(root, &PLUGIN);
    fs::create_dir_all(root.join("db/legacy")).unwrap();
    fs::rename(root.join("db/current/agent"), root.join("db/legacy/agent")).unwrap();
    let host = core(root, "active");
    let mut config = serde_json::to_value(host.config()).unwrap();
    config["namespaces"] = json!({"activeWriteNamespace":"current",
        "legacyReadOnlyNamespaces":["legacy"],"crossNamespaceRecall":true});
    host.set_config(serde_json::from_value(config).unwrap());
    let engine = telling(&host);
    plant(root, &engine, false, |_| {});
    let turn = said_by(root, GROUP, "run", "user", SAID);
    assert_eq!(hear(&engine, turn.clone()), stored_once());
    assert!(without_read_lock(|| lists(&engine, &turn)));
}

/// RS2-11a: a direct chat that reads a plugin's table finds only what was said in it, so a card nobody
/// knows the chat of is no reason there to drop what is said now. Elsewhere the card counts as before.
#[test]
fn what_is_said_beside_an_imported_card_can_be_recalled() {
    let scratch = scratch();
    let root = scratch.path();
    let vector = plugin_table(root, &PLUGIN);
    let path = root.join("db/current/agent");
    let host = core(root, "shadow");
    let mut config = serde_json::to_value(host.config()).unwrap();
    config["merging"]["policy"] = json!("semantic");
    config["recall"]["contextWeighting"] = json!({"recall":"imported"});
    host.set_config(serde_json::from_value(config).unwrap());
    let engine = telling(&host);
    let identity = engine.embedding().identities().remove(0);
    let said = [SAID.to_owned()];
    let kind = EmbedKind::Passage;
    let embedded = engine
        .embedding()
        .embed(&said, kind, &identity, &Cancel::never());
    let mut row = crate::capture::row_defaults::schema_defaults(embedded.unwrap().remove(0));
    assert_eq!(row.vector.len(), vector.len());
    row.id = uuid::Uuid::new_v4().to_string();
    row.text = SAID.into();
    row.stored_by = "agent".into();
    row.agent_id = "agent".into();
    let store = Store::open(&path, OpenMode::ReadWrite, None).unwrap();
    store.upsert(std::slice::from_ref(&row)).unwrap();
    drop(store);

    // A group cannot read the table yet, so nothing changes for it.
    assert_eq!(say(root, &engine, GROUP, "group"), skipped());
    assert_eq!(say(root, &engine, DIRECT, "direct"), stored_once());
    assert_eq!(say(root, &engine, DIRECT, "again"), skipped());
    imported_tests::record(&root.join("db"), &["current/agent".to_owned()]);
    let turn = DIRECT.turn(root, "ask", &Value::Null);
    let request = json!({"query":{"query":SAID,"principal":turn["principal"],"agent":turn["agent"]},
        "options":{"reranker":"off"}});
    let recalled = call(&engine, "engine.recall", &request)
        .unwrap()
        .to_string();
    assert_eq!(recalled.matches(SAID).count(), 1, "{recalled}");
    assert!(!recalled.contains(&row.id), "{recalled}");
}

/// RS2-12c: a card under a name for this bot is of this chat once a person has said so. Before that,
/// what is said again is stored, because recall would not find the card.
#[test]
fn what_an_assigned_name_said_is_not_stored_twice() {
    const BOT: Chat = Chat {
        account: "100001",
        id: "7001",
        key: "agent:agent:telegram:100001:direct:7001",
        ..DIRECT
    };
    for assigned in [false, true] {
        let scratch = scratch();
        let root = scratch.path();
        plugin_table(root, &PLUGIN);
        let host = core(root, "shadow");
        let mut config = serde_json::to_value(host.config()).unwrap();
        config["recall"]["contextWeighting"] = json!({"recall":"imported"});
        host.set_config(serde_json::from_value(config).unwrap());
        let engine = telling(&host);
        assert_eq!(say(root, &engine, BOT, "first"), stored_once());
        let card = rows(root, "agent").into_iter().find(|row| row.text == SAID);
        let key = "'agent:agent:telegram:old-name:direct:7001'";
        let table = root.join("db/current/agent");
        forecasts::sql(&table, &card.unwrap().id, &[("sessionKey", key)]);
        drop(engine);
        let engine = telling(&host);
        if assigned {
            let accounts = json!({"schemaVersion":1,"accounts":[{"channel":"telegram",
                "name":"old-name","botId":"100001","recordedAt":1}]});
            let path = root.join("db/control/chat-accounts.json");
            crate::store::state_file::StateFile::store(&path, &accounts).unwrap();
        }
        let expected = if assigned { skipped() } else { stored_once() };
        assert_eq!(say(root, &engine, BOT, "again"), expected, "{assigned}");
    }
}

/// The check cannot answer: the text is stored rather than lost.
#[test]
fn in_active_a_check_that_fails_loses_nothing() {
    for (mode, expected) in [("active", stored_once()), ("shadow", skipped())] {
        let scratch = scratch();
        let root = scratch.path();
        let engine = telling(&core(root, mode));
        assert_eq!(say(root, &engine, GROUP, "run"), stored_once());
        faults::make_unreadable(&root.join("db/current/agent"));
        assert_eq!(say(root, &engine, GROUP, "again"), expected, "{mode}");
    }
}

/// Everything below `root`, by path and content.
fn everything(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    let mut open = vec![root.to_path_buf()];
    while let Some(path) = open.pop() {
        if path.is_dir() {
            open.extend(fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
            found.push((path, Vec::new()));
        } else {
            let content = fs::read(&path).unwrap();
            found.push((path, content));
        }
    }
    found.sort();
    found
}

/// `propose` answers for a card this chat may not know of as for one that is not there, whether or not
/// the proposed text is the text of the card, and leaves as little behind: no file, no event, no report.
#[test]
fn a_proposal_for_a_withheld_card_is_one_for_a_missing_card() {
    for broken_verdicts in [false, true] {
        let scratch = scratch();
        let root = scratch.path();
        let host = core(root, "active");
        let engine = telling(&host);
        assert_eq!(say(root, &engine, GROUP, "run"), stored_once());
        let private = rows(root, "agent").remove(0).id;
        let copies =
            ["user", "workspace"].map(|target| share(root, &engine, GROUP, &private, target));
        if broken_verdicts {
            fs::create_dir_all(root.join("db/_sensitivity/verdicts.jsonl")).unwrap();
        }
        let missing = uuid::Uuid::new_v4().to_string();
        // Asked once before, so that nothing is opened or created for the first time below.
        let ask = |agent: &str, id: &str, text: &str| {
            let more = json!({"sharedId":id,"newText":text});
            let mut request = asks(root, DIRECT, &more);
            request["p"]["agentId"] = json!(agent);
            crate::recall::origin::reports::take();
            let answer = call(&engine, "engine.memory.propose", &request);
            (answer, crate::recall::origin::reports::take())
        };
        for agent in ["agent", "other"] {
            let _ = ask(agent, &missing, "Something else.");
            let before = everything(root);
            let events = host.events().len();
            let expected = ask(agent, &missing, SAID);
            let refused = expected.0.clone().unwrap_err();
            assert!(refused.contains("not-found"), "{refused}");
            for id in [&missing, &private, &copies[0], &copies[1]] {
                for text in ["Something else.", SAID] {
                    assert_eq!(ask(agent, id, text), expected, "{agent} {id} {text}");
                    assert_eq!(host.events().len(), events, "{agent} {id} {text}");
                    assert!(everything(root) == before, "{agent} {id} {text}: a file");
                }
            }
        }
    }
}

/// Where the card can be read, nothing changes: a proposal is filed, the text it has already is refused
/// as such, and so is the caller's own card.
#[test]
fn a_proposal_for_a_card_that_can_be_read_is_answered_as_before() {
    for (mode, chat) in [("shadow", DIRECT), ("active", GROUP)] {
        let scratch = scratch();
        let root = scratch.path();
        let engine = telling(&core(root, mode));
        assert_eq!(say(root, &engine, GROUP, "run"), stored_once());
        let private = rows(root, "agent").remove(0).id;
        let copy = share(root, &engine, GROUP, &private, "user");
        let ask = |agent: &str, id: &str, text: &str| {
            let mut request = asks(root, chat, &json!({"sharedId":id,"newText":text}));
            request["p"]["agentId"] = json!(agent);
            call(&engine, "engine.memory.propose", &request)
        };
        for (agent, id, text) in [
            ("other", &copy, SAID),
            ("agent", &private, "Something else."),
            ("agent", &copy, "Something else."),
        ] {
            let refused = ask(agent, id, text).unwrap_err();
            assert!(refused.contains("invalid-input"), "{mode}: {refused}");
        }
        assert!(ask("other", &copy, "Something else.").is_ok(), "{mode}");
        let pending = ask("other", &copy, "Something else.").unwrap_err();
        assert!(pending.contains("conflict"), "{mode}: {pending}");
    }
}

/// Of two cards with nearly the same text the one of the asking chat stays, also where the other one was
/// found first. In `shadow` the first one stays, as before.
#[test]
fn recall_keeps_the_card_of_this_chat_of_two_that_say_the_same() {
    for (mode, own) in [("active", true), ("shadow", false)] {
        let scratch = scratch();
        let root = scratch.path();
        let host = core(root, mode);
        let mut config = serde_json::to_value(host.config()).unwrap();
        config["recall"]["dedup"] = json!(true);
        host.set_config(serde_json::from_value(config).unwrap());
        let engine = telling(&host);
        // The other chat has exactly what is asked for, this one a word more.
        let longer = format!("{SAID} Really.");
        assert_eq!(say(root, &engine, GROUP, "there"), stored_once());
        let here = said_by(root, DIRECT, "here", "user", &longer);
        assert_eq!(hear(&engine, here), stored_once());
        // A model has judged the card of the group, so it may leave its chat.
        update(root, "sensitivitySource", "'llm'");
        let turn = DIRECT.turn(root, "ask", &Value::Null);
        let asked = json!({"query":{"query":SAID,"principal":turn["principal"],"agent":turn["agent"]},
            "options":{"reranker":"off"}});
        let recalled = call(&engine, "engine.recall", &asked).unwrap();
        let ids = |text: &str| {
            let rows = rows(root, "agent");
            rows.iter().find(|row| row.text == text).unwrap().id.clone()
        };
        let served = |text: &str| recalled.to_string().contains(&ids(text));
        assert_eq!(
            (served(&longer), served(SAID)),
            (own, !own),
            "{mode}: {recalled}"
        );
    }
}
