//! A reminder on its way through the host to the chat it was asked for in (D142-3).
use super::*;
use crate::jobs::reminder_delivery::Outcome::{self, Delivered, Refused, Unknown};

const MINUTE: i64 = 60_000;

/// An engine whose host delivers, with one reminder of mine that is due.
fn due(root: &Path) -> (Arc<FakeHost>, ProcessEngine) {
    let (host, engine) = setup(root, "active");
    let mut config = serde_json::to_value(host.config()).unwrap();
    config["reminders"] = json!({"deliveryMode":"host_callback"});
    host.set_config(serde_json::from_value(config).unwrap());
    say(&engine, root, Me, DIRECT, "run");
    wait_until_due(&host);
    (host, engine)
}
fn later(host: &FakeHost, ms: i64) {
    host.set_now_ms(host.now_ms() + ms);
}
fn names(channels: &[&str]) -> Vec<String> {
    channels.iter().map(|name| (*name).to_owned()).collect()
}
/// What the host is given for `who` on these channels.
fn claim(
    engine: &ProcessEngine,
    host: &FakeHost,
    root: &Path,
    who: Who,
    channels: &[&str],
) -> Vec<Value> {
    let channels = names(channels);
    assert!(engine.host_delivers_reminders(&"agent".parse().unwrap(), &channels));
    let person = grant(host, root, who);
    engine
        .claim_reminders(&person, &channels, &Cancel::never())
        .unwrap()
}
fn settle(
    engine: &ProcessEngine,
    host: &FakeHost,
    root: &Path,
    claimed: &Value,
    outcome: Outcome,
) -> Value {
    let person = grant(host, root, Me);
    let (id, attempt) = (claimed["id"].as_str().unwrap(), &claimed["attempt"]);
    engine
        .settle_reminder(
            &person,
            id,
            attempt.as_i64().unwrap(),
            outcome,
            &Cancel::never(),
        )
        .unwrap()
}

#[test]
fn a_due_reminder_goes_once_and_to_the_chat_it_was_asked_for_in() {
    let scratch = scratch();
    let root = scratch.path();
    let (host, engine) = due(root);
    // Another channel does not get it, and somebody else neither.
    assert_eq!(
        claim(&engine, &host, root, Me, &["discord"]),
        [] as [Value; 0]
    );
    assert_eq!(
        claim(&engine, &host, root, Them, &["telegram"]),
        [] as [Value; 0]
    );
    let found = claim(&engine, &host, root, Me, &["discord", "telegram"]);
    let row = reminders(root).remove(0);
    let due = row.remind_at.as_i64().unwrap();
    assert_eq!(
        found,
        [json!({
            "id":row.id,"attempt":1,"user":turn(root, Me, DIRECT, "run")["principal"]["user"],
            // As the channel names it. The session key is in lower case.
            "channel":"telegram","accountId":"Bot","chatId":"Alpha",
            "remindAt":due,"notAfter":host.now_ms() + 2 * MINUTE,
            "text":SAID,"message":format!("⏰ Du wolltest erinnert werden: „{SAID}“"),
        })]
    );
    assert_eq!(row.reminder_status, "dispatching");
    // It is in the hands of the host: nobody gets it a second time, and no other chat takes it away.
    assert_eq!(
        claim(&engine, &host, root, Me, &["telegram"]),
        [] as [Value; 0]
    );
    assert!(!reminded(&engine, root, Me, TERMINAL));
    let done = json!({"state":"dispatched"});
    assert_eq!(settle(&engine, &host, root, &found[0], Delivered), done);
    assert_eq!(settle(&engine, &host, root, &found[0], Delivered), done);
    let stale = json!({"state":"stale"});
    assert_eq!(settle(&engine, &host, root, &found[0], Refused), stale);
    let row = reminders(root).remove(0);
    assert_eq!(row.reminder_status, "dispatched");
    assert_eq!(row.dispatched_at.as_i64(), Some(host.now_ms()));
    later(&host, 24 * 60 * MINUTE);
    assert_eq!(
        claim(&engine, &host, root, Me, &["telegram"]),
        [] as [Value; 0]
    );
    assert!(!reminded(&engine, root, Me, DIRECT));
}

