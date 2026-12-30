//! A1, Ü98, Ü103: what the answer to a forget says is left of the message, `message:<id>` for all of it,
//! and commands in a workspace that is switched off. Every case is a real capture and goes through the
//! methods of the process.
use super::handover::{asks, call, core, files_under, id_of, share};
use super::*;
use crate::{
    ops::workspace_policy::PolicyStore,
    store::{
        lance::chat_evidence::faults, origin_stamp::OriginStamp, tombstone::TombstoneRegistry,
    },
};
use std::path::PathBuf;

/// Longer than a card quotes, and stored as a whole and in five pieces.
const PIECES: [&str; 5] = [
    "The orchard gate is painted in dark green.",
    "The key for the shed hangs behind the rain barrel.",
    "The bees moved into the third hive in early spring.",
    "The well needs a new rope before the summer.",
    "The long ladder stands in the old stable.",
];
const MISSING: &str = "00000000-0000-4000-8000-000000000777";
const OFF: &str = "workspace-policy-disabled";
/// Another direct chat of the same person.
const ELSEWHERE: Chat = Chat {
    id: "Beta",
    key: "agent:agent:telegram:bot:direct:beta",
    ..DIRECT
};

struct Case {
    scratch: tempfile::TempDir,
    engine: ProcessEngine,
}
impl Case {
    fn new(weighting: &Value) -> Self {
        let scratch = scratch();
        let host = core(scratch.path(), "shadow");
        let mut config = serde_json::to_value(host.config()).unwrap();
        config["recall"]["contextWeighting"] = weighting.clone();
        config["neo"] = json!({"enabled":true,"embeddingDrain":{"enabled":false}});
        host.set_config(serde_json::from_value(config).unwrap());
        let engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
        Self { scratch, engine }
    }
    fn root(&self) -> &Path {
        self.scratch.path()
    }
    /// Say one message and return the ID of the card that holds all of it.
    fn say(&self, chat: Chat, run: &str, text: &str) -> String {
        let turn = chat.turn(self.root(), run, &json!([{"role":"user","content":text}]));
        capture(&self.engine, serde_json::from_value(turn).unwrap());
        id_of(self.root(), text)
    }
    fn story(&self, chat: Chat) -> String {
        self.say(chat, "run-story", &PIECES.join("\n\n"))
    }
    fn piece(&self, at: usize) -> String {
        id_of(self.root(), PIECES[at])
    }
    fn ask(&self, chat: Chat, method: &str, more: &Value) -> Result<Value, String> {
        let method = format!("engine.memory.{method}");
        call(&self.engine, &method, &asks(self.root(), chat, more))
    }
    fn forget(&self, chat: Chat, id: &str) -> Value {
        let done = self.ask(chat, "forget", &json!({"id":id})).unwrap();
        let said = done.to_string();
        assert!(PIECES.iter().all(|text| !said.contains(text)), "{said}");
        done
    }
    fn list(&self, chat: Chat, topic: &str) -> Result<Value, String> {
        self.ask(chat, "list", &json!({"q":{"topic":topic,"limit":50}}))
    }
    fn live(&self) -> Vec<String> {
        let mut live = rows(self.root(), "agent");
        live.retain(|row| row.status == "active");
        let mut live: Vec<_> = live.into_iter().map(|row| row.id).collect();
        live.sort();
        live
    }
    /// Every file below the root with its bytes.
    fn everything(&self) -> Vec<(PathBuf, Vec<u8>)> {
        let mut files = Vec::new();
        files_under(self.root(), &mut files);
        files.sort();
        let read = |path: PathBuf| {
            let bytes = fs::read(&path).unwrap();
            (path, bytes)
        };
        files.into_iter().map(read).collect()
    }
    fn table(&self) -> Store {
        let table = self.root().join("db/current/agent");
        Store::open(&table, OpenMode::ReadWrite, None).unwrap()
    }
}
fn shadow() -> Case {
    Case::new(&json!({"mode":"shadow"}))
}
fn active() -> Case {
    Case::new(&json!({"mode":"active"}))
}
/// The IDs of these entries, sorted.
fn ids(entries: &Value) -> Vec<String> {
    let entries = entries.as_array().into_iter().flatten();
    let mut ids: Vec<_> = entries
        .map(|entry| entry["id"].as_str().or(entry.as_str()).unwrap().to_owned())
        .collect();
    ids.sort();
    ids
}
fn of_kind(remains: &Value, kind: &str) -> Vec<String> {
    let mut cards = remains["cards"].as_array().cloned().unwrap_or_default();
    cards.retain(|card| card["kind"] == kind);
    ids(&cards.into())
}

