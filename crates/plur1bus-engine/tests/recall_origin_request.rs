//! RS2-1: the chat of a request, read from a proved principal, against the chat origin of stored cards.
#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::panic,
        reason = "tests stop when the port disagrees with a stated decision"
    )
)]

#[path = "recall_support.rs"]
mod support;

use plur1bus_engine::context::{RequestContext, RouteVocabulary};
use plur1bus_engine::contract::{AgentContext, Principal};
use plur1bus_engine::recall::origin::{relation, ChatKind, Relation, RequestChat, RowOrigin};
use serde_json::json;
use support::TestHost;

fn principal(channel: &str, account: &str, chat: (&str, &str), trust: &str) -> Principal {
    let user = format!("user:v1:{}", "ab".repeat(32));
    let mut value = json!({
        "agentId": "alpha", "workspace": "workspace:v1:main", "channel": channel, "accountId": account, "chat": { "id": chat.0, "kind": chat.1 }, "trust": trust,
    });
    if trust == "proved" {
        value["user"] = json!(user);
    }
    serde_json::from_value(value).unwrap()
}

fn request_chat(principal: &Principal) -> RequestChat {
    request_chat_with(principal, &RouteVocabulary::seeded())
}

fn request_chat_with(principal: &Principal, vocabulary: &RouteVocabulary) -> RequestChat {
    let scratch = tempfile::tempdir().unwrap();
    let host = TestHost::new(scratch.path().to_path_buf());
    let agent: AgentContext =
        serde_json::from_value(json!({ "origin": "user", "background": false })).unwrap();
    let context = RequestContext::build_with(principal, &agent, &host, vocabulary).unwrap();
    RequestChat::from_request(&context)
}

fn proved(channel: &str, account: &str, id: &str, kind: &str) -> RequestChat {
    request_chat(&principal(channel, account, (id, kind), "proved"))
}

fn rel(session_key: &str, origin: &str, request: &RequestChat) -> Relation {
    relation(&RowOrigin::new(session_key, origin), request, None)
}

const PLUGIN_DIRECT: &str = "agent:main:telegram:default:direct:55736530:thread:55736530:64934";
const PLUGIN_GROUP: &str = "agent:main:telegram:default:group:-1001234567";

#[test]
fn a_proved_direct_request_is_a_direct_chat_of_its_bot_account() {
    let chat = proved("telegram", "default", "55736530", "direct");
    assert_eq!(chat.kind(), ChatKind::Direct);
    assert_eq!(chat.as_str(), "telegram:default:direct:55736530");
    // The plugin's thread form of the same chat is the same chat.
    assert_eq!(rel(PLUGIN_DIRECT, "dm", &chat), Relation::SameChat);
    // Another bot account is another chat.
    let other = proved("telegram", "second", "55736530", "direct");
    assert_eq!(rel(PLUGIN_DIRECT, "dm", &other), Relation::ForeignDirect);
    // `dm` and `direct` are the same kind.
    assert_eq!(proved("telegram", "default", "55736530", "dm"), chat);
}

#[test]
fn a_proved_group_request_ignores_the_bot_account() {
    let first = proved("telegram", "default", "-1001234567", "group");
    let second = proved("telegram", "other-bot", "-1001234567", "group");
    assert_eq!(first, second);
    assert_eq!(first.kind(), ChatKind::Group);
    assert_eq!(first.as_str(), "telegram:group:-1001234567");
    assert_eq!(rel(PLUGIN_GROUP, "group", &first), Relation::SameChat);
    assert_eq!(rel(PLUGIN_GROUP, "group", &second), Relation::SameChat);
    // A group card read in a direct chat.
    let direct = proved("telegram", "default", "55736530", "direct");
    assert_eq!(rel(PLUGIN_GROUP, "group", &direct), Relation::GroupInDirect);
}

#[test]
fn the_raw_chat_kind_keeps_a_channel_apart_from_a_group() {
    // `c-77` is no id Discord gives, so nothing says that it names one chat only (RS2-12a).
    let channel = proved("discord", "bot", "c-77", "channel");
    assert_eq!(channel.kind(), ChatKind::Channel);
    assert_eq!(channel.as_str(), "discord:channel:c-77");
    let group = proved("discord", "bot", "c-77", "group");
    assert_eq!(group.as_str(), "discord:group:c-77");
    assert_ne!(channel, group);
    assert_eq!(
        rel("agent:main:discord:bot:channel:c-77", "group", &channel),
        Relation::SameChat
    );
    assert_eq!(
        rel("agent:main:discord:bot:channel:c-77", "group", &group),
        Relation::OtherGroup
    );
}

#[test]
fn identity_text_is_trimmed_and_lower_cased_like_the_plugin_key() {
    let chat = proved("telegram", " Default ", " ÄBC:Room ", "group");
    assert_eq!(chat.as_str(), "telegram:group:äbc:room");
    let direct = proved("telegram", " Default ", " ÄBC ", "direct");
    assert_eq!(direct.as_str(), "telegram:default:direct:äbc");
}

#[test]
fn an_unproved_or_unusable_request_names_no_chat() {
    let inferred = principal("telegram", "default", ("55736530", "direct"), "inferred");
    let none = request_chat(&inferred);
    assert!(!none.is_known(), "{none:?}");
    for (channel, account, id) in [
        ("telegram", "default", ""),
        ("telegram", "default", "   "),
        // A colon in the account would let one direct key read as another provider or account.
        ("telegram", "de:fault", "55736530"),
        // A channel outside the route vocabulary is not proved, so it names no chat.
        ("no-such-channel", "default", "55736530"),
    ] {
        assert!(
            !proved(channel, account, id, "direct").is_known(),
            "{channel} {account} {id:?}"
        );
    }
    // A group key has no account part, so the account text cannot disturb it.
    assert_eq!(
        proved("telegram", "de:fault", "55736530", "group"),
        proved("telegram", "x", "55736530", "group")
    );
    // An unknown request chat sees every keyed card as foreign.
    for (key, origin, expected) in [
        (PLUGIN_DIRECT, "dm", Relation::ForeignDirect),
        (PLUGIN_GROUP, "group", Relation::OtherGroup),
        ("", "dm", Relation::Unknown),
    ] {
        assert_eq!(rel(key, origin, &none), expected);
    }
}

