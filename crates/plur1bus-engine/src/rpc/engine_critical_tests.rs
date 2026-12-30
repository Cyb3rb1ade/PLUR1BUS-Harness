//! Critical cards from their type to their answer, through the engine and its tables: one rule says for the
//! classification, the list, the lapse, the decision, recall and further work which cards wait.
#![allow(clippy::unwrap_used, reason = "synthetic fixture failures are fatal")]
use super::*;
use crate::{
    capture::row_defaults::schema_defaults,
    context::{harness_user_principal, RouteVocabulary},
    contract::{testing::FakeHost, LlmResult, MemoryOpErrorCode},
    jobs::authority::JobAuthority,
    ops::write::{MemoryWriter, MutationStores},
    recall::knowledge::private_key,
    rpc::{diagnostics::reported, methods},
    store::{
        tombstone::{content_fingerprint, TombstoneRegistry},
        RowPatch, Store,
    },
};
use std::{fs, path::PathBuf};

/// 2026-01-13T12:00:00Z, the parity clock.
const NOW: i64 = 1_768_305_600_000;
const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;

struct World {
    temp: tempfile::TempDir,
    host: Arc<FakeHost>,
    engine: ProcessEngine,
    store: Arc<Store>,
    /// What the model was asked about, by the name of the card.
    asked: Arc<Mutex<Vec<String>>>,
}

fn alpha() -> AgentId {
    "alpha".parse().unwrap()
}

/// The texts of the cards name their card and say between brackets what the model finds in them.
fn found(prompt: &str) -> (&str, &str) {
    let card = &prompt[prompt.find("Card ").unwrap()..];
    let (name, rest) = card.split_once(" [").unwrap();
    (name, rest.split_once(']').unwrap().0)
}

fn grant(host: &FakeHost, workspace: &str, job: JobName) -> JobAuthority {
    JobAuthority::from_host(
        host,
        job,
        &alpha(),
        principal(workspace),
        serde_json::from_value(json!({"origin":"cron","background":true})).unwrap(),
        RouteVocabulary::shared(),
    )
    .unwrap()
}

fn principal(workspace: &str) -> Principal {
    serde_json::from_value(json!({
        "agentId":"alpha","workspace":workspace,"user":harness_user_principal("person"),
        "channel":"telegram","accountId":"fixture",
        "chat":{"id":"fixture","kind":"direct"},"trust":"proved"
    }))
    .unwrap()
}

fn user() -> AgentContext {
    serde_json::from_value(json!({"origin":"user","background":false})).unwrap()
}

impl World {
    /// With these settings in `criticalPush`.
    fn new(settings: Value) -> Self {
        // Every card has the same vector and almost the same words.
        Self::with(settings, json!({"recall":{"dedup":false}}))
    }

    /// With more settings of the engine.
    fn with(settings: Value, more: Value) -> Self {
        let temp = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let base = temp.path().join("db");
        let mut config = json!({
            "baseDbPath":base,"neo":{"enabled":true},
            "criticalPush":settings,
            "schicht15":{"enabled":true,"maxPromotionsPerRun":10},
            "dailyConsolidation":{"enabled":true},
            "obsidianBridge":{"enabled":true,"graphLinks":{"semanticDiscovery":{"enabled":true}}},
        });
        for (key, value) in more.as_object().unwrap() {
            config[key] = value.clone();
        }
        let host = Arc::new(FakeHost::new(
            temp.path().join("state"),
            serde_json::from_value(config).unwrap(),
        ));
        host.set_now_ms(NOW);
        host.set_workspace(&alpha(), temp.path().to_owned());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = asked.clone();
        let completion: Arc<crate::jobs::llm::CompleteFor> = Arc::new(move |_, params, _| {
            let (card, kind) = found(&params.messages[0].content);
            seen.lock().unwrap().push(card.to_owned());
            Ok(LlmResult {
                text: kind.into(),
                model: None,
                usage: None,
            })
        });
        let engine =
            ProcessEngine::with_job_completion(host.clone(), Some(Seam::FlatEmbedder), &completion)
                .unwrap();
        engine.open(&alpha()).unwrap();
        crate::store::paths::secure_dir(&base.join("_neo")).unwrap();
        let workspace = format!("workspace-dir:v1:{}", temp.path().display());
        let request = grant(&host, &workspace, JobName::ClassifyRecent);
        let store = engine.live_stores.existing_private(request.request());
        let store = store.unwrap().unwrap();
        Self {
            temp,
            host,
            engine,
            store,
            asked,
        }
    }

    fn base(&self) -> PathBuf {
        self.temp.path().join("db")
    }

    fn workspace(&self) -> String {
        format!("workspace-dir:v1:{}", self.temp.path().display())
    }

    fn principal(&self) -> Principal {
        principal(&self.workspace())
    }

