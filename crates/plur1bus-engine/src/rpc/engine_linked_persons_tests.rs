//! Z4: whose a person of the plugin or of the Node engine is, from the command that says so to what it
//! opens, and to nobody else.
use super::*;
use crate::{
    context::linked_persons::{Link, LinkedPersons, Proof},
    ops::linked_persons::{run_in, Action, Open, People, Request},
    recall::origin::{relation, OwnerDirect, RowOrigin},
    rpc::diagnostics::reported,
};
use std::path::PathBuf;

const ANN: &str = "fixture-person";
const BEN: &str = "somebody-else";

/// How the plugin names the Telegram user 123456789 under an account nobody gave a name.
fn plugin_person() -> String {
    principal_key("telegram", "default", "123456789")
}

fn link(base: &Path, former: &str, person: &str) {
    let mut links = LinkedPersons::read(base).unwrap().unwrap_or_default();
    let link = Link {
        person: harness_user_principal(person),
        proof: Proof::Stated,
        recorded_at: 1,
    };
    links.set(former, link);
    links.write(base).unwrap();
}

impl Moved {
    fn call(&self, method: &str, number: u32, person: Person) -> Result<Value, &'static str> {
        let call = json!({"p":self.principal(person), "a":{"origin":"user","background":false},
            "id":card_id(number)});
        methods::dispatch(&self.engine, method, &call, &Cancel::never())
            .map_err(|error| error.error)
    }
}

#[test]
fn a_linked_person_finds_what_was_shared_and_is_reminded() {
    for (moved, reminded) in [(Move::None, 1), (Move::Unrecorded, 0), (Move::Fixed, 1)] {
        let installation = installation(moved);
        link(&installation.fixture.base, &linked(), ANN);
        let shared = |person| {
            let number = plugin_7293::USER_SHARED;
            let allowed = installation.allowed(number, person);
            (allowed, installation.served(number, person))
        };
        assert_eq!(shared(Person::Harness), (true, true), "{moved:?}");
        assert_eq!(shared(Person::Other), (false, false), "{moved:?}");
        // Dreams of the old installation stay hidden from everybody.
        for number in [plugin_7293::DREAM_PRIVATE, plugin_7293::DREAM_USER] {
            assert!(!installation.served(number, Person::Harness), "{moved:?}");
        }
        installation.host.set_now_ms(NOW + 40 * 86_400_000);
        let due = |person| {
            let due = installation.due_reminders(person);
            due.matches("Water the fixture garden.").count()
        };
        assert_eq!(due(Person::Other), 0, "{moved:?}");
        assert_eq!(due(Person::Harness), reminded, "{moved:?}");
        // The row still names whom the plugin named.
        for number in [plugin_7293::USER_SHARED, plugin_7293::REMINDER] {
            assert_eq!(installation.row(number).owner_user_id, linked());
        }
    }
}

/// A card that can be seen can be forgotten, also where it lies in the folder of the former person.
#[test]
fn a_shared_card_of_the_former_person_can_be_forgotten() {
    let installation = installation(Move::None);
    link(&installation.fixture.base, &linked(), ANN);
    let number = plugin_7293::USER_SHARED;
    let forget = |person| {
        without_read_lock(|| installation.call("engine.memory.forget", number, person))
            .map(|done| done["archived"] == true)
    };
    assert_eq!(forget(Person::Other), Err("E_NOT_FOUND"));
    assert_eq!(installation.row(number).status, "active");
    assert_eq!(forget(Person::Harness), Ok(true));
    assert_eq!(installation.row(number).status, "deleted");
    assert!(!installation.served(number, Person::Harness));
}

