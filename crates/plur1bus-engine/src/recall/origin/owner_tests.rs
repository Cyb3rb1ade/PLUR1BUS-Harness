//! RS2-5: what proves that a chat is the one of the agent's owner, and which cards that is good for.
use super::{
    chat::RequestChat, owner::OwnerDirect, relation::relation, stamp_tests::Asked, Relation,
    RowOrigin,
};
use crate::{
    context::{harness_user_principal, principal_key, RequestContext, RouteVocabulary},
    contract::testing::FakeHost,
};
use serde_json::{json, Value};
use std::cell::Cell;

const BUZZ: &str = "a0b1c2d3e4f5a0b1c2d3e4f5a0b1c2d3e4f5a0b1c2d3e4f5a0b1c2d3e4f5a0b1";
const UUID: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";
const OWN: Asked = ("telegram", "4711", "42", "direct");

fn owner() -> String {
    harness_user_principal("ann")
}

/// A request from this chat, with `changes` to what the host says about it.
fn request((channel, account, id, kind): Asked, changes: &Value) -> RequestContext {
    let host = FakeHost::new(
        "/nowhere".into(),
        serde_json::from_value(json!({})).unwrap(),
    );
    let vocabulary = RouteVocabulary::seeded();
    for name in ["cli", "matrix", "signal", "email", "loopback", "buzz"] {
        vocabulary.register(name).unwrap();
    }
    let mut principal = json!({"agentId":"main","workspace":"workspace:v1:fixture","user":owner(),
        "channel":channel,"accountId":account,"chat":{"id":id,"kind":kind},"trust":"proved"});
    let mut agent = json!({"origin":"user","background":false});
    for (name, value) in changes.as_object().unwrap() {
        let place = if agent.get(name).is_some() {
            &mut agent
        } else {
            &mut principal
        };
        place[name] = value.clone();
    }
    RequestContext::build_with(
        &serde_json::from_value(principal).unwrap(),
        &serde_json::from_value(agent).unwrap(),
        &host,
        &vocabulary,
    )
    .unwrap()
}

/// The proof the host's answer gives this request, and whether the host was asked at all.
fn ask(request: &RequestContext, answer: Option<String>) -> (Option<OwnerDirect>, bool) {
    let asked = Cell::new(false);
    let proof = OwnerDirect::ask(request, &RequestChat::from_request(request), || {
        asked.set(true);
        answer
    });
    (proof, asked.get())
}

/// One thing at a time is missing.
#[test]
fn every_part_of_the_proof_is_needed() {
    let (proof, asked) = ask(&request(OWN, &json!({})), Some(owner()));
    assert!(proof.is_some() && asked);
    for changes in [
        json!({"trust":"inferred"}),
        json!({"background":true}),
        json!({"origin":"cron"}),
        json!({"origin":"system"}),
        json!({"user":format!("user:v1:{}", "ab".repeat(32))}),
        json!({"chat":{"id":"42","kind":"group"}}),
        json!({"chat":{"id":"42","kind":"channel"}}),
        json!({"chat":{"id":"-42","kind":"direct"}}),
        json!({"chat":{"id":"","kind":"direct"}}),
        json!({"channel":"no-such-channel"}),
    ] {
        let (proof, asked) = ask(&request(OWN, &changes), Some(owner()));
        assert!(proof.is_none(), "{changes}");
        assert!(!asked, "nobody has to answer: {changes}");
    }
    // The host names nobody, somebody else, or the same person as an engine before it called them.
    for answer in [
        None,
        Some(harness_user_principal("ben")),
        Some(principal_key("telegram", "4711", "42")),
        Some(String::new()),
    ] {
        let (proof, asked) = ask(&request(OWN, &json!({})), answer.clone());
        assert!(proof.is_none() && asked, "{answer:?}");
    }
    // Another agent has another owner, whom the host names for that agent alone.
    let ben = request(OWN, &json!({"user":harness_user_principal("ben")}));
    assert!(ask(&ben, Some(owner())).0.is_none());
}

