//! What is kept back of a message comes out nowhere else: not in the whole it is a part of, not in an earlier
//! version, a copy or a dream that holds the same words. One long message of another chat, stored as capture
//! stores it, over every way the engine answers with the text of a card.
use super::*;
use crate::{
    context::RequestContext,
    ops::{
        context::OperationContext,
        memory::{ReadSource, ReadStores, SourceKind},
    },
};
use std::path::PathBuf;

const SECRET: &str = "under the stone";
const MESSAGE: &str = "Harvest begins on Monday. The orchard key lies under the stone.";
const HARMLESS: &str = "Apples ripen first. Pears follow.";

const CARDS: [Card; 9] = [
    Card(1, "Own orchard note", OWN, "dm", "", ""),
    // The message was judged banal as a whole. One of its parts was not.
    Card(2, MESSAGE, OTHER_DIRECT, "dm", "banal", "llm"),
    Card(
        3,
        "Harvest begins on Monday.",
        OTHER_DIRECT,
        "dm",
        "banal",
        "llm",
    ),
    Card(
        4,
        "The orchard key lies under the stone.",
        OTHER_DIRECT,
        "dm",
        "confidential",
        "llm",
    ),
    // The answer, stored in the same turn.
    Card(
        5,
        "The ladders are ready.",
        OTHER_DIRECT,
        "dm",
        "banal",
        "llm",
    ),
    // A message each part of which may be read.
    Card(6, HARMLESS, OTHER_DIRECT, "dm", "banal", "llm"),
    Card(7, "Apples ripen first.", OTHER_DIRECT, "dm", "banal", "llm"),
    Card(8, "Pears follow.", OTHER_DIRECT, "dm", "banal", "llm"),
    // A dream tells of it, and names no chat.
    Card(
        9,
        "In the dream the key was under the stone.",
        "",
        "dream",
        "",
        "",
    ),
];
/// What another direct chat may read of it.
const ALLOWED: [u128; 6] = [1, 3, 5, 6, 7, 8];

/// The turn, the group of parts and the message each card is from.
fn message(number: u128, row: &mut MemoryRow) {
    let (turn, parts, role, said) = match number {
        2 => ("turn-1", "", "user", MESSAGE),
        3 | 4 => ("turn-1", "parts-1", "user", MESSAGE),
        5 => ("turn-1", "", "assistant", "The ladders are ready."),
        6 => ("turn-2", "", "user", HARMLESS),
        7 | 8 => ("turn-2", "parts-2", "user", HARMLESS),
        _ => return,
    };
    row.source_turn_id = turn.into();
    row.chunk_group_id = parts.into();
    row.source_message_role = role.into();
    // Each part holds how the whole message begins.
    row.evidence_quote = said.into();
}

/// The cards an entry answers with.
fn read(fixture: &Fixture, entry: &str, request: &Value) -> BTreeSet<u128> {
    if entry != "warm" {
        return set(&fixture.served(entry, request));
    }
    fixture.seen.lock().unwrap().clear();
    let mut warm = request.clone();
    warm["query"]["warmOnly"] = json!(true);
    warm["options"]["reranker"] = json!("on");
    fixture.call("engine.recall", &warm).unwrap();
    let seen = fixture.seen.lock().unwrap().clone();
    let number = |text: &String| CARDS.iter().find(|card| card.1 == text).unwrap().0;
    seen.iter().map(number).collect()
}

/// Everything the entries say, word for word, and what a reranker got to see.
fn said(fixture: &Fixture, request: &Value) -> String {
    let mut request = request.clone();
    request["options"]["reranker"] = json!("on");
    let mut said = fixture.call("engine.recall", &request).unwrap().to_string();
    for list in [
        json!({"topic":QUERY,"limit":50}),
        json!({"since":0,"limit":50}),
    ] {
        let listed = fixture.memory("engine.memory.list", &request, &json!({"q":list}));
        said += &listed.unwrap().to_string();
    }
    for card in &CARDS {
        let shown = fixture.memory("engine.memory.show", &request, &json!({"id":id(card.0)}));
        said += &shown.map_or_else(|refused| refused, |card| card.to_string());
    }
    said + &fixture.seen.lock().unwrap().join("\n")
}