/// The table of the former person is one a plugin wrote, and the engine does not read those yet. It
/// stays closed by itself and closes no other: who is served today is served with the link as well.
#[test]
fn a_link_takes_no_read_away_while_plugin_tables_are_closed() {
    const CLEAN: &str = "agent-clean";
    let installation = installation(Move::None);
    let directory = installation._scratch.path().join("clean-workspace");
    fs::create_dir_all(&directory).unwrap();
    let agent = CLEAN.parse().unwrap();
    installation.host.set_workspace(&agent, directory.clone());
    let mut principal = installation.principal(Person::Harness);
    principal["agentId"] = json!(CLEAN);
    principal["workspace"] = json!(identity_of(&directory));
    let origin = json!({"origin":"user","background":false});
    let _opened = installation.engine.open(&agent).unwrap();
    let read = || {
        let list = json!({"p":principal, "a":origin, "q":{"since":0}});
        let recall = json!({"query":{"query":"What about the garden?", "principal":principal,
            "agent":origin}, "options":{"reranker":"off"}});
        [("engine.memory.list", list), ("engine.recall", recall)].map(|(method, call)| {
            methods::dispatch(&installation.engine, method, &call, &Cancel::never())
                .map(drop)
                .map_err(|error| error.reason)
        })
    };
    assert_eq!(read(), [Ok(()), Ok(())]);
    link(&installation.fixture.base, &linked(), ANN);
    assert_eq!(read(), [Ok(()), Ok(())]);
    let shared = json!({"p":principal, "a":origin, "id":card_id(plugin_7293::USER_SHARED)});
    let show = || {
        let show = "engine.memory.show";
        methods::dispatch(&installation.engine, show, &shared, &Cancel::never()).is_ok()
    };
    assert!(!show());
    assert!(without_read_lock(show));
}

/// A file that cannot be believed as a whole says nothing about anybody, and says so once.
#[test]
fn a_file_that_cannot_be_used_links_nobody() {
    let installation = installation(Move::None);
    let base = &installation.fixture.base;
    let former = |person| installation.context(person).former_persons().to_vec();
    assert!(former(Person::Harness).is_empty());
    link(base, &linked(), ANN);
    assert_eq!(former(Person::Harness), [linked()]);
    assert!(former(Person::Other).is_empty());
    // Only a person of the Harness was somebody before.
    assert!(former(Person::Linked).is_empty());
    let path = base.join("control/linked-persons.json");
    let good: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    let entry = &good["persons"][0];
    let with = |field: &str, value: Value| {
        let mut entry = entry.clone();
        entry[field] = value;
        json!({"schemaVersion":1, "persons":[entry]}).to_string()
    };
    let broken = [
        String::new(),
        "{".into(),
        json!({"persons":[entry]}).to_string(),
        json!({"schemaVersion":2, "persons":[entry]}).to_string(),
        // Two answers for one, also if they agree.
        json!({"schemaVersion":1, "persons":[entry, entry]}).to_string(),
        with("former", json!(harness_user_principal(ANN))),
        with("person", json!(linked())),
        with("person", json!(ANN)),
        with("proof", json!("guessed")),
        with("note", json!("x")),
    ];
    reported::take();
    for text in broken {
        fs::write(&path, &text).unwrap();
        assert!(former(Person::Harness).is_empty(), "{text}");
        let said = reported::take();
        assert_eq!(said, [("memory", "linked-persons-unusable")], "{text}");
    }
    fs::write(&path, good.to_string()).unwrap();
    assert_eq!(former(Person::Harness), [linked()]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(former(Person::Harness).is_empty());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let elsewhere = base.join("elsewhere.json");
        fs::rename(&path, &elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &path).unwrap();
        assert!(former(Person::Harness).is_empty());
        reported::take();
    }
}

fn people(identities: &[(&str, &str, &str, &str)]) -> People {
    let identities = identities.iter().map(|(channel, account, user, person)| {
        json!({"channel":channel, "accountId":account, "userId":user, "personId":person})
    });
    let identities: Vec<_> = identities.collect();
    serde_json::from_value(json!({"identities":identities,
        "people":[{"id":ANN,"name":"Ann"}, {"id":BEN,"name":"Ben"}]}))
    .unwrap()
}

/// The answer of the command, or the reason why there is none.
fn ask(base: &Path, action: Action, people: People, apply: bool) -> Result<Value, &'static str> {
    let request = Request {
        home: PathBuf::new(),
        action,
        people,
        apply,
        now_ms: NOW,
    };
    let done = run_in(base, &request).map_err(|failure| failure.reason)?;
    // No name of a person in what a program reads, and never a whole user id.
    let value = done.value.to_string();
    for told in ["Ann", "Ben", "123456789"] {
        assert!(!value.contains(told), "{value}");
    }
    assert!(!done.human.contains("123456789"), "{}", done.human);
    Ok(done.value)
}

