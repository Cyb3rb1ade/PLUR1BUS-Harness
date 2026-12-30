//! RS2-12a: which ids of a channel are one chat, in stored keys and in requests alike.
use super::{
    chat::{ChatKey, RequestChat},
    relation::{relation, Relation, RowOrigin},
    stamp::CardOrigin,
    stamp_tests::{request, Asked},
};

fn chat(asked: Asked) -> RequestChat {
    RequestChat::from_request(&request(asked, "proved"))
}
/// What a card made in this chat stores: its key and its `origin`.
fn stored(asked: Asked) -> (String, &'static str) {
    let origin = CardOrigin::of(&request(asked, "proved"));
    (origin.session_key().to_owned(), origin.word())
}
/// Whether a card with this key is one of the chat that asks.
fn is_here(key: &str, word: &str, asked: Asked) -> bool {
    relation(&RowOrigin::new(key, word), &chat(asked), None) == Relation::SameChat
}

const ROOM: &str = "!Garden:example.org:8448";
const EVENT: &str = "!Garden:example.org:8448:$Ev_ent-1";

/// The id of a chat, and ids that name the same one: its threads as the adapter writes them.
const THREADS: [(&str, &str, &str, &[&str]); 14] = [
    (
        "telegram",
        "group",
        "-1001234567890",
        &["-1001234567890:45", "-1001234567890:1"],
    ),
    ("telegram", "group", "-7", &["-7:45"]),
    ("telegram", "direct", "4711", &["4711:9"]),
    (
        "slack",
        "group",
        "C0123ABCD",
        &["C0123ABCD:1700000000.123456", "C0123ABCD:1.1"],
    ),
    (
        "slack",
        "direct",
        "D0123ABCD",
        &["D0123ABCD:1700000000.123456"],
    ),
    ("matrix", "group", ROOM, &[EVENT]),
    ("matrix", "direct", ROOM, &[EVENT]),
    (
        "matrix",
        "group",
        "!old:example.org",
        &["!old:example.org:$1234abc:example.org:8448"],
    ),
    (
        "matrix",
        "group",
        "!six:[2001:db8::1]:8448",
        &["!six:[2001:db8::1]:8448:$event"],
    ),
    (
        "matrix",
        "group",
        "!six:[2001:db8::1]",
        &["!six:[2001:db8::1]:$event"],
    ),
    ("matrix", "group", "!v12room", &["!v12room:$event"]),
    (
        "matrix",
        "group",
        "!four:10.0.0.7:80",
        &["!four:10.0.0.7:80:$event"],
    ),
    ("discord", "group", "112233445566778899", &[]),
    ("signal", "group", "Z3JvdXA=", &[]),
];

#[test]
fn a_thread_is_the_chat_it_lies_in() {
    for (channel, kind, id, threads) in THREADS {
        let whole: Asked = (channel, "bot", id, kind);
        let (key, word) = stored(whole);
        assert!(!key.is_empty(), "{whole:?}");
        for thread in threads {
            let inside: Asked = (channel, "bot", thread, kind);
            assert_eq!(chat(inside), chat(whole), "{inside:?}");
            let (inner, _) = stored(inside);
            // What was written stays in the key: only reading it knows the rule.
            assert_ne!(inner, key, "{inside:?}");
            assert!(inner.ends_with(&thread.to_lowercase()), "{inner}");
            assert!(is_here(&inner, word, whole), "{inner}");
            assert!(is_here(&key, word, inside), "{inside:?}");
            assert!(is_here(&inner, word, inside), "{inside:?}");
        }
    }
}

