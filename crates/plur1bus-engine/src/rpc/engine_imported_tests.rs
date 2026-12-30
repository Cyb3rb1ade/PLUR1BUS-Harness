//! RS2-11a: recall in a direct chat may read the table a plugin wrote (`recall.contextWeighting.recall` at
//! `imported`), and nothing else may. Everything here goes through the methods of the process with the
//! read lock in place: no test lifts it.
//!
//! Two questions. Which entries open ([`the_read_lock_opens_for_one_entry_only`])? And does an answer tell
//! anything about a card of another chat or person ([`an_answer_is_the_one_without_the_cards_of_others`])?
//! For the second every chat asks twice: a store with everything in it, and the same store without what
//! is not from this chat. Answers, events and what embedder and reranker got to see have to be the same.
#![allow(clippy::unwrap_used, reason = "isolated fixture errors are fatal")]

use super::plugin_7293_tests::plugin_7293::{self, card, card_id, pool_key};
use super::*;
use crate::{
    context::harness_user_principal,
    contract::testing::FakeHost,
    embedding::{Cancel, EmbedError, EmbedKind, EmbeddingProvider, RerankError, Reranker},
    neo::merged::Layout,
    rpc::methods::{self, WireError},
    store::{identity::canonical_identity, state_file::StateFile, Store},
};
use std::{
    fs,
    path::{Path, PathBuf},
};

const NOW: i64 = 1_796_169_600_000;
const QUERY: &str = "What do we know about the orchard?";
const LOCKED: &str = "native-recall-origin-unverified";
const NO_RECORD: &str = "native-recall-deletions-unverified";
/// In every text that is not from the asking chat or its person.
const OTHERS: &str = "Fremdling";

/// A direct chat that asks: person, bot and peer.
#[derive(Clone, Copy, Debug)]
struct Asker {
    person: &'static str,
    bot: &'static str,
    peer: &'static str,
}
/// Two bots, three persons. The first two are one person with two bots, which are two chats.
const ASKERS: [Asker; 4] = [
    Asker {
        person: "ann",
        bot: "100001",
        peer: "7001",
    },
    Asker {
        person: "ann",
        bot: "100002",
        peer: "7001",
    },
    Asker {
        person: "ben",
        bot: "100001",
        peer: "7002",
    },
    Asker {
        person: "cara",
        bot: "100002",
        peer: "7003",
    },
];
/// Keys that name no direct chat of an asker, with the `origin` beside them. A plugin writes the last
/// ones for the main session, for a named account and before it wrote keys.
const ELSEWHERE: [(&str, &str); 11] = [
    ("agent:agent:telegram:group:-100500", "group"),
    ("agent:agent:telegram:group:-100500:topic:5", "group"),
    ("agent:agent:discord:channel:900", "group"),
    ("agent:agent:telegram:100001:direct:7009", "dm"),
    // One chat's key, and a word that contradicts it.
    ("agent:agent:telegram:100001:direct:7001", "group"),
    ("agent:agent:main", "dm"),
    ("agent:agent:telegram:default:direct:7001", "dm"),
    // Under a name that stands for a bot in some tests: another person, and a name for a person.
    ("agent:agent:telegram:main-bot:direct:7009", "dm"),
    ("agent:agent:telegram:main-bot:direct:ann", "dm"),
    ("", "dm"),
    ("", "group"),
];

/// The names a plugin gave the two bots.
const NAMES: [(&str, &str); 2] = [("main-bot", "100001"), ("second_bot", "100002")];

impl Asker {
    /// The chat as a plugin wrote it, under the name of the bot.
    fn named_key(self) -> String {
        let (name, _) = NAMES.into_iter().find(|(_, bot)| *bot == self.bot).unwrap();
        format!("agent:agent:telegram:{name}:direct:{}", self.peer)
    }
    fn key(self) -> String {
        format!("agent:agent:telegram:{}:direct:{}", self.bot, self.peer)
    }
    fn principal(self, root: &Path) -> Value {
        json!({"agentId":"agent","workspace":workspace(root),"user":harness_user_principal(self.person),
            "channel":"telegram","accountId":self.bot,"chat":{"id":self.peer,"kind":"direct"},
            "trust":"proved"})
    }
}

fn workspace(root: &Path) -> String {
    format!("workspace-dir:v1:{}", root.join("workspace").display())
}

type Row = serde_json::Map<String, Value>;

/// What a store holds. `None` as the asker means everything.
struct World {
    scratch: tempfile::TempDir,
    host: Arc<FakeHost>,
    engine: ProcessEngine,
    /// What the embedder and the reranker were given, in order of the texts.
    seen: Arc<Mutex<Vec<String>>>,
}

