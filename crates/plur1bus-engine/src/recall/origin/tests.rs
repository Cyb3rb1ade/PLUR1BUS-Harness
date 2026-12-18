use super::*;
use serde_json::{json, Value};

fn fixtures() -> Value {
    serde_json::from_str(include_str!(
        "../../../tests/fixtures/recall/chat-origin.json"
    ))
    .unwrap()
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn kind_name(kind: ChatKind) -> &'static str {
    match kind {
        ChatKind::Direct => "direct",
        ChatKind::Group => "group",
        ChatKind::Channel => "channel",
        ChatKind::Unknown => "unknown",
    }
}

fn chat(session_key: &str) -> ChatKey {
    ChatKey::from_session_key(session_key)
}

fn rel(session_key: &str, origin: &str, request: &str) -> Relation {
    relation(&RowOrigin::new(session_key, origin), &chat(request), false)
}

const DIRECT: &str = "agent:main:telegram:default:direct:alpha";
const GROUP: &str = "agent:main:telegram:default:group:garden";
const CHANNEL: &str = "agent:main:telegram:default:channel:garden";

// R1: the chat key of a session key.

#[test]
fn session_keys_match_the_recorded_plugin_vectors() {
    let f = fixtures();
    let cases = f["keys"].as_array().unwrap();
    assert_eq!(cases.len(), 19);
    for case in cases {
        let got = chat(s(&case["sessionKey"]));
        assert_eq!(got.as_str(), s(&case["chatKey"]), "{case}");
        assert_eq!(kind_name(got.kind()), s(&case["kind"]), "{case}");
    }
}

#[test]
fn a_thread_or_a_forum_topic_never_splits_a_chat() {
    for (key, expected) in [
        ("p:a:direct:7:thread:7:64934", "p:a:direct:7"),
        ("p:a:direct:7:topic:9", "p:a:direct:7"),
        ("p:group:g:thread:t1", "p:group:g"),
        ("p:group:g:topic:t1", "p:group:g"),
        ("p:group:g:topic:t1:thread:t2", "p:group:g"),
        ("p:group:g:thread:t1:topic:t2", "p:group:g"),
        ("p:channel:c:thread:x:thread:y", "p:channel:c:thread:x"),
    ] {
        assert_eq!(chat(key).as_str(), expected, "{key}");
    }
    // The chat itself and each of its threads are one chat.
    for relation_to_chat in ["p:group:g", "p:group:g:thread:t1", "p:group:g:topic:t2"] {
        assert_eq!(
            rel(relation_to_chat, "group", "p:group:g:thread:other"),
            Relation::SameChat,
            "{relation_to_chat}"
        );
    }
    // A topic with a further colon is not a topic suffix: it names another peer.
    assert_ne!(chat("p:group:g:topic:a:b"), chat("p:group:g"));
    assert_eq!(
        rel("p:group:g:topic:a:b", "group", "p:group:g"),
        Relation::OtherGroup
    );
}

#[test]
fn direct_chats_belong_to_a_bot_account_and_groups_span_accounts() {
    let one = "agent:main:telegram:one:direct:alpha";
    let two = "agent:main:telegram:two:direct:alpha";
    assert_eq!(chat(one).as_str(), "telegram:one:direct:alpha");
    assert_ne!(chat(one), chat(two));
    assert_eq!(rel(one, "dm", two), Relation::ForeignDirect);
    assert_eq!(rel(one, "dm", one), Relation::SameChat);
    let g_one = "agent:main:telegram:one:group:garden";
    let g_two = "agent:other:telegram:two:group:garden";
    assert_eq!(chat(g_one), chat(g_two));
    assert_eq!(rel(g_one, "group", g_two), Relation::SameChat);
    // A key without an account names the empty account, not every account.
    assert_eq!(chat("telegram:dm:alpha").as_str(), "telegram::direct:alpha");
    assert_eq!(rel("telegram:dm:alpha", "dm", one), Relation::ForeignDirect);
}

#[test]
fn dm_means_direct_and_only_the_exact_kind_words_count() {
    assert_eq!(chat("p:a:dm:x"), chat("p:a:direct:x"));
    assert_eq!(chat("p:a:dm:x").kind(), ChatKind::Direct);
    for key in ["p:a:directs:x", "p:a:dms:x", "p:a:groups:x", "p:a:chan:x"] {
        assert_eq!(chat(key), ChatKey::unknown(), "{key}");
    }
    // The first kind word after the provider decides, later ones belong to the peer.
    assert_eq!(chat("p:group:direct:x").as_str(), "p:group:direct:x");
    assert_eq!(chat("p:group:direct:x").kind(), ChatKind::Group);
}

