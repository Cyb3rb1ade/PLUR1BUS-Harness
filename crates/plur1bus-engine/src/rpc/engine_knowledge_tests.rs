//! The `KNOWLEDGE.md` of the agent's owner through the actual job: what it promotes, what a model
//! condenses, what the ledger says when it does not get through, and what is left when the process dies in
//! between.
#![allow(clippy::unwrap_used, reason = "synthetic fixture failures are fatal")]
use super::*;
use crate::{
    capture::row_defaults::schema_defaults,
    context::{harness_user_principal, RequestContext, RouteVocabulary},
    contract::{
        testing::FakeHost, CancelReason, Cancelled, HostError, LlmParams, LlmResult,
        LlmResultUsage, MemoryRow,
    },
    jobs::{
        authority::JobAuthority,
        knowledge_condense::{GOAL, LIMIT, PAUSE_MS},
        knowledge_update::{promote, Promoted},
        llm::CompleteFor,
    },
    neo::capture_journal::CaptureJournal,
    ops::{context::OperationContext, knowledge_promotion::NativePromotion, write::MutationStores},
    recall::{knowledge, tombstone_mask::TombstoneMask},
    rpc::diagnostics::reported,
    store::{lock::Lock, origin_stamp::OriginStamp, Store},
};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

/// 2026-01-13T12:00:00Z, the parity clock.
const NOW: i64 = 1_768_305_600_000;
const MODEL: &str = "fixture/condenser";
const OWNER: &str = "knowledge-owner";
/// So many of these cards are more than the limit.
const MANY: usize = 16;

type Reply = Result<LlmResult, HostError>;

struct Asked {
    model: Option<String>,
    room: u64,
    notes: Vec<String>,
}

struct Fixture {
    root: PathBuf,
    host: Arc<FakeHost>,
    engine: ProcessEngine,
    asked: Arc<Mutex<Vec<Asked>>>,
}

fn scratch() -> tempfile::TempDir {
    tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap()
}

fn alpha() -> AgentId {
    serde_json::from_value(json!("alpha")).unwrap()
}

impl Fixture {
    fn new(root: &Path, reply: impl Fn(&[String]) -> Reply + Send + Sync + 'static) -> Self {
        let state = root.join("state");
        let host = Arc::new(FakeHost::new(state, configured(root, Some(MODEL))));
        host.set_now_ms(NOW);
        host.set_workspace(&alpha(), root.to_owned());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let record = asked.clone();
        let completion: Arc<CompleteFor> =
            Arc::new(move |_: &AgentId, params: &LlmParams, _: &Cancel| {
                let notes: Value = serde_json::from_str(&params.messages[1].content).unwrap();
                let notes = notes["notes"].as_array().unwrap().iter();
                let notes = notes.map(|note| note["text"].as_str().unwrap().to_owned());
                let notes = notes.collect::<Vec<_>>();
                let reply = reply(&notes);
                record.lock().unwrap().push(Asked {
                    model: params.model.clone(),
                    room: params.max_tokens.as_ref().unwrap().as_u64().unwrap(),
                    notes,
                });
                reply
            });
        let seam = Some(Seam::FlatEmbedder);
        let engine = ProcessEngine::with_job_completion(host.clone(), seam, &completion).unwrap();
        crate::store::paths::secure_dir(&root.join("db/_neo")).unwrap();
        Self {
            root: root.to_owned(),
            host,
            engine,
            asked,
        }
    }

    fn principal(&self) -> Principal {
        let workspace = workspace_key(&self.root);
        serde_json::from_value(json!({
            "agentId":"alpha","workspace":workspace,"user":harness_user_principal(OWNER),
            "channel":"telegram","accountId":"fixture","chat":{"id":"fixture","kind":"direct"},
            "trust":"proved"
        }))
        .unwrap()
    }

    fn grant(&self) -> JobAuthority {
        let cron = serde_json::from_value(json!({"origin":"cron","background":true})).unwrap();
        let (job, routes) = (JobName::KnowledgeUpdate, RouteVocabulary::shared());
        let (host, principal) = (self.host.as_ref(), self.principal());
        JobAuthority::from_host(host, job, &alpha(), principal, cron, routes).unwrap()
    }

    fn person(&self) -> RequestContext {
        let user = serde_json::from_value(json!({"origin":"user","background":false})).unwrap();
        RequestContext::build(&self.principal(), &user, self.host.as_ref()).unwrap()
    }