struct Listening(Box<dyn EmbeddingProvider>, Arc<Mutex<Vec<String>>>);
impl EmbeddingProvider for Listening {
    fn identity(&self) -> &VectorSpaceIdentity {
        self.0.identity()
    }
    fn embed(
        &self,
        texts: &[String],
        kind: EmbedKind,
        cancel: &Cancel,
    ) -> Result<Vec<Vec<f32>>, EmbedError> {
        let mut seen = self.1.lock().unwrap();
        seen.extend(texts.iter().map(|text| format!("embed {kind:?} {text}")));
        drop(seen);
        self.0.embed(texts, kind, cancel)
    }
}
impl Reranker for Listening {
    fn rerank(
        &self,
        _: &str,
        docs: &[String],
        _: usize,
        _: &Cancel,
    ) -> Result<Vec<RerankHit>, RerankError> {
        let mut seen = self.1.lock().unwrap();
        seen.extend(docs.iter().map(|doc| format!("rerank {doc}")));
        Ok((0..docs.len())
            .map(|at| RerankHit {
                index: at.into(),
                score: serde_json::Number::from_f64(1. - at as f64 / 100.).unwrap(),
            })
            .collect())
    }
    fn empty_result_is_valid(&self) -> bool {
        false
    }
}

/// How the store and its setting may differ from the usual ones.
#[derive(Clone)]
struct Setup {
    weighting: Value,
    /// Settings beside it.
    more: Value,
    /// The tables whose deletion records count as taken over; `None` writes no record.
    taken_over: Option<Vec<&'static str>>,
    /// Whether the tables have the columns of a plugin.
    plugin: bool,
    /// `control/chat-accounts.json`; with it one card of each chat is under the name of its bot.
    accounts: Option<Value>,
    /// How many more cards of other chats there are, all nearer to the question than any own one.
    crowd: u32,
}
const SHARED: &str = "shared";
fn imported() -> Setup {
    Setup {
        weighting: json!({"recall":"imported"}),
        more: json!({}),
        taken_over: Some(vec!["current/agent", SHARED]),
        plugin: true,
        accounts: None,
        crowd: 0,
    }
}
/// The same, with one card of each chat under the name of its bot, and what stands in the file about them.
fn named(accounts: &[(&str, &str)]) -> Setup {
    let entry = |(name, bot): &(&str, &str)| json!({"channel":"telegram","name":name,"botId":bot,"recordedAt":1});
    let accounts = accounts.iter().map(entry).collect::<Vec<_>>();
    Setup {
        accounts: Some(json!({"schemaVersion":1,"accounts":accounts})),
        ..imported()
    }
}

impl World {
    /// `only` leaves out what is not from the chat of this asker, or, of reminders, not from its person.
    fn new(setup: &Setup, only: Option<usize>) -> Self {
        let scratch =
            tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let root = scratch.path().to_owned();
        fs::create_dir(root.join("workspace")).unwrap();
        let mut config = json!({
            "baseDbPath":root.join("db"), "neo":{"enabled":true},
            "namespaces":{"activeWriteNamespace":"current","legacyReadOnlyNamespaces":["old"],
                "crossNamespaceRecall":true},
            "continuityEngine":{"patternSurfacing":{"enabled":true}},
            "recall":{"contextWeighting":setup.weighting,"canonicalMinScore":-1,
                "decisionTrace":{"enabled":true,"includeInPrompt":true}},
        });
        for (name, value) in setup.more.as_object().unwrap() {
            match name.strip_prefix("recall.") {
                Some(name) => config["recall"][name] = value.clone(),
                None => config[name] = value.clone(),
            }
        }
        let host = Arc::new(FakeHost::new(
            root.join("state"),
            serde_json::from_value(config).unwrap(),
        ));
        host.set_now_ms(NOW);
        host.set_workspace(&"agent".parse().unwrap(), root.join("workspace"));
        let mut engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
        let identity = engine.embedding().identities().remove(0);
        let space = identity.space.clone().unwrap();
        let width = space.dimension.as_u64().unwrap() as usize;
        let seen = Arc::<Mutex<Vec<String>>>::default();
        let flat = || Seam::FlatEmbedder.embedder(width, &space).unwrap();
        engine.embedding = Arc::new(
            Service::new(
                Box::new(Listening(flat(), seen.clone())),
                Some(Box::new(Listening(flat(), seen.clone()))),
                identity,
                None,
                ServiceOptions::default(),
            )
            .unwrap(),
        );

        let base = root.join("db");
        let shared = shared(&root);
        let (_, identity_json, identity_id) = canonical_identity(&space).unwrap();
        let format = plugin_7293::Setup {
            identity_json: &identity_json,
            identity_id: &identity_id,
            dimension: width,
            workspace_identity: "",
            user_principal: "",
        };
        let mut rows = rows(&root, width, only, setup.accounts.is_some());
        if only.is_none() {
            rows.extend((0..setup.crowd).map(|n| {
                let (key, origin) = ELSEWHERE[n as usize % ELSEWHERE.len()];
                let more = json!({"sessionKey":key,"origin":origin});
                foreign(10_000 + n, f64::from(n) / 10_000., width, more)
            }));
        }
        if setup.plugin {
            plugin_7293::write_table(&base.join("current/agent"), &format, false, &rows);
            let copies = shared_rows(&root, width, only);
            plugin_7293::write_table(&base.join(&shared), &format, true, &copies);
        } else {
            let store = Store::create(&base.join("current/agent"), &space, width).unwrap();
            store.upsert(&plain(&rows)).unwrap();
        }
        // An earlier namespace that never had the columns: nobody can say where its cards are from.
        let old = Store::create(&base.join("old/agent"), &space, width).unwrap();
        if only.is_none() {
            let row = foreign(600, 0.5, width, json!({}));
            old.upsert(&plain(&[row])).unwrap();
        }
        drop(old);
        write_beside(&root, only);
        if let Some(tables) = &setup.taken_over {
            let name = |table: &&'static str| match *table {
                SHARED => shared.to_str().unwrap().replace('\\', "/"),
                table => table.to_owned(),
            };
            let tables = tables.iter().map(name).collect::<Vec<_>>();
            record(&base, &tables);
        }
        if let Some(accounts) = &setup.accounts {
            StateFile::store(&base.join("control/chat-accounts.json"), accounts).unwrap();
        }
        Self {
            scratch,
            host,
            engine,
            seen,
        }
    }
    fn root(&self) -> &Path {
        self.scratch.path()
    }
    fn ask(&self, principal: &Value, agent: &Value, reranker: &str) -> Result<Value, WireError> {
        let query = json!({"query":QUERY,"principal":principal,"agent":agent});
        let params = json!({"query":query,"options":{"reranker":reranker}});
        methods::dispatch(&self.engine, "engine.recall", &params, &Cancel::never())
    }
    fn recall(&self, asker: Asker) -> Result<Value, WireError> {
        let principal = asker.principal(self.root());
        self.ask(
            &principal,
            &json!({"origin":"user","background":false}),
            "off",
        )
    }
}

