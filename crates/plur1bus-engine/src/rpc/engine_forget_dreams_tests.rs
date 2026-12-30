//! A dream goes with what it was made of: real captures, real dreams, a real
//! `engine.memory.forget`, and then everybody who reads cards.
use super::*;
use crate::store::RowPatch;

/// What every dream says here (`answer`).
const TOLD: &str = "Weg aus blauem Glas";
const DAY: i64 = 24 * HOUR;

fn dreams(root: &Path) -> Vec<MemoryRow> {
    let mut dreams: Vec<_> = rows(root, "agent")
        .into_iter()
        .filter(|row| row.memory_class == "dream")
        .collect();
    dreams.sort_by_key(|row| row.created_at.as_i64());
    dreams
}
fn records(root: &Path) -> Vec<Value> {
    lines(&journal(root, "dream-diary.jsonl"))
}
fn registry(root: &Path) -> PathBuf {
    let registry = TombstoneRegistry::new(&root.join("db"), "agent").unwrap();
    registry.path().to_owned()
}
/// What each line of the registry says about dreams.
fn named(root: &Path) -> Vec<Value> {
    let rows = lines(&registry(root)).into_iter();
    rows.map(|row| row["refs"]["neo"]["dreams"].clone())
        .collect()
}

impl World {
    fn dream(&self, job: JobName) -> MemoryRow {
        let before = dreams(self.root()).len();
        let run = self.run(job);
        assert_eq!(run.outcome, JobOutcome::Completed, "{run:?}");
        let mut dreams = dreams(self.root());
        assert_eq!(dreams.len(), before + 1, "{run:?}");
        dreams.pop().unwrap()
    }
    fn later(&self, time: i64) {
        self.host.set_now_ms(self.host.now_ms() + time);
    }
    fn asks(&self, method: &str, request: Value) -> Result<Value, String> {
        let caller = user_turn_value(self.root(), "owner-a", "caller");
        let mut request = request;
        request["p"] = caller["principal"].clone();
        request["a"] = caller["agent"].clone();
        methods::dispatch(&self.engine, method, &request, &Cancel::never())
            .map_err(|error| format!("{error:?}"))
    }
    fn recalls(&self, text: &str) -> bool {
        let caller = user_turn_value(self.root(), "owner-a", "caller");
        let recalled = methods::dispatch(
            &self.engine,
            "engine.recall",
            &json!({"query":{"query":"Was war mit dem Garten, dem Regen und dem Glas?",
                "principal":caller["principal"],"agent":{"origin":"user","background":false}},
                "options":{"reranker":"off"}}),
            &Cancel::never(),
        )
        .unwrap();
        recalled["blocks"].to_string().contains(text)
    }
    /// A dream is weak: without the cards that recall prefers it is among those that come.
    /// The card that is forgotten here ([`World::forget`]) stays.
    fn without_others(&self) {
        let table = self.table();
        let patch = RowPatch {
            status: Some("archived".into()),
            ..RowPatch::default()
        };
        for row in rows(self.root(), "agent") {
            let kept = row.text.contains("number 12") && !row.text.contains(self.marker);
            if row.memory_class != "dream" && !kept {
                table.patch(&row.id, &patch).unwrap();
            }
        }
    }
    /// Listed and shown, or neither, and then it cannot be corrected either.
    fn sees(&self, card: &MemoryRow) -> bool {
        let id = json!({"id":card.id});
        let listed = self
            .asks("engine.memory.list", json!({"q":{"since":1,"limit":100}}))
            .unwrap();
        let listed = listed.to_string().contains(&card.id);
        let shown = self.asks("engine.memory.show", id.clone()).is_ok();
        assert_eq!(listed, shown, "{}", card.summary);
        if !shown {
            let correction = json!({"id":card.id,"newText":"Anders."});
            let corrected = self.asks("engine.memory.correct", correction);
            assert!(corrected.is_err_and(|error| error.contains("not-found")));
        }
        shown
    }
    fn table(&self) -> Store {
        Store::open(
            &self.root().join("db/current/agent"),
            OpenMode::ReadWrite,
            None,
        )
        .unwrap()
    }
    /// The registry without what this version adds to it, or as the Node plugin writes it.
    fn as_before(&self, plugin: bool) {
        let path = registry(self.root());
        let rows: String = lines(&path)
            .into_iter()
            .map(|mut row| {
                if plugin {
                    row["refs"] = json!({});
                } else {
                    row["refs"]["neo"].as_object_mut().unwrap().remove("dreams");
                }
                format!("{row}\n")
            })
            .collect();
        fs::write(path, rows).unwrap();
    }
}

