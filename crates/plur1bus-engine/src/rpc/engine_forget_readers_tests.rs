//! What is forgotten reaches no reader of the Neo journals: one message goes through every
//! capture, one `engine.memory.forget`, and then through every job, the prelude and curation.
//! Each run is made twice. Without the deletion the readers use the message, or the test
//! would not see it.
use super::{
    forget_neo::{call, card, journal, lines, long, say, scratch},
    *,
};
use crate::{
    contract::{JobName, LlmResult, RunOptions},
    embedding::seam::{EmbedHook, FlatEmbedder},
    jobs::{authority::JobAuthority, llm::CompleteFor},
    neo::merged::RecordKind,
    recall::neo_prelude::{NeoPrelude, NeoRequest},
    store::tombstone::TombstoneRegistry,
};
use std::{collections::BTreeMap, sync::Mutex};

/// Each test has a word of its own in the message: what goes to a provider is heard by all
/// that run at the same time.
type Marker = &'static str;

/// Fails the test that comes second if another one has the same word ([`Marker`]).
fn own(marker: Marker) {
    static TAKEN: Mutex<BTreeMap<Marker, String>> = Mutex::new(BTreeMap::new());
    let test = std::thread::current().name().unwrap_or_default().to_owned();
    let mut taken = TAKEN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let first = taken.entry(marker).or_insert_with(|| test.clone()).clone();
    drop(taken);
    assert_eq!(first, test, "both use the word {marker}");
}
const HOUR: i64 = 3_600_000;

/// Long enough to be stored in pieces. The word stands at the beginning.
fn message(marker: Marker) -> String {
    let rest = long("archive");
    format!("Ja genau, danke. Der {marker} ist immer blau, der Schlüssel liegt im Regal.\n\n{rest}")
}

/// How a job meets what a person said.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Meets {
    /// It hands messages to a model or an embedder.
    Provider,
    /// It counts them.
    Count,
    /// Only cards, whose tombstones it asks itself.
    Cards,
}
/// A new job does not build before somebody says how it meets them.
fn meets(job: JobName) -> Meets {
    match job {
        JobName::Afterthought
        | JobName::EmbeddingDrain
        | JobName::EpisodesRebuild
        | JobName::LightDream
        | JobName::PersonaEvolve
        | JobName::PostTurnRefine
        | JobName::ProactiveCheck => Meets::Provider,
        JobName::FeedbackReport | JobName::MetaReflect => Meets::Count,
        JobName::AutoAcceptStale
        | JobName::ClassifyRecent
        | JobName::ConsolidateDaily
        | JobName::DiscoverSemanticLinks
        | JobName::EmotionRefine
        | JobName::GcRun
        | JobName::KnowledgeUpdate
        | JobName::RemDream
        | JobName::ReminderDispatch
        | JobName::SkillBenefitBackfill
        | JobName::SkillMiner => Meets::Cards,
    }
}

fn started(host: &Arc<FakeHost>, completion: &Arc<CompleteFor>) -> ProcessEngine {
    ProcessEngine::with_job_completion(host.clone(), Some(Seam::FlatEmbedder), completion).unwrap()
}

struct World {
    marker: Marker,
    scratch: tempfile::TempDir,
    host: Arc<FakeHost>,
    engine: ProcessEngine,
    completion: Arc<CompleteFor>,
    /// Every text that went to a model.
    prompts: Arc<Mutex<Vec<String>>>,
    /// Runs before a model answers, once.
    meanwhile: Arc<Mutex<Option<Act>>>,
}
type Act = Box<dyn FnOnce() + Send>;

/// An answer with which each job publishes something. An episode repeats what it was told.
fn answer(prompt: &str, marker: Marker) -> String {
    if prompt.contains("Analysiere das folgende Gespräch") {
        let about = if prompt.contains(marker) {
            marker
        } else {
            "Archiv"
        };
        let told = json!({"title":about,"summary":format!("Es ging um {about}."),
            "narrativeArc":"decision","turningPoint":about,"topics":[about]});
        return told.to_string();
    }
    let answer = if prompt.contains("Geschuetzter Kern") {
        "ADD: - Antwortet kurz und nennt zuerst das Ergebnis."
    } else if prompt.contains("untrusted-conversation") {
        r#"{"send":true,"text":"The shelves could use labels as well."}"#
    } else if prompt.contains("JSON-Liste") {
        r#"["The person keeps an archive with many shelves in it."]"#
    } else if marker == LISTENS.0 {
        LISTENS.1
    } else {
        "Im stillen Garten fällt der Regen auf einen Weg aus blauem Glas."
    };
    answer.into()
}

/// The test that waits until its dream is embedded, by its marker, and what it dreams: all
/// others dream the same, and it would hear them too.
const LISTENS: (Marker, &str) = (
    "Speierlingspeicher",
    "Im stillen Garten liegt Schnee auf einem Weg aus grünem Glas.",
);

const RUNS: [&str; 2] = ["run-a", "run-b"];