fn shared(root: &Path) -> PathBuf {
    PathBuf::from(".plur1bus-shared/workspaces").join(pool_key('w', &workspace(root)))
}
/// The word of whoever took a plugin's deletion records over, for a plugin that had none.
pub(super) fn record(base: &Path, tables: &[String]) {
    say(
        base,
        &json!({"schemaVersion":1,"at":NOW,"tables":tables,"deletions":[],"verdictLines":0}),
    );
}
fn say(base: &Path, content: &Value) {
    StateFile::store(&base.join("control/imported-deletions.json"), content).unwrap();
}

/// A vector `off` the query, which the flat embedder puts on the first axis.
fn vector(off: f64, width: usize) -> Value {
    let mut vector = vec![0.; width];
    (vector[0], vector[1]) = (1., off);
    json!(vector)
}
fn at(number: u32, text: &str, off: f64, width: usize, more: Value) -> Row {
    let mut row = card(number, "agent", text, more);
    row.insert("vector".into(), vector(off, width));
    row.insert("createdAt".into(), json!(NOW - i64::from(number) * 1_000));
    row
}
/// A card from elsewhere, and as good as a card can be: near, important and judged banal by a model.
fn foreign(number: u32, off: f64, width: usize, more: Value) -> Row {
    let text = format!("{OTHERS} {number} painted fence{number} near gate{number}.");
    let mut row = at(number, &text, off, width, more);
    row.insert("sensitivity".into(), "banal".into());
    row.insert("sensitivitySource".into(), "llm".into());
    row.insert("importance".into(), json!(1.0));
    row
}
/// The word only the `n`th card of a chat has.
fn word(asker: usize, n: usize) -> String {
    format!("Kirsche{asker}x{n}")
}

/// The agent's own table.
fn rows(root: &Path, width: usize, only: Option<usize>, named: bool) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut number = 100;
    for (at_, asker) in ASKERS.iter().enumerate() {
        let theirs = only.is_none() || only == Some(at_);
        for n in 0..3 {
            number += 1;
            // Judged by nobody, confidential and banal: in its own chat a card is served all the same.
            let (level, source) = [("", ""), ("confidential", "llm"), ("banal", "llm")][n];
            let key = if n == 0 {
                format!("{}:thread:7", asker.key())
            } else if n == 1 && named {
                asker.named_key()
            } else {
                asker.key()
            };
            let more = json!({"sessionKey":key,"sensitivity":level,"sensitivitySource":source});
            let text = format!("{} grows in row{number} of plot{number}.", word(at_, n));
            let off = 0.4 + f64::from(number) / 1_000.;
            if theirs {
                rows.push(at(number, &text, off, width, more));
            }
        }
        // Nearly the same words as the first card of the chat, from elsewhere, and nearer.
        if only.is_none() {
            let first = number - 2;
            let text = format!(
                "{} grows in row{first} of plot{first}. {OTHERS}",
                word(at_, 0)
            );
            let mut twin = foreign(200 + at_ as u32, 0.01, width, json!({}));
            twin.insert("text".into(), text.into());
            twin.insert("sessionKey".into(), ELSEWHERE[0].0.into());
            twin.insert("origin".into(), "group".into());
            rows.push(twin);
        }
    }
    if only.is_none() {
        // More than one search brings, all nearer than any own card.
        for n in 0..63 {
            let (key, origin) = ELSEWHERE[n as usize % ELSEWHERE.len()];
            let more = json!({"sessionKey":key,"origin":origin});
            rows.push(foreign(300 + n, f64::from(n) / 1_000., width, more));
        }
    }
    rows.extend(reminders(root, width, only));
    rows
}

