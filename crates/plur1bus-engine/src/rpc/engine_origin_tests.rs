//! RS2-3: the origin and confidentiality check through the real entries: recall, comparison, warm-up,
//! `memory.list` and `memory.show`, over a Lance table with plugin columns.
//!
//! The read lock of R-Ü9-5 refuses such a table before the check runs. These tests lift it for their own
//! thread (a test-only switch) and see what will serve once RS2-11 removes it;
//! `the_read_lock_refuses_in_every_mode` runs with the lock in place.

use super::*;
use crate::{
    context::harness_user_principal, recall::origin::reports, store::lance::without_read_lock,
};
use std::collections::BTreeSet;

const QUERY: &str = "synthetic project archive";
const OWN: &str = "agent:agent:telegram:bot:direct:alpha:thread:alpha:7";
const OTHER_DIRECT: &str = "agent:agent:telegram:bot:direct:beta";
const OTHER_GROUP: &str = "agent:agent:telegram:bot:group:garden:topic:9";
/// The entries that answer with cards or hand card text to a reranker.
const ENTRIES: [&str; 6] = ["recall", "compare", "warm", "topic", "window", "show"];

/// One stored card: number, text, `sessionKey`, `origin`, `sensitivity`, `sensitivitySource`.
#[derive(Clone, Copy)]
struct Card(
    u128,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
);

fn id(number: u128) -> String {
    format!("00000000-0000-4000-8000-{number:012}")
}

/// Every case of the rules once, as seen from the direct chat `telegram:bot:direct:alpha`.
const CASES: [Card; 11] = [
    // R1, R2, R4: this chat, whatever its thread, and judged by nobody.
    Card(1, "Own orchard note", OWN, "dm", "", ""),
    // R5: another chat and judged banal by a model.
    Card(2, "Banal bicycle note", OTHER_DIRECT, "dm", "banal", "llm"),
    // R5: another chat and confidential, unjudged, or without a readable judgment.
    Card(
        3,
        "Sealed cellar note",
        OTHER_DIRECT,
        "dm",
        "confidential",
        "llm",
    ),
    Card(4, "Unjudged lantern note", OTHER_DIRECT, "dm", "", ""),
    Card(
        5,
        "Garbled marble note",
        OTHER_DIRECT,
        "dm",
        "public",
        "llm",
    ),
    // R-RS2-k: rules that found nothing have not judged the card.
    Card(
        6,
        "Regular ribbon note",
        OTHER_DIRECT,
        "dm",
        "banal",
        "rules",
    ),
    // R11: the current rules object to a stored banal.
    Card(
        7,
        "Passwort: korrekt-pferd-batterie",
        OTHER_DIRECT,
        "dm",
        "banal",
        "llm",
    ),
    // R-RS2-r: personal does not leave either.
    Card(
        8,
        "Personal picnic note",
        OTHER_GROUP,
        "group",
        "personal",
        "llm",
    ),
    // R1: the same peer at another bot account is another chat.
    Card(
        9,
        "Second account note",
        "agent:agent:telegram:second:direct:alpha",
        "dm",
        "",
        "",
    ),
    // R9: a legacy row is no card of this chat without an owner proof.
    Card(10, "Legacy ledger note", "", "dm", "", ""),
    // R-RS2-h: the columns contradict each other.
    Card(11, "Contradictory canoe note", OWN, "group", "", ""),
];
const READABLE: [u128; 2] = [1, 2];

struct Fixture {
    _scratch: tempfile::TempDir,
    root: std::path::PathBuf,
    host: Arc<FakeHost>,
    engine: ProcessEngine,
    seen: Arc<Mutex<Vec<String>>>,
}

fn weighting(mode: &str) -> Value {
    json!({"temporalContext":{"enabled":false},
        "recall":{"dedup":false,"contextWeighting":{"mode":mode}}})
}

/// Rows of `cards` in the agent's table. `edit` may change a row before it is stored.
fn native(config: &Value, cards: &[Card], edit: &dyn Fn(u128, &mut MemoryRow)) -> Fixture {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path().to_owned();
    let host = host_with(&root, config);
    let mut engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    let seen = record_flat_reranker(&mut engine);
    let identity = engine.embedding().identities().remove(0);
    let vector = engine
        .embedding()
        .embed(
            &[QUERY.into()],
            EmbedKind::Query,
            &identity,
            &Cancel::never(),
        )
        .unwrap()
        .remove(0);
    let store = Store::create(
        &root.join("db/current/agent"),
        &identity.space.unwrap(),
        vector.len(),
    )
    .unwrap();
    let rows = cards
        .iter()
        .map(|card| {
            // The higher the number, the further away and the older.
            let mut vector = vector.clone();
            vector[1] += card.0 as f32 / 100.;
            let mut row = adopt_tests::row(vector);
            row.id = id(card.0);
            row.stored_by = "agent".into();
            row.text = card.1.into();
            row.origin = card.3.into();
            // Hours apart, so no two of them are of one conversation.
            row.created_at = (1_768_305_000_000_i64 - card.0 as i64 * 7_200_000).into();
            row.memory_strength = 1.into();
            edit(card.0, &mut row);
            row
        })
        .collect::<Vec<_>>();
    store.upsert(&rows).unwrap();
    Fixture {
        _scratch: scratch,
        root,
        host,
        engine,
        seen,
    }
}

/// The same table after a plugin opened it: with its context columns, filled per row.
fn plugin_with(config: &Value, cards: &[Card], edit: &dyn Fn(u128, &mut MemoryRow)) -> Fixture {
    let fixture = native(config, cards, edit);
    let path = fixture.root.join("db/current/agent");
    append_plugin_values(
        &path,
        &[
            ("sessionKey", "''"),
            ("embeddingTextMode", "'raw'"),
            ("sensitivity", "''"),
            ("sensitivitySource", "''"),
        ],
    );
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let table = lancedb::connect(path.to_str().unwrap())
            .execute()
            .await
            .unwrap()
            .open_table("memories")
            .execute()
            .await
            .unwrap();
        for card in cards {
            table
                .update()
                .only_if(format!("id = '{}'", id(card.0)))
                .column("sessionKey", format!("'{}'", card.2))
                .column("sensitivity", format!("'{}'", card.4))
                .column("sensitivitySource", format!("'{}'", card.5))
                .execute()
                .await
                .unwrap();
        }
    });
    fixture
}

fn plugin(config: &Value, cards: &[Card]) -> Fixture {
    plugin_with(config, cards, &|_, _| {})
}

impl Fixture {
    fn workspace(&self) -> String {
        format!(
            "workspace-dir:v1:{}",
            self.root.join("workspace").to_str().unwrap()
        )
    }

    /// A proved request from a Telegram chat of the bot account `bot`.
    fn asked_in(&self, chat: &str, kind: &str) -> Value {
        let mut request = params(QUERY, "user");
        request["query"]["principal"] = json!({"agentId":"agent","workspace":self.workspace(),
            "user":harness_user_principal("alpha"),"channel":"telegram","accountId":"bot",
            "chat":{"id":chat,"kind":kind},"trust":"proved"});
        request
    }

    fn direct(&self) -> Value {
        self.asked_in("alpha", "direct")
    }

    fn call(&self, method: &str, request: &Value) -> Result<Value, methods::WireError> {
        methods::dispatch(&self.engine, method, request, &Cancel::never())
    }

    fn memory(&self, method: &str, request: &Value, extra: &Value) -> Result<Value, String> {
        let mut call = json!({"p":request["query"]["principal"],"a":request["query"]["agent"]});
        for (name, value) in extra.as_object().unwrap() {
            call[name] = value.clone();
        }
        self.call(method, &call)
            .map_err(|error| format!("{}/{}", error.error, error.reason))
    }