fn conversation(marker: Marker) -> [(&'static str, String); 8] {
    let message = message(marker);
    [
        (
            "user",
            "Welche Farbe haben die Etiketten im Archiv für fertige Pakete?",
        ),
        (
            "assistant",
            "Die Etiketten für fertige Pakete im Archiv sind grün.",
        ),
        ("user", message.as_str()),
        ("assistant", "Notiert, ich richte mich danach."),
        (
            "user",
            "Super, weiter so, bitte auch die Etiketten für offene Pakete im Archiv.",
        ),
        ("assistant", "Die Etiketten für offene Pakete sind gelb."),
        (
            "user",
            "Danke, das passt für das Archiv, alle Pakete haben jetzt Etiketten.",
        ),
        (
            "assistant",
            "Gern, dann ist das Archiv vollständig beschriftet.",
        ),
    ]
    .map(|(role, text)| (role, text.to_string()))
}
fn turn_of(root: &Path, run: &str, said: &[(&str, String)]) -> TurnRecord {
    let said: Vec<_> = said
        .iter()
        .map(|(role, text)| (*role, text.as_str()))
        .collect();
    say(root, "owner-a", run, &said)
}

/// The conversation is captured, and with `forgotten` its marked message is gone.
fn world(marker: Marker, forgotten: bool) -> World {
    own(marker);
    let scratch = scratch();
    let root = scratch.path();
    let host = neo_host(root);
    let mut config = serde_json::to_value(host.config()).unwrap();
    config["neo"]["embeddingDrain"] = json!({"enabled":false,"impact":"all"});
    config["timezone"] = json!("UTC");
    config["merging"] = json!({"enabled":true});
    config["afterthought"] = json!({"enabled":true});
    config["personaVoice"] = json!({"enabled":true,"minOutcomes":1});
    config["skillMiner"] = json!({"enabled":true});
    config["metaCognition"] = json!({"enabled":true});
    host.set_config(serde_json::from_value(config).unwrap());
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let heard = prompts.clone();
    let meanwhile: Arc<Mutex<Option<Act>>> = Arc::default();
    let first = meanwhile.clone();
    let completion: Arc<CompleteFor> = Arc::new(move |_, params, _| {
        let said: Vec<_> = params
            .messages
            .iter()
            .map(|part| part.content.clone())
            .collect();
        let text = answer(&said.join("\n"), marker);
        heard.lock().unwrap().extend(said);
        let act = first.lock().unwrap().take();
        if let Some(act) = act {
            act();
        }
        Ok(LlmResult {
            text,
            model: None,
            usage: None,
        })
    });
    let engine = started(&host, &completion);
    for (run, said) in RUNS.into_iter().zip(conversation(marker).chunks(4)) {
        capture(&engine, turn_of(root, run, said));
    }
    let mut world = World {
        marker,
        scratch,
        host,
        engine,
        completion,
        prompts,
        meanwhile,
    };
    if forgotten {
        world.forget();
    }
    world.restart();
    world
}

/// How often the marker stands in the files below `dir`.
fn written(dir: &Path, marker: Marker) -> usize {
    let mut count = 0;
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            count += written(&path, marker);
        } else if let Ok(bytes) = fs::read(&path) {
            let word = marker.as_bytes();
            count += bytes.windows(word.len()).filter(|at| *at == word).count();
        }
    }
    count
}

