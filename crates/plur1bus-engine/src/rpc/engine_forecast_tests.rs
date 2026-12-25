//! RS2-7g: `origin-forecast` says before the switch what `active` shows after it, in every chat.
use super::handover::{asks, call, core, files_under, id_of, share, user_pool};
use super::*;
use crate::{
    context::{harness_user_principal, RequestContext},
    recall::origin::{
        forecast,
        forecast::{predict, Prediction},
        RequestChat,
    },
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

const NOW: i64 = 1_768_305_600_000;
const OTHER_BOT: Chat = Chat {
    account: "OtherBot",
    key: "agent:agent:telegram:otherbot:direct:alpha",
    ..DIRECT
};
const ASKING: [Chat; 5] = [DIRECT, OTHER_BOT, GROUP, CHANNEL, TERMINAL];
const PERSONS: [&str; 2] = ["local-owner", "somebody-else"];

fn engine_in(root: &Path, mode: &str) -> (Arc<FakeHost>, ProcessEngine) {
    let host = core(root, mode);
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    (host, engine)
}
fn say(root: &Path, engine: &ProcessEngine, chat: Chat, person: &str, text: &str) -> String {
    let said = json!([{"role":"user","content":text}]);
    let mut turn = chat.turn(root, &format!("run-{text}"), &said);
    turn["principal"]["user"] = json!(harness_user_principal(person));
    capture(engine, serde_json::from_value(turn).unwrap());
    id_of(root, text)
}
fn of_person(mut request: Value, person: &str) -> Value {
    request["p"]["user"] = json!(harness_user_principal(person));
    request
}
pub(super) fn sql(table: &Path, id: &str, columns: &[(&str, &str)]) {
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let database = lancedb::connect(table.to_str().unwrap()).execute().await;
        let table = database.unwrap().open_table("memories").execute().await;
        let mut update = table.unwrap().update().only_if(format!("id = '{id}'"));
        for (column, value) in columns {
            update = update.column(*column, *value);
        }
        update.execute().await.unwrap();
    });
}

/// Cards of every kind the check tells apart, as `shadow` stores them. Returns the shared copies, each
/// with the person who may read it.
fn fill(root: &Path, has: impl Fn(&str) -> bool) -> Vec<(String, Option<&'static str>)> {
    let (_, engine) = engine_in(root, "shadow");
    let table = root.join("db/current/agent");
    let [owner, somebody] = PERSONS;
    let mut copies = Vec::new();
    for (at, chat) in ASKING.into_iter().enumerate() {
        say(
            root,
            &engine,
            chat,
            owner,
            &format!("Plain orchard note {at}."),
        );
    }
    say(
        root,
        &engine,
        DIRECT,
        somebody,
        "The other person likes the river.",
    );
    for (chat, text) in [
        (DIRECT, "Banal bicycle note of a direct chat."),
        (GROUP, "Banal ladder note of a group."),
    ] {
        let id = say(root, &engine, chat, owner, text);
        if has("sensitivity") {
            let judged = [("sensitivity", "'banal'"), ("sensitivitySource", "'llm'")];
            sql(&table, &id, &judged);
        }
    }
    let unknown = say(
        root,
        &engine,
        DIRECT,
        owner,
        "Nobody knows where this was said.",
    );
    if has("sessionKey") {
        sql(&table, &unknown, &[("sessionKey", "''"), ("origin", "''")]);
    }
    let doubtful = say(
        root,
        &engine,
        GROUP,
        owner,
        "The columns of this note disagree.",
    );
    sql(&table, &doubtful, &[("origin", "'dm'")]);
    let old = say(
        root,
        &engine,
        DIRECT,
        owner,
        "This note is older than the columns.",
    );
    if has("sessionKey") && !has("embeddingTextMode") {
        let nothing = ["sessionKey", "sensitivity", "sensitivitySource"].map(|name| (name, "NULL"));
        sql(&table, &old, &nothing);
    }
    let gone = say(root, &engine, DIRECT, owner, "This note is out of date.");
    sql(&table, &gone, &[("expiresAt", "1000")]);
    let forgotten = say(root, &engine, DIRECT, owner, "This note is forgotten.");
    let request = asks(root, DIRECT, &json!({"id":forgotten}));
    let known = |text: &str| id_of(root, text);
    if !has("embeddingTextMode") {
        call(&engine, "engine.memory.forget", &request).unwrap();
        for (text, target, chat) in [
            ("Plain orchard note 0.", "user", DIRECT),
            ("Plain orchard note 2.", "workspace", GROUP),
            ("This note is older than the columns.", "user", DIRECT),
        ] {
            let copy = share(root, &engine, chat, &known(text), target);
            copies.push((copy, (target == "user").then_some(owner)));
        }
        // A person judged the copy strictly, and that holds for its original as well.
        let ladder = known("Banal ladder note of a group.");
        let copy = share(root, &engine, GROUP, &ladder, "user");
        let judged = [
            ("sensitivity", "'confidential'"),
            ("sensitivitySource", "'manual'"),
        ];
        sql(&user_pool(root), &copy, &judged);
        copies.push((copy, Some(owner)));
    }
    copies
}