/// Light dreams and REM dreams alike, in recall, the list and the card itself. A dream of
/// other messages stays.
#[test]
fn a_dream_goes_with_what_it_was_made_of() {
    for job in [JobName::LightDream, JobName::RemDream] {
        let world = world("Feigenspeicher", false);
        if job == JobName::RemDream {
            world.later(7 * DAY);
        }
        let dream = world.dream(job);
        assert!(dream.text.contains(TOLD));
        world.without_others();
        assert!(world.recalls(TOLD), "{job}");
        assert!(world.sees(&dream), "{job}");
        world.forget();
        assert!(!world.recalls(TOLD), "{job}");
        assert!(!world.sees(&dream), "{job}");
        // Hidden and not removed.
        let kept = dreams(world.root()).remove(0);
        assert_eq!((kept.text, kept.status), (dream.text, "active".into()));
        assert_eq!(named(world.root()), vec![json!([dream.id]); 2]);
        if job == JobName::LightDream {
            world.later(2 * DAY);
            let said = [("user", "Der Zaun am Hafen ist morgen fertig.".to_owned())];
            capture(&world.engine, turn_of(world.root(), "run-later", &said));
            let other = world.dream(job);
            assert!(world.sees(&other));
            assert!(world.recalls(TOLD));
        }
        world.engine.close(None).unwrap();
    }
}

/// The deletion is of an earlier version or of the Node plugin: the recovery pass names the
/// dreams, once. The other way round a deletion that is given up brings them back.
#[test]
fn a_dream_goes_with_an_earlier_deletion_and_comes_back_with_one_that_failed() {
    for plugin in [false, true] {
        let mut world = world("Pfirsichspeicher", false);
        let dream = world.dream(JobName::LightDream);
        world.without_others();
        world.forget();
        world.as_before(plugin);
        assert!(world.sees(&dream));
        assert!(world.recalls(TOLD));
        world.restart();
        engine_capture::ProcessCapture::open(&world.engine, &world.root().join("db")).unwrap();
        recovery_settled(&world.engine);
        assert!(!world.sees(&dream));
        assert!(!world.recalls(TOLD));
        let rows = lines(&registry(world.root()));
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[2]["purpose"], "refs");
        assert_eq!(rows[2]["refs"]["neo"]["dreams"], json!([dream.id]));
        if !plugin {
            // What was known stays as it was.
            let mut refs = rows[2]["refs"].clone();
            refs["neo"].as_object_mut().unwrap().remove("dreams");
            assert_eq!(refs, rows[1]["refs"]);
        }
        let after = fs::read(registry(world.root())).unwrap();
        world.restart();
        engine_capture::ProcessCapture::open(&world.engine, &world.root().join("db")).unwrap();
        recovery_settled(&world.engine);
        assert_eq!(fs::read(registry(world.root())).unwrap(), after);

        // An attempt hides as long as nobody knows how it ended.
        let mut tried = rows[0].clone();
        tried["refs"] = rows[2]["refs"].clone();
        fs::write(registry(world.root()), format!("{tried}\n")).unwrap();
        assert!(!world.sees(&dream));
        let mut failed = tried.clone();
        failed["status"] = json!("failed");
        fs::write(registry(world.root()), format!("{tried}\n{failed}\n")).unwrap();
        assert!(world.sees(&dream));
        assert!(world.recalls(TOLD));
        // Nor does anything else remember it: a backup from before knows of no deletion.
        fs::write(registry(world.root()), format!("{tried}\n")).unwrap();
        assert!(!world.sees(&dream));
        fs::remove_file(registry(world.root())).unwrap();
        assert!(world.sees(&dream));
        world.engine.close(None).unwrap();
    }
}

/// A light dream of an earlier version does not name its messages.
#[test]
fn an_earlier_light_dream_goes_by_its_time() {
    for hours in [1, 25] {
        let world = world("Mispelspeicher", false);
        world.later(HOUR);
        let dream = world.dream(JobName::LightDream);
        let path = journal(world.root(), "dream-diary.jsonl");
        let mut record = records(world.root()).remove(0);
        record.as_object_mut().unwrap().remove("sourceTurnIds");
        // The ID of the card does not depend on the time.
        record["atMs"] = json!(record["atMs"].as_i64().unwrap() + (hours - 1) * HOUR);
        fs::write(path, format!("{record}\n")).unwrap();
        world.forget();
        assert_eq!(world.sees(&dream), hours == 25);
        world.engine.close(None).unwrap();
    }
}

