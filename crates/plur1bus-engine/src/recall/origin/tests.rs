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

/// A request chat with the parts of a key. Production code can only build one from a request.
fn asked(session_key: &str) -> RequestChat {
    RequestChat::of(chat(session_key))
}

fn rel(session_key: &str, origin: &str, request: &str) -> Relation {
    relation(&RowOrigin::new(session_key, origin), &asked(request), None)
}

/// The relation of a row from before the takeover with an owner proof for this chat. What it takes to get
/// one, `owner_tests` checks.
fn rel_owner(row: &RowOrigin, request: &RequestChat) -> Relation {
    let row = row.clone().before_takeover("");
    relation(&row, request, Some(&OwnerDirect::given(request)))
}

const DIRECT: &str = "agent:main:telegram:default:direct:alpha";
const GROUP: &str = "agent:main:telegram:default:group:garden";
const CHANNEL: &str = "agent:main:telegram:default:channel:garden";

// R1: the chat key of a session key.

/// Recorded keys that name no chat here. The plugin of the recording, 7.29.2, dropped a part it had no
/// place for (R-RS2-f), or took all that was behind the first kind word as the peer. Plugin 7.29.7 reads
/// none of them any more.
const UNREADABLE_KEY_OVERRIDES: [&str; 8] = [
    "t:extra:part:dm:alpha",
    "agent::a:group:b",
    // A colon in the peer of a channel that writes none.
    "AGENT:TEST:PROVIDER:ACCOUNT:DIRECT:Über:Τόπος:thread:01",
    "t:default:dm:a:b",
    "t:group:one:topic:a:b",
    "t:group:one:thread:two:thread:three",
    // A channel without topics.
    "t:channel:room:topic:Ü",
    "t:group:room:topic:one:thread:two",
];

#[test]
fn session_keys_match_the_recorded_plugin_vectors() {
    let f = fixtures();
    let cases = f["keys"].as_array().unwrap();
    assert_eq!(cases.len(), 19);
    let mut overridden = 0;
    for case in cases {
        let got = chat(s(&case["sessionKey"]));
        if UNREADABLE_KEY_OVERRIDES.contains(&s(&case["sessionKey"])) {
            assert_ne!(got.as_str(), s(&case["chatKey"]), "{case}");
            assert_eq!(got, ChatKey::unknown(), "{case}");
            overridden += 1;
            continue;
        }
        assert_eq!(got.as_str(), s(&case["chatKey"]), "{case}");
        assert_eq!(kind_name(got.kind()), s(&case["kind"]), "{case}");
    }
    assert_eq!(overridden, UNREADABLE_KEY_OVERRIDES.len());
}

#[test]
fn a_thread_or_a_forum_topic_never_splits_a_chat() {
    for (key, expected) in [
        ("p:a:direct:7:thread:7:64934", "p:a:direct:7"),
        ("telegram:a:direct:7:topic:9", "telegram:a:direct:7"),
        ("p:group:g:thread:t1", "p:group:g"),
        ("telegram:group:g:topic:t1", "telegram:group:g"),
        ("telegram:group:g:topic:t1:thread:t1", "telegram:group:g"),
        ("p:group:g:thread:t1:topic:t2", "p:group:g"),
    ] {
        assert_eq!(chat(key).as_str(), expected, "{key}");
    }
    // The chat itself and each of its threads are one chat.
    for suffix in ["", ":thread:t1", ":topic:t2"] {
        assert_eq!(
            rel(
                &format!("telegram:group:g{suffix}"),
                "group",
                "telegram:group:g:thread:other"
            ),
            Relation::SameChat,
            "{suffix}"
        );
    }
    // A topic with a further colon, two threads, and a topic that is not the thread name no chat.
    for unreadable in [
        "telegram:group:g:topic:a:b",
        "telegram:group:g:thread:x:thread:y",
        "telegram:group:g:topic:t1:thread:t2",
    ] {
        assert_eq!(chat(unreadable), ChatKey::unknown(), "{unreadable}");
        assert_eq!(
            rel(unreadable, "group", "telegram:group:g"),
            Relation::Unknown,
            "{unreadable}"
        );
    }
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
    // A key without an account names the empty account, not every account. Whose chat it is cannot
    // be told against the same peer (R-RS2-g).
    assert_eq!(chat("telegram:dm:alpha").as_str(), "telegram::direct:alpha");
    assert_eq!(rel("telegram:dm:alpha", "dm", one), Relation::Unknown);
}

