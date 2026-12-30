//! RS2-7e: what the engine made of several cards or turns, a REM pattern and the voice profile, follows
//! the chats these came from. Through the methods of the process, over real captures.
use super::handover::{call, core, id_of, share, user_pool};
use super::*;
use crate::{
    capture::drain_lane,
    context::harness_user_principal,
    contract::{AgentContext, LlmResult, Principal},
    jobs::{authority::JobAuthority, llm::CompleteFor},
    neo::merged::Layout,
    recall::{knowledge::private_key, origin::RowOrigin},
    rpc::diagnostics::reported,
};
use std::{path::PathBuf, time::Instant};

const THEIRS: Chat = Chat {
    id: "Beta",
    key: "agent:agent:telegram:bot:direct:beta",
    ..DIRECT
};
/// Cards of the direct chat, then one of the group and one of another direct chat.
const CARDS: [(Chat, &str); 5] = [
    (DIRECT, "Tomatoes grow beside the southern wall."),
    (DIRECT, "Rainwater collects in a green barrel every autumn."),
    (DIRECT, "Bees visited lavender during July afternoons."),
    (GROUP, "A neighbour borrowed the hedge trimmer on Friday."),
    (THEIRS, "Compost needs turning before winter arrives."),
];
const GROUP_CARD: usize = 3;
const OTHER_DIRECT: usize = 4;

struct Fixture {
    scratch: tempfile::TempDir,
    engine: ProcessEngine,
    host: Arc<FakeHost>,
    /// What the voice job asked the model.
    asked: Arc<Mutex<Vec<String>>>,
    /// What the model answers next.
    answer: Arc<Mutex<String>>,
}