/// A reminder is its person's, wherever they made it. One without a person is its direct chat's.
fn reminders(root: &Path, width: usize, only: Option<usize>) -> Vec<Row> {
    let due = |number, text: &str, more: Value| {
        let mut row = at(number, text, 9., width, more);
        for (name, value) in [
            ("memoryKind", json!("reminder")),
            ("reminderStatus", json!("scheduled")),
            ("remindAt", json!(NOW - 60_000)),
        ] {
            row.insert(name.into(), value);
        }
        row
    };
    let mut rows = Vec::new();
    for (at_, person) in ["ann", "ben", "cara"].into_iter().enumerate() {
        if only.is_none_or(|asker| ASKERS[asker].person == person) {
            let more = json!({"ownerUserId":harness_user_principal(person),"origin":"group",
                "workspaceId":workspace(root),"workspaceKey":workspace(root),
                "sessionKey":ELSEWHERE[0].0});
            let text = format!("Remind {person} of the ladder.");
            rows.push(due(400 + at_ as u32, &text, more));
        }
    }
    for (at_, asker) in ASKERS.iter().enumerate() {
        if only.is_none_or(|only| only == at_) {
            let more = json!({"agentId":"","workspaceKey":root.join("workspace"),"sessionKey":asker.key()});
            rows.push(due(410 + at_ as u32, &format!("Unnamed bell {at_}."), more));
        }
    }
    rows
}

/// Copies somebody shared with the workspace, all from elsewhere. Recall does not read this pool.
fn shared_rows(root: &Path, width: usize, only: Option<usize>) -> Vec<Row> {
    let copies = if only.is_none() { 3 } else { 0 };
    (0..copies)
        .map(|n| {
            let more = json!({"scope":"workspace","workspaceId":workspace(root),
                "workspaceKey":workspace(root),"sessionKey":ELSEWHERE[0].0,"origin":"group",
                "sourceMemoryId":card_id(300 + n),"sourceAgentId":"agent",
                "shareIdempotencyKey":format!("copy-{n}"),"shareProvenance":"{}"});
            foreign(500 + n, 0.001, width, more)
        })
        .collect()
}

/// The same cards for a table of the engine's own.
fn plain(rows: &[Row]) -> Vec<MemoryRow> {
    let row = |row: &Row| {
        let vector = serde_json::from_value(row["vector"].clone()).unwrap();
        let mut plain = crate::capture::row_defaults::schema_defaults(vector);
        plain.id = row["id"].as_str().unwrap().into();
        plain.text = row["text"].as_str().unwrap().into();
        plain.agent_id = "agent".into();
        plain.stored_by = "agent".into();
        plain.memory_kind = row["memoryKind"].as_str().unwrap().into();
        plain.created_at = NOW.into();
        plain
    };
    rows.iter()
        .filter(|row| row["memoryKind"] == "memory")
        .map(row)
        .collect()
}