impl World {
    /// A text that was embedded before reaches the provider again.
    fn restart(&mut self) {
        self.engine.close(None).unwrap();
        self.engine = started(&self.host, &self.completion);
        recovery_settled(&self.engine);
    }
    fn root(&self) -> &Path {
        self.scratch.path()
    }
    /// The card is the last piece, which does not have the word: all of the message goes.
    fn forget(&self) {
        let card = card(self.root(), "owner-a", |row| {
            row.text.contains("number 12") && !row.text.contains(self.marker)
        });
        self.forget_card(&card.id);
    }
    fn forget_card(&self, id: &str) {
        call(
            &self.engine,
            self.root(),
            "owner-a",
            "engine.memory.forget",
            json!({ "id": id }),
        );
    }
    fn run(&self, job: JobName) -> JobRun {
        let caller = user_turn_value(self.root(), "owner-a", "job");
        let authority = JobAuthority::from_host(
            self.host.as_ref(),
            job,
            &"agent".parse().unwrap(),
            serde_json::from_value(caller["principal"].clone()).unwrap(),
            serde_json::from_value(json!({"origin":"cron","background":true})).unwrap(),
            crate::context::RouteVocabulary::shared(),
        )
        .unwrap();
        let options: RunOptions = serde_json::from_value(json!({"trigger":"harness"})).unwrap();
        self.engine
            .run_authorized_job(authority, options, &Cancel::never())
            .unwrap()
    }
    /// The person's episodes, in their latest revision each.
    fn episodes(&self) -> Vec<Value> {
        let mut latest: BTreeMap<String, Value> = BTreeMap::new();
        for row in lines(&journal(self.root(), "episodes.jsonl")) {
            latest.insert(row["id"].as_str().unwrap().to_owned(), row);
        }
        latest.into_values().collect()
    }
    /// The turn waits for its episode, as if its Neo step had been put off until now.
    fn put_off(&self, run: &str, said: &[(&str, String)]) {
        self.put_off_turn(&turn_of(self.root(), run, said), &Value::Null);
    }
    fn put_off_turn(&self, turn: &TurnRecord, metadata: &Value) {
        use crate::{
            capture::{post_turn::PostTurnQueue, replay_guard::turn_key_of},
            recall::knowledge::private_key,
        };
        let context =
            crate::context::RequestContext::build(&turn.principal, &turn.agent, self.host.as_ref())
                .unwrap();
        let binding = private_key(&context).unwrap();
        let entry = json!({"ownerBinding":binding,"captureKey":turn_key_of(turn).unwrap(),
            "turn":turn,"messageMetadata":metadata});
        let queue = self.root().join("db/_post-turn").join(&binding);
        crate::store::paths::secure_dir(&queue).unwrap();
        PostTurnQueue::open(&queue)
            .unwrap()
            .enqueue(
                "agent",
                crate::text::json::parse_json(&entry.to_string()).unwrap(),
                self.host.now_ms(),
            )
            .unwrap();
    }
    /// No session has an episode yet.
    fn without_episodes(&self) {
        let dir = journal(self.root(), "episodes.jsonl");
        for entry in fs::read_dir(dir.parent().unwrap()).unwrap().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == "episodes.jsonl" || name.starts_with("native-hook-state-") {
                fs::remove_file(entry.path()).unwrap();
            }
        }
    }
    fn run_when_due(&self, job: JobName) -> JobRun {
        if job == JobName::PostTurnRefine {
            self.without_episodes();
            self.put_off(RUNS[0], &conversation(self.marker)[..4]);
        }
        let run = self.run(job);
        if job != JobName::Afterthought {
            return run;
        }
        // The first run only draws a time.
        let now = self.host.now_ms();
        self.host.set_now_ms(now + 2 * HOUR);
        let run = self.run(job);
        self.host.set_now_ms(now);
        run
    }
    /// The text block of the real warm-up composition, which a warm-up itself leaves out.
    fn block(&self) -> String {
        self.ask("Welche Farbe hat der Speicher, und wo liegt der Schlüssel im Regal?")
    }
    fn ask(&self, prompt: &str) -> String {
        let caller = user_turn_value(self.root(), "owner-a", "prelude");
        let context = crate::context::RequestContext::build(
            &serde_json::from_value(caller["principal"].clone()).unwrap(),
            &serde_json::from_value(caller["agent"].clone()).unwrap(),
            self.host.as_ref(),
        )
        .unwrap();
        let raw = serde_json::to_value(self.host.config()).unwrap();
        engine_warm::NeoWarm {
            base: &self.root().join("db"),
            context: &context,
            config: &raw["neo"],
            embedder: &FlatEmbedder::new(1024, false),
            cancel: &Cancel::never(),
            now: self.host.now_ms(),
        }
        .read(&NeoRequest {
            prompt,
            exclude_texts: &[],
            warm_only: false,
        })
        .unwrap()
        .to_utf8_lossy()
    }
    fn curation(&self) -> Value {
        call(
            &self.engine,
            self.root(),
            "owner-a",
            "engine.memory.curation.list",
            json!({"q":{}}),
        )
    }
}

/// What every reader did with the message, by name.
fn readers(marker: Marker, forgotten: bool) -> BTreeMap<String, Value> {
    let mut world = world(marker, forgotten);
    let mut seen = BTreeMap::new();
    let embedded = Arc::new(Mutex::new(0));
    let handed = embedded.clone();
    let _hook = EmbedHook::on(marker, move |_, _| *handed.lock().unwrap() += 1);
    for spec in crate::jobs::catalog() {
        let how = meets(spec.name);
        if how == Meets::Cards {
            continue;
        }
        world.restart();
        world.prompts.lock().unwrap().clear();
        *embedded.lock().unwrap() = 0;
        let before = written(world.root(), marker);
        let run = world.run_when_due(spec.name);
        let prompts = world.prompts.lock().unwrap().clone();
        let used =
            prompts.iter().any(|text| text.contains(marker)) || *embedded.lock().unwrap() > 0;
        let told = serde_json::to_string(&run).unwrap().contains(marker)
            || format!("{:?}", world.host.events()).contains(marker);
        assert!(!told, "{}", spec.name);
        let more = written(world.root(), marker) > before;
        let value = match how {
            Meets::Count => serde_json::to_value(&run.counts).unwrap(),
            _ => json!({"used":used,"worked":!prompts.is_empty() || run.reason.is_none()}),
        };
        assert!(!forgotten || !more, "{} wrote it: {run:?}", spec.name);
        seen.insert(spec.name.to_string(), value);
    }
    seen.insert("prelude".into(), json!(world.block().contains(marker)));
    let curation = world.curation().to_string();
    seen.insert("curation".into(), json!(curation.contains(marker)));
    world.engine.close(None).unwrap();
    seen
}

#[test]
fn a_forgotten_message_reaches_no_reader() {
    let before = readers("Quittenspeicher", false);
    let after = readers("Quittenspeicher", true);
    for (reader, value) in &before {
        match value {
            // It is used while it is there, and not used, but worked without, when it is not.
            Value::Bool(used) => {
                assert!(used, "{reader}");
                assert_eq!(after[reader], json!(false), "{reader}");
            }
            Value::Object(value) if value.contains_key("used") => {
                assert_eq!(value["used"], true, "{reader}");
                assert_eq!(
                    after[reader],
                    json!({"used":false,"worked":true}),
                    "{reader}"
                );
            }
            counts => assert_ne!(counts, &after[reader], "{reader}"),
        }
    }
}

