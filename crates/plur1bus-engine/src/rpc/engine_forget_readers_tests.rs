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
    /// Episodes: they come with A3-3.
    Episodes,
    /// Only cards, whose tombstones it asks itself.
    Cards,
}
/// A new job does not build before somebody says how it meets them.
fn meets(job: JobName) -> Meets {
    match job {
        JobName::Afterthought
        | JobName::EmbeddingDrain
        | JobName::LightDream
        | JobName::PersonaEvolve
        | JobName::ProactiveCheck => Meets::Provider,
        JobName::FeedbackReport | JobName::MetaReflect => Meets::Count,
        JobName::EpisodesRebuild | JobName::PostTurnRefine => Meets::Episodes,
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

/// An answer with which each job publishes something.
fn answer(prompt: &str) -> &'static str {
    if prompt.contains("Geschuetzter Kern") {
        "ADD: - Antwortet kurz und nennt zuerst das Ergebnis."
    } else if prompt.contains("untrusted-conversation") {
        r#"{"send":true,"text":"The shelves could use labels as well."}"#
    } else if prompt.contains("JSON-Liste") {
        r#"["The person keeps an archive with many shelves in it."]"#
    } else {
        "Im stillen Garten fällt der Regen auf einen Weg aus blauem Glas."
    }
}

/// The conversation is captured, and with `forgotten` its marked message is gone.
fn world(marker: Marker, forgotten: bool) -> World {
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
        let text = answer(&said.join("\n")).into();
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
    let message = message(marker);
    let said = [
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
    ];
    for (run, said) in ["run-a", "run-b"].into_iter().zip(said.chunks(4)) {
        capture(&engine, say(root, "owner-a", run, said));
    }
    if forgotten {
        // The card is the last piece, which does not have the word: all of the message goes.
        let card = card(root, "owner-a", |row| {
            row.text.contains("number 12") && !row.text.contains(marker)
        });
        call(
            &engine,
            root,
            "owner-a",
            "engine.memory.forget",
            json!({"id":card.id}),
        );
    }
    let mut world = World {
        scratch,
        host,
        engine,
        completion,
        prompts,
        meanwhile,
    };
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
    fn run_when_due(&self, job: JobName) -> JobRun {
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
        if matches!(how, Meets::Episodes | Meets::Cards) {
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

/// The deletion, taken back until the returned act makes it again.
fn taken_back(world: &World) -> Act {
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
            let same = before == published(world.root());
            assert_eq!(same, forgotten, "{}: {run:?}", spec.name);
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