    fn store(&self) -> Arc<Store> {
        let _opened = self.engine.open(&alpha()).unwrap();
        let stores = &self.engine.live_stores;
        stores
            .existing_private(self.grant().request())
            .unwrap()
            .unwrap()
    }

    fn run(&self) -> JobRun {
        let options = serde_json::from_value(json!({"trigger":"harness"})).unwrap();
        let run = self
            .engine
            .run_authorized_job(self.grant(), options, &Cancel::never());
        run.unwrap()
    }

    /// A slow machine needs more than one run.
    fn run_to_the_end(&self) -> JobRun {
        let mut runs = (0..20).map(|_| self.run());
        let ended = |run: &JobRun| run.reason.as_deref() != Some("condense:unfinished");
        runs.find(ended).unwrap()
    }

    /// The cards are stored, and wait to be promoted.
    fn wait_for(&self, cards: &[MemoryRow]) {
        self.store().upsert(cards).unwrap();
        let entries = cards.iter().map(|card| {
            json!({
                "key":format!("alpha:{}",card.id),"sourceAgent":"alpha","memoryId":card.id,
                "reason":"importance-refinement","category":"fact","importance":0.9,
                "queuedAt":"2026-01-13T11:00:00Z",
            })
        });
        let entries = entries.collect::<Vec<_>>();
        let count = entries.len();
        let queue = json!({
            "schema":2,"pending":entries,"pendingCount":count,"pendingOverflowCount":0
        });
        fs::create_dir_all(self.queue().parent().unwrap()).unwrap();
        fs::write(self.queue(), queue.to_string()).unwrap();
    }

    fn queue(&self) -> PathBuf {
        self.root.join(".adaptive-learning/knowledge-pending.json")
    }

    fn waiting(&self) -> usize {
        let queue: Value = serde_json::from_slice(&fs::read(self.queue()).unwrap()).unwrap();
        queue["pending"].as_array().unwrap().len()
    }

    fn document(&self) -> PathBuf {
        let key = knowledge::private_key(&self.person()).unwrap();
        let base = self.root.join("db");
        base.join(knowledge::PRIVATE_ROOT)
            .join(key)
            .join("KNOWLEDGE.md")
    }

    /// Where the file of the person goes.
    fn make_room(&self) {
        crate::store::paths::secure_dir(self.document().parent().unwrap()).unwrap();
    }

    fn condensed(&self) -> PathBuf {
        self.document().with_file_name("condensed.json")
    }

    /// The shorter texts beside the file.
    fn texts(&self) -> Vec<Value> {
        let kept: Value = serde_json::from_slice(&fs::read(self.condensed()).unwrap()).unwrap();
        kept["texts"].as_array().unwrap().clone()
    }

    fn asked(&self) -> usize {
        self.asked.lock().unwrap().len()
    }

    /// What recall reads of the file.
    fn read(&self) -> Vec<String> {
        let (never, embedder) = (Cancel::never(), self.engine.embedding.pipeline_embedder());
        let query = embedder
            .embed(&["larch".to_owned()], EmbedKind::Query, &never)
            .unwrap();
        let mask = TombstoneMask::new(&self.root.join("db"));
        let hits = knowledge::search_private(
            &self.person(),
            &query[0],
            embedder.as_ref(),
            (-1., usize::MAX),
            &never,
            (&self.store(), &mask, NOW),
            None,
        );
        hits.into_iter().map(|hit| hit.text).collect()
    }

    /// Each of these cards can be read exactly once, in its own words or in shorter ones. How long all of
    /// it is.
    fn reads_each_of(&self, cards: std::ops::Range<usize>) -> usize {
        let texts = self.read();
        for card in cards {
            let told = texts.iter().filter(|text| text.contains(&number(card)));
            assert_eq!(told.count(), 1, "{card}");
        }
        let quotes = texts.iter().flat_map(|text| text.lines());
        let quotes = quotes.filter_map(|line| line.strip_prefix("> "));
        quotes.map(|quote| quote.chars().count()).sum()
    }
}

fn configured(root: &Path, model: Option<&str>) -> EngineConfig {
    let mut config = json!({
        "baseDbPath":root.join("db"),"neo":{"enabled":true},"schicht15":{"enabled":true},
    });
    if let Some(model) = model {
        config["schicht15"]["model"] = json!(model);
    }
    serde_json::from_value(config).unwrap()
}