    /// The numbers of the cards an entry serves to a request, in the order it serves them.
    fn served(&self, entry: &str, request: &Value) -> Vec<u128> {
        let number = |id: &str| id[24..].parse::<u128>().unwrap();
        let items = |listed: Value| {
            listed["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| number(item["id"].as_str().unwrap()))
                .collect::<Vec<_>>()
        };
        match entry {
            "recall" => {
                let result = self.call("engine.recall", request).unwrap();
                assert_eq!(result["degraded"], Value::Null, "{result}");
                rendered(&result)
            }
            "compare" => {
                let (query, options) = query_of(request);
                let compared = serde_json::to_value(
                    self.engine
                        .compare_recall(&query, &options, &Cancel::never())
                        .unwrap(),
                )
                .unwrap();
                compared["cases"][0]["orderedIds"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|id| number(id.as_str().unwrap()))
                    .collect()
            }
            "warm" => {
                self.seen.lock().unwrap().clear();
                let mut warm = request.clone();
                warm["query"]["warmOnly"] = json!(true);
                warm["options"]["reranker"] = json!("on");
                self.call("engine.recall", &warm).unwrap();
                let texts = self.seen.lock().unwrap().clone();
                texts
                    .iter()
                    .map(|text| CASES.iter().find(|card| card.1 == text).unwrap().0)
                    .collect()
            }
            "topic" => items(
                self.memory(
                    "engine.memory.list",
                    request,
                    &json!({"q":{"topic":QUERY,"limit":50}}),
                )
                .unwrap(),
            ),
            "window" => items(
                self.memory(
                    "engine.memory.list",
                    request,
                    &json!({"q":{"since":0,"limit":50}}),
                )
                .unwrap(),
            ),
            "show" => (1..=40)
                .filter(|&at| {
                    self.memory("engine.memory.show", request, &json!({"id":id(at)}))
                        .is_ok()
                })
                .collect(),
            other => unreachable!("{other}"),
        }
    }
}

fn rendered(result: &Value) -> Vec<u128> {
    memories(result)
        .split("id=\"00000000-0000-4000-8000-")
        .skip(1)
        .map(|rest| rest[..12].parse().unwrap())
        .collect()
}

fn set(numbers: &[u128]) -> BTreeSet<u128> {
    numbers.iter().copied().collect()
}

/// R1, R2, R5, R9, R11 on one entry, in `active`.
fn assert_only_readable_cards(entry: &str) {
    let fixture = plugin(&weighting("active"), &CASES);
    let served = without_read_lock(|| fixture.served(entry, &fixture.direct()));
    assert_eq!(set(&served), set(&READABLE), "{entry}: {served:?}");
}

#[test]
fn recall_serves_this_chat_and_what_was_judged_banal() {
    assert_only_readable_cards("recall");
}

#[test]
fn comparison_serves_this_chat_and_what_was_judged_banal() {
    assert_only_readable_cards("compare");
}

#[test]
fn warm_up_sends_a_reranker_only_what_recall_would_serve() {
    assert_only_readable_cards("warm");
}

#[test]
fn search_serves_this_chat_and_what_was_judged_banal() {
    assert_only_readable_cards("topic");
}

#[test]
fn listing_serves_this_chat_and_what_was_judged_banal() {
    assert_only_readable_cards("window");
}

#[test]
fn show_serves_this_chat_and_what_was_judged_banal() {
    assert_only_readable_cards("show");
}

/// R6, O6: in a group a stored model word is no current judgment.
#[test]
fn a_group_reads_only_its_own_cards_on_every_entry() {
    let cards = [
        // Two of them: warm-up calls a reranker from two documents on.
        Card(1, "Own orchard note", OTHER_GROUP, "group", "", ""),
        Card(
            2,
            "Banal bicycle note",
            "agent:agent:telegram:second:group:garden",
            "group",
            "",
            "",
        ),
        Card(
            3,
            "Sealed cellar note",
            "agent:agent:telegram:bot:group:tree",
            "group",
            "banal",
            "llm",
        ),
        Card(
            4,
            "Unjudged lantern note",
            OTHER_DIRECT,
            "dm",
            "banal",
            "llm",
        ),
    ];
    let fixture = plugin(&weighting("active"), &cards);
    for entry in ENTRIES {
        let request = fixture.asked_in("garden", "group");
        let served = without_read_lock(|| fixture.served(entry, &request));
        assert_eq!(set(&served), set(&[1, 2]), "{entry}");
        // A channel of the same name is another chat.
        let request = fixture.asked_in("garden", "channel");
        let served = without_read_lock(|| fixture.served(entry, &request));
        assert_eq!(set(&served), set(&[]), "{entry} in the channel");
    }
}

/// R10, O7: a request without a proved chat is foreign to every card.
#[test]
fn an_unknown_asking_chat_reads_no_plugin_card() {
    let fixture = plugin(&weighting("active"), &CASES);
    let unproved = params(QUERY, "user");
    let mut claimed = fixture.direct();
    claimed["query"]["principal"]["trust"] = json!("inferred");
    for request in [unproved, claimed] {
        for entry in ENTRIES {
            let served = without_read_lock(|| fixture.served(entry, &request));
            assert!(served.is_empty(), "{entry}: {served:?}");
        }
    }
}

/// Seven banal cards of another chat, nearer and newer than three of this chat.
fn crowded() -> Vec<Card> {
    let foreign = |n| Card(n, "Banal bicycle note", OTHER_DIRECT, "dm", "banal", "llm");
    let own = |n| Card(n, "Own orchard note", OWN, "dm", "", "");
    (1..=7).map(foreign).chain((11..=13).map(own)).collect()
}

/// R7: weight, order and cap, the same on recall, comparison and search.
#[test]
fn cards_of_other_chats_rank_below_and_at_most_five_stay() {
    let fixture = plugin(&weighting("active"), &crowded());
    for entry in ["recall", "compare", "topic"] {
        let served = without_read_lock(|| fixture.served(entry, &fixture.direct()));
        assert_eq!(served, [11, 12, 13, 1, 2, 3, 4, 5], "{entry}");
    }
    // A time window has no scores to lower: newest first, the cap alone.
    let served = without_read_lock(|| fixture.served("window", &fixture.direct()));
    assert_eq!(served, [1, 2, 3, 4, 5, 11, 12, 13]);
}

/// A conversation is shown in its order. A card that is known to be of another chat has no part in it, however close
/// in time it was written; without the check nothing is known about the chats.
#[test]
fn a_conversation_takes_in_no_card_of_another_chat() {
    let minutes = |number: u128, row: &mut MemoryRow| {
        row.created_at = (1_768_305_000_000_i64 - number as i64 * 60_000).into();
    };
    for (mode, expected) in [
        ("active", vec![13, 12, 11, 1, 2, 3, 4, 5]),
        ("shadow", vec![13, 12, 11, 7, 6, 5, 4, 3, 2, 1]),
    ] {
        let fixture = plugin_with(&weighting(mode), &crowded(), &minutes);
        let served = without_read_lock(|| fixture.served("recall", &fixture.direct()));
        assert_eq!(served, expected, "{mode}");
    }
}

/// The final cap of a recall is filled from what stands behind the withheld and capped cards.
#[test]
fn capped_places_go_to_the_cards_that_follow() {
    let mut config = weighting("active");
    config["recall"]["maxPromptMemories"] = json!(6);
    let fixture = plugin(&config, &crowded());
    for entry in ["recall", "compare"] {
        let served = without_read_lock(|| fixture.served(entry, &fixture.direct()));
        assert_eq!(served, [11, 12, 13, 1, 2, 3], "{entry}");
    }
}

/// A page of a listing is filled past cards this chat may not read, and says that more follows.
#[test]
fn a_page_is_filled_past_withheld_and_capped_cards() {
    let withheld = |n| Card(n, "Sealed cellar note", OTHER_DIRECT, "dm", "", "");
    let own = |n| Card(n, "Own orchard note", OWN, "dm", "", "");
    let foreign = |n| Card(n, "Banal bicycle note", OTHER_DIRECT, "dm", "banal", "llm");
    let cards = (1..=20)
        .map(withheld)
        .chain((21..=30).map(foreign))
        .chain((31..=33).map(own))
        .collect::<Vec<_>>();
    let fixture = plugin(&weighting("active"), &cards);
    let page = |query: Value| {
        let listed = without_read_lock(|| {
            fixture.memory("engine.memory.list", &fixture.direct(), &json!({"q":query}))
        })
        .unwrap();
        let ids = listed["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap()[24..].parse::<u128>().unwrap())
            .collect::<Vec<_>>();
        (ids, listed["truncated"].as_bool().unwrap())
    };
    let topic = |limit: u32| page(json!({"topic":QUERY,"limit":limit}));
    assert_eq!(topic(2), (vec![31, 32], true));
    assert_eq!(topic(50), (vec![31, 32, 33, 21, 22, 23, 24, 25], false));
    assert_eq!(
        page(json!({"since":0,"limit":6})),
        (vec![21, 22, 23, 24, 25, 31], true)
    );
}

/// No existence oracle: a card of another chat answers like an id that was never stored.
#[test]
fn show_answers_a_withheld_card_like_a_missing_one() {
    let fixture = plugin(&weighting("active"), &CASES);
    let show = |number| {
        let mut call = json!({"p":fixture.direct()["query"]["principal"],
            "a":fixture.direct()["query"]["agent"],"id":id(number)});
        call["id"] = json!(id(number));
        let error = without_read_lock(|| fixture.call("engine.memory.show", &call)).unwrap_err();
        format!("{error:?}")
    };
    let missing = show(999);
    for withheld in 3..=11 {
        assert_eq!(show(withheld), missing, "{withheld}");
    }
}

/// R3: the ACL decides first. A card it refuses is neither classified nor counted.
#[test]
fn a_card_the_acl_refuses_is_neither_judged_nor_counted() {
    let edit = |number, row: &mut MemoryRow| {
        if number == 3 {
            row.agent_id = "someone-else".into();
        }
        if number == 4 {
            // Of this very chat, and still not this agent's: origin grants nothing.
            row.agent_id = "someone-else".into();
        }
    };
    let cards = [
        CASES[0],
        CASES[1],
        CASES[2],
        Card(4, "Unjudged lantern note", OWN, "dm", "", ""),
    ];
    let fixture = plugin_with(&weighting("active"), &cards, &edit);
    for entry in ["recall", "compare", "topic", "window", "warm"] {
        reports::take();
        let served = without_read_lock(|| fixture.served(entry, &fixture.direct()));
        assert_eq!(set(&served), set(&[1, 2]), "{entry}");
        let lines = reports::take();
        assert!(!lines.is_empty(), "{entry}");
        for line in lines {
            assert!(line.contains(" same=1 released=1 "), "{entry}: {line}");
            assert!(line.contains(" private=0 unjudged=0 "), "{entry}: {line}");
        }
    }
}

/// `shadow` is the default and changes no answer; the log says what `active` would have done.
#[test]
fn shadow_changes_nothing_and_counts_what_active_removes() {
    let mut default = weighting("shadow");
    default["recall"]
        .as_object_mut()
        .unwrap()
        .remove("contextWeighting");
    for config in [default, weighting("shadow")] {
        let fixture = plugin(&config, &CASES);
        for entry in ENTRIES {
            reports::take();
            let served = without_read_lock(|| fixture.served(entry, &fixture.direct()));
            let all = CASES.iter().map(|card| card.0).collect::<Vec<_>>();
            assert_eq!(served, all, "{entry}");
            if entry == "show" {
                continue;
            }
            let lines = reports::take();
            assert!(!lines.is_empty(), "{entry}");
            for line in lines {
                assert!(line.contains(" mode=shadow chat=direct "), "{line}");
                assert!(line.contains(" same=1 released=1 "), "{entry}: {line}");
                // 3, 5, 8 by their level; 7 by the rules; 4, 6, 9, 10, 11 judged by nobody.
                assert!(line.contains(" private=4 unjudged=5 "), "{entry}: {line}");
            }
        }
    }
}

/// The log line holds counts and nothing a card or a chat could be told by.
#[test]
fn the_log_names_no_card_and_no_chat() {
    for mode in ["shadow", "active"] {
        let fixture = plugin(&weighting(mode), &CASES);
        reports::take();
        for entry in ENTRIES {
            without_read_lock(|| fixture.served(entry, &fixture.direct()));
        }
        for line in reports::take() {
            let (_, fields) = line.split_once("recall origin: ").unwrap();
            for field in fields.split(' ') {
                let (name, value) = field.split_once('=').unwrap();
                let known = match name {
                    "surface" => ["recall", "warm", "list", "show"].contains(&value),
                    "mode" => value == mode,
                    "chat" => value == "direct",
                    _ => value.parse::<usize>().is_ok(),
                };
                assert!(known, "{line}");
            }
        }
    }
}

/// O1: a native table has no origin for its rows. `active` leaves it alone, shadow counts it.
#[test]
fn a_native_table_answers_as_before_in_both_modes() {
    let mut answers = Vec::new();
    for mode in ["shadow", "active"] {
        let fixture = native(&weighting(mode), &CASES, &|_, _| {});
        reports::take();
        answers.push(
            ENTRIES
                .iter()
                .map(|entry| fixture.served(entry, &fixture.direct()))
                .collect::<Vec<_>>(),
        );
        let lines = reports::take();
        assert_eq!(lines.is_empty(), mode == "active", "{lines:?}");
    }
    let all = CASES.iter().map(|card| card.0).collect::<Vec<_>>();
    assert!(answers.iter().flatten().all(|served| *served == all));
}

/// R-RS2-0 stands: without the test switch every entry refuses the table, whatever the mode.
#[test]
fn the_read_lock_refuses_in_every_mode() {
    for mode in ["shadow", "active"] {
        let fixture = plugin(&weighting(mode), &CASES);
        reports::take();
        let row = adopt_tests::row(vec![0.; 1]);
        for entry in GATED_ENTRIES {
            assert_eq!(
                refusal_reason(&fixture.engine, entry, &row).as_deref(),
                Some(ORIGIN_REASON),
                "{entry} {mode}"
            );
        }
        // The lock looks first: nothing was read, so there is nothing to report.
        assert!(reports::take().is_empty());
    }
}

/// Warm-up answers with timings. No card, not even a readable one, reaches the caller.
#[test]
fn a_warm_up_answer_holds_no_card_content() {
    for mode in ["shadow", "active"] {
        let fixture = plugin(&weighting(mode), &CASES);
        let mut warm = fixture.direct();
        warm["query"]["warmOnly"] = json!(true);
        warm["options"]["reranker"] = json!("on");
        let answer = without_read_lock(|| fixture.call("engine.recall", &warm)).unwrap();
        // The table was read, so an empty answer is not an empty store.
        assert!(!fixture.seen.lock().unwrap().is_empty());
        assert_eq!(answer["blocks"], json!([]));
        let wire = answer.to_string();
        for card in CASES {
            assert!(!wire.contains(card.1) && !wire.contains(&id(card.0)));
        }
        let fields = answer.as_object().unwrap().keys().collect::<Vec<_>>();
        let known = [
            "blocks",
            "capChars",
            "deferrals",
            "degraded",
            "diagnostics",
            "timing",
        ];
        assert!(
            fields.iter().all(|name| known.contains(&name.as_str())),
            "{fields:?}"
        );
    }
}

/// A reranker is a provider: withheld text stops before it, and before the decision trace, which the
/// configuration can put into the prompt.
#[test]
fn withheld_text_reaches_neither_the_reranker_nor_the_trace() {
    let mut config = weighting("active");
    config["recall"]["decisionTrace"] = json!({"enabled":true,"includeInPrompt":true});
    let fixture = plugin(&config, &CASES);
    let mut request = fixture.direct();
    request["options"]["reranker"] = json!("on");
    let result = without_read_lock(|| fixture.call("engine.recall", &request)).unwrap();
    // This reranker keeps its first document.
    assert_eq!(rendered(&result), [1]);
    let seen = fixture.seen.lock().unwrap().clone();
    assert_eq!(seen, [CASES[0].1, CASES[1].1]);
    let wire = result.to_string();
    for card in CASES.iter().filter(|card| !READABLE.contains(&card.0)) {
        assert!(!wire.contains(card.1), "{}", card.1);
        assert!(!wire.contains(&id(card.0)), "{}", card.1);
    }
}

/// The private knowledge of a recall shows card text as well and is asked about. A reminder of the person who
/// asks is not: it is shown to them alone, wherever they made it.
#[test]
fn private_knowledge_follows_the_check_and_an_own_reminder_does_not() {
    let owner = harness_user_principal("alpha");
    let scope = std::cell::RefCell::new(String::new());
    let cards = [CASES[0], CASES[2]];
    let build = |mode: &str| {
        // The workspace is known once the scratch directory is; rows are bound to it below.
        let fixture = plugin(&weighting(mode), &cards);
        *scope.borrow_mut() = fixture.workspace();
        fixture
    };
    for (mode, expected) in [("shadow", true), ("active", false)] {
        let fixture = build(mode);
        let store = Store::open(
            &fixture.root.join("db/current/agent"),
            OpenMode::ReadWrite,
            None,
        )
        .unwrap();
        let rows = cards
            .iter()
            .map(|card| {
                let mut row = store.get(&id(card.0)).unwrap().unwrap();
                row.owner_user_id = owner.clone();
                row.workspace_id = scope.borrow().clone();
                row.workspace_key = row.workspace_id.clone();
                row.memory_kind = "reminder".into();
                row.reminder_status = "pending".into();
                row.remind_at = 1_768_305_000_000_i64.into();
                row
            })
            .collect::<Vec<_>>();
        store.upsert(&rows).unwrap();
        let request = fixture.direct();
        let context = crate::context::RequestContext::build(
            &serde_json::from_value(request["query"]["principal"].clone()).unwrap(),
            &serde_json::from_value(request["query"]["agent"].clone()).unwrap(),
            fixture.host.as_ref(),
        )
        .unwrap();
        assert_eq!(context.workspace_key, *scope.borrow());
        let private = fixture
            .root
            .join("db")
            .join(crate::recall::knowledge::PRIVATE_ROOT)
            .join(crate::recall::knowledge::private_key(&context).unwrap());
        crate::store::paths::secure_dir(&private).unwrap();
        fs::write(
            private.join("KNOWLEDGE.md"),
            format!(
                "# Knowledge\n\n## Fact · {}\nOrchard section.\n\n## Fact · {}\nCellar section.\n",
                id(1),
                id(3)
            ),
        )
        .unwrap();
        let result = without_read_lock(|| fixture.call("engine.recall", &request)).unwrap();
        let reminder = block(&result, "reminder")["text"].as_str().unwrap();
        assert!(reminder.contains("Own orchard note"), "{result}");
        assert!(
            reminder.contains("Sealed cellar note"),
            "{mode}: {reminder}"
        );
        // The exemption is the block's alone: the card beside it stays held back.
        let memories = block(&result, "memories")["text"].as_str().unwrap();
        assert_eq!(
            memories.contains("Sealed cellar note"),
            expected,
            "{mode}: {memories}"
        );
        let wire = result.to_string();
        assert!(wire.contains("Orchard section"), "{wire}");
        assert_eq!(wire.contains("Cellar section"), expected, "{wire}");
    }
}

/// R-RS2-l: a sidecar verdict of the plugin keeps a card back, also through what was made from it, and
/// a sidecar that cannot be read keeps every card of another chat back.
#[test]
fn imported_verdicts_keep_cards_back_on_every_entry() {
    let foreign = |n, text| Card(n, text, OTHER_DIRECT, "dm", "banal", "llm");
    let cards = [
        CASES[0],
        foreign(2, "Banal bicycle note"),
        foreign(3, "Sealed cellar note"),
        foreign(4, "Unjudged lantern note"),
        Card(9, "Second account note", OWN, "dm", "", ""),
    ];
    let edit = |number, row: &mut MemoryRow| {
        if number == 4 {
            row.previous_version = id(77);
        }
    };
    let line = |number, level: &str| {
        json!({"id":id(number),"sensitivity":level,"at":1}).to_string() + "\n"
    };
    for (content, expected) in [
        (None, vec![1, 2, 3, 4, 9]),
        (
            // A banal line releases nothing and takes nothing back.
            Some(
                line(3, "confidential")
                    + &line(3, "banal")
                    + &line(77, "personal")
                    + &line(2, "banal"),
            ),
            vec![1, 2, 9],
        ),
    ] {
        let fixture = plugin_with(&weighting("active"), &cards, &edit);
        if let Some(content) = &content {
            let dir = fixture.root.join("db/_sensitivity");
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join("verdicts.jsonl"), content).unwrap();
        }
        for entry in ENTRIES {
            let served = without_read_lock(|| fixture.served(entry, &fixture.direct()));
            assert_eq!(set(&served), set(&expected), "{entry}");
        }
    }
    let fixture = plugin_with(&weighting("active"), &cards, &edit);
    // A directory where the file should be.
    fs::create_dir_all(fixture.root.join("db/_sensitivity/verdicts.jsonl")).unwrap();
    for entry in ENTRIES {
        let served = without_read_lock(|| fixture.served(entry, &fixture.direct()));
        assert_eq!(set(&served), set(&[1, 9]), "{entry}");
    }
}

/// Each surface has its own switch; comparison follows recall.
#[test]
fn a_surface_can_be_switched_alone() {
    for (surface, checked) in [
        ("recall", vec!["recall", "compare"]),
        ("warm", vec!["warm"]),
        ("list", vec!["topic", "window"]),
        ("show", vec!["show"]),
    ] {
        let mut config = weighting("shadow");
        config["recall"]["contextWeighting"][surface] = json!("active");
        let fixture = plugin(&config, &CASES);
        for entry in ENTRIES {
            let served = without_read_lock(|| fixture.served(entry, &fixture.direct()));
            assert_eq!(
                served.len() == READABLE.len(),
                checked.contains(&entry),
                "{surface}: {entry}"
            );
        }
    }
}

#[test]
fn the_configuration_knows_two_modes_and_no_off() {
    for valid in [json!({}), json!({"mode":"active","list":"shadow"})] {
        crate::config::validate(&json!({"recall":{"contextWeighting":valid}})).unwrap();
    }
    for invalid in [
        json!({"mode":"off"}),
        json!({"enabled":false}),
        json!(false),
    ] {
        assert!(
            crate::config::validate(&json!({"recall":{"contextWeighting":invalid}})).is_err(),
            "{invalid}"
        );
    }
}

/// The verdict belongs to the text that is served: columns of a changed or missing row say nothing.
#[test]
fn columns_speak_only_for_the_text_they_were_stored_with() {
    let fixture = plugin(&weighting("active"), &CASES);
    let store = Store::open(
        &fixture.root.join("db/current/agent"),
        OpenMode::ReadOnly,
        None,
    )
    .unwrap();
    let filter = filter_for(&fixture, &weighting("active"));
    for number in READABLE {
        let row = store.get(&id(number)).unwrap().unwrap();
        assert!(filter.keeps(&store, &row).unwrap());
        let mut text = row.clone();
        text.text.push('!');
        let mut summary = row.clone();
        summary.summary = "Another summary".into();
        let mut gone = row.clone();
        gone.id = id(999);
        for stale in [text, summary, gone] {
            assert!(!filter.keeps(&store, &stale).unwrap());
        }
    }
}

/// The stages of one table alone, with their trace, for what an answer no longer shows.
fn stages(
    fixture: &Fixture,
    config: &Value,
    embedder: &dyn embedding::EmbeddingProvider,
    query: &str,
    edges: &[crate::recall::graph::GraphEdge],
    refined: bool,
) -> crate::recall::stages::StageSnapshot {
    with_stages(
        fixture,
        config,
        embedder,
        query,
        edges,
        refined,
        |input, sink| {
            crate::recall::stages::run_observed_stage_7(
                input,
                sink,
                Some(crate::recall::namespace_trace::TraceLimits::default()),
                None,
            )
            .unwrap()
        },
    )
}

fn with_stages<T>(
    fixture: &Fixture,
    config: &Value,
    embedder: &dyn embedding::EmbeddingProvider,
    query: &str,
    edges: &[crate::recall::graph::GraphEdge],
    // The exact arm with a floor no score reaches, which makes the refiner look at the top hit.
    refined: bool,
    run: impl FnOnce(&crate::recall::stages::StageInput<'_>, &dyn crate::recall::acl::DenialSink) -> T,
) -> T {
    use crate::context::RequestContext;
    use crate::recall::{
        acl::DenialSink,
        origin::{OriginFilter, Surface},
        stages::*,
    };

    struct Denials;
    impl DenialSink for Denials {
        fn denied(&self, _: &str, _: &'static str, _: &RequestContext) {}
    }
    let request = fixture.direct();
    let context = RequestContext::build(
        &serde_json::from_value(request["query"]["principal"].clone()).unwrap(),
        &serde_json::from_value(request["query"]["agent"].clone()).unwrap(),
        fixture.host.as_ref(),
    )
    .unwrap();
    let base = fixture.root.join("db");
    let filter = OriginFilter::new(&context, Surface::Recall, config, &base);
    let store = Store::open(&base.join("current/agent"), OpenMode::ReadWrite, None).unwrap();
    run(
        &StageInput {
            query,
            store: &store,
            embedder,
            context: &context,
            workspace_dir: None,
            edges,
            bound_graph: None,
            tombstones: None,
            origin: Some(&filter),
            limits: StageLimits {
                score_scale: crate::recall::score::ScoreScale::Legacy,
                top_n: 12,
                candidate_top_k: 40,
                candidate_hard_limit: 100,
                recall_min_score: if refined { 1.01 } else { 0.9 },
                canonical_min_score: 0.3,
                canonical_max_items: 5,
            },
            flags: StageFlags {
                hybrid: refined,
                canonical: false,
                associative: !edges.is_empty(),
                defer_final_cap: true,
                query_refiner: refined,
                persist_knowledge: false,
            },
            clocks: StageClocks {
                now_ms: fixture.host.now_ms(),
                temporal_now_ms: fixture.host.now_ms(),
                valid_at: None,
            },
        },
        &Denials,
    )
}

/// Hits that come over an edge pass the same check, as end points and as results, and so will those of
/// any later arm: the check is the last step of the stages.
#[test]
fn a_card_found_over_an_edge_is_checked_too() {
    for (mode, expected) in [("shadow", vec![1, 2, 3]), ("active", vec![1, 2])] {
        let far = |number, row: &mut MemoryRow| {
            if number != 1 {
                // Out of reach of the vector search, near enough for the relevance check of an edge.
                for value in row.vector.iter_mut() {
                    *value *= 3.;
                }
            }
        };
        let config = weighting(mode);
        let fixture = plugin_with(&config, &CASES[..3], &far);
        let edge = |target| crate::recall::graph::GraphEdge {
            source: id(1),
            target: id(target),
            strength: 1.,
            directed: false,
            kind: "related".into(),
        };
        let embedder = fixture.engine.embedding.pipeline_embedder();
        let edges = [edge(2), edge(3)];
        let stages = stages(&fixture, &config, embedder.as_ref(), QUERY, &edges, false);
        assert_eq!(stages.candidate_ids, [id(1)], "the vector search");
        let mut found = stages
            .ordered_ids
            .iter()
            .map(|id| id[24..].parse::<u128>().unwrap())
            .collect::<Vec<_>>();
        found.sort_unstable();
        assert_eq!(found, expected, "{mode}");
        let trace = serde_json::to_string(&stages.trace).unwrap();
        assert_eq!(trace.contains(&id(3)), mode == "shadow", "{trace}");
    }
}

/// An embedding provider that remembers what it was asked and answers a call of its own choice elsewhere.
struct Recorder {
    inner: Arc<dyn embedding::EmbeddingProvider>,
    asked: Mutex<Vec<String>>,
    /// The first call gets a vector far from every card.
    lost_first: bool,
}
impl Recorder {
    fn new(fixture: &Fixture, lost_first: bool) -> Self {
        Self {
            inner: fixture.engine.embedding.pipeline_embedder(),
            asked: Mutex::default(),
            lost_first,
        }
    }
}
impl embedding::EmbeddingProvider for Recorder {
    fn identity(&self) -> &VectorSpaceIdentity {
        self.inner.identity()
    }
    fn embed(
        &self,
        texts: &[String],
        kind: EmbedKind,
        cancel: &Cancel,
    ) -> Result<Vec<Vec<f32>>, EmbedError> {
        let mut asked = self.asked.lock().unwrap();
        let lost = self.lost_first && asked.is_empty();
        asked.extend_from_slice(texts);
        let mut vectors = self.inner.embed(texts, kind, cancel)?;
        if lost {
            for value in vectors.iter_mut().flatten() {
                *value = -*value * 9.;
            }
        }
        Ok(vectors)
    }
}

/// The refiner puts words of the top hit into a second query, which goes to the embedding provider, and
/// the trace lists every candidate. A withheld card is gone before both.
#[test]
fn a_withheld_card_reaches_neither_the_refined_query_nor_the_candidate_trace() {
    for mode in ["shadow", "active"] {
        let config = weighting(mode);
        let fixture = plugin(&config, &CASES);
        let embedder = Recorder::new(&fixture, false);
        let query = id(3);
        let stages = stages(&fixture, &config, &embedder, &query, &[], true);
        let asked = embedder.asked.lock().unwrap().join("\n").to_lowercase();
        let trace = serde_json::to_string(&stages.trace).unwrap();
        let shown = mode == "shadow";
        assert_eq!(asked.contains("cellar"), shown, "{mode}: {asked}");
        assert_eq!(trace.contains(&id(3)), shown, "{mode}: {trace}");
        assert_eq!(stages.candidate_ids.contains(&id(3)), shown, "{mode}");
    }
}

/// "after the …" opens a time window at the date of the nearest card. A card this chat may not read must
/// not open it, or the choice of the other cards would tell its date. In `active` the window is the one
/// a table without that card gives, here around card 2.
#[test]
fn a_withheld_card_opens_no_time_window() {
    let cards = [
        Card(1, "Sealed cellar note", OTHER_DIRECT, "dm", "", ""),
        Card(2, "Own orchard note", OWN, "dm", "", ""),
        Card(3, "Banal bicycle note", OWN, "dm", "", ""),
    ];
    let edit = |number, row: &mut MemoryRow| {
        if number == 2 {
            // Two days before the withheld card.
            row.created_at = (1_768_305_000_000_i64 - 2 * 86_400_000).into();
        }
        if number == 3 {
            row.created_at = 1_768_305_100_000_i64.into();
        }
    };
    for (mode, cards, expected) in [
        ("shadow", &cards[..], [1, 3].as_slice()),
        ("active", &cards[..], &[2]),
        ("shadow", &cards[1..], &[2]),
    ] {
        let fixture = plugin_with(&weighting(mode), cards, &edit);
        let mut request = fixture.direct();
        request["query"]["query"] = json!("What happened after the cellar visit?");
        for entry in ["recall", "compare"] {
            let served = without_read_lock(|| fixture.served(entry, &request));
            assert_eq!(set(&served), set(expected), "{entry} {mode}");
        }
    }
}

/// Counters follow the visibility of `show`: a card it does not find has none, asked for or not.
#[test]
fn counters_name_no_withheld_card() {
    for (mode, expected) in [("shadow", 11), ("active", 2)] {
        let fixture = plugin(&weighting(mode), &CASES);
        let ids = CASES.iter().map(|card| id(card.0)).collect::<Vec<_>>();
        let stats = fixture
            .memory(
                "engine.memory.stats",
                &fixture.direct(),
                &json!({"ids":ids}),
            )
            .unwrap();
        assert_eq!(
            stats["items"].as_array().unwrap().len(),
            expected,
            "{stats}"
        );
    }
}

/// The exact and lexical arm and the refined second search bring rows of their own into a recall.
#[test]
fn hits_of_other_arms_are_checked_as_well() {
    for (hybrid, floor) in [(true, 0.2), (true, 1.01), (false, 1.01)] {
        let mut config = weighting("active");
        config["recall"]["hybridEnabled"] = json!(hybrid);
        config["autoRecallMinScore"] = json!(floor);
        let fixture = plugin(&config, &CASES);
        let mut request = fixture.direct();
        request["query"]["query"] = json!(format!("orchard cellar lantern marble note {}", id(3)));
        for entry in ["recall", "compare"] {
            let served = set(&without_read_lock(|| fixture.served(entry, &request)));
            assert!(served.is_subset(&set(&READABLE)), "{entry}: {served:?}");
            assert_eq!(served.is_empty(), !hybrid && floor > 1., "{entry}");
        }
    }
}

/// A judgment belongs to the text it was made about. A corrected card is unjudged like a new one, so it
/// leaves its chat no longer (plugin `buildUpdateEntry` writes the new version without a level).
#[test]
fn a_corrected_card_takes_no_old_release_along() {
    let cards = [
        CASES[0],
        Card(2, "Banal bicycle note", OTHER_DIRECT, "dm", "banal", "llm"),
    ];
    let fixture = plugin(&weighting("active"), &cards);
    let there = fixture.asked_in("beta", "direct");
    // The rules do not find this one, so only the missing judgment keeps it back.
    let text = "Er hat Brustkrebs";
    let answer = fixture
        .memory(
            "engine.memory.correct",
            &there,
            &json!({"id":id(2),"newText":text}),
        )
        .unwrap();
    let texts = |request: &Value| {
        without_read_lock(|| {
            fixture.memory(
                "engine.memory.list",
                request,
                &json!({"q":{"topic":QUERY,"limit":50}}),
            )
        })
        .unwrap()
        .to_string()
    };
    assert!(texts(&there).contains(text), "its own chat still reads it");
    assert!(!texts(&fixture.direct()).contains(text));
    let shown = without_read_lock(|| {
        fixture.memory(
            "engine.memory.show",
            &fixture.direct(),
            &json!({"id":answer["id"]}),
        )
    });
    assert!(shown.is_err(), "{shown:?}");
    let recalled = without_read_lock(|| fixture.call("engine.recall", &fixture.direct())).unwrap();
    assert!(!recalled.to_string().contains(text));
}

/// The same on every way the store changes a text or a summary. What a person set by hand and is strict
/// stays; a word of the rules or of a model does not, nor does any `banal`.
#[test]
fn a_rewrite_drops_the_judgment_unless_a_person_set_a_strict_one() {
    const LEVELS: [(&str, &str, bool); 8] = [
        ("banal", "llm", false),
        ("banal", "manual", false),
        ("Banal ", "", false),
        ("personal", " LLM", false),
        ("confidential", "rules", false),
        ("personal", "manual", true),
        ("confidential", "", true),
        ("vertraulich", "llm", true),
    ];
    let cards = LEVELS
        .iter()
        .zip(1..)
        .map(|(&(level, source, _), n)| {
            Card(n, "Banal bicycle note", OTHER_DIRECT, "dm", level, source)
        })
        .collect::<Vec<_>>();
    /// Changes a stored row and says under which id it is stored now.
    type Change<'a> = &'a dyn Fn(&Store, &MemoryRow) -> String;
    let ways: [(&str, bool, Change<'_>); 7] = [
        ("patched text", true, &|store, row| {
            let patch = crate::store::RowPatch {
                text: Some("Another note".into()),
                ..Default::default()
            };
            store.patch(&row.id, &patch).unwrap();
            row.id.clone()
        }),
        ("patched summary", true, &|store, row| {
            let patch = crate::store::RowPatch {
                summary: Some("Another note".into()),
                ..Default::default()
            };
            store.patch(&row.id, &patch).unwrap();
            row.id.clone()
        }),
        ("written over", true, &|store, row| {
            let mut next = row.clone();
            next.text = "Another note".into();
            store.upsert(&[next]).unwrap();
            row.id.clone()
        }),
        ("next version", true, &|store, row| {
            let mut next = row.clone();
            next.id = uuid::Uuid::new_v4().to_string();
            next.previous_version = row.id.clone();
            next.summary = "Another note".into();
            store.upsert_successor(row, &next).unwrap();
            next.id
        }),
        ("patched metadata", false, &|store, row| {
            let patch = crate::store::RowPatch {
                importance: Some(0.9),
                text: Some(row.text.clone()),
                ..Default::default()
            };
            store.patch(&row.id, &patch).unwrap();
            row.id.clone()
        }),
        ("written over unchanged", false, &|store, row| {
            store.upsert(std::slice::from_ref(row)).unwrap();
            row.id.clone()
        }),
        ("next version, same content", false, &|store, row| {
            let mut next = row.clone();
            next.id = uuid::Uuid::new_v4().to_string();
            next.previous_version = row.id.clone();
            store.upsert_successor(row, &next).unwrap();
            next.id
        }),
    ];
    for (way, rewrites, change) in ways {
        let fixture = plugin(&weighting("active"), &cards);
        let path = fixture.root.join("db/current/agent");
        let store = Store::open(&path, OpenMode::ReadWrite, None).unwrap();
        for (&(level, source, by_hand), n) in LEVELS.iter().zip(1..) {
            let row = store.get(&id(n)).unwrap().unwrap();
            let changed = change(&store, &row);
            let row = store.get(&changed).unwrap().unwrap();
            let kept = store.versions(&[&row.id]).unwrap().remove(0);
            let expected = if rewrites && !by_hand {
                ("", "")
            } else {
                (level, source)
            };
            assert_eq!(
                (
                    kept["sensitivity"].as_str().unwrap(),
                    kept["sensitivitySource"].as_str().unwrap()
                ),
                expected,
                "{way}: {level}/{source}"
            );
            assert_eq!(kept["sessionKey"], OTHER_DIRECT, "{way}");
        }
    }
}

// Review W6: a test for every branch that keeps a card back.

const WAYS_IN: [&str; 4] = ["recall", "topic", "window", "show"];

/// Columns that cannot be read hold every entry back in `active`, and none in `shadow`.
#[test]
fn unreadable_columns_serve_nothing_in_active_and_change_nothing_in_shadow() {
    use crate::store::lance::chat_evidence::faults;
    let all = CASES.iter().map(|card| card.0).collect::<Vec<_>>();
    for mode in ["shadow", "active"] {
        let fixture = plugin(&weighting(mode), &CASES);
        let table = fixture.root.join("db/current/agent");
        faults::make_unreadable(&table);
        let request = fixture.direct();
        if mode == "shadow" {
            for entry in ENTRIES {
                let served = without_read_lock(|| fixture.served(entry, &request));
                assert_eq!(served, all, "{entry}");
            }
            continue;
        }
        let recalled = without_read_lock(|| fixture.call("engine.recall", &request)).unwrap();
        assert_eq!(recalled["blocks"], json!([]));
        assert_eq!(recalled["degraded"]["reason"], "error", "{recalled}");
        let (query, options) = query_of(&request);
        let compared = without_read_lock(|| {
            fixture
                .engine
                .compare_recall(&query, &options, &Cancel::never())
        });
        assert!(compared.is_err());
        // Warm-up says it failed, and the reranker saw nothing.
        assert!(without_read_lock(|| fixture.served("warm", &request)).is_empty());
        for (method, extra) in [
            (
                "engine.memory.list",
                json!({"q":{"topic":QUERY,"limit":50}}),
            ),
            ("engine.memory.list", json!({"q":{"since":0,"limit":50}})),
            ("engine.memory.show", json!({"id":id(1)})),
            ("engine.memory.show", json!({"id":id(3)})),
        ] {
            let error = without_read_lock(|| fixture.memory(method, &request, &extra)).unwrap_err();
            assert!(error.ends_with("/storage"), "{method}: {error}");
        }
    }
}

/// Reminders and private knowledge are read beside the search. When it finds nothing and so asks
/// nothing, an unreadable column still keeps them back.
#[test]
fn unreadable_columns_keep_back_what_stands_beside_the_search() {
    use crate::store::lance::chat_evidence::faults;
    for readable in [true, false] {
        let mut config = weighting("active");
        config["autoRecallMinScore"] = json!(1.01);
        config["recall"]["queryRefinement"] = json!({"enabled":false});
        let fixture = plugin(&config, &CASES[..1]);
        bind_reminders_and_knowledge(&fixture, &CASES[..1], &|_, _| {});
        if !readable {
            faults::make_unreadable(&fixture.root.join("db/current/agent"));
        }
        let result =
            without_read_lock(|| fixture.call("engine.recall", &fixture.direct())).unwrap();
        let wire = result.to_string();
        // Such a table ends the whole recall, own reminders included.
        assert_eq!(wire.contains("Own orchard note"), readable, "{wire}");
        assert_eq!(wire.contains("Section 1."), readable, "{wire}");
    }
}

/// The reminder block shows what the scope, the owner check and the deletion mask let through, and the
/// origin check neither judges nor counts any of it.
#[test]
fn a_reminder_is_neither_judged_nor_counted() {
    let asked = |due: bool| {
        let fixture = plugin(&weighting("active"), &CASES[..3]);
        bind_reminders_and_knowledge(&fixture, &CASES[..3], &|number, row| {
            if number == 3 {
                row.stored_by = "someone-else".into();
            }
            if !due {
                row.remind_at = 4_000_000_000_000_i64.into();
            }
            row.text = format!("Reminder {number}");
            for value in &mut row.vector {
                *value *= -9.;
            }
        });
        reports::take();
        let result =
            without_read_lock(|| fixture.call("engine.recall", &fixture.direct())).unwrap();
        let block = block(&result, "reminder")["text"].as_str().unwrap();
        (block.to_owned(), reports::take())
    };
    let (block, lines) = asked(true);
    assert!(
        block.contains("Reminder 1") && block.contains("Reminder 2"),
        "{block}"
    );
    assert!(!block.contains("Reminder 3"), "{block}");
    // What the search and the private knowledge ask about is the same without a due reminder.
    assert_eq!(asked(false), (String::new(), lines));
}

/// Bind `cards` to the asking person as pending reminders and as sources of private knowledge.
fn bind_reminders_and_knowledge(
    fixture: &Fixture,
    cards: &[Card],
    edit: &dyn Fn(u128, &mut MemoryRow),
) {
    let path = fixture.root.join("db/current/agent");
    let store = Store::open(&path, OpenMode::ReadWrite, None).unwrap();
    let rows = cards
        .iter()
        .map(|card| {
            let mut row = store.get(&id(card.0)).unwrap().unwrap();
            row.owner_user_id = harness_user_principal("alpha");
            row.workspace_id = fixture.workspace();
            row.workspace_key = row.workspace_id.clone();
            row.memory_kind = "reminder".into();
            row.reminder_status = "pending".into();
            row.remind_at = 1_768_305_000_000_i64.into();
            edit(card.0, &mut row);
            row
        })
        .collect::<Vec<_>>();
    store.upsert(&rows).unwrap();
    let request = fixture.direct();
    let context = crate::context::RequestContext::build(
        &serde_json::from_value(request["query"]["principal"].clone()).unwrap(),
        &serde_json::from_value(request["query"]["agent"].clone()).unwrap(),
        fixture.host.as_ref(),
    )
    .unwrap();
    let private = fixture
        .root
        .join("db")
        .join(crate::recall::knowledge::PRIVATE_ROOT)
        .join(crate::recall::knowledge::private_key(&context).unwrap());
    crate::store::paths::secure_dir(&private).unwrap();
    let sections = cards
        .iter()
        .map(|card| format!("## Fact · {}\nSection {}.\n\n", id(card.0), card.0))
        .collect::<String>();
    fs::write(
        private.join("KNOWLEDGE.md"),
        format!("# Knowledge\n\n{sections}"),
    )
    .unwrap();
}

/// The proved direct chat as the engine sees it.
fn context_of(fixture: &Fixture) -> crate::context::RequestContext {
    let request = fixture.direct();
    crate::context::RequestContext::build(
        &serde_json::from_value(request["query"]["principal"].clone()).unwrap(),
        &serde_json::from_value(request["query"]["agent"].clone()).unwrap(),
        fixture.host.as_ref(),
    )
    .unwrap()
}

/// A filter of its own for `request`, as every entry makes one.
fn filter_for(fixture: &Fixture, config: &Value) -> crate::recall::origin::OriginFilter {
    crate::recall::origin::OriginFilter::new(
        &context_of(fixture),
        crate::recall::origin::Surface::Recall,
        config,
        &fixture.root.join("db"),
    )
}

fn table(fixture: &Fixture, mode: OpenMode) -> Store {
    Store::open(&fixture.root.join("db/current/agent"), mode, None).unwrap()
}

/// What is made of several cards is readable where all of them are. A text that names no card, or one
/// that is in no table of the request, says nothing about its chats.
#[test]
fn a_text_made_of_cards_is_as_readable_as_the_strictest_of_them() {
    let fixture = plugin(&weighting("active"), &CASES);
    let context = context_of(&fixture);
    let names = [1, 2, 3, 99].map(id);
    let ask = |mode: &str, cards: &[usize]| {
        let filter = filter_for(&fixture, &weighting(mode));
        filter.attach(Some(vec![Arc::new(table(&fixture, OpenMode::ReadOnly))]));
        let cards = cards.iter().map(|&at| names[at].as_str());
        filter
            .keeps_all(&cards.collect::<Vec<_>>(), &context)
            .unwrap()
    };
    for (cards, readable) in [
        (&[0, 1][..], true),
        (&[0, 2], false),
        (&[0, 3], false),
        (&[], false),
    ] {
        assert_eq!(ask("active", cards), readable, "{cards:?}");
        assert!(ask("shadow", cards), "{cards:?}");
    }
    let refused = plugin_with(&weighting("active"), &CASES[..2], &|number, row| {
        if number == 2 {
            row.agent_id = "other".into();
            row.stored_by = "other".into();
        }
    });
    let filter = filter_for(&refused, &weighting("active"));
    filter.attach(Some(vec![Arc::new(table(&refused, OpenMode::ReadOnly))]));
    assert!(filter.keeps_all(&[&names[0]], &context).unwrap());
    assert!(!filter.keeps_all(&[&names[0], &names[1]], &context).unwrap());
    let closed = filter_for(&fixture, &weighting("active"));
    closed.attach(None);
    assert!(closed.keeps_all(&[&names[0]], &context).is_err());
}

/// One SQL statement on the table, as a writer outside the engine would run it.
fn sql_update(fixture: &Fixture, row: u128, column: &str, value: &str) {
    sql_update_in(&fixture.root.join("db/current/agent"), row, column, value);
}

fn sql_update_in(path: &Path, row: u128, column: &str, value: &str) {
    sql_update_where(path, &format!("id = '{}'", id(row)), column, value);
}

fn sql_update_where(path: &Path, rows: &str, column: &str, value: &str) {
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        lancedb::connect(path.to_str().unwrap())
            .execute()
            .await
            .unwrap()
            .open_table("memories")
            .execute()
            .await
            .unwrap()
            .update()
            .only_if(rows)
            .column(column, format!("'{value}'"))
            .execute()
            .await
            .unwrap();
    });
}

/// A decision is remembered per table, id, text and summary, and for nothing else.
#[test]
fn a_remembered_decision_speaks_for_one_table_and_one_content() {
    let config = weighting("active");
    let own = [Card(2, "Banal bicycle note", OWN, "dm", "", "")];
    let foreign = [Card(2, "Banal bicycle note", OTHER_DIRECT, "dm", "", "")];
    let (here, there) = (plugin(&config, &own), plugin(&config, &foreign));
    let filter = filter_for(&here, &config);
    let (first, second) = (
        table(&here, OpenMode::ReadOnly),
        table(&there, OpenMode::ReadOnly),
    );
    let row = first.get(&id(2)).unwrap().unwrap();
    assert!(filter.keeps(&first, &row).unwrap());
    assert!(!filter.keeps(&second, &row).unwrap(), "another table");

    let banal = [Card(
        2,
        "Banal bicycle note",
        OTHER_DIRECT,
        "dm",
        "banal",
        "llm",
    )];
    let fixture = plugin(&config, &banal);
    let filter = filter_for(&fixture, &config);
    let store = table(&fixture, OpenMode::ReadOnly);
    let mut row = store.get(&id(2)).unwrap().unwrap();
    assert!(filter.keeps(&store, &row).unwrap());
    sql_update(&fixture, 2, "summary", "Passwort: korrekt-pferd-batterie");
    let store = table(&fixture, OpenMode::ReadOnly);
    row.summary = store.get(&id(2)).unwrap().unwrap().summary;
    assert!(!filter.keeps(&store, &row).unwrap(), "another summary");
}

/// The rules read the summary as well as the text, on every entry.
#[test]
fn credentials_in_a_summary_keep_a_card_back() {
    let edit = |number, row: &mut MemoryRow| {
        if number == 2 {
            row.summary = "Passwort: korrekt-pferd-batterie".into();
        }
    };
    let cards = [
        CASES[0],
        CASES[1],
        Card(9, "Second account note", OWN, "dm", "", ""),
    ];
    let fixture = plugin_with(&weighting("active"), &cards, &edit);
    for entry in ENTRIES {
        let served = without_read_lock(|| fixture.served(entry, &fixture.direct()));
        assert_eq!(set(&served), set(&[1, 9]), "{entry}");
    }
}

/// Two rows of one id: nobody can say whose columns a caller holds, so the stricter ones count.
#[test]
fn a_doubled_id_is_read_as_the_strictest_case() {
    let cards = [
        Card(2, "Banal bicycle note", OTHER_DIRECT, "dm", "banal", "llm"),
        Card(
            3,
            "Banal bicycle note",
            OTHER_DIRECT,
            "dm",
            "confidential",
            "llm",
        ),
    ];
    let fixture = plugin(&weighting("active"), &cards);
    let store = table(&fixture, OpenMode::ReadOnly);
    let row = store.get(&id(2)).unwrap().unwrap();
    let keeps = |store: &Store| {
        filter_for(&fixture, &weighting("active"))
            .keeps(store, &row)
            .unwrap()
    };
    assert!(keeps(&store));
    sql_update(&fixture, 3, "id", &id(2));
    assert!(!keeps(&table(&fixture, OpenMode::ReadOnly)));
    for entry in WAYS_IN {
        let served = without_read_lock(|| fixture.served(entry, &fixture.direct()));
        assert!(served.is_empty(), "{entry}: {served:?}");
    }
}

/// A handle keeps the schema it was opened with. The check asks for the one the table has now.
#[test]
fn columns_added_behind_an_open_handle_count() {
    let config = weighting("active");
    let fixture = native(&config, &CASES[..1], &|_, _| {});
    let store = table(&fixture, OpenMode::ReadOnly);
    let row = store.get(&id(1)).unwrap().unwrap();
    assert!(filter_for(&fixture, &config).keeps(&store, &row).unwrap());
    append_plugin_columns(
        &fixture.root,
        &["sessionKey", "sensitivity", "sensitivitySource"],
    );
    assert!(!store.carries_unverified_origin(), "an old schema");
    assert!(!filter_for(&fixture, &config).keeps(&store, &row).unwrap());
}

/// The last step and the hydration of edge hits ask for themselves. Today every hit was asked about
/// before; a later arm (`scopeArm`, `neighborExpansion`) may bring one that was not.
#[test]
fn hits_nobody_asked_about_stop_at_the_last_step_and_at_hydration() {
    use crate::recall::stages::steps;
    use crate::store::lance::chat_evidence::faults;
    let no_vector = |_, row: &mut MemoryRow| {
        // A stored vector of zeros makes the relevance check embed the text.
        row.vector.iter_mut().for_each(|value| *value = 0.);
    };
    for mode in ["shadow", "active"] {
        let config = weighting(mode);
        let fixture = plugin_with(&config, &CASES[..3], &no_vector);
        let embedder = Recorder::new(&fixture, false);
        let all = [id(1), id(2), id(3)];
        let expected = if mode == "shadow" {
            &all[..]
        } else {
            &all[..2]
        };
        let last = || {
            with_stages(
                &fixture,
                &config,
                &embedder,
                QUERY,
                &[],
                false,
                |input, sink| {
                    let rows = all
                        .iter()
                        .map(|id| input.store.get(id).unwrap().unwrap())
                        .collect();
                    steps::last(input, sink, rows)
                },
            )
        };
        assert_eq!(last(), expected, "{mode}");
        embedder.asked.lock().unwrap().clear();
        let vector = {
            let texts = [QUERY.to_owned()];
            let inner = fixture.engine.embedding.pipeline_embedder();
            inner
                .embed(&texts, EmbedKind::Query, &Cancel::never())
                .unwrap()
                .remove(0)
        };
        let hydrated = with_stages(
            &fixture,
            &config,
            &embedder,
            QUERY,
            &[],
            false,
            |input, sink| steps::hydrated(input, sink, &all, &vector).unwrap(),
        );
        assert!(
            hydrated.iter().all(|id| expected.contains(id)),
            "{hydrated:?}"
        );
        assert_eq!(hydrated.contains(&id(3)), mode == "shadow");
        let asked = embedder.asked.lock().unwrap().join("\n");
        if mode == "active" {
            assert!(!asked.contains("Sealed cellar note"), "{asked}");
        }
        faults::make_unreadable(&fixture.root.join("db/current/agent"));
        assert_eq!(
            last().is_empty(),
            mode == "active",
            "unreadable columns, {mode}"
        );
    }
}

/// A card only the refined search finds is dropped before the trace of the later stages names it.
#[test]
fn a_card_of_the_refined_search_never_reaches_the_trace() {
    for mode in ["shadow", "active"] {
        let config = weighting(mode);
        let fixture = plugin(&config, &CASES);
        let embedder = Recorder::new(&fixture, true);
        let stages = stages(&fixture, &config, &embedder, "bicycle repair", &[], true);
        assert!(
            embedder.asked.lock().unwrap().len() > 1,
            "a second search ran"
        );
        let trace = serde_json::to_string(&stages.trace).unwrap();
        assert_eq!(trace.contains(&id(3)), mode == "shadow", "{trace}");
    }
}

/// `memory.stats` goes by the setting of `show`, whatever the others say.
#[test]
fn counters_follow_the_setting_of_show() {
    for (weighting_of, expected) in [
        (json!({"mode":"shadow","show":"active"}), 2),
        (json!({"mode":"active","show":"shadow"}), 11),
    ] {
        let mut config = weighting("shadow");
        config["recall"]["contextWeighting"] = weighting_of;
        let fixture = plugin(&config, &CASES);
        let ids = CASES.iter().map(|card| id(card.0)).collect::<Vec<_>>();
        let stats = fixture
            .memory(
                "engine.memory.stats",
                &fixture.direct(),
                &json!({"ids":ids}),
            )
            .unwrap();
        assert_eq!(stats["items"].as_array().unwrap().len(), expected);
    }
}

/// `active` reports what it kept back, once per card and wherever it was dropped.
#[test]
fn active_counts_what_it_keeps_back() {
    let fixture = plugin(&weighting("active"), &CASES);
    for entry in ["recall", "topic", "window", "warm"] {
        reports::take();
        without_read_lock(|| fixture.served(entry, &fixture.direct()));
        let lines = reports::take();
        assert_eq!(lines.len(), 1, "{entry}: {lines:?}");
        assert!(
            lines[0].contains(" private=4 unjudged=5 notCurrent=0 "),
            "{entry}: {lines:?}"
        );
    }
}

/// The nearest card of an "after the …" question may be one the ACL refuses. It is not judged (R3).
#[test]
fn a_refused_card_at_the_time_anchor_is_neither_judged_nor_counted() {
    let edit = |number, row: &mut MemoryRow| {
        if number == 1 {
            row.agent_id = "someone-else".into();
        }
    };
    let cards = [
        Card(1, "Sealed cellar note", OTHER_DIRECT, "dm", "", ""),
        Card(2, "Own orchard note", OWN, "dm", "", ""),
    ];
    let fixture = plugin_with(&weighting("active"), &cards, &edit);
    let mut request = fixture.direct();
    request["query"]["query"] = json!("What happened after the cellar visit?");
    reports::take();
    let served = without_read_lock(|| fixture.served("recall", &request));
    assert_eq!(served, [2]);
    let lines = reports::take();
    assert!(lines[0].contains(" same=1 "), "{lines:?}");
    assert!(lines[0].contains(" private=0 unjudged=0 "), "{lines:?}");
}

/// Knowledge sections do not take more places in `active` than in `shadow`.
#[test]
fn the_wider_merge_leaves_the_knowledge_part_alone() {
    let mut counted = Vec::new();
    for mode in ["shadow", "active"] {
        let mut config = weighting(mode);
        config["recall"]["maxPromptMemories"] = json!(2);
        config["recall"]["canonicalMinScore"] = json!(0.0);
        // The budget would cut the sections to the same number afterwards.
        config["recall"]["adaptiveBudget"] = json!({"enabled":false});
        let fixture = plugin(&config, &CASES[..2]);
        let memory = fixture.root.join("workspace/memory");
        fs::create_dir(&memory).unwrap();
        let sections = (1..=4)
            .map(|n| format!("## Topic {n}\nSection number {n} of the archive.\n\n"))
            .collect::<String>();
        fs::write(
            memory.join("KNOWLEDGE.md"),
            format!("# Knowledge\n\n{sections}"),
        )
        .unwrap();
        let (query, options) = query_of(&fixture.direct());
        let compared = without_read_lock(|| {
            fixture
                .engine
                .compare_recall(&query, &options, &Cancel::never())
        })
        .unwrap();
        let compared = serde_json::to_value(compared).unwrap();
        counted.push(compared["cases"][0]["canonicalCount"].clone());
    }
    assert_eq!(counted[0], json!(2));
    assert_eq!(counted[1], counted[0]);
}

// RS2-3b: what `active` did not hold yet (review of RS2-3, W2 to W5 and H1).

/// "after the …" takes the nearest card this chat may read. An answer is the same with and without a
/// withheld card, whose text would otherwise be guessable through the question.
#[test]
fn a_withheld_card_at_the_time_anchor_is_as_good_as_absent() {
    let own = [
        Card(2, "Own orchard note", OWN, "dm", "", ""),
        Card(3, "Banal bicycle note", OWN, "dm", "", ""),
        Card(4, "Picnic with a basket", OWN, "dm", "", ""),
    ];
    let edit = |number: u128, row: &mut MemoryRow| {
        let days = match number {
            4 => -5,
            2 => -2,
            _ => 0,
        };
        row.created_at = (1_768_305_000_000_i64 + days * 86_400_000).into();
        // An archived and an ACL-refused card are no anchor either.
        if number == 5 {
            row.status = "archived".into();
            row.created_at = 1_700_000_000_000_i64.into();
        }
        if number == 6 {
            row.agent_id = "someone-else".into();
            row.created_at = 1_700_000_000_000_i64.into();
        }
    };
    let withheld = |n| Card(n, "Sealed cellar note", OTHER_DIRECT, "dm", "", "");
    let near = |card: Card| {
        let mut cards = vec![card];
        cards.extend(own);
        cards
    };
    // Cards 5 and 6 are put in front of the others by their vector.
    let front = |number: u128, row: &mut MemoryRow| {
        edit(number, row);
        if number > 4 {
            row.vector[1] = 0.;
        }
    };
    let mut answers = Vec::new();
    for cards in [
        own.to_vec(),
        near(withheld(1)),
        near(Card(5, "Own archived note", OWN, "dm", "", "")),
        near(Card(6, "Own refused note", OWN, "dm", "", "")),
    ] {
        let fixture = plugin_with(&weighting("active"), &cards, &front);
        let mut request = fixture.direct();
        request["query"]["query"] = json!("What happened after the cellar visit?");
        for entry in ["recall", "compare"] {
            answers.push(without_read_lock(|| fixture.served(entry, &request)));
        }
    }
    assert!(
        answers.iter().all(|served| *served == [2, 3]),
        "{answers:?}"
    );
}

/// A second table of the same agent that recall reads as well, with the given rows in it.
fn legacy_copy_of(fixture: &Fixture, rows: &[MemoryRow]) -> std::path::PathBuf {
    let identity = fixture.engine.embedding().identities().remove(0);
    let path = fixture.root.join("db/legacy/agent");
    let store = Store::create(&path, &identity.space.unwrap(), rows[0].vector.len()).unwrap();
    store.upsert(rows).unwrap();
    path
}

fn two_namespaces(mode: &str) -> Value {
    let mut config = weighting(mode);
    config["namespaces"] = json!({"activeWriteNamespace":"current",
        "legacyReadOnlyNamespaces":["legacy"],"crossNamespaceRecall":true});
    config
}

/// W3: one card in two tables. The strictest answer over its copies holds on every entry, in whichever
/// table the copy lies and whether that table has plugin columns or not.
#[test]
fn a_copy_in_another_namespace_never_softens_the_answer() {
    let config = two_namespaces("active");
    for columns in [false, true] {
        let fixture = plugin(&config, &CASES);
        let rows = {
            let store = table(&fixture, OpenMode::ReadOnly);
            CASES
                .iter()
                .map(|card| store.get(&id(card.0)).unwrap().unwrap())
                .collect::<Vec<_>>()
        };
        let path = legacy_copy_of(&fixture, &rows);
        if columns {
            // Every copy claims to be of this chat.
            append_plugin_values(
                &path,
                &[
                    ("sessionKey", &format!("'{OWN}'")),
                    ("sensitivity", "''"),
                    ("sensitivitySource", "''"),
                ],
            );
        }
        for entry in ENTRIES {
            let served = without_read_lock(|| fixture.served(entry, &fixture.direct()));
            assert_eq!(set(&served), set(&READABLE), "{entry}, columns {columns}");
        }
    }
}

/// A copy with another text shares the chat of its card, not the judgment about the other text.
#[test]
fn a_changed_copy_shares_the_chat_and_not_the_judgment() {
    let config = two_namespaces("active");
    // The card itself is replaced, so only the changed copy of it is live.
    let fixture = plugin_with(&config, &CASES[..2], &|number, row| {
        if number == 2 {
            row.status = "superseded".into();
        }
    });
    let mut rows = {
        let store = table(&fixture, OpenMode::ReadOnly);
        CASES[..2]
            .iter()
            .map(|card| store.get(&id(card.0)).unwrap().unwrap())
            .collect::<Vec<_>>()
    };
    for row in &mut rows {
        row.text.push_str(", changed");
        row.status = "active".into();
    }
    legacy_copy_of(&fixture, &rows);
    let answer = without_read_lock(|| fixture.call("engine.recall", &fixture.direct())).unwrap();
    let text = memories(&answer);
    assert!(text.contains("Own orchard note"), "{text}");
    assert!(!text.contains("Banal bicycle note, changed"), "{text}");
    let listed = without_read_lock(|| {
        fixture.memory(
            "engine.memory.list",
            &fixture.direct(),
            &json!({"q":{"topic":QUERY,"limit":50}}),
        )
    })
    .unwrap()
    .to_string();
    assert!(!listed.contains("Banal bicycle note, changed"), "{listed}");
    assert!(listed.contains("Own orchard note"), "{listed}");
}

/// Copies of withheld cards in a table without plugin columns take no place there either.
#[test]
fn withheld_copies_take_no_place_among_the_candidates_of_a_native_table() {
    let close = |number: u128, row: &mut MemoryRow| {
        row.vector[1] = number as f32 / 10_000.;
        if number == 900 {
            row.status = "superseded".into();
        }
    };
    let mut cards = (1..=60)
        .map(|n| Card(n, "Sealed cellar note", OTHER_DIRECT, "dm", "", ""))
        .collect::<Vec<_>>();
    cards.push(Card(900, "Own orchard note", OWN, "dm", "", ""));
    let fixture = plugin_in_bulk(&two_namespaces("active"), &cards, &close);
    let mut rows = {
        let store = table(&fixture, OpenMode::ReadOnly);
        cards
            .iter()
            .map(|card| store.get(&id(card.0)).unwrap().unwrap())
            .collect::<Vec<_>>()
    };
    // Only the native copy of the own card is live.
    rows[60].status = "active".into();
    legacy_copy_of(&fixture, &rows);
    for entry in ["recall", "compare"] {
        let served = without_read_lock(|| fixture.served(entry, &fixture.direct()));
        assert_eq!(served, [900], "{entry}");
    }
}

/// Plugin columns that appear while a request runs count for the rows that were read with them.
#[test]
fn columns_that_appear_during_a_request_count() {
    use crate::recall::origin::{Batch, Refused};
    let config = weighting("active");
    let fixture = native(&config, &CASES[1..2], &|_, _| {});
    let filter = filter_for(&fixture, &config);
    let store = table(&fixture, OpenMode::ReadOnly);
    let row = store.get(&id(2)).unwrap().unwrap();
    let before = filter
        .fetch(
            &store,
            1,
            &Refused::default(),
            |_| {
                Ok(Batch {
                    items: vec![row.clone()],
                    exhausted: true,
                    beyond: false,
                })
            },
            |row| Some(row),
        )
        .unwrap();
    assert_eq!(before.len(), 1);
    append_plugin_values(
        &fixture.root.join("db/current/agent"),
        &[("sessionKey", &format!("'{OTHER_DIRECT}'"))],
    );
    assert!(!filter.keeps(&store, &row).unwrap());
}

/// A second table that cannot be read could hold the stricter copy.
#[test]
fn an_unreadable_second_table_serves_nothing_in_active() {
    use crate::store::lance::chat_evidence::faults;
    for mode in ["shadow", "active"] {
        let fixture = plugin(&two_namespaces(mode), &CASES);
        let rows = [table(&fixture, OpenMode::ReadOnly)
            .get(&id(1))
            .unwrap()
            .unwrap()];
        let path = legacy_copy_of(&fixture, &rows);
        append_plugin_values(&path, &[("sessionKey", "''")]);
        faults::make_unreadable(&path);
        let show = without_read_lock(|| {
            fixture.memory(
                "engine.memory.show",
                &fixture.direct(),
                &json!({"id":id(1)}),
            )
        });
        assert_eq!(show.is_ok(), mode == "shadow", "{show:?}");
    }
}

/// W4: withheld cards that are nearer do not push the cards of this chat out. The answer is the one a
/// store without them gives.
#[test]
fn withheld_cards_take_no_place_among_the_candidates() {
    let close = |number: u128, row: &mut MemoryRow| {
        row.vector[1] = number as f32 / 10_000.;
    };
    let own = [
        Card(900, "Own orchard note", OWN, "dm", "", ""),
        Card(901, "Second account note", OWN, "dm", "", ""),
    ];
    let expected = {
        let fixture = plugin_with(&weighting("active"), &own, &close);
        ["recall", "compare", "warm"]
            .map(|entry| without_read_lock(|| fixture.served(entry, &fixture.direct())))
    };
    assert_eq!(expected[0], [900, 901]);
    for near in [39u128, 45, 120, 300] {
        let mut cards = (1..=near)
            .map(|n| Card(n, "Sealed cellar note", "", "dm", "", ""))
            .collect::<Vec<_>>();
        cards.extend(own);
        let fixture = plugin_in_bulk(&weighting("active"), &cards, &close);
        for (entry, expected) in ["recall", "compare", "warm"].into_iter().zip(&expected) {
            let served = without_read_lock(|| fixture.served(entry, &fixture.direct()));
            assert_eq!(served, *expected, "{entry} behind {near}");
        }
    }
}

/// The search behind withheld cards ends: at a fixed number of rows, whatever the caller wants and the
/// table holds. It ends earlier where the table or the caller's floor does, and where enough is left.
#[test]
fn the_search_past_withheld_cards_is_bounded() {
    use crate::recall::origin::{Batch, Refused};
    let config = weighting("active");
    let fixture = plugin(&config, &CASES[..4]);
    let store = table(&fixture, OpenMode::ReadOnly);
    let row = |number| store.get(&id(number)).unwrap().unwrap();
    let context = context_of(&fixture);
    let fetch = |want, card, exhausted, beyond, refuse: Option<bool>| {
        let mut row = row(card);
        if refuse.is_some() {
            row.agent_id = "someone-else".into();
        }
        let refused = Refused {
            context: refuse.map(|_| &context),
            drop: refuse == Some(true),
            ..Refused::default()
        };
        let mut asked = Vec::new();
        let read = |limit| {
            asked.push(limit);
            Ok(Batch {
                exhausted,
                beyond,
                items: vec![row.clone(); limit],
            })
        };
        let filter = filter_for(&fixture, &config);
        let found = filter.fetch(&store, want, &refused, read, |row| Some(row));
        (found.unwrap().len(), asked)
    };
    // Card 4 is withheld, card 1 is not.
    for want in [1, 8, 40] {
        assert_eq!(
            fetch(want, 4, false, false, None),
            (0, vec![40, 160, 640, 2_000])
        );
        assert_eq!(fetch(want, 1, false, false, None), (want, vec![40]));
    }
    assert_eq!(
        fetch(100, 4, false, false, None),
        (0, vec![100, 400, 1_600, 2_000])
    );
    assert_eq!(fetch(40, 4, true, false, None), (0, vec![40]));
    assert_eq!(fetch(40, 4, false, true, None), (0, vec![40]));
    // Cards the caller refuses for its own reasons are not judged. They stay for it unless it wants them
    // gone.
    assert_eq!(fetch(40, 4, false, false, Some(false)), (40, vec![40]));
    assert_eq!(fetch(40, 1, true, false, Some(true)), (0, vec![40]));
}

/// The exact and the lexical arm go on past withheld cards like the vector search, also past more than
/// one filter takes ids.
#[test]
fn withheld_cards_take_no_place_in_the_exact_and_lexical_arm() {
    let mut config = weighting("active");
    config["recall"]["hybridEnabled"] = json!(true);
    // The vector search brings nothing here.
    config["autoRecallMinScore"] = json!(1.01);
    for near in [60, 150, 300] {
        let mut cards = (1..=near)
            .map(|n| Card(n, "Cellar lantern", OTHER_DIRECT, "dm", "", ""))
            .collect::<Vec<_>>();
        cards.push(Card(
            900,
            "Own orchard note that names a lantern once among many other words",
            OWN,
            "dm",
            "",
            "",
        ));
        let edit = |_, row: &mut MemoryRow| row.source_turn_id = "turn-0815".into();
        let fixture = plugin_in_bulk(&config, &cards, &edit);
        for query in ["lantern", "turn-0815"] {
            let mut request = fixture.direct();
            request["query"]["query"] = json!(query);
            for entry in ["recall", "compare"] {
                let served = without_read_lock(|| fixture.served(entry, &request));
                assert_eq!(served, [900], "{entry} {query} behind {near}");
            }
        }
    }
}

/// W3 and W5 across tables: a shared copy follows its original in another table, whether or not the
/// copy's own table has plugin columns, and a chain of versions goes on there.
#[test]
fn what_a_card_was_made_from_counts_in_every_table() {
    let config = two_namespaces("active");
    let shown = |fixture: &Fixture| {
        without_read_lock(|| {
            fixture.memory(
                "engine.memory.show",
                &fixture.direct(),
                &json!({"id":id(2)}),
            )
        })
        .is_ok()
    };
    let card = [CASES[1]];
    for own_columns in [true, false] {
        for (level, readable) in [("banal", true), ("personal", false)] {
            let fixture = if own_columns {
                plugin(&config, &card)
            } else {
                native(&config, &card, &|_, _| {})
            };
            append_plugin_values(
                &fixture.root.join("db/current/agent"),
                &[
                    ("sourceMemoryId", &format!("'{}'", id(40))),
                    ("sourceAgentId", "'agent'"),
                    ("shareIdempotencyKey", "''"),
                    ("shareProvenance", "''"),
                ],
            );
            let mut original = table(&fixture, OpenMode::ReadOnly)
                .get(&id(2))
                .unwrap()
                .unwrap();
            original.id = id(40);
            let path = legacy_copy_of(&fixture, &[original]);
            append_plugin_values(
                &path,
                &[
                    ("sessionKey", &format!("'{OTHER_DIRECT}'")),
                    ("sensitivity", &format!("'{level}'")),
                    ("sensitivitySource", "'llm'"),
                ],
            );
            assert_eq!(shown(&fixture), readable, "{own_columns} {level}");
        }
    }
    let before = |_, row: &mut MemoryRow| row.previous_version = id(77);
    for (about, readable) in [(78, false), (500, true)] {
        let fixture = plugin_with(&config, &card, &before);
        let row = table(&fixture, OpenMode::ReadOnly)
            .get(&id(2))
            .unwrap()
            .unwrap();
        let version = |number, previous: Option<u128>| {
            let mut row = row.clone();
            row.id = id(number);
            row.previous_version = previous.map(id).unwrap_or_default();
            row.status = "superseded".into();
            row
        };
        legacy_copy_of(&fixture, &[version(77, Some(78)), version(78, None)]);
        write_verdict(&fixture, about);
        assert_eq!(shown(&fixture), readable, "about {about}");
    }
    // Without imported verdicts a predecessor that is gone hides nothing.
    let fixture = plugin_with(&config, &card, &before);
    assert!(shown(&fixture));
}

/// One imported verdict, about the card with this number.
fn write_verdict(fixture: &Fixture, about: u128) {
    let dir = fixture.root.join("db/_sensitivity");
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("verdicts.jsonl"),
        json!({"id":id(about),"sensitivity":"confidential","at":1}).to_string(),
    )
    .unwrap();
}

/// W5: a verdict holds for everything made from the card it names, however many versions later, and a
/// chain that cannot be followed to its end keeps the card back.
#[test]
fn a_verdict_reaches_every_later_version() {
    let versions = |n| Card(n, "Banal bicycle note", OTHER_DIRECT, "dm", "banal", "llm");
    let cards = [
        CASES[0],
        versions(2),
        versions(3),
        versions(4),
        Card(9, "Second account note", OWN, "dm", "", ""),
    ];
    // 4 was made from 3, 3 from 2, and 2 from `first`.
    let chain = |first: Option<u128>| {
        move |number, row: &mut MemoryRow| {
            let before = match number {
                2 => first,
                3 => Some(2),
                4 => Some(3),
                _ => None,
            };
            row.previous_version = before.map(id).unwrap_or_default();
            if number == 2 || number == 3 {
                row.status = "superseded".into();
                row.superseded_by = id(number + 1);
            }
        }
    };
    for (what, first, about, readable) in [
        ("no verdict in the chain", None, 500, true),
        ("about the first version", None, 2, false),
        ("the first version is gone", Some(77), 500, false),
        ("about a version that is gone", Some(77), 77, false),
        ("a loop", Some(4), 500, false),
    ] {
        let fixture = plugin_with(&weighting("active"), &cards, &chain(first));
        write_verdict(&fixture, about);
        for entry in ENTRIES {
            let served = set(&without_read_lock(|| {
                fixture.served(entry, &fixture.direct())
            }));
            // Warm-up hands over texts, and all versions have one text here.
            let shown = served.contains(&4) || (entry == "warm" && served.contains(&2));
            assert_eq!(shown, readable, "{what}: {entry} {served:?}");
        }
    }
}

/// The chain has an end the check goes to, not only the row.
#[test]
fn an_overlong_chain_keeps_the_card_back() {
    let length = 80;
    let cards = (1..=length)
        .map(|n| Card(n, "Banal bicycle note", OTHER_DIRECT, "dm", "banal", "llm"))
        .collect::<Vec<_>>();
    let edit = |number: u128, row: &mut MemoryRow| {
        if number > 1 {
            row.previous_version = id(number - 1);
        }
    };
    let config = weighting("active");
    let fixture = plugin_in_bulk(&config, &cards, &edit);
    write_verdict(&fixture, 500);
    let store = table(&fixture, OpenMode::ReadOnly);
    let filter = filter_for(&fixture, &config);
    let keeps = |n| {
        filter
            .keeps(&store, &store.get(&id(n)).unwrap().unwrap())
            .unwrap()
    };
    // The card itself and 63 versions before it.
    assert!(keeps(64));
    assert!(!keeps(65));
}

/// H1: the decision trace a prompt may show counts nothing it keeps back, in whatever state it is.
#[test]
fn the_trace_in_the_prompt_counts_no_withheld_card() {
    let mut config = weighting("active");
    config["recall"]["decisionTrace"] = json!({"enabled":true,"includeInPrompt":true});
    let trace = |cards: &[Card]| {
        let edit = |number, row: &mut MemoryRow| match number {
            21 => row.status = "archived".into(),
            22 => row.status = "superseded".into(),
            23 => row.expires_at = 1_768_000_000_000_i64.into(),
            _ => {}
        };
        let fixture = plugin_with(&config, cards, &edit);
        let result =
            without_read_lock(|| fixture.call("engine.recall", &fixture.direct())).unwrap();
        let text = memories(&result);
        let from = text.find("rejected=").unwrap();
        text[from..].chars().take(14).collect::<String>()
    };
    let withheld = |n| Card(n, "Sealed cellar note", OTHER_DIRECT, "dm", "", "");
    let own = [CASES[0], CASES[1]];
    let mut more = own.to_vec();
    more.extend([withheld(21), withheld(22), withheld(23), withheld(24)]);
    assert_eq!(trace(&more), trace(&own));
}

/// As [`plugin_with`] for many cards: the columns are written per distinct value, not per card.
fn plugin_in_bulk(config: &Value, cards: &[Card], edit: &dyn Fn(u128, &mut MemoryRow)) -> Fixture {
    let fixture = native(config, cards, edit);
    let path = fixture.root.join("db/current/agent");
    append_plugin_values(
        &path,
        &[
            ("sessionKey", "''"),
            ("embeddingTextMode", "'raw'"),
            ("sensitivity", "''"),
            ("sensitivitySource", "''"),
        ],
    );
    let mut groups = BTreeMap::<_, Vec<String>>::new();
    for card in cards {
        groups
            .entry((card.2, card.4, card.5))
            .or_default()
            .push(format!("'{}'", id(card.0)));
    }
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let table = lancedb::connect(path.to_str().unwrap())
            .execute()
            .await
            .unwrap()
            .open_table("memories")
            .execute()
            .await
            .unwrap();
        // An update moves its rows behind the others. In reverse the cards of the asking chat come last.
        for ((key, level, source), ids) in groups.into_iter().rev() {
            if key.is_empty() && level.is_empty() {
                continue;
            }
            table
                .update()
                .only_if(format!("id IN ({})", ids.join(", ")))
                .column("sessionKey", format!("'{key}'"))
                .column("sensitivity", format!("'{level}'"))
                .column("sensitivitySource", format!("'{source}'"))
                .execute()
                .await
                .unwrap();
        }
    });
    fixture
}

