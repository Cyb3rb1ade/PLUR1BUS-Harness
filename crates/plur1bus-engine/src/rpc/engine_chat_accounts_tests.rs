//! RS2-12c: a name a plugin gave the account of a bot stands for the bot a person says, and for nothing
//! else. That a set name lets through no more than the chat's own cards is part of
//! `an_answer_is_the_one_without_the_cards_of_others`.
use super::*;
use crate::{
    context::RequestContext,
    ops::chat_accounts::{run_in, Action, Request},
    recall::origin::{forecast, OriginFilter, RowOrigin, Surface},
    rpc::diagnostics::reported,
};

impl World {
    fn file(&self) -> PathBuf {
        self.root().join("db/control/chat-accounts.json")
    }
    /// Which cards of the chats come up for `asker`, as (chat, number).
    pub(super) fn cards(&self, asker: Asker) -> Vec<(usize, usize)> {
        let text = self.recall(asker).unwrap().to_string();
        assert!(!text.contains(OTHERS), "{asker:?}: {text}");
        let all = (0..ASKERS.len()).flat_map(|chat| (0..3).map(move |n| (chat, n)));
        all.filter(|(chat, n)| text.contains(&word(*chat, *n)))
            .collect()
    }
}

/// Every chat has two cards under the id of its bot and one under a name.
fn own(chat: usize, with_name: bool) -> Vec<(usize, usize)> {
    let own = (0..3).filter(|n| with_name || *n != 1);
    own.map(|n| (chat, n)).collect()
}

/// A file that is missing or cannot be believed as a whole assigns nothing, also not the part of it that
/// could be read, and says so. The other cards of the chat are served.
#[test]
fn without_a_file_that_can_be_used_no_name_stands_for_a_bot() {
    let world = World::new(&named(&NAMES), None);
    let path = world.file();
    let good = fs::read_to_string(&path).unwrap();
    assert_eq!(world.cards(ASKERS[0]), own(0, true));
    let entry = |channel: &str, name: &str, bot: &str| json!({"channel":channel,"name":name,"botId":bot,"recordedAt":1});
    let main = entry("telegram", "main-bot", "100001");
    let file = |more: Value| json!({"schemaVersion":1,"accounts":[main, more]}).to_string();
    let mut extra = main.clone();
    extra["note"] = json!("x");
    let broken = [
        String::new(),
        "{".into(),
        "[]".into(),
        json!({"accounts":[main]}).to_string(),
        json!({"schemaVersion":2,"accounts":[main]}).to_string(),
        json!({"schemaVersion":1,"accounts":[main],"more":1}).to_string(),
        json!({"schemaVersion":1,"accounts":[extra]}).to_string(),
        // Two answers for one account, also if they agree.
        file(entry("telegram", "main-bot", "100002")),
        file(main.clone()),
        file(entry("signal", "other", "100002")),
        file(entry("telegram", "100009", "100002")),
        file(entry("telegram", "Other", "100002")),
        file(entry("telegram", "", "100002")),
        file(entry("telegram", "other", "100002:secret")),
        file(entry("telegram", "other", "")),
    ];
    reported::take();
    for broken in broken {
        fs::write(&path, &broken).unwrap();
        assert_eq!(world.cards(ASKERS[0]), own(0, false), "{broken}");
        assert_eq!(
            reported::take(),
            [("recall", "chat-accounts-unusable")],
            "{broken}"
        );
    }
    fs::write(&path, &good).unwrap();
    assert_eq!(world.cards(ASKERS[0]), own(0, true));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |mode| fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        mode(0o644);
        assert_eq!(world.cards(ASKERS[0]), own(0, false), "rights");
        mode(0o600);
        let elsewhere = world.root().join("elsewhere.json");
        fs::rename(&path, &elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &path).unwrap();
        assert_eq!(world.cards(ASKERS[0]), own(0, false), "link");
        reported::take();
    }
    fs::remove_file(&path).unwrap();
    assert_eq!(world.cards(ASKERS[0]), own(0, false));
    assert!(reported::take().is_empty(), "no file is no fault");
}

