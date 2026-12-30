//! What a card stores reads back as the chat that made it, or as no chat.
use super::{
    chat::{ChatKind, RequestChat},
    relation::{relation, Relation, RowOrigin},
    stamp::CardOrigin,
};
use crate::{
    context::{harness_user_principal, RequestContext, RouteVocabulary},
    contract::testing::FakeHost,
};
use serde_json::json;

/// Channel, account, chat id, chat kind.
pub(super) type Asked = (&'static str, &'static str, &'static str, &'static str);

pub(super) fn request((channel, account, id, kind): Asked, trust: &str) -> RequestContext {
    let host = FakeHost::new(
        "/nowhere".into(),
        serde_json::from_value(json!({})).unwrap(),
    );
    let vocabulary = RouteVocabulary::seeded();
    // The Core registers its channels; three more are known from the start.
    for name in ["cli", "matrix", "signal", "email", "loopback"] {
        vocabulary.register(name).unwrap();
    }
    let mut principal = json!({"agentId":"Main","workspace":"workspace:v1:fixture",
        "channel":channel,"accountId":account,"chat":{"id":id,"kind":kind},"trust":trust});
    if !account.is_empty() {
        principal["user"] = json!(harness_user_principal("somebody"));
    }
    let context = RequestContext::build_with(
        &serde_json::from_value(principal).unwrap(),
        &serde_json::from_value(json!({"origin":"user","background":false})).unwrap(),
        &host,
        &vocabulary,
    )
    .unwrap();
    // A fixture the context does not prove would test nothing.
    assert_eq!(context.trust(), trust, "{channel} {account} {id} {kind}");
    context
}

/// The request, its key without the agent in front (empty: none), and its `origin`.
const CASES: [(Asked, &str, &str); 23] = [
    (
        ("telegram", "bot", "alpha", "direct"),
        "telegram:bot:direct:alpha",
        "dm",
    ),
    (
        ("telegram", "bot", "alpha", "dm"),
        "telegram:bot:direct:alpha",
        "dm",
    ),
    (
        ("Telegram", "Bot", "Alpha", "direct"),
        "telegram:bot:direct:alpha",
        "dm",
    ),
    (
        ("telegram", "second", "alpha", "direct"),
        "telegram:second:direct:alpha",
        "dm",
    ),
    (
        ("telegram", "bot", "garden", "group"),
        "telegram:group:garden",
        "group",
    ),
    (
        ("telegram", "", "garden", "group"),
        "telegram:group:garden",
        "group",
    ),
    (
        ("telegram", "bot", "garden", "channel"),
        "telegram:channel:garden",
        "group",
    ),
    (
        ("cli", "machine", "cli:os-user", "direct"),
        "cli:machine:direct:cli:os-user",
        "dm",
    ),
    // The thread of an adapter is part of its chat id and stays there.
    (
        ("telegram", "bot", "-100:45", "group"),
        "telegram:group:-100:45",
        "group",
    ),
    // An account may be called like a word of the key.
    (
        ("telegram", "direct", "alpha", "direct"),
        "telegram:direct:direct:alpha",
        "dm",
    ),
    (
        ("telegram", "group", "alpha", "direct"),
        "telegram:group:direct:alpha",
        "dm",
    ),
    (
        ("telegram", "channel", "alpha", "direct"),
        "telegram:channel:direct:alpha",
        "dm",
    ),
    (
        ("telegram", "thread", "alpha", "direct"),
        "telegram:thread:direct:alpha",
        "dm",
    ),
    // These would read back as another chat, or as none.
    (("telegram", "bot", "direct:alpha", "group"), "", "group"),
    (("telegram", "bot", "alpha:topic:", "direct"), "", "dm"),
    (("telegram", "bot", "alpha:thread:7", "direct"), "", "dm"),
    (("telegram", "bot", "alpha:thread:", "direct"), "", "dm"),
    (("telegram", "bot", "garden:topic:9", "group"), "", "group"),
    (
        ("telegram", "bot", "garden:thread:1:topic:9", "channel"),
        "",
        "group",
    ),
    // No chat can be named, so none is; the kind of chat is proved all the same.
    (("telegram", "bot:two", "alpha", "direct"), "", "dm"),
    (("telegram", "", "alpha", "direct"), "", "dm"),
    (("telegram", "bot", "", "direct"), "", "dm"),
    (("telegram", "bot", "", "group"), "", "group"),
];

#[test]
fn a_key_is_stored_only_if_it_reads_back_as_this_chat() {
    for (asked, key, word) in CASES {
        let origin = CardOrigin::of(&request(asked, "proved"));
        let expected = match key {
            "" => String::new(),
            key => format!("agent:main:{key}"),
        };
        assert_eq!(origin.session_key(), expected, "{asked:?}");
        assert_eq!(origin.word(), word, "{asked:?}");
    }
}

/// Every card against every request: the same chat only where the chats are the same one.
#[test]
fn no_card_reads_as_a_card_of_another_chat() {
    for (made, _, _) in CASES {
        let context = request(made, "proved");
        let origin = CardOrigin::of(&context);
        let row = RowOrigin::new(origin.session_key(), origin.word());
        let own = RequestChat::from_request(&context);
        for (asked, _, _) in CASES {
            let chat = RequestChat::from_request(&request(asked, "proved"));
            let same = !origin.session_key().is_empty() && own == chat;
            assert_eq!(
                relation(&row, &chat, None) == Relation::SameChat,
                same,
                "{made:?} read in {asked:?}"
            );
        }
    }
}

#[test]
fn an_inferred_request_stores_nothing_and_reads_as_unknown() {
    for (asked, _, _) in CASES {
        let origin = CardOrigin::of(&request(asked, "inferred"));
        assert_eq!((origin.session_key(), origin.word()), ("", ""), "{asked:?}");
        let row = RowOrigin::new("", "");
        let chat = RequestChat::from_request(&request(asked, "proved"));
        assert_eq!(relation(&row, &chat, None), Relation::Unknown);
    }
    assert_eq!(
        ChatKind::proved(&request(CASES[0].0, "inferred")),
        ChatKind::Unknown
    );
}