/// The host may die between sending a reminder and saying so, the engine between the two as well, and a
/// channel may not know. Then nothing is sent again, and the next conversation says that it may have arrived.
#[test]
fn a_delivery_nobody_knows_the_end_of_is_never_repeated() {
    for end in ["no answer", "unknown", "engine gone"] {
        let scratch = scratch();
        let root = scratch.path();
        let (host, mut engine) = due(root);
        let found = claim(&engine, &host, root, Me, &["telegram"]);
        assert_eq!(found.len(), 1, "{end}");
        if end == "unknown" {
            let open = settle(&engine, &host, root, &found[0], Unknown);
            assert_eq!(open, json!({"state":"unconfirmed"}));
        }
        if end == "engine gone" {
            drop(engine);
            engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
        }
        // The answer may still come.
        assert!(!reminded(&engine, root, Me, DIRECT), "{end}");
        for minutes in [2, 5, 30] {
            later(&host, minutes * MINUTE);
            let again = claim(&engine, &host, root, Me, &["telegram"]);
            assert_eq!(again, [] as [Value; 0], "{end}, {minutes}");
        }
        assert!(!reminded(&engine, root, Them, THEIRS), "{end}");
        let shown = nudge(&engine, root, Me, DIRECT);
        assert!(shown.contains("Testbericht"), "{end}: {shown}");
        assert!(
            shown.contains("may have been delivered already"),
            "{end}: {shown}"
        );
        assert!(!reminded(&engine, root, Me, DIRECT), "{end}: once");
        // What is told after that changes nothing.
        let late = settle(&engine, &host, root, &found[0], Delivered);
        assert_eq!(late, json!({"state":"stale"}), "{end}");
    }
}

/// Word that it arrived counts whenever it comes, as long as nobody was told of a doubt.
#[test]
fn a_late_confirmation_still_settles_the_reminder() {
    let scratch = scratch();
    let root = scratch.path();
    let (host, engine) = due(root);
    let found = claim(&engine, &host, root, Me, &["telegram"]);
    settle(&engine, &host, root, &found[0], Unknown);
    later(&host, 60 * MINUTE);
    let late = settle(&engine, &host, root, &found[0], Delivered);
    assert_eq!(late, json!({"state":"dispatched"}));
    assert!(!reminded(&engine, root, Me, DIRECT));
}

#[test]
fn only_a_refusal_opens_the_way_to_another_attempt() {
    let scratch = scratch();
    let root = scratch.path();
    let (host, engine) = due(root);
    let mut first = None;
    for attempt in 1..=5 {
        let found = claim(&engine, &host, root, Me, &["telegram"]);
        assert_eq!(found.len(), 1, "{attempt}");
        assert_eq!(found[0]["attempt"], attempt);
        if let Some(first) = &first {
            // An answer to an earlier attempt says nothing about this one.
            let stale = settle(&engine, &host, root, first, Delivered);
            assert_eq!(stale, json!({"state":"stale"}), "{attempt}");
        }
        let refused = settle(&engine, &host, root, &found[0], Refused);
        assert_eq!(refused, settle(&engine, &host, root, &found[0], Refused));
        first.get_or_insert(found[0].clone());
        assert_eq!(
            claim(&engine, &host, root, Me, &["telegram"]),
            [] as [Value; 0]
        );
        if attempt < 5 {
            let next = host.now_ms() + 5 * MINUTE;
            assert_eq!(refused, json!({"state":"failed","nextAt":next}));
        } else {
            assert_eq!(refused, json!({"state":"failed"}));
        }
        later(&host, 5 * MINUTE);
    }
    assert_eq!(
        claim(&engine, &host, root, Me, &["telegram"]),
        [] as [Value; 0]
    );
    // Refused to the last, it is mentioned, and nothing about it is in doubt.
    let shown = nudge(&engine, root, Me, DIRECT);
    assert!(
        shown.contains("Testbericht") && !shown.contains("may have"),
        "{shown}"
    );
    assert!(!reminded(&engine, root, Me, DIRECT));
}

/// Up to two hours late a reminder still goes out and says for when it was. After that it disturbs nobody, also
/// not by another attempt: the next conversation mentions it.
#[test]
fn two_hours_late_a_reminder_waits_for_the_next_conversation() {
    for (late, goes_out) in [(120, true), (121, false)] {
        let scratch = scratch();
        let root = scratch.path();
        let (host, engine) = due(root);
        let due = reminders(root).remove(0).remind_at.as_i64().unwrap();
        host.set_now_ms(due + late * MINUTE);
        let found = claim(&engine, &host, root, Me, &["telegram"]);
        assert_eq!(found.len(), usize::from(goes_out), "{late}");
        if let Some(found) = found.first() {
            let message = found["message"].as_str().unwrap();
            assert!(message.starts_with("⏰ Du wolltest um "), "{message}");
            assert_eq!(found["notAfter"], due + 120 * MINUTE);
            let refused = settle(&engine, &host, root, found, Refused);
            assert_eq!(refused, json!({"state":"failed"}));
        }
        assert_eq!(
            claim(&engine, &host, root, Me, &["telegram"]),
            [] as [Value; 0]
        );
        assert!(reminded(&engine, root, Me, DIRECT), "{late}");
        assert!(!reminded(&engine, root, Me, DIRECT), "{late}");
    }
}