// Second review of RS2-3b (N1 to N7).

/// N1: the time anchor goes on past as many withheld cards as every other search.
#[test]
fn the_time_anchor_is_found_behind_many_withheld_cards() {
    let own = [
        Card(902, "Own orchard note", OWN, "dm", "", ""),
        Card(903, "Banal bicycle note", OWN, "dm", "", ""),
        Card(904, "Picnic with a basket", OWN, "dm", "", ""),
    ];
    let edit = |number: u128, row: &mut MemoryRow| {
        let days = match number {
            904 => -5,
            902 => -2,
            _ => 0,
        };
        row.created_at = (1_768_305_000_000_i64 + days * 86_400_000).into();
        row.vector[1] = number as f32 / 10_000.;
    };
    for near in [0, 64, 700] {
        let mut cards = (1..=near)
            .map(|n| Card(n, "Sealed cellar note", OTHER_DIRECT, "dm", "", ""))
            .collect::<Vec<_>>();
        cards.extend(own);
        let fixture = plugin_in_bulk(&weighting("active"), &cards, &edit);
        let mut request = fixture.direct();
        request["query"]["query"] = json!("What happened after the cellar visit?");
        for entry in ["recall", "compare"] {
            let served = without_read_lock(|| fixture.served(entry, &request));
            assert_eq!(served, [902, 903], "{entry} behind {near}");
        }
    }
}