/// The files below `dir` that hold one of the words.
fn holding(dir: &Path, words: &[String]) -> Vec<String> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(holding(&path, words));
        } else if let Ok(bytes) = fs::read(&path) {
            let text = String::from_utf8_lossy(&bytes);
            if words.iter().any(|word| text.contains(word.as_str())) {
                found.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
    }
    found.sort();
    found
}

/// What recognizes a message stays in the journals: it is in no prompt, no answer, no event,
/// and in no file that a job writes.
#[test]
fn the_key_of_a_message_leaves_the_journals_nowhere() {
    let marker = "Apfelspeicher";
    let world = world(marker, false);
    let root = world.root();
    let keys: Vec<_> = lines(&journal(root, "memory-candidates.jsonl"))
        .iter()
        .map(|row| {
            row["captureContext"]["messageKey"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    assert_eq!(keys.len(), 8);
    let mut said = vec![world.block(), world.curation().to_string()];
    for spec in crate::jobs::catalog() {
        let run = world.run_when_due(spec.name);
        said.push(serde_json::to_string(&run).unwrap());
    }
    said.extend(world.prompts.lock().unwrap().iter().cloned());
    said.push(format!("{:?}", world.host.events()));
    assert!(said.iter().any(|text| text.contains(marker)));
    for key in &keys {
        assert!(!said.iter().any(|text| text.contains(key)));
        assert!(!said.iter().any(|text| text.contains("messageKey")));
    }
    let mut files = holding(root, &keys);
    files.dedup();
    let journals = [
        "behavior-cards.jsonl",
        "candidate-index.jsonl",
        "memory-candidates.jsonl",
        "reaction-ledger.jsonl",
    ];
    assert_eq!(files, journals);
    world.engine.close(None).unwrap();
}

/// With every card of the message forgotten nothing of it goes to a model or an embedder, from
/// no job at all: neither from those that read messages nor from those that read cards.
#[test]
fn a_message_without_cards_goes_to_no_model_from_any_job() {
    let marker = "Mandelspeicher";
    for forgotten in [false, true] {
        let mut world = world(marker, false);
        let cards = rows(world.root(), "agent").into_iter().filter(|row| {
            row.status == "active" && (row.text.contains(marker) || row.text.contains("number"))
        });
        let cards: Vec<_> = cards.map(|row| row.id).collect();
        assert!(cards.len() > 2, "{cards:?}");
        for id in cards.iter().filter(|_| forgotten) {
            world.forget_card(id);
        }
        let embedded = Arc::new(Mutex::new(0));
        let handed = embedded.clone();
        let _hook = EmbedHook::on(marker, move |_, _| *handed.lock().unwrap() += 1);
        for spec in crate::jobs::catalog() {
            world.restart();
            world.prompts();
            *embedded.lock().unwrap() = 0;
            let run = world.run_when_due(spec.name);
            let prompts = world.prompts();
            let used =
                prompts.iter().any(|text| text.contains(marker)) || *embedded.lock().unwrap() > 0;
            if forgotten {
                assert!(!used, "{}: {run:?}", spec.name);
            } else if meets(spec.name) == Meets::Provider {
                assert!(used, "{}: {run:?}", spec.name);
            }
        }
        world.engine.close(None).unwrap();
    }
}

/// Every journal still has the message: without the tombstone it is back.
#[test]
fn a_forgotten_message_is_hidden_and_not_removed() {
    let marker = "Pflaumenspeicher";
    let world = world(marker, true);
    let root = world.root();
    assert!(!world.block().contains(marker));
    for kind in [
        RecordKind::Turns,
        RecordKind::Candidates,
        RecordKind::Reactions,
        RecordKind::Behavior,
    ] {
        let rows = lines(&journal(root, kind.file_name()));
        let marked = rows.iter().any(|row| row.to_string().contains(marker));
        assert!(marked, "{kind:?}");
    }
    let registry = TombstoneRegistry::new(&root.join("db"), "agent").unwrap();
    fs::remove_file(registry.path()).unwrap();
    assert!(world.block().contains(marker));
    world.engine.close(None).unwrap();
}

/// What the jobs publish, by path.
fn published(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut open: Vec<_> = ["_neo", "_proactive", "_reflection"]
        .iter()
        .map(|name| root.join("db").join(name))
        .collect();
    while let Some(dir) = open.pop() {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                open.push(path);
            } else if path.extension().is_none_or(|end| end != "lock") {
                files.insert(path.clone(), fs::read(path).unwrap());
            }
        }
    }
    files
}

/// The deletion, taken back until the returned act makes it again. The store must not know of it either, or it
/// would miss the record and stay closed.
fn taken_back(world: &World) -> Act {
    fs::remove_file(world.root().join("db/control/deletions.json")).unwrap();
    let registry = TombstoneRegistry::new(&world.root().join("db"), "agent").unwrap();
    let path = registry.path().to_owned();
    let record = fs::read(&path).unwrap();
    fs::remove_file(&path).unwrap();
    Box::new(move || fs::write(path, record).unwrap())
}

/// A message that is forgotten while a model or an embedder works on it: the result is thrown
/// away. What the provider has got by then cannot be taken back.
#[test]
fn what_is_forgotten_during_the_work_is_not_published() {
    let marker = "Birnenspeicher";
    for spec in crate::jobs::catalog() {
        // The drain has tests of its own (`embedding_drain_tests.rs`).
        if meets(spec.name) != Meets::Provider || spec.name == JobName::EmbeddingDrain {
            continue;
        }
        for forgotten in [false, true] {
            let world = world(marker, true);
            let forget = taken_back(&world);
            let root = world.root().to_owned();
            let before: Arc<Mutex<Option<BTreeMap<_, _>>>> = Arc::default();
            let kept = before.clone();
            let act: Act = Box::new(move || {
                *kept.lock().unwrap() = Some(published(&root));
                if forgotten {
                    forget();
                }
            });
            let act = Mutex::new(Some(act));
            let _hook = if spec.name == JobName::ProactiveCheck {
                Some(EmbedHook::on(marker, move |_, _| {
                    let act = act.lock().unwrap().take();
                    if let Some(act) = act {
                        act();
                    }
                }))
            } else {
                *world.meanwhile.lock().unwrap() = act.into_inner().unwrap();
                None
            };
            let run = world.run_when_due(spec.name);
            let before = before.lock().unwrap().take().unwrap();
            let after = published(world.root());
            if matches!(
                spec.name,
                JobName::EpisodesRebuild | JobName::PostTurnRefine
            ) {
                // The episode is told once more, without the message.
                let prompts = world.prompts.lock().unwrap().clone();
                assert!(prompts[0].contains(marker));
                assert_eq!(prompts.len(), 1 + usize::from(forgotten), "{run:?}");
                assert!(prompts[1..].iter().all(|text| !text.contains(marker)));
                assert_ne!(before, after);
                let told = world.episodes();
                assert_eq!(told.len(), 1);
                assert_eq!(told[0]["summary"].to_string().contains(marker), !forgotten);
                assert_eq!(told[0].to_string().contains(marker), !forgotten);
            } else {
                assert_eq!(before == after, forgotten, "{}: {run:?}", spec.name);
            }
            world.engine.close(None).unwrap();
        }
    }
}

/// The prelude asks an embedder for the query, and once more for the deletions after that.
#[test]
fn what_is_forgotten_while_the_query_is_embedded_is_not_in_the_block() {
    let marker = "Kirschspeicher";
    let query = "Welche Farbe hat der Kirschspeicher";
    let world = world(marker, true);
    let forget = Mutex::new(Some(taken_back(&world)));
    assert!(world.ask(query).contains(marker));
    let _hook = EmbedHook::on(query, move |_, _| {
        if let Some(forget) = forget.lock().unwrap().take() {
            forget();
        }
    });
    assert!(!world.ask(query).contains(marker));
    world.engine.close(None).unwrap();
}

impl World {
    /// What a reader of the episodes gets.
    fn read_episodes(&self) -> Vec<String> {
        let caller = user_turn_value(self.root(), "owner-a", "reader");
        let context = crate::context::RequestContext::build(
            &serde_json::from_value(caller["principal"].clone()).unwrap(),
            &serde_json::from_value(caller["agent"].clone()).unwrap(),
            self.host.as_ref(),
        )
        .unwrap();
        let base = self.root().join("db");
        let forgotten = crate::neo::sources::Forgotten::read(&base, "agent").unwrap();
        let reader = crate::neo::merged::MetadataReader::open(
            &base.join("_neo"),
            &context.workspace_key,
            forgotten,
        )
        .unwrap();
        let rows = reader.read_metadata(RecordKind::Episodes, 50, &context);
        rows.unwrap()
            .iter()
            .map(crate::text::json::write_json)
            .collect()
    }
    fn prompts(&self) -> Vec<String> {
        std::mem::take(&mut *self.prompts.lock().unwrap())
    }
    /// The journal without the turns for which `gone` holds, as retention leaves it.
    fn archive(&self, gone: impl Fn(&Value) -> bool) {
        let path = journal(self.root(), "turn-journal.jsonl");
        let left = lines(&path).into_iter().filter(|row| !gone(row));
        let left: String = left.map(|row| format!("{row}\n")).collect();
        fs::write(path, left).unwrap();
    }
}

/// An episode that was told before the deletion is hidden at once. The rebuild tells it anew
/// from the messages that are left, however old it is, and leaves the others of its age alone.
#[test]
fn a_stored_episode_is_hidden_and_then_told_without_the_message() {
    stored_episode("Traubenspeicher", true);
}

/// A tombstone of an earlier version names no turn. A reader of the episodes cannot know, but
/// the rebuild sees the messages.
#[test]
fn the_rebuild_knows_a_forgotten_message_that_is_not_named() {
    stored_episode("Melonenspeicher", false);
}

fn stored_episode(marker: Marker, named: bool) {
    let world = world(marker, false);
    world.run_when_due(JobName::PostTurnRefine);
    let told = world.episodes();
    assert_eq!(told.len(), 1);
    assert!(told[0]["summary"].to_string().contains(marker));
    assert!(world.read_episodes()[0].contains(marker));
    let old = 40 * 24 * HOUR;
    world.host.set_now_ms(world.host.now_ms() + old);
    world.prompts();
    assert_eq!(
        world.run(JobName::EpisodesRebuild).counts["rebuilt"].as_u64(),
        Some(0)
    );
    world.forget();
    if !named {
        let registry = TombstoneRegistry::new(&world.root().join("db"), "agent").unwrap();
        let old = lines(registry.path()).into_iter().map(|mut row| {
            row["refs"] = json!({});
            row["contentFingerprint"] = json!(crate::store::tombstone::content_fingerprint(
                &message(marker)
            ));
            format!("{row}\n")
        });
        let old: String = old.collect();
        fs::write(registry.path(), old).unwrap();
    }
    assert_eq!(world.read_episodes().is_empty(), named);
    assert_eq!(
        world.run(JobName::EpisodesRebuild).counts["rebuilt"].as_u64(),
        Some(1)
    );
    let prompts = world.prompts();
    assert_eq!(prompts.len(), 1);
    assert!(!prompts[0].contains(marker) && prompts[0].contains("Etiketten"));
    let anew = world.episodes();
    assert_eq!(anew.len(), 1);
    assert!(!anew[0].to_string().contains(marker), "{}", anew[0]);
    assert_eq!(anew[0]["memoryIds"].as_array().unwrap().len(), 3);
    assert_eq!(world.read_episodes().len(), 1);
    assert_eq!(
        world.run(JobName::EpisodesRebuild).counts["rebuilt"].as_u64(),
        Some(0)
    );
    // Hidden, not removed: the first telling is still a line of the journal.
    let every = lines(&journal(world.root(), "episodes.jsonl"));
    assert!(every.iter().any(|row| row.to_string().contains(marker)));
    world.engine.close(None).unwrap();
}

/// With no message left the episode is withdrawn: none of its old text comes along, also when
/// the other messages are only missing. Later turns begin an episode of their own.
#[test]
fn an_episode_without_a_message_left_is_withdrawn() {
    let marker = "Beerenspeicher";
    let world = world(marker, false);
    world.run_when_due(JobName::PostTurnRefine);
    let first = world.episodes().remove(0);
    world.forget();
    world.archive(|row| !row["content"].to_string().contains(marker));
    world.prompts();
    assert_eq!(
        world.run(JobName::EpisodesRebuild).counts["rebuilt"].as_u64(),
        Some(1)
    );
    assert!(world.prompts().is_empty());
    let left = world.episodes().remove(0);
    assert_eq!(left["id"], first["id"]);
    assert_eq!((&left["summary"], &left["title"]), (&json!(""), &json!("")));
    assert_eq!(left["memoryIds"], json!([]));
    assert_eq!(left["status"], "tombstoned");
    for text in [marker, "Archiv", "Gespräch"] {
        assert!(!left.to_string().contains(text), "{left}");
    }
    assert_eq!(
        world.run(JobName::EpisodesRebuild).counts["rebuilt"].as_u64(),
        Some(0)
    );
    let next = [
        ("user", "Das Archiv zieht im Sommer um.".to_owned()),
        ("assistant", "Dann plane ich den Umzug.".to_owned()),
    ];
    world.put_off("run-next", &next);
    let run = world.run(JobName::PostTurnRefine);
    assert_eq!(run.counts["processed"].as_u64(), Some(1), "{run:?}");
    let episodes = world.episodes();
    assert_eq!(episodes.len(), 2);
    let new = episodes
        .iter()
        .find(|row| row["id"] != first["id"])
        .unwrap();
    assert_eq!(new["memoryIds"].as_array().unwrap().len(), 2);
    world.engine.close(None).unwrap();
}

/// The session goes on after an episode, a message of it is forgotten, and the state of the session
/// is lost. The other messages of that hidden episode count as told all the same, before and after
/// it is told anew: when its run comes again, the episodes stay as they are with the state.
#[test]
fn a_hidden_episode_still_says_what_was_told_when_the_session_state_is_lost() {
    let marker = "Kirschpflaumenspeicher";
    for (lost, rebuilt) in [(false, false), (true, false), (false, true), (true, true)] {
        let case = format!("lost={lost} rebuilt={rebuilt}");
        let world = world(marker, false);
        world.run_when_due(JobName::PostTurnRefine);
        world.host.set_now_ms(world.host.now_ms() + 24 * HOUR);
        let next = [
            ("user", "Das Archiv zieht im Sommer um.".to_owned()),
            ("assistant", "Dann plane ich den Umzug.".to_owned()),
        ];
        world.put_off("run-next", &next);
        world.run(JobName::PostTurnRefine);
        assert_eq!(world.episodes().len(), 2, "{case}: the first is closed");
        world.forget();
        assert_eq!(world.read_episodes().len(), 1, "{case}: hidden");
        if rebuilt {
            world.run(JobName::EpisodesRebuild);
            assert_eq!(world.read_episodes().len(), 2, "{case}: told anew");
        }
        let path = journal(world.root(), "episodes.jsonl");
        if lost {
            let mut gone = 0;
            for entry in fs::read_dir(path.parent().unwrap()).unwrap().flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with("native-hook-state-") {
                    fs::remove_file(entry.path()).unwrap();
                    gone += 1;
                }
            }
            assert_eq!(gone, 1, "{case}");
        }
        let before = lines(&path);
        world.put_off(RUNS[0], &conversation(marker)[..4]);
        let run = world.run(JobName::PostTurnRefine);
        assert_eq!(run.counts["processed"].as_u64(), Some(1), "{case}: {run:?}");
        assert_eq!(lines(&path), before, "{case}");
        world.engine.close(None).unwrap();
    }
}