    /// A card of the person, made `hours` ago, in which the model finds `kind`.
    fn card(&self, number: u32, hours: i64, kind: &str) -> MemoryRow {
        let mut vector = vec![0.; 384];
        vector[0] = 1.;
        let mut row = schema_defaults(vector);
        row.id = uuid::Uuid::from_u128(number.into()).to_string();
        row.text = format!("Card {number} [{kind}] of the synthetic project archive.");
        row.agent_id = "alpha".into();
        row.stored_by = "alpha".into();
        row.workspace_id = self.workspace();
        row.workspace_key = self.workspace();
        row.owner_user_id = harness_user_principal("person");
        row.source_message_role = "user".into();
        row.category = "fact".into();
        row.created_at = (NOW - hours * HOUR).into();
        row
    }

    /// The same with its type already found.
    fn typed(&self, number: u32, hours: i64, kind: &str) -> MemoryRow {
        let mut row = self.card(number, hours, kind);
        row.type_ = kind.into();
        row
    }

    fn put(&self, rows: &[&MemoryRow]) {
        let rows = rows.iter().map(|row| (*row).clone()).collect::<Vec<_>>();
        self.store.upsert(&rows).unwrap();
    }

    fn forget(&self, row: &MemoryRow) {
        let tombstone = json!({"schemaVersion":1,"memoryId":row.id,"agentId":"alpha",
            "scope":"agent-private","status":"committed",
            "contentFingerprint":content_fingerprint(&row.text)});
        TombstoneRegistry::new(&self.base(), "alpha")
            .unwrap()
            .append(&crate::recall::trace::from_value(&tombstone))
            .unwrap();
    }

    fn state(&self, row: &MemoryRow) -> (String, bool) {
        let row = self.store.get(&row.id).unwrap().unwrap();
        (row.type_, row.confirmed)
    }

    fn run(&self, job: JobName) -> JobRun {
        let options = serde_json::from_value(json!({"trigger":"harness"})).unwrap();
        let run = self
            .engine
            .run_authorized_job(
                grant(&self.host, &self.workspace(), job),
                options,
                &Cancel::never(),
            )
            .unwrap();
        assert_eq!(run.outcome, JobOutcome::Completed, "{run:?}");
        run
    }

    fn classify(&self) -> JobRun {
        self.run(JobName::ClassifyRecent)
    }

    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut self.asked.lock().unwrap())
    }

    /// What automatic recall puts before the model.
    fn recall(&self) -> String {
        let params = json!({"query":{"query":"synthetic project archive",
            "principal":self.principal(),"agent":user()},"options":{"reranker":"off"}});
        let result =
            methods::dispatch(&self.engine, "engine.recall", &params, &Cancel::never()).unwrap();
        assert_eq!(result["degraded"], Value::Null, "{result}");
        let blocks = result["blocks"].as_array().unwrap().iter();
        blocks
            .map(|block| block["text"].as_str().unwrap())
            .collect()
    }

    /// The numbers of the cards in it.
    fn recalled(&self) -> Vec<u32> {
        numbers(&self.recall())
    }

    fn writer(&self) -> MemoryWriter {
        MemoryWriter::new(
            self.engine.operations.clone(),
            self.engine.live_stores.clone(),
            self.base(),
        )
    }

    /// The cards the person is asked about, with what they are shown.
    fn list(&self) -> Vec<(u32, Option<String>)> {
        self.writer()
            .critical_reviews(&self.principal(), &user())
            .unwrap()
            .into_iter()
            .map(|review| (number(&review.id), review.text))
            .collect()
    }

    fn listed(&self) -> Vec<u32> {
        self.list().into_iter().map(|(number, _)| number).collect()
    }

    fn decide(&self, row: &MemoryRow, accept: bool) -> Result<(), EngineError> {
        self.writer()
            .decide_critical(&row.id, accept, &self.principal(), &user())
    }

    fn damage(&self) {
        fs::write(self.base().join("_critical-review/alpha.json"), "{broken").unwrap();
    }
}

/// The number in the ID of a card of [`World::card`], 0 for any other.
fn number(id: &str) -> u32 {
    let id = uuid::Uuid::parse_str(id).unwrap().as_u128();
    id.try_into().unwrap_or_default()
}

fn numbers(text: &str) -> Vec<u32> {
    let mut numbers = text
        .match_indices("Card ")
        .filter_map(|(at, _)| text[at + 5..].split_once(' ')?.0.parse().ok())
        .collect::<Vec<_>>();
    numbers.sort_unstable();
    numbers.dedup();
    numbers
}

fn waiting() -> (String, bool) {
    ("person".into(), false)
}

fn note() -> (String, bool) {
    ("note".into(), true)
}