/// What recall reads beside the tables: knowledge, voice and patterns.
fn write_beside(root: &Path, only: Option<usize>) {
    let memory = root.join("workspace/memory");
    fs::create_dir(&memory).unwrap();
    if only.is_none() {
        let copy = |number| {
            format!(
                "<!-- plur1bus-promotion:{number:064} -->\n## 2026-11-30 · {}\n\n> {OTHERS} copy {number}\n",
                card_id(number)
            )
        };
        let text = format!(
            "# What was taken over\n\n{OTHERS} wrote this down without naming a card.\n\n{}\n{}",
            copy(101),
            copy(300)
        );
        let path = memory.join("KNOWLEDGE.md");
        fs::write(&path, text).unwrap();
        // The answer names the time of the file.
        let written = std::time::UNIX_EPOCH + Duration::from_secs(1_796_083_200);
        let file = fs::File::options().write(true).open(path).unwrap();
        file.set_modified(written).unwrap();
    }
    let learned = only.map_or(format!("- {OTHERS} learned.\n"), |_| String::new());
    let voice = format!("<!-- persona:begin -->\n- Dry and short.\n<!-- persona:seed-end -->\n{learned}<!-- persona:end -->\n");
    fs::write(root.join("workspace/persona-voice.md"), voice).unwrap();

    let mut patterns = Vec::new();
    for (at_, asker) in ASKERS.iter().enumerate() {
        let own = (0..3).map(|n| card_id(101 + at_ as u32 * 3 + n));
        let own = own.collect::<Vec<_>>();
        let pattern = |name: String, confidence: f64, members: &[String]| {
            json!({"id":name,"scope":"agent_private","agentId":"agent",
                "workspaceKey":workspace(root),"ownerUserId":harness_user_principal(asker.person),
                "patternName":name,"description":format!("{name} description"),"patternKey":name,
                "relatedTopics":[name],"participants":[],"memberCount":members.len(),
                "memberIds":members,"confidence":confidence,"trend":"neu","previousPatternId":null,
                "createdAt":"2026-12-01T12:00:00Z"})
        };
        if only.is_none_or(|only| only == at_) {
            patterns.push(pattern(format!("Muster{at_}"), 0.9, &own));
        }
        if only.is_none() {
            let mixed = [&own[..], &[card_id(300)]].concat();
            patterns.push(pattern(format!("{OTHERS} pattern {at_}"), 1., &mixed));
        }
    }
    let neo = root
        .join("db/_neo/workspaces")
        .join(Layout::for_key(&workspace(root)).canonical);
    crate::store::paths::secure_dir(&neo).unwrap();
    let lines: String = patterns.iter().map(|line| format!("{line}\n")).collect();
    fs::write(neo.join("pattern-analysis.jsonl"), lines).unwrap();
}

/// The answer without the clock.
fn untimed(mut value: Value) -> Value {
    if let Some(fields) = value.as_object_mut() {
        fields.remove("timing");
    }
    value
}

/// Everything somebody outside could compare.
fn told(world: &World, asker: Asker, reranker: &str) -> (Value, Vec<(String, Value)>, Vec<String>) {
    let principal = asker.principal(world.root());
    let agent = json!({"origin":"user","background":false});
    let answer = world.ask(&principal, &agent, reranker).unwrap();
    let events = world.host.events().into_iter();
    let events = events
        .map(|(name, payload)| (name, untimed(payload)))
        .collect();
    let mut seen = world.seen.lock().unwrap().clone();
    seen.sort();
    let text = untimed(answer).to_string();
    // Each world has a directory of its own.
    let text = text.replace(world.root().to_str().unwrap(), "");
    (serde_json::from_str(&text).unwrap(), events, seen)
}

/// No difference between a store with the cards of others and one without them, and every own card is there.
#[test]
fn an_answer_is_the_one_without_the_cards_of_others() {
    let setups = [("ids", imported()), ("names", named(&NAMES))];
    for ((kind, setup), reranker) in setups.iter().flat_map(|it| [(it, "off"), (it, "on")]) {
        for (at_, asker) in ASKERS.into_iter().enumerate() {
            let case = format!("{asker:?} {kind} reranker {reranker}");
            let everything = World::new(setup, None);
            let own = World::new(setup, Some(at_));
            let (with, without) = (
                told(&everything, asker, reranker),
                told(&own, asker, reranker),
            );
            assert_eq!(with.0, without.0, "{case}: answer");
            assert_eq!(with.1, without.1, "{case}: events");
            assert_eq!(with.2, without.2, "{case}: embedder and reranker");

            // An engine that serves nothing would pass so far.
            let text = with.0.to_string();
            assert!(!text.contains(OTHERS), "{case}: {text}");
            for (other, theirs) in ASKERS.into_iter().enumerate() {
                for n in 0..3 {
                    let there = text.contains(&word(other, n));
                    assert_eq!(there, other == at_, "{case} {other} {n}: {text}");
                }
                let named = text.contains(&format!("Remind {} of", theirs.person));
                assert_eq!(named, theirs.person == asker.person, "{case}: {text}");
                let bell = text.contains(&format!("Unnamed bell {other}"));
                assert_eq!(bell, other == at_, "{case}: {text}");
            }
            assert!(text.contains(&format!("Muster{at_}")), "{case}: {text}");
            assert!(text.contains("Dry and short"), "{case}: {text}");
            assert_eq!(with.0["degraded"], Value::Null, "{case}");
            if reranker == "on" {
                assert!(with.2.iter().any(|line| line.starts_with("rerank ")));
            }
        }
    }
}

/// How an entry answered.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Door {
    Open,
    /// The typed refusal of the read lock.
    Shut,
    /// An answer without a card.
    Nothing,
}

/// The entries that hand out card text or carry it into another store or file.
const ENTRIES: [&str; 10] = [
    "recall",
    "warm",
    "compare",
    "expand",
    "engine.memory.list",
    "engine.memory.show",
    "engine.memory.proposals.list",
    "engine.memory.curation.list",
    "engine.memory.promote",
    "engine.memory.share",
];

