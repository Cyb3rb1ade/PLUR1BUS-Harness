//! RS2-5: a card from before session keys comes up in the direct chat of the agent's owner, if it was there
//! before the takeover. Everybody else, and every other card without a key, is answered as before.
use super::*;
use crate::context::principal_key;
use std::collections::BTreeSet;

/// The newest card that both stores have was stored then.
const UNTIL: i64 = NOW - 500_000;
const TABLE: &str = "current/agent";

/// What the table holds: number, `sessionKey`, `origin`, the person it names, and when it was stored.
type Stored = (u32, Value, &'static str, String, i64);

fn cards() -> Vec<Stored> {
    let nobody = String::new;
    let old = UNTIL - 1_000;
    vec![
        (1, json!(ASKERS[0].key()), "dm", nobody(), NOW - 1_000),
        // From before the takeover, and nobody else is named.
        (2, json!(""), "dm", nobody(), old),
        (3, Value::Null, "DM ", nobody(), UNTIL),
        (4, json!(""), "dm", harness_user_principal("ann"), old),
        // Of somebody else. What a person was called before the principals of the Harness is another name.
        (
            5,
            json!(""),
            "dm",
            principal_key("telegram", "main-bot", "7001"),
            old,
        ),
        (6, json!(""), "dm", harness_user_principal("ben"), old),
        (7, json!(""), "dm", "ann".into(), old),
        // Stored since then: it could be from a group, which the Harness once wrote like this.
        (8, json!(""), "dm", nobody(), UNTIL + 1),
        (
            9,
            json!(""),
            "dm",
            harness_user_principal("ann"),
            NOW - 1_000,
        ),
        // It names a chat, or says something else.
        (10, json!("agent:agent:main"), "dm", nobody(), old),
        (11, json!(""), "group", nobody(), old),
        (12, json!(""), "", nobody(), old),
        (13, json!(""), "dream", nobody(), old),
        (14, json!(ASKERS[2].key()), "dm", nobody(), old),
    ]
}

/// A store with these cards alone. `until` is what the record of the takeover says about their age.
fn world(cards: &[Stored], until: Option<i64>) -> World {
    let world = World::new(&imported(), Some(0));
    let base = world.root().join("db");
    let identity = world.engine.embedding().identities().remove(0);
    let space = identity.space.unwrap();
    let width = space.dimension.as_u64().unwrap() as usize;
    let (_, identity_json, identity_id) = canonical_identity(&space).unwrap();
    let format = plugin_7293::Setup {
        identity_json: &identity_json,
        identity_id: &identity_id,
        dimension: width,
        workspace_identity: "",
        user_principal: "",
    };
    let row = |(number, key, origin, person, stored): &Stored| {
        let more = json!({"sessionKey":key,"origin":origin,"ownerUserId":person});
        let text = format!("Plum{number}x grows in row{number} of plot{number}.");
        let mut row = at(*number, &text, 0.1 + f64::from(*number) / 100., width, more);
        row.insert("createdAt".into(), json!(stored));
        row
    };
    let rows = cards.iter().map(row).collect::<Vec<_>>();
    fs::remove_dir_all(base.join(TABLE)).unwrap();
    plugin_7293::write_table(&base.join(TABLE), &format, false, &rows);
    let shared = shared(world.root()).to_str().unwrap().replace('\\', "/");
    let mut record = json!({"schemaVersion":1,"at":NOW,"tables":[TABLE, shared],"deletions":[],
        "verdictLines":0});
    if let Some(until) = until {
        record["cardsUntil"] = json!({TABLE:until});
    }
    say(&base, &record);
    world
}

fn belongs_to(world: &World, person: &str) {
    let agent = "agent".parse().unwrap();
    world
        .host
        .set_agent_owner(&agent, &harness_user_principal(person));
}

/// The cards in the answer, wherever they stand in it.
fn told(world: &World, principal: &Value) -> BTreeSet<u32> {
    let user = json!({"origin":"user","background":false});
    let answer = world.ask(principal, &user, "on").unwrap();
    assert_eq!(answer["degraded"], Value::Null, "{answer}");
    let answer = answer.to_string();
    let names = |number: &u32| {
        let there = answer.contains(&format!("Plum{number}x"));
        assert_eq!(
            there,
            answer.contains(&card_id(*number)),
            "{number}: {answer}"
        );
        there
    };
    (1..=14).filter(names).collect()
}
fn set(numbers: &[u32]) -> BTreeSet<u32> {
    numbers.iter().copied().collect()
}

#[test]
fn the_owner_reads_the_cards_from_before_session_keys() {
    let world = world(&cards(), Some(UNTIL));
    let ask = |asker: Asker| told(&world, &asker.principal(world.root()));
    // As long as the host names nobody, only what the chat said itself.
    assert_eq!(ask(ASKERS[0]), set(&[1]));
    belongs_to(&world, "ann");
    let before = world.host.owner_asks();
    assert_eq!(ask(ASKERS[0]), set(&[1, 2, 3, 4]));
    assert_eq!(world.host.owner_asks(), before + 1, "once for a recall");
    // With another bot of the same agent.
    assert_eq!(ask(ASKERS[1]), set(&[2, 3, 4]));
    // Another person is not the owner, whatever they ask.
    assert_eq!(ask(ASKERS[2]), set(&[14]));
    // The agent has changed hands.
    belongs_to(&world, "ben");
    assert_eq!(ask(ASKERS[0]), set(&[1]));
    assert_eq!(ask(ASKERS[2]), set(&[2, 3, 6, 14]));
}

/// The terminal is nobody's own chat, and in all others the table stays shut.
#[test]
fn only_a_direct_chat_with_the_owner_opens_them() {
    let world = world(&cards(), Some(UNTIL));
    belongs_to(&world, "ann");
    let user = json!({"origin":"user","background":false});
    let own = ASKERS[0].principal(world.root());
    let with = |channel: &str, account: &str, id: &str, kind: &str| {
        let mut principal = own.clone();
        principal["channel"] = json!(channel);
        principal["accountId"] = json!(account);
        principal["chat"] = json!({"id":id,"kind":kind});
        principal
    };
    let before = world.host.owner_asks();
    for principal in [
        with("cli", "machine", "cli:ann", "direct"),
        // A name, the room of a direct chat, and the id of a group.
        with("telegram", "100001", "ann", "direct"),
        with("discord", "42", "7001", "direct"),
        with("slack", "u0bot", "D07001AB", "direct"),
        with("telegram", "100001", "-7001", "direct"),
    ] {
        assert_eq!(told(&world, &principal), set(&[]), "{principal}");
    }
    let group = with("telegram", "100001", "-100500", "group");
    let job = json!({"origin":"user","background":true});
    for (principal, agent) in [(&group, &user), (&own, &job)] {
        let refused = world.ask(principal, agent, "off").unwrap_err();
        assert_eq!(refused.reason, LOCKED, "{principal}");
    }
    assert_eq!(world.host.owner_asks(), before, "nobody had to answer");
}

/// Without a word about their age, or without such cards, nothing changes and the host is not asked.
#[test]
fn a_card_whose_age_nobody_knows_stays_back() {
    for (cards, until) in [
        (cards(), None),
        (cards(), Some(1)),
        // The first and the last one name their chat.
        (vec![cards().remove(0), cards().remove(13)], Some(NOW)),
    ] {
        let world = world(&cards, until);
        belongs_to(&world, "ann");
        let own = ASKERS[0].principal(world.root());
        assert_eq!(told(&world, &own), set(&[1]), "{until:?}");
        let asked = world.host.owner_asks();
        assert!(asked == 0 || until == Some(1), "{until:?}: {asked}");
    }
}