/// The model finds the type now. From then on the person has a day, however old the card is.
#[test]
fn the_day_for_an_answer_begins_with_the_type_and_not_with_the_card() {
    let world = World::new(json!({"lookbackHours":72}));
    let old = world.card(1, 50, "person");
    world.put(&[&old]);
    assert_eq!(world.classify().counts["classified"].as_u64(), Some(1));
    assert_eq!(world.state(&old), waiting());
    for hours in [0, 12, 23] {
        world.host.set_now_ms(NOW + hours * HOUR);
        let run = world.run(JobName::AutoAcceptStale);
        assert_eq!(run.counts["expired"].as_u64(), Some(0), "{hours}");
        assert_eq!(world.state(&old), waiting(), "{hours}");
        assert_eq!(world.listed(), [1], "{hours}");
    }
    world.host.set_now_ms(NOW + DAY);
    let run = world.run(JobName::AutoAcceptStale);
    assert_eq!(run.counts["expired"].as_u64(), Some(1));
    // Nobody said yes, so it is not accepted. It is a note like any other.
    assert_eq!(world.state(&old), note());
}

/// The time passes without the job that writes it down.
#[test]
fn recall_the_list_and_the_decision_keep_the_time_themselves() {
    let world = World::new(json!({}));
    let card = world.card(1, 2, "person");
    let plain = world.card(2, 2, "fakt");
    world.put(&[&card, &plain]);
    assert_eq!(world.recalled(), [1, 2], "no type yet");
    world.classify();
    assert_eq!(world.recalled(), [2]);
    assert_eq!(world.listed(), [1]);
    world.host.set_now_ms(NOW + DAY - 1);
    assert_eq!((world.recalled(), world.listed()), (vec![2], vec![1]));
    world.host.set_now_ms(NOW + DAY);
    assert_eq!((world.recalled(), world.listed()), (vec![1, 2], vec![]));
    for accept in [true, false] {
        denied(world.decide(&card, accept), MemoryOpErrorCode::NotFound);
    }
    assert_eq!(world.state(&card), waiting(), "nothing was written");
}

#[test]
fn an_answer_ends_the_waiting_and_is_the_last_one() {
    let world = World::new(json!({}));
    let (yes, no) = (world.card(1, 1, "person"), world.card(2, 1, "gesundheit"));
    world.put(&[&yes, &no]);
    world.classify();
    assert_eq!(world.recalled(), [0; 0]);
    world.decide(&yes, true).unwrap();
    assert_eq!(world.state(&yes), ("person".into(), true));
    assert_eq!((world.recalled(), world.listed()), (vec![1], vec![2]));
    world.decide(&no, false).unwrap();
    assert_eq!(world.state(&no), note());
    assert_eq!((world.recalled(), world.listed()), (vec![1, 2], vec![]));
    for row in [&yes, &no] {
        let again = world.decide(row, row.id == no.id);
        denied(again, MemoryOpErrorCode::NotFound);
    }
    assert_eq!(world.state(&yes), ("person".into(), true));
    assert_eq!(world.state(&no), note());
}

/// A part says what its message says. On its own it would tell in recall what waits for an answer.
#[test]
fn a_message_and_its_parts_wait_together() {
    let world = World::new(json!({}));
    let of = |number, role: &str, group: &str, text: &str| {
        let mut row = world.card(number, 1, "person");
        row.text = text.into();
        row.source_turn_id = "turn".into();
        row.source_message_role = role.into();
        row.chunk_group_id = group.into();
        row
    };
    let whole = of(
        1,
        "user",
        "",
        "Card 1 [person] knows her. Card 2 lives there.",
    );
    let parts = [
        of(2, "user", "said", "Card 2 lives there."),
        of(3, "user", "said", "Card 3 is not word for word in it."),
    ];
    // The answer in the same turn is another message, even with the same words.
    let answer = of(
        4,
        "assistant",
        "answered",
        "Card 4 [fakt] Card 1 [person] knows her.",
    );
    world.put(&[&whole, &parts[0], &parts[1], &answer]);
    let run = world.classify();
    assert_eq!(world.asked().len(), 2, "one question for each message");
    assert_eq!(run.counts["classified"].as_u64(), Some(2));
    assert_eq!(run.counts["skippedChunks"].as_u64(), Some(2));
    for row in [&whole, &parts[0], &parts[1]] {
        assert_eq!(world.state(row), waiting());
    }
    assert_eq!(world.state(&answer).0, "fakt");
    assert!(!world.recalled().contains(&2));
    // The person is asked once, and the answer counts for all of it.
    assert_eq!(world.listed(), [1]);
    world.decide(&whole, true).unwrap();
    for row in [&whole, &parts[0], &parts[1]] {
        assert_eq!(world.state(row), ("person".into(), true));
    }
    assert!(world.recalled().contains(&2));
}

