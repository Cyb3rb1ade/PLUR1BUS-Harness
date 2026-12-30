//! RS2-6: what is confidential gets into no `KNOWLEDGE.md`, whoever asks for it, and waits for nothing. What
//! the file of the workspace says without naming a card is read in direct chats only.
use super::*;

/// The rules call this confidential.
const SECRET: &str = "The diagnosis lies in the blue folder.";
const HARMLESS: &str = "The spare wheel stands in the shed.";

/// Who asks for the promotion, and with which switch.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Asks {
    /// A dream, for the workspace.
    Dream,
    /// A dream, for the file of the person.
    DreamForPerson,
    /// The person, for the workspace.
    Person,
    /// The scheduled run, for the file of the person.
    Schedule,
}

struct Setup {
    scratch: tempfile::TempDir,
    host: Arc<FakeHost>,
    engine: ProcessEngine,
    asks: Asks,
}

impl Setup {
    fn new(asks: Asks) -> Self {
        let mode = match asks {
            Asks::DreamForPerson => "active",
            _ => "shadow",
        };
        let (scratch, host, engine) = setup(&json!({"mode":mode}));
        Self {
            scratch,
            host,
            engine,
            asks,
        }
    }
    fn root(&self) -> &Path {
        self.scratch.path()
    }
    fn card(&self, text: &str) -> String {
        known(self.root(), &self.engine, DIRECT, PERSON, text)
    }
    fn set(&self, id: &str, columns: &[(&str, &str)]) {
        learned::sql_in(&self.root().join("db/current/agent"), id, columns);
    }
    fn verdicts(&self) -> PathBuf {
        self.root().join("db/_sensitivity/verdicts.jsonl")
    }
    fn queue(&self) -> PathBuf {
        let place = self.root().join("workspace-agent/.adaptive-learning");
        fs::create_dir_all(&place).unwrap();
        place.join("knowledge-pending.json")
    }
    /// All of these wait for the scheduled run, and one card of another agent.
    fn wait(&self, cards: &[&String]) {
        let entry = |agent: &str, id: &str| {
            json!({"key":format!("{agent}:{id}"),"sourceAgent":agent,"memoryId":id,
                "reason":"importance-refinement","category":"fact","importance":0.9,
                "queuedAt":"2026-01-13T11:00:00Z"})
        };
        let mut pending: Vec<_> = cards.iter().map(|id| entry("agent", id)).collect();
        pending.push(entry("other", MISSING));
        let count = pending.len();
        let queue = json!({"schema":2,"pending":pending,"pendingCount":count,
            "pendingOverflowCount":0});
        fs::write(self.queue(), queue.to_string()).unwrap();
    }
    /// The cards that still wait.
    fn waiting(&self) -> Vec<String> {
        let queue: Value = serde_json::from_slice(&fs::read(self.queue()).unwrap()).unwrap();
        let pending = queue["pending"].as_array().unwrap().iter();
        let id = |entry: &Value| entry["memoryId"].as_str().unwrap().to_owned();
        pending.map(id).collect()
    }
    /// What became of each card. The scheduled run only counts.
    fn promote(&self, cards: &[&String]) -> Vec<(String, String)> {
        let (root, engine) = (self.root(), &self.engine);
        let owner = proved(root, &self.host, PERSON);
        match self.asks {
            Asks::DreamForPerson => promote(root, engine, cards, Some(&owner)),
            Asks::Dream | Asks::Person => {
                let more = json!({"req":{"ids":cards}});
                let request = match self.asks {
                    Asks::Dream => system(root, &more),
                    _ => asks(root, DIRECT, &more),
                };
                let done = call(engine, "engine.memory.promote", &request).unwrap();
                let text = |value: &Value| value.as_str().unwrap().to_owned();
                let items = done["items"].as_array().unwrap().iter();
                items
                    .map(|item| (text(&item["outcome"]), text(&item["reason"])))
                    .collect()
            }
            Asks::Schedule => {
                let options = serde_json::from_value(json!({"trigger":"harness"})).unwrap();
                let run = engine
                    .run_authorized_job(owner, options, &Cancel::never())
                    .unwrap();
                let run = serde_json::to_value(run).unwrap();
                assert_eq!(run["outcome"], "completed", "{run}");
                let promoted = run["counts"]["promoted"].as_u64().unwrap();
                let skipped = run["counts"]["skipped"].as_u64().unwrap();
                assert_eq!(promoted + skipped, cards.len() as u64, "{run}");
                Vec::new()
            }
        }
    }
    /// What the file says that this promotion writes. The other one is not there.
    fn written(&self) -> String {
        let files = of_persons(self.root());
        if matches!(self.asks, Asks::Dream | Asks::Person) {
            assert!(files.is_empty(), "{files:?}");
            return in_workspace(self.root());
        }
        assert_eq!(in_workspace(self.root()), "");
        files.into_iter().map(|(_, text)| text).collect()
    }
}