/// A corrected dream, a card that was merged from it, and the REM dream that used that card:
/// all rest on the forgotten message, and two cards that name each other end nowhere.
#[test]
fn what_was_made_of_a_dream_goes_with_it() {
    let world = world("Holunderspeicher", false);
    let dream = world.dream(JobName::LightDream);
    let corrected = world
        .asks(
            "engine.memory.correct",
            json!({"id":dream.id,"newText":"Der Garten im Traum war still und aus Glas."}),
        )
        .unwrap();
    let corrected = corrected["id"].as_str().unwrap().to_owned();
    // The Rust engine does not merge on its own yet; the Node plugin does.
    let other = card(world.root(), "owner-a", |row| row.text.contains("gelb"));
    let table = world.table();
    let merged = |id: &str, from: &str, back: &str| {
        let mut row = other.clone();
        row.id = id.into();
        row.text = format!("Die Etiketten sind gelb, der Garten war still ({id}).");
        row.merged_from = json!([from, "valid-time:0:0"]).to_string();
        row.previous_version = back.into();
        row
    };
    let ids = [11u128, 12].map(|id| uuid::Uuid::from_u128(id).to_string());
    let made = [
        merged(&ids[0], &corrected, &ids[1]),
        merged(&ids[1], &ids[0], ""),
    ];
    table.upsert(&made).unwrap();
    drop(table);
    world.later(7 * DAY);
    let rem = world.dream(JobName::RemDream);
    // Only the merged card leads from the message to this dream.
    let path = journal(world.root(), "dream-diary.jsonl");
    let mut lines = records(world.root());
    for pattern in lines[1]["patterns"].as_array_mut().unwrap() {
        assert!(pattern["memberIds"].to_string().contains(&ids[1]));
        pattern["memberIds"] = json!([ids[1]]);
    }
    let text: String = lines.iter().map(|row| format!("{row}\n")).collect();
    fs::write(path, text).unwrap();
    world.without_others();
    let patch = RowPatch {
        status: Some("active".into()),
        ..RowPatch::default()
    };
    for id in ids.iter().chain([&other.id]) {
        world.table().patch(id, &patch).unwrap();
    }
    let all = || {
        let rows = rows(world.root(), "agent").into_iter();
        let rows = rows.filter(|row| row.id == corrected || ids.contains(&row.id));
        rows.chain([rem.clone()]).collect::<Vec<_>>()
    };
    assert_eq!(all().len(), 4);
    let share = |id: &str| world.asks("engine.memory.share", json!({"id":id,"target":"user"}));
    let copy = share(&ids[1]).unwrap()["sharedId"].clone();
    let copy_is_shown = || world.asks("engine.memory.show", json!({"id":copy})).is_ok();
    assert!(copy_is_shown());
    assert!(all().iter().all(|card| world.sees(card)));
    assert!(world.recalls(TOLD));
    assert!(world.recalls("der Garten war still"));
    world.forget();
    assert!(!all().iter().any(|card| world.sees(card)));
    assert!(!world.recalls(TOLD));
    assert!(!world.recalls("der Garten war still"));
    // The card that was merged with the dream is still there itself.
    assert!(world.sees(&other));
    assert!(!copy_is_shown());
    assert!(share(&ids[0]).is_err_and(|error| error.contains("not-found")));
    assert!(share(&other.id).is_ok());
    let mut expected = vec![dream.id, corrected.clone(), rem.id.clone()];
    expected.extend(ids.clone());
    expected.sort();
    assert_eq!(named(world.root())[1], json!(expected));
    world.engine.close(None).unwrap();
}

/// The assistant repeated the message word for word, and only that is in the dream. If the run of
/// the card says which message it was, the repetition is another one and its dream stays. If
/// nobody knows, the wider rule hides the repetition, and the dream goes with it.
#[test]
fn a_dream_of_a_repetition_goes_only_with_the_wider_rule() {
    for certain in [true, false] {
        let marker = "Berberitzenspeicher";
        let mut world = world(marker, false);
        let whole = card(world.root(), "owner-a", |row| row.text == message(marker));
        // The first conversation has its own dream, or it would wait for the next one.
        world.dream(JobName::LightDream);
        world.later(2 * DAY);
        let said = [
            ("user", "Sag es bitte noch einmal.".to_owned()),
            ("assistant", message(marker)),
        ];
        capture(&world.engine, turn_of(world.root(), "run-again", &said));
        let dream = world.dream(JobName::LightDream);
        world.forget_card(&whole.id);
        assert!(world.sees(&dream));
        world.as_before(true);
        if !certain {
            forget_neo::without_runs(world.root());
        }
        world.restart();
        engine_capture::ProcessCapture::open(&world.engine, &world.root().join("db")).unwrap();
        recovery_settled(&world.engine);
        let row = lines(&registry(world.root())).remove(2);
        let how = if certain { "run" } else { "wide" };
        assert_eq!(row["refs"]["neo"]["match"], how);
        assert_eq!(world.sees(&dream), certain);
        world.engine.close(None).unwrap();
    }
}