/// Where two messages of a turn fit, nobody can say whose part it is.
#[test]
fn a_part_that_fits_two_messages_stands_for_itself() {
    let world = World::new(json!({}));
    let of = |number, group: &str, kind: &str| {
        let mut row = world.card(number, 1, kind);
        row.source_turn_id = "turn".into();
        row.chunk_group_id = group.into();
        row
    };
    let mut wholes = [of(1, "", "person"), of(2, "", "fakt")];
    for whole in &mut wholes {
        whole.text += " Card 3 [fakt] is in both.";
    }
    let mut part = of(3, "said", "fakt");
    part.text = "Card 3 [fakt] is in both.".into();
    world.put(&[&wholes[0], &wholes[1], &part]);
    world.classify();
    let mut asked = world.asked();
    asked.sort();
    assert_eq!(asked, ["Card 1", "Card 2", "Card 3"]);
    assert_eq!(world.state(&part).0, "fakt");
}

#[test]
fn the_window_and_the_most_cards_of_a_run_are_settings() {
    let hours = [1, 2, 30, 100, 169];
    let put = |world: &World| {
        let cards = (1..).zip(hours).map(|(n, h)| world.card(n, h, "fakt"));
        world.store.upsert(&cards.collect::<Vec<_>>()).unwrap();
    };
    let world = World::new(json!({}));
    put(&world);
    world.classify();
    assert_eq!(world.asked(), ["Card 1", "Card 2"], "a day back");

    let world = World::new(json!({"lookbackHours":168,"maxCardsPerRun":3}));
    put(&world);
    let run = world.classify();
    assert_eq!(world.asked(), ["Card 1", "Card 2", "Card 3"], "the newest");
    assert_eq!(run.counts["classified"].as_u64(), Some(3));
    assert_eq!(run.counts["deferred"].as_u64(), Some(1));
    let run = world.classify();
    assert_eq!(world.asked(), ["Card 4"], "what was left");
    assert_eq!(run.counts["deferred"].as_u64(), Some(0));
    world.classify();
    assert_eq!(world.asked(), [""; 0]);
}

#[test]
fn a_run_asks_about_a_hundred_cards_unless_told_otherwise() {
    let world = World::new(json!({}));
    let cards = (1..=103).map(|n| world.card(n, 1, "fakt"));
    world.store.upsert(&cards.collect::<Vec<_>>()).unwrap();
    let run = world.classify();
    assert_eq!(world.asked().len(), 100);
    assert_eq!(run.counts["deferred"].as_u64(), Some(3));
}

/// More cards that nobody is asked about than one look at the table used to take, all newer than the one
/// that counts.
#[test]
fn cards_that_are_gone_and_reminders_take_no_place() {
    let world = World::new(json!({}));
    let others = |from: u32, kind: &str| {
        let mut rows = Vec::new();
        for number in from..from + 520 {
            let mut row = world.card(number, 1, "person");
            row.type_ = kind.into();
            match number % 5 {
                0 => row.expires_at = (NOW - 1).into(),
                1 => row.status = "deleted".into(),
                2 => row.status = "archived".into(),
                3 => row.memory_kind = "reminder".into(),
                _ => row.epistemic_status = "invalidated".into(),
            }
            rows.push(row);
        }
        rows
    };
    world.store.upsert(&others(1000, "memory")).unwrap();
    world.store.upsert(&others(2000, "person")).unwrap();
    let forgotten = world.card(3, 1, "person");
    let card = world.card(1, 20, "person");
    world.put(&[&forgotten, &card]);
    world.forget(&forgotten);
    world.classify();
    assert_eq!(world.asked(), ["Card 1"]);
    assert_eq!(world.listed(), [1]);
    world.host.set_now_ms(NOW + DAY);
    let run = world.run(JobName::AutoAcceptStale);
    assert_eq!(run.counts["expired"].as_u64(), Some(1));
    assert_eq!(world.state(&card), note());
}

/// Nobody may take a flag that some writer set for a yes to a type nobody has seen.
#[test]
fn a_new_type_is_not_confirmed_by_an_earlier_flag() {
    let world = World::new(json!({}));
    let mut card = world.card(1, 1, "geld_konto");
    card.confirmed = true;
    world.put(&[&card]);
    world.classify();
    assert_eq!(world.state(&card), ("geld_konto".into(), false));
    assert_eq!((world.recalled(), world.listed()), (vec![], vec![1]));
}

