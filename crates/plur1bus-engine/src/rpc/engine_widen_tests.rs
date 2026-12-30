//! D142-2: the switches that let recall find more (`recall::widen`), through the real entries.
//!
//! One card in each store is brought by the switch and by nothing else. It comes without a flaw, and with one it stays
//! away: of another chat and not released, of another agent, forgotten, expired. So it is the check that keeps it back.

use super::*;

/// Another thread of the asking chat: the same chat for the origin check, another stored text for a switch.
const OWN_BESIDE: &str = "agent:agent:telegram:bot:direct:alpha:thread:alpha:8";
const NEWEST: i64 = 1_768_305_000_000;
const MINUTE: i64 = 60_000;

/// What a store holds and what turns the switch on.
struct Scenario {
    name: &'static str,
    recall: Value,
    query: &'static str,
    cards: Vec<Card>,
    /// Where a card stands in time and for the search.
    place: fn(u128, &mut MemoryRow),
    /// The card that only the switch brings.
    added: u128,
}

/// A card the vector search does not find.
fn unlike(row: &mut MemoryRow) {
    row.vector[2] += 10.;
}

/// Every switch, with the conversation it adds from in this chat.
fn scenarios(chat: &'static str) -> [Scenario; 3] {
    let said = |number, text| Card(number, text, chat, "dm", "banal", "llm");
    let mut crowd = [1, 2, 3]
        .map(|number| said(number, "Banal bicycle note"))
        .to_vec();
    crowd.extend((4..=60).map(|number| Card(number, "Own orchard note", OWN_BESIDE, "dm", "", "")));
    crowd.push(said(150, "The archive of the project"));
    [
        Scenario {
            name: "neighborExpansion",
            recall: json!({"neighborExpansion":{"enabled":true}}),
            query: "When does the plumber come?",
            cards: vec![
                said(1, "When does the plumber come?"),
                said(2, "Thursday at nine"),
            ],
            place: |number, row| {
                row.created_at = (NEWEST + number as i64 * MINUTE).into();
                if number == 2 {
                    unlike(row);
                }
            },
            added: 2,
        },
        Scenario {
            name: "scopeArm",
            recall: json!({"scopeArm":{"enabled":true}}),
            query: QUERY,
            cards: crowd,
            place: |_, _| {},
            added: 150,
        },
        Scenario {
            name: "lexicalArm.germanVariants",
            recall: json!({"hybridEnabled":true,"lexicalArm":{"germanVariants":true}}),
            query: "Was kostet die Fahrradreparatur?",
            cards: vec![said(1, "Reparatur am Fahrrad: vierzig")],
            place: |_, row| unlike(row),
            added: 1,
        },
    ]
}

/// The settings of a scenario, in this mode of the origin check, with its switch on or left alone.
fn settings(scenario: &Scenario, mode: &str, on: bool) -> Value {
    let mut config = weighting(mode);
    let switches = scenario.recall.as_object().unwrap();
    for (name, value) in switches {
        if on || name == "hybridEnabled" {
            config["recall"][name] = value.clone();
        }
    }
    config
}

impl Scenario {
    fn store(&self, config: &Value, edit: &dyn Fn(u128, &mut MemoryRow)) -> Fixture {
        plugin_in_bulk(config, &self.cards, &|number, row| {
            (self.place)(number, row);
            edit(number, row);
        })
    }

    fn asks(&self, fixture: &Fixture) -> Value {
        let mut request = fixture.direct();
        request["query"]["query"] = json!(self.query);
        request
    }

    fn served(&self, fixture: &Fixture) -> Vec<u128> {
        without_read_lock(|| fixture.served("recall", &self.asks(fixture)))
    }
}

/// The reason each switch is there: a card that fits and that recall does not bring by itself. The comparison sees the
/// same cards as the block.
#[test]
fn each_switch_brings_a_card_that_stays_away_without_it() {
    for scenario in scenarios(OWN) {
        for mode in ["shadow", "active"] {
            let on = scenario.store(&settings(&scenario, mode, true), &|_, _| {});
            let with = scenario.served(&on);
            let name = scenario.name;
            assert!(with.contains(&scenario.added), "{name} {mode}: {with:?}");
            let compared = without_read_lock(|| on.served("compare", &scenario.asks(&on)));
            assert_eq!(compared, with, "{name} {mode}");
            let off = scenario.store(&settings(&scenario, mode, false), &|_, _| {});
            let without = scenario.served(&off);
            assert!(
                !without.contains(&scenario.added),
                "{name} {mode}: {without:?}"
            );
            assert!(with.len() <= 12, "{name} {mode}: {with:?}");
        }
    }
}