/// An open episode keeps the beginning of each message in the state of its session. The next
/// turn goes on without the forgotten one, for the provider and in that state.
#[test]
fn an_open_episode_goes_on_without_the_message() {
    let marker = "Nussspeicher";
    let world = world(marker, false);
    world.run_when_due(JobName::PostTurnRefine);
    let state = || {
        let dir = journal(world.root(), "episodes.jsonl");
        let mut files = fs::read_dir(dir.parent().unwrap()).unwrap().flatten();
        let state = files
            .find(|file| {
                let name = file.file_name();
                name.to_string_lossy().starts_with("native-hook-state-")
            })
            .unwrap();
        fs::read_to_string(state.path()).unwrap()
    };
    assert!(state().contains(marker));
    world.forget();
    world.prompts();
    let next = [
        ("user", "Das Archiv zieht im Sommer um.".to_owned()),
        ("assistant", "Dann plane ich den Umzug.".to_owned()),
    ];
    world.put_off("run-next", &next);
    let run = world.run(JobName::PostTurnRefine);
    assert_eq!(run.counts["processed"].as_u64(), Some(1), "{run:?}");
    let prompts = world.prompts();
    assert!(!prompts.is_empty());
    assert!(prompts.iter().all(|text| !text.contains(marker)));
    assert!(prompts
        .iter()
        .any(|text| text.contains("Umzug") && text.contains("Etiketten")));
    assert!(!state().contains(marker));
    let episodes = world.episodes();
    assert_eq!(episodes.len(), 1);
    assert_eq!(episodes[0]["memoryIds"].as_array().unwrap().len(), 5);
    assert!(!episodes[0].to_string().contains(marker));
    world.engine.close(None).unwrap();
}