#[test]
fn a_damaged_file_of_times_keeps_the_cards_waiting_and_is_said() {
    let world = World::new(json!({"lookbackHours":168}));
    let (first, second) = (world.card(1, 100, "person"), world.card(2, 1, "person"));
    world.put(&[&first]);
    world.classify();
    world.damage();
    reported::take();
    let run = world.run(JobName::AutoAcceptStale);
    assert_eq!(run.counts["expired"].as_u64(), Some(0), "it had no day yet");
    assert!(reported::take().contains(&("critical-review", "times-unusable")));
    assert_eq!((world.recalled(), world.listed()), (vec![], vec![1]));
    // The next type makes the file good again, and nobody lost time: the day begins anew.
    world.host.set_now_ms(NOW + 10 * HOUR);
    world.put(&[&second]);
    world.classify();
    assert!(reported::take().contains(&("critical-review", "times-replaced")));
    assert_eq!(world.listed(), [2, 1]);
    world.host.set_now_ms(NOW + 10 * HOUR + DAY - 1);
    assert_eq!(world.listed(), [2, 1]);
    world.host.set_now_ms(NOW + 10 * HOUR + DAY);
    assert_eq!(world.listed(), [0; 0]);
}

/// The time is written before the type. Without it the card keeps waiting for the next run.
#[test]
fn a_type_that_has_no_time_is_not_written() {
    let world = World::new(json!({}));
    let card = world.card(1, 1, "person");
    world.put(&[&card]);
    fs::write(world.base().join("_critical-review"), "in the way").unwrap();
    let options = serde_json::from_value(json!({"trigger":"harness"})).unwrap();
    let run = world.engine.run_authorized_job(
        grant(&world.host, &world.workspace(), JobName::ClassifyRecent),
        options,
        &Cancel::never(),
    );
    assert!(!matches!(run, Ok(run) if run.outcome == JobOutcome::Completed));
    assert_eq!(world.state(&card), ("memory".into(), false));
    fs::remove_file(world.base().join("_critical-review")).unwrap();
    world.classify();
    assert_eq!(world.state(&card), waiting());
}

fn denied<T: std::fmt::Debug>(result: Result<T, EngineError>, code: MemoryOpErrorCode) {
    let said = format!("{result:?}");
    assert!(
        matches!(result, Err(EngineError::MemoryOp(error)) if error.code == code),
        "{said}"
    );
}

/// Only the person is asked, where nobody else reads along, and only about their own cards.
#[test]
fn nobody_else_sees_the_list_or_answers() {
    let world = World::new(json!({}));
    let card = world.typed(1, 1, "person");
    let mut foreign = world.typed(2, 1, "person");
    foreign.owner_user_id = harness_user_principal("somebody else");
    let mut shared = world.typed(3, 1, "person");
    shared.scope = "workspace".into();
    let forgotten = world.typed(4, 1, "person");
    let mut reminder = world.typed(5, 1, "person");
    reminder.memory_kind = "reminder".into();
    world.put(&[&card, &foreign, &shared, &forgotten, &reminder]);
    world.forget(&forgotten);
    assert_eq!(world.listed(), [1]);
    for row in [&foreign, &shared, &forgotten, &reminder] {
        let before = world.state(row);
        denied(world.decide(row, true), MemoryOpErrorCode::NotFound);
        assert_eq!(world.state(row), before);
    }
    denied(
        world
            .writer()
            .decide_critical("1", true, &world.principal(), &user()),
        MemoryOpErrorCode::InvalidInput,
    );
    let said = |change: &dyn Fn(&mut Value)| {
        let mut principal = serde_json::to_value(world.principal()).unwrap();
        change(&mut principal);
        serde_json::from_value::<Principal>(principal).unwrap()
    };
    let job = serde_json::from_value(json!({"origin":"user","background":true})).unwrap();
    let cron = serde_json::from_value(json!({"origin":"cron","background":false})).unwrap();
    for (principal, agent) in [
        (said(&|p| p["trust"] = json!("inferred")), user()),
        (said(&|p| p["chat"]["kind"] = json!("group")), user()),
        (world.principal(), job),
        (world.principal(), cron),
    ] {
        let writer = world.writer();
        denied(
            writer.critical_reviews(&principal, &agent),
            MemoryOpErrorCode::Denied,
        );
        denied(
            writer.decide_critical(&card.id, true, &principal, &agent),
            MemoryOpErrorCode::Denied,
        );
    }
    assert_eq!(world.state(&card), waiting());
}

#[test]
fn access_data_is_never_shown_and_other_types_as_configured() {
    let world = World::new(json!({"hideTypes":["gesundheit"]}));
    let cards = [
        world.typed(1, 1, "zugang_passwort"),
        world.typed(2, 2, "gesundheit"),
        world.typed(3, 3, "geburtstag"),
    ];
    world.put(&[&cards[0], &cards[1], &cards[2]]);
    assert_eq!(
        world.list(),
        [(1, None), (2, None), (3, Some(cards[2].text.clone())),]
    );
}