#[test]
fn empty_and_malformed_keys_name_no_chat() {
    for key in [
        "",
        " ",
        "\u{a0}\u{feff}",
        "main",
        "agent:main:main",
        "agent:x",
        "agent::",
        ":",
        "::",
        "p:",
        "p:dm",
        "p:dm:",
        "p:a:dm:",
        "p:group",
        ":dm:x",
        ":group:x",
        "dm:x",
        "group:g",
        // The harness stores this form for its own turns; it carries no chat.
        "session:3f2a9c1e-5b7d-4e08-9a41-c6d2b8e0f713",
    ] {
        assert_eq!(chat(key), ChatKey::unknown(), "{key:?}");
        assert!(!chat(key).is_known(), "{key:?}");
    }
}

#[test]
fn keys_are_trimmed_and_lower_cased_like_the_plugin() {
    for (key, expected) in [
        ("\u{a0}\u{feff}T:DM:ÄBC\u{2003}", "t::direct:äbc"),
        ("t:dm:ΟΔΥΣΣΕΥΣ", "t::direct:οδυσσευς"),
        ("t:group:İSTANBUL", "t:group:i\u{307}stanbul"),
        (
            "AGENT:Main:Telegram:Default:Direct:Über:Τόπος",
            "telegram:default:direct:über:τόπος",
        ),
        ("t:a:group:ǅ:ß", "t:group:ǆ:ß"),
    ] {
        assert_eq!(chat(key).as_str(), expected, "{key:?}");
    }
    assert_eq!(rel("T:Group:ΑΣ", "group", "t:group:ας"), Relation::SameChat);
}

// R2: the relation of a card's chat to the request.

#[test]
fn relation_of_every_chat_kind_pair() {
    let cases = [
        (DIRECT, "dm", DIRECT, Relation::SameChat),
        (DIRECT, "dm", GROUP, Relation::ForeignDirect),
        (DIRECT, "dm", CHANNEL, Relation::ForeignDirect),
        (
            DIRECT,
            "dm",
            "agent:main:telegram:default:direct:beta",
            Relation::ForeignDirect,
        ),
        (GROUP, "group", GROUP, Relation::SameChat),
        (GROUP, "group", DIRECT, Relation::GroupInDirect),
        (GROUP, "group", CHANNEL, Relation::OtherGroup),
        (
            GROUP,
            "group",
            "agent:main:telegram:default:group:tree",
            Relation::OtherGroup,
        ),
        (CHANNEL, "group", CHANNEL, Relation::SameChat),
        (CHANNEL, "group", GROUP, Relation::OtherGroup),
        (CHANNEL, "group", DIRECT, Relation::GroupInDirect),
    ];
    for (row, origin, request, expected) in cases {
        assert_eq!(rel(row, origin, request), expected, "{row} in {request}");
    }
}

#[test]
fn a_group_and_a_channel_of_one_peer_are_two_chats() {
    assert_ne!(chat(GROUP), chat(CHANNEL));
    assert_eq!(rel(GROUP, "group", CHANNEL), Relation::OtherGroup);
}

#[test]
fn an_unknown_request_chat_counts_as_foreign() {
    for request in ["", "agent:main:main", "session:abc", "p:dm:"] {
        let request = chat(request);
        assert!(!request.is_known());
        for (key, origin, expected) in [
            (DIRECT, "dm", Relation::ForeignDirect),
            (GROUP, "group", Relation::OtherGroup),
            (CHANNEL, "group", Relation::OtherGroup),
            ("", "dm", Relation::Unknown),
            ("", "group", Relation::Unknown),
            ("", "", Relation::Unknown),
        ] {
            let row = RowOrigin::new(key, origin);
            for owner_direct in [false, true] {
                let got = relation(&row, &request, owner_direct);
                assert_eq!(got, expected, "{key:?} {origin:?}");
                assert_ne!(got, Relation::SameChat);
            }
        }
    }
}

#[test]
fn missing_origin_is_unknown_and_never_the_same_chat() {
    for request in [DIRECT, GROUP, CHANNEL, ""] {
        for origin in ["", "foo", " dm", "dm ", "other"] {
            let got = rel("", origin, request);
            assert_eq!(got, Relation::Unknown, "{origin:?} in {request:?}");
        }
    }
}