fn set(former: Option<&str>, person: Option<&str>) -> Action {
    Action::Set {
        former: former.map(str::to_owned),
        person: person.map(str::to_owned),
    }
}

#[test]
fn an_identity_proves_what_nobody_may_guess() {
    let bot = ("telegram", "4711", "123456789", ANN);
    let cases = [
        // The bot has another id here than the name the plugin gave its account; the user is the same.
        (vec![bot], Some("same-user")),
        (
            vec![("telegram", "default", "123456789", ANN)],
            Some("identity"),
        ),
        // Another user, another channel, a user who is two persons here.
        (vec![("telegram", "4711", "987654321", ANN)], None),
        (vec![("signal", "default", "123456789", ANN)], None),
        (vec![bot, ("telegram", "4712", "123456789", BEN)], None),
        (vec![], None),
    ];
    for (identities, proof) in cases {
        let installation = installation_of(Move::None, &plugin_person());
        let base = &installation.fixture.base;
        let shown = ask(base, Action::Show, people(&identities), false).unwrap();
        let [person] = shown["persons"].as_array().unwrap().as_slice() else {
            panic!("{shown}");
        };
        assert_eq!(person["proof"].as_str(), proof, "{identities:?} {shown}");
        assert_eq!(
            person["state"],
            if proof.is_some() { "provable" } else { "open" }
        );
        assert!(person["sharedCards"].as_u64() > Some(0), "{shown}");
        assert_eq!(person["reminders"], 1, "{shown}");
        assert_eq!(person["closedCards"], person["sharedCards"], "{shown}");
        let open = Open::count(base).unwrap();
        assert_eq!((open.persons, open.open, open.reminders), (1, 1, 1));

        // A preview writes nothing.
        let preview = ask(base, set(None, None), people(&identities), false).unwrap();
        assert_eq!(preview["changes"], proof.is_some());
        assert_eq!(preview["applied"], false);
        assert_eq!(LinkedPersons::read(base).unwrap(), None);
        assert!(!installation.served(plugin_7293::USER_SHARED, Person::Harness));

        let done = ask(base, set(None, None), people(&identities), true).unwrap();
        assert_eq!(done["applied"], proof.is_some());
        assert_eq!(done["count"], u64::from(proof.is_some()));
        assert_eq!(
            installation.served(plugin_7293::USER_SHARED, Person::Harness),
            proof.is_some()
        );
        assert!(!installation.served(plugin_7293::USER_SHARED, Person::Other));
        let open = Open::count(base).unwrap();
        assert_eq!((open.persons, open.open), (1, usize::from(proof.is_none())));
        let again = ask(base, set(None, None), people(&identities), true).unwrap();
        assert_eq!(again["applied"], false);
    }
}