/// Forgetting a piece says that the whole and the other pieces are still there. Nothing but the piece
/// has changed.
#[test]
fn a_forgotten_piece_names_the_whole_and_the_other_pieces() {
    let case = shadow();
    let whole = case.story(DIRECT);
    let other = case.say(DIRECT, "run-other", "The gate squeaks when it rains.");
    let piece = case.piece(1);
    let before = case.live();
    assert_eq!(before.len(), 7);
    let done = case.forget(DIRECT, &piece);
    let remains = &done["remains"];
    assert_eq!(of_kind(remains, "whole"), [whole.clone()]);
    assert_eq!(of_kind(remains, "part").len(), 4, "{remains}");
    let mut left = case.live();
    assert_eq!(left.len(), 6);
    left.retain(|id| *id != other);
    assert_eq!(ids(&remains["cards"]), left);
    let fields: Vec<_> = remains.as_object().unwrap().keys().collect();
    assert_eq!(fields, ["cards"], "{remains}");
    assert_eq!(done["id"], json!(piece));
    assert!(done.get("alsoForgotten").is_none());
    // Asked again, the answer is the same but for the deletion.
    let again = case.forget(DIRECT, &piece);
    assert_eq!(again["alreadyForgotten"], true);
    assert_eq!(ids(&again["remains"]["cards"]), left);
}

/// A card that is its whole message leaves nothing behind.
#[test]
fn a_card_that_was_the_whole_message_leaves_nothing() {
    let case = shadow();
    case.story(DIRECT);
    let single = case.say(DIRECT, "run-other", "The gate squeaks when it rains.");
    let done = case.forget(DIRECT, &single);
    assert!(done.get("remains").is_none(), "{done}");
}

/// `message:<id>` takes every card of the message, from whichever of them it is named, each with its own
/// tombstone. Another message of the same run stays, and so does the rest of the table.
#[test]
fn the_whole_message_can_be_forgotten_from_any_of_its_cards() {
    for from in ["whole", "piece"] {
        let case = shadow();
        let reply = "I noted that the gate is green and where the key hangs.";
        let said = json!([{"role":"user","content":PIECES.join("\n\n")},
            {"role":"assistant","content":reply}]);
        let turn = DIRECT.turn(case.root(), "run-story", &said);
        capture(&case.engine, serde_json::from_value(turn).unwrap());
        let whole = id_of(case.root(), &PIECES.join("\n\n"));
        let mut message = case.live();
        let reply = id_of(case.root(), reply);
        message.retain(|id| *id != reply);
        assert_eq!(message.len(), 6);
        let named = if from == "whole" {
            whole
        } else {
            case.piece(3)
        };
        let done = case.forget(DIRECT, &format!("message:{named}"));
        assert_eq!(done["id"], json!(named), "{from}");
        assert_eq!(done["alreadyForgotten"], false);
        assert!(done.get("remains").is_none(), "{done}");
        let mut gone = ids(&done["alsoForgotten"]);
        gone.push(named.clone());
        gone.sort();
        assert_eq!(gone, message, "{from}");
        assert_eq!(case.live(), [reply]);
        let registry = TombstoneRegistry::new(&case.root().join("db"), "agent").unwrap();
        for id in &message {
            assert!(registry.hides(id).unwrap(), "{from}");
        }
        let again = case.forget(DIRECT, &format!("message:{named}"));
        assert_eq!(again["alreadyForgotten"], true);
        assert_eq!(again["alsoForgotten"], json!([]));
    }
}