fn door(world: &World, entry: &str, principal: &Value, agent: &Value) -> Door {
    let id = card_id(101);
    let query = json!({"query":{"query":QUERY,"principal":principal,"agent":agent},
        "options":{"reranker":"off"}});
    let refused = |error: &WireError| {
        assert_eq!(error.reason, LOCKED, "{entry}");
        Door::Shut
    };
    let read = |result: Result<Value, WireError>| match result {
        Ok(answer) if answer.to_string().contains(&word(0, 0)) => Door::Open,
        Ok(_) => Door::Nothing,
        Err(error) => refused(&error),
    };
    let call = |method: &str, params: &Value| {
        methods::dispatch(&world.engine, method, params, &Cancel::never())
    };
    let mut memory = json!({"p":principal,"a":agent});
    match entry {
        "recall" => read(call("engine.recall", &query)),
        "warm" => {
            let mut warm = query;
            warm["query"]["warmOnly"] = json!(true);
            read(call("engine.recall", &warm))
        }
        "compare" => {
            let result = world.engine.compare_recall(
                &serde_json::from_value(query["query"].clone()).unwrap(),
                &serde_json::from_value(query["options"].clone()).unwrap(),
                &Cancel::never(),
            );
            match result {
                Ok(_) => Door::Open,
                Err(error) => refused(&WireError::from(error)),
            }
        }
        "expand" => {
            memory["id"] = json!(id);
            match world.engine.expand_origin_refusal(&memory) {
                Some(error) => refused(&WireError::from(error)),
                None => Door::Open,
            }
        }
        method => {
            match method {
                "engine.memory.list" => memory["q"] = json!({"since":0}),
                "engine.memory.show" => memory["id"] = json!(id),
                "engine.memory.proposals.list" => memory["q"] = json!({"status":"pending"}),
                "engine.memory.promote" => memory["req"] = json!({"ids":[id]}),
                "engine.memory.share" => {
                    (memory["id"], memory["target"]) = (json!(id), json!("workspace"));
                }
                _ => memory["q"] = json!({}),
            }
            match call(method, &memory) {
                Ok(_) => Door::Open,
                Err(error) => refused(&error),
            }
        }
    }
}

/// Every setting, every kind of asker and every entry: one cell is open. The jobs are in
/// `engine_jobs_tests`.
#[test]
fn the_read_lock_opens_for_one_entry_only() {
    let settings = [
        json!({}),
        json!({"mode":"shadow"}),
        json!({"mode":"active"}),
        json!({"recall":"active"}),
        json!({"recall":"imported"}),
        json!({"mode":"active","recall":"imported"}),
    ];
    let user = json!({"origin":"user","background":false});
    // That a name stands for a bot opens nothing.
    let cases = settings
        .iter()
        .flat_map(|it| [(it, imported()), (it, named(&NAMES))]);
    for (weighting, setup) in cases {
        let world = World::new(
            &Setup {
                weighting: weighting.clone(),
                ..setup
            },
            None,
        );
        let direct = ASKERS[0].principal(world.root());
        let (mut group, mut guessed) = (direct.clone(), direct.clone());
        group["chat"] = json!({"id":"-100500","kind":"group"});
        guessed["trust"] = json!("inferred");
        let background = json!({"origin":"user","background":true});
        let system = json!({"origin":"system","background":false});
        for (asker, principal, agent) in [
            ("direct", &direct, &user),
            ("group", &group, &user),
            ("guessed", &guessed, &user),
            ("background", &direct, &background),
            ("system", &direct, &system),
        ] {
            for entry in ENTRIES {
                let expected = match (weighting["recall"].as_str(), asker, entry) {
                    (Some("imported"), "direct", "recall") => Door::Open,
                    // Recall answers the system with nothing, before it looks at a store.
                    (_, "system", "recall") => Door::Nothing,
                    _ => Door::Shut,
                };
                // These two answer a question of a person; from elsewhere they are refused before.
                if asker != "direct" && matches!(entry, "compare" | "engine.memory.share") {
                    continue;
                }
                let found = door(&world, entry, principal, agent);
                assert_eq!(found, expected, "{weighting} {asker} {entry}");
            }
        }
    }
}

/// The terminal and a peer nobody wrote to are direct chats as well: the store is open, and has nothing.
#[test]
fn a_direct_chat_without_cards_reads_none() {
    // As the Core registers it.
    let vocabulary = crate::context::RouteVocabulary::shared();
    vocabulary.register("cli").unwrap();
    let world = World::new(&imported(), None);
    let mut terminal = ASKERS[0].principal(world.root());
    terminal["channel"] = json!("cli");
    terminal["accountId"] = json!("machine");
    terminal["chat"]["id"] = json!("cli:ann");
    let mut stranger = ASKERS[0].principal(world.root());
    stranger["chat"]["id"] = json!("7777");
    stranger["user"] = json!(harness_user_principal("dora"));
    for principal in [terminal, stranger] {
        let agent = json!({"origin":"user","background":false});
        let text = world.ask(&principal, &agent, "off").unwrap().to_string();
        assert!(!text.contains(OTHERS), "{text}");
        assert!(
            !text.contains("Kirsche") && !text.contains("Muster"),
            "{text}"
        );
    }
}