fn workspace_key(root: &Path) -> String {
    format!("workspace-dir:v1:{}", root.display())
}

/// A made-up word of six letters.
fn word(at: usize) -> String {
    let syllable = |n: usize| {
        let (consonants, vowels) = (b"bdfgklmnprtvz", b"aeiou");
        [consonants[n % 13], vowels[n / 13]].map(char::from)
    };
    let syllables = [at % 65, at / 65 % 65, at / 65 / 65 % 65];
    syllables.into_iter().flat_map(syllable).collect()
}

fn number(card: usize) -> String {
    format!(" {}.", 1_000 + card)
}

/// Sixty words of its own, forty that say nothing, and a number.
fn text(card: usize) -> String {
    let words = (0..60).map(|at| {
        let filler = if at % 3 == 2 { " and the" } else { "" };
        word(card * 60 + at) + filler
    });
    words.collect::<Vec<_>>().join(" ") + &number(card)
}

fn card_of(root: &Path, person: &str, card: usize) -> MemoryRow {
    let mut row = schema_defaults(vec![0.; 384]);
    row.id = uuid::Uuid::from_u128(card as u128 + 1).to_string();
    row.agent_id = "alpha".into();
    row.stored_by = row.agent_id.clone();
    row.owner_user_id = harness_user_principal(person);
    row.workspace_id = workspace_key(root);
    row.workspace_key = row.workspace_id.clone();
    row.text = text(card);
    row.category = "fact".into();
    row.importance = serde_json::Number::from_f64(0.9).unwrap();
    row.created_at = NOW.into();
    row
}

fn cards(root: &Path, count: usize) -> Vec<MemoryRow> {
    (0..count).map(|card| card_of(root, OWNER, card)).collect()
}

/// The section a promotion writes for a card.
fn section(card: &MemoryRow) -> String {
    let digest = Sha256::digest(format!("alpha\0{}\0{}", card.id, card.text));
    let marker = format!("<!-- plur1bus-promotion:{digest:x} -->");
    format!(
        "\n{marker}\n## 2026-01-13 · {}\n\n> {}\n",
        card.id, card.text
    )
}

/// Two of three words of a note, and its number.
fn shorter(note: &str) -> String {
    let words = note
        .split(' ')
        .filter(|word| !matches!(*word, "and" | "the"));
    let words = words.collect::<Vec<_>>();
    let (number, words) = words.split_last().unwrap();
    format!("{} {number}", words[..40].join(" "))
}

fn reply(text: &str) -> Reply {
    let usage = LlmResultUsage {
        input_tokens: Some(700.into()),
        output_tokens: Some(400.into()),
    };
    Ok(LlmResult {
        text: text.into(),
        model: Some(MODEL.into()),
        usage: Some(usage),
    })
}

fn pieces(texts: &[String]) -> String {
    let texts = texts.iter().enumerate();
    let texts = texts.map(|(at, text)| json!({"notes":[at + 1],"text":text}));
    json!({"texts":texts.collect::<Vec<_>>()}).to_string()
}

fn good(notes: &[String]) -> Reply {
    let texts = notes.iter().map(|note| shorter(note)).collect::<Vec<_>>();
    reply(&pieces(&texts))
}

fn nobody(_: &[String]) -> Reply {
    panic!("a model was asked")
}