fn visible(
    root: &Path,
    engine: &ProcessEngine,
    chat: Chat,
    person: &str,
    ids: &BTreeSet<&str>,
) -> BTreeSet<String> {
    let request = |more: &Value| of_person(asks(root, chat, more), person);
    let list = request(&json!({"q":{"since":0,"limit":100}}));
    let listed = call(engine, "engine.memory.list", &list).unwrap();
    assert_eq!(listed["truncated"], false);
    let items = listed["items"].as_array().unwrap().iter();
    let listed = items
        .map(|item| item["id"].as_str().unwrap().to_owned())
        .filter(|id| ids.contains(id.as_str()))
        .collect::<BTreeSet<_>>();
    // `show` says the same about each of them.
    for id in ids {
        let shown = call(engine, "engine.memory.show", &request(&json!({"id":id}))).is_ok();
        assert_eq!(shown, listed.contains(*id), "{chat:?} {id}");
    }
    listed
}

fn asked(host: &FakeHost, root: &Path, chat: Chat) -> RequestChat {
    let request = asks(root, chat, &json!({}));
    let principal = serde_json::from_value(request["p"].clone()).unwrap();
    let agent = serde_json::from_value(request["a"].clone()).unwrap();
    RequestChat::from_request(&RequestContext::build(&principal, &agent, host).unwrap())
}

/// On the engine's own table, on a plugin's, and on one of a plugin that lacks columns: what the forecast
/// says about each card and each chat is what `memory.list` and `memory.show` answer there in `active`.
#[test]
fn a_forecast_is_what_active_shows_in_every_chat() {
    let kinds: [&[(&str, &str)]; 3] = [&[], &PLUGIN, &PLUGIN[..2]];
    for columns in kinds {
        let scratch = scratch();
        let root = scratch.path();
        if !columns.is_empty() {
            plugin_table(root, columns);
        }
        let has = |name: &str| {
            let own = columns.is_empty() && name != "embeddingTextMode";
            own || columns.iter().any(|(column, _)| *column == name)
        };
        let copies = without_read_lock(|| fill(root, has));
        let before = everything(root);
        let predicted = predict(&root.join("db"), NOW).unwrap();
        assert!(everything(root) == before, "a forecast writes nothing");

        let (host, engine) = engine_in(root, "active");
        let ids = |cards: &[_]| -> BTreeSet<String> {
            let cards = cards.iter();
            cards.map(|card: &forecast::Seen| card.id.clone()).collect()
        };
        let cards = ids(&predicted.cards);
        assert_eq!(cards.len(), 11 + usize::from(!columns.is_empty()));
        let owners = rows(root, "agent").into_iter();
        let owners = owners.map(|row| (row.id, row.owner_user_id));
        let owners = owners.collect::<BTreeMap<_, _>>();
        let mut seen_anywhere = 0;
        for chat in ASKING {
            let there = asked(&host, root, chat);
            for person in PERSONS {
                // Judged as its own person would be answered: only that person reaches the copies in the
                // table shared with them, and their verdicts.
                let theirs = |id: &str| owners[id] == harness_user_principal(person);
                let names = cards.iter().map(String::as_str).filter(|id| theirs(id));
                let names = names.collect();
                let found = without_read_lock(|| visible(root, &engine, chat, person, &names));
                let expected = predicted.cards.iter();
                let expected = expected.filter(|card| theirs(&card.id) && card.seen_in(&there));
                let expected = expected
                    .map(|card| card.id.clone())
                    .collect::<BTreeSet<_>>();
                assert_eq!(found, expected, "{columns:?} {chat:?} {person}");
                seen_anywhere += found.len();
            }
            for (copy, person) in &copies {
                let seen = predicted
                    .copies
                    .iter()
                    .find(|seen| seen.id == *copy)
                    .unwrap();
                let request = asks(root, chat, &json!({"id":copy}));
                let request = of_person(request, person.unwrap_or(PERSONS[1]));
                let shown = call(&engine, "engine.memory.show", &request).is_ok();
                assert_eq!(shown, seen.seen_in(&there), "{chat:?} {copy}");
            }
        }
        assert!(seen_anywhere >= 8, "{seen_anywhere}");
        assert_eq!(predicted.copies.len(), copies.len());
    }
}