/// An episode of the Node plugin can name turns that nobody knows. Then its time decides, and
/// only an episode from the time of the forgotten message is told anew.
#[test]
fn an_episode_with_unknown_turns_is_found_by_its_time() {
    let marker = "Vogelkirschspeicher";
    let world = world(marker, false);
    world.run_when_due(JobName::PostTurnRefine);
    let path = journal(world.root(), "episodes.jsonl");
    let mut then = lines(&path).pop().unwrap();
    then["memoryIds"] = json!(["legacy-unresolved"]);
    let mut other = then.clone();
    other["id"] = json!("another-day");
    for key in ["startTime", "endTime"] {
        other[key] = json!("2026-01-02T10:00:00.000Z");
    }
    fs::write(&path, format!("{then}\n{other}\n")).unwrap();
    world.forget();
    let old = 40 * 24 * HOUR;
    world.host.set_now_ms(world.host.now_ms() + old);
    world.prompts();
    assert_eq!(
        world.run(JobName::EpisodesRebuild).counts["rebuilt"].as_u64(),
        Some(1)
    );
    assert!(world.prompts().iter().all(|text| !text.contains(marker)));
    let episodes = world.episodes();
    let named = |id: &Value| episodes.iter().find(|row| row["id"] == *id).unwrap();
    assert!(!named(&then["id"]).to_string().contains(marker));
    assert_eq!(named(&other["id"]), &other);
    world.engine.close(None).unwrap();
}

