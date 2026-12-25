//! RS2-7f: a card can be changed where it can be seen. Forget, correct, share and the proposals, and the
//! other ways the text of a card leaves the engine, through the methods of the process.
use super::handover::{asks, call, core, files_under, id_of, share, user_pool};
use super::*;
use crate::{
    ops::proposals_without_chat, rpc::diagnostics::reported, store::lance::chat_evidence::faults,
};
use std::{collections::BTreeMap, path::PathBuf};

const THEIRS: Chat = Chat {
    id: "Beta",
    key: "agent:agent:telegram:bot:direct:beta",
    ..DIRECT
};
const SAID: &str = "The orchard gate is painted in dark green.";
const NEW: &str = "The orchard gate is painted in light blue.";
const MISSING: &str = "00000000-0000-4000-8000-000000000777";
/// The ways to change a card, each with what its request holds beside the caller.
const CHANGES: [&str; 3] = ["forget", "correct", "share"];

fn setup(weighting: &Value) -> (tempfile::TempDir, ProcessEngine) {
    let scratch = scratch();
    let host = core(scratch.path(), "shadow");
    let mut config = serde_json::to_value(host.config()).unwrap();
    config["recall"]["contextWeighting"] = weighting.clone();
    config["recall"]["canonicalMinScore"] = json!(-1);
    host.set_config(serde_json::from_value(config).unwrap());
    let engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
    (scratch, engine)
}
fn say(root: &Path, engine: &ProcessEngine, chat: Chat, text: &str) -> String {
    let turn = chat.turn(
        root,
        &format!("run-{text}"),
        &json!([{"role":"user","content":text}]),
    );
    capture(engine, serde_json::from_value(turn).unwrap());
    id_of(root, text)
}
fn change(
    engine: &ProcessEngine,
    root: &Path,
    chat: Chat,
    how: &str,
    id: &str,
) -> Result<Value, String> {
    let more = match how {
        "correct" => json!({"id":id,"newText":NEW}),
        "share" => json!({"id":id,"target":"user"}),
        _ => json!({"id":id}),
    };
    call(
        engine,
        &format!("engine.memory.{how}"),
        &asks(root, chat, &more),
    )
}
fn show(engine: &ProcessEngine, root: &Path, chat: Chat, id: &str) -> Result<Value, String> {
    call(
        engine,
        "engine.memory.show",
        &asks(root, chat, &json!({"id":id})),
    )
}
/// Every file below the root with its bytes: tables, registries, archive, audit and proposals.
fn everything(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = Vec::new();
    files_under(root, &mut files);
    files
        .into_iter()
        .map(|path| {
            let bytes = fs::read(&path).unwrap();
            (path, bytes)
        })
        .collect()
}

/// Whoever sees a card can change it there. Everybody else gets the answer for a card that does not
/// exist, and not a byte of the store changes.
#[test]
fn a_card_can_be_changed_where_it_is_seen_and_nowhere_else() {
    for mode in ["shadow", "active"] {
        for how in CHANGES {
            let (scratch, engine) = setup(&json!({"mode":mode}));
            let root = scratch.path();
            let card = say(root, &engine, GROUP, SAID);
            for chat in [TERMINAL, THEIRS, GROUP] {
                let seen = show(&engine, root, chat, &card).is_ok();
                assert_eq!(seen, mode == "shadow" || chat.key == GROUP.key);
                let missing = change(&engine, root, chat, how, MISSING).unwrap_err();
                let before = everything(root);
                let done = change(&engine, root, chat, how, &card);
                let case = format!("{mode} {how} {chat:?}: {done:?}");
                assert_eq!(done.is_ok(), seen, "{case}");
                if seen {
                    break;
                }
                assert_eq!(done.unwrap_err(), missing, "{case}");
                assert!(everything(root) == before, "{case}");
            }
        }
    }
}

/// The same for a shared copy, which its agent takes back or refreshes.
#[test]
fn a_shared_copy_can_be_changed_where_it_is_seen() {
    for how in ["forget", "correct"] {
        let (scratch, engine) = setup(&json!({"mode":"active"}));
        let root = scratch.path();
        let card = say(root, &engine, DIRECT, SAID);
        let copy = share(root, &engine, DIRECT, &card, "user");
        let missing = change(&engine, root, TERMINAL, how, MISSING).unwrap_err();
        let before = everything(root);
        let refused = change(&engine, root, TERMINAL, how, &copy).unwrap_err();
        assert_eq!(refused, missing, "{how}");
        assert!(everything(root) == before, "{how}");
        assert!(show(&engine, root, DIRECT, &copy).is_ok(), "{how}");
        let done = change(&engine, root, DIRECT, how, &copy);
        assert!(done.is_ok(), "{how}: {done:?}");
    }
}