/// The numbers of the command, for a store whose cards are known, and nothing but numbers.
#[test]
fn the_forecast_of_the_command_is_numbers_only() {
    let scratch = scratch();
    let root = scratch.path();
    let base = root.join("db");
    let copies = fill(root, |name| name != "embeddingTextMode");
    let memory = root.join("workspace-agent/memory");
    fs::create_dir_all(&memory).unwrap();
    let copy = |id: &str| format!("## 2026-01-13 · {id}\n\n> The text of a card.\n\n");
    let there = copy(&id_of(root, "Plain orchard note 0."));
    let old = copy(&id_of(root, "This note is older than the columns."));
    let gone = copy("00000000-0000-4000-8000-000000000777");
    let own = "## House\n\nThe roof is made of slate, says the owner.\n";
    fs::write(
        memory.join("KNOWLEDGE.md"),
        format!("{there}{old}{gone}{own}"),
    )
    .unwrap();
    let nameless = id_of(root, "Plain orchard note 4.");
    let table = root.join("db/current/agent");
    sql(&table, &nameless, &[("ownerUserId", "''")]);

    let numbers = forecast(&base, NOW).unwrap();
    let expected = json!({
        "cards": {
            "total": 11,
            "madeIn": {"directChat": 5, "group": 2, "channel": 1, "unknownChat": 2,
                "beforeOriginColumns": 1},
            "readIn": {"everyChat": 1, "everyDirectChat": 1, "ownChatOnly": 7, "noChat": 2},
        },
        "cardsWithoutPerson": 1,
        "cardsUnderAccountName": 4,
        // The persons in these chats are no Telegram ids, so no name of theirs can be assigned.
        "accountNames": {"names": 0, "cards": 0, "assignedNames": 0, "assignedCards": 0, "file": "none"},
        "sharedCopies": {
            "total": 4,
            "madeIn": {"directChat": 1, "group": 2, "channel": 0, "unknownChat": 1,
                "beforeOriginColumns": 0},
            "readIn": {"everyChat": 0, "everyDirectChat": 0, "ownChatOnly": 3, "noChat": 1},
        },
        "chats": 5,
        "promotedInWorkspace": {"files": 1, "copies": 3, "notInEveryChat": 2},
        "proposalsWithoutChat": {"pending": 0, "resolved": 0},
        "remindersWithoutPerson": 0,
    });
    assert_eq!(numbers, expected, "{numbers:#}");
    assert_eq!(copies.len(), 4);
}

