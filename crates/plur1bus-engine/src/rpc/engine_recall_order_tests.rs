//! What orders the cards a recall found, through the real process: what the question names (Ü46), the conversation a
//! card belongs to and the card it replaced (Ü48, Ü70), and what a reranker reads of a long card (Ü47).

use super::*;
use crate::embedding::{EmbedError, EmbeddingProvider, RerankError, Reranker, VectorSpaceIdentity};

/// 2026-01-12T10:00:00Z, the day before the clock of the fixture.
const MORNING: i64 = 1_768_212_000_000;
const MINUTE: i64 = 60_000;
const DAY: i64 = 86_400_000;

fn all_off() -> Value {
    json!({"scopeDisambiguation":{"enabled":false},"chronologicalGrouping":false,
        "relativeFreshness":false})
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

/// Which cards are shown is decided by relevance. How they stand is decided after that.
#[test]
fn cards_of_one_conversation_are_shown_in_their_order() {
    let question = "Wie kommen wir hin?";
    let cards = [
        said_at(
            card(1, "Dann nehmen wir den Zug um neun.", 0.10),
            MORNING + 50 * MINUTE,
        ),
        card(2, "Die Pflanzen brauchen mehr Wasser.", 0.15),
        said_at(
            card(3, "Wir fahren am Samstag nach Leipzig.", 0.20),
            MORNING,
        ),
        said_at(
            card(4, "Mit dem Auto dauert es zu lange.", 0.25),
            MORNING + 20 * MINUTE,
        ),
    ];
    let off = json!({"chronologicalGrouping":false});
    let by_relevance = Agent::new(&off, &cards).block(question);
    assert_eq!(numbers(&by_relevance), [1, 2, 3, 4]);
    let by_time = Agent::new(&json!({}), &cards).block(question);
    assert_eq!(numbers(&by_time), [3, 4, 1, 2]);
    // The same lines word for word, and one more that says how they stand.
    let sorted = |block: &str| {
        let mut lines = block.lines().map(str::to_owned).collect::<Vec<_>>();
        lines.sort();
        lines
    };
    let (notes, rest): (Vec<_>, Vec<_>) = sorted(&by_time)
        .into_iter()
        .partition(|line| line.starts_with("RECORD ORDER: "));
    assert_eq!(notes.len(), 1, "{by_time}");
    assert_eq!(rest, sorted(&by_relevance));

    for (most, expected) in [(2, vec![1, 2]), (3, vec![3, 1, 2])] {
        let agent = Agent::new(&json!({"maxPromptMemories":most}), &cards);
        assert_eq!(agent.shown(question), expected);
    }
    // The host cuts what is too long from the end, so there the best card has to stay in front.
    let agent = Agent::new(&json!({"globalInjectMaxChars":900}), &cards);
    let answer = agent.ask(&params(question, "user"));
    assert_eq!(answer["deferrals"][0]["block"], "memories", "{answer}");
    assert_eq!(memories(&answer), by_relevance);
}

/// Both versions are only shown where an old namespace still has the first one.
#[test]
fn a_card_says_which_one_it_replaced() {
    let question = "Wann ist der Termin?";
    let mut new = card(1, "Der Termin ist am Freitag um vier.", 0.10);
    new.previous_version = id(2);
    let old = card(2, "Der Termin wäre am Dienstag gewesen.", 0.20);
    // Later than both, and it replaced nothing.
    let other = said_at(
        card(3, "Das Auto braucht neue Bremsen.", 0.30),
        MORNING + 90 * MINUTE,
    );
    let marks = |recall: Value| {
        let agent = Agent::configured(
            &json!({"namespaces":{"activeWriteNamespace":"current",
                "legacyReadOnlyNamespaces":["legacy"],"crossNamespaceRecall":true},"recall":recall}),
            &[new.clone(), other.clone()],
        );
        agent.store("legacy", std::slice::from_ref(&old));
        let block = agent.block(question);
        assert_eq!(numbers(&block), [1, 2, 3], "{block}");
        let of = |number: usize| {
            let record = block.split("<memory-record").nth(number).unwrap();
            [("newer-than", id(2)), ("superseded-by", id(1))]
                .map(|(name, other)| record.contains(&format!(" {name}=\"{other}\"")))
        };
        let all = [of(1), of(2), of(3)];
        let told = ["newer-than", "superseded-by"].map(|name| block.matches(name).count());
        (all, told)
    };
    let nothing = [false, false];
    assert_eq!(
        marks(json!({})),
        ([[true, false], [false, true], nothing], [1, 1])
    );
    assert_eq!(
        marks(json!({"relativeFreshness":false})),
        ([nothing; 3], [0, 0])
    );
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

/// Knows an answer when it reads it.
struct Reads(&'static str, Arc<Mutex<Vec<String>>>);

impl Reranker for Reads {
    fn empty_result_is_valid(&self) -> bool {
        false
    }

    fn rerank(
        &self,
        _: &str,
        docs: &[String],
        _: usize,
        _: &Cancel,
    ) -> Result<Vec<RerankHit>, RerankError> {
        *self.1.lock().unwrap() = docs.to_vec();
        let (yes, no): (Vec<_>, Vec<_>) =
            (0..docs.len()).partition(|at| docs[*at].contains(self.0));
        let hit = |(place, at): (usize, usize)| RerankHit {
            index: at.into(),
            score: serde_json::Number::from_f64(0.9 - place as f64 / 100.).unwrap(),
        };
        Ok(yes.into_iter().chain(no).enumerate().map(hit).collect())
    }
}

/// The fifth card answers the question, far behind what its summary says.
#[test]
fn a_reranker_reads_the_sentence_that_answers() {
    let answer = "Der Code für die Garage ist Birnbaum. 🌳";
    let before = "Am Abend haben wir lange über den Umzug gesprochen. ".repeat(50);
    let long = format!("{before}{answer} {}", "Danach gab es Kuchen. ".repeat(80));
    let opening = "Der Umzug kostet Zeit und Geld. ".repeat(100);
    let cards = [
        card(1, "Die Garage steht hinter dem Haus.", 0.10),
        card(2, "Tom parkt vor dem Haus.", 0.15),
        // Among the first three a long card is read as it always was: by its summary.
        card(3, &opening, 0.20),
        card(4, "Der Umzug ist im Mai.", 0.25),
        card(5, &long, 0.30),
    ];
    let mut agent = Agent::new(&json!({}), &cards);
    let read = Arc::new(Mutex::new(Vec::new()));
    let identity = agent.engine.embedding().identities().remove(0);
    let space = identity.space.clone().unwrap();
    let width = space.dimension.as_u64().unwrap() as usize;
    agent.engine.embedding = Arc::new(
        Service::new(
            Seam::FlatEmbedder.embedder(width, &space).unwrap(),
            Some(Box::new(Reads("Birnbaum", read.clone()))),
            identity,
            None,
            ServiceOptions::default(),
        )
        .unwrap(),
    );
    let mut request = params("Wie ist der Code für die Garage?", "user");
    request["options"]["reranker"] = json!("on");
    let block = memories(&agent.ask(&request));
    assert_eq!(numbers(&block), [5, 1, 2, 3, 4], "{block}");
    // What is shown of it begins where it always began.
    assert!(block.contains("Am Abend haben wir lange"), "{block}");
    let read = read.lock().unwrap();
    assert_eq!(read[0], cards[0].text);
    let begins = crate::text::legacy::text_utils::generate_summary(&opening, 150);
    assert!(begins.len() < opening.len() && read[2] == begins);
    assert!(read[4].contains(answer) && long.contains(read[4].trim()));
    assert!(crate::text::js::utf16_len(&read[4]) <= 1_400);
}

#[test]
fn the_switches_take_no_other_words() {
    use crate::config::validate;
    for recall in [
        all_off(),
        json!({"scopeDisambiguation":{}}),
        json!({"scopeDisambiguation":{"enabled":true,"boost":0.25},"chronologicalGrouping":true,
            "relativeFreshness":true}),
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
        json!({"chronologicalGrouping":"on"}),
        json!({"relativeFreshness":1}),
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
