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
            row.created_at = (1_768_305_000_000_i64 - card.0 as i64 * 1_000).into();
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

/// The reminder block and the private knowledge of a recall show card text as well.
#[test]
fn reminders_and_private_knowledge_follow_the_same_check() {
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
        assert_eq!(
            reminder.contains("Sealed cellar note"),
            expected,
            "{reminder}"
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
    let row = store.get(&id(2)).unwrap().unwrap();
    let evidence = |row: &MemoryRow| store.chat_evidence(&[row]).unwrap().unwrap().remove(0);
    assert_eq!(evidence(&row)["sensitivity"], "banal");
    let mut text = row.clone();
    text.text.push('!');
    let mut summary = row.clone();
    summary.summary = "Another summary".into();
    let mut gone = row.clone();
    gone.id = id(999);
    for stale in [text, summary, gone] {
        assert_eq!(evidence(&stale), Value::Null);
    }
}

/// The stages of one table alone, with their trace, for what an answer no longer shows.
fn stages(
    fixture: &Fixture,
    config: &Value,
    embedder: &dyn embedding::EmbeddingProvider,
    query: &str,
    edges: &[crate::recall::graph::GraphEdge],
    // The exact arm with a floor no score reaches, which makes the refiner look at the top hit.
    refined: bool,
) -> crate::recall::stages::StageSnapshot {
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
    run_observed_stage_7(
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
        Some(crate::recall::namespace_trace::TraceLimits::default()),
        None,
    )
    .unwrap()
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

/// The refiner puts words of the top hit into a second query, which goes to the embedding provider, and
/// the trace lists every candidate. A withheld card is gone before both.
#[test]
fn a_withheld_card_reaches_neither_the_refined_query_nor_the_candidate_trace() {
    use crate::embedding::{EmbedError, EmbeddingProvider, VectorSpaceIdentity};

    struct Recorder(Arc<dyn EmbeddingProvider>, Mutex<Vec<String>>);
    impl EmbeddingProvider for Recorder {
        fn identity(&self) -> &VectorSpaceIdentity {
            self.0.identity()
        }
        fn embed(
            &self,
            texts: &[String],
            kind: EmbedKind,
            cancel: &Cancel,
        ) -> Result<Vec<Vec<f32>>, EmbedError> {
            self.1.lock().unwrap().extend_from_slice(texts);
            self.0.embed(texts, kind, cancel)
        }
    }
    for mode in ["shadow", "active"] {
        let config = weighting(mode);
        let fixture = plugin(&config, &CASES);
        let embedder = Recorder(
            fixture.engine.embedding.pipeline_embedder(),
            Mutex::default(),
        );
        let query = id(3);
        let stages = stages(&fixture, &config, &embedder, &query, &[], true);
        let asked = embedder.1.lock().unwrap().join("\n").to_lowercase();
        let trace = serde_json::to_string(&stages.trace).unwrap();
        let shown = mode == "shadow";
        assert_eq!(asked.contains("cellar"), shown, "{mode}: {asked}");
        assert_eq!(trace.contains(&id(3)), shown, "{mode}: {trace}");
        assert_eq!(stages.candidate_ids.contains(&id(3)), shown, "{mode}");
    }
}

/// "after the …" opens a time window at the date of the nearest card. A card this chat may not read must
/// not open it, or the choice of the other cards would tell its date.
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
    for (mode, expected) in [("shadow", vec![1, 3]), ("active", vec![2, 3])] {
        let fixture = plugin_with(&weighting(mode), &cards, &edit);
        let mut request = fixture.direct();
        request["query"]["query"] = json!("What happened after the cellar visit?");
        for entry in ["recall", "compare"] {
            let served = without_read_lock(|| fixture.served(entry, &request));
            assert_eq!(set(&served), set(&expected), "{entry} {mode}");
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