/// What the switch takes can be looked at first, and afterwards what is left of it.
#[test]
fn a_list_shows_the_cards_of_one_message() {
    let case = shadow();
    let whole = case.story(DIRECT);
    case.say(DIRECT, "run-other", "The gate squeaks when it rains.");
    let copy = share(case.root(), &case.engine, DIRECT, &whole, "user");
    let piece = case.piece(2);
    let list = case.list(DIRECT, &format!("message:{piece}")).unwrap();
    let items = list["items"].as_array().unwrap();
    assert_eq!(items.len(), 7);
    assert_eq!(items[0]["id"], json!(whole));
    assert_eq!(items[6]["id"], json!(copy));
    assert_eq!(items[6]["sourceId"], json!(whole));
    for (at, item) in items.iter().enumerate() {
        assert!(item.get("score").is_none(), "{item}");
        assert_eq!(item.get("sharedBy").is_some(), at == 6, "{item}");
        assert_eq!(item.get("sourceId").is_some(), at == 6, "{item}");
    }
    assert_eq!(list["truncated"], false);
    case.forget(DIRECT, &piece);
    let left = case.list(DIRECT, &format!("message:{piece}")).unwrap();
    let mut expected = items.clone();
    expected.retain(|item| item["id"] != json!(piece));
    assert_eq!(left["items"], json!(expected));
    let query = json!({"q":{"topic":format!("message:{whole}"),"limit":2}});
    let two = case.ask(DIRECT, "list", &query).unwrap();
    assert_eq!(two["items"].as_array().unwrap().len(), 2);
    assert_eq!(two["truncated"], true);
}

/// Whoever may not see the card learns nothing about its message, and nothing is changed.
#[test]
fn a_message_of_another_chat_is_not_there() {
    let case = active();
    let whole = case.story(DIRECT);
    for chat in [GROUP, ELSEWHERE, TERMINAL] {
        let before = case.everything();
        for how in ["list", "forget"] {
            let ask = |id: &str| match how {
                "list" => case.list(chat, &format!("message:{id}")),
                _ => case.ask(chat, "forget", &json!({"id":format!("message:{id}")})),
            };
            let missing = ask(MISSING).unwrap_err();
            assert!(missing.contains("not-found"), "{missing}");
            assert_eq!(ask(&whole).unwrap_err(), missing, "{how} {chat:?}");
            assert_eq!(ask(&case.piece(0)).unwrap_err(), missing, "{how} {chat:?}");
        }
        assert!(case.everything() == before, "{chat:?}");
    }
    assert_eq!(case.live().len(), 6);
    for id in ["message:", "message:x", "message", "Message:"] {
        let refused = case.ask(DIRECT, "forget", &json!({"id":id})).unwrap_err();
        assert!(refused.contains("invalid-input"), "{id}: {refused}");
    }
}

/// Another person of the same agent is told as little, without any origin check, and a card of theirs that
/// says the same is no card of this message.
#[test]
fn a_message_of_another_person_is_not_there() {
    let case = shadow();
    let whole = case.story(DIRECT);
    let theirs = |id: &str, method: &str| {
        let more = match method {
            "list" => json!({"q":{"topic":format!("message:{id}")}}),
            _ => json!({"id":format!("message:{id}")}),
        };
        let mut request = asks(case.root(), DIRECT, &more);
        request["p"] = user_turn_value(case.root(), "owner-b", "ask")["principal"].clone();
        call(&case.engine, &format!("engine.memory.{method}"), &request)
    };
    let before = case.everything();
    for method in ["list", "forget"] {
        let missing = theirs(MISSING, method).unwrap_err();
        assert!(missing.contains("not-found"), "{missing}");
        assert_eq!(theirs(&whole, method).unwrap_err(), missing, "{method}");
    }
    assert!(case.everything() == before);
    let mine = case.live();
    let mut same = user_turn_value(case.root(), "owner-b", "run-story");
    same["messages"] = json!([{"role":"user","content":PIECES.join("\n\n")}]);
    capture(&case.engine, serde_json::from_value(same).unwrap());
    assert_eq!(case.live().len(), 12);
    let done = case.forget(DIRECT, &format!("message:{whole}"));
    assert_eq!(done["alsoForgotten"].as_array().unwrap().len(), 5);
    let left = case.live();
    assert_eq!(left.len(), 6);
    assert!(left.iter().all(|id| !mine.contains(id)));
}

/// A card of the message that the origin check holds back is counted, and stays.
#[test]
fn a_card_that_is_held_back_is_only_counted() {
    let case = active();
    let whole = case.story(DIRECT);
    let piece = case.piece(4);
    let store = case.table();
    let row = store.get(&piece).unwrap().unwrap();
    let elsewhere = OriginStamp {
        session_key: ELSEWHERE.key.into(),
        ..OriginStamp::default()
    };
    store.upsert_stamped(&row, &elsewhere).unwrap();
    drop(store);
    let list = case.list(DIRECT, &format!("message:{whole}")).unwrap();
    assert_eq!(list["items"].as_array().unwrap().len(), 5);
    assert_eq!(list["withheld"], 1);
    let done = case.forget(DIRECT, &format!("message:{whole}"));
    assert_eq!(done["remains"], json!({"withheld":1}));
    assert_eq!(done["alsoForgotten"].as_array().unwrap().len(), 4);
    assert_eq!(case.live(), [piece]);
}

