//! Which keys name a chat, and which chat. The cases are those of plugin 7.29.7
//! (`tests/chat-route-matrix.test.js`) for stored keys, written anew.
use super::chat::{ChatKey, ChatKind};
use super::session_key::read;

const PEER: &str = "55500111";
/// Names of accounts that are words of a key as well.
const ACCOUNTS: [&str; 9] = [
    "default",
    "thread",
    "topic",
    "direct-topic",
    "group",
    "channel",
    "supergroup",
    "direct",
    "dm",
];
/// Peers with colons of their own, by the channel that writes them.
const GROUPS: [(&str, &str); 18] = [
    ("matrix", "!raum:server.org"),
    ("matrix", "!raum:server.org:8448"),
    ("matrix", "#alias:localhost"),
    ("matrix", "!raum:synapse"),
    ("matrix", "!raum:[::1]:8448"),
    ("matrix", "!raum:server.org:$ev"),
    ("matrix", "!raum:$ev"),
    ("msteams", "19:abc@thread.tacv2"),
    ("msteams", "19:meeting_x@thread.v2"),
    ("feishu", "oc_raum:sender:ou_a"),
    ("feishu", "oc_raum:topic:om_a:sender:ou_a"),
    ("slack", "team:t1:channel:c1"),
    ("slack", "c0123abcd:1700000000.123456"),
    ("telegram", "-100:45"),
    ("clickclack", "channel:chn_1"),
    ("qa-channel", "group:g1"),
    ("buzz", "buzz:0a-1b"),
    ("tlon", "club:0v1.abcde"),
];
const DIRECTS: [(&str, &str); 18] = [
    ("matrix", "@user:server.org"),
    ("matrix", "@user:server.org:8448"),
    ("matrix", "@user:synapse"),
    ("matrix", "@user:[::1]"),
    ("matrix", "@user:10.0.0.1"),
    // The adapter of the Harness names the room.
    ("matrix", "!raum:server.org:8448"),
    ("matrix", "!raum:server.org:8448:$ev"),
    ("feishu", "comment-doc:docx:tok"),
    ("msteams", "29:1abc_d"),
    ("signal", "uuid:0a-1b"),
    ("slack", "team:t1:user:u1"),
    ("slack", "d0123abcd:1700000000.123456"),
    ("telegram", "42:7"),
    ("clickclack", "dm:usr_1"),
    ("qa-channel", "dm:bob"),
    ("a2a", "peer:ctx-1"),
    ("cli", "cli:somebody"),
    ("cli", "cli:some:body"),
];

/// Kind, account and peer of a key, with and without an agent in front.
fn route(rest: &str) -> Option<(ChatKind, String, String)> {
    let chat = |key: &str| {
        let route = read(key)?;
        assert_eq!(rest.split(':').next(), Some(route.provider), "{key}");
        Some((route.kind, route.account.to_owned(), route.peer))
    };
    let bare = chat(rest);
    assert_eq!(chat(&format!("agent:main:{rest}")), bare, "{rest}");
    bare
}
fn names(rest: &str, kind: ChatKind, account: &str, peer: &str) {
    let expected = Some((kind, account.to_owned(), peer.to_owned()));
    assert_eq!(route(rest), expected, "{rest}");
}
fn kind(word: &str) -> Option<ChatKind> {
    match word {
        "direct" | "dm" => Some(ChatKind::Direct),
        "group" => Some(ChatKind::Group),
        "channel" => Some(ChatKind::Channel),
        _ => None,
    }
}

/// The word in front of the peer is the kind of the chat, whatever the account is called.
#[test]
fn an_account_may_be_called_like_a_word_of_the_key() {
    for account in ACCOUNTS {
        for suffix in [
            "",
            ":topic:7",
            ":direct-topic:7",
            ":thread:7",
            ":thread:55500111:7",
            ":topic:7:thread:7",
            ":thread:thread",
        ] {
            for word in ["direct", "dm"] {
                let key = format!("telegram:{account}:{word}:{PEER}{suffix}");
                names(&key, ChatKind::Direct, account, PEER);
            }
            if suffix.contains(PEER) {
                continue;
            }
            for word in ["group", "channel"] {
                let key = format!("telegram:{account}:{word}:-42{suffix}");
                names(&key, kind(word).unwrap(), account, "-42");
            }
        }
    }
    // The chat a card is looked up by: a direct chat of this account, and no group.
    let key = ChatKey::from_session_key("AGENT:Main:Telegram:Group:Direct:42");
    assert_eq!(key.as_str(), "telegram:group:direct:42");
    assert_eq!(key.kind(), ChatKind::Direct);
    assert_ne!(key, ChatKey::from_session_key("telegram:bot:direct:42"));
}