#[test]
fn dm_means_direct_and_only_the_exact_kind_words_count() {
    assert_eq!(chat("p:a:dm:x"), chat("p:a:direct:x"));
    assert_eq!(chat("p:a:dm:x").kind(), ChatKind::Direct);
    for key in ["p:a:directs:x", "p:a:dms:x", "p:a:groups:x", "p:a:chan:x"] {
        assert_eq!(chat(key), ChatKey::unknown(), "{key}");
    }
    // The kind word in front of the peer decides. The one before it is the name of the account.
    assert_eq!(chat("p:group:direct:x").as_str(), "p:group:direct:x");
    assert_eq!(chat("p:group:direct:x").kind(), ChatKind::Direct);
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
            "AGENT:Main:Telegram:Default:Direct:Über-Τόπος",
            "telegram:default:direct:über-τόπος",
        ),
        ("t:a:group:ǅß", "t:group:ǆß"),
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
        let request = asked(request);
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
            for got in [relation(&row, &request, None), rel_owner(&row, &request)] {
                assert_eq!(got, expected, "{key:?} {origin:?}");
                assert_ne!(got, Relation::SameChat);
            }
        }
    }
}

#[test]
fn missing_origin_is_unknown_and_never_the_same_chat() {
    for request in [DIRECT, GROUP, CHANNEL, ""] {
        for origin in ["", "foo", "other"] {
            let got = rel("", origin, request);
            assert_eq!(got, Relation::Unknown, "{origin:?} in {request:?}");
        }
    }
}

#[test]
fn columns_that_contradict_each_other_are_never_the_same_chat() {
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
            let got = rel(key, origin, request);
            assert!(
                matches!(got, Relation::Unknown | Relation::ForeignDirect),
                "{key} {origin} in {request}: {got:?}"
            );
        }
    }
    // The agreeing pairs are what the plugin decides.
    for (key, origin) in [
        (DIRECT, "dm"),
        (DIRECT, ""),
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
    let request = asked(DIRECT);
    let good = json!({ "sessionKey": DIRECT, "origin": "dm" });
    assert_eq!(
        relation(&RowOrigin::from_json_row(&good), &request, None),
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
        let got = rel_owner(&RowOrigin::from_json_row(&row), &request);
        assert_eq!(got, Relation::Unknown, "{row}");
    }
    // A damaged column never hides what the other one says.
    for (row, expected) in [
        (
            json!({ "sessionKey": DIRECT, "origin": 7 }),
            Relation::ForeignDirect,
        ),
        (
            json!({ "sessionKey": 7, "origin": "dm" }),
            Relation::ForeignDirect,
        ),
        (
            json!({ "sessionKey": 7, "origin": "group" }),
            Relation::Unknown,
        ),
    ] {
        let got = relation(&RowOrigin::from_json_row(&row), &asked(GROUP), None);
        assert_eq!(got, expected, "{row}");
    }
}

#[test]
fn plugin_columns_are_read_from_a_row_and_other_fields_are_ignored() {
    let request = asked(GROUP);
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
        let got = relation(&RowOrigin::from_json_row(&row), &request, None);
        assert_eq!(got, expected, "{row}");
    }
}

// R9: rows of a store from before session keys. R8: only a separate proof makes such a row the same chat.