/// A search says how many cards of other chats it found, and nothing more about them.
#[test]
fn a_search_counts_what_it_holds_back() {
    for (case, held) in [(shadow(), None), (active(), Some(6))] {
        case.story(DIRECT);
        let own = "The gate squeaks when it rains.";
        case.say(GROUP, "run-other", own);
        for query in [json!({"topic":"gate"}), json!({"since":0})] {
            let list = case.ask(GROUP, "list", &json!({"q":query})).unwrap();
            assert_eq!(list.get("withheld").and_then(Value::as_u64), held, "{list}");
            let items = list["items"].as_array().unwrap();
            assert_eq!(items.len(), if held.is_some() { 1 } else { 7 });
            assert!(items.iter().any(|item| item["text"] == own));
        }
    }
}

/// A shared copy of an earlier version goes on being read when the card was corrected and forgotten. The
/// answer names it, and its ID takes it back.
#[test]
fn a_copy_of_an_earlier_version_is_named() {
    for target in ["user", "workspace"] {
        let case = shadow();
        let card = case.say(DIRECT, "run-one", PIECES[0]);
        let copy = share(case.root(), &case.engine, DIRECT, &card, target);
        let more = json!({"id":card,"newText":"The orchard gate is painted in light blue."});
        let newer = case.ask(DIRECT, "correct", &more).unwrap();
        let newer = newer["id"].as_str().unwrap();
        let done = case.forget(DIRECT, newer);
        let left = json!({"copies":[{"id":copy,"scope":target}]});
        assert_eq!(done["remains"], left, "{target}");
        assert!(case.ask(DIRECT, "show", &json!({"id":copy})).is_ok());
        let back = case.forget(DIRECT, &copy);
        assert!(back.get("remains").is_none(), "{back}");
        assert!(case.ask(DIRECT, "show", &json!({"id":copy})).is_err());
        let again = case.forget(DIRECT, newer);
        assert!(again.get("remains").is_none(), "{again}");
    }
}

/// The copy of the whole is named with the piece as well: it holds the piece.
#[test]
fn a_copy_of_the_whole_is_named_with_a_piece() {
    let case = shadow();
    let whole = case.story(DIRECT);
    let copy = share(case.root(), &case.engine, DIRECT, &whole, "user");
    let done = case.forget(DIRECT, &case.piece(0));
    assert_eq!(
        done["remains"]["copies"],
        json!([{"id":copy,"scope":"user"}])
    );
    // It is not one of the cards that go with the message, and `message:` of a copy means nothing.
    let before = case.everything();
    let refused = case.ask(DIRECT, "forget", &json!({"id":format!("message:{copy}")}));
    assert!(refused.unwrap_err().contains("not-found"));
    assert!(case.everything() == before);
}

/// Whoever takes a copy back is told that the card it was made from is still there, in its newest version.
#[test]
fn a_copy_that_is_taken_back_names_its_card() {
    let case = shadow();
    let whole = case.story(DIRECT);
    let copy = share(case.root(), &case.engine, DIRECT, &whole, "user");
    let other = share(case.root(), &case.engine, DIRECT, &whole, "workspace");
    let more = json!({"id":whole,"newText":"The orchard gate is painted in light blue."});
    let newer = case.ask(DIRECT, "correct", &more).unwrap()["id"].clone();
    let done = case.forget(DIRECT, &copy);
    let left = json!({"cards":[{"id":newer,"kind":"original"}],
        "copies":[{"id":other,"scope":"workspace"}]});
    assert_eq!(done["remains"], left);
}

/// A medium that came with the message is named by the ID in its marker.
#[test]
fn the_media_of_the_message_are_named() {
    let case = shadow();
    let text = "The gate squeaks when it rains.";
    let marked = format!("<!-- media-output-id: 0a1b2c3d-4e5f -->\n{text}");
    let turn = DIRECT.turn(
        case.root(),
        "run",
        &json!([{"role":"user","content":marked}]),
    );
    capture(&case.engine, serde_json::from_value(turn).unwrap());
    case.say(DIRECT, "run-other", PIECES[0]);
    let done = case.forget(DIRECT, &id_of(case.root(), text));
    assert_eq!(done["remains"], json!({"media":["0a1b2c3d-4e5f"]}));
    let done = case.forget(DIRECT, &case.piece(0));
    assert!(done.get("remains").is_none(), "{done}");
}