/// Recall, comparison, warm-up, both lists and `show`.
#[test]
fn a_part_that_is_kept_back_is_not_read_in_the_whole() {
    let mut config = weighting("active");
    config["recall"]["decisionTrace"] = json!({"enabled":true,"includeInPrompt":true});
    let fixture = plugin_with(&config, &CARDS, &message);
    without_read_lock(|| {
        for entry in ENTRIES {
            assert_eq!(
                read(&fixture, entry, &fixture.direct()),
                set(&ALLOWED),
                "{entry}"
            );
            // The chat it was said in reads all of it, a group nothing.
            let own = fixture.asked_in("beta", "direct");
            assert_eq!(
                read(&fixture, entry, &own),
                set(&[2, 3, 4, 5, 6, 7, 8]),
                "{entry}"
            );
            let group = fixture.asked_in("garden", "group");
            assert_eq!(read(&fixture, entry, &group), set(&[]), "{entry}");
        }
        assert!(!said(&fixture, &fixture.direct()).contains(SECRET));
        assert!(said(&fixture, &fixture.asked_in("beta", "direct")).contains(SECRET));
    });
    // Nothing is applied in `shadow`.
    let fixture = plugin_with(&weighting("shadow"), &CARDS, &message);
    let shown = without_read_lock(|| fixture.served("show", &fixture.direct()));
    assert_eq!(shown, [1, 2, 3, 4, 5, 6, 7, 8, 9]);
}

/// Why the part stays does not matter: a model, the rules, an imported verdict about it or about what it was
/// made from, or that nobody has judged it. One of another turn or role is no part of this message.
#[test]
fn the_whole_leaves_only_if_each_part_may() {
    const PART: &str = "The orchard key lies there.";
    let part = |text, level, source| Card(4, text, OTHER_DIRECT, "dm", level, source);
    type Edit = fn(&mut MemoryRow);
    let same: Edit = |_| {};
    let made_from: Edit = |row| row.previous_version = id(70);
    let other_turn: Edit = |row| row.source_turn_id = "turn-3".into();
    let answer: Edit = |row| row.source_message_role = "assistant".into();
    let no_role: Edit = |row| row.source_message_role = String::new();
    for (what, part, edit, verdict, readable) in [
        ("banal", part(PART, "banal", "llm"), same, None, true),
        ("nobody", part(PART, "", ""), same, None, false),
        // The rules alone never judge a card (R-RS27-4).
        (
            "the word of rules",
            part(PART, "personal", "rules"),
            same,
            None,
            false,
        ),
        ("a model", part(PART, "personal", "llm"), same, None, false),
        (
            "the rules",
            part("Passwort: korrekt-pferd-batterie", "banal", "llm"),
            same,
            None,
            false,
        ),
        (
            "stored rules",
            part(PART, "confidential", "rules"),
            same,
            None,
            false,
        ),
        (
            "an unreadable level",
            part(PART, "public", "llm"),
            same,
            None,
            false,
        ),
        (
            "an unreadable source",
            part(PART, "banal", "somebody"),
            same,
            None,
            false,
        ),
        (
            "a verdict",
            part(PART, "banal", "llm"),
            same,
            Some(4),
            false,
        ),
        ("a verdict alone", part(PART, "", ""), same, Some(4), false),
        (
            "one about its source",
            part(PART, "", ""),
            made_from,
            Some(70),
            false,
        ),
        (
            "another turn",
            part(PART, "confidential", "llm"),
            other_turn,
            None,
            true,
        ),
        (
            "another role",
            part(PART, "confidential", "llm"),
            answer,
            None,
            true,
        ),
        (
            "no role",
            part(PART, "confidential", "llm"),
            no_role,
            None,
            false,
        ),
    ] {
        let edit = |number: u128, row: &mut MemoryRow| {
            message(number, row);
            if number == 4 {
                edit(row);
            }
        };
        let fixture = plugin_with(&weighting("active"), &[CARDS[1], part], &edit);
        if let Some(about) = verdict {
            write_verdict(&fixture, about);
        }
        let shown = without_read_lock(|| fixture.served("show", &fixture.direct()));
        assert_eq!(shown.contains(&2), readable, "{what}: {shown:?}");
    }
}

