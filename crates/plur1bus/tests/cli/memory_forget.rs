//! `memory forget` against a scripted core: what is asked once at a terminal, what a script has to say,
//! and what the answer tells is left (A1, Ü103).
use super::{bin, fake_core, import_text::run_on_tty};
use serde_json::{json, Value};

const SECRET: &str = "the orchard gate";

/// What a list holds back is a number at its end.
#[test]
fn a_list_says_how_many_cards_are_not_shown() {
    for (held, said) in [(None, false), (Some(3), true)] {
        let mut list = message();
        if let Some(held) = held {
            list["result"]["withheld"] = json!(held);
        }
        let home = Home::new("rust", vec![("memory.list", list)]);
        let args = ["--home", home.path(), "memory", "list", "--agent", "bernd"];
        let done = bin().args(args).assert().success();
        let out = String::from_utf8(done.get_output().stdout.clone()).unwrap();
        assert_eq!(out.lines().count(), if said { 5 } else { 4 }, "{out}");
        let line = "from other chats, not shown here: 3";
        assert_eq!(out.lines().last() == Some(line), said, "{out}");
    }
}

/// `m-1` is a piece of a message with two more cards, and there is a shared copy of one of them.
fn message() -> Value {
    let card = |id: &str| {
        json!({"id":id,"scope":"agent-private","text":SECRET,"summary":SECRET,
            "createdAt":1,"origin":"dm","epistemicStatus":"observed"})
    };
    let mut copy = card("c-1");
    copy["scope"] = "user".into();
    copy["sharedBy"] = "bernd".into();
    copy["sourceId"] = "m-2".into();
    let items = json!([card("m-2"), card("m-1"), card("m-3"), copy]);
    json!({"result":{"agentId":"bernd","items":items,"truncated":false}})
}
fn forgotten(more: &Value) -> Value {
    let mut result =
        json!({"id":"m-1","archived":true,"tombstoneId":"t-1","alreadyForgotten":false});
    for (name, value) in more.as_object().unwrap() {
        result[name] = value.clone();
    }
    json!({"result":result})
}