/// Ids that look like a thread and are none: none is the chat before it.
const NO_THREADS: [(&str, &str, &str); 29] = [
    // Not a number, more than one number, or a sign where none belongs.
    ("telegram", "-100", "-100:garden"),
    ("telegram", "-100", "-100:"),
    ("telegram", "-100", "-100:4:5"),
    ("telegram", "-100", "-100:-4"),
    ("telegram", "-100", "--100:4"),
    ("telegram", "-100", "-100:123456789012345678901"),
    ("telegram", "garden", "garden:4"),
    ("telegram", "-100", "100:4"),
    // Not the time of a message, or not the id of a conversation.
    ("slack", "C0123ABCD", "C0123ABCD:1700000000"),
    ("slack", "C0123ABCD", "C0123ABCD:17000000001.1"),
    ("slack", "C0123ABCD", "C0123ABCD:1700000000.1234567"),
    ("slack", "C0123ABCD", "C0123ABCD:1700000000.123456.7"),
    ("slack", "C0123ABCD", "C0123ABCD:thread"),
    ("slack", "townhall", "townhall:1700000000.123456"),
    ("slack", "C-1", "C-1:1700000000.123456"),
    // The server of a room and its port.
    ("matrix", "!garden", "!garden:example.org"),
    ("matrix", "!garden:example.org", ROOM),
    ("matrix", ROOM, "!garden:example.org:8449"),
    ("matrix", ROOM, "!garden:example.org:8448:event"),
    ("matrix", ROOM, "!garden:example.org:8448:$"),
    ("matrix", ROOM, "!garden:example.org:8448:$a b"),
    ("matrix", ROOM, "!garden:example.org:844800:$event"),
    ("matrix", ROOM, "!garden:exam_ple.org:8448:$event"),
    ("matrix", "!six:[2001:db8::1]", "!six:[2001:db8::g]:$event"),
    (
        "matrix",
        "#garden:example.org",
        "#garden:example.org:$event",
    ),
    // Channels whose ids have no thread behind them, whatever they look like.
    ("discord", "112233445566778899", "112233445566778899:45"),
    ("signal", "-100", "-100:45"),
    ("email", "-100", "-100:45"),
    ("loopback", "c0123abcd", "c0123abcd:1700000000.123456"),
];

/// Those of them that their channel writes. No adapter gives any of the others, so nobody can tell from a
/// key what stands behind the last colon, and no key is stored.
const WRITTEN: [&str; 4] = [
    "100:4",
    "!garden:example.org",
    ROOM,
    "!garden:example.org:8449",
];

#[test]
fn what_only_looks_like_a_thread_is_a_chat_of_its_own() {
    for (channel, id, other) in NO_THREADS {
        for kind in ["group", "direct"] {
            let (one, two): (Asked, Asked) =
                ((channel, "bot", id, kind), (channel, "bot", other, kind));
            assert!(chat(one).is_known() && chat(two).is_known(), "{two:?}");
            assert_ne!(chat(one), chat(two), "{two:?}");
            let (key, word) = stored(two);
            assert!(!is_here(&key, word, one), "{two:?}");
            assert_eq!(
                is_here(&key, word, two),
                WRITTEN.contains(&other),
                "{two:?}"
            );
            assert_eq!(!key.is_empty(), WRITTEN.contains(&other), "{two:?}");
        }
    }
}

/// A topic as the host of the plugin writes it and as the adapter of the Harness does are one chat.
#[test]
fn a_card_of_the_plugin_from_a_topic_is_read_in_the_group() {
    for (key, asked) in [
        (
            "agent:main:telegram:group:-100123:topic:77",
            ("telegram", "4711", "-100123:78", "group"),
        ),
        (
            "agent:main:slack:group:c0123abcd:thread:1700000000.123456",
            ("slack", "U1", "C0123ABCD:1700000001.000001", "group"),
        ),
        (
            "agent:main:discord:channel:112233445566778899",
            ("discord", "42", "112233445566778899", "group"),
        ),
        (
            "agent:main:matrix:channel:!Garden:example.org:8448:thread:$Ev",
            ("matrix", "@bot:example.org", EVENT, "group"),
        ),
    ] {
        assert!(is_here(key, "group", asked), "{key}");
    }
}

