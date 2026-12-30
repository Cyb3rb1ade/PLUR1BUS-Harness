//! Every message has one light dream, whatever comes between two runs: real captures, real runs and
//! a model that answers, refuses or is away.
use super::*;
use crate::contract::HostError;
use std::{
    collections::BTreeSet,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

/// What only the first call for a dream asks for.
const INSIGHTS: &str = "JSON-Liste";
type Ended = (JobOutcome, Option<String>);

fn ended(outcome: JobOutcome, reason: &str) -> Ended {
    (outcome, Some(reason.into()))
}

/// No two dreams tell the same: the diary takes a text only once.
fn dreamer() -> impl Fn(&str) -> Option<String> + Send + Sync {
    const PLACES: [&str; 14] = [
        "am Hafen",
        "auf dem Dachboden",
        "im Bahnhof",
        "an der Mühle",
        "im Gewächshaus",
        "auf der Brücke",
        "im Leuchtturm",
        "am Steinbruch",
        "im Weinkeller",
        "auf dem Markt",
        "an der Schleuse",
        "im Zirkuszelt",
        "auf der Lichtung",
        "im Turmzimmer",
    ];
    let told = AtomicUsize::new(0);
    move |prompt| {
        if prompt.contains(INSIGHTS) {
            return Some(r#"["The person keeps an archive with many shelves in it."]"#.into());
        }
        let place = PLACES[told.fetch_add(1, Ordering::SeqCst)];
        Some(format!(
            "Der Regen fällt leise, und {place} leuchtet ein Fenster, das niemand geöffnet hat."
        ))
    }
}

impl World {
    /// From now on this model answers; `None` is no answer.
    fn model(&mut self, reply: impl Fn(&str) -> Option<String> + Send + Sync + 'static) {
        let (heard, first) = (self.prompts.clone(), self.meanwhile.clone());
        self.completion = Arc::new(move |_, params, _| {
            let said: String = params
                .messages
                .iter()
                .map(|part| part.content.as_str())
                .collect();
            heard.lock().unwrap().push(said.clone());
            let act = first.lock().unwrap().take();
            if let Some(act) = act {
                act();
            }
            let text = reply(&said).ok_or(HostError::Unavailable)?;
            Ok(LlmResult {
                text,
                model: None,
                usage: None,
            })
        });
        self.restart();
    }
    fn light(&self) -> Ended {
        let run = self.run(JobName::LightDream);
        (run.outcome, run.reason)
    }
    fn says(&self, run: &str, chat: &str, said: &[(&str, &str)]) {
        let said: Vec<_> = said
            .iter()
            .map(|(role, text)| (*role, (*text).to_owned()))
            .collect();
        let mut turn = turn_of(self.root(), run, &said);
        turn.session_key = Some(format!("agent:agent:{chat}"));
        capture(&self.engine, turn);
    }
    fn turns(&self) -> Vec<Value> {
        lines(&journal(self.root(), "turn-journal.jsonl"))
    }
    /// The messages in the journal, of this chat or of all.
    fn ids(&self, chat: &str) -> Vec<String> {
        let mut seen = BTreeSet::new();
        self.turns()
            .iter()
            .filter(|row| row["sessionId"].as_str().unwrap().ends_with(chat))
            .map(|row| row["id"].as_str().unwrap().to_owned())
            .filter(|id| seen.insert(id.clone()))
            .collect()
    }
    /// The messages of each dream.
    fn told(&self) -> Vec<Vec<String>> {
        records(self.root())
            .iter()
            .map(|record| serde_json::from_value(record["sourceTurnIds"].clone()).unwrap())
            .collect()
    }
    fn diary_file(&self) -> PathBuf {
        let workspace = self.host.workspace_dir(&"agent".parse().unwrap());
        workspace.unwrap().unwrap().join("DREAMS.md")
    }
    /// Each of these messages is in one dream, and each dream is once in the diary and once among
    /// the cards.
    fn has_told_once(&self, messages: &[String]) {
        let mut told: Vec<_> = self.told().into_iter().flatten().collect();
        let mut messages = messages.to_vec();
        told.sort();
        messages.sort();
        assert_eq!(told, messages);
        let diary = fs::read_to_string(self.diary_file()).unwrap();
        let mut texts: Vec<_> = dreams(self.root())
            .into_iter()
            .map(|row| row.text)
            .collect();
        let mut narratives = Vec::new();
        for record in records(self.root()) {
            let narrative = record["narrative"].as_str().unwrap().to_owned();
            assert_eq!(diary.matches(&narrative).count(), 1, "{narrative}");
            narratives.push(narrative);
        }
        texts.sort();
        narratives.sort();
        assert_eq!(texts, narratives);
    }
    /// The journal without its first rows, as the cap leaves it.
    fn cut(&self, rows: usize) {
        let path = journal(self.root(), "turn-journal.jsonl");
        let left: String = self.turns()[rows..]
            .iter()
            .map(|row| format!("{row}\n"))
            .collect();
        fs::write(path, left).unwrap();
    }
    /// Rows as a capture writes them, without the time a capture takes. The person begins.
    fn add(&self, chat: &str, number: usize) -> Vec<String> {
        let (rows, now) = (self.turns(), self.host.now_ms());
        let said_by = |role: &str| rows.iter().find(|row| row["role"] == role).unwrap();
        let roles = [said_by("user"), said_by("assistant")];
        let path = journal(self.root(), "turn-journal.jsonl");
        let mut text = fs::read_to_string(&path).unwrap();
        let mut ids = Vec::new();
        for at in 0..number {
            let mut row = roles[at % 2].clone();
            let id = format!("turn-{chat}-{at}");
            let said = format!("Message {at} of the chat {chat} about the shelves.");
            row["id"] = json!(id);
            row["sessionId"] = json!(format!("agent:agent:{chat}"));
            row["content"] = json!(said);
            row["createdAt"] = json!(now - 60_000 + at as i64);
            text.push_str(&format!("{row}\n"));
            ids.push(id);
        }
        fs::write(path, text).unwrap();
        ids
    }
}

/// A new message, the same conversation or another one, a restart, rows that were written anew and
/// a journal that was cut: none of it brings a message back or leaves one out.
#[test]
fn a_message_is_dreamt_once_whatever_comes_between_the_runs() {
    let mut world = world("Vogelbeerspeicher", false);
    world.model(dreamer());
    let nothing_new = ended(JobOutcome::Skipped, "already_completed");
    assert_eq!(world.light(), (JobOutcome::Completed, None));
    world.has_told_once(&world.ids(""));
    assert_eq!(world.told().len(), 1);
    assert_eq!(world.light(), nothing_new);

    world.later(HOUR);
    let more = [("user", "Der Zaun am Hafen ist morgen fertig.")];
    world.says("run-c", "main", &more);
    assert_eq!(world.light(), (JobOutcome::Completed, None));
    world.has_told_once(&world.ids(""));
    assert_eq!(world.told()[1].len(), 1);

    // The drain writes the rows of the messages anew.
    let before = world.turns().len();
    world.run(JobName::EmbeddingDrain);
    assert!(world.turns().len() > before);
    world.restart();
    assert_eq!(world.light(), nothing_new);

    // The person writes in another chat, and once more in the first one.
    world.later(HOUR);
    let other = [
        ("user", "Der Zug nach Bern hat acht Wagen."),
        ("assistant", "Dann nehmen wir den vorderen."),
    ];
    world.says("run-d", "other", &other);
    world.later(HOUR);
    let more = [("user", "Die Leiter steht im Schuppen.")];
    world.says("run-e", "main", &more);
    world.prompts.lock().unwrap().clear();
    assert_eq!(world.light(), (JobOutcome::Completed, None));
    world.has_told_once(&world.ids(""));
    let last = vec![world.ids("main")[9].clone()];
    assert_eq!(world.told()[2..], [world.ids("other"), last]);
    for prompt in world.prompts.lock().unwrap().iter() {
        assert!(!(prompt.contains("Bern") && prompt.contains("Leiter")));
    }

    let all = world.ids("");
    world.cut(5);
    world.restart();
    assert_eq!(world.light(), nothing_new);
    world.has_told_once(&all);
    let late = world.add("main", 1);
    assert_eq!(world.light(), (JobOutcome::Completed, None));
    world.has_told_once(&[all, late].concat());
    world.engine.close(None).unwrap();
}

/// More than one dream holds, and more dreams than one run makes: the rest waits, in its order.
#[test]
fn what_is_too_much_for_one_dream_or_one_run_waits() {
    let mut world = world("Maulbeerspeicher", false);
    world.model(dreamer());
    let mut all = world.ids("");
    let long = world.add("long", 45);
    all.extend(long.iter().cloned());
    let parts: Vec<_> = long.chunks(20).map(<[String]>::to_vec).collect();
    all.extend((0..5).flat_map(|chat| world.add(&format!("short-{chat}"), 1)));
    let mut runs = 0;
    loop {
        let before = world.told().len();
        let end = world.light();
        runs += 1;
        let made = world.told().len() - before;
        assert!((1..=8).contains(&made), "{made}");
        if end == (JobOutcome::Completed, None) {
            break;
        }
        assert_eq!(end, ended(JobOutcome::Incomplete, "more_to_dream"));
    }
    assert!(runs > 1);
    let told = world.told();
    assert_eq!(told.len(), 9);
    let of_long: Vec<_> = told
        .iter()
        .filter(|ids| ids[0].contains("long"))
        .cloned()
        .collect();
    assert_eq!(of_long, parts);
    world.has_told_once(&all);
    world.engine.close(None).unwrap();
}

/// The model is away for days, for the first question or for the second one. Nothing is written in
/// its place and nothing is given up, and then all of it is dreamt, once.
#[test]
fn a_model_that_is_away_costs_no_message() {
    for insights in [true, false] {
        let mut world = world("Schneebeerspeicher", false);
        let away = Arc::new(AtomicBool::new(true));
        let (asleep, dreamer) = (away.clone(), dreamer());
        world.model(move |prompt| {
            let silent = asleep.load(Ordering::SeqCst) && prompt.contains(INSIGHTS) == insights;
            (!silent).then(|| dreamer(prompt)).flatten()
        });
        let reason = match insights {
            true => "insights_unavailable",
            false => "narrative_unavailable",
        };
        for _ in 0..5 {
            assert_eq!(world.light(), ended(JobOutcome::Incomplete, reason));
            world.later(30 * HOUR);
        }
        assert!(records(world.root()).is_empty() && dreams(world.root()).is_empty());
        assert!(!world.diary_file().exists());
        away.store(false, Ordering::SeqCst);
        assert_eq!(world.light(), (JobOutcome::Completed, None));
        world.has_told_once(&world.ids(""));
        assert_eq!(world.told().len(), 1);
        world.engine.close(None).unwrap();
    }
}

/// The first call of a run finds the model asleep. It is asked again after the others.
#[test]
fn a_model_that_wakes_up_with_the_first_call_misses_nothing() {
    let mut world = world("Heidelbeerspeicher", false);
    let (calls, dreamer) = (AtomicUsize::new(0), dreamer());
    world.model(move |prompt| {
        let first = calls.fetch_add(1, Ordering::SeqCst) == 0;
        (!first).then(|| dreamer(prompt)).flatten()
    });
    world.later(HOUR);
    let other = [("user", "Der Zug nach Bern hat acht Wagen.")];
    world.says("run-c", "other", &other);
    assert_eq!(world.light(), (JobOutcome::Completed, None));
    assert_eq!(world.told(), [world.ids("other"), world.ids("main")]);
    world.has_told_once(&world.ids(""));
    world.engine.close(None).unwrap();
}

/// What the model never makes a dream of is given up after the third time, and the other
/// conversations do not wait for it.
#[test]
fn messages_that_a_model_refuses_hold_nothing_back() {
    let mut world = world("Preiselbeerspeicher", false);
    let (marker, dreamer) = (world.marker, dreamer());
    world.model(
        move |prompt| match (prompt.contains(marker), prompt.contains(INSIGHTS)) {
            (true, true) => Some(json!([format!("Der {marker} ist immer blau.")]).to_string()),
            (true, false) => Some("Zu kurz.".into()),
            _ => dreamer(prompt),
        },
    );
    world.later(HOUR);
    let other = [("user", "Der Zug nach Bern hat acht Wagen.")];
    world.says("run-c", "other", &other);
    let rejected = "dream_content_rejected";
    let given_up = format!("abandoned_after_retries:{rejected}");
    for end in [
        ended(JobOutcome::Incomplete, rejected),
        ended(JobOutcome::Incomplete, rejected),
        ended(JobOutcome::Abandoned, &given_up),
        ended(JobOutcome::Skipped, "already_abandoned"),
    ] {
        assert_eq!(world.light(), end);
        assert_eq!(world.told(), [world.ids("other")]);
        world.later(4 * HOUR);
    }
    let third = [("user", "Die Leiter steht im Schuppen.")];
    world.says("run-d", "third", &third);
    assert_eq!(world.light(), (JobOutcome::Completed, None));
    world.has_told_once(&[world.ids("other"), world.ids("third")].concat());
    world.engine.close(None).unwrap();
}

/// The process ends after the dream is in the journal, before it is in the diary and among the
/// cards. The next run finishes it, also when somebody talked on and the journal was cut. It does
/// not dream of the same messages again.
#[test]
fn a_dream_that_was_left_half_done_is_finished() {
    for cut in [false, true] {
        let mut world = world("Brombeerspeicher", false);
        world.model(dreamer());
        let diary = world.diary_file();
        fs::create_dir(&diary).unwrap();
        assert_eq!(world.light().0, JobOutcome::Failed);
        assert_eq!(records(world.root()).len(), 1);
        assert!(dreams(world.root()).is_empty());
        fs::remove_dir(&diary).unwrap();
        world.later(HOUR);
        let more = [("user", "Die Leiter steht im Schuppen.")];
        world.says("run-c", "main", &more);
        let all = world.ids("");
        if cut {
            world.cut(5);
        }
        world.restart();
        assert_eq!(world.light(), (JobOutcome::Completed, None));
        assert_eq!(world.told().len(), 2);
        world.has_told_once(&all);
        let again = ended(JobOutcome::Skipped, "already_completed");
        assert_eq!(world.light(), again);
        world.engine.close(None).unwrap();
    }
}

/// A message is forgotten before such a dream is finished. Nobody hears of that one, and the other
/// messages in it get a new dream.
#[test]
fn a_half_done_dream_of_a_forgotten_message_is_lost() {
    let mut world = world("Stachelbeerspeicher", false);
    world.model(dreamer());
    let diary = world.diary_file();
    fs::create_dir(&diary).unwrap();
    assert_eq!(world.light().0, JobOutcome::Failed);
    fs::remove_dir(&diary).unwrap();
    world.forget();
    assert_eq!(world.light(), (JobOutcome::Completed, None));
    let [lost, told] = records(world.root()).try_into().unwrap();
    let (before, after) = (&world.told()[0], &world.told()[1]);
    assert_eq!((before.len(), after.len()), (8, 7));
    assert!(after.iter().all(|id| before.contains(id)));
    let [card] = dreams(world.root()).try_into().unwrap();
    assert_eq!(told["narrative"], card.text);
    let diary = fs::read_to_string(diary).unwrap();
    assert!(diary.contains(told["narrative"].as_str().unwrap()));
    assert!(!diary.contains(lost["narrative"].as_str().unwrap()));
    let again = ended(JobOutcome::Skipped, "already_completed");
    assert_eq!(world.light(), again);
    world.engine.close(None).unwrap();
}

/// The process ends with the answer, before anything is written: nobody knows of that dream, and
/// the messages are still open.
#[test]
fn a_run_that_ends_with_the_answer_leaves_the_messages_open() {
    let mut world = world("Himbeerspeicher", false);
    world.model(dreamer());
    let cancel = Cancel::never();
    let stop = cancel.clone();
    *world.meanwhile.lock().unwrap() = Some(Box::new(move || stop.cancel()));
    let caller = user_turn_value(world.root(), "owner-a", "job");
    let authority = JobAuthority::from_host(
        world.host.as_ref(),
        JobName::LightDream,
        &"agent".parse().unwrap(),
        serde_json::from_value(caller["principal"].clone()).unwrap(),
        serde_json::from_value(json!({"origin":"cron","background":true})).unwrap(),
        crate::context::RouteVocabulary::shared(),
    )
    .unwrap();
    let options: RunOptions = serde_json::from_value(json!({"trigger":"harness"})).unwrap();
    let run = world.engine.run_authorized_job(authority, options, &cancel);
    assert!(run.is_err() || run.unwrap().outcome == JobOutcome::Failed);
    assert_eq!(world.prompts.lock().unwrap().len(), 1);
    assert!(records(world.root()).is_empty());
    world.restart();
    assert_eq!(world.light(), (JobOutcome::Completed, None));
    world.has_told_once(&world.ids(""));
    world.engine.close(None).unwrap();
}