struct Home {
    dir: tempfile::TempDir,
}
impl Home {
    fn new(engine: &str, scripted: Vec<(&str, Value)>) -> Self {
        let home = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        let agent = ["--home", home.path(), "agent", "create", "bernd"];
        bin().args(agent).assert().success();
        let path = home.dir.path().join("config.json");
        let text = std::fs::read_to_string(&path).unwrap();
        let mut config: Value = serde_json::from_str(&text).unwrap();
        config["engine"]["implementation"] = engine.into();
        std::fs::write(&path, config.to_string()).unwrap();
        let hello = fake_core::hello_with_capabilities(&[]);
        fake_core::spawn_many(home.dir.path(), hello, scripted);
        home
    }
    fn path(&self) -> &str {
        self.dir.path().to_str().unwrap()
    }
    fn args<'a>(&'a self, more: &[&'a str]) -> Vec<&'a str> {
        let mut args = vec!["--home", self.path(), "memory", "forget"];
        args.extend(["--agent", "bernd", "m-1"]);
        args.extend(more);
        args
    }
    fn log(&self, name: &str) -> Vec<String> {
        let log = std::fs::read_to_string(self.dir.path().join(name));
        log.unwrap_or_default().lines().map(str::to_owned).collect()
    }
    /// The `id` of every `memory.forget` the core got.
    fn forgot(&self) -> Vec<String> {
        let calls = self
            .log("calls.log")
            .into_iter()
            .zip(self.log("requests.log"));
        let forgot = calls.filter(|(method, _)| method == "memory.forget");
        let params = forgot.map(|(_, params)| serde_json::from_str::<Value>(&params).unwrap());
        params
            .map(|params| params["id"].as_str().unwrap().to_owned())
            .collect()
    }
}

#[test]
fn a_terminal_shows_what_belongs_to_the_card_and_asks_once() {
    let everything = forgotten(&json!({"alsoForgotten":["m-2","m-3"]}));
    for (answer, asked_for) in [
        ("y", Some("m-1")),
        ("a", Some("message:m-1")),
        ("A", Some("message:m-1")),
        ("n", None),
        ("", None),
        ("all", None),
    ] {
        let scripted = vec![
            ("memory.list", message()),
            ("memory.forget", everything.clone()),
        ];
        let home = Home::new("rust", scripted);
        let (code, so, se) = run_on_tty(&home.args(&[]), answer);
        assert!(se.contains("in m-2, m-3."), "{se}");
        assert!(se.contains("Shared copies: c-1."), "{se}");
        assert!(se.contains("y = only m-1, a = all 3 cards"), "{se}");
        assert_eq!(se.matches("[y/a/N]").count(), 1, "{se}");
        assert!(!so.contains(SECRET) && !se.contains(SECRET), "{so}{se}");
        let asked_for: Vec<_> = asked_for.into_iter().collect();
        assert_eq!(home.forgot(), asked_for, "{answer}");
        assert_eq!(code, if asked_for.is_empty() { 2 } else { 0 }, "{so}{se}");
        let list = home.log("requests.log");
        let topic = "\"topic\":\"message:m-1\"";
        assert_eq!(list.iter().filter(|r| r.contains(topic)).count(), 1);
    }
}

/// With the switch the question is about the whole message, and `a` is no answer to it.
#[test]
fn the_switch_is_confirmed_at_a_terminal() {
    for (answer, asked_for) in [("y", vec!["message:m-1"]), ("a", vec![])] {
        let scripted = vec![
            ("memory.list", message()),
            (
                "memory.forget",
                forgotten(&json!({"alsoForgotten":["m-2","m-3"]})),
            ),
        ];
        let home = Home::new("rust", scripted);
        let (_, so, se) = run_on_tty(&home.args(&["--whole-message"]), answer);
        assert!(
            se.contains("m-1 and the 2 other cards of its message"),
            "{se}"
        );
        assert_eq!(home.forgot(), asked_for, "{so}{se}");
    }
}

/// A card that is all of its message is asked about as before, and so is one where nobody can tell: the
/// core does not answer, or its engine searched for the words of the topic.
#[test]
fn a_card_alone_is_asked_about_as_before() {
    let mut hits = message();
    for (at, hit) in hits["result"]["items"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        hit["score"] = json!(0.5 - at as f64 / 10.);
    }
    let alone = json!({"result":{"agentId":"bernd","items":[],"truncated":false}});
    let gone = json!({"error":{"code":-32000,"message":"no","data":{"error":"E_NOT_FOUND","reason":"not-found"}}});
    let broken = json!({"error":{"code":-32000,"message":"no","data":{"error":"E_STORAGE","reason":"storage"}}});
    for (list, says_so) in [(alone, false), (gone, false), (broken, true), (hits, true)] {
        let done = forgotten(&json!({}));
        let home = Home::new("rust", vec![("memory.list", list), ("memory.forget", done)]);
        let (code, so, se) = run_on_tty(&home.args(&[]), "y");
        assert_eq!(code, 0, "{so}{se}");
        assert!(se.contains("forget m-1 for bernd? [y/N]"), "{se}");
        assert_eq!(se.contains("could be looked up"), says_so, "{se}");
        assert_eq!(home.forgot(), ["m-1"]);
    }
    // The other engine knows no messages, so it is not asked about one.
    let done = forgotten(&json!({}));
    let home = Home::new(
        "node",
        vec![("memory.list", message()), ("memory.forget", done)],
    );
    let (code, _, se) = run_on_tty(&home.args(&[]), "y");
    assert_eq!(code, 0);
    assert!(!home.log("calls.log").contains(&"memory.list".to_owned()));
    assert!(se.contains("forget m-1 for bernd? [y/N]"), "{se}");
}

#[test]
fn a_script_names_what_it_means() {
    let done = forgotten(&json!({"alsoForgotten":["m-2","m-3"]}));
    let home = Home::new("rust", vec![("memory.forget", done)]);
    let refused = bin().args(home.args(&[])).assert().code(2);
    let said = String::from_utf8(refused.get_output().stderr.clone()).unwrap();
    assert!(
        said.contains("--yes") && said.contains("--whole-message"),
        "{said}"
    );
    assert!(home.forgot().is_empty());
    let all = bin()
        .args(home.args(&["--yes", "--whole-message"]))
        .assert()
        .success();
    let said = String::from_utf8(all.get_output().stdout.clone()).unwrap();
    assert!(said.contains("forgot m-1 and 2 other cards of its message (tombstone t-1)"));
    assert_eq!(home.forgot(), ["message:m-1"]);

    let home = Home::new("node", vec![("memory.forget", forgotten(&json!({})))]);
    let refused = bin()
        .args(home.args(&["--yes", "--whole-message"]))
        .assert()
        .code(2);
    let said = String::from_utf8(refused.get_output().stderr.clone()).unwrap();
    assert!(said.contains("engine.implementation: rust"), "{said}");
    assert!(home.forgot().is_empty());
}

/// The answer of the core is told with the commands for what is left. A script gets it as it is.
#[test]
fn what_is_left_is_said_with_its_command() {
    let remains = json!({"cards":[{"id":"m-2","kind":"whole"},{"id":"m-3","kind":"part"}],
        "copies":[{"id":"c-1","scope":"user"}]});
    let home = Home::new(
        "rust",
        vec![("memory.forget", forgotten(&json!({"remains":remains})))],
    );
    let done = bin().args(home.args(&["--yes"])).assert().success();
    let said = String::from_utf8(done.get_output().stdout.clone()).unwrap();
    for line in [
        "in m-2, m-3. `plur1bus memory forget --agent bernd --whole-message <id>`",
        "Shared copies can still be read: c-1. `plur1bus memory forget --agent bernd <id>`",
    ] {
        assert!(said.contains(line), "{line}: {said}");
    }
    let mut args = vec!["--json"];
    args.extend(home.args(&["--yes"]));
    let done = bin().args(args).assert().success();
    let said: Value = serde_json::from_slice(&done.get_output().stdout).unwrap();
    assert_eq!(said["schema"], "memory.forget/1");
    assert_eq!(said["remains"], remains);
}