#[test]
fn a_file_that_grew_too_large_is_condensed_and_nothing_of_it_is_lost() {
    let temp = scratch();
    let f = Fixture::new(temp.path(), good);
    f.wait_for(&cards(temp.path(), MANY));
    // Where no single model is named nobody is asked. The cards are in the file all the same.
    for model in [None, Some("a-profile")] {
        f.host.set_config(configured(temp.path(), model));
        let run = f.run();
        assert_eq!(run.outcome, JobOutcome::Completed, "{run:?}");
        assert_eq!(run.reason.as_deref(), Some("condense:no-single-model"));
        assert_eq!(f.asked(), 0);
        assert!(!f.condensed().exists());
    }
    assert_eq!(f.waiting(), 0);
    let document = fs::read(f.document()).unwrap();
    assert!(f.reads_each_of(0..MANY) >= LIMIT);

    f.host.set_config(configured(temp.path(), Some(MODEL)));
    let run = f.run_to_the_end();
    assert_eq!(run.outcome, JobOutcome::Completed, "{run:?}");
    assert_eq!(run.reason, None);
    assert_eq!(run.cost.model.as_deref(), Some(MODEL));
    let calls = run.counts["condenseCalls"].as_u64().unwrap();
    let used = run.cost.output_tokens.as_ref().unwrap().as_u64();
    assert_eq!(used, Some(calls * 400));
    assert_eq!(run.counts["condenseDiscarded"].as_u64(), Some(0));
    // The file itself is as it was, and what recall reads of it is as long as it should be.
    assert_eq!(fs::read(f.document()).unwrap(), document);
    let size = f.reads_each_of(0..MANY);
    assert!(size <= GOAL && size > GOAL / 10 * 9, "{size}");
    for asked in f.asked.lock().unwrap().iter() {
        assert_eq!(asked.model.as_deref(), Some(MODEL));
        let size = asked.notes.iter().map(|note| note.chars().count());
        assert!(asked.room * 19 / 10 > size.sum::<usize>() as u64);
    }
    // Nobody is asked again before the limit is reached again.
    let asked = f.asked();
    assert_eq!(f.run().reason, None);
    assert_eq!(f.asked(), asked);
}

#[test]
fn below_the_limit_no_model_is_asked() {
    let temp = scratch();
    let f = Fixture::new(temp.path(), nobody);
    f.wait_for(&cards(temp.path(), 14));
    let run = f.run();
    assert_eq!(run.outcome, JobOutcome::Completed, "{run:?}");
    assert_eq!((run.reason, run.cost.model), (None, None));
    assert_eq!(run.counts["promoted"].as_u64(), Some(14));
    let size = f.reads_each_of(0..14);
    assert!(size > GOAL && size < LIMIT, "{size}");
    assert!(!f.condensed().exists());
}

fn bad(kind: &str, notes: &[String]) -> Reply {
    let mut texts = notes.iter().map(|note| shorter(note)).collect::<Vec<_>>();
    let mut tokens = 400;
    let mut end = usize::MAX;
    match kind {
        "a note is missing" => drop(texts.pop()),
        "declined" => return reply("I'm sorry, but I cannot help with these notes."),
        "declined in a text" => texts[0] = "I cannot shorten this one.".into(),
        "cut off" => end = 200,
        "no room was left" => tokens = 100_000,
        "a number is gone" => texts[0] = texts[0].rsplit_once(' ').unwrap().0.into(),
        "a number is new" => texts[0].push_str(" 4711"),
        "not shorter" => texts = notes.to_vec(),
        _ => unreachable!("{kind}"),
    }
    let text = pieces(&texts).chars().take(end).collect::<String>();
    let mut answer = reply(&text)?;
    answer.usage.as_mut().unwrap().output_tokens = Some(tokens.into());
    Ok(answer)
}

#[test]
fn nothing_is_kept_of_an_answer_that_is_not_good_enough() {
    let temp = scratch();
    let kind = Arc::new(Mutex::new(""));
    let now = kind.clone();
    let f = Fixture::new(temp.path(), move |notes| bad(*now.lock().unwrap(), notes));
    f.wait_for(&cards(temp.path(), MANY));
    for (at, reason) in [
        ("a note is missing", "note-missing"),
        ("declined", "refusal"),
        ("declined in a text", "refusal"),
        ("cut off", "unreadable-answer"),
        ("no room was left", "length"),
        ("a number is gone", "fact-missing"),
        ("a number is new", "fact-added"),
        ("not shorter", "too-long"),
    ] {
        *kind.lock().unwrap() = at;
        let _ = fs::remove_file(f.condensed());
        let (asked, _) = (f.asked(), reported::take());
        let run = f.run_to_the_end();
        assert_eq!(run.outcome, JobOutcome::Completed, "{at}: {run:?}");
        let expected = format!("condense:{reason}");
        assert_eq!(run.reason, Some(expected), "{at}");
        assert_eq!(run.cost.model.as_deref(), Some(MODEL), "{at}");
        // Three bad answers in a row are enough for a run.
        assert_eq!(f.asked() - asked, 3, "{at}");
        assert!(f.texts().is_empty(), "{at}");
        assert!(f.reads_each_of(0..MANY) >= LIMIT, "{at}");
        let kind = match reason {
            "refusal" => "condense-refused",
            _ => "condense-discarded",
        };
        assert!(reported::take().contains(&("knowledge", kind)), "{at}");
    }
}