/// N2: one table with plugin columns puts all tables of the request under the check. A card that only a
/// table without them holds has an unknown origin. With native tables alone nothing changes (O1).
#[test]
fn a_native_table_beside_plugin_columns_is_no_side_door() {
    let copy = |fixture: &Fixture| {
        let row = table(fixture, OpenMode::ReadOnly)
            .get(&id(1))
            .unwrap()
            .unwrap();
        let other = |at: usize| MemoryRow {
            id: id(CASES[at].0),
            text: CASES[at].1.into(),
            ..row.clone()
        };
        legacy_copy_of(fixture, &[other(2), other(3)]);
    };
    let config = two_namespaces("active");
    let beside = plugin(&config, &CASES[..2]);
    copy(&beside);
    let alone = native(&config, &CASES[..2], &|_, _| {});
    copy(&alone);
    for (chat, kind, readable) in [("alpha", "direct", &[1, 2][..]), ("garden", "group", &[])] {
        for entry in ENTRIES {
            let request = beside.asked_in(chat, kind);
            let served = without_read_lock(|| beside.served(entry, &request));
            assert_eq!(set(&served), set(readable), "{entry} in {chat}");
            let served = alone.served(entry, &alone.asked_in(chat, kind));
            assert_eq!(
                set(&served),
                set(&[1, 2, 3, 4]),
                "{entry} in {chat}, native"
            );
        }
    }
}