const ALL: [Asks; 4] = [
    Asks::Dream,
    Asks::DreamForPerson,
    Asks::Person,
    Asks::Schedule,
];

/// By what it says, by its summary, by the level of its row, by a level nobody can read, by a verdict that
/// came over from a plugin and by one about the version before it. The card itself stays as it is.
#[test]
fn a_confidential_card_is_not_promoted_and_waits_for_nothing() {
    for how in ALL {
        let world = Setup::new(how);
        let harmless = world.card(HARMLESS);
        let by_text = world.card(SECRET);
        let texts = [
            "The summary of this one says more.",
            "A model has read this one.",
            "The level of this one is a word nobody knows.",
            "The plugin has read this one.",
            "The version before this one was read by the plugin.",
        ];
        let [by_summary, by_level, unreadable, by_verdict, by_version] =
            texts.map(|text| world.card(text));
        world.set(&by_summary, &[("summary", SECRET)]);
        world.set(
            &by_level,
            &[
                ("sensitivity", "confidential"),
                ("sensitivitySource", "llm"),
            ],
        );
        world.set(&unreadable, &[("sensitivity", "secret")]);
        world.set(&by_version, &[("previousVersion", MISSING)]);
        fs::create_dir_all(world.verdicts().parent().unwrap()).unwrap();
        let lines = [by_verdict.as_str(), MISSING]
            .map(|id| format!("{}\n", json!({"id":id,"sensitivity":"confidential","at":1})));
        fs::write(world.verdicts(), lines.concat()).unwrap();

        let cards = [
            &harmless,
            &by_text,
            &by_summary,
            &by_level,
            &unreadable,
            &by_verdict,
            &by_version,
        ];
        world.wait(&cards);
        let done = world.promote(&cards);
        if how != Asks::Schedule {
            let mut expected = vec![answer("skipped", "scope-not-publishable"); cards.len()];
            expected[0] = answer("promoted", "integrated");
            assert_eq!(done, expected, "{how:?}");
        }
        let written = world.written();
        assert!(written.contains(HARMLESS), "{how:?}: {written}");
        for text in texts.iter().chain([&SECRET]) {
            assert!(!written.contains(text), "{how:?}: {written}");
        }
        assert_eq!(world.waiting(), [MISSING], "{how:?}");
        for id in cards {
            let shown = asks(world.root(), DIRECT, &json!({"id":id}));
            let shown = call(&world.engine, "engine.memory.show", &shown);
            assert!(shown.is_ok(), "{how:?}: {shown:?}");
        }
    }
}

/// `personal` is no reason, and neither is that nobody has judged a card.
#[test]
fn a_personal_card_is_promoted_as_before() {
    for how in ALL {
        let world = Setup::new(how);
        let personal = world.card("My brother and I paint the shed.");
        let judged = world.card(HARMLESS);
        world.set(
            &judged,
            &[("sensitivity", "personal"), ("sensitivitySource", "llm")],
        );
        world.wait(&[&personal, &judged]);
        world.promote(&[&personal, &judged]);
        let written = world.written();
        assert!(written.contains("paint the shed"), "{how:?}: {written}");
        assert!(written.contains(HARMLESS), "{how:?}: {written}");
        assert_eq!(world.waiting(), [MISSING], "{how:?}");
    }
}