/// Cards with one meaning, of which one waits and one is disputed.
fn alike(world: &World) -> [MemoryRow; 4] {
    let mut cards = [
        world.card(1, 5, "fakt"),
        world.card(2, 5, "fakt"),
        world.typed(3, 5, "person"),
        world.card(4, 5, "fakt"),
    ];
    cards[3].epistemic_status = "disputed".into();
    for card in &mut cards {
        card.importance = serde_json::Number::from_f64(0.8).unwrap();
    }
    world.put(&[&cards[0], &cards[1], &cards[2], &cards[3]]);
    cards
}

#[test]
fn no_link_is_made_from_a_card_that_waits_or_is_disputed() {
    let world = World::new(json!({}));
    let cards = alike(&world);
    let index = || -> Value {
        world.run(JobName::DiscoverSemanticLinks);
        let request = grant(&world.host, &world.workspace(), JobName::ClassifyRecent);
        let file = world
            .base()
            .join("_semantic")
            .join(private_key(request.request()).unwrap())
            .join("link-index.json");
        serde_json::from_slice(&fs::read(file).unwrap()).unwrap()
    };
    let linked = |index: &Value| {
        let entries = index["entries"].as_object().unwrap();
        let mut ids = entries.keys().map(|id| number(id)).collect::<Vec<_>>();
        ids.sort_unstable();
        ids
    };
    let first = index();
    assert_eq!(linked(&first), [1, 2]);
    assert_eq!(
        first["entries"][&cards[0].id]["similar"],
        json!([cards[1].id])
    );
    // Once its time has passed it is a note like the others, whether a job wrote that down or not.
    world.host.set_now_ms(NOW + DAY);
    assert_eq!(linked(&index()), [1, 2, 3]);
}

#[test]
fn a_card_that_waits_or_is_disputed_is_no_knowledge_and_stays_in_the_queue() {
    let world = World::new(json!({}));
    let cards = alike(&world);
    let dir = world.temp.path().join(".adaptive-learning");
    fs::create_dir(&dir).unwrap();
    let entry = |row: &MemoryRow| {
        json!({"key":format!("alpha:{}",row.id),"sourceAgent":"alpha","memoryId":row.id,
            "reason":"importance-refinement","category":"fact","importance":0.8,
            "queuedAt":"2026-01-13T11:00:00Z"})
    };
    let pending = cards.iter().map(entry).collect::<Vec<_>>();
    fs::write(
        dir.join("knowledge-pending.json"),
        json!({"schema":2,"pending":pending,"pendingCount":4,"pendingOverflowCount":0}).to_string(),
    )
    .unwrap();
    let left = || {
        let queue = fs::read(dir.join("knowledge-pending.json")).unwrap();
        let queue: Value = serde_json::from_slice(&queue).unwrap();
        let left = queue["pending"].as_array().unwrap().iter();
        left.map(|entry| number(entry["memoryId"].as_str().unwrap()))
            .collect::<Vec<_>>()
    };
    let promoted = || world.run(JobName::KnowledgeUpdate).counts["promoted"].as_u64();
    assert_eq!(promoted(), Some(2));
    assert_eq!(left(), [3, 4]);
    world.host.set_now_ms(NOW + DAY);
    assert_eq!(promoted(), Some(1));
    assert_eq!(left(), [4]);
    let request = grant(&world.host, &world.workspace(), JobName::ClassifyRecent);
    let file = world
        .base()
        .join(crate::recall::knowledge::PRIVATE_ROOT)
        .join(private_key(request.request()).unwrap())
        .join("KNOWLEDGE.md");
    assert_eq!(numbers(&fs::read_to_string(file).unwrap()), [1, 2, 3]);
}

#[test]
fn no_merge_is_proposed_with_a_card_that_waits_or_is_disputed() {
    let world = World::new(json!({}));
    let mut rows = Vec::new();
    for (number, direction) in [(1, 0), (2, 0), (3, 1), (4, 1), (5, 2), (6, 2)] {
        let mut row = world.card(number, 100, "fakt");
        row.vector = vec![0.; 384];
        row.vector[direction] = 1.;
        row.text = format!("Shelf {direction} holds the lamps");
        rows.push(row);
    }
    // Two pairs are not only cards like others.
    rows[3].type_ = "person".into();
    rows[5].epistemic_status = "disputed".into();
    // Its time: the type was found an hour ago.
    world.put(&rows.iter().collect::<Vec<_>>());
    crate::capture::critical_review::Reviews::new(&world.base())
        .begin(&[&rows[3]], "person", NOW - HOUR, &Cancel::never())
        .unwrap();
    let proposed = || {
        let run = world.run(JobName::ConsolidateDaily);
        run.counts["compactionProposals"].as_u64()
    };
    assert_eq!(proposed(), Some(1));
    world.host.set_now_ms(NOW + DAY);
    assert_eq!(proposed(), Some(1), "the pair whose card had its day");
}