impl Fixture {
    fn new(mode: &str, more: &Value) -> Self {
        let scratch = scratch();
        let host = core(scratch.path(), mode);
        let mut config = serde_json::to_value(host.config()).unwrap();
        config["neo"] = json!({"enabled":true});
        config["skillMiner"] = json!({"enabled":true});
        config["personaVoice"] = json!({"minOutcomes":1,"minDaysBetween":0,"maxBullets":6});
        config["continuityEngine"] = json!({"patternSurfacing":{"enabled":true}});
        for (name, value) in more.as_object().unwrap() {
            config[name] = value.clone();
        }
        host.set_config(serde_json::from_value(config).unwrap());
        let (asked, answer) = (Arc::default(), Arc::new(Mutex::new(String::new())));
        let (asks, answers): (Arc<Mutex<Vec<String>>>, _) = (Arc::clone(&asked), answer.clone());
        let completion: Arc<CompleteFor> = Arc::new(move |_, params, _| {
            let mut seen = asks.lock().unwrap();
            seen.push(params.messages[1].content.clone());
            Ok(LlmResult {
                text: answers.lock().unwrap().clone(),
                model: None,
                usage: None,
            })
        });
        let engine =
            ProcessEngine::with_job_completion(host.clone(), Some(Seam::FlatEmbedder), &completion)
                .unwrap();
        Self {
            scratch,
            engine,
            host,
            asked,
            answer,
        }
    }
    fn root(&self) -> &Path {
        self.scratch.path()
    }
    fn say(&self, chat: Chat, run: &str, messages: &Value) {
        let mut turn = chat.turn(self.root(), run, messages);
        // Each chat is a session of its own, as in the Core.
        turn["sessionKey"] = json!(chat.key);
        capture(&self.engine, serde_json::from_value(turn).unwrap());
        // The drain after the answer changes the turns, and a job that meets it fails and is run again.
        let person = harness_user_principal("local-owner");
        let end = Instant::now() + Duration::from_secs(60);
        let waited = drain_lane::wait(&self.root().join("db"), "agent", &person, end);
        assert!(!matches!(waited, drain_lane::Waited::Expired(_)));
    }
    fn principal(&self, chat: Chat) -> Principal {
        let turn = chat.turn(self.root(), "ask", &Value::Null);
        serde_json::from_value(turn["principal"].clone()).unwrap()
    }
    fn grant(&self, job: JobName) -> JobAuthority {
        JobAuthority::from_host(
            self.host.as_ref(),
            job,
            &"agent".parse().unwrap(),
            self.principal(DIRECT),
            serde_json::from_value::<AgentContext>(json!({"origin":"cron","background":true}))
                .unwrap(),
            crate::context::RouteVocabulary::shared(),
        )
        .unwrap()
    }
    fn run(&self, job: JobName) -> Value {
        let options = serde_json::from_value(json!({"trigger":"manual"})).unwrap();
        let done = self
            .engine
            .run_authorized_job(self.grant(job), options, &Cancel::never());
        serde_json::to_value(done.unwrap()).unwrap()
    }
    fn result(&self, chat: Chat) -> Value {
        let turn = chat.turn(self.root(), "ask", &Value::Null);
        let query = json!({"query":"What about the garden?","principal":turn["principal"],
            "agent":turn["agent"]});
        let request = json!({"query":query,"options":{"reranker":"off"}});
        without_read_lock(|| call(&self.engine, "engine.recall", &request)).unwrap()
    }
    /// The text of all blocks a recall in `chat` puts into the prompt.
    fn recall(&self, chat: Chat) -> String {
        self.result(chat)["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|block| block["text"].as_str())
            .collect()
    }
    fn neo(&self, file: &str) -> PathBuf {
        let turn = DIRECT.turn(self.root(), "ask", &Value::Null);
        let workspace = turn["principal"]["workspace"].as_str().unwrap();
        self.root()
            .join("db/_neo/workspaces")
            .join(Layout::for_key(workspace).canonical)
            .join(file)
    }
    fn turns(&self) -> Vec<Value> {
        let journal = fs::read_to_string(self.neo("turn-journal.jsonl")).unwrap();
        let lines = journal.lines();
        lines
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

/// A garden of five cards in three chats, with their ids.
fn garden(mode: &str, more: &Value) -> (Fixture, Vec<String>) {
    let fixture = Fixture::new(mode, more);
    for (at, (chat, text)) in CARDS.into_iter().enumerate() {
        let said = json!([{"role":"user","content":text}]);
        fixture.say(chat, &format!("run-{at}"), &said);
    }
    let ids = CARDS
        .iter()
        .map(|(_, text)| id_of(fixture.root(), text))
        .collect();
    (fixture, ids)
}

impl Fixture {
    fn pattern(&self, name: &str, confidence: f64, members: &[&str]) -> Value {
        let turn = DIRECT.turn(self.root(), "ask", &Value::Null);
        json!({"id":name,"scope":"agent_private","agentId":"agent",
            "workspaceKey":turn["principal"]["workspace"],"ownerUserId":turn["principal"]["user"],
            "patternName":name,"description":format!("{name} description"),"patternKey":name,
            "relatedTopics":[name],"participants":[],"memberCount":members.len(),
            "memberIds":members,"confidence":confidence,"trend":"neu","previousPatternId":null,
            "createdAt":"2026-01-13T12:00:00Z"})
    }
    fn write_patterns(&self, rows: &[Value]) {
        let text: String = rows.iter().map(|row| format!("{row}\n")).collect();
        fs::write(self.neo("pattern-analysis.jsonl"), text).unwrap();
    }
    fn sql(&self, id: &str, columns: &[(&str, &str)]) {
        sql_in(&self.root().join("db/current/agent"), id, columns);
    }
}

/// Set columns of one row, as a writer outside the engine would.
pub(super) fn sql_in(table: &Path, id: &str, columns: &[(&str, &str)]) {
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let database = lancedb::connect(table.to_str().unwrap()).execute().await;
        let table = database.unwrap().open_table("memories").execute().await;
        let mut update = table.unwrap().update().only_if(format!("id = '{id}'"));
        for (column, value) in columns {
            update = update.column(*column, format!("'{value}'"));
        }
        update.execute().await.unwrap();
    });
}

/// A pattern is shown where every card it rests on may be read, and nowhere else.
#[test]
fn a_pattern_needs_every_one_of_its_cards() {
    let gone = uuid::Uuid::from_u128(7).to_string();
    for mode in ["shadow", "active"] {
        let (f, ids) = garden(mode, &json!({}));
        let member = |at: usize| ids[at].as_str();
        let own = [member(0), member(1), member(2)];
        let cases = [
            ("OwnCards", own.to_vec(), true),
            (
                "WithTheGroup",
                [&own[..], &[member(GROUP_CARD)]].concat(),
                false,
            ),
            (
                "WithAnotherDirectChat",
                [&own[..], &[member(OTHER_DIRECT)]].concat(),
                false,
            ),
            ("WithACardThatIsGone", [&own[..], &[&gone]].concat(), false),
        ];
        for (name, members, allowed) in cases {
            f.write_patterns(&[f.pattern(name, 1., &members)]);
            let shown = f.recall(DIRECT);
            assert!(shown.contains(CARDS[0].1), "{mode} {name}: {shown}");
            let expected = allowed || mode == "shadow";
            assert_eq!(shown.contains(name), expected, "{mode} {name}: {shown}");
        }
    }
}

/// A pattern is made of the private cards of a person. In a group they write in nobody hears of it, not
/// even where the cards themselves are still served.
#[test]
fn a_pattern_is_for_the_direct_chat_alone() {
    for mode in ["shadow", "active"] {
        let (f, ids) = garden(mode, &json!({}));
        let own = [ids[0].as_str(), ids[1].as_str(), ids[2].as_str()];
        f.write_patterns(&[f.pattern("OwnCards", 1., &own)]);
        assert!(f.recall(DIRECT).contains("OwnCards"), "{mode}");
        for chat in [GROUP, CHANNEL] {
            let shown = f.recall(chat);
            assert_eq!(shown.contains(CARDS[0].1), mode == "shadow", "{mode}");
            assert!(!shown.contains("OwnCards"), "{mode} {chat:?}: {shown}");
        }
    }
}

/// A withheld pattern is as good as absent: the answer is the one without it, trace included, and the
/// next pattern takes its place.
#[test]
fn a_withheld_pattern_leaves_nothing_behind() {
    let trace = json!({"recall":{"dedup":false,"contextWeighting":{"mode":"active"},
        "decisionTrace":{"enabled":true,"includeInPrompt":true}}});
    let (f, ids) = garden("active", &trace);
    let member = |at: usize| ids[at].as_str();
    let mixed = f.pattern(
        "MixedPattern",
        1.,
        &[member(0), member(1), member(2), member(GROUP_CARD)],
    );
    let clean = f.pattern("CleanPattern", 0.75, &[member(0), member(1), member(2)]);
    // The lines before it follow the mood, which moves with every question.
    let with = |rows: &[Value]| {
        f.write_patterns(rows);
        let shown = f.recall(DIRECT);
        shown[shown.find("<relevant-memories").unwrap()..].to_owned()
    };
    let without = with(&[]);
    assert_eq!(with(std::slice::from_ref(&mixed)), without);
    let only_clean = with(std::slice::from_ref(&clean));
    assert!(only_clean.contains("CleanPattern"), "{only_clean}");
    assert_eq!(with(&[mixed, clean]), only_clean);
}

/// A card of another chat that was judged banal is served here, so it keeps no pattern back.
#[test]
fn a_released_card_keeps_no_pattern_back() {
    let (f, ids) = garden("active", &json!({}));
    let members = ids[..=GROUP_CARD]
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>();
    f.write_patterns(&[f.pattern("MixedPattern", 1., &members)]);
    assert!(!f.recall(DIRECT).contains("MixedPattern"));
    f.sql(
        &ids[GROUP_CARD],
        &[("sensitivity", "banal"), ("sensitivitySource", "llm")],
    );
    let shown = f.recall(DIRECT);
    assert!(shown.contains("MixedPattern"), "{shown}");
}

/// A pattern whose cards cannot be judged is left out with all others. The cards are served.
#[test]
fn a_pattern_that_cannot_be_judged_costs_no_card() {
    use crate::store::lance::chat_evidence::faults;
    let (f, ids) = garden("active", &json!({}));
    // A shared copy whose original is gone, judged banal. Recall does not read the shared pool, only the
    // pattern asks about the copy, and what the copy was made from cannot be read.
    let copy = share(f.root(), &f.engine, GROUP, &ids[GROUP_CARD], "user");
    let agent = f.root().join("db/current/agent");
    let pool = user_pool(f.root());
    Store::open(&agent, OpenMode::ReadWrite, None)
        .unwrap()
        .delete(&[ids[GROUP_CARD].as_str()])
        .unwrap();
    let judged = [("sensitivity", "banal"), ("sensitivitySource", "llm")];
    sql_in(&pool, &copy, &judged);
    let verdicts = f.root().join("db/_sensitivity");
    fs::create_dir(&verdicts).unwrap();
    let line = json!({"id":uuid::Uuid::from_u128(900),"sensitivity":"confidential","at":1});
    fs::write(verdicts.join("verdicts.jsonl"), line.to_string()).unwrap();
    let mixed = [ids[0].as_str(), ids[1].as_str(), ids[2].as_str(), &copy];
    let mixed = f.pattern("MixedPattern", 1., &mixed);
    let own = [ids[0].as_str(), ids[1].as_str()];
    f.write_patterns(&[mixed, f.pattern("CleanPattern", 0.75, &own)]);
    faults::break_chains(pool);
    reported::take();
    let result = f.result(DIRECT);
    assert_eq!(result["degraded"], Value::Null, "{result}");
    let shown = result["blocks"].to_string();
    assert!(shown.contains(CARDS[0].1), "{shown}");
    assert!(!shown.contains("Pattern"), "{shown}");
    assert_eq!(reported::take(), [("recall", "patterns-not-checked")]);
}

/// Each Neo turn names the chat the host proved, whatever session key the caller sends.
#[test]
fn a_neo_turn_names_its_chat() {
    for chat in CHATS {
        let f = Fixture::new("shadow", &json!({}));
        let mut turn = chat.turn(f.root(), "run", &Value::Null);
        turn["sessionKey"] = json!("agent:agent:telegram:bot:direct:somebody");
        capture(&f.engine, serde_json::from_value(turn).unwrap());
        let turns = f.turns();
        assert_eq!(turns.len(), 2, "{chat:?}");
        for row in turns {
            assert_eq!(
                row["captureContext"],
                json!({"origin":"user","background":false,"runId":"run","chatKind":chat.kind,"chatKey":chat.key}),
                "{chat:?}"
            );
        }
    }
}

/// A Neo turn from a topic keeps what the adapter wrote, and whoever reads it finds the chat of the group.
#[test]
fn a_neo_turn_from_a_topic_names_the_group() {
    let read = |key: &str| RowOrigin::new(key, "");
    for (made, same, other) in [
        (TOPIC, [FORUM, OTHER_TOPIC], OTHER_FORUM),
        (MATRIX_THREAD, [MATRIX, MATRIX_THREAD], OTHER_MATRIX_BOT),
    ] {
        let f = Fixture::new("shadow", &json!({}));
        let turn = made.turn(f.root(), "run", &Value::Null);
        capture(&f.engine, serde_json::from_value(turn).unwrap());
        let turns = f.turns();
        assert_eq!(turns.len(), 2, "{made:?}");
        for row in turns {
            let key = row["captureContext"]["chatKey"].as_str().unwrap();
            assert_eq!(key, made.key);
            for chat in same {
                assert!(read(key).same_chat(&read(chat.key)), "{chat:?}");
            }
            assert!(!read(key).same_chat(&read(other.key)), "{other:?}");
        }
    }
}

const PRAISE: &str = "Yes, great, continue like that.";

impl Fixture {
    /// A dialogue of the person in `chat` that ends with praise.
    fn talk(&self, chat: Chat, about: &str) {
        let messages = json!([
            {"role":"user","content":format!("Could you prepare {about}?")},
            {"role":"assistant","content":format!("I have prepared {about} in two short steps.")},
            {"role":"user","content":PRAISE},
        ]);
        self.say(chat, &format!("run-{about}"), &messages);
    }
    fn learn(&self, line: &str) -> Value {
        *self.answer.lock().unwrap() = format!("ADD: {line}");
        self.run(JobName::PersonaEvolve)
    }
    fn profile(&self, file: &str) -> PathBuf {
        let binding = private_key(self.grant(JobName::PersonaEvolve).request()).unwrap();
        self.root().join("db/_reflection").join(binding).join(file)
    }
    fn write_profile(&self, file: &str, learned: &[&str]) {
        let path = self.profile(file);
        crate::store::paths::secure_dir(path.parent().unwrap()).unwrap();
        let voice = json!({"seed":[],"learned":learned,"lastEvolvedAt":1,"lastOutcomeTimestamp":1});
        fs::write(&path, voice.to_string()).unwrap();
        crate::store::paths::secure_file(&path).unwrap();
    }
    /// All that the profiles add to the prompt of the direct chat.
    fn exact_voice(&self) -> String {
        let principal = self.principal(DIRECT);
        let agent = serde_json::from_value(json!({"origin":"user","background":false})).unwrap();
        let host = self.host.as_ref();
        let asked = crate::context::RequestContext::build(&principal, &agent, host).unwrap();
        let raw = serde_json::to_value(self.host.config()).unwrap();
        let base = self.root().join("db");
        crate::jobs::persona_evolve::read_voice(
            &base,
            &asked,
            &raw,
            crate::recall::origin::recall_is_active(&raw),
            &Cancel::never(),
        )
        .unwrap()
        .to_utf8_lossy()
    }
    /// The voice block of a recall in the direct chat.
    fn voice(&self) -> Option<String> {
        self.result(DIRECT)["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|block| block["text"].as_str())
            .find(|text| text.contains("Stimm-Profil:"))
            .map(str::to_owned)
    }
}

const EARLIER: &str = "persona-voice.json";
const FROM_DIRECT: &str = "persona-voice-direct.json";

/// What the person says in a group or channel, in a chat nobody proved or before turns named their
/// chat, is not learned from and does not reach the model.
#[test]
fn the_voice_learns_from_direct_chats_only() {
    for mode in ["shadow", "active"] {
        let f = Fixture::new(mode, &json!({}));
        f.talk(GROUP, "the party playlist");
        f.talk(CHANNEL, "the club newsletter");
        let done = f.learn("- Mentions the party playlist often.");
        assert_eq!(done["reason"], "too_few_outcomes", "{mode}: {done}");
        assert!(f.asked.lock().unwrap().is_empty(), "{mode}");

        f.talk(DIRECT, "the garden plan");
        f.talk(TERMINAL, "the release notes");
        let done = f.learn("- Prefers brief, direct explanations.");
        assert_eq!(done["counts"]["outcomes"], 2, "{mode}: {done}");
        assert_eq!(done["counts"]["evolved"], 1, "{mode}: {done}");
        let asked = f.asked.lock().unwrap().join("\n");
        assert!(asked.contains("garden plan") && asked.contains("release notes"));
        assert!(!asked.contains("playlist") && !asked.contains("newsletter"));
        let voice = f.voice().unwrap();
        assert!(voice.contains("brief, direct explanations"), "{voice}");
        assert!(!f.recall(GROUP).contains("Stimm-Profil"), "{mode}");
    }
}

/// A turn from before turns named their chat stays readable for the other jobs and teaches no voice.
#[test]
fn an_old_turn_is_read_and_teaches_no_voice() {
    let f = Fixture::new("shadow", &json!({}));
    f.talk(DIRECT, "the garden plan");
    let old: String = f
        .turns()
        .into_iter()
        .map(|mut row| {
            let context = row["captureContext"].as_object_mut().unwrap();
            context.retain(|name, _| !name.starts_with("chat"));
            format!("{row}\n")
        })
        .collect();
    fs::write(f.neo("turn-journal.jsonl"), old).unwrap();
    let report = f.run(JobName::FeedbackReport);
    assert_eq!(report["counts"]["totalEntries"], 1, "{report}");
    let done = f.learn("- Prefers brief, direct explanations.");
    assert_eq!(done["reason"], "too_few_outcomes", "{done}");
}

/// Nobody knows from which chats the lines a plugin learned came. Where the check is applied only the
/// seed of the file in the workspace is spoken; in `shadow` the direct chat has the learned lines too.
#[test]
fn the_voice_file_gives_only_its_seed_in_active() {
    const VOICE: &str = "<!-- persona:begin -->\n- dry and brief\n<!-- persona:seed-end -->\n\
        - mentions the party playlist\n<!-- persona:end -->\n";
    for mode in ["shadow", "active"] {
        let f = Fixture::new(mode, &json!({}));
        fs::write(f.root().join("workspace-agent/persona-voice.md"), VOICE).unwrap();
        f.say(
            DIRECT,
            "run",
            &json!([{"role":"user","content":CARDS[0].1}]),
        );
        for (chat, learned) in [(DIRECT, mode == "shadow"), (GROUP, false)] {
            let shown = f.recall(chat);
            assert!(shown.contains("dry and brief"), "{mode} {chat:?}: {shown}");
            assert_eq!(shown.contains("playlist"), learned, "{mode} {chat:?}");
        }
    }
}

/// A profile from before RS2-7e may hold lines from groups. Where the check is applied it rests; in
/// `shadow` the answer stays, byte for byte, what it was until something new has been learned.
#[test]
fn an_earlier_profile_rests_in_active_and_stays_in_shadow() {
    let earlier = ["- Likes long lists.", "- Mentions the party playlist."];
    let today = format!("Stimm-Profil:\n{}", earlier.join("\n"));
    for (mode, expected) in [("shadow", true), ("active", false)] {
        let f = Fixture::new(mode, &json!({}));
        f.write_profile(EARLIER, &earlier);
        let before = fs::read(f.profile(EARLIER)).unwrap();
        let as_today = |case: &str| {
            let profile = f.exact_voice();
            assert_eq!(profile, if expected { &today } else { "" }, "{mode} {case}");
            assert_eq!(f.voice().is_some(), expected, "{mode} {case}");
        };
        as_today("no new profile");
        f.write_profile(FROM_DIRECT, &[]);
        as_today("nothing learned");

        f.talk(DIRECT, "the garden plan");
        let done = f.learn("- Prefers brief, direct explanations.");
        assert_eq!(done["counts"]["evolved"], 1, "{mode}: {done}");
        let asked = f.asked.lock().unwrap().join("\n");
        assert!(!asked.contains("playlist"), "{mode}: {asked}");
        assert_eq!(fs::read(f.profile(EARLIER)).unwrap(), before, "{mode}");
        let voice = f.voice().unwrap();
        assert!(voice.contains("brief, direct"), "{mode}: {voice}");
        assert_eq!(voice.contains("playlist"), expected, "{mode}: {voice}");
    }
}

/// Two profiles in `shadow`: the newer line stands before every earlier one, a line in both comes
/// once, and together they keep the limit of one profile, the oldest earlier lines going first.
#[test]
fn two_profiles_speak_as_one_in_shadow() {
    let f = Fixture::new("shadow", &json!({}));
    let earlier = [
        "- Likes long lists.",
        "- Prefers formal greetings.",
        "- Explains with examples.",
        "- Uses metric units.",
        "- Ends with a summary.",
        "- Avoids foreign words.",
    ];
    f.write_profile(EARLIER, &earlier);
    f.write_profile(FROM_DIRECT, &["- Prefers short lists.", earlier[4]]);
    let expected = [
        "- Prefers short lists.",
        earlier[4],
        earlier[1],
        earlier[2],
        earlier[3],
        earlier[5],
    ];
    let expected = format!("Stimm-Profil:\n{}", expected.join("\n"));
    assert_eq!(f.exact_voice(), expected);
}