/// The topics of a group are one chat in the forecast as well, and what it says is what `active` shows
/// there. It counts the direct chats under an account name as the plugin writes it, and names none.
#[test]
fn a_forecast_counts_a_group_with_topics_once_and_tells_account_names() {
    const BOT: Chat = Chat {
        account: "4711",
        ..DIRECT
    };
    const PLACES: [Chat; 8] = [
        TOPIC,
        OTHER_TOPIC,
        FORUM,
        OTHER_FORUM,
        MATRIX,
        MATRIX_THREAD,
        BOT,
        TERMINAL,
    ];
    let scratch = scratch();
    let root = scratch.path();
    let (_, engine) = engine_in(root, "shadow");
    let ids = PLACES.map(|chat| {
        let text = format!("Orchard note of {}.", chat.key);
        say(root, &engine, chat, PERSONS[0], &text)
    });
    drop(engine);
    let table = root.join("db/current/agent");
    let named = "'agent:agent:telegram:secret-name:direct:alpha'";
    let numbers = |named: usize, chats: usize| {
        let numbers = forecast(&root.join("db"), NOW).unwrap();
        assert_eq!(numbers["cardsUnderAccountName"], named, "{numbers:#}");
        assert_eq!(numbers["chats"], chats, "{numbers:#}");
        assert!(!numbers.to_string().contains("secret-name"));
    };
    numbers(0, 5);
    sql(&table, &ids[6], &[("sessionKey", named)]);
    numbers(1, 5);

    let predicted = predict(&root.join("db"), NOW).unwrap();
    let (host, engine) = engine_in(root, "active");
    let names = ids.iter().map(String::as_str).collect::<BTreeSet<_>>();
    let mut found = Vec::new();
    for chat in PLACES {
        let there = asked(&host, root, chat);
        let seen = visible(root, &engine, chat, PERSONS[0], &names);
        let expected = predicted.cards.iter().filter(|card| card.seen_in(&there));
        let expected = expected.map(|card| card.id.clone()).collect();
        assert_eq!(seen, expected, "{chat:?}");
        found.push(seen.len());
    }
    assert_eq!(found, [3, 3, 3, 1, 2, 2, 0, 1]);
}

/// Where no table says where its cards come from, nothing is held back, and an empty base has no cards.
#[test]
fn a_store_without_origin_columns_loses_nothing() {
    let scratch = scratch();
    let root = scratch.path();
    fill(root, |name| name != "embeddingTextMode");
    let tables = crate::verify::inventory::agent_tables(&root.join("db"));
    let shared = crate::verify::inventory::shared_tables(&root.join("db"));
    assert_eq!((tables.len(), shared.len()), (1, 2));
    for table in tables.iter().chain(&shared) {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let database = lancedb::connect(table.to_str().unwrap()).execute().await;
            let table = database.unwrap().open_table("memories").execute().await;
            let own = ["sessionKey", "sensitivity", "sensitivitySource"];
            table.unwrap().drop_columns(&own).await.unwrap();
        });
    }
    let numbers = forecast(&root.join("db"), NOW).unwrap();
    for part in ["cards", "sharedCopies"] {
        let part = &numbers[part];
        assert_eq!(part["readIn"]["everyChat"], part["total"], "{numbers:#}");
        assert_eq!(part["madeIn"]["beforeOriginColumns"], part["total"]);
    }
    let Prediction { cards, copies, .. } = predict(root, NOW).unwrap();
    assert!(cards.is_empty() && copies.is_empty());
}

/// A card that lies in two namespaces is one card, and a deletion on record holds for both rows.
#[test]
fn a_card_in_two_namespaces_counts_once() {
    let scratch = scratch();
    let root = scratch.path();
    let (_, engine) = engine_in(root, "shadow");
    let kept = say(
        root,
        &engine,
        DIRECT,
        PERSONS[0],
        "The orchard gate is painted in dark green.",
    );
    let gone = say(
        root,
        &engine,
        DIRECT,
        PERSONS[0],
        "The cellar key hangs behind the door.",
    );
    let (table, legacy) = (root.join("db/current/agent"), root.join("db/legacy/agent"));
    for (path, bytes) in everything(&table) {
        let copy = legacy.join(path.strip_prefix(&table).unwrap());
        crate::store::paths::secure_dir(copy.parent().unwrap()).unwrap();
        fs::write(copy, bytes).unwrap();
    }
    let counted = || {
        let cards = predict(&root.join("db"), NOW).unwrap().cards;
        cards.into_iter().map(|card| card.id).collect::<Vec<_>>()
    };
    assert_eq!(counted().len(), 2);
    let request = asks(root, DIRECT, &json!({"id":gone}));
    call(&engine, "engine.memory.forget", &request).unwrap();
    assert_eq!(counted(), [kept]);
}

fn everything(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = Vec::new();
    files_under(root, &mut files);
    let read = |path: PathBuf| (path.clone(), fs::read(path).unwrap());
    files.into_iter().map(read).collect()
}