#[test]
fn columns_that_contradict_each_other_are_unknown() {
    // The plugin's own backfill (docs/session-key-backfill.md) lets `dm` go with `direct` and
    // `group` with `group` or `channel`, and reports every other pair as an origin conflict.
    for request in [DIRECT, GROUP, CHANNEL, ""] {
        for (key, origin) in [
            (DIRECT, "group"),
            (DIRECT, "GROUP"),
            (GROUP, "dm"),
            (CHANNEL, "dm"),
            (CHANNEL, "DM"),
        ] {
            assert_eq!(
                rel(key, origin, request),
                Relation::Unknown,
                "{key} {origin}"
            );
        }
    }
    // The agreeing pairs are what the plugin decides.
    for (key, origin) in [
        (DIRECT, "dm"),
        (DIRECT, ""),
        (DIRECT, "other"),
        (GROUP, "group"),
        (GROUP, ""),
        (CHANNEL, "group"),
        (CHANNEL, "Group"),
    ] {
        assert_eq!(rel(key, origin, key), Relation::SameChat, "{key} {origin}");
    }
}

#[test]
fn a_column_that_is_not_text_is_unknown() {
    let request = chat(DIRECT);
    let good = json!({ "sessionKey": DIRECT, "origin": "dm" });
    assert_eq!(
        relation(&RowOrigin::from_json_row(&good), &request, false),
        Relation::SameChat
    );
    for row in [
        json!({ "sessionKey": 7, "origin": "dm" }),
        json!({ "sessionKey": DIRECT, "origin": ["dm"] }),
        json!({ "sessionKey": { "k": DIRECT }, "origin": "dm" }),
        json!({ "sessionKey": true }),
        json!("not a row"),
        json!(null),
    ] {
        let got = relation(&RowOrigin::from_json_row(&row), &request, true);
        assert_eq!(got, Relation::Unknown, "{row}");
    }
}

#[test]
fn plugin_columns_are_read_from_a_row_and_other_fields_are_ignored() {
    let request = chat(GROUP);
    for (row, expected) in [
        (
            json!({ "sessionKey": GROUP, "origin": "group" }),
            Relation::SameChat,
        ),
        (json!({ "sessionKey": GROUP }), Relation::SameChat),
        (
            json!({ "sessionKey": null, "origin": "group" }),
            Relation::Unknown,
        ),
        (json!({ "origin": "dm" }), Relation::ForeignDirect),
        (
            json!({ "sessionKey": "", "origin": "dm" }),
            Relation::ForeignDirect,
        ),
        (
            json!({ "id": "x", "text": "t", "sensitivity": "banal" }),
            Relation::Unknown,
        ),
        (json!({}), Relation::Unknown),
        (
            json!({ "sessionKey": DIRECT, "origin": "dm" }),
            Relation::ForeignDirect,
        ),
    ] {
        let got = relation(&RowOrigin::from_json_row(&row), &request, false);
        assert_eq!(got, expected, "{row}");
    }
}

// R9: rows of a store from before session keys. R8: only a separate proof makes such a row the same chat.

#[test]
fn a_legacy_row_is_the_same_chat_only_with_an_owner_proof_in_a_direct_chat() {
    let direct = chat(DIRECT);
    let legacy = RowOrigin::new("", "dm");
    assert_eq!(relation(&legacy, &direct, false), Relation::Unknown);
    assert_eq!(relation(&legacy, &direct, true), Relation::SameChat);
    assert_eq!(
        relation(&RowOrigin::new("", "DM"), &direct, true),
        Relation::SameChat
    );
    // Not in a group, not in a channel, not without a chat.
    for request in [chat(GROUP), chat(CHANNEL)] {
        assert_eq!(relation(&legacy, &request, true), Relation::ForeignDirect);
        assert_eq!(relation(&legacy, &request, false), Relation::ForeignDirect);
    }
    assert_eq!(
        relation(&legacy, &ChatKey::unknown(), true),
        Relation::Unknown
    );
    // A legacy group row never becomes the same chat, owner or not.
    let group_row = RowOrigin::new("", "group");
    assert_eq!(relation(&group_row, &direct, true), Relation::GroupInDirect);
    assert_eq!(
        relation(&group_row, &direct, false),
        Relation::GroupInDirect
    );
    assert_eq!(relation(&group_row, &chat(GROUP), true), Relation::Unknown);
    assert_eq!(
        relation(&group_row, &chat(CHANNEL), true),
        Relation::Unknown
    );
}