/// A forget that was cut off after the card was marked goes on where the card was seen.
#[test]
fn a_cut_off_forget_goes_on_in_the_chat_of_the_card() {
    let (scratch, engine) = setup(&json!({"mode":"active"}));
    let root = scratch.path();
    let card = say(root, &engine, DIRECT, SAID);
    let deleted = crate::store::RowPatch {
        status: Some("deleted".into()),
        ..Default::default()
    };
    let table = root.join("db/current/agent");
    let store = Store::open(&table, OpenMode::ReadWrite, None).unwrap();
    store.patch(&card, &deleted).unwrap();
    let missing = change(&engine, root, TERMINAL, "forget", MISSING).unwrap_err();
    let refused = change(&engine, root, TERMINAL, "forget", &card).unwrap_err();
    assert_eq!(refused, missing);
    let done = change(&engine, root, DIRECT, "forget", &card).unwrap();
    assert_eq!(done["alreadyForgotten"], true, "{done}");
    assert!(done["tombstoneId"].is_string(), "{done}");
}

/// Changing has a switch of its own.
#[test]
fn changing_can_be_switched_alone() {
    for (weighting, seen, changed) in [
        (json!({"mode":"active","change":"shadow"}), false, true),
        (json!({"mode":"shadow","change":"active"}), true, false),
    ] {
        let (scratch, engine) = setup(&weighting);
        crate::config::validate(&json!({"recall":{"contextWeighting":weighting}})).unwrap();
        let root = scratch.path();
        let card = say(root, &engine, DIRECT, SAID);
        assert_eq!(show(&engine, root, TERMINAL, &card).is_ok(), seen);
        let done = change(&engine, root, TERMINAL, "forget", &card);
        assert_eq!(done.is_ok(), changed, "{weighting}: {done:?}");
    }
}

/// Where a card cannot be judged, nobody is told that it is gone: a change fails as `show` does.
#[test]
fn a_card_that_cannot_be_judged_is_not_called_missing() {
    let (scratch, engine) = setup(&json!({"mode":"active"}));
    let root = scratch.path();
    let card = say(root, &engine, DIRECT, SAID);
    let copy = share(root, &engine, DIRECT, &card, "user");
    faults::make_unreadable(&root.join("db/current/agent"));
    for id in [&card, &copy] {
        let shown = show(&engine, root, DIRECT, id).unwrap_err();
        assert!(shown.contains("storage"), "{shown}");
        for how in ["forget", "correct"] {
            let refused = change(&engine, root, DIRECT, how, id).unwrap_err();
            assert_eq!(refused, shown, "{how}");
        }
    }
}

/// The imported verdicts are read for a card that would leave its chat, and a file that cannot be read is
/// reported. The report comes for a missing card as well, so it does not tell that there is one.
#[test]
fn a_report_does_not_tell_a_withheld_card_from_a_missing_one() {
    let (scratch, engine) = setup(&json!({"mode":"active"}));
    let root = scratch.path();
    let card = say(root, &engine, DIRECT, SAID);
    let copy = share(root, &engine, DIRECT, &card, "user");
    let pool = user_pool(root);
    for (table, id) in [(root.join("db/current/agent"), &card), (pool, &copy)] {
        let judged = [("sensitivity", "banal"), ("sensitivitySource", "llm")];
        learned::sql_in(&table, id, &judged);
    }
    fs::create_dir_all(root.join("db/_sensitivity/verdicts.jsonl")).unwrap();
    let ask = |how: &str, id: &str| {
        reported::take();
        let refused = if how == "propose" {
            propose(&engine, root, TERMINAL, id).unwrap_err()
        } else {
            change(&engine, root, TERMINAL, how, id).unwrap_err()
        };
        (refused, reported::take())
    };
    for how in ["forget", "correct", "share", "propose"] {
        let missing = ask(how, MISSING);
        assert_eq!(missing.1, [("recall", "imported-verdicts-unreadable")]);
        for id in [&card, &copy] {
            assert_eq!(ask(how, id), missing, "{how}");
        }
    }
}

