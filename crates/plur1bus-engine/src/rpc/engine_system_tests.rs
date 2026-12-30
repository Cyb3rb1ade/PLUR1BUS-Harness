//! RS2-7g: what the Core asks for as `system`. It lists and shows the cards of all chats, nothing else
//! changes for it, and what a dream promotes lies where only its person's chats read it.
use super::handover::{asks, call, core, files_under, id_of, share};
use super::*;
use crate::{
    contract::{Principal, TurnOrigin},
    jobs::authority::JobAuthority,
    rpc::diagnostics::reported,
};
use std::path::PathBuf;

const SAID: &str = "The orchard gate is painted in dark green.";
const IN_GROUP: &str = "The garden meeting begins at seven.";
const AT_TERMINAL: &str = "The cellar key hangs behind the door.";
const MISSING: &str = "00000000-0000-4000-8000-000000000777";
const PERSON: &str = "local-owner";

fn setup(weighting: &Value) -> (tempfile::TempDir, Arc<FakeHost>, ProcessEngine) {
    let scratch = scratch();
    let host = core(scratch.path(), "shadow");
    let mut config = serde_json::to_value(host.config()).unwrap();
    config["recall"]["contextWeighting"] = weighting.clone();
    config["recall"]["canonicalMinScore"] = json!(-1);
    config["neo"] = json!({"enabled":true});
    config["schicht15"] = json!({"enabled":true});
    host.set_config(serde_json::from_value(config).unwrap());
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    (scratch, host, engine)
}
fn say(root: &Path, engine: &ProcessEngine, chat: Chat, person: &str, text: &str) -> String {
    let said = json!([{"role":"user","content":text}]);
    let mut turn = chat.turn(root, &format!("run-{text}"), &said);
    turn["principal"]["user"] = json!(crate::context::harness_user_principal(person));
    capture(engine, serde_json::from_value(turn).unwrap());
    id_of(root, text)
}
/// The request as the Core sends it for its dreams: a terminal that names the machine, not the person.
fn system(root: &Path, more: &Value) -> Value {
    let mut request = asks(root, TERMINAL, more);
    request["p"]["user"] = json!(crate::context::harness_user_principal("host-and-user"));
    request["a"] = json!({"origin":"system","background":false});
    request
}
fn ids(answer: &Value) -> Vec<String> {
    let items = answer["items"].as_array().unwrap().iter();
    let mut ids = items
        .map(|item| item["id"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    ids.sort();
    ids
}

/// Dreams choose among all cards, an import looks for what is there already, and learning reads the card a
/// finding is about. All three ask as `system`, from an account in which nobody ever said anything.
#[test]
fn the_system_lists_shows_and_counts_the_cards_of_every_chat() {
    for mode in ["shadow", "active"] {
        let (scratch, _, engine) = setup(&json!({"mode":mode}));
        let root = scratch.path();
        let mut cards = vec![
            say(root, &engine, DIRECT, PERSON, SAID),
            say(root, &engine, GROUP, PERSON, IN_GROUP),
        ];
        cards.sort();
        for query in [json!({"since":0,"limit":100}), json!({"topic":SAID})] {
            let more = json!({"q":query});
            let listed = call(&engine, "engine.memory.list", &system(root, &more)).unwrap();
            assert_eq!(ids(&listed), cards, "{mode} {query}");
            assert_eq!(listed["truncated"], false, "{mode} {query}");
            let person = asks(root, TERMINAL, &more);
            let listed = call(&engine, "engine.memory.list", &person).unwrap();
            assert_eq!(ids(&listed).is_empty(), mode == "active", "{mode} {query}");
        }
        let more = json!({"ids":cards});
        let counted = call(&engine, "engine.memory.stats", &system(root, &more)).unwrap();
        assert_eq!(ids(&counted), cards, "{mode}");
        for id in &cards {
            for background in [false, true] {
                let mut request = system(root, &json!({"id":id}));
                request["a"]["background"] = json!(background);
                let shown = call(&engine, "engine.memory.show", &request);
                assert_eq!(shown.unwrap()["id"], id.as_str(), "{mode} {background}");
            }
        }
        // The rights are those of the agent, as before.
        let mut request = system(root, &json!({"q":{"since":0}}));
        request["p"]["agentId"] = json!("other");
        let listed = call(&engine, "engine.memory.list", &request).unwrap();
        assert!(ids(&listed).is_empty(), "{mode}");
    }
}

/// Everything else answers the system as it did: recall gives it nothing, and it changes and proposes
/// nothing. In `active` the answer is the one of `shadow`, and it does not tell a card from none.
#[test]
fn the_system_recalls_and_changes_nothing() {
    let mut answers = Vec::new();
    for mode in ["shadow", "active"] {
        let (scratch, _, engine) = setup(&json!({"mode":mode}));
        let root = scratch.path();
        let card = say(root, &engine, DIRECT, PERSON, SAID);
        let copy = share(root, &engine, DIRECT, &card, "workspace");
        let mut seen = Vec::new();
        for (method, more) in [
            ("forget", json!({})),
            ("correct", json!({"newText":"The gate is blue."})),
            ("share", json!({"target":"user"})),
        ] {
            for id in [&card, &copy, &MISSING.to_owned()] {
                let mut more = more.clone();
                more["id"] = json!(id);
                let refused = call(
                    &engine,
                    &format!("engine.memory.{method}"),
                    &system(root, &more),
                );
                seen.push(format!("{method} {}", refused.unwrap_err()));
            }
        }
        for id in [copy.as_str(), MISSING] {
            let mut request = system(root, &json!({"sharedId":id,"newText":"The gate is blue."}));
            request["p"]["agentId"] = json!("other");
            let refused = call(&engine, "engine.memory.propose", &request);
            seen.push(format!("propose {}", refused.unwrap_err()));
        }
        assert!(
            seen.iter().all(|answer| answer.contains("denied")),
            "{mode}: {seen:#?}"
        );
        let asked = system(root, &json!({}));
        let query = json!({"query":SAID,"principal":asked["p"],"agent":asked["a"]});
        let found = call(
            &engine,
            "engine.recall",
            &json!({"query":query,"options":{"reranker":"off"}}),
        )
        .unwrap();
        assert!(!found.to_string().contains("orchard"), "{mode}: {found}");
        assert!(call(
            &engine,
            "engine.memory.show",
            &asks(root, DIRECT, &json!({"id":card}))
        )
        .is_ok());
        answers.push(seen);
    }
    assert_eq!(answers[0], answers[1]);
}

/// A card whose importance is settled. One that still waits for that is not promoted.
fn known(root: &Path, engine: &ProcessEngine, chat: Chat, person: &str, text: &str) -> String {
    let id = say(root, engine, chat, person, text);
    let table = root.join("db/current/agent");
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let database = lancedb::connect(table.to_str().unwrap()).execute().await;
        let table = database.unwrap().open_table("memories").execute().await;
        let update = table.unwrap().update().only_if(format!("id = '{id}'"));
        let update = update.column("importance", "0.9");
        let update = update.column("importanceStatus", "'complete'");
        update.execute().await.unwrap();
    });
    id
}
/// The person as the host proves them for the scheduled `knowledge-update`.
fn proved(root: &Path, host: &FakeHost, person: &str) -> JobAuthority {
    let mut principal = asks(root, DIRECT, &json!({}))["p"].clone();
    principal["user"] = json!(crate::context::harness_user_principal(person));
    principal["chat"]["id"] = json!("");
    JobAuthority::from_host(
        host,
        JobName::KnowledgeUpdate,
        &"agent".parse().unwrap(),
        serde_json::from_value(principal).unwrap(),
        AgentContext {
            background: true,
            job_id: None,
            origin: TurnOrigin::Cron,
            parent_run_id: None,
        },
        crate::context::RouteVocabulary::shared(),
    )
    .unwrap()
}
fn promote(
    root: &Path,
    engine: &ProcessEngine,
    cards: &[&String],
    person: Option<&JobAuthority>,
) -> Vec<(String, String)> {
    let request = system(root, &json!({}));
    let caller: Principal = serde_json::from_value(request["p"].clone()).unwrap();
    let agent = serde_json::from_value(request["a"].clone()).unwrap();
    let ids = serde_json::from_value(json!({"ids":cards})).unwrap();
    let done = engine
        .promote_for_person(&ids, &caller, &agent, person)
        .unwrap();
    let done = serde_json::to_value(done).unwrap();
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    let items = done["items"].as_array().unwrap().iter();
    items
        .map(|item| (text(&item["outcome"]), text(&item["reason"])))
        .collect()
}
fn answer(outcome: &str, reason: &str) -> (String, String) {
    (outcome.to_owned(), reason.to_owned())
}
fn in_workspace(root: &Path) -> String {
    fs::read_to_string(root.join("workspace-agent/memory/KNOWLEDGE.md")).unwrap_or_default()
}
/// The files of persons, each with its text.
fn of_persons(root: &Path) -> Vec<(PathBuf, String)> {
    let mut files = Vec::new();
    let place = root.join("db").join(crate::recall::knowledge::PRIVATE_ROOT);
    if place.exists() {
        files_under(&place, &mut files);
    }
    files.retain(|path| path.ends_with("KNOWLEDGE.md"));
    let files = files.into_iter();
    files
        .map(|path| (path.clone(), fs::read_to_string(path).unwrap()))
        .collect()
}
fn recalled(root: &Path, engine: &ProcessEngine, chat: Chat) -> String {
    let asked = asks(root, chat, &json!({}));
    // Not the text of a card, so that what comes up comes from the knowledge as well.
    let query = json!({"query":"What about the house?","principal":asked["p"],"agent":asked["a"]});
    let request = json!({"query":query,"options":{"reranker":"off"}});
    let found = call(engine, "engine.recall", &request).unwrap();
    found.to_string()
}