/// A plugin also keeps the id the channel gave a message. It tells of cards without a turn what they are part
/// of. Two turns stay two messages, also with one id: a channel gives an id once for each of its chats.
#[test]
fn a_card_without_a_turn_is_known_by_the_id_of_its_message() {
    for (whole, part, readable) in [
        (["", "msg-1"], ["", "msg-1"], false),
        (["turn-1", "msg-1"], ["", "msg-1"], false),
        (["", "msg-1"], ["turn-1", "msg-1"], false),
        (["turn-1", "msg-1"], ["turn-1", "msg-2"], false),
        (["turn-1", "msg-1"], ["turn-2", "msg-1"], true),
        (["", "msg-1"], ["", "msg-2"], true),
        (["", ""], ["", ""], true),
    ] {
        let fixture = plugin_with(&weighting("active"), &[CARDS[1], CARDS[3]], &message);
        let path = fixture.root.join("db/current/agent");
        append_plugin_values(&path, &[("sourceMessageId", "''")]);
        for (number, [turn, id]) in [(2, whole), (4, part)] {
            sql_update(&fixture, number, "sourceTurnId", turn);
            sql_update(&fixture, number, "sourceMessageId", id);
        }
        let shown = without_read_lock(|| fixture.served("show", &fixture.direct()));
        assert_eq!(
            shown.contains(&2),
            readable,
            "{whole:?} {part:?}: {shown:?}"
        );
    }
}

/// The two knowledge files hold copies of cards.
#[test]
fn a_copy_of_the_whole_in_a_knowledge_file_stays_out() {
    for private in [true, false] {
        let fixture = plugin_with(&weighting("active"), &CARDS, &message);
        let path = fixture.root.join("db/current/agent");
        let owner = harness_user_principal("alpha");
        let place = fixture.workspace();
        for (column, value) in [
            ("ownerUserId", &owner),
            ("workspaceId", &place),
            ("workspaceKey", &place),
        ] {
            sql_update_where(&path, "true", column, value);
        }
        let folder = if private {
            let context = context_of(&fixture);
            let folder = fixture
                .root
                .join("db")
                .join(crate::recall::knowledge::PRIVATE_ROOT);
            let folder = folder.join(crate::recall::knowledge::private_key(&context).unwrap());
            crate::store::paths::secure_dir(&folder).unwrap();
            folder
        } else {
            fixture.root.join("workspace/memory")
        };
        fs::create_dir_all(&folder).unwrap();
        let section = |number: u128| format!("## Fact · {}\n\n> Section {number}.\n\n", id(number));
        let sections = [2, 3, 4, 6].map(section).concat();
        fs::write(
            folder.join("KNOWLEDGE.md"),
            format!("# Knowledge\n\n{sections}"),
        )
        .unwrap();
        let answer = without_read_lock(|| fixture.call("engine.recall", &fixture.direct()));
        let answer = answer.unwrap().to_string();
        let sections = [2, 3, 4, 6].map(|number| answer.contains(&format!("Section {number}.")));
        assert_eq!(
            sections,
            [false, true, false, true],
            "private {private}: {answer}"
        );
    }
}

/// A pattern rests on cards, and an edge leads to them.
#[test]
fn a_pattern_and_an_edge_do_not_lead_to_the_whole() {
    let config = weighting("active");
    // Only the first card is near enough to be found without the edges.
    let far = |number: u128, row: &mut MemoryRow| {
        message(number, row);
        if number != 1 {
            for value in row.vector.iter_mut() {
                *value *= 3.;
            }
        }
    };
    let fixture = plugin_with(&config, &CARDS, &far);
    let filter = filter_for(&fixture, &config);
    filter.attach(Some(vec![Arc::new(table(&fixture, OpenMode::ReadOnly))]));
    let context = context_of(&fixture);
    for (cards, readable) in [(&[1, 3][..], true), (&[1, 6], true), (&[1, 2], false)] {
        let cards = cards.iter().copied().map(id).collect::<Vec<_>>();
        let cards = cards.iter().map(String::as_str).collect::<Vec<_>>();
        assert_eq!(
            filter.keeps_all(&cards, &context).unwrap(),
            readable,
            "{cards:?}"
        );
    }
    let edge = |target| crate::recall::graph::GraphEdge {
        source: id(1),
        target: id(target),
        strength: 1.,
        directed: false,
        kind: "related".into(),
    };
    let edges = [2, 3, 4, 6, 9].map(edge);
    let embedder = fixture.engine.embedding.pipeline_embedder();
    let found = stages(&fixture, &config, embedder.as_ref(), QUERY, &edges, false);
    let found = found.ordered_ids.iter().cloned().collect::<BTreeSet<_>>();
    assert_eq!(found, BTreeSet::from([1, 3, 6].map(id)));
}