/// The state of a person's sessions is one file. Any next episode takes the message out of it,
/// also when the session it was said in does not go on.
#[test]
fn an_episode_in_another_session_cleans_the_state_too() {
    let marker = "Kastanienspeicher";
    let world = world(marker, false);
    world.run_when_due(JobName::PostTurnRefine);
    world.forget();
    let dir = journal(world.root(), "episodes.jsonl");
    let states = || {
        let files = fs::read_dir(dir.parent().unwrap()).unwrap().flatten();
        let states = files.filter(|file| {
            let name = file.file_name();
            name.to_string_lossy().starts_with("native-hook-state-")
        });
        states
            .map(|file| fs::read_to_string(file.path()).unwrap())
            .collect::<Vec<_>>()
    };
    assert!(states()[0].contains(marker));
    let next = [
        ("user", "Das Archiv zieht im Sommer um.".to_owned()),
        ("assistant", "Dann plane ich den Umzug.".to_owned()),
    ];
    let mut turn = serde_json::to_value(turn_of(world.root(), "run-next", &next)).unwrap();
    turn["sessionKey"] = json!("agent:agent:somewhere-else");
    world.put_off_turn(&serde_json::from_value(turn).unwrap(), &Value::Null);
    let run = world.run(JobName::PostTurnRefine);
    assert_eq!(run.counts["processed"].as_u64(), Some(1), "{run:?}");
    assert_eq!(states().len(), 1);
    assert!(!states()[0].contains(marker) && states()[0].contains("Etiketten"));
    world.engine.close(None).unwrap();
}