/// A dream chooses cards of all chats. In the workspace every chat can open the file with its tools, so
/// where recall applies the check the copies go to the file of the person, who is proved by the host.
#[test]
fn what_a_dream_promotes_goes_to_the_file_of_its_person() {
    for mode in ["shadow", "active"] {
        let (scratch, host, engine) = setup(&json!({"mode":mode}));
        let root = scratch.path();
        let direct = known(root, &engine, DIRECT, PERSON, SAID);
        let group = known(root, &engine, GROUP, PERSON, IN_GROUP);
        let owner = proved(root, &host, PERSON);
        let request = system(root, &json!({"req":{"ids":[direct, group]}}));
        let agent = serde_json::from_value(request["a"].clone()).unwrap();
        assert_eq!(engine.promotes_for_a_person(&agent), mode == "active");
        if mode == "shadow" {
            let done = call(&engine, "engine.memory.promote", &request).unwrap();
            assert_eq!(done["items"][0]["outcome"], "promoted", "{done}");
            assert!(in_workspace(root).contains(SAID) && in_workspace(root).contains(IN_GROUP));
            assert!(of_persons(root).is_empty());
            continue;
        }
        let done = promote(root, &engine, &[&direct, &group], Some(&owner));
        assert_eq!(done, vec![answer("promoted", "integrated"); 2]);
        assert_eq!(in_workspace(root), "");
        let files = of_persons(root);
        assert_eq!(files.len(), 1, "{files:?}");
        assert!(files[0].1.contains(SAID) && files[0].1.contains(IN_GROUP));
        let again = promote(root, &engine, &[&direct], Some(&owner));
        assert_eq!(again, [answer("skipped", "already-promoted")]);
        // Recall reads each copy where its card is, and none in a group.
        engine.live_stores.close().unwrap();
        let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
        let found = recalled(root, &engine, DIRECT);
        assert!(found.contains(&format!("· {direct}")), "{found}");
        assert!(!found.contains(IN_GROUP), "{found}");
        assert!(!recalled(root, &engine, TERMINAL).contains(SAID));
        assert!(!recalled(root, &engine, GROUP).contains(&format!("· {group}")));
        // A forgotten card is gone from there at once, as from the file of the workspace.
        let forget = asks(root, DIRECT, &json!({"id":direct}));
        call(&engine, "engine.memory.forget", &forget).unwrap();
        assert!(!recalled(root, &engine, DIRECT).contains(SAID));
    }
}