/// The conversation is one of another chat, and its first cards are released. The one a switch would add is not. That
/// holds in `shadow` too, where recall itself still serves such a card.
#[test]
fn no_switch_brings_a_card_of_another_chat_that_nobody_released() {
    for scenario in scenarios(OTHER_DIRECT) {
        for mode in ["shadow", "active"] {
            let config = settings(&scenario, mode, true);
            let released = scenario.store(&config, &|_, _| {});
            let (name, added) = (scenario.name, scenario.added);
            let served = scenario.served(&released);
            // A released card is ranked down where the check is applied, and nothing reserves it a place.
            let crowded_out = name == "scopeArm" && mode == "active";
            assert_eq!(
                served.contains(&added),
                !crowded_out,
                "{name} {mode}: {served:?}"
            );
            for (level, source) in [("", ""), ("confidential", "llm"), ("personal", "manual")] {
                let fixture = scenario.store(&config, &|_, _| {});
                sql_update(&fixture, added, "sensitivity", level);
                sql_update(&fixture, added, "sensitivitySource", source);
                let served = scenario.served(&fixture);
                assert!(
                    !served.contains(&added),
                    "{name} {mode} {level}: {served:?}"
                );
            }
        }
    }
}

/// A name, and what it does to a card.
type Flaw<'a> = (&'a str, &'a dyn Fn(&mut MemoryRow));

/// The other checks of a hit, on a card of the asking chat.
#[test]
fn no_switch_brings_a_card_that_is_refused_forgotten_or_expired() {
    for scenario in scenarios(OWN) {
        let (name, added) = (scenario.name, scenario.added);
        let config = settings(&scenario, "shadow", true);
        let flaws: [Flaw<'_>; 3] = [
            ("another agent", &|row| row.agent_id = "someone-else".into()),
            ("expired", &|row| {
                row.expires_at = 1_768_000_000_000_i64.into()
            }),
            ("not active", &|row| row.status = "superseded".into()),
        ];
        for (flaw, make) in flaws {
            let fixture = scenario.store(&config, &|number, row| {
                if number == added {
                    make(row);
                }
            });
            let served = scenario.served(&fixture);
            assert!(!served.contains(&added), "{name} {flaw}: {served:?}");
        }
        let fixture = scenario.store(&config, &|_, _| {});
        let row = table(&fixture, OpenMode::ReadOnly).get(&id(added)).unwrap();
        forget_in_registry(&fixture, &row.unwrap());
        let served = scenario.served(&fixture);
        assert!(!served.contains(&added), "{name} forgotten: {served:?}");
    }
}

/// Everything off, and nothing said: the same bytes, the same stages.
#[test]
fn switched_off_nothing_changes() {
    let off = json!({"neighborExpansion":{"enabled":false},"scopeArm":{"enabled":false},
        "lexicalArm":{"germanVariants":false},"temporalSoftBoost":0,"adaptiveWidth":{"mode":"off"}});
    for scenario in scenarios(OWN) {
        let answer = |extra: &Value| {
            let mut config = settings(&scenario, "active", false);
            for (name, value) in extra.as_object().unwrap() {
                config["recall"][name] = value.clone();
            }
            let fixture = scenario.store(&config, &|_, _| {});
            let mut answer = without_read_lock(|| {
                fixture
                    .call("engine.recall", &scenario.asks(&fixture))
                    .unwrap()
            });
            let timing = answer.as_object_mut().unwrap().remove("timing").unwrap();
            assert_eq!(timing["phases"]["additions"], Value::Null);
            let phases = timing["namespacePhases"].as_array().unwrap();
            let names = phases.iter().map(|phase| phase["phase"].clone());
            // The scratch folder is another one each time.
            let bytes = answer
                .to_string()
                .replace(fixture.root.to_str().unwrap(), "ROOT");
            (bytes, names.collect::<Vec<_>>())
        };
        let (bytes, stages) = answer(&json!({}));
        assert_eq!(stages.len(), 13, "{stages:?}");
        assert_eq!(answer(&off), (bytes, stages), "{}", scenario.name);
    }
}