/// The wrong name brings nothing, and two bots mixed up bring one person their own cards from the other
/// bot. Nobody is ever shown a card of another person.
#[test]
fn a_wrong_assignment_crosses_no_person() {
    let wrong = World::new(
        &named(&[("other", "100001"), ("main-bott", "100001")]),
        None,
    );
    for (at_, asker) in ASKERS.into_iter().enumerate() {
        assert_eq!(wrong.cards(asker), own(at_, false), "{asker:?}");
    }
    let mixed = [("main-bot", "100002"), ("second_bot", "100001")];
    let mixed = World::new(&named(&mixed), None);
    // Ann has both bots, Ben and Cara one each.
    let seen = ASKERS.map(|asker| mixed.cards(asker));
    let with = |chat: usize, more: &[(usize, usize)]| {
        let mut cards = [&own(chat, false)[..], more].concat();
        cards.sort_unstable();
        cards
    };
    let expected = [
        with(0, &[(1, 1)]),
        with(1, &[(0, 1)]),
        own(2, false),
        own(3, false),
    ];
    assert_eq!(seen, expected);
    // Every name for one bot: still only what each person said.
    let one = World::new(
        &named(&[("main-bot", "100001"), ("second_bot", "100001")]),
        None,
    );
    assert_eq!(one.cards(ASKERS[0]), with(0, &[(0, 1), (1, 1)]));
    assert_eq!(one.cards(ASKERS[2]), own(2, true));
    assert_eq!(one.cards(ASKERS[3]), own(3, false));
}

/// The bot of the Harness may be a new one that the plugin never had. The person is the same one, by the
/// id Telegram gives them for every bot.
#[test]
fn a_name_can_stand_for_a_new_bot() {
    let world = World::new(&named(&[("main-bot", "900009")]), None);
    let new = |peer| Asker {
        person: "ann",
        bot: "900009",
        peer,
    };
    assert_eq!(world.cards(new("7001")), [(0, 1)]);
    assert_eq!(world.cards(new("7002")), [(2, 1)]);
    assert_eq!(world.cards(new("7003")), []);
}

/// Only the check that recall was opened with knows the names; every other path compares chats as before.
#[test]
fn a_name_counts_only_where_recall_opens_a_plugin_table() {
    let world = World::new(&named(&NAMES), None);
    let context = RequestContext::build(
        &serde_json::from_value(ASKERS[0].principal(world.root())).unwrap(),
        &serde_json::from_value(json!({"origin":"user","background":false})).unwrap(),
        world.host.as_ref(),
    )
    .unwrap();
    let base = world.root().join("db");
    let card = RowOrigin::new(&ASKERS[0].named_key(), "dm");
    for weighting in [
        json!({}),
        json!({"mode":"active"}),
        json!({"recall":"active"}),
        json!({"recall":"imported"}),
    ] {
        let config = json!({"recall":{"contextWeighting":weighting}});
        for surface in [
            Surface::Recall,
            Surface::Warm,
            Surface::List,
            Surface::Show,
            Surface::Change,
        ] {
            let mut filter = OriginFilter::new(&context, surface, &config, &base);
            assert!(!filter.same_chat(&card), "{weighting} {surface:?}");
            filter.open_imported();
            let known = weighting["recall"] == "imported" && surface == Surface::Recall;
            assert_eq!(filter.same_chat(&card), known, "{weighting} {surface:?}");
        }
    }
}