/// The scheduled `knowledge-update` writes the same file. Whoever comes second adds to it and writes no
/// card twice.
#[test]
fn a_dream_and_the_scheduled_run_share_one_file() {
    for dream_first in [true, false] {
        let (scratch, host, engine) = setup(&json!({"mode":"active"}));
        let root = scratch.path();
        let dreamt = known(root, &engine, DIRECT, PERSON, SAID);
        let queued = known(root, &engine, DIRECT, PERSON, AT_TERMINAL);
        let place = root.join("workspace-agent/.adaptive-learning");
        fs::create_dir_all(&place).unwrap();
        let entry = |id: &str| {
            json!({"key":format!("agent:{id}"),"sourceAgent":"agent","memoryId":id,
                "reason":"importance-refinement","category":"fact","importance":0.9,
                "queuedAt":"2026-01-13T11:00:00Z"})
        };
        // Both cards wait for the scheduled run, the dream takes one of them.
        fs::write(
            place.join("knowledge-pending.json"),
            json!({"schema":2,"pending":[entry(&dreamt),entry(&queued)],"pendingCount":2,
                "pendingOverflowCount":0})
            .to_string(),
        )
        .unwrap();
        let scheduled = || {
            let options = serde_json::from_value(json!({"trigger":"harness"})).unwrap();
            let run = engine
                .run_authorized_job(proved(root, &host, PERSON), options, &Cancel::never())
                .unwrap();
            serde_json::to_value(run).unwrap()["counts"]["promoted"].clone()
        };
        let dream = || {
            promote(
                root,
                &engine,
                &[&dreamt],
                Some(&proved(root, &host, PERSON)),
            )
        };
        if dream_first {
            assert_eq!(dream(), [answer("promoted", "integrated")]);
            assert_eq!(scheduled(), 1);
        } else {
            assert_eq!(scheduled(), 2);
            assert_eq!(dream(), [answer("skipped", "already-promoted")]);
        }
        let files = of_persons(root);
        assert_eq!(files.len(), 1, "{files:?}");
        for text in [SAID, AT_TERMINAL] {
            assert_eq!(files[0].1.matches(text).count(), 1, "{dream_first}");
        }
        assert_eq!(in_workspace(root), "");
    }
}