#[test]
fn after_a_failure_the_notes_go_to_no_other_model() {
    let deadline = || {
        HostError::Cancelled(Cancelled {
            reason: CancelReason::Deadline,
        })
    };
    let failures: [(fn() -> HostError, &str); 5] = [
        (|| HostError::Denied, "denied"),
        (|| HostError::Failed, "failed"),
        (|| HostError::Unavailable, "unavailable"),
        (|| HostError::InvalidResponse, "invalid-response"),
        (deadline, "cancelled"),
    ];
    let temp = scratch();
    let at = Arc::new(Mutex::new(failures[0].0));
    let failure = at.clone();
    let f = Fixture::new(temp.path(), move |_| Err(failure.lock().unwrap()()));
    f.wait_for(&cards(temp.path(), MANY));
    for (hours, (failure, reason)) in failures.into_iter().enumerate() {
        *at.lock().unwrap() = failure;
        f.host.set_now_ms(NOW + hours as i64 * PAUSE_MS);
        let (asked, _) = (f.asked(), reported::take());
        let run = f.run_to_the_end();
        assert_eq!(run.outcome, JobOutcome::Completed, "{run:?}");
        assert_eq!(run.reason, Some(format!("condense:{reason}")));
        assert_eq!(run.cost.model.as_deref(), Some(MODEL));
        assert_eq!(f.asked() - asked, 1, "{reason}");
        assert!(reported::take().contains(&("knowledge", "condense-no-answer")));
        // The model is left alone for an hour.
        f.host.set_now_ms(NOW + (hours as i64 + 1) * PAUSE_MS - 1);
        assert_eq!(f.run().reason.as_deref(), Some("condense:waiting"));
        assert_eq!(f.asked() - asked, 1, "{reason}");
    }
    let asked = f.asked.lock().unwrap();
    assert!(asked.iter().all(|one| one.model.as_deref() == Some(MODEL)));
}

/// What happens while the model thinks.
type Meanwhile = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;

#[test]
fn what_changed_while_the_model_was_thinking_is_not_written_over() {
    let temp = scratch();
    let meanwhile = Meanwhile::default();
    let happens = meanwhile.clone();
    let f = Fixture::new(temp.path(), move |notes| {
        if let Some(happens) = happens.lock().unwrap().take() {
            happens();
        }
        good(notes)
    });
    f.host.set_config(configured(temp.path(), None));
    f.wait_for(&cards(temp.path(), MANY));
    f.run();
    f.host.set_config(configured(temp.path(), Some(MODEL)));
    let document = fs::read_to_string(f.document()).unwrap();

    // Somebody writes something of their own at the end. That is no reason to stop.
    let path = f.document();
    let noted = format!("{document}\n## Mine\n\nWritten by hand.\n");
    let written = noted.clone();
    *meanwhile.lock().unwrap() = Some(Box::new(move || fs::write(path, written).unwrap()));
    assert_eq!(f.run_to_the_end().reason, None);
    assert_eq!(fs::read_to_string(f.document()).unwrap(), noted);
    assert!(f.reads_each_of(0..MANY) <= GOAL);

    // Somebody changes a copy the model was given.
    fs::remove_file(f.condensed()).unwrap();
    let path = f.document();
    let changed = document.replace(&number(1), " 1001, more or less.");
    let written = changed.clone();
    *meanwhile.lock().unwrap() = Some(Box::new(move || fs::write(path, written).unwrap()));
    let run = f.run_to_the_end();
    assert_eq!(run.outcome, JobOutcome::Completed);
    assert_eq!(run.reason.as_deref(), Some("condense:not-written"));
    assert_eq!(fs::read_to_string(f.document()).unwrap(), changed);
    assert!(!f.condensed().exists());

    // A card is no longer what the model was told.
    fs::write(f.document(), &document).unwrap();
    let store = f.store();
    let mut card = card_of(temp.path(), OWNER, 2);
    card.text = "Something else.".into();
    *meanwhile.lock().unwrap() = Some(Box::new(move || store.upsert(&[card]).unwrap()));
    let run = f.run_to_the_end();
    assert_eq!(run.reason.as_deref(), Some("condense:not-written"));
    assert!(!f.condensed().exists());
}