#[test]
fn a_legacy_row_is_the_same_chat_only_with_an_owner_proof_in_a_direct_chat() {
    let direct = asked(DIRECT);
    let legacy = RowOrigin::new("", "dm");
    assert_eq!(relation(&legacy, &direct, None), Relation::Unknown);
    assert_eq!(rel_owner(&legacy, &direct), Relation::SameChat);
    assert_eq!(
        rel_owner(&RowOrigin::new("", "DM"), &direct),
        Relation::SameChat
    );
    // Not in a group, not in a channel, not without a chat; a proof made elsewhere counts for nothing.
    let legacy = legacy.before_takeover("");
    let proof = Some(OwnerDirect::given(&direct));
    for request in [asked(GROUP), asked(CHANNEL)] {
        assert_eq!(
            relation(&legacy, &request, proof.as_ref()),
            Relation::ForeignDirect
        );
        assert_eq!(relation(&legacy, &request, None), Relation::ForeignDirect);
    }
    for request in [
        asked(""),
        asked("agent:main:telegram:default:direct:beta"),
        asked("agent:main:cli:default:direct:alpha"),
    ] {
        assert_eq!(
            relation(&legacy, &request, proof.as_ref()),
            Relation::Unknown,
            "{request:?}"
        );
    }
    // A legacy group row never becomes the same chat, owner or not.
    let group_row = RowOrigin::new("", "group");
    assert_eq!(rel_owner(&group_row, &direct), Relation::GroupInDirect);
    assert_eq!(relation(&group_row, &direct, None), Relation::GroupInDirect);
    assert_eq!(rel_owner(&group_row, &asked(GROUP)), Relation::Unknown);
    assert_eq!(rel_owner(&group_row, &asked(CHANNEL)), Relation::Unknown);
}

#[test]
fn a_key_that_is_present_but_unreadable_never_takes_the_owner_shortcut() {
    let direct = asked(DIRECT);
    for key in [" ", "agent:x:main", "p:a:dm:", "legacy", "session:abc"] {
        let row = RowOrigin::new(key, "dm");
        let got = rel_owner(&row, &direct);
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
                let got = rel(key, origin, request);
                assert_ne!(got, Relation::SameChat, "{origin:?} in {request:?}");
            }
        }
    }
    // A keyed row is the same chat only through an equal key.
    for key in [DIRECT, GROUP, CHANNEL] {
        for request in [DIRECT, GROUP, CHANNEL, "p:a:dm:owner", ""] {
            let same = rel(key, "", request) == Relation::SameChat;
            assert_eq!(same, chat(key) == chat(request) && chat(key).is_known());
        }
    }
}

/// R-RS2-i: the proof exists for a known direct chat with a person only, and never for the command line.
#[test]
fn only_a_known_direct_chat_can_carry_an_owner_proof() {
    for eligible in [
        "agent:main:telegram:4711:direct:42",
        "signal:+4912:dm:+4913",
    ] {
        assert!(asked(eligible).owner_direct_eligible(), "{eligible}");
    }
    // The shared command-line surface is the main session of the host; it is never a person's chat.
    for other in [
        GROUP,
        CHANNEL,
        DIRECT,
        "",
        "agent:main:telegram:direct:42",
        "agent:main:telegram:4711:group:42",
        "agent:main:cli:default:direct:cli:alpha",
        "cli:default:dm:42",
    ] {
        assert!(!asked(other).owner_direct_eligible(), "{other}");
    }
}

/// R-RS2-h: the order is the one of the R7 weights, `foreignDirect` strictest.
#[test]
fn the_strictness_order_is_fixed_in_one_place() {
    let mildest_first = [
        Relation::SameChat,
        Relation::GroupInDirect,
        Relation::OtherGroup,
        Relation::Unknown,
        Relation::ForeignDirect,
    ];
    for (at, left) in mildest_first.into_iter().enumerate() {
        for (other, right) in mildest_first.into_iter().enumerate() {
            assert_eq!(
                left.stricter(right),
                mildest_first[at.max(other)],
                "{left:?} {right:?}"
            );
        }
    }
}