/// A table that cannot be read ends the addition and not the recall, and the answer says so.
#[test]
fn an_addition_that_fails_leaves_the_rest_and_a_note() {
    use crate::store::lance::chat_evidence::faults;
    for scenario in &scenarios(OWN)[..2] {
        let config = settings(scenario, "shadow", true);
        let fixture = scenario.store(&config, &|_, _| {});
        faults::make_unreadable(&fixture.root.join("db/current/agent"));
        let answer = without_read_lock(|| {
            fixture
                .call("engine.recall", &scenario.asks(&fixture))
                .unwrap()
        });
        assert_eq!(answer["degraded"], Value::Null);
        let served = rendered(&answer);
        assert_eq!(served[0], 1);
        assert!(!served.contains(&scenario.added), "{served:?}");
        let notes = &answer["timing"]["phases"]["additions"];
        assert_eq!(notes[0]["cause"], "failed", "{notes}");
    }
}

/// A table that does not answer in time does not hold up the recall, and what came of it is not used.
#[test]
fn an_addition_out_of_time_brings_nothing_and_says_so() {
    use crate::recall::{
        control::RecallControl,
        widen::notes::{Addition, Cause},
    };
    let fixture = plugin(&weighting("shadow"), &CASES[..2]);
    let store = table(&fixture, OpenMode::ReadOnly);
    let mut control = RecallControl::unbounded();
    let mut chats = |limit| {
        let read = || store.sessions_of(&[&id(1), &id(2)]);
        let found = control.addition(Addition::Neighbors, limit, read);
        let causes = control.notes.iter().map(|note| note.cause);
        (found.len(), causes.collect::<Vec<_>>())
    };
    assert_eq!(chats(Duration::from_secs(60)), (2, vec![]));
    assert_eq!(chats(Duration::ZERO), (0, vec![Cause::TimeLimit]));
}

/// `window`, the order of an answer, and what a neighbour is: the next message of the same chat, however many cards it
/// was cut into, and never one that is days away.
#[test]
fn neighbors_are_the_next_messages_of_the_same_chat() {
    let said = |number, text, chat| Card(number, text, chat, "dm", "", "");
    let cards = [
        said(1, "When does the plumber come?", OWN),
        said(2, "Thursday at nine", OWN),
        said(3, "And the parcel?", OWN),
        said(4, "I will ask the neighbour", OWN),
        said(5, "Good morning", OWN),
        said(6, "In another thread", OWN_BESIDE),
        said(7, "Last week", OWN),
    ];
    let place = |number: u128, row: &mut MemoryRow| {
        let minutes = match number {
            1 => 0,
            2 => 1,
            3 => 2,
            4 => 3,
            5 => -2,
            6 => -1,
            _ => -7 * 24 * 60,
        };
        row.created_at = (NEWEST + minutes * MINUTE).into();
        if number != 1 {
            unlike(row);
        }
    };
    for (window, expected) in [(1, vec![1, 5, 2]), (2, vec![1, 5, 2, 3])] {
        let mut config = weighting("active");
        config["recall"]["neighborExpansion"] = json!({"enabled":true,"window":window});
        let fixture = plugin_with(&config, &cards, &place);
        let served = without_read_lock(|| fixture.served("recall", &fixture.direct()));
        assert_eq!(served, expected, "{window}");
    }
}

