//! What orders the cards a recall found, through the real process: what the question names (Ü46).

use super::*;
use crate::embedding::{EmbedError, EmbeddingProvider, VectorSpaceIdentity};

/// 2026-01-12T10:00:00Z, the day before the clock of the fixture.
const MORNING: i64 = 1_768_212_000_000;
const DAY: i64 = 86_400_000;

fn all_off() -> Value {
    json!({"scopeDisambiguation":{"enabled":false}})
}

fn id(number: usize) -> String {
    format!("00000000-0000-4000-8000-{number:012}")
}

/// A card and how far it is from every question: the flat embedder puts all questions in one place. No two of them
/// were written on one day.
fn card(number: usize, text: &str, away: f32) -> MemoryRow {
    let mut row = adopt_tests::row(vec![1.0, away]);
    row.id = id(number);
    row.text = text.into();
    row.origin = "dm".into();
    row.memory_strength = 1.into();
    said_at(row, MORNING - number as i64 * DAY)
}

fn said_at(mut row: MemoryRow, at: i64) -> MemoryRow {
    row.created_at = at.into();
    row
}

/// The numbers of the shown cards, from the first to the last.
fn numbers(block: &str) -> Vec<usize> {
    block
        .split(" id=\"00000000-0000-4000-8000-")
        .skip(1)
        .map(|rest| rest[..12].parse().unwrap())
        .collect()
}

/// An agent with these cards.
struct Agent {
    scratch: tempfile::TempDir,
    engine: ProcessEngine,
}

impl Agent {
    fn new(recall: &Value, cards: &[MemoryRow]) -> Self {
        Self::configured(&json!({"recall":recall}), cards)
    }

    fn configured(config: &Value, cards: &[MemoryRow]) -> Self {
        let scratch =
            tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let host = host_with(scratch.path(), config);
        let engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
        let agent = Self { scratch, engine };
        agent.store("current", cards);
        agent
    }

    fn store(&self, namespace: &str, cards: &[MemoryRow]) {
        let identity = self.engine.embedding().identities().remove(0);
        let space = identity.space.unwrap();
        let width = space.dimension.as_u64().unwrap() as usize;
        let path = self.scratch.path().join("db").join(namespace).join("agent");
        let store = Store::create(&path, &space, width).unwrap();
        let mut rows = cards.to_vec();
        for row in &mut rows {
            row.vector.resize(width, 0.0);
        }
        for rows in rows.chunks(5_000) {
            store.upsert(rows).unwrap();
        }
    }

    fn ask(&self, params: &Value) -> Value {
        let answer = recall(&self.engine, params);
        assert_eq!(answer["degraded"], Value::Null, "{answer}");
        answer
    }

    /// The memory block of the answer.
    fn block(&self, question: &str) -> String {
        memories(&self.ask(&params(question, "user")))
    }

    fn shown(&self, question: &str) -> Vec<usize> {
        numbers(&self.block(question))
    }
}

const OLD_SERVER: &str = "Wo steht der alte Server?";

/// The wrong card is a little nearer. The right one names what the question names.
#[test]
fn a_card_that_names_what_the_question_names_stands_first() {
    let cards = [
        card(1, "Der neue Server steht im Keller.", 0.10),
        card(2, "Der alte Server steht im Büro.", 0.15),
        card(3, "Der Drucker steht im Flur.", 0.20),
        card(4, "Den alten Server hat Tom gekauft.", 0.60),
    ];
    let only = |anchors: Value| json!({"scopeDisambiguation":anchors});
    for (recall, expected) in [
        // On without a word, and by 0.06: the fourth card is too far away to be the answer.
        (json!({}), [2, 1, 3, 4]),
        (only(json!({"enabled":true})), [2, 1, 3, 4]),
        (only(json!({"boost":0.01})), [1, 2, 3, 4]),
        (only(json!({"boost":0.25})), [2, 1, 4, 3]),
        (only(json!({"boost":0})), [1, 2, 3, 4]),
        (only(json!({"enabled":false})), [1, 2, 3, 4]),
        (only(json!({"enabled":false,"boost":0.25})), [1, 2, 3, 4]),
    ] {
        assert_eq!(
            Agent::new(&recall, &cards).shown(OLD_SERVER),
            expected,
            "{recall}"
        );
    }
    // The list is cut after that.
    for (enabled, expected) in [(true, 2), (false, 1)] {
        let recall = json!({"maxPromptMemories":1,"scopeDisambiguation":{"enabled":enabled}});
        assert_eq!(Agent::new(&recall, &cards).shown(OLD_SERVER), [expected]);
    }
}