/// A plugin that gave a card its type kept no time that is known here.
#[test]
fn an_imported_card_without_a_time_counts_from_its_making() {
    let world = World::new(json!({}));
    let (young, old) = (world.typed(1, 3, "person"), world.typed(2, 25, "person"));
    world.put(&[&young, &old]);
    assert_eq!((world.recalled(), world.listed()), (vec![2], vec![1]));
    let run = world.run(JobName::AutoAcceptStale);
    assert_eq!(run.counts["expired"].as_u64(), Some(1));
    assert_eq!(world.state(&young), waiting());
    assert_eq!(world.state(&old), note());
    // A person can still take a flag back by hand. The card then is as new as before.
    let patch = RowPatch {
        type_: Some("person".into()),
        confirmed: Some(false),
        ..RowPatch::default()
    };
    world.store.patch(&young.id, &patch).unwrap();
    assert_eq!(world.listed(), [1]);
}

/// More cards that wait than a search brings hits. They are left out before anything counts places.
#[test]
fn cards_that_wait_take_no_place_in_any_search() {
    for hybrid in [false, true] {
        let recall = json!({"dedup":false,"hybridEnabled":hybrid});
        let world = World::with(json!({}), json!({"recall":recall}));
        let mut cards = (100..145)
            .map(|number| world.typed(number, 1, "person"))
            .collect::<Vec<_>>();
        cards.push(world.card(1, 1, "fakt"));
        cards.push(world.typed(2, 30, "person"));
        world.store.upsert(&cards).unwrap();
        assert_eq!(world.recalled(), [1, 2], "hybrid: {hybrid}");
    }
}

#[test]
fn recall_says_which_card_is_disputed() {
    let world = World::new(json!({}));
    alike(&world);
    let text = world.recall();
    assert_eq!(numbers(&text), [1, 2, 4]);
    let said = r#"epistemic="disputed" action="review_required""#;
    assert_eq!(text.matches(said).count(), 1, "{text}");
    assert_eq!(text.matches("action=").count(), 1, "{text}");
}

/// A section of the private knowledge file is read as long as its card may be. It says nothing about a
/// doubt, so a disputed card has none.
#[test]
fn knowledge_from_a_card_goes_with_the_card() {
    use crate::{context::RequestContext, recall::tombstone_mask::TombstoneMask};
    let world = World::new(json!({}));
    let cards = [1, 2, 3].map(|number| world.card(number, 5, "fakt"));
    world.put(&[&cards[0], &cards[1], &cards[2]]);
    let request = RequestContext::build(&world.principal(), &user(), world.host.as_ref()).unwrap();
    let dir = world
        .base()
        .join(crate::recall::knowledge::PRIVATE_ROOT)
        .join(private_key(&request).unwrap());
    fs::create_dir_all(&dir).unwrap();
    let sections = cards.iter().map(|card| {
        let (id, text) = (&card.id, &card.text);
        format!("## 2026-01-13 · {id}\n\n> {text}\n\n")
    });
    fs::write(dir.join("KNOWLEDGE.md"), sections.collect::<String>()).unwrap();
    let embedder = world.engine.embedding.pipeline_embedder();
    let query = embedder
        .embed(&["archive".to_owned()], EmbedKind::Query, &Cancel::never())
        .unwrap();
    let read = || {
        let mask = TombstoneMask::for_recall(&world.base(), NOW);
        let hits = crate::recall::knowledge::search_private(
            &request,
            &query[0],
            embedder.as_ref(),
            (-1., 10),
            &Cancel::never(),
            (&world.store, &mask, NOW),
            None,
        );
        numbers(&hits.into_iter().map(|hit| hit.text).collect::<String>())
    };
    assert_eq!(read(), [1, 2, 3]);
    let disputed = RowPatch {
        epistemic_status: Some("disputed".into()),
        ..RowPatch::default()
    };
    world.store.patch(&cards[0].id, &disputed).unwrap();
    let critical = RowPatch {
        type_: Some("person".into()),
        ..RowPatch::default()
    };
    world.store.patch(&cards[1].id, &critical).unwrap();
    assert_eq!(read(), [3]);
}