/// An operator gets the same cards as every other chat, and is told that some are missing.
#[test]
fn an_export_holds_nothing_of_it_and_says_so() {
    let fixture = plugin_with(&weighting("active"), &CARDS, &message);
    let mut request = fixture.asked_in("cli:alpha", "direct");
    request["query"]["principal"]["channel"] = json!("cli");
    for account in ["admin-export", "breakglass"] {
        request["query"]["principal"]["accountId"] = json!(account);
        let query = json!({"q":{"since":0,"limit":100}});
        let listed = without_read_lock(|| fixture.memory("engine.memory.list", &request, &query));
        let listed = listed.unwrap();
        assert_eq!(listed["truncated"], true, "{account}: {listed}");
        assert!(!listed.to_string().contains(SECRET), "{account}: {listed}");
    }
}

struct Leases(PathBuf);
impl ReadStores for Leases {
    fn sources(&self, _: &RequestContext) -> Result<Vec<ReadSource>, StoreError> {
        Ok(vec![ReadSource {
            store: Arc::new(Store::open(&self.0, OpenMode::ReadOnly, None)?),
            kind: SourceKind::Private,
            optional: false,
        }])
    }
}

/// An earlier version has a text and a judgment of its own. The walk ends at one that is kept back.
#[test]
fn an_earlier_version_is_asked_about_like_a_card() {
    // 3 was made from 2, and 2 from 1.
    let cards = [
        Card(
            1,
            "The key hangs in the shed.",
            OTHER_DIRECT,
            "dm",
            "banal",
            "llm",
        ),
        Card(
            2,
            "The key lies under the stone.",
            OTHER_DIRECT,
            "dm",
            "personal",
            "llm",
        ),
        Card(
            3,
            "The key was handed over.",
            OTHER_DIRECT,
            "dm",
            "banal",
            "llm",
        ),
    ];
    let versions = |number: u128, row: &mut MemoryRow| {
        row.version_number = u64::try_from(number).unwrap().into();
        if number > 1 {
            row.previous_version = id(number - 1);
        }
        if number < 3 {
            row.status = "superseded".into();
            row.superseded_by = id(number + 1);
        }
    };
    let walk = |mode: &str, chat: &str| {
        let fixture = plugin_with(&weighting(mode), &cards, &versions);
        let request = fixture.asked_in(chat, "direct");
        let principal: Principal =
            serde_json::from_value(request["query"]["principal"].clone()).unwrap();
        let agent: AgentContext =
            serde_json::from_value(request["query"]["agent"].clone()).unwrap();
        let reader = MemoryReader::new(
            Arc::new(OperationContext::new(fixture.host.clone())),
            Arc::new(Leases(fixture.root.join("db/current/agent"))),
            fixture.engine.embedding.pipeline_embedder(),
            fixture.root.join("db"),
        );
        let back = reader.history(&id(3), None, &principal, &agent, &Cancel::never());
        let back = back.unwrap().into_iter().map(|version| version.id);
        let last = reader.current_version(&id(1), None, &principal, &agent, &Cancel::never());
        (back.collect::<Vec<_>>(), last.unwrap().map(|row| row.id))
    };
    let all = [3, 2, 1].map(id).to_vec();
    assert_eq!(walk("active", "alpha"), (vec![id(3)], Some(id(1))));
    assert_eq!(walk("active", "beta"), (all.clone(), Some(id(3))));
    assert_eq!(walk("shadow", "alpha"), (all, Some(id(3))));
}

/// A list names an original once. A copy that is kept back does not take that place.
#[test]
fn a_copy_that_is_kept_back_hides_no_other_copy() {
    let cards = [
        Card(
            1,
            "The key lies there.",
            OTHER_DIRECT,
            "dm",
            "confidential",
            "llm",
        ),
        Card(2, "The key lies there.", OWN, "dm", "", ""),
    ];
    for (mode, expected) in [("active", 2), ("shadow", 1)] {
        let fixture = plugin(&weighting(mode), &cards);
        append_plugin_values(
            &fixture.root.join("db/current/agent"),
            &[
                ("sourceMemoryId", &format!("'{}'", id(40))),
                ("sourceAgentId", "'agent'"),
                ("shareIdempotencyKey", "''"),
                ("shareProvenance", "''"),
            ],
        );
        for entry in ["topic", "window"] {
            let served = without_read_lock(|| fixture.served(entry, &fixture.direct()));
            assert_eq!(served, [expected], "{mode} {entry}");
        }
    }
}