/// The bonus goes to what was found and may be shown. It finds nothing itself.
#[test]
fn a_bonus_brings_no_card_that_was_not_found() {
    let mut foreign = card(3, "Der alte Server steht bei Eva.", 0.0);
    foreign.agent_id = "someone-else".into();
    let mut archived = card(4, "Der alte Server steht im Lager.", 0.0);
    archived.status = "archived".into();
    let cards = [
        card(1, "Der neue Server steht im Keller.", 0.10),
        // 0.86, and with the bonus it would be 0.92.
        card(2, "Den alten Server hat Tom gekauft.", 0.40),
        foreign,
        archived,
    ];
    for recall in [json!({}), all_off()] {
        let config = json!({"autoRecallMinScore":0.9,"recall":recall});
        let agent = Agent::configured(&config, &cards);
        assert_eq!(agent.shown(OLD_SERVER), [1], "{recall}");
    }
}

/// Byte for byte, whatever the question names, as long as no card has it alone.
#[test]
fn with_nothing_to_order_the_answer_is_the_same_with_and_without_the_switches() {
    let cards = [
        card(1, "Der neue Server steht im Keller.", 0.10),
        card(2, "Eva hat am 3. Mai Geburtstag. 🎂", 0.15),
        card(3, "The billing-api listens on port 8443.", 0.20),
    ];
    let servers = [
        card(1, "Der neue Server steht im Keller.", 0.10),
        card(2, "Den neuen Server hat Tom gekauft.", 0.15),
    ];
    for (cards, question) in [
        (&cards[..], "Was machen wir morgen?"),
        (&cards, "Wie weit ist Projekt Zebra?"),
        (&cards, OLD_SERVER),
        (&servers, "Was ist mit dem neuen Server?"),
        (&[], OLD_SERVER),
    ] {
        let [on, off] = [json!({}), all_off()].map(|recall| {
            let mut answer = Agent::new(&recall, cards).ask(&params(question, "user"));
            answer.as_object_mut().unwrap().remove("timing").unwrap();
            serde_json::to_string(&answer).unwrap()
        });
        assert_eq!(on, off, "{question}");
    }
}

#[test]
fn the_switches_take_no_other_words() {
    use crate::config::validate;
    for recall in [
        all_off(),
        json!({"scopeDisambiguation":{}}),
        json!({"scopeDisambiguation":{"enabled":true,"boost":0.25}}),
    ] {
        let config = validate(&json!({"recall":recall})).unwrap();
        assert_eq!(serde_json::to_value(config).unwrap()["recall"], recall);
    }
    for recall in [
        json!({"scopeDisambiguation":true}),
        json!({"scopeDisambiguation":{"enabled":"yes"}}),
        json!({"scopeDisambiguation":{"boost":0.26}}),
        json!({"scopeDisambiguation":{"boost":-0.01}}),
        json!({"scopeDisambiguation":{"bost":0.1}}),
    ] {
        assert!(validate(&json!({"recall":recall})).is_err(), "{recall}");
    }
}

/// Two texts are as near as the groups of three letters they share: enough to mistake one server for the other.
struct Letters(VectorSpaceIdentity);

impl EmbeddingProvider for Letters {
    fn identity(&self) -> &VectorSpaceIdentity {
        &self.0
    }

    fn embed(
        &self,
        texts: &[String],
        _: EmbedKind,
        _: &Cancel,
    ) -> Result<Vec<Vec<f32>>, EmbedError> {
        let width = self.0.dimension.as_u64().unwrap() as usize;
        Ok(texts.iter().map(|text| letters(text, width)).collect())
    }
}

fn letters(text: &str, width: usize) -> Vec<f32> {
    let mut vector = vec![0.0_f32; width];
    let text = text.to_lowercase();
    for word in text.split(|c: char| !c.is_alphanumeric()) {
        let word = format!(" {word} ").chars().collect::<Vec<_>>();
        for part in word.windows(3) {
            let hash = part.iter().fold(7_u32, |hash, letter| {
                hash.wrapping_mul(31).wrapping_add(u32::from(*letter))
            });
            vector[hash as usize % width] += 1.0;
        }
    }
    let length = vector.iter().map(|value| value * value).sum::<f32>().sqrt();
    vector.iter().map(|value| value / length.max(1.0)).collect()
}

/// An agent whose cards stand where the embedder puts them: this one, or the real model out of `models`.
fn embedded(recall: &Value, texts: &[String], models: Option<&Path>) -> Agent {
    let mut config = json!({"recall":recall,"reranker":{"enabled":false}});
    if let Some(models) = models {
        config["embedding"] = json!({"provider":"local-transformers",
            "local":{"model":"intfloat/multilingual-e5-small","dimensions":384,"cacheDir":models}});
    }
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let host = host_with(scratch.path(), &config);
    let seam = models.is_none().then_some(Seam::FlatEmbedder);
    let mut engine = ProcessEngine::new(host, seam).unwrap();
    let identity = engine.embedding().identities().remove(0);
    if models.is_none() {
        let letters = Letters(identity.space.clone().unwrap());
        let options = ServiceOptions::default();
        let service = Service::new(Box::new(letters), None, identity.clone(), None, options);
        engine.embedding = Arc::new(service.unwrap());
    }
    let vectors = engine
        .embedding()
        .embed(texts, EmbedKind::Passage, &identity, &Cancel::never())
        .unwrap();
    let rows = texts
        .iter()
        .zip(vectors)
        .enumerate()
        .map(|(at, (text, vector))| {
            let mut row = card(at + 1, text, 0.0);
            row.vector = vector;
            row
        })
        .collect::<Vec<_>>();
    let agent = Agent { scratch, engine };
    agent.store("current", &rows);
    agent
}