/// A deletion names the dreams that told of the card. Such a dream is in no file of a person: it is not
/// promoted into one any more, and recall leaves out the copy that lies there already.
#[test]
fn a_dream_of_something_forgotten_is_neither_promoted_nor_read() {
    for promoted_before in [true, false] {
        let (scratch, host, engine) = setup(&json!({"mode":"active"}));
        let root = scratch.path();
        let gone = known(root, &engine, DIRECT, PERSON, AT_TERMINAL);
        let dream = known(root, &engine, DIRECT, PERSON, SAID);
        let owner = proved(root, &host, PERSON);
        if promoted_before {
            let done = promote(root, &engine, &[&dream], Some(&owner));
            assert_eq!(done, [answer("promoted", "integrated")]);
            assert!(recalled(root, &engine, DIRECT).contains(&format!("· {dream}")));
        }
        let forget = asks(root, DIRECT, &json!({"id":gone}));
        call(&engine, "engine.memory.forget", &forget).unwrap();
        let registry = root.join("_tombstones/agent.jsonl");
        let rows = fs::read_to_string(&registry).unwrap();
        let rows = rows.lines().map(|line| {
            let mut row: Value = serde_json::from_str(line).unwrap();
            row["refs"]["neo"]["dreams"] = json!([dream]);
            format!("{row}\n")
        });
        fs::write(&registry, rows.collect::<String>()).unwrap();
        assert!(!recalled(root, &engine, DIRECT).contains(SAID));
        let done = promote(root, &engine, &[&dream], Some(&owner));
        assert_eq!(done, [answer("skipped", "not-found")]);
        let copies = of_persons(root)
            .iter()
            .filter(|(_, text)| text.contains(SAID))
            .count();
        assert_eq!(copies, usize::from(promoted_before));
    }
}