#[test]
fn a_confidential_card_goes_to_no_model() {
    let temp = scratch();
    let f = Fixture::new(temp.path(), good);
    let mut cards = cards(temp.path(), MANY);
    // The first one by its words, the second one by the level somebody gave it.
    cards[0].text = format!("Diagnose: Diabetes. {}", &cards[0].text[..400]);
    f.store().upsert(&cards[..1]).unwrap();
    f.store().upsert(&cards[2..]).unwrap();
    let level = OriginStamp {
        sensitivity: "confidential".into(),
        sensitivity_source: "llm".into(),
        ..OriginStamp::default()
    };
    f.store().upsert_stamped(&cards[1], &level).unwrap();
    let document = cards.iter().map(section).collect::<String>();
    f.make_room();
    fs::write(f.document(), format!("# Knowledge\n{document}")).unwrap();
    assert_eq!(f.run_to_the_end().reason, None);
    let asked = f.asked.lock().unwrap();
    let notes = asked.iter().flat_map(|one| &one.notes).collect::<Vec<_>>();
    let told = |of: &str| notes.iter().any(|note| note.contains(of));
    assert!(told(&number(2)) && !told(&number(1)) && !told("Diabetes"));
    // Their person still reads both.
    f.reads_each_of(1..MANY);
    assert!(f.read().iter().any(|text| text.contains("Diabetes")));
}

#[test]
fn what_was_made_of_a_forgotten_card_goes_with_it() {
    let temp = scratch();
    let f = Fixture::new(temp.path(), good);
    let cards = cards(temp.path(), MANY);
    f.wait_for(&cards);
    assert_eq!(f.run_to_the_end().reason, None);
    let told = |of: &str| fs::read_to_string(f.condensed()).unwrap().contains(of);
    assert!(told(&number(0)) && told(&cards[0].id));
    let request = json!({
        "p":serde_json::to_value(f.principal()).unwrap(),
        "a":{"origin":"user","background":false},"id":cards[0].id
    });
    let forget = "engine.memory.forget";
    crate::rpc::methods::dispatch(&f.engine, forget, &request, &Cancel::never()).unwrap();
    assert!(!told(&number(0)) && !told(&cards[0].id));
    let document = fs::read_to_string(f.document()).unwrap();
    assert!(!document.contains(&number(0)));
    f.reads_each_of(1..MANY);
    assert!(f.read().iter().all(|text| !text.contains(&number(0))));
}

/// A second process that works on the same files and is cut off at one point.
fn cut_off(root: &Path, child: &str, at: (&str, &str)) {
    let child = format!("rpc::engine::knowledge_tests::{child}");
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &child])
        .env("PLUR1BUS_RX_KNOWLEDGE_ROOT", root)
        .env(at.0, at.1)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(!status.success(), "{at:?}");
}

#[test]
fn condensing_child() {
    if let Some(root) = std::env::var_os("PLUR1BUS_RX_KNOWLEDGE_ROOT") {
        Fixture::new(Path::new(&root), good).run_to_the_end();
    }
}

#[test]
fn a_run_that_dies_after_an_answer_or_after_writing_it_loses_nothing() {
    for at in ["answered", "written"] {
        let temp = scratch();
        let before = {
            let f = Fixture::new(temp.path(), nobody);
            f.host.set_config(configured(temp.path(), None));
            f.wait_for(&cards(temp.path(), MANY));
            f.run();
            f.engine.close(None).unwrap();
            fs::read(f.document()).unwrap()
        };
        cut_off(
            temp.path(),
            "condensing_child",
            ("PLUR1BUS_RX_CONDENSE_CRASH", at),
        );
        let f = Fixture::new(temp.path(), good);
        assert_eq!(f.condensed().exists(), at == "written");
        assert_eq!(fs::read(f.document()).unwrap(), before, "{at}");
        let size = f.reads_each_of(0..MANY);
        assert_eq!(size < LIMIT, at == "written", "{size}");
        // The next run goes on where it ended.
        assert_eq!(f.run_to_the_end().reason, None, "{at}");
        assert_eq!(fs::read(f.document()).unwrap(), before, "{at}");
        assert!(f.reads_each_of(0..MANY) <= GOAL, "{at}");
        let asked = f.asked.lock().unwrap();
        let mut notes = asked.iter().flat_map(|one| &one.notes);
        let again = notes.any(|note| note.contains(&number(0)));
        assert_eq!(again, at == "answered");
    }
}