#[test]
fn a_broken_or_contradictory_direct_key_names_no_chat() {
    for tail in [
        "-42",
        "-42:7",
        "55500111:thread:",
        "55500111:topic:",
        "55500111:direct-topic:",
        "55500111:topic:7:thread:8",
        "55500111:thread:9:7",
        "55500111:thread:55500111:7:8",
        "55500111:thread::7",
        "55500111:topic:7:8",
        " 55500111",
        "555\u{7}00111",
    ] {
        for account in ["", "bot:", "thread:", "group:"] {
            let key = format!("telegram:{account}direct:{tail}");
            assert_eq!(route(&key), None, "{key:?}");
        }
    }
}

/// A peer with a colon is read like a plain one, where it has the form of its channel.
#[test]
fn a_peer_may_have_the_colons_its_channel_writes() {
    for (peers, words) in [
        (&GROUPS, ["group", "channel"]),
        (&DIRECTS, ["direct", "dm"]),
    ] {
        for &(channel, peer) in peers {
            for word in words {
                let kind = kind(word).unwrap();
                for thread in ["", ":thread:7", ":thread:$ev:server.org"] {
                    // Telegram names the peer again in the thread of a direct chat.
                    if channel == "telegram" && kind == ChatKind::Direct && thread.len() > 9 {
                        continue;
                    }
                    names(&format!("{channel}:{word}:{peer}{thread}"), kind, "", peer);
                    for account in ["bot", "thread", "topic"] {
                        let key = format!("{channel}:{account}:{word}:{peer}{thread}");
                        names(&key, kind, account, peer);
                    }
                }
            }
            // The other kind of chat never has this peer, but for the rooms and threads of an adapter.
            let other = if words[0] == "group" {
                "direct"
            } else {
                "group"
            };
            let both = peer.starts_with('!') || channel == "telegram" || peer.contains(":17");
            if !both {
                let key = format!("{channel}:bot:{other}:{peer}");
                assert_eq!(route(&key), None, "{key}");
            }
            // And no other channel.
            assert_eq!(route(&format!("discord:bot:{}:{peer}", words[0])), None);
        }
    }
}

#[test]
fn a_colon_makes_no_other_chat_of_a_key() {
    for key in [
        "msteams:direct:19:abc@thread.tacv2",
        "msteams:group:19:a_b@unq.gbl.spaces",
        "matrix:channel:dm:19:abc@thread.tacv2",
        "matrix:channel:!raum:server.org:heartbeat",
        "matrix:channel:!raum:heartbeat",
        "matrix:channel:!raum:heartbeat:$ev",
        "matrix:channel:!raum:server.org:active-memory:1",
        "matrix:supergroup:!raum:server.org",
        "matrix:channel:!raum:",
        "matrix:channel::server.org",
        "matrix:direct:#alias:server.org",
        "matrix:group:@user:server.org",
        "telegram:group:-42:heartbeat",
        "telegram:group:-42:topic:7:8",
        "telegram:group:-42:7:8",
        "telegram:supergroup:-42",
        "telegram:bot:supergroup:-42",
        "signal:group:uuid:0a-1b",
        "a2a:direct:peer:heartbeat",
        // Only Telegram has topics, and Feishu in a group.
        "feishu:direct:ou_1:topic:om_1",
        "feishu:bot:direct:ou_1:topic:om_1",
        "feishu:channel:oc_x:topic:om_1",
        "feishu:group:oc_x:direct-topic:7",
        "slack:group:c0123abcd:topic:7",
        "discord:channel:77:topic:7",
        // Not a channel in front.
        "direct:42",
        "dm:42",
        "main",
        "group:bot:direct:42",
        "dm:direct:42",
        "thread:bot:direct:42",
        "agent:other:direct:42",
        "supergroup:direct:42",
    ] {
        assert_eq!(route(key), None, "{key}");
    }
    names("feishu:group:oc_x:topic:om_1", ChatKind::Group, "", "oc_x");
    // The account is `direct`, and the peer has no colon.
    names("a2a:direct:direct:peer", ChatKind::Direct, "direct", "peer");
}