#[test]
fn whoever_no_identity_proves_somebody_has_to_name() {
    let installation = installation_of(Move::None, &plugin_person());
    let base = &installation.fixture.base;
    let shown = ask(base, Action::Show, people(&[]), false).unwrap();
    let id = shown["persons"][0]["id"].as_str().unwrap().to_owned();
    let former = Some(id.as_str());
    let said = |former, person, identities: &[_], apply| {
        ask(base, set(former, person), people(identities), apply)
            .map(|done| (done["changes"] == true, done["applied"] == true))
    };
    assert_eq!(said(former, None, &[], true), Err("linked-person-unproved"));
    assert_eq!(
        said(None, Some(ANN), &[], true),
        Err("linked-person-unnamed")
    );
    assert_eq!(
        said(former, Some("nobody"), &[], true),
        Err("linked-person-unknown")
    );
    let other = Some("fp-000000000000");
    assert_eq!(
        said(other, Some(ANN), &[], true),
        Err("linked-person-not-found")
    );
    // An identity says that it is Ann, so nobody can say that it is Ben.
    let ann = [("telegram", "4711", "123456789", ANN)];
    let otherwise = Err("linked-person-proved-otherwise");
    assert_eq!(said(former, Some(BEN), &ann, true), otherwise);
    assert_eq!(LinkedPersons::read(base).unwrap(), None);

    assert_eq!(said(former, Some(BEN), &[], false), Ok((true, false)));
    assert_eq!(said(former, Some(BEN), &[], true), Ok((true, true)));
    assert_eq!(said(former, Some(BEN), &[], true), Ok((false, false)));
    let links = LinkedPersons::read(base).unwrap().unwrap();
    let link = links.get(&plugin_person()).unwrap();
    assert_eq!(link.person, harness_user_principal(BEN));
    assert_eq!((link.proof, link.recorded_at), (Proof::Stated, NOW as u64));
    assert!(installation.served(plugin_7293::USER_SHARED, Person::Other));
    // The identity comes later and proves it: then it is no longer only said, or it is corrected.
    assert_eq!(said(former, None, &ann, true), Ok((true, true)));
    let links = LinkedPersons::read(base).unwrap().unwrap();
    let link = links.get(&plugin_person()).unwrap();
    assert_eq!(link.person, harness_user_principal(ANN));
    assert_eq!(link.proof, Proof::SameUser);
    // It is taken back in the Harness: that is shown, and the link stands until somebody takes it.
    let shown = ask(base, Action::Show, people(&[]), false).unwrap();
    assert_eq!(shown["persons"][0]["state"], "assigned");
    assert_eq!(shown["persons"][0]["proved"], false);

    let clear = |former: Option<&str>, apply| {
        let former = former.map(str::to_owned);
        ask(base, Action::Clear { former }, people(&[]), apply)
            .map(|done| (done["changes"] == true, done["applied"] == true))
    };
    assert_eq!(clear(other, true), Err("linked-person-not-found"));
    assert_eq!(clear(former, false), Ok((true, false)));
    assert_eq!(clear(former, true), Ok((true, true)));
    assert_eq!(LinkedPersons::read(base).unwrap(), None);
    assert!(!installation.served(plugin_7293::USER_SHARED, Person::Harness));

    // The way back from a file nobody can read.
    let file = base.join("control/linked-persons.json");
    fs::write(&file, "{").unwrap();
    assert!(Open::count(base).unwrap().unusable);
    let shown = ask(base, Action::Show, people(&ann), false).unwrap();
    assert_eq!(shown["file"], "unusable");
    assert_eq!(said(None, None, &ann, true), Err("linked-persons-unusable"));
    assert_eq!(clear(None, false), Ok((true, false)));
    assert!(file.exists());
    assert_eq!(clear(None, true), Ok((true, true)));
    assert!(!file.exists());
    assert_eq!(clear(None, true), Ok((false, false)));
}

/// The terminal of the Node engine named the one who runs the computer by its name and theirs.
#[test]
fn the_terminal_of_this_computer_is_the_owner() {
    let terminal = principal_key("cli", "fixture-host", "fixture-login");
    let installation = installation_of(Move::None, &terminal);
    let base = &installation.fixture.base;
    let owner = [("cli", "fixture-host", "fixture-login", ANN)];
    let done = ask(base, set(None, None), people(&owner), true).unwrap();
    assert_eq!(done["persons"][0]["proof"], "terminal");
    assert!(installation.served(plugin_7293::USER_SHARED, Person::Harness));
}

/// Who somebody was says nothing about the chat a card is from: a link opens no chat.
#[test]
fn a_link_is_no_proof_of_a_chat() {
    let installation = installation(Move::None);
    link(&installation.fixture.base, &linked(), ANN);
    let row = RowOrigin::new("agent:agent-alpha:telegram:bot:direct:peer-2", "dm");
    let context = installation.context(Person::Harness);
    let asked = crate::recall::origin::RequestChat::from_request(&context);
    let foreign = relation(&row, &asked, None::<&OwnerDirect>);
    assert_eq!(foreign, crate::recall::origin::Relation::ForeignDirect);
}