/// The promotion as the job has it.
fn promotion(f: &Fixture) -> NativePromotion {
    let base = f.root.join("db");
    let reader = MemoryReader::new(
        Arc::new(OperationContext::new(f.host.clone())),
        f.engine.live_stores.clone(),
        f.engine.embedding.pipeline_embedder(),
        base.clone(),
    );
    let policy = engine_capture::workspace_capture_policy(&base);
    let journal = CaptureJournal::open(&base.join("_neo"), f.host.clone(), policy).unwrap();
    NativePromotion::new(Arc::new(reader), Arc::new(journal))
}

/// A long queue is worked off a few cards at a time. Those that cannot be promoted yet are in nobody's way,
/// and where the time is up the next run goes on.
#[test]
fn a_long_queue_is_promoted_piece_by_piece() {
    let temp = scratch();
    let f = Fixture::new(temp.path(), nobody);
    let mut cards = cards(temp.path(), 10);
    for (at, card) in cards.iter_mut().enumerate() {
        card.text = format!("Card {at} of the long queue.");
        if at < 4 {
            card.importance_status = "pending".into();
        }
    }
    f.wait_for(&cards);
    let waiting = || {
        let text = fs::read_to_string(f.document()).unwrap_or_default();
        let there = cards.iter().filter(|card| text.contains(&section(card)));
        (there.count(), f.waiting())
    };
    let mut done = Promoted::default();
    let once = |until: Instant, done: &mut Promoted| {
        promote(&promotion(&f), &f.grant(), until, done, &Cancel::never()).unwrap();
    };
    // The first four wait for their importance, and there is time for no more.
    once(Instant::now(), &mut done);
    assert_eq!((done.promoted, done.skipped), (0, 4));
    assert_eq!(waiting(), (0, 10));
    // With more time the others get their turn as well.
    once(Instant::now() + Duration::from_secs(600), &mut done);
    assert_eq!((done.promoted, done.skipped), (6, 8));
    assert_eq!(waiting(), (6, 4));
}

/// The scheduled promotion with a view into it.
#[cfg(feature = "testkit")]
#[test]
fn promoting_child() {
    let Some(root) = std::env::var_os("PLUR1BUS_RX_KNOWLEDGE_ROOT") else {
        return;
    };
    let at = std::env::var("PLUR1BUS_RX_PROMOTION_CRASH").unwrap();
    let f = Fixture::new(Path::new(&root), nobody);
    let observer = move |phase: &str| -> Result<(), EngineError> {
        if phase == at {
            std::process::abort();
        }
        Ok(())
    };
    let promotion = promotion(&f).with_observer(Arc::new(observer));
    let (tried, never) = (&mut Default::default(), Cancel::never());
    promotion.run_for_job(&f.grant(), tried, &never).unwrap();
}

#[cfg(feature = "testkit")]
#[test]
fn a_promotion_that_dies_before_it_checks_the_cards_off_is_made_up_for() {
    const BEFORE: &str = "# Knowledge\n\nWritten by hand.\n";
    for (at, in_the_file, in_the_queue) in [
        ("promotion-before-document", 0, 5),
        ("promotion-document-committed", 5, 5),
        ("promotion-before-queue", 5, 5),
        ("promotion-queue-committed", 5, 0),
    ] {
        let temp = scratch();
        let cards = cards(temp.path(), 5);
        let document = {
            let f = Fixture::new(temp.path(), nobody);
            f.wait_for(&cards);
            f.make_room();
            fs::write(f.document(), BEFORE).unwrap();
            f.engine.close(None).unwrap();
            f.document()
        };
        cut_off(
            temp.path(),
            "promoting_child",
            ("PLUR1BUS_RX_PROMOTION_CRASH", at),
        );
        let f = Fixture::new(temp.path(), nobody);
        let copies = |of: &MemoryRow| {
            let text = fs::read_to_string(&document).unwrap();
            assert!(text.starts_with(BEFORE), "{at}");
            text.matches(&section(of)).count()
        };
        assert_eq!(cards.iter().map(copies).sum::<usize>(), in_the_file, "{at}");
        assert_eq!(f.waiting(), in_the_queue, "{at}");
        // Nobody writes until the locks of the dead process are old enough.
        for lock in fs::read_dir(f.queue().parent().unwrap()).unwrap() {
            let lock = lock.unwrap().path();
            if lock.extension().is_some_and(|kind| kind == "lock") {
                let long_ago = std::time::SystemTime::now() - Duration::from_secs(3_600);
                let lock = fs::File::options().write(true).open(lock).unwrap();
                lock.set_modified(long_ago).unwrap();
            }
        }
        let run = f.run();
        assert_eq!(run.outcome, JobOutcome::Completed, "{at}: {run:?}");
        assert!(cards.iter().all(|card| copies(card) == 1), "{at}");
        assert_eq!(f.waiting(), 0, "{at}");
    }
}