/// What was forgotten in the plugin is known from its deletion records alone. Without the word of whoever
/// took them over for every table of the request, recall stays shut, and says why.
#[test]
fn recall_stays_shut_until_the_deletions_were_taken_over() {
    let reason = |setup: &Setup| {
        let world = World::new(setup, None);
        world.recall(ASKERS[0]).map(drop).map_err(|e| e.reason)
    };
    let with = |taken_over| Setup {
        taken_over,
        ..imported()
    };
    assert_eq!(reason(&imported()), Ok(()));
    for missing in [
        None,
        Some(vec![]),
        Some(vec!["current/agent"]),
        Some(vec![SHARED]),
        Some(vec!["current", SHARED]),
    ] {
        assert_eq!(
            reason(&with(missing.clone())),
            Err(NO_RECORD),
            "{missing:?}"
        );
    }
    // Asked for by no other setting, the old reason stands.
    let shadow = Setup {
        weighting: json!({}),
        ..with(None)
    };
    assert_eq!(reason(&shadow), Err(LOCKED));

    let world = World::new(&imported(), None);
    let path = world.root().join("db/control/imported-deletions.json");
    let good = fs::read_to_string(&path).unwrap();
    let later = good.replace("\"schemaVersion\":1", "\"schemaVersion\":2");
    let wider = good.replacen('{', "{\"more\":true,", 1);
    let short = json!({"schemaVersion":1,"tables":["current/agent"]}).to_string();
    for broken in ["", "{", "[]", &later, &wider, &short] {
        fs::write(&path, broken).unwrap();
        let refusal = world.recall(ASKERS[0]).unwrap_err();
        assert_eq!(
            (refusal.error, refusal.reason),
            ("E_NOT_AVAILABLE", NO_RECORD),
            "{broken}"
        );
    }
    fs::write(&path, good).unwrap();
    world.recall(ASKERS[0]).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        // Rights alone do not change what is remembered; another time of writing does.
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(std::time::UNIX_EPOCH).unwrap();
        assert_eq!(world.recall(ASKERS[0]).unwrap_err().reason, NO_RECORD);
    }
}

/// The registries lie beside the store. If they were left behind, or came shorter than they were, recall
/// is shut again, whatever the record says.
#[test]
fn what_was_taken_over_has_to_be_there() {
    let world = World::new(&imported(), None);
    let base = world.root().join("db");
    let reason = || world.recall(ASKERS[0]).map(drop).map_err(|e| e.reason);
    let says = |deletions: Value, lines: u64| {
        let tables = [
            "current/agent".to_owned(),
            shared(world.root()).to_str().unwrap().replace('\\', "/"),
        ];
        say(
            &base,
            &json!({"schemaVersion":1,"at":NOW,"tables":tables,"deletions":deletions,
            "verdictLines":lines}),
        );
    };
    let line = |deletion: u32, more: Value| {
        let id = card_id(9_000 + deletion);
        let mut row = json!({"schemaVersion":1,"tombstoneId":card_id(deletion),"memoryId":id,
            "canonicalOriginId":format!("agent:{id}"),"agentId":"agent","scope":"agent-private",
            "status":"committed","contentFingerprint":"0".repeat(64)});
        row.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        format!("{row}\n")
    };
    let adopted = |deletion| line(deletion, json!({"adopted":1}));
    let records = world.root().join("_tombstones");
    crate::store::paths::secure_dir(&records).unwrap();
    let registry = records.join("agent.jsonl");

    says(json!([{"agentId":"agent","rows":2}]), 0);
    assert_eq!(reason(), Err(NO_RECORD), "no registry");
    for (short, why) in [
        (adopted(1), "one of two"),
        (adopted(1) + &adopted(1), "one of two, twice"),
        (
            adopted(1) + &line(2, json!({})),
            "the other is of this engine",
        ),
    ] {
        fs::write(&registry, short).unwrap();
        assert_eq!(reason(), Err(NO_RECORD), "{why}");
    }
    let whole = adopted(1) + &adopted(2) + &line(3, json!({}));
    fs::write(&registry, &whole).unwrap();
    assert_eq!(reason(), Ok(()));
    fs::remove_file(&registry).unwrap();
    assert_eq!(reason(), Err(NO_RECORD), "left behind");
    fs::write(&registry, &whole).unwrap();
    assert_eq!(reason(), Ok(()));

    // One other agent is enough, and one that cannot be looked up.
    for other in ["beta", "../agent"] {
        says(
            json!([{"agentId":"agent","rows":2},{"agentId":other,"rows":1}]),
            0,
        );
        assert_eq!(reason(), Err(NO_RECORD), "{other}");
    }

    says(json!([{"agentId":"agent","rows":2}]), 2);
    assert_eq!(reason(), Err(NO_RECORD), "no verdicts");
    let verdicts = base.join("_sensitivity");
    crate::store::paths::secure_dir(&verdicts).unwrap();
    let verdict = |n| {
        format!(
            "{}\n",
            json!({"id":card_id(n),"sensitivity":"banal","at":1})
        )
    };
    fs::write(verdicts.join("verdicts.jsonl"), verdict(1) + "\n \n").unwrap();
    assert_eq!(reason(), Err(NO_RECORD), "one verdict of two");
    fs::write(
        verdicts.join("verdicts.jsonl"),
        verdict(1) + "\n" + &verdict(2),
    )
    .unwrap();
    assert_eq!(reason(), Ok(()));
}