/// While the verdicts are there and cannot be read, any card could be confidential. None is promoted, each
/// keeps its place, and that is on record.
#[test]
fn nothing_is_promoted_while_nobody_can_tell_what_is_confidential() {
    for how in ALL {
        let world = Setup::new(how);
        let card = world.card(HARMLESS);
        world.wait(&[&card]);
        let before = fs::read(world.queue()).unwrap();
        fs::create_dir_all(world.verdicts()).unwrap();
        reported::take();
        let done = world.promote(&[&card]);
        if how != Asks::Schedule {
            assert_eq!(done, [answer("skipped", "scope-not-publishable")]);
        }
        assert_eq!(world.written(), "", "{how:?}");
        assert_eq!(world.waiting(), [card.as_str(), MISSING], "{how:?}");
        let entries =
            |bytes: &[u8]| serde_json::from_slice::<Value>(bytes).unwrap()["pending"].clone();
        let after = fs::read(world.queue()).unwrap();
        assert_eq!(entries(&after), entries(&before), "{how:?}");
        let unreadable = ("recall", "imported-verdicts-unreadable");
        assert!(reported::take().contains(&unreadable), "{how:?}");
        fs::remove_dir(world.verdicts()).unwrap();
        world.promote(&[&card]);
        assert!(world.written().contains(HARMLESS), "{how:?}");
        assert_eq!(world.waiting(), [MISSING], "{how:?}");
    }
}

/// Where recall applies the check. A text without a card says nothing about its chat, below the copy of a
/// card as elsewhere: a person alone with the assistant reads it, a group, a channel and a chat that is not
/// proved do not, and nobody reads what the rules call confidential. The copies follow their cards.
#[test]
fn what_names_no_card_is_read_in_direct_chats_only() {
    for mode in ["shadow", "active"] {
        let (scratch, _, engine) = setup(&json!({"mode":mode}));
        let root = scratch.path();
        let own = say(root, &engine, DIRECT, PERSON, SAID);
        let group = say(root, &engine, GROUP, PERSON, IN_GROUP);
        let memory = root.join("workspace-agent/memory");
        fs::create_dir_all(&memory).unwrap();
        let sections = format!(
            "## 2026-01-13 · {own}\n\n> {SAID}\n\nThe painter comes in May.\n\n\
             ## 2026-01-12 · {group}\n\n> {IN_GROUP}\n\nThe chairs are in the barn.\n\n\
             ## House\n\nThe roof is made of slate.\n\n\
             ## Folder\n\n{SECRET}\n"
        );
        fs::write(memory.join("KNOWLEDGE.md"), sections).unwrap();
        for (chat, proved) in [
            (DIRECT, true),
            (TERMINAL, true),
            (GROUP, true),
            (CHANNEL, true),
            (DIRECT, false),
        ] {
            let mut asked = asks(root, chat, &json!({}));
            if !proved {
                asked["p"]["trust"] = json!("inferred");
            }
            let query =
                json!({"query":"What about the house?","principal":asked["p"],"agent":asked["a"]});
            let request = json!({"query":query,"options":{"reranker":"off"}});
            let found = call(&engine, "engine.recall", &request)
                .unwrap()
                .to_string();
            let case = format!("{mode} {chat:?} {proved}: {found}");
            let all = mode == "shadow";
            let alone = all || (proved && chat.kind == "direct");
            for text in ["The painter comes", "The chairs are", "made of slate"] {
                assert_eq!(found.contains(text), alone, "{text} {case}");
            }
            assert_eq!(found.contains(SECRET), all, "{case}");
            for (card, text, home) in [(&own, SAID, DIRECT), (&group, IN_GROUP, GROUP)] {
                let here = all || (proved && chat.key == home.key);
                assert_eq!(found.contains(text), here, "{text} {case}");
                // The heading stands above the copy, and above what was written below it.
                let heading = found.contains(&format!("· {card}"));
                assert_eq!(heading, here || alone, "{text} {case}");
            }
        }
    }
}