/// V3: what the Core sends as `chat.id` is the adapter's `chatId`. These are the forms of
/// `packages/channels-*/src/channel.ts`. Equality with a plugin peer holds only where the
/// text is the same, apart from the thread suffix of the adapter: since RS2-12a it is read as the
/// chat it belongs to, where it has exactly the form the adapter writes. Any other suffix stays part
/// of the id and errs towards foreign.
#[test]
fn an_adapter_thread_suffix_in_the_chat_id_matches_its_parent_chat_only() {
    // Telegram forum topic: `<chat>:<message_thread_id>`.
    let topic = proved("telegram", "default", "-1001234567:77", "group");
    assert_eq!(rel(PLUGIN_GROUP, "group", &topic), Relation::SameChat);
    let plain = proved("telegram", "default", "-1001234567", "group");
    assert_eq!(rel(PLUGIN_GROUP, "group", &plain), Relation::SameChat);
    for other in ["-1001234568:77", "-1001234567:x", "-1001234567:77:1"] {
        let other = proved("telegram", "default", other, "group");
        assert_eq!(rel(PLUGIN_GROUP, "group", &other), Relation::OtherGroup);
    }
    // Slack thread: `<channel>:<thread_ts>`.
    let slack = "agent:main:slack:bot:group:c0123abcd";
    let thread = proved("slack", "bot", "C0123ABCD:1700000000.000100", "group");
    assert_eq!(rel(slack, "group", &thread), Relation::SameChat);
    for other in ["C0123ABCE:1700000000.000100", "C0123ABCD:1700000000"] {
        let other = proved("slack", "bot", other, "group");
        assert_eq!(rel(slack, "group", &other), Relation::OtherGroup);
    }
    // Discord direct chats are a DM channel id in the Harness; a plugin peer is another text.
    let dm = proved("discord", "123456789", "998877", "direct");
    assert_eq!(
        rel("agent:main:discord:default:direct:112233", "dm", &dm),
        Relation::ForeignDirect
    );
}

#[test]
fn only_a_proved_direct_chat_of_a_person_surface_can_carry_an_owner_proof() {
    assert!(proved("telegram", "default", "55736530", "direct").owner_direct_eligible());
    assert!(!proved("telegram", "default", "-100", "group").owner_direct_eligible());
    assert!(!proved("discord", "bot", "c", "channel").owner_direct_eligible());
    assert!(!proved("cli", "default", "cli:alpha", "direct").owner_direct_eligible());
}

/// R-RS2-g: a direct request without a bot account names no chat.
#[test]
fn a_direct_request_without_an_account_names_no_chat() {
    // The user principal needs an account; an inferred-free, userless claim does not.
    let mut claim = serde_json::to_value(principal(
        "telegram",
        "default",
        ("55736530", "direct"),
        "proved",
    ))
    .unwrap();
    claim.as_object_mut().unwrap().remove("user");
    claim["accountId"] = json!("");
    let chat = request_chat(&serde_json::from_value(claim).unwrap());
    assert!(!chat.is_known(), "{chat:?}");
    assert_eq!(
        rel("agent:main:telegram:direct:55736530", "dm", &chat),
        Relation::ForeignDirect
    );
}

/// R-RS2-q: chats are compared by their parts. A direct chat of an account called `group` has the
/// same key text as a group of the peer `direct:<id>`, which no channel has.
#[test]
fn chats_are_compared_by_their_parts_not_by_key_text() {
    let direct = proved("telegram", "group", "55", "direct");
    let group = proved("telegram", "default", "direct:55", "group");
    assert_eq!(direct.as_str(), group.as_str());
    assert_ne!(direct, group);
    let key = "agent:main:telegram:group:direct:55";
    assert_eq!(rel(key, "dm", &direct), Relation::SameChat);
    assert_eq!(rel(key, "dm", &group), Relation::ForeignDirect);
    // With an account in front there is one part too many.
    let key = "agent:main:telegram:default:group:direct:55";
    for request in [&direct, &group] {
        assert_eq!(rel(key, "group", request), Relation::Unknown);
    }
}

/// H5: a provider with a colon could read as another provider and account.
#[test]
fn a_provider_with_a_colon_names_no_chat() {
    let vocabulary = RouteVocabulary::seeded();
    assert_eq!(vocabulary.register("tele:gram").unwrap(), "tele:gram");
    let chat = request_chat_with(
        &principal("tele:gram", "default", ("55736530", "direct"), "proved"),
        &vocabulary,
    );
    assert!(!chat.is_known(), "{chat:?}");
}

/// R-RS2-i: a command-line request is proved where the surface is registered, and still carries no
/// owner proof.
#[test]
fn a_proved_command_line_request_is_not_eligible_for_an_owner_proof() {
    let vocabulary = RouteVocabulary::seeded();
    let name = vocabulary.register("cli").unwrap();
    let chat = request_chat_with(
        &principal(&name, "default", ("cli:alpha", "direct"), "proved"),
        &vocabulary,
    );
    assert!(chat.is_known(), "{chat:?}");
    assert!(!chat.owner_direct_eligible());
}