/// Nothing is promoted for somebody the host did not prove: not a card without a person, not one of
/// another person, and no card at all where the host names nobody. Each is answered and reported.
#[test]
fn a_card_without_a_proved_person_is_not_promoted() {
    let (scratch, host, engine) = setup(&json!({"mode":"active"}));
    let root = scratch.path();
    let own = known(root, &engine, DIRECT, PERSON, SAID);
    let theirs = known(root, &engine, GROUP, "somebody-else", IN_GROUP);
    let nobodys = known(root, &engine, DIRECT, PERSON, AT_TERMINAL);
    learned::sql_in(
        &root.join("db/current/agent"),
        &nobodys,
        &[("ownerUserId", "")],
    );
    let owner = proved(root, &host, PERSON);
    let left_out = answer("skipped", "scope-not-publishable");
    let report = ("knowledge", "card-without-proved-person");
    let cards = [&own, &theirs, &nobodys];

    reported::take();
    let done = promote(root, &engine, &cards, None);
    assert_eq!(done, vec![left_out.clone(); 3]);
    assert_eq!(reported::take(), [report; 3]);
    assert!(of_persons(root).is_empty());

    let done = promote(root, &engine, &cards, Some(&owner));
    let expected = [
        answer("promoted", "integrated"),
        left_out.clone(),
        left_out.clone(),
    ];
    assert_eq!(done, expected);
    assert_eq!(reported::take(), [report; 2]);
    // A card that is not there is no card without a person.
    let done = promote(root, &engine, &[&MISSING.to_owned()], Some(&owner));
    assert_eq!(done, [answer("skipped", "not-found")]);
    assert_eq!(reported::take(), []);
    let files = of_persons(root);
    assert_eq!(files.len(), 1);
    assert!(files[0].1.contains(SAID));
    assert!(!files[0].1.contains(IN_GROUP) && !files[0].1.contains(AT_TERMINAL));
    assert_eq!(in_workspace(root), "");
    // The method alone proves nobody either.
    let request = system(root, &json!({"req":{"ids":[own]}}));
    let done = call(&engine, "engine.memory.promote", &request).unwrap();
    assert_eq!(done["items"][0]["reason"], "scope-not-publishable");
    assert_eq!(in_workspace(root), "");
}

/// The switch of recall decides, because recall reads the copy. A person who promotes a card keeps the
/// file of the workspace.
#[test]
fn the_switch_of_recall_decides_where_a_promoted_card_goes() {
    for (weighting, for_person) in [
        (json!({"mode":"shadow","recall":"active"}), true),
        (json!({"mode":"active","recall":"shadow"}), false),
    ] {
        let (scratch, _, engine) = setup(&weighting);
        let root = scratch.path();
        let card = known(root, &engine, DIRECT, PERSON, SAID);
        let request = system(root, &json!({"req":{"ids":[card]}}));
        call(&engine, "engine.memory.promote", &request).unwrap();
        assert_eq!(in_workspace(root).is_empty(), for_person, "{weighting}");
        let request = asks(root, DIRECT, &json!({"req":{"ids":[card]}}));
        call(&engine, "engine.memory.promote", &request).unwrap();
        assert!(in_workspace(root).contains(SAID), "{weighting}");
    }
}

#[path = "engine_confidential_tests.rs"]
mod confidential;