/// What the host writes behind a chat for a session of its own never is that chat.
#[test]
fn a_part_too_many_never_reaches_the_chat_in_front_of_it() {
    const SUFFIXES: [&str; 14] = [
        "heartbeat",
        "active-memory:active-memory-1",
        "active-memory:1",
        "run:0a-1",
        "guest:12",
        "skills:ab",
        "foo",
        "foo:bar",
        "sender:ou_1",
        "user:u1",
        "uuid:0a",
        "dm:usr_1",
        "account:a:team:t",
        "8448:1",
    ];
    for (channel, peer) in [
        ("telegram", "42"),
        ("matrix", "@user:server.org"),
        ("matrix", "!raum:server.org"),
        ("signal", "+4912"),
        ("slack", "u1"),
        ("slack", "d0123abcd"),
        ("feishu", "ou_1"),
        ("msteams", "0f-aad"),
        ("clickclack", "dm:usr_1"),
        ("a2a", "peer"),
        ("discord", "7"),
        ("tlon", "~ship"),
        ("email", "t-0aff"),
        ("buzz", "0aff"),
    ] {
        for account in ["", "bot:", "direct:", "dm:"] {
            for word in ["direct", "dm"] {
                let key = format!("agent:main:{channel}:{account}{word}:{peer}");
                let chat = ChatKey::from_session_key(&key);
                assert!(chat.is_known(), "{key}");
                for suffix in SUFFIXES {
                    let longer = ChatKey::from_session_key(&format!("{key}:{suffix}"));
                    assert_ne!(longer, chat, "{key}:{suffix}");
                }
                for suffix in ["heartbeat", "active-memory:1", "foo:bar"] {
                    let longer = ChatKey::from_session_key(&format!("{key}:{suffix}"));
                    assert!(!longer.is_known(), "{key}:{suffix}");
                }
            }
        }
    }
}

/// Every key of up to four parts from these words, against the rule written down once more.
#[test]
fn every_word_in_every_place_is_read_by_its_place() {
    const WORDS: [&str; 16] = [
        "main",
        "telegram",
        "matrix",
        "bot",
        "group",
        "channel",
        "supergroup",
        "direct",
        "dm",
        "thread",
        "topic",
        "direct-topic",
        "heartbeat",
        "42",
        "-42",
        "",
    ];
    const NO_CHANNEL: [&str; 8] = [
        "group",
        "channel",
        "supergroup",
        "direct",
        "dm",
        "thread",
        "topic",
        "direct-topic",
    ];
    let mut keys: Vec<Vec<&str>> = vec![Vec::new()];
    let mut named = 0;
    for _ in 0..4 {
        keys = keys
            .iter()
            .flat_map(|key| WORDS.map(|word| [key.as_slice(), &[word]].concat()))
            .collect();
        for key in &keys {
            let telegram = key[0] == "telegram";
            // `<chat>:<thread>` of the Telegram adapter is one id.
            let topic = matches!(key.as_slice(), [_, _, chat, "42"]
                if telegram && (*chat == "42" || (*chat == "-42" && kind(key[1]) != Some(ChatKind::Direct))));
            let expected = match key.as_slice() {
                [_, word, chat, thread] if topic && kind(word).is_some() => {
                    Some((*word, "", format!("{chat}:{thread}")))
                }
                [_, word, peer] => Some((*word, "", (*peer).to_owned())),
                [_, account, word, peer] if !account.is_empty() => {
                    Some((*word, *account, (*peer).to_owned()))
                }
                _ => None,
            };
            let expected = expected.and_then(|(word, account, peer)| {
                let kind = kind(word)?;
                let usable = !key[0].is_empty()
                    && !NO_CHANNEL.contains(&key[0])
                    && !peer.is_empty()
                    && !(telegram && kind == ChatKind::Direct && peer.starts_with('-'));
                usable.then(|| (kind, account.to_owned(), peer))
            });
            named += usize::from(expected.is_some());
            assert_eq!(route(&key.join(":")), expected, "{}", key.join(":"));
        }
    }
    assert!(named > 5_000, "{named}");
}