/// A name, a placeholder, the id of a group, a room or another channel names no person. The first of these
/// are entries that are found in lists of owners.
#[test]
fn only_the_id_of_a_person_names_who_a_chat_is_with() {
    for (channel, account, id, names) in [
        ("telegram", "4711", "42", true),
        // A thread of that chat.
        ("telegram", "4711", "42:7", true),
        ("telegram", "4711", "@alice", false),
        ("telegram", "4711", "alice", false),
        ("telegram", "4711", "*", false),
        ("telegram", "4711", "accessGroup:operators", false),
        ("telegram", "4711", "-100123", false),
        ("telegram", "4711", "telegram:42", false),
        ("telegram", "4711", "tg:42", false),
        ("telegram", "4711", "0", false),
        ("telegram", "4711", "042", false),
        ("telegram", "4711", "123456789012345678901", false),
        ("signal", "+491", "+4915112345", true),
        ("signal", "+491", UUID, true),
        ("signal", "+491", "4915112345", false),
        ("signal", "+491", "+", false),
        ("signal", "+491", "+0", false),
        ("signal", "+491", "Z3JvdXA=", false),
        ("signal", "+491", "alice", false),
        ("buzz", BUZZ, BUZZ, true),
        ("buzz", BUZZ, "npub1abc", false),
        ("buzz", BUZZ, "alice", false),
        // The adapter names the conversation, the room or the thread, not the person.
        ("discord", "42", "112233445566778899", false),
        ("discord", "42", "alice#0555", false),
        ("slack", "u0bot", "D0123ABCD", false),
        ("slack", "u0bot", "U0123ABCD", false),
        ("matrix", "@bot:example.org", "!garden:example.org", false),
        ("matrix", "@bot:example.org", "@alice:example.org", false),
        ("email", "bot@example.org", "t-0aff", false),
        ("email", "bot@example.org", "alice@example.org", false),
        // The terminal is the main session of the host.
        ("cli", "machine", "cli:ann", false),
        ("cli", "machine", "42", false),
        ("loopback", "one", "42", false),
    ] {
        let request = request((channel, account, id, "direct"), &json!({}));
        let (proof, asked) = ask(&request, Some(owner()));
        assert_eq!(proof.is_some(), names, "{channel} {id}");
        assert_eq!(asked, names, "{channel} {id}");
        // The same id in a group names nobody either.
        let group = json!({"chat":{"id":id,"kind":"group"}});
        let request = self::request((channel, account, id, "direct"), &group);
        assert!(ask(&request, Some(owner())).0.is_none(), "{channel} {id}");
    }
}

/// The proof is good for a card that names no chat, was there before the takeover and names nobody else, and
/// for nothing more. It counts in the chat it was made for.
#[test]
fn a_proof_reaches_only_a_card_from_before_session_keys() {
    let own = request(OWN, &json!({}));
    let chat = RequestChat::from_request(&own);
    let proof = OwnerDirect::ask(&own, &chat, || Some(owner())).unwrap();
    let legacy =
        |key: &str, origin: &str, person: &str| RowOrigin::new(key, origin).before_takeover(person);
    let names = |person: &str| relation(&legacy("", "dm", person), &chat, Some(&proof));
    for person in ["", &owner()] {
        assert_eq!(names(person), Relation::SameChat, "{person}");
    }
    for person in [
        &harness_user_principal("ben"),
        &principal_key("telegram", "4711", "43"),
        "ann",
    ] {
        assert_eq!(names(person), Relation::Unknown, "{person}");
    }
    let rel = |row: &RowOrigin| relation(row, &chat, Some(&proof));
    // Nothing proves that it is so old: the Harness once stored cards of groups like that.
    assert_eq!(rel(&RowOrigin::new("", "dm")), Relation::Unknown);
    assert_eq!(rel(&legacy("", "", "")), Relation::Unknown);
    assert_eq!(rel(&legacy("", "group", "")), Relation::GroupInDirect);
    assert_eq!(rel(&legacy("", "dream", "")), Relation::Unknown);
    assert_eq!(rel(&legacy("agent:main:main", "dm", "")), Relation::Unknown);
    let other = "agent:main:telegram:4711:direct:43";
    assert_eq!(rel(&legacy(other, "dm", "")), Relation::ForeignDirect);
    // Another chat of the same person, with the same proof in hand.
    for (elsewhere, expected) in [
        (("telegram", "4712", "42", "direct"), Relation::Unknown),
        (
            ("telegram", "4711", "-42", "group"),
            Relation::ForeignDirect,
        ),
        (("cli", "machine", "cli:ann", "direct"), Relation::Unknown),
    ] {
        let there = RequestChat::from_request(&request(elsewhere, &json!({})));
        let row = legacy("", "dm", "");
        assert_eq!(
            relation(&row, &there, Some(&proof)),
            expected,
            "{elsewhere:?}"
        );
        assert_eq!(relation(&row, &there, None), expected, "{elsewhere:?}");
    }
}