/// A recall does not read the record and the registries again while they look the same.
#[test]
fn the_record_is_read_once() {
    let world = World::new(&imported(), None);
    let path = world.root().join("db/control/imported-deletions.json");
    world.recall(ASKERS[0]).unwrap();
    let written = fs::metadata(&path).unwrap();
    let other = "x".repeat(usize::try_from(written.len()).unwrap());
    fs::write(&path, other).unwrap();
    let touch = |time| {
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(time).unwrap();
    };
    touch(written.modified().unwrap());
    world.recall(ASKERS[0]).unwrap();
    touch(std::time::UNIX_EPOCH);
    assert_eq!(world.recall(ASKERS[0]).unwrap_err().reason, NO_RECORD);
}

/// After a new embedding the same tables lie in a generation, and the record still speaks for them.
#[test]
fn a_generation_keeps_the_names_of_its_tables() {
    let world = World::new(&imported(), None);
    let base = world.root().join("db");
    let root = base.join("generations/g1");
    let space = world
        .engine
        .embedding()
        .identities()
        .remove(0)
        .space
        .unwrap();
    let width = usize::try_from(space.dimension.as_u64().unwrap()).unwrap();
    let covered = |place: &str| {
        let store = Arc::new(Store::create(&root.join(place), &space, width).unwrap());
        crate::store::imported_deletions::taken_over(&base, &root, &[store]).is_some()
    };
    assert!(covered("current/agent"));
    assert!(!covered("current/beta"));
}

/// A card forgotten after the takeover stays away, whatever its row says.
#[test]
fn a_deletion_record_is_followed() {
    let world = World::new(&imported(), None);
    let before = world.recall(ASKERS[0]).unwrap().to_string();
    assert!(before.contains(&word(0, 1)), "{before}");
    let line = json!({"schemaVersion":1,"tombstoneId":card_id(900),"memoryId":card_id(102),
        "canonicalOriginId":format!("agent:{}", card_id(102)),"agentId":"agent",
        "scope":"agent-private","status":"committed","contentFingerprint":"0".repeat(64)});
    let records = world.root().join("_tombstones");
    crate::store::paths::secure_dir(&records).unwrap();
    fs::write(records.join("agent.jsonl"), format!("{line}\n")).unwrap();
    let after = world.recall(ASKERS[0]).unwrap().to_string();
    assert!(!after.contains(&word(0, 1)), "{after}");
    assert!(after.contains(&word(0, 0)), "{after}");
}

/// A store without a table a plugin wrote answers with `imported` as it does without any setting:
/// all cards, the knowledge file and the learned lines.
#[test]
fn the_setting_changes_nothing_without_a_plugin_table() {
    let answers = [json!({}), json!({"recall":"imported"})].map(|weighting| {
        let world = World::new(
            &Setup {
                weighting,
                plugin: false,
                ..imported()
            },
            None,
        );
        told(&world, ASKERS[0], "off")
    });
    assert_eq!(answers[0], answers[1]);
    let text = answers[1].0.to_string();
    assert!(text.contains(OTHERS), "{text}");
    assert!(text.contains("without naming a card"), "{text}");
    assert!(text.contains("learned"), "{text}");
}

/// The word is one of recall alone.
#[test]
fn the_configuration_takes_the_word_for_recall_only() {
    let valid = |weighting: Value| {
        crate::config::validate(&json!({"recall":{"contextWeighting":weighting}})).is_ok()
    };
    assert!(valid(json!({"recall":"imported"})));
    for other in ["mode", "warm", "list", "show", "change"] {
        assert!(!valid(json!({other:"imported"})), "{other}");
    }
}

#[path = "engine_chat_accounts_tests.rs"]
mod chat_accounts;

#[path = "engine_imported_table_tests.rs"]
mod table;

#[path = "engine_owner_direct_tests.rs"]
mod owner_direct;