/// A pattern and a copy in the knowledge file of the workspace name a card by its ID. Made before anybody
/// knew its type, they wait with it and come back with it. What somebody wrote below the copy stays.
#[test]
fn what_was_made_from_a_card_waits_with_it() {
    let world = World::new(json!({}));
    let mut cards = [1, 2, 3, 4].map(|number| world.card(number, 5, "fakt"));
    cards[3] = world.card(4, 5, "person");
    world.put(&cards.each_ref());
    let members = cards.each_ref().map(|card| &card.id);
    let pattern = json!({"id":"pattern","scope":"agent_private","agentId":"alpha",
        "workspaceKey":world.workspace(),"ownerUserId":harness_user_principal("person"),
        "patternName":"ArchivePattern","description":"What the four have in common",
        "patternKey":"archive","relatedTopics":["archive"],"participants":[],"memberCount":4,
        "memberIds":members,"confidence":1,"trend":"neu","previousPatternId":null,
        "createdAt":"2026-01-13T12:00:00Z"});
    let layout = crate::neo::merged::Layout::for_key(&world.workspace());
    let neo = world.base().join("_neo/workspaces").join(layout.canonical);
    crate::store::paths::secure_dir(&neo).unwrap();
    fs::write(neo.join("pattern-analysis.jsonl"), format!("{pattern}\n")).unwrap();
    let memory = world.temp.path().join("memory");
    fs::create_dir(&memory).unwrap();
    let section = format!(
        "## 2026-01-13 · {}\n\n> PromotedCopy of the fourth\n\nHandwritten remark below it\n",
        members[3]
    );
    fs::write(memory.join("KNOWLEDGE.md"), section).unwrap();
    let shown = || {
        let text = world.recall();
        ["ArchivePattern", "PromotedCopy", "Handwritten"].map(|part| text.contains(part))
    };
    assert_eq!(shown(), [true; 3], "no type yet");
    world.classify();
    assert_eq!(world.recalled(), [1, 2, 3]);
    assert_eq!(shown(), [false, false, true]);
    world.host.set_now_ms(NOW + DAY);
    assert_eq!(shown(), [true; 3]);
}

/// Recall can read an older table as well. The copy of a card there does not know that its person is asked.
#[test]
fn an_older_copy_in_another_table_waits_with_the_card() {
    let world = World::with(
        json!({}),
        json!({"recall":{"dedup":false},"namespaces":{"activeWriteNamespace":"current",
            "legacyReadOnlyNamespaces":["older"],"crossNamespaceRecall":true}}),
    );
    let cards = [world.card(1, 5, "fakt"), world.card(2, 5, "person")];
    world.put(&cards.each_ref());
    let space = world.engine.embedding().identities().remove(0);
    let older = world.base().join("older/alpha");
    let older = Store::create(&older, &space.space.unwrap(), 384).unwrap();
    older.upsert(&cards).unwrap();
    assert_eq!(world.recalled(), [1, 2], "no type yet");
    world.classify();
    assert_eq!(older.get(&cards[1].id).unwrap().unwrap().type_, "memory");
    assert_eq!(world.recalled(), [1]);
    world.decide(&cards[1], true).unwrap();
    assert_eq!(world.recalled(), [1, 2]);
}

/// Nobody else is shown what its person has not confirmed. Afterwards it takes their word for each card.
#[test]
fn a_card_that_waits_is_not_shared_and_a_confirmed_one_only_when_told() {
    let world = World::new(json!({}));
    let card = world.typed(1, 1, "geburtstag");
    world.put(&[&card]);
    let share = |allow: bool| {
        let request = json!({"p":world.principal(),"a":user(),"id":card.id,"target":"user",
            "opts":{"allowSensitive":allow}});
        methods::dispatch(
            &world.engine,
            "engine.memory.share",
            &request,
            &Cancel::never(),
        )
        .map_err(|error| format!("{error:?}"))
    };
    for allow in [false, true] {
        let refused = share(allow).unwrap_err();
        assert!(refused.contains("denied"), "{refused}");
    }
    world.decide(&card, true).unwrap();
    let refused = share(false).unwrap_err();
    assert!(refused.contains("approval-required"), "{refused}");
    assert!(share(true).unwrap()["sharedId"].is_string());
}

/// Whoever corrects a card has not confirmed it: the new version waits for the answer to the old one.
#[test]
fn a_corrected_card_waits_as_long_as_the_one_it_replaces() {
    let world = World::new(json!({"lookbackHours":72}));
    let card = world.card(1, 50, "person");
    world.put(&[&card]);
    world.classify();
    world.host.set_now_ms(NOW + 5 * HOUR);
    let request = json!({"p":world.principal(),"a":user(),"id":card.id,
        "newText":"Card 2 [person] of the synthetic project archive."});
    let method = "engine.memory.correct";
    methods::dispatch(&world.engine, method, &request, &Cancel::never()).unwrap();
    let listed = || {
        let texts = world.list().into_iter().filter_map(|(_, text)| text);
        numbers(&texts.collect::<String>())
    };
    assert_eq!((world.recalled(), listed()), (vec![], vec![2]));
    world.host.set_now_ms(NOW + DAY - 1);
    assert_eq!((world.recalled(), listed()), (vec![], vec![2]));
    world.host.set_now_ms(NOW + DAY);
    assert_eq!((world.recalled(), listed()), (vec![2], vec![]));
}