/// `channel` and `group` are one kind only where the channel says that it gives no id twice.
#[test]
fn a_channel_is_a_group_only_where_ids_are_unique() {
    for (channel, id, one) in [
        ("discord", "112233445566778899", true),
        ("matrix", ROOM, true),
        ("matrix", EVENT, true),
        // Not an id these channels give, so nothing says that it is unique.
        ("discord", "c-77", false),
        ("matrix", "#garden:example.org", false),
        ("matrix", "garden", false),
        ("telegram", "-100123", false),
        ("slack", "C0123ABCD", false),
        ("signal", "Z3JvdXA=", false),
        ("loopback", "room", false),
    ] {
        let (group, as_channel): (Asked, Asked) = (
            (channel, "bot", id, "group"),
            (channel, "bot", id, "channel"),
        );
        assert_eq!(chat(group) == chat(as_channel), one, "{channel}");
        let (key, word) = stored(as_channel);
        assert!(key.contains(":channel:"), "written as it was: {key}");
        assert_eq!(is_here(&key, word, group), one, "{channel}");
        // A direct chat never is one of them.
        let direct: Asked = (channel, "bot", id, "direct");
        assert_ne!(chat(direct), chat(group), "{channel}");
        assert_ne!(chat(direct), chat(as_channel), "{channel}");
    }
}

#[test]
fn a_signal_peer_without_a_number_is_one_peer() {
    const ID: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";
    let key = format!("agent:main:signal:+491234:direct:uuid:{ID}");
    let asks: Asked = ("signal", "+491234", ID, "direct");
    assert!(is_here(&key, "dm", asks));
    assert!(!is_here(&key, "dm", ("signal", "+491235", ID, "direct")));
    assert!(!is_here(
        &key,
        "dm",
        ("signal", "+491234", "+4999", "direct")
    ));
    for no_id in ["uuid:0f8fad5b", "uuid:0f8fad5bd9cb469fa16570867728950e"] {
        let bare = no_id.trim_start_matches("uuid:");
        let key = format!("agent:main:signal:+491234:direct:{no_id}");
        assert_ne!(
            ChatKey::from_session_key(&key),
            ChatKey::from_session_key(&format!("signal:+491234:direct:{bare}")),
            "{no_id}"
        );
    }
}

/// A direct chat with a Matrix bot, whose account is a whole user id, is written so that it can be read
/// back, and no two accounts are written alike.
#[test]
fn a_matrix_account_reads_back_as_itself() {
    const ACCOUNTS: [&str; 10] = [
        "@bot:example.org",
        "@bot:example.org:8448",
        "@bot:example.org:844",
        "@bot:[2001:db8::1]:8448",
        "@bot%3aexample.org",
        "@bot%3aexample.org:8448",
        "@bot%:example.org",
        "@bot%25:example.org",
        "@bot%253aexample.org",
        "@direct:group",
    ];
    for (at, account) in ACCOUNTS.into_iter().enumerate() {
        for id in [ROOM, EVENT] {
            let made: Asked = ("matrix", account, id, "direct");
            let (key, word) = stored(made);
            assert_eq!(word, "dm");
            let place = key.strip_prefix("agent:main:matrix:").unwrap();
            let (written, peer) = place.split_once(":direct:").unwrap();
            assert!(!written.contains(':'), "{key}");
            assert_eq!(peer, id.to_lowercase(), "{key}");
            for (other, account) in ACCOUNTS.into_iter().enumerate() {
                let same = is_here(&key, word, ("matrix", account, ROOM, "direct"));
                assert_eq!(same, at == other, "{key} read by {account}");
            }
        }
    }
    assert_eq!(
        stored(("matrix", "@Bot:Example.org:8448", ROOM, "direct")).0,
        "agent:main:matrix:@bot%3aexample.org%3a8448:direct:!garden:example.org:8448"
    );
}