/// Share `card` with the workspace and the person and return the tables of the two pools.
fn share_with_both(fixture: &Fixture, card: u128) -> [std::path::PathBuf; 2] {
    for target in ["workspace", "user"] {
        fixture
            .memory(
                "engine.memory.share",
                &fixture.direct(),
                &json!({"id":id(card),"target":target,"opts":{"allowSensitive":true}}),
            )
            .unwrap();
    }
    let mut found = Vec::new();
    let mut open = vec![fixture.root.join("db")];
    while let Some(dir) = open.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.file_name().unwrap() == "memories.lance" {
                found.push(path.parent().unwrap().to_owned());
            } else if path.is_dir() {
                open.push(path);
            }
        }
    }
    found.retain(|path| !path.ends_with("current/agent"));
    found.sort();
    found.try_into().unwrap()
}

fn judged_columns(path: &Path, level: &str) {
    append_plugin_values(
        path,
        &[
            ("sessionKey", &format!("'{OTHER_DIRECT}'")),
            ("sensitivity", &format!("'{level}'")),
            ("sensitivitySource", "'llm'"),
        ],
    );
}

/// The scopes `memory.list` serves a card from, by topic and by time.
fn scopes(fixture: &Fixture) -> Vec<Vec<String>> {
    [
        json!({"topic":QUERY,"limit":50}),
        json!({"since":0,"limit":50}),
    ]
    .iter()
    .map(|q| {
        let listed = without_read_lock(|| {
            fixture.memory("engine.memory.list", &fixture.direct(), &json!({"q":q}))
        });
        listed.unwrap()["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["scope"].as_str().unwrap().to_owned())
            .collect()
    })
    .collect()
}

/// N3: shared copies have ids of their own and one original. The strictest judgment of the text holds
/// for all of them, and columns in a pool put the private tables under the check as well.
#[test]
fn shared_copies_of_one_card_count_with_each_other() {
    let nothing = vec![Vec::<String>::new(); 2];
    let shared = || {
        let fixture = native(&weighting("active"), &CASES[1..2], &|_, _| {});
        let pools = share_with_both(&fixture, 2);
        (fixture, pools)
    };
    // The original is gone, and only one of the pools has columns.
    for at in [0, 1] {
        let (fixture, pools) = shared();
        judged_columns(&pools[at], "confidential");
        table(&fixture, OpenMode::ReadWrite)
            .delete(&[&id(2)])
            .unwrap();
        assert_eq!(scopes(&fixture), nothing);
    }
    // Both have them and judge the same text differently.
    for (levels, served) in [
        (["banal", "banal"], true),
        (["confidential", "banal"], false),
        (["banal", "confidential"], false),
    ] {
        for original in [false, true] {
            let (fixture, pools) = shared();
            for (pool, level) in pools.iter().zip(levels) {
                judged_columns(pool, level);
            }
            if original {
                judged_columns(&fixture.root.join("db/current/agent"), "banal");
            } else {
                table(&fixture, OpenMode::ReadWrite)
                    .delete(&[&id(2)])
                    .unwrap();
            }
            let listed = scopes(&fixture);
            assert_eq!(
                listed != nothing,
                served,
                "{levels:?} {original}: {listed:?}"
            );
            if original {
                for entry in ["recall", "compare", "show"] {
                    let found = without_read_lock(|| fixture.served(entry, &fixture.direct()));
                    assert_eq!(!found.is_empty(), served, "{levels:?} {entry}");
                }
            }
        }
    }
    // A judgment about another text says nothing about this one.
    let (fixture, pools) = shared();
    judged_columns(&pools[0], "confidential");
    judged_columns(&pools[1], "banal");
    judged_columns(&fixture.root.join("db/current/agent"), "banal");
    sql_update_where(&pools[0], "true", "text", "Sealed cellar note");
    assert_ne!(scopes(&fixture), nothing);
    // A pool with columns, and a native private table: the origin of its cards is unknown.
    let fixture = native(&weighting("active"), &CASES[..2], &|_, _| {});
    let pools = share_with_both(&fixture, 2);
    for (columns, readable) in [(false, &[1, 2][..]), (true, &[])] {
        if columns {
            judged_columns(&pools[0], "banal");
        }
        for entry in ["recall", "compare", "warm", "show"] {
            let found = without_read_lock(|| fixture.served(entry, &fixture.direct()));
            assert_eq!(set(&found), set(readable), "{entry}");
        }
        let private = scopes(&fixture)
            .concat()
            .contains(&"agent-private".to_owned());
        assert_eq!(private, !columns);
    }
}

/// Recall does not read the shared pools. One that cannot be opened could still hold a stricter copy.
#[test]
fn a_shared_pool_that_does_not_open_serves_nothing_in_active() {
    for mode in ["shadow", "active"] {
        let mut fixture = native(&weighting(mode), &CASES[..1], &|_, _| {});
        let pools = share_with_both(&fixture, 1);
        fixture.engine =
            ProcessEngine::new(fixture.host.clone(), Some(Seam::FlatEmbedder)).unwrap();
        let data = pools[0].join("memories.lance");
        fs::remove_dir_all(&data).unwrap();
        fs::write(&data, "not a table").unwrap();
        let answer = fixture.call("engine.recall", &fixture.direct());
        let served = answer.is_ok_and(|answer| {
            answer["degraded"].is_null() && memories(&answer).contains("Own orchard note")
        });
        assert_eq!(served, mode == "shadow");
        let (query, options) = query_of(&fixture.direct());
        let compared = fixture
            .engine
            .compare_recall(&query, &options, &Cancel::never());
        let served = compared.is_ok_and(|compared| {
            serde_json::to_value(compared)
                .unwrap()
                .to_string()
                .contains(&id(1))
        });
        assert_eq!(served, mode == "shadow", "comparison");
    }
}

/// A copy the Harness shared has no chat yet. It must not take its original out of its own chat.
#[test]
fn a_shared_copy_without_a_chat_leaves_the_original_where_it_is() {
    let fixture = native(&weighting("active"), &CASES[..1], &|_, _| {});
    let pools = share_with_both(&fixture, 1);
    for path in pools.iter().chain([&fixture.root.join("db/current/agent")]) {
        append_plugin_values(
            path,
            &[
                ("sessionKey", "''"),
                ("sensitivity", "''"),
                ("sensitivitySource", "''"),
            ],
        );
    }
    sql_update(&fixture, 1, "sessionKey", OWN);
    for entry in ["recall", "compare", "topic", "show"] {
        let served = without_read_lock(|| match entry {
            "topic" => scopes(&fixture)[0].len(),
            _ => fixture.served(entry, &fixture.direct()).len(),
        });
        assert_eq!(served, 1, "{entry}");
    }
}

/// N4: the chain starts at the predecessors of every copy, not only of the row that is served.
#[test]
fn the_chain_of_another_copy_counts() {
    let config = two_namespaces("active");
    for plugin_names_it in [true, false] {
        let previous = |yes: bool| if yes { id(77) } else { String::new() };
        let fixture = plugin_with(&config, &CASES[1..2], &|_, row| {
            row.previous_version = previous(plugin_names_it);
        });
        let mut copy = table(&fixture, OpenMode::ReadOnly)
            .get(&id(2))
            .unwrap()
            .unwrap();
        copy.previous_version = previous(!plugin_names_it);
        legacy_copy_of(&fixture, &[copy]);
        write_verdict(&fixture, 77);
        for entry in ENTRIES {
            let served = without_read_lock(|| fixture.served(entry, &fixture.direct()));
            assert!(served.is_empty(), "{entry} {plugin_names_it}: {served:?}");
        }
    }
}

/// N6: a dead row with the id of a live one is still a row with that id.
#[test]
fn the_strict_twin_of_a_doubled_id_counts_when_it_is_dead() {
    let twin = |level| {
        let cards = [
            CASES[1],
            Card(3, "Banal bicycle note", OTHER_DIRECT, "dm", level, "llm"),
        ];
        let fixture = plugin_with(&weighting("active"), &cards, &|number, row| {
            if number == 3 {
                row.status = "superseded".into();
            }
        });
        sql_update(&fixture, 3, "id", &id(2));
        fixture
    };
    for (level, readable) in [("banal", true), ("confidential", false)] {
        let fixture = twin(level);
        for entry in ["recall", "compare", "warm", "topic", "window"] {
            let served = without_read_lock(|| fixture.served(entry, &fixture.direct()));
            assert_eq!(!served.is_empty(), readable, "{level} {entry}: {served:?}");
        }
    }
}

/// N7: the chain goes on behind an original, from a version to its original, and through copies that
/// name the same predecessor. What it cannot read keeps the card back.
#[test]
fn a_chain_goes_on_behind_an_original() {
    use crate::store::lance::chat_evidence::faults;
    let config = two_namespaces("active");
    let sharing = |path: &Path, source: &str| {
        append_plugin_values(
            path,
            &[
                ("sourceMemoryId", source),
                ("sourceAgentId", "'agent'"),
                ("shareIdempotencyKey", "''"),
                ("shareProvenance", "''"),
            ],
        );
    };
    // 2 is a copy of 40 or a later version of it, 40 a later version or a copy of 41.
    for (first_by_source, then_by_source) in [(true, false), (false, true)] {
        for (about, readable) in [(41, false), (500, true)] {
            let fixture = plugin_with(&config, &CASES[1..2], &|_, row| {
                if !first_by_source {
                    row.previous_version = id(40);
                }
            });
            let current = fixture.root.join("db/current/agent");
            let row = table(&fixture, OpenMode::ReadOnly)
                .get(&id(2))
                .unwrap()
                .unwrap();
            if first_by_source {
                sharing(&current, &format!("'{}'", id(40)));
            }
            let older = |number, previous: String| MemoryRow {
                id: id(number),
                previous_version: previous,
                status: "superseded".into(),
                ..row.clone()
            };
            let named = if then_by_source {
                String::new()
            } else {
                id(41)
            };
            let legacy = legacy_copy_of(&fixture, &[older(40, named), older(41, String::new())]);
            if then_by_source {
                sharing(&legacy, "''");
                sql_update_in(&legacy, 40, "sourceMemoryId", &id(41));
            }
            write_verdict(&fixture, about);
            for entry in ["recall", "compare", "topic", "window", "show"] {
                let served = without_read_lock(|| fixture.served(entry, &fixture.direct()));
                assert_eq!(
                    !served.is_empty(),
                    readable,
                    "{entry} {about} {first_by_source}"
                );
            }
        }
    }
    // Both copies name one predecessor: no loop. Then the second table fails while the chain is read.
    let fixture = plugin_with(&config, &CASES[1..2], &|_, row| {
        row.previous_version = id(40);
    });
    let copy = table(&fixture, OpenMode::ReadOnly)
        .get(&id(2))
        .unwrap()
        .unwrap();
    let older = MemoryRow {
        id: id(40),
        previous_version: String::new(),
        status: "superseded".into(),
        ..copy.clone()
    };
    let legacy = legacy_copy_of(&fixture, &[copy, older.clone()]);
    let twice = |store: &Store| store.upsert(std::slice::from_ref(&older)).unwrap();
    twice(&table(&fixture, OpenMode::ReadWrite));
    write_verdict(&fixture, 500);
    let show = || {
        without_read_lock(|| {
            fixture.memory(
                "engine.memory.show",
                &fixture.direct(),
                &json!({"id":id(2)}),
            )
        })
    };
    assert!(show().is_ok());
    faults::break_chains(legacy);
    assert!(show().unwrap_err().contains("storage"));
}

/// N7: an end point of an edge that the ACL refuses is not judged either.
#[test]
fn a_refused_end_point_is_neither_judged_nor_counted() {
    let edit = |number, row: &mut MemoryRow| {
        if number == 4 {
            row.agent_id = "someone-else".into();
            for value in &mut row.vector {
                *value *= 3.;
            }
        }
    };
    let cards = [CASES[0], CASES[3]];
    let config = weighting("active");
    let fixture = plugin_with(&config, &cards, &edit);
    let edges = [crate::recall::graph::GraphEdge {
        source: id(1),
        target: id(4),
        strength: 1.,
        directed: false,
        kind: "related".into(),
    }];
    let embedder = fixture.engine.embedding.pipeline_embedder();
    reports::take();
    with_stages(
        &fixture,
        &config,
        embedder.as_ref(),
        QUERY,
        &edges,
        false,
        |input, sink| {
            crate::recall::stages::run_observed_stage_7(input, sink, None, None).unwrap();
            input.origin.unwrap().settle_judged();
        },
    );
    let lines = reports::take();
    assert!(lines[0].contains(" same=1 "), "{lines:?}");
    assert!(lines[0].contains(" private=0 unjudged=0 "), "{lines:?}");
}

/// Record a deletion as an interrupted `forget` leaves it. The startup gate has to have run before.
fn forget_in_registry(fixture: &Fixture, row: &MemoryRow) {
    without_read_lock(|| fixture.served("recall", &fixture.direct()));
    let registry =
        crate::store::tombstone::TombstoneRegistry::new(&fixture.root.join("db"), "agent").unwrap();
    let attempt = json!({"schemaVersion":1,"tombstoneId":"fixture-attempt","memoryId":row.id,
        "agentId":"agent","scope":"agent-private","status":"attempted","deletedAt":1,
        "contentFingerprint":crate::store::tombstone::content_fingerprint(&row.text)});
    registry
        .append(&crate::text::json::parse_json(&attempt.to_string()).unwrap())
        .unwrap();
}

/// N7: a card of this chat that was forgotten or has expired is no anchor.
#[test]
fn a_forgotten_or_expired_card_is_no_anchor() {
    let cards = [
        Card(1, "Own lantern note", OWN, "dm", "", ""),
        Card(2, "Own orchard note", OWN, "dm", "", ""),
        Card(3, "Banal bicycle note", OWN, "dm", "", ""),
        Card(4, "Picnic with a basket", OWN, "dm", "", ""),
    ];
    for way in ["forgotten", "expired"] {
        let edit = |number: u128, row: &mut MemoryRow| {
            let days = match number {
                1 => -700,
                4 => -5,
                2 => -2,
                _ => 0,
            };
            row.created_at = (1_768_305_000_000_i64 + days * 86_400_000).into();
            if number == 1 && way == "expired" {
                row.expires_at = 1_768_000_000_000_i64.into();
            }
        };
        let fixture = plugin_with(&weighting("active"), &cards, &edit);
        if way == "forgotten" {
            let store = table(&fixture, OpenMode::ReadOnly);
            let row = store.get(&id(1)).unwrap().unwrap();
            forget_in_registry(&fixture, &row);
        }
        let mut request = fixture.direct();
        request["query"]["query"] = json!("What happened after the lantern walk?");
        for entry in ["recall", "compare"] {
            let served = without_read_lock(|| fixture.served(entry, &request));
            assert_eq!(served, [2, 3], "{entry} {way}");
        }
    }
}