/// The deletion stands when nobody can say what is left, and the answer says that.
#[test]
fn what_cannot_be_looked_up_is_said() {
    let case = shadow();
    case.story(DIRECT);
    let piece = case.piece(0);
    faults::make_unreadable(&case.root().join("db/current/agent"));
    let done = case.forget(DIRECT, &piece);
    assert_eq!(done["remains"], json!({"unchecked":true}));
    let gone = rows(case.root(), "agent");
    let gone = gone.iter().find(|row| row.id == piece).unwrap();
    assert_eq!(gone.status, "deleted");
    // Where all of it was asked for, the rest is not left over in silence.
    let refused = case.ask(DIRECT, "forget", &json!({"id":format!("message:{piece}")}));
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(case.live().len(), 5);
}

/// In a workspace that is switched off a person's commands read nothing and change nothing. The counts
/// are still there, and the switch turns everything on again.
#[test]
fn commands_do_nothing_in_a_workspace_that_is_switched_off() {
    let case = shadow();
    let whole = case.story(DIRECT);
    let copy = share(case.root(), &case.engine, DIRECT, &whole, "user");
    let turn: TurnRecord =
        serde_json::from_value(DIRECT.turn(case.root(), "ask", &Value::Null)).unwrap();
    let host = core(case.root(), "shadow");
    let context = crate::context::RequestContext::build(&turn.principal, &turn.agent, &*host);
    let mut switch = context.unwrap().policy_identity();
    switch["actorId"] = "system".into();
    let policy = PolicyStore::new(&case.root().join("db")).unwrap();
    let mut turn_to = |enabled: bool, revision: u64| {
        switch["enabled"] = enabled.into();
        switch["expectedRevision"] = revision.into();
        policy.set(&switch, 10_000).unwrap();
    };
    turn_to(false, 0);
    let before = case.everything();
    let new = "The orchard gate is painted in light blue.";
    for (method, more) in [
        ("list", json!({"q":{"topic":"gate"}})),
        ("list", json!({"q":{"since":0}})),
        ("list", json!({"q":{"topic":format!("message:{whole}")}})),
        ("show", json!({"id":whole})),
        ("show", json!({"id":MISSING})),
        ("stats", json!({})),
        ("forget", json!({"id":whole})),
        ("forget", json!({"id":copy})),
        ("forget", json!({"id":format!("message:{whole}")})),
        ("correct", json!({"id":whole,"newText":new})),
        ("share", json!({"id":whole,"target":"workspace"})),
        ("propose", json!({"sharedId":copy,"newText":new})),
        ("proposals.list", json!({"q":{}})),
        ("proposals.accept", json!({"proposalId":MISSING})),
        ("proposals.reject", json!({"proposalId":MISSING})),
    ] {
        let refused = case.ask(DIRECT, method, &more).unwrap_err();
        assert!(refused.contains("E_NOT_AVAILABLE"), "{method}: {refused}");
        assert!(refused.contains(OFF), "{method}: {refused}");
    }
    assert!(case.everything() == before);
    let state = case.ask(DIRECT, "state", &json!({})).unwrap();
    assert_eq!(state["cards"]["agentPrivate"], 6);
    turn_to(true, 1);
    assert!(case.ask(DIRECT, "show", &json!({"id":whole})).is_ok());
    let list = case.ask(DIRECT, "list", &json!({"q":{"topic":"gate"}}));
    assert!(!list.unwrap()["items"].as_array().unwrap().is_empty());
}

/// A policy nobody can read is no permission.
#[test]
fn commands_do_nothing_where_the_switch_cannot_be_read() {
    let case = shadow();
    let whole = case.story(DIRECT);
    let path = case.root().join("db/control/workspace-policy.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "{").unwrap();
    for (method, more) in [
        ("list", json!({"q":{"topic":"gate"}})),
        ("show", json!({"id":whole})),
        ("forget", json!({"id":whole})),
    ] {
        let refused = case.ask(DIRECT, method, &more).unwrap_err();
        assert!(refused.contains("storage"), "{method}: {refused}");
    }
    assert_eq!(case.live().len(), 6);
}