/// One from the terminal goes to the terminal if the host can write there. One an earlier version made has no
/// address: it comes up in the next conversation, as before, and in no group.
#[test]
fn a_reminder_goes_to_no_other_chat_than_its_own() {
    let scratch = scratch();
    let root = scratch.path();
    let (host, engine) = due(root);
    say(&engine, root, Me, TERMINAL, "run-terminal");
    wait_until_due(&host);
    let found = claim(&engine, &host, root, Me, &["telegram"]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0]["chatId"], "Alpha");
    let found = claim(&engine, &host, root, Me, &["telegram", "cli"]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0]["chatId"], TERMINAL.id);

    for made in [DIRECT, GROUP] {
        let scratch = super::super::scratch();
        let root = scratch.path();
        let (host, engine) = due(root);
        drop(engine);
        let before = [
            ("sessionKey", made.key),
            ("origin", made.origin),
            ("sourceUrl", ""),
        ];
        rewrite(root, &before);
        let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
        assert_eq!(
            claim(&engine, &host, root, Me, &["telegram"]),
            [] as [Value; 0]
        );
        assert!(!reminded(&engine, root, Me, GROUP), "{made:?}");
        assert!(reminded(&engine, root, Me, DIRECT), "{made:?}");
    }
}

/// Forgotten, it is not handed over, and forgotten on its way it is settled by nobody.
#[test]
fn a_forgotten_reminder_is_not_delivered() {
    for on_its_way in [false, true] {
        let scratch = scratch();
        let root = scratch.path();
        let (host, engine) = due(root);
        let found = on_its_way.then(|| claim(&engine, &host, root, Me, &["telegram"]).remove(0));
        let id = &reminders(root).remove(0).id;
        let request = asks(root, DIRECT, &json!({ "id": id }));
        assert!(call(&engine, "engine.memory.forget", &request).is_ok());
        assert_eq!(
            claim(&engine, &host, root, Me, &["telegram"]),
            [] as [Value; 0]
        );
        if let Some(found) = found {
            let settled = settle(&engine, &host, root, &found, Delivered);
            assert_eq!(settled, json!({"state":"stale"}));
        }
        later(&host, 10 * MINUTE);
        assert!(!reminded(&engine, root, Me, DIRECT));
    }
}

/// While the host asks for reminders, a conversation leaves it those that are due. Once it has been silent for a
/// while, or where it does not deliver at all, the conversation mentions them.
#[test]
fn a_conversation_takes_over_where_the_host_does_not_deliver() {
    let scratch = scratch();
    let root = scratch.path();
    let (host, engine) = setup(root, "active");
    let agent = "agent".parse().unwrap();
    assert!(!engine.host_delivers_reminders(&agent, &names(&["telegram"])));
    drop(engine);
    let (host, engine) = (host.clone(), {
        let mut config = serde_json::to_value(host.config()).unwrap();
        config["reminders"] = json!({"deliveryMode":"host_callback"});
        host.set_config(serde_json::from_value(config).unwrap());
        ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap()
    });
    say(&engine, root, Me, DIRECT, "run");
    assert_eq!(
        claim(&engine, &host, root, Me, &["telegram"]),
        [] as [Value; 0]
    );
    wait_until_due(&host);
    assert!(!reminded(&engine, root, Me, TERMINAL));
    later(&host, 5 * MINUTE);
    assert!(reminded(&engine, root, Me, TERMINAL));
}

/// What was not clear enough to set is told to the host once, with the likelier moment, for the chat it was asked
/// for in. Nobody is asked more than five times in half a day, and in a group nobody at all.
#[test]
fn an_unclear_request_is_a_question_for_its_person_once() {
    let scratch = scratch();
    let root = scratch.path();
    let (host, engine) = due(root);
    let tell = |who: Who, chat: Chat, run: &str, text: &str| {
        let said = turn_with(root, who, chat, run, text);
        capture(&engine, serde_json::from_value(said).unwrap());
    };
    let questions = |who: Who, channels: &[&str]| {
        engine.reminder_questions(&grant(&host, root, who), &names(channels))
    };
    let open = "Erinnere mich in 20 Minuten daran.";
    tell(Me, DIRECT, "run-1", open);
    tell(Me, GROUP, "run-2", open);
    assert_eq!(reminders(root).len(), 1);
    assert_eq!(questions(Them, &["telegram"]), [] as [Value; 0]);
    assert_eq!(questions(Me, &["discord"]), [] as [Value; 0]);
    let expected = json!({
        "channel":"telegram","accountId":"Bot","chatId":"Alpha","reason":"topic","text":open,
        "suggestedAt":host.now_ms() + 20 * MINUTE,
    });
    assert_eq!(questions(Me, &["telegram"]), [expected]);
    assert_eq!(questions(Me, &["telegram"]), [] as [Value; 0]);
    for nth in 1..=6 {
        let text = format!("Erinnere mich bitte an den Bericht Nummer {nth}.");
        tell(Me, DIRECT, &format!("run-more-{nth}"), &text);
    }
    assert_eq!(questions(Me, &["telegram"]).len(), 4);
    later(&host, 12 * 60 * MINUTE);
    tell(
        Me,
        DIRECT,
        "run-next",
        "Erinnere mich bitte an den nächsten Bericht.",
    );
    assert_eq!(questions(Me, &["telegram"]).len(), 1);
}