/// Every question of the set with the place of the card that answers it, without the bonus and with it.
fn places(models: Option<&Path>) -> Vec<(String, usize, usize)> {
    let set: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/engine-parity/corpus/recall-order/corpus.json"
    )))
    .unwrap();
    let cards = set["cards"].as_array().unwrap();
    let texts = cards
        .iter()
        .map(|card| card["text"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    let [before, after] = [false, true].map(|enabled| {
        embedded(
            &json!({"maxPromptMemories":cards.len(),"memoriesMaxChars":60_000,
                "scopeDisambiguation":{"enabled":enabled}}),
            &texts,
            models,
        )
    });
    let questions = set["questions"].as_array().unwrap().iter();
    questions
        .map(|question| {
            let answer = cards.iter().position(|card| card["id"] == question["card"]);
            let answer = answer.unwrap() + 1;
            let text = question["text"].as_str().unwrap();
            let mut request = params(text, "user");
            request["query"]["budget"] = json!({"softMs":30_000,"hardMs":60_000,"capChars":65_536});
            let [before, after] = [&before, &after].map(|agent| {
                let shown = numbers(&memories(&agent.ask(&request)));
                shown.iter().position(|number| *number == answer).unwrap() + 1
            });
            (text.to_owned(), before, after)
        })
        .collect()
}

#[allow(clippy::print_stdout, reason = "the comparison is the output")]
fn report(name: &str, places: &[(String, usize, usize)]) {
    for (question, before, after) in places {
        println!("{name}: {before} -> {after}  {question}");
    }
    let count = places.len() as f64;
    let first = |place: &dyn Fn(&(String, usize, usize)) -> usize| {
        let first = places.iter().filter(|row| place(row) == 1).count();
        let mean = places.iter().map(|row| 1. / place(row) as f64).sum::<f64>() / count;
        format!("{first} of {count} first, mean reciprocal rank {mean:.3}")
    };
    println!("{name} before: {}", first(&|row| row.1));
    println!("{name} after: {}", first(&|row| row.2));
}

/// The set also holds questions whose answer does not say the name.
#[test]
fn the_right_card_rises_where_the_question_names_it() {
    let places = places(None);
    report("letters", &places);
    let worse = places
        .iter()
        .filter(|(_, before, after)| after > before)
        .map(|(question, ..)| question.as_str())
        .collect::<Vec<_>>();
    assert_eq!(worse, [""; 0]);
}

#[cfg(feature = "real-models")]
#[test]
#[ignore = "needs the fixed E5 model and the verified ONNX Runtime"]
fn the_right_card_rises_with_the_real_model() {
    let models = std::path::PathBuf::from(std::env::var_os("PLUR1BUS_MODELS_CACHE").unwrap());
    let runtime = std::path::PathBuf::from(std::env::var_os("ORT_DYLIB_PATH").unwrap());
    crate::embedding::local_ort::initialize_runtime(&runtime).unwrap();
    report("e5", &places(Some(&models)));
}

/// `cargo test --release -p plur1bus-engine --features testkit --lib -- --ignored --nocapture recall_order_cost`
#[test]
#[ignore = "measurement"]
#[allow(clippy::print_stderr, reason = "the measurement is the output")]
fn recall_order_cost() {
    use std::time::Instant;
    let names = [
        "Der alte Server",
        "Der neue Server",
        "Projekt Atlas",
        "Project Phoenix",
        "Eva",
        "Tom",
        "esx1",
        "billing-api",
        "Das rote Auto",
        "Die Heizung im Keller",
    ];
    let texts = (0..10_000)
        .map(|at| {
            let name = names[at % names.len()];
            let of = |step: usize| at / step % 97;
            format!(
                "{name} braucht am {}. eine Freigabe für Raum {}. Notiz {}: {}",
                of(7) % 28 + 1,
                of(3),
                of(11),
                "Wir haben das im Team besprochen und später noch einmal geprüft. ".repeat(4)
            )
        })
        .collect::<Vec<_>>();
    let question = "Was braucht der alte Server, und in welchem Raum steht er?";
    let mut times = [all_off(), json!({})].map(|recall| {
        let agent = embedded(&recall, &texts, None);
        for _ in 0..5 {
            agent.block(question);
        }
        (agent, Vec::new())
    });
    for _ in 0..60 {
        for (agent, times) in &mut times {
            let started = Instant::now();
            agent.block(question);
            times.push(started.elapsed());
        }
    }
    for (name, (_, times)) in ["off", "on"].into_iter().zip(&mut times) {
        times.sort();
        let at = |part: usize| times[times.len() * part / 100];
        eprintln!(
            "recall at {} cards, {name}: median {:?}, p90 {:?}",
            texts.len(),
            at(50),
            at(90)
        );
    }
}