// The vectors recorded against an installed plugin 7.29.2 engine, as data only.

#[test]
fn recorded_single_row_relations() {
    let f = fixtures();
    let cases = f["singles"].as_array().unwrap();
    assert_eq!(cases.len(), 168);
    for case in cases {
        let request = asked(s(&f["sessions"][s(&case["chat"])]));
        let candidate = &f["candidates"][s(&case["name"])];
        let row = RowOrigin::new(s(&candidate[0]), s(&candidate[1]));
        assert_eq!(
            relation(&row, &request, None).as_str(),
            s(&case["relation"]),
            "{case}"
        );
    }
}

/// Recorded boundary cases where the plugin trusts a card whose two columns disagree.
/// The Harness takes the strictest answer of both columns (R-RS2-h); everything else must equal the
/// recording.
const CONTRADICTION_OVERRIDES: [(&str, &str); 2] = [
    ("direct-direct", "unknown"),
    ("direct-group", "foreignDirect"),
];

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
        let request = asked(s(&f["sessions"][s(&case["chat"])]));
        let row = RowOrigin::new(s(&entry["sessionKey"]), s(&entry["origin"]));
        let got = if case["options"]["ownerDirect"].as_bool().unwrap_or_default() {
            rel_owner(&row, &request)
        } else {
            relation(&row, &request, None)
        }
        .as_str();
        let id = s(&entry["id"]);
        match CONTRADICTION_OVERRIDES.iter().find(|(name, _)| *name == id) {
            Some((_, expected)) => {
                if *expected != s(&item[1]) {
                    assert_ne!(got, s(&item[1]), "{case}");
                }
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

// R-RS2-f: nothing of a key is dropped silently.

#[test]
fn a_key_with_a_surplus_or_empty_segment_names_no_chat() {
    for key in [
        "agent:main:telegram:a:b:direct:55",
        "agent:main:telegram:a:zzz:qqq:direct:55",
        "agent:main:telegram:a:b:group:garden",
        "agent:main:telegram:a:b:channel:garden",
        "telegram::group:garden",
        "telegram::direct:55",
        "agent:main:agent:other:telegram:a:direct:55",
    ] {
        assert_eq!(chat(key), ChatKey::unknown(), "{key}");
        let got = rel(key, "", "agent:main:telegram:a:direct:55");
        assert_eq!(got, Relation::Unknown, "{key}");
    }
    // One account segment is the planned form, for a group key too.
    assert_eq!(
        chat("agent:main:telegram:a:group:garden").as_str(),
        "telegram:group:garden"
    );
}

#[test]
fn an_unreadable_key_is_never_milder_than_unknown() {
    let surplus = "agent:main:telegram:a:b:direct:55";
    for request in [DIRECT, GROUP, CHANNEL, ""] {
        for origin in ["", "group", "dm", "cron"] {
            let got = rel(surplus, origin, request);
            let in_group = request == GROUP || request == CHANNEL;
            let expected = if origin == "dm" && in_group {
                Relation::ForeignDirect
            } else {
                Relation::Unknown
            };
            assert_eq!(got, expected, "{origin:?} in {request:?}");
        }
    }
}

// R-RS2-g: a direct chat without an account is never the same chat.

#[test]
fn a_direct_key_without_an_account_is_never_the_same_chat() {
    const WITH: &str = "agent:main:telegram:a:direct:55";
    const WITHOUT: &str = "agent:main:telegram:direct:55";
    for (card, request) in [(WITHOUT, WITH), (WITH, WITHOUT), (WITHOUT, WITHOUT)] {
        for origin in ["", "dm"] {
            assert_eq!(
                rel(card, origin, request),
                Relation::Unknown,
                "{card} in {request}"
            );
        }
    }
    // Where the account decides nothing, the card stays a foreign direct chat.
    for request in [GROUP, CHANNEL, "agent:main:telegram:a:direct:56"] {
        assert_eq!(
            rel(WITHOUT, "dm", request),
            Relation::ForeignDirect,
            "{request}"
        );
    }
}

// R-RS2-h: a contradiction never makes an answer milder.

/// The order of the R7 weights, mildest first, written out a second time.
fn strictness(relation: Relation) -> u8 {
    match relation {
        Relation::SameChat => 0,
        Relation::GroupInDirect => 1,
        Relation::OtherGroup => 2,
        Relation::Unknown => 3,
        Relation::ForeignDirect => 4,
    }
}

#[test]
fn a_contradiction_gives_the_strictest_relation_of_both_columns_at_least_unknown() {
    const OTHER_DIRECT: &str = "agent:main:telegram:default:direct:beta";
    for (key, origin, request, expected) in [
        (DIRECT, "group", DIRECT, Relation::Unknown),
        (DIRECT, "group", GROUP, Relation::ForeignDirect),
        (DIRECT, "group", CHANNEL, Relation::ForeignDirect),
        (DIRECT, "group", OTHER_DIRECT, Relation::ForeignDirect),
        (DIRECT, "group", "", Relation::ForeignDirect),
        (GROUP, "dm", GROUP, Relation::ForeignDirect),
        (GROUP, "dm", CHANNEL, Relation::ForeignDirect),
        (GROUP, "dm", DIRECT, Relation::Unknown),
        (GROUP, "dm", "", Relation::Unknown),
        (CHANNEL, "dm", CHANNEL, Relation::ForeignDirect),
        (CHANNEL, "dm", DIRECT, Relation::Unknown),
    ] {
        assert_eq!(
            rel(key, origin, request),
            expected,
            "{key} {origin} in {request}"
        );
    }
}

#[test]
fn no_origin_word_makes_a_keyed_row_milder_than_its_key_alone() {
    for key in [DIRECT, GROUP, CHANNEL, "agent:main:telegram:direct:alpha"] {
        for request in [DIRECT, GROUP, CHANNEL, ""] {
            let alone = strictness(rel(key, "", request));
            for origin in ["dm", "group", "DM", " group ", "cron", "main", "d m"] {
                let got = strictness(rel(key, origin, request));
                assert!(got >= alone, "{key} {origin:?} in {request:?}");
            }
        }
    }
}

// R-RS2-o: the origin column is trimmed, and a word it cannot read is never the same chat.

#[test]
fn a_padded_origin_counts_like_the_bare_word() {
    for padded in [" dm", "dm ", "\u{a0}DM\u{feff}", "\tdm\n"] {
        assert_eq!(
            rel(GROUP, padded, GROUP),
            Relation::ForeignDirect,
            "{padded:?}"
        );
        assert_eq!(
            rel("", padded, GROUP),
            Relation::ForeignDirect,
            "{padded:?}"
        );
    }
    assert_eq!(rel(DIRECT, " group ", DIRECT), Relation::Unknown);
    assert_eq!(rel(DIRECT, "   ", DIRECT), Relation::SameChat);
}

#[test]
fn an_unknown_origin_word_is_unknown_and_never_the_same_chat() {
    for word in ["cron", "other", "owner", "direct", "d m"] {
        assert_eq!(rel(DIRECT, word, DIRECT), Relation::Unknown, "{word}");
        assert_eq!(rel(GROUP, word, GROUP), Relation::Unknown, "{word}");
        assert_eq!(rel(GROUP, word, DIRECT), Relation::Unknown, "{word}");
        assert_eq!(rel(DIRECT, word, GROUP), Relation::ForeignDirect, "{word}");
        assert_eq!(rel("", word, GROUP), Relation::Unknown, "{word}");
    }
}