/// The keys of the other channels are written as before, byte for byte, and an account with a colon is
/// refused there as before.
#[test]
fn the_keys_of_other_channels_stay_as_they_are() {
    for (asked, key) in [
        (
            ("telegram", "4711", "-100:45", "group"),
            "telegram:group:-100:45",
        ),
        (
            ("telegram", "4711", "99:45", "direct"),
            "telegram:4711:direct:99:45",
        ),
        (
            ("telegram", "50%", "99", "direct"),
            "telegram:50%:direct:99",
        ),
        (
            ("slack", "U0BOT", "D01AB:1.2", "direct"),
            "slack:u0bot:direct:d01ab:1.2",
        ),
        (
            ("signal", "+4912", "+4913", "direct"),
            "signal:+4912:direct:+4913",
        ),
        (
            ("email", "bot@example.org", "t-0aff", "direct"),
            "email:bot@example.org:direct:t-0aff",
        ),
        (("discord", "42", "77", "channel"), "discord:channel:77"),
        (("discord", "42", "77", "direct"), "discord:42:direct:77"),
        (
            ("matrix", "@bot:example.org", EVENT, "channel"),
            "matrix:channel:!garden:example.org:8448:$ev_ent-1",
        ),
        (
            ("matrix", "bot", ROOM, "direct"),
            "matrix:bot:direct:!garden:example.org:8448",
        ),
    ] {
        assert_eq!(stored(asked).0, format!("agent:main:{key}"), "{asked:?}");
    }
    for channel in [
        "telegram", "slack", "discord", "signal", "email", "loopback",
    ] {
        for account in ["bot:two", "@bot:example.org"] {
            let asked: Asked = (channel, account, "99", "direct");
            assert!(!chat(asked).is_known(), "{asked:?}");
            assert_eq!(stored(asked).0, "", "{asked:?}");
        }
    }
    assert!(!chat(("matrix", "", ROOM, "direct")).is_known());
}

/// The chat of a reminder is looked up by the key without the thread.
#[test]
fn the_key_of_the_whole_chat_has_no_thread() {
    for (asked, whole) in [
        (
            ("telegram", "4711", "99:45", "direct"),
            "telegram:4711:direct:99",
        ),
        (
            ("telegram", "4711", "99", "direct"),
            "telegram:4711:direct:99",
        ),
        (
            ("matrix", "@bot:example.org", EVENT, "direct"),
            "matrix:@bot%3aexample.org:direct:!garden:example.org:8448",
        ),
        (("discord", "42", "77", "channel"), "discord:channel:77"),
    ] {
        let origin = CardOrigin::of(&request(asked, "proved"));
        assert_eq!(origin.whole_chat(), Some(format!("agent:main:{whole}")));
    }
    let nowhere = CardOrigin::of(&request(("telegram", "", "99", "direct"), "proved"));
    assert_eq!(nowhere.whole_chat(), None);
}

/// Which accounts are names somebody gave, and not the id of a bot.
#[test]
fn an_account_name_is_told_from_the_id_of_a_bot() {
    for (channel, account, name) in [
        ("telegram", "4711", false),
        ("telegram", "default", true),
        ("telegram", "bot2", true),
        ("discord", "112233445566778899", false),
        ("discord", "default", true),
        ("slack", "u0123abcd", false),
        ("slack", "default", true),
        ("slack", "work", true),
        ("signal", "+491234", false),
        ("signal", "default", true),
        ("matrix", "@bot%3aexample.org", false),
        ("matrix", "default", true),
        // Without an account, or on a channel whose ids have no form of their own, nobody can tell.
        ("telegram", "", false),
        ("email", "default", false),
        ("cli", "machine", false),
    ] {
        let direct = ChatKey::from_session_key(&format!("{channel}:{account}:direct:99"));
        assert_eq!(direct.under_account_name(), name, "{channel} {account}");
        let group = ChatKey::from_session_key(&format!("{channel}:{account}:group:99"));
        assert!(!group.under_account_name(), "{channel} {account}");
    }
}