/// The command: names and numbers of the store, a preview by default, and the way back.
#[test]
fn a_person_assigns_a_name_and_takes_it_back() {
    let world = World::new(&named(&[]), None);
    let home = world.root();
    fs::remove_file(world.file()).unwrap();
    let ask = |action: Action, apply: bool| {
        let request = Request {
            home: home.to_owned(),
            action,
            apply,
            now_ms: NOW,
        };
        run_in(&home.join("db"), &request)
    };
    let set = |name: &str, bot: &str| Action::Set {
        name: name.into(),
        bot: bot.into(),
    };
    let clear = |name: Option<&str>| Action::Clear {
        name: name.map(Into::into),
    };
    let numbers = || forecast(&home.join("db"), NOW).unwrap()["accountNames"].clone();

    let shown = ask(Action::Show, false).unwrap();
    let rows = shown.value["accounts"].as_array().unwrap();
    let names = rows.iter().map(|row| row["name"].as_str().unwrap());
    let names = names.collect::<Vec<_>>();
    // `default` and the last two come from elsewhere; a name for a person does not count.
    assert_eq!(names, ["default", "main-bot", "second_bot"], "{shown:#?}");
    let main = &rows[1];
    assert_eq!(main["botId"], Value::Null);
    // The store has cards of two bots, so there is nothing to suggest.
    assert_eq!(main["suggestedBotId"], Value::Null);
    assert_eq!(main["chats"], 3);
    let (cards, all) = (main["cards"].clone(), numbers());
    assert_eq!(all["file"], "none");
    assert_eq!(all["names"], 3);
    assert_eq!(all["assignedCards"], 0);
    assert!(!all.to_string().contains("main-bot"), "{all}");
    for person in ["7001", "7002", "7009", "Kirsche"] {
        assert!(!shown.value.to_string().contains(person), "{person}");
        assert!(!shown.human.contains(person), "{person}");
    }

    // The preview writes nothing.
    let plan = ask(set("Main-Bot", " 100001 "), false).unwrap();
    assert_eq!(
        plan.value,
        json!({"action":"set","changes":true,"applied":false,"name":"main-bot","from":null,
            "to":"100001","cards":cards,"chats":3})
    );
    assert!(!world.file().exists());
    assert_eq!(world.cards(ASKERS[0]), own(0, false));

    let done = ask(set("main-bot", "100001"), true).unwrap();
    assert_eq!(done.value["applied"], true);
    assert_eq!(world.cards(ASKERS[0]), own(0, true));
    assert_eq!(world.cards(ASKERS[1]), own(1, false));
    let after = numbers();
    assert_eq!(after["file"], "ok");
    assert_eq!(
        (&after["assignedNames"], &after["assignedCards"]),
        (&json!(1), &cards)
    );
    let again = ask(set("main-bot", "100001"), true).unwrap();
    assert_eq!(
        (&again.value["changes"], &again.value["applied"]),
        (&json!(false), &json!(false))
    );

    // Another bot takes the place of the first.
    ask(set("second_bot", "100002"), true).unwrap();
    let moved = ask(set("main-bot", "100002"), true).unwrap();
    assert_eq!(
        (&moved.value["from"], &moved.value["to"]),
        (&json!("100001"), &json!("100002"))
    );
    assert_eq!(world.cards(ASKERS[0]), own(0, false));

    for (action, reason) in [
        (set("nobody", "100001"), "chat-account-not-found"),
        (set("100001", "100001"), "chat-account-invalid-name"),
        (set("main bot", "100001"), "chat-account-invalid-name"),
        (
            set("main-bot", "100001:AAsecret"),
            "chat-account-invalid-bot",
        ),
        (set("main-bot", "@thebot"), "chat-account-invalid-bot"),
    ] {
        let refusal = ask(action, true).unwrap_err();
        assert_eq!(refusal.reason, reason);
        for given in ["nobody", "AAsecret", "@thebot"] {
            assert!(!refusal.message.contains(given), "{refusal:?}");
        }
    }

    // One name back, then all.
    let plan = ask(clear(Some("main-bot")), false).unwrap();
    assert_eq!(
        (&plan.value["changes"], &plan.value["applied"]),
        (&json!(true), &json!(false))
    );
    ask(clear(Some("main-bot")), true).unwrap();
    assert_eq!(numbers()["assignedNames"], 1);
    let nothing = ask(clear(Some("main-bot")), true).unwrap();
    assert_eq!(nothing.value["changes"], false);
    ask(clear(None), true).unwrap();
    assert!(!world.file().exists());
    assert_eq!(numbers(), all);

    // A damaged file is not written over, only taken away.
    fs::write(world.file(), "{").unwrap();
    assert_eq!(ask(Action::Show, false).unwrap().value["file"], "unusable");
    assert_eq!(numbers()["file"], "unusable");
    for action in [set("main-bot", "100001"), clear(Some("main-bot"))] {
        assert_eq!(
            ask(action, true).unwrap_err().reason,
            "chat-accounts-unusable"
        );
    }
    assert_eq!(ask(clear(None), false).unwrap().value["changes"], true);
    assert!(world.file().exists());
    ask(clear(None), true).unwrap();
    assert!(!world.file().exists());
}

/// A bot that is the only one with direct chats in the store is suggested, and assigned by nobody.
#[test]
fn a_suggestion_assigns_nothing() {
    let world = World::new(&named(&[]), Some(2));
    let home = world.root();
    let request = Request {
        home: home.to_owned(),
        action: Action::Show,
        apply: true,
        now_ms: NOW,
    };
    let shown = run_in(&home.join("db"), &request).unwrap();
    let row = &shown.value["accounts"][0];
    assert_eq!(
        row,
        &json!({"channel":"telegram","name":"main-bot","cards":1,"chats":1,"botId":null,
            "suggestedBotId":"100001"})
    );
    assert!(shown.human.contains("only if you know"), "{}", shown.human);
    assert_eq!(world.cards(ASKERS[2]), own(2, false));
}