/// The journal of the dreams is damaged: the message is named and the dreams wait. Then the
/// card is gone and nothing says when its message was: the earlier dream that names no message
/// goes, and that is counted.
#[test]
fn dreams_are_waited_for_and_taken_by_their_time_at_the_last() {
    use crate::ops::tombstone_refs::{MissingRefs, Run};
    let world = world("Sanddornspeicher", false);
    let root = world.root();
    world.later(HOUR);
    let dream = world.dream(JobName::LightDream);
    let path = journal(root, "dream-diary.jsonl");
    let mut record = records(root).remove(0);
    record.as_object_mut().unwrap().remove("sourceTurnIds");
    fs::write(&path, "{\"id\":\n").unwrap();
    world.forget();
    let row = lines(&registry(root)).remove(1);
    assert_eq!(row["refs"]["neo"]["match"], "run");
    assert_eq!(row["refs"]["neo"]["dreams"], Value::Null);
    let stores = world.engine.live_stores.recall_pools().unwrap();
    let missing = MissingRefs::new(root.join("db"), root.join("db/_neo"), stores);
    let make_up = || missing.make_up(&Cancel::never()).unwrap();
    let waits = Run {
        read: 1,
        waiting: 1,
        ..Run::default()
    };
    assert_eq!(make_up(), waits);
    assert_eq!(make_up(), waits);
    assert!(world.sees(&dream));
    fs::write(&path, format!("{record}\n")).unwrap();
    // As the plugin writes it, and the card and its message are not there any more.
    world.as_before(true);
    world.archive(|_| true);
    let id = row["memoryId"].as_str().unwrap();
    world.table().delete(&[id]).unwrap();
    let done = Run {
        read: 1,
        parts: 1,
        written: 1,
        guessed: 1,
        waiting: 0,
    };
    assert_eq!(make_up(), done);
    assert!(!world.sees(&dream));
    world.engine.close(None).unwrap();
}

/// The daily job takes dreams as material for its proposals, but no hidden ones.
#[test]
fn a_hidden_dream_is_no_material_for_a_merge() {
    for forgotten in [false, true] {
        let world = world("Schlehenspeicher", false);
        let mut config = serde_json::to_value(world.host.config()).unwrap();
        config["dailyConsolidation"] = json!({"enabled":true});
        let config = serde_json::from_value(config).unwrap();
        world.host.set_config(config);
        let dream = world.dream(JobName::LightDream);
        let mut same = card(world.root(), "owner-a", |row| row.text.contains("gelb"));
        same.id = uuid::Uuid::from_u128(21).to_string();
        same.text.clone_from(&dream.text);
        world.table().upsert(&[same]).unwrap();
        if forgotten {
            world.forget();
        }
        let run = world.run(JobName::ConsolidateDaily);
        assert_eq!(run.outcome, JobOutcome::Completed, "{run:?}");
        let proposed = holding(world.root(), std::slice::from_ref(&dream.id));
        let proposed = proposed.contains(&"merge-proposals.jsonl".to_owned());
        assert_eq!(proposed, !forgotten);
        world.engine.close(None).unwrap();
    }
}

/// A dream is forgotten itself: what was made of it goes, the messages stay.
#[test]
fn a_forgotten_dream_takes_only_what_was_made_of_it() {
    let world = world("Wacholderspeicher", false);
    let dream = world.dream(JobName::LightDream);
    let mut made = card(world.root(), "owner-a", |row| row.text.contains("gelb"));
    made.id = uuid::Uuid::from_u128(31).to_string();
    made.merged_from = json!([dream.id]).to_string();
    world.table().upsert(std::slice::from_ref(&made)).unwrap();
    world.forget_card(&dream.id);
    assert!(!world.sees(&made));
    assert_eq!(named(world.root())[1], json!([made.id]));
    assert!(world.block().contains("Wacholderspeicher"));
    // Its row is what a deletion leaves of every card.
    let patch = RowPatch {
        status: Some("active".into()),
        ..RowPatch::default()
    };
    world.table().patch(&dream.id, &patch).unwrap();
    assert!(!world.sees(&dream));
    world.engine.close(None).unwrap();
}

#[path = "engine_forget_diary_tests.rs"]
mod diary;

#[path = "engine_dream_once_tests.rs"]
mod once;