#[test]
fn a_key_that_is_present_but_unreadable_never_takes_the_owner_shortcut() {
    let direct = chat(DIRECT);
    for key in [" ", "agent:x:main", "p:a:dm:", "legacy", "session:abc"] {
        let row = RowOrigin::new(key, "dm");
        let got = relation(&row, &direct, true);
        // An all-blank key is no key at all; every other text is a stamp that cannot be read.
        let expected = if key.trim().is_empty() {
            Relation::SameChat
        } else {
            Relation::Unknown
        };
        assert_eq!(got, expected, "{key:?}");
    }
}

#[test]
fn no_text_in_a_row_or_a_request_can_make_a_legacy_row_the_same_chat() {
    let requests = [DIRECT, GROUP, CHANNEL, "", "owner", "p:a:dm:owner"];
    let origins = ["", "dm", "DM", "group", "Group", "foo", "owner", "main"];
    for request in requests {
        for origin in origins {
            for key in ["", "  "] {
                let got = relation(&RowOrigin::new(key, origin), &chat(request), false);
                assert_ne!(got, Relation::SameChat, "{origin:?} in {request:?}");
            }
        }
    }
    // A keyed row is the same chat only through an equal key.
    for key in [DIRECT, GROUP, CHANNEL] {
        for request in [DIRECT, GROUP, CHANNEL, "p:a:dm:owner", ""] {
            let same =
                relation(&RowOrigin::new(key, ""), &chat(request), false) == Relation::SameChat;
            assert_eq!(same, chat(key) == chat(request) && chat(key).is_known());
        }
    }
}

#[test]
fn only_a_known_direct_chat_can_carry_an_owner_proof() {
    assert!(chat(DIRECT).owner_direct_eligible());
    assert!(chat("p:dm:alpha").owner_direct_eligible());
    for not_direct in [chat(GROUP), chat(CHANNEL), ChatKey::unknown()] {
        assert!(!not_direct.owner_direct_eligible());
    }
    // The shared command-line surface is the main session of the host; it is never a person's chat.
    assert!(!chat("agent:main:cli:default:direct:alpha").owner_direct_eligible());
    assert!(!chat("cli:dm:alpha").owner_direct_eligible());
}

// The vectors recorded against an installed plugin 7.29.2 engine, as data only.

#[test]
fn recorded_single_row_relations() {
    let f = fixtures();
    let cases = f["singles"].as_array().unwrap();
    assert_eq!(cases.len(), 168);
    for case in cases {
        let request = chat(s(&f["sessions"][s(&case["chat"])]));
        let candidate = &f["candidates"][s(&case["name"])];
        let row = RowOrigin::new(s(&candidate[0]), s(&candidate[1]));
        assert_eq!(
            relation(&row, &request, false).as_str(),
            s(&case["relation"]),
            "{case}"
        );
    }
}

/// Recorded boundary cases where the plugin trusts a card whose two columns disagree.
/// The Harness answers `unknown` for both (R-RS2-c); everything else must equal the recording.
const CONTRADICTION_OVERRIDES: [(&str, &str); 2] =
    [("direct-direct", "unknown"), ("direct-group", "unknown")];

#[test]
fn recorded_boundary_relations() {
    let f = fixtures();
    let cases = f["boundaries"].as_array().unwrap();
    assert_eq!(cases.len(), 33);
    let (mut compared, mut overridden) = (0, 0);
    for case in cases {
        let Some(item) = case["ranked"].as_array().and_then(|rows| rows.first()) else {
            continue;
        };
        let entry = &case["entry"];
        let request = chat(s(&f["sessions"][s(&case["chat"])]));
        let row = RowOrigin::new(s(&entry["sessionKey"]), s(&entry["origin"]));
        let owner = case["options"]["ownerDirect"].as_bool().unwrap_or_default();
        let got = relation(&row, &request, owner).as_str();
        let id = s(&entry["id"]);
        match CONTRADICTION_OVERRIDES.iter().find(|(name, _)| *name == id) {
            Some((_, expected)) => {
                assert_ne!(got, s(&item[1]), "{case}");
                assert_eq!(got, *expected, "{case}");
                overridden += 1;
            }
            None => assert_eq!(got, s(&item[1]), "{case}"),
        }
        compared += 1;
    }
    assert_eq!(compared, 27);
    assert_eq!(overridden, CONTRADICTION_OVERRIDES.len());
}