/// A turn can make two episodes. The message of the second one is forgotten while the provider
/// tells the first: it is never handed out.
#[test]
fn a_message_that_is_forgotten_before_its_episode_is_told_is_not_handed_out() {
    let marker = "Haselspeicher";
    let world = world(marker, true);
    let forget = taken_back(&world);
    *world.meanwhile.lock().unwrap() = Some(forget);
    world.without_episodes();
    let turn = turn_of(world.root(), RUNS[0], &conversation(marker)[..4]);
    let at = world.host.now_ms();
    let times = [at - 3 * HOUR, at - 3 * HOUR + 1, at - 1, at];
    // The messages are in the journal already, with the time of their capture.
    let path = journal(world.root(), "turn-journal.jsonl");
    let mut rows = lines(&path);
    for (row, time) in rows.iter_mut().zip(times) {
        let time = chrono::DateTime::from_timestamp_millis(time).unwrap();
        row["createdAt"] = json!(time.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
    }
    assert!(rows[2].to_string().contains(marker));
    let rows: String = rows.iter().map(|row| format!("{row}\n")).collect();
    fs::write(&path, rows).unwrap();
    world.put_off_turn(&turn, &Value::Null);
    world.prompts();
    let run = world.run(JobName::PostTurnRefine);
    assert_eq!(run.counts["processed"].as_u64(), Some(1), "{run:?}");
    let prompts = world.prompts();
    assert!(!prompts.is_empty());
    assert!(prompts.iter().all(|text| !text.contains(marker)));
    assert_eq!(world.episodes().len(), 2);
    assert!(world
        .episodes()
        .iter()
        .all(|row| !row.to_string().contains(marker)));
    world.engine.close(None).unwrap();
}

/// A card that was forgotten with the Node plugin, before a change to this engine: its tombstone
/// names no message. If the card had the whole message the readers here leave it out at once. If
/// it had a piece they cannot know, until the engine has looked for the message.
#[test]
fn a_card_forgotten_with_the_node_plugin_counts_if_it_had_the_whole_message() {
    let script = r#"
import {createRequire} from 'node:module';import path from 'node:path';import {pathToFileURL} from 'node:url';
let root;try{root=path.dirname(createRequire(path.join(process.cwd(),'package.json')).resolve('@cyb3rb1ade/plur1bus-memory/package.json'));}
catch{throw new Error('run pnpm test:prep (the engine package is not installed)');}
const api=await import(pathToFileURL(path.join(root,'lib/tombstone.js')));
const [base,text,what]=process.argv.slice(1);const card=JSON.parse(text);
if(what==='forget'){const stone=api.buildTombstone({card,agentId:'agent',actor:'person'});
api.appendTombstoneToRegistry(base,'agent',{...stone,status:'attempted'});
api.appendTombstoneToRegistry(base,'agent',stone);}
const rows=api.readTombstonesFromRegistry(base,'agent').filter((row)=>row.status==='committed');
const {scope,ownerUserId,workspaceKey:workspaceIdentity}=card;
const ask={agentId:'agent',text:card.text,scope,ownerUserId,workspaceIdentity};
const [blocking,known]=[api.findBlockingTombstoneForCapture(base,ask),api.findTombstoneByOriginId(base,'agent',card.id)];
console.log(JSON.stringify([rows.length,blocking?.tombstoneId,known?.tombstoneId]));
"#;
    let marker = "Zwetschgenspeicher";
    for whole in [true, false] {
        let world = world(marker, false);
        assert!(world.block().contains(marker));
        let all = message(marker);
        let card = card(world.root(), "owner-a", |row| {
            row.text.contains(marker) && (row.text == all) == whole
        });
        let core = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/core");
        let plugin = |what: &str| {
            let output = std::process::Command::new("node")
                .args(["--input-type=module", "-e", script])
                .arg(world.root().join("db"))
                .arg(serde_json::to_string(&card).unwrap())
                .arg(what)
                .current_dir(&core)
                .output()
                .unwrap();
            let error = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "{error}");
            serde_json::from_slice::<Value>(&output.stdout).unwrap()
        };
        let before = plugin("forget");
        assert_eq!(before[0], 1);
        assert_eq!(before[1], before[2]);
        assert_eq!(world.block().contains(marker), !whole);
        world.engine.close(None).unwrap();
        // The engine looks for the message after its start, and the plugin sees no difference.
        let engine = started(&world.host, &world.completion);
        engine_capture::ProcessCapture::open(&engine, &world.root().join("db")).unwrap();
        recovery_settled(&engine);
        let registry = TombstoneRegistry::new(&world.root().join("db"), "agent").unwrap();
        assert_eq!(lines(registry.path()).len(), 3);
        assert!(!world.block().contains(marker));
        assert_eq!(plugin("look"), before);
        engine.close(None).unwrap();
    }
}

/// A person says the same thing again, in the same session. Every message is there, and the
/// prelude has the sentence as often as if it had been said once.
#[test]
fn what_is_repeated_does_not_fill_the_prelude() {
    const WISH: &str = "Mach das bitte immer so mit den Paketen.";
    let blocks = [1, 4].map(|times| {
        let world = world("Mirabellenspeicher", false);
        for n in 0..times {
            let run = format!("wish-{n}");
            let turn = say(world.root(), "owner-a", &run, &[("user", WISH)]);
            let time = crate::neo::turn_batch::MessageMetadata {
                timestamp_ms: Some(world.host.now_ms() - HOUR + n),
                ..Default::default()
            };
            let handle = world
                .engine
                .capture_host_turn(turn, options(), Some(vec![time]));
            done(&handle.unwrap());
        }
        let said = lines(&journal(world.root(), "turn-journal.jsonl"));
        let said = said.iter().filter(|row| row["content"] == WISH).count();
        assert_eq!(said as i64, times);
        let block = world.ask("Soll ich das mit den Paketen immer so machen?");
        world.engine.close(None).unwrap();
        block.matches(WISH).count()
    });
    assert!(blocks[0] > 0);
    assert_eq!(blocks[0], blocks[1]);
}

#[path = "engine_forget_dreams_tests.rs"]
mod dreams;

#[path = "engine_copied_store_tests.rs"]
mod copied;