/// `temporalSoftBoost`: a card from outside of the named period stays, one from inside stands higher than it would, and
/// what the search may not show it still does not show.
#[test]
fn a_named_period_lifts_its_cards_and_leaves_out_no_other() {
    let said = |number, chat| Card(number, "The concert is on Friday", chat, "dm", "", "");
    let cards = [said(1, OWN), said(2, OWN), said(3, OTHER_DIRECT)];
    let place = |number: u128, row: &mut MemoryRow| {
        // The fixture's clock stands at a Tuesday. The second card is from the Friday before.
        let days = if number == 2 { -4 } else { -16 };
        row.created_at = (NEWEST + days * 24 * 60 * MINUTE).into();
        if number == 2 {
            row.vector[1] += 0.15;
        }
    };
    for (boost, mode, expected) in [
        (0., "shadow", vec![2]),
        (0.08, "shadow", vec![2, 1, 3]),
        (0.08, "active", vec![2, 1]),
        (0.001, "active", vec![1, 2]),
    ] {
        let mut config = weighting(mode);
        config["recall"]["temporalSoftBoost"] = json!(boost);
        let fixture = plugin_with(&config, &cards, &place);
        let mut request = fixture.direct();
        request["query"]["query"] = json!("When do the doors open on Friday?");
        let served = without_read_lock(|| fixture.served("recall", &request));
        assert_eq!(served, expected, "{boost} {mode}");
    }
}

/// Finds every card equally good.
struct AllAlike;
impl crate::embedding::Reranker for AllAlike {
    fn rerank(
        &self,
        _: &str,
        docs: &[String],
        _: usize,
        _: &Cancel,
    ) -> Result<Vec<RerankHit>, crate::embedding::RerankError> {
        let hit = |at: usize| RerankHit {
            index: (at as u64).into(),
            score: serde_json::Number::from_f64(0.9).unwrap(),
        };
        Ok((0..docs.len()).map(hit).collect())
    }
    fn empty_result_is_valid(&self) -> bool {
        false
    }
}

/// `adaptiveWidth`: where many more cards are as good, the answer takes them too and says so to its reader. It takes none
/// of another chat that nobody released, also where recall still serves such cards among its usual ones.
#[test]
fn an_answer_with_many_good_cards_grows_and_stays_within_its_chat() {
    let mut cards = (1..=11)
        .map(|number| Card(number, "Own orchard note", OWN, "dm", "", ""))
        .collect::<Vec<_>>();
    cards.extend(
        (12..=20).map(|number| Card(number, "Sealed cellar note", OTHER_DIRECT, "dm", "", "")),
    );
    cards.push(Card(
        21,
        "Banal bicycle note",
        OTHER_DIRECT,
        "dm",
        "banal",
        "llm",
    ));
    cards.extend((22..=30).map(|number| Card(number, "Own orchard note", OWN, "dm", "", "")));
    let usual = (1..=12).collect::<Vec<u128>>();
    let own = (1..=11).chain(22..=30).collect::<Vec<u128>>();
    let with_released = (1..=12).chain(21..=30).collect::<Vec<u128>>();
    for (width, mode, expected, grows_to) in [
        (json!("off"), "shadow", usual.clone(), None),
        (json!("shadow"), "shadow", usual.clone(), Some(30)),
        (json!("on"), "shadow", with_released, Some(22)),
        // The released card is ranked down, and then it is not as good as the others.
        (json!("on"), "active", own, Some(20)),
    ] {
        let mut config = weighting(mode);
        config["recall"]["adaptiveWidth"] = json!({ "mode": width });
        let mut fixture = plugin_in_bulk(&config, &cards, &|_, _| {});
        let identity = fixture.engine.embedding().identities().remove(0);
        let space = identity.space.clone().unwrap();
        let size = space.dimension.as_u64().unwrap() as usize;
        fixture.engine.embedding = Arc::new(
            Service::new(
                Seam::FlatEmbedder.embedder(size, &space).unwrap(),
                Some(Box::new(AllAlike)),
                identity,
                None,
                ServiceOptions::default(),
            )
            .unwrap(),
        );
        let mut request = fixture.direct();
        request["options"]["reranker"] = json!("on");
        let answer = without_read_lock(|| fixture.call("engine.recall", &request).unwrap());
        assert_eq!(rendered(&answer), expected, "{width} {mode}");
        let said = &answer["timing"]["phases"]["adaptiveWidth"];
        assert_eq!(said["to"].as_u64(), grows_to, "{said}");
        let grown = expected.len() > 12;
        assert_eq!(
            memories(&answer).contains("SCOPE CHECK"),
            grown,
            "{width} {mode}"
        );
    }
}