/// A request of the agent `other`, which the same person talks to.
fn other(root: &Path, chat: Chat, more: &Value) -> Value {
    let mut request = asks(root, chat, more);
    request["p"]["agentId"] = json!("other");
    request
}
fn propose(engine: &ProcessEngine, root: &Path, chat: Chat, copy: &str) -> Result<String, String> {
    let more = json!({"sharedId":copy,"newText":NEW,"opts":{"note":"The gate was repainted."}});
    call(engine, "engine.memory.propose", &other(root, chat, &more))
        .map(|made| made["proposalId"].as_str().unwrap().to_owned())
}
fn listed(engine: &ProcessEngine, root: &Path, chat: Chat) -> Vec<Value> {
    let request = asks(root, chat, &json!({"q":{}}));
    let found = call(engine, "engine.memory.proposals.list", &request).unwrap();
    found["items"].as_array().unwrap().clone()
}
fn resolve(
    engine: &ProcessEngine,
    root: &Path,
    chat: Chat,
    how: &str,
    id: &str,
) -> Result<Value, String> {
    let request = asks(root, chat, &json!({"proposalId":id}));
    call(engine, &format!("engine.memory.proposals.{how}"), &request)
}
/// A shared card and a proposal to change it, both made in the direct chat.
fn proposed(mode: &str) -> (tempfile::TempDir, ProcessEngine, String, String) {
    let (scratch, engine) = setup(&json!({"mode":mode}));
    let root = scratch.path();
    let card = say(root, &engine, DIRECT, SAID);
    let copy = share(root, &engine, DIRECT, &card, "user");
    let proposal = propose(&engine, root, DIRECT, &copy).unwrap();
    (scratch, engine, copy, proposal)
}
fn proposal_file(root: &Path, id: &str) -> PathBuf {
    root.join("_proposals/agent").join(format!("{id}.json"))
}

/// A proposal holds the text of a card, a new text and a note. It is known where it was made, and
/// elsewhere it is answered like one that does not exist.
#[test]
fn a_proposal_is_known_only_where_it_was_made() {
    for mode in ["shadow", "active"] {
        for how in ["accept", "reject"] {
            let (scratch, engine, _, id) = proposed(mode);
            let root = scratch.path();
            let own = listed(&engine, root, DIRECT);
            assert_eq!(own.len(), 1, "{mode}");
            assert_eq!(own[0]["newText"], NEW);
            assert!(!own[0].to_string().contains("telegram"), "{own:?}");
            let elsewhere = listed(&engine, root, TERMINAL);
            assert_eq!(elsewhere.len(), usize::from(mode == "shadow"));
            let chat = if mode == "active" {
                let missing = resolve(&engine, root, TERMINAL, how, MISSING).unwrap_err();
                let before = everything(root);
                let refused = resolve(&engine, root, TERMINAL, how, &id).unwrap_err();
                assert_eq!(refused, missing, "{how}");
                assert!(everything(root) == before, "{how}");
                DIRECT
            } else {
                TERMINAL
            };
            let done = resolve(&engine, root, chat, how, &id);
            assert!(done.is_ok(), "{mode} {how}: {done:?}");
        }
    }
}

/// The purpose of a proposal: one agent suggests a change to a card another one shared, and that one
/// decides. In a group both are in one chat, whatever bot they use and whoever talks to them.
#[test]
fn two_agents_in_one_group_settle_a_proposal() {
    for mode in ["shadow", "active"] {
        for (target, person) in [("user", "local-owner"), ("workspace", "somebody-else")] {
            for how in ["accept", "reject"] {
                let (scratch, engine) = setup(&json!({"mode":mode}));
                let root = scratch.path();
                let case = format!("{mode} {target} {how}");
                let card = say(root, &engine, GROUP, SAID);
                let copy = share(root, &engine, GROUP, &card, target);
                let theirs = Chat {
                    account: "OtherBot",
                    ..GROUP
                };
                let more = json!({"sharedId":copy,"newText":NEW});
                let mut request = other(root, theirs, &more);
                request["p"]["user"] = json!(crate::context::harness_user_principal(person));
                let made = call(&engine, "engine.memory.propose", &request).unwrap();
                let id = made["proposalId"].as_str().unwrap();
                let found = listed(&engine, root, GROUP);
                assert_eq!(found.len(), 1, "{case}");
                assert_eq!(found[0]["proposerAgentId"], "other", "{case}");
                assert_eq!(found[0]["newText"], NEW, "{case}");
                let done = resolve(&engine, root, GROUP, how, id);
                assert!(done.is_ok(), "{case}: {done:?}");
            }
        }
    }
}