/// A run that cannot read what it needs says so, and leaves everything as it is.
#[test]
fn a_run_that_did_not_get_through_says_why_and_changes_nothing() {
    let not_text: &[u8] = b"# Knowledge\n\xff\xfe\n";
    let large = "x".repeat(knowledge::PRIVATE_MAX_BYTES - 100);
    for (broken, outcome, reason) in [
        ("cards", JobOutcome::Failed, "sources_unavailable"),
        ("queue", JobOutcome::Failed, "knowledge_queue_unreadable"),
        ("file", JobOutcome::Failed, "knowledge_file_unreadable"),
        ("room", JobOutcome::Failed, "knowledge_file_full"),
        ("lock", JobOutcome::Skipped, "knowledge_busy"),
    ] {
        let temp = scratch();
        let f = Fixture::new(temp.path(), nobody);
        f.wait_for(&cards(temp.path(), 2));
        let mut held = None;
        f.make_room();
        match broken {
            "cards" => damage(&temp.path().join("db")),
            "queue" => fs::write(f.queue(), "{\"pending\":[").unwrap(),
            "file" => fs::write(f.document(), not_text).unwrap(),
            "room" => fs::write(f.document(), &large).unwrap(),
            _ => {
                let lock = f.queue().with_file_name("knowledge-update.lock");
                held = Lock::try_acquire(&lock, Duration::from_secs(300), None).unwrap();
                assert!(held.is_some());
            }
        }
        let stand = || (fs::read(f.queue()).unwrap(), fs::read(f.document()).ok());
        let before = stand();
        let _ = reported::take();
        let run = f.run();
        assert_eq!(run.outcome, outcome, "{broken}: {run:?}");
        assert_eq!(run.reason.as_deref(), Some(reason), "{broken}");
        assert!(stand() == before, "{broken}");
        let full = reported::take().contains(&("knowledge", "file-full"));
        assert_eq!(full, broken == "room");
        drop(held);
    }
}

/// Every data file of the tables becomes unreadable. What describes them stays.
fn damage(directory: &Path) {
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            damage(&path);
        } else if path.extension().is_some_and(|kind| kind == "lance") {
            fs::write(path, b"not a table").unwrap();
        }
    }
}

#[test]
fn from_three_cards_on_it_is_said_that_they_wait() {
    for waiting in [2, 3] {
        let temp = scratch();
        let f = Fixture::new(temp.path(), nobody);
        // The job writes the file of the agent's owner only.
        let theirs = (0..waiting).map(|card| card_of(temp.path(), "somebody-else", card));
        f.wait_for(&theirs.collect::<Vec<_>>());
        let _ = reported::take();
        let run = f.run();
        assert_eq!(run.outcome, JobOutcome::Completed, "{run:?}");
        assert_eq!(run.counts["waiting"].as_u64(), Some(waiting as u64));
        let said = reported::take().contains(&("knowledge", "entries-waiting"));
        assert_eq!(said, waiting == 3);
        assert_eq!(f.waiting(), waiting);
    }
}

#[test]
fn a_marker_without_its_text_does_not_count_as_a_card_in_the_file() {
    let temp = scratch();
    let f = Fixture::new(temp.path(), nobody);
    let cards = cards(temp.path(), 2);
    let sections = cards.iter().map(section).collect::<Vec<_>>();
    // Of the first card only the marker is left. The second one was put into other words by hand.
    let marker = sections[0].split("##").next().unwrap();
    let by_hand = sections[1].replace(&cards[1].text, "In my own words.");
    let document = format!("# Knowledge\n{marker}{by_hand}");
    f.make_room();
    fs::write(f.document(), &document).unwrap();
    f.wait_for(&cards);
    let run = f.run();
    assert_eq!(run.counts["promoted"].as_u64(), Some(1), "{run:?}");
    assert_eq!(f.waiting(), 0);
    let expected = format!("{document}{}", sections[0]);
    assert_eq!(fs::read_to_string(f.document()).unwrap(), expected);
}
