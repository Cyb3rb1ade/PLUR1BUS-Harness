//! RS2-6: a dream that tells something confidential gets into no diary, and one that was made of something
//! confidential into none that every chat can open. The dream itself is kept, and each run says the same.
use super::*;

/// The rules call this confidential.
const SECRET: &str = "Im Traum lag im stillen Garten eine Diagnose auf dem Weg aus Glas.";
/// And this harmless.
const HARMLESS: &str = "Im stillen Garten fällt der Regen auf einen Weg aus blauem Glas.";
const WITHHELD: Option<&str> = Some("diary_confidential");

impl World {
    /// From now on every dream tells this. Everything else is answered as before.
    fn dreams_of(&mut self, story: &'static str) {
        let (marker, heard) = (self.marker, self.prompts.clone());
        self.completion = Arc::new(move |_, params, _| {
            let said: Vec<_> = params
                .messages
                .iter()
                .map(|part| part.content.clone())
                .collect();
            let text = answer(&said.join("\n"), marker);
            heard.lock().unwrap().extend(said);
            let text = match text == HARMLESS {
                true => story.to_owned(),
                false => text,
            };
            Ok(LlmResult {
                text,
                model: None,
                usage: None,
            })
        });
        self.restart();
    }
    /// The last run was cut off before it was recorded, so the next one goes on from the record of the dream.
    fn cut_off(&mut self) {
        fs::remove_dir_all(self.root().join("db/_jobs")).unwrap();
        self.restart();
        self.prompts.lock().unwrap().clear();
    }
    /// Another value in one column of a card.
    fn set(&self, id: &str, column: &str, value: &str) {
        let table = self.root().join("db/current/agent");
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let database = lancedb::connect(table.to_str().unwrap()).execute().await;
            let table = database.unwrap().open_table("memories").execute().await;
            let update = table.unwrap().update().only_if(format!("id = '{id}'"));
            let update = update.column(column, format!("'{value}'"));
            update.execute().await.unwrap();
        });
    }
}

/// Whether it is written for the person or into the workspace, by the first run or by one that goes on.
#[test]
fn a_confidential_dream_is_kept_and_gets_into_no_diary() {
    for job in [JobName::LightDream, JobName::RemDream] {
        for private in [true, false] {
            let mut world = world("Maulbeerspeicher", false);
            world.dreams_of(SECRET);
            if job == JobName::RemDream {
                world.later(7 * DAY);
            }
            for resumed in [false, true] {
                let case = format!("{job} private={private} resumed={resumed}");
                if resumed {
                    world.cut_off();
                }
                let run = world.run_into(job, private);
                assert_eq!(run.outcome, JobOutcome::Completed, "{case}: {run:?}");
                assert_eq!(run.reason.as_deref(), WITHHELD, "{case}");
                assert!(run.diary.is_none(), "{case}");
                assert_eq!(diaries(world.root()), [""; 0], "{case}");
                let events = format!("{:?}", world.host.events());
                assert!(!events.contains("dream.completed"), "{case}");
                let kept = dreams(world.root());
                assert_eq!(kept.len(), 1, "{case}");
                assert_eq!(kept[0].text, SECRET, "{case}");
                assert_eq!(run.counts["dreamMemoriesStored"].as_u64(), Some(1));
                assert_eq!(world.prompts.lock().unwrap().is_empty(), resumed, "{case}");
            }
            world.engine.close(None).unwrap();
        }
    }
}

/// The dreams of these tests tell something harmless. The workspace gets it only if every source is harmless
/// too, and the person, who said all of it, always.
fn assert_kept_from_the_workspace(world: &mut World, job: JobName, case: &str) {
    let before = diaries(world.root()).len();
    let run = world.run_into(job, false);
    assert_eq!(run.outcome, JobOutcome::Completed, "{case}: {run:?}");
    assert_eq!(run.reason.as_deref(), WITHHELD, "{case}");
    assert!(run.diary.is_none(), "{case}");
    assert_eq!(diaries(world.root()).len(), before, "{case}");
    world.cut_off();
}
fn assert_written(world: &mut World, job: JobName, private: bool) {
    let run = world.run_into(job, private);
    assert_eq!(run.outcome, JobOutcome::Completed, "{run:?}");
    assert_eq!(run.reason, None);
    assert!(run.diary.unwrap().written);
    assert!(text(&world.diary(private)).contains(HARMLESS));
    world.cut_off();
}

/// The confidential part stands at the end of a long message, of which the dream sees only the beginning.
#[test]
fn a_light_dream_of_a_confidential_message_stays_out_of_the_workspace() {
    let mut world = world("Rhabarberspeicher", false);
    let long = "Der Zaun am Hafen ist morgen fertig. ".repeat(12);
    let said = [("user", format!("{long}Danach habe ich einen Arzttermin."))];
    capture(&world.engine, turn_of(world.root(), "run-secret", &said));
    assert_kept_from_the_workspace(&mut world, JobName::LightDream, "message");
    assert_written(&mut world, JobName::LightDream, true);
    // The next night the message is too old for a dream.
    world.later(2 * DAY);
    let said = [("user", "Der Zaun am Hafen ist morgen fertig.".to_owned())];
    capture(&world.engine, turn_of(world.root(), "run-later", &said));
    assert_written(&mut world, JobName::LightDream, false);
    world.engine.close(None).unwrap();
}

/// By what a card says, by the level of its row, by a verdict that came over from a plugin, by one about the
/// version before, and while the verdicts cannot be read and nobody can tell.
#[test]
fn a_rem_dream_of_a_confidential_card_stays_out_of_the_workspace() {
    let mut told = world("Vogelmierenspeicher", false);
    let mut card = rows(told.root(), "agent").remove(0);
    card.text = "Der Arzttermin steht im Archiv auf einem Etikett.".into();
    told.table().upsert(&[card]).unwrap();
    told.later(7 * DAY);
    assert_kept_from_the_workspace(&mut told, JobName::RemDream, "text");
    told.engine.close(None).unwrap();

    let mut world = world("Johannisbeerspeicher", false);
    let card = rows(world.root(), "agent").remove(0).id;
    world.later(7 * DAY);
    let place = world.root().join("db/_sensitivity");
    fs::create_dir_all(&place).unwrap();
    let judge = |id: &str| {
        let line = json!({"id":id,"sensitivity":"confidential","at":1});
        fs::write(place.join("verdicts.jsonl"), format!("{line}\n")).unwrap();
    };
    let job = JobName::RemDream;
    world.set(&card, "sensitivity", "confidential");
    assert_kept_from_the_workspace(&mut world, job, "level");
    world.set(&card, "sensitivity", "");
    judge(&card);
    assert_kept_from_the_workspace(&mut world, job, "verdict");
    let earlier = uuid::Uuid::from_u128(42).to_string();
    judge(&earlier);
    world.set(&card, "previousVersion", &earlier);
    assert_kept_from_the_workspace(&mut world, job, "version before");
    world.set(&card, "previousVersion", "");
    fs::remove_file(place.join("verdicts.jsonl")).unwrap();
    fs::create_dir(place.join("verdicts.jsonl")).unwrap();
    assert_kept_from_the_workspace(&mut world, job, "unreadable");
    assert_written(&mut world, job, true);
    fs::remove_dir(place.join("verdicts.jsonl")).unwrap();
    assert_written(&mut world, job, false);
    world.engine.close(None).unwrap();
}