/// What was suggested in one topic of a group is decided in any other: whoever is in the group reads
/// both. In another group nobody knows of it.
#[test]
fn a_proposal_from_a_topic_is_settled_in_the_whole_group() {
    for chat in [OTHER_TOPIC, FORUM] {
        let (scratch, engine) = setup(&json!({"mode":"active"}));
        let root = scratch.path();
        let card = say(root, &engine, TOPIC, SAID);
        let copy = share(root, &engine, chat, &card, "user");
        let id = propose(&engine, root, TOPIC, &copy).unwrap();
        let file = fs::read_to_string(proposal_file(root, &id)).unwrap();
        assert!(file.contains("telegram:group:-100777:4\""), "{file}");
        assert_eq!(listed(&engine, root, OTHER_FORUM), Vec::<Value>::new());
        let missing = resolve(&engine, root, OTHER_FORUM, "accept", MISSING);
        assert_eq!(resolve(&engine, root, OTHER_FORUM, "accept", &id), missing);
        assert_eq!(listed(&engine, root, chat).len(), 1, "{chat:?}");
        let done = resolve(&engine, root, chat, "accept", &id);
        assert!(done.is_ok(), "{chat:?}: {done:?}");
    }
}

/// As it is until the owner decides whether the direct chats of one person are one (`one_chat`): in
/// `active` an agent cannot suggest anything from its own direct chat with the person, and what was
/// suggested in one chat cannot be decided in another.
#[test]
fn direct_chats_of_one_person_settle_no_proposal_yet() {
    for mode in ["shadow", "active"] {
        let open = mode == "shadow";
        // The same person with the other agent: another bot, so another direct chat.
        let theirs = Chat {
            account: "OtherBot",
            ..DIRECT
        };
        for place in [theirs, TERMINAL] {
            let (scratch, engine) = setup(&json!({"mode":mode}));
            let root = scratch.path();
            let card = say(root, &engine, DIRECT, SAID);
            let copy = share(root, &engine, DIRECT, &card, "user");
            let made = propose(&engine, root, place, &copy);
            assert_eq!(made.is_ok(), open, "{mode} {place:?}: {made:?}");
            if !open {
                let missing = propose(&engine, root, place, MISSING);
                assert_eq!(made, missing, "{place:?}");
            }
        }
        for how in ["accept", "reject"] {
            let (scratch, engine, _, id) = proposed(mode);
            let done = resolve(&engine, scratch.path(), TERMINAL, how, &id);
            assert_eq!(done.is_ok(), open, "{mode} {how}: {done:?}");
        }
    }
}

/// The new text of a proposal comes from the chat it was made in, also where the card itself may be read
/// in both.
#[test]
fn a_proposal_for_a_released_card_stays_in_its_own_chat() {
    let (scratch, engine) = setup(&json!({"mode":"active"}));
    let root = scratch.path();
    let card = say(root, &engine, DIRECT, SAID);
    let copy = share(root, &engine, DIRECT, &card, "user");
    let pool = user_pool(root);
    for (table, id) in [(root.join("db/current/agent"), &card), (pool, &copy)] {
        let judged = [("sensitivity", "banal"), ("sensitivitySource", "llm")];
        learned::sql_in(&table, id, &judged);
    }
    for chat in [DIRECT, THEIRS] {
        assert!(show(&engine, root, chat, &copy).is_ok(), "{chat:?}");
    }
    propose(&engine, root, THEIRS, &copy).unwrap();
    assert_eq!(listed(&engine, root, THEIRS).len(), 1);
    assert!(listed(&engine, root, DIRECT).is_empty());
}

/// A proposal from before RS2-7f names no chat, so its new text may come from a group. Where the check is
/// applied it is held back, does not keep anybody from proposing again, and can be counted before.
#[test]
fn a_proposal_without_a_chat_is_held_back() {
    for mode in ["shadow", "active"] {
        let (scratch, engine, copy, id) = proposed(mode);
        let root = scratch.path();
        let base = root.join("db");
        assert_eq!(proposals_without_chat(&base).unwrap(), (0, 0));
        let path = proposal_file(root, &id);
        let mut old: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        for name in ["chatKey", "chatOrigin"] {
            assert!(old.as_object_mut().unwrap().remove(name).is_some());
        }
        fs::write(&path, old.to_string()).unwrap();
        assert_eq!(proposals_without_chat(&base).unwrap(), (1, 0), "{mode}");

        let shown = mode == "shadow";
        assert_eq!(listed(&engine, root, DIRECT).len(), usize::from(shown));
        let again = propose(&engine, root, DIRECT, &copy);
        assert_eq!(again.is_err(), shown, "{mode}: {again:?}");
        let accepted = resolve(&engine, root, DIRECT, "accept", &id);
        assert_eq!(accepted.is_ok(), shown, "{mode}: {accepted:?}");
        let counted = if shown { (0, 1) } else { (1, 0) };
        assert_eq!(proposals_without_chat(&base).unwrap(), counted, "{mode}");
    }
}

/// `memory.promote` copies a card into the workspace's `KNOWLEDGE.md`, which every chat reads. The copy is
/// read where the card is. What somebody wrote below it or elsewhere in the file stays.
#[test]
fn a_promoted_card_is_read_where_the_card_is() {
    for mode in ["shadow", "active"] {
        let (scratch, engine) = setup(&json!({"mode":mode}));
        let root = scratch.path();
        let card = say(root, &engine, DIRECT, SAID);
        let memory = root.join("workspace-agent/memory");
        fs::create_dir_all(&memory).unwrap();
        let sections = format!(
            "## 2026-01-13 · {card}\n\n> {SAID}\n\nThe painter comes in May.\n\n\
             ## 2026-01-12 · {MISSING}\n\n> The cellar key hangs behind the door.\n\n\
             ## House\n\nThe roof is made of slate.\n"
        );
        fs::write(memory.join("KNOWLEDGE.md"), sections).unwrap();
        for chat in [DIRECT, THEIRS] {
            let asked = asks(root, chat, &json!({}));
            let query =
                json!({"query":"What about the house?","principal":asked["p"],"agent":asked["a"]});
            let request = json!({"query":query,"options":{"reranker":"off"}});
            let found = call(&engine, "engine.recall", &request)
                .unwrap()
                .to_string();
            let case = format!("{mode} {chat:?}: {found}");
            let open = mode == "shadow";
            assert_eq!(
                found.contains(SAID),
                open || chat.key == DIRECT.key,
                "{case}"
            );
            assert_eq!(found.contains("cellar key"), open, "{case}");
            assert!(found.contains("The painter comes in May."), "{case}");
            assert!(found.contains("made of slate"), "{case}");
        }
    }
}

/// The Core exports an agent from the list and refuses one that is truncated, and a list read by
/// break-glass says that it is. Neither is taken for a whole one when cards are held back.
#[test]
fn a_list_for_an_operator_that_misses_cards_says_so() {
    for mode in ["shadow", "active"] {
        let (scratch, engine) = setup(&json!({"mode":mode}));
        let root = scratch.path();
        let list = |account: &str| {
            let mut request = asks(root, TERMINAL, &json!({"q":{"since":0,"limit":100}}));
            request["p"]["accountId"] = json!(account);
            reported::take();
            let listed = call(&engine, "engine.memory.list", &request).unwrap();
            let count = listed["items"].as_array().unwrap().len();
            (count, listed["truncated"] == true, reported::take())
        };
        assert_eq!(list("admin-export"), (0, false, vec![]), "{mode}: no card");
        say(root, &engine, DIRECT, SAID);
        for (account, reason) in [
            ("admin-export", "export-incomplete"),
            ("breakglass", "break-glass-incomplete"),
        ] {
            let expected = if mode == "shadow" {
                (1, false, vec![])
            } else {
                (0, true, vec![("memory", reason)])
            };
            assert_eq!(list(account), expected, "{mode} {account}");
        }
        let terminal = usize::from(mode == "shadow");
        assert_eq!(list("machine"), (terminal, false, vec![]), "{mode}");
    }
}
