//! The second journal of a plugin's deletions, `_tombstones/<agent>.removals.log`: what it notes stays away as
//! well, while its words may come again; and nothing beside the records is passed over without a word.
use super::*;
use crate::{
    neo::forgotten_later::unnamed, ops::import_primitives::import_card_id, text::json::write_json,
};

/// A note as the plugin writes it.
fn note(number: u32, source: &str, more: &Value) -> Value {
    let mut note = json!({"schemaVersion":1,"memoryId":card_id(number),"agentId":AGENT,
        "status":"removed","source":source,"at":"2026-12-03T00:00:00.000Z","previousVersions":[]});
    for (key, value) in more.as_object().unwrap() {
        note[key] = value.clone();
    }
    note
}
impl World {
    fn beside(&self, name: &str) -> PathBuf {
        self.records().with_file_name(name)
    }
    fn notes(&self, notes: &[Value]) {
        let path = self.beside(&format!("{AGENT}.removals.log"));
        let mut content = fs::read_to_string(&path).unwrap_or_default();
        for note in notes {
            content.push_str(&format!("{note}\n"));
        }
        fs::write(path, content).unwrap();
    }
    fn refused(&self) -> Failure {
        run(&self.request(true)).map(drop).unwrap_err()
    }
    fn hides(&self, number: u32) -> bool {
        self.registry().hides(&card_id(number)).unwrap()
    }
}

/// The model forgot the one, and somebody took the shared copy of another back. Both rows are untouched, as
/// where the plugin was cut off, so only the notes know of it.
#[test]
fn what_only_a_note_hides_stays_hidden_and_its_words_are_allowed() {
    let world = World::new();
    let gone = [plugin_7293::AUTO_CAPTURED, plugin_7293::WORKSPACE_SHARED];
    world.notes(&[
        note(gone[0], "memory_forget", &json!({})),
        note(gone[1], "share-retract", &json!({"shared":true})),
    ]);
    for number in gone {
        assert!(world.served(number), "{number}: nothing hides it yet");
    }
    let done = world.takes_over();
    let expected = json!({"cards":2,"cameBack":0,"replacedByNewerCopy":0});
    assert_eq!(done.value["removed"], expected);
    assert_eq!(done.value["forgotten"], 1, "{}", done.value);
    assert!(done.human.contains(": 2\n"), "{}", done.human);
    for number in gone {
        assert!(!world.served(number), "{number}");
    }
    assert!(world.served(1), "the original of the shared copy");
    assert_eq!(world.state(), "yes");
    // A capture may store them again, in private and for the workspace.
    for words in [
        "The fixture shed key hangs behind the door.",
        "The fixture garden has three raised beds.",
    ] {
        assert!(!world.blocks(words, "agent-private", "", ""), "{words}");
        assert!(!world.blocks(words, "workspace", "w", ""), "{words}");
    }
    let again = world.takes_over().value;
    assert_eq!(again["changes"], false, "{again}");
}

/// A card can come back, and a copy can make room for a newer one.
#[test]
fn the_last_note_about_a_card_counts() {
    let world = World::new();
    let by = |newer| json!({"shared":true,"replacedBy":card_id(newer)});
    world.notes(&[
        note(9, "memory_forget", &json!({})),
        note(9, "memory_forget", &json!({"status":"restored"})),
        note(10, "wiki.delete", &json!({"status":"restored"})),
        note(10, "wiki.delete", &json!({})),
        // 21 made room for 22, which is still there; 31 for 32, which went later; 33 for one nobody knows.
        note(21, "share-retract", &by(22)),
        note(31, "share-retract", &by(32)),
        note(32, "share-retract", &json!({"shared":true})),
        note(33, "share-retract", &by(99)),
        // Two that name each other are not gone.
        note(41, "share-retract", &by(42)),
        note(42, "share-retract", &by(41)),
    ]);
    let done = world.takes_over().value;
    let expected = json!({"cards":3,"cameBack":1,"replacedByNewerCopy":4});
    assert_eq!(done["removed"], expected);
    let hidden = [9, 10, 21, 22, 31, 32, 33, 41, 42].map(|number| world.hides(number));
    let expected = [false, true, false, false, true, true, false, false, false];
    assert_eq!(hidden, expected);
}

/// The plugin closes the versions a forgotten card had before with it. A record and a note both name them.
#[test]
fn the_versions_before_a_card_stay_away_with_it() {
    let world = World::new();
    let earlier = |numbers: &[u32]| {
        let ids = numbers.iter().map(|number| card_id(*number));
        json!(ids.chain(["no id".into()]).collect::<Vec<_>>())
    };
    world.notes(&[note(
        7,
        "memory_forget",
        &json!({"previousVersions":earlier(&[6, 5])}),
    )]);
    world.forgets(&[
        record(9, "words", &json!({"previousVersion":card_id(71)})),
        record(
            10,
            "more",
            &json!({"refs":{"previousVersions":earlier(&[72, 73])}}),
        ),
    ]);
    world.takes_over();
    for number in [5, 6, 7, 9, 10, 71, 72, 73] {
        assert!(world.hides(number), "{number}");
    }
    assert!(!world.hides(1));
    assert!(!world.blocks("The fixture meeting is on Monday.", "agent-private", "", ""));
    assert_eq!(world.state(), "yes");
    assert_eq!(world.takes_over().value["changes"], false);
}

/// Of a forgotten card also what was said and dreamt goes. An undone import, a shared copy that was taken back,
/// a picture and an earlier version are no reason to look, let alone to hide every dream from before.
#[test]
fn only_a_forgotten_card_is_looked_for_in_what_was_said() {
    let world = World::new();
    let media = json!({"sourceMessageId":"m","mediaSha256":"","blobPaths":["blobs/a"]});
    world.notes(&[
        note(
            9,
            "memory_forget",
            &json!({"previousVersions":[card_id(5)]}),
        ),
        note(51, "memory_unimport", &json!({})),
        note(52, "share-retract", &json!({"shared":true})),
        note(53, "telegram_forget", &json!({"media":media})),
    ]);
    world.takes_over();
    let rows = world.registry().read(false).unwrap().tombstones;
    let open = unnamed(&rows)
        .into_iter()
        .map(write_json)
        .collect::<Vec<_>>();
    // The one of the installation itself, and the forgotten card.
    let expected = [plugin_7293::DELETED_ID.to_owned(), card_id(9)];
    assert_eq!(open.len(), 2, "{open:?}");
    for id in expected {
        assert!(open.iter().any(|row| row.contains(&id)), "{id}: {open:?}");
    }
    let all = rows.iter().map(write_json).collect::<Vec<_>>();
    let picture = all.iter().find(|row| row.contains(&card_id(53))).unwrap();
    assert!(picture.contains(r#""blobPaths":["blobs/a"]"#), "{picture}");
    for number in [5, 9, 51, 52, 53] {
        assert!(world.hides(number), "{number}");
    }
}

/// A line that cannot be read may name something that was removed. No line, no proof.
#[test]
fn a_note_that_cannot_be_read_proves_nothing() {
    let valid = note(9, "memory_forget", &json!({}));
    let lines = [
        r#"{"schemaVersion":1,"memo"#.to_owned(),
        "[]".into(),
        note(9, "x", &json!({"schemaVersion":2})).to_string(),
        note(9, "x", &json!({"agentId":"agent-beta"})).to_string(),
        note(9, "x", &json!({"memoryId":"no id"})).to_string(),
        note(9, "x", &json!({"status":"gone"})).to_string(),
        note(9, "x", &json!({"replacedBy":"no id"})).to_string(),
        note(9, "x", &json!({"replacedBy":7})).to_string(),
        note(9, "x", &json!({"previousVersions":""})).to_string(),
    ];
    let world = World::new();
    let file = format!("{AGENT}.removals.log");
    let home = world.scratch.path().join("home");
    let before = all(&home);
    for line in &lines {
        fs::write(world.beside(&file), format!("{valid}\n{line}\n")).unwrap();
        let refused = world.refused();
        assert_eq!(refused.reason, "source-damaged", "{line}");
        assert!(refused.message.contains(&format!("({file}: 1)")), "{line}");
        let preview = run(&world.request(false)).unwrap();
        assert_eq!(preview.value["unreadableLines"][&file], 1, "{line}");
        assert!(preview.human.contains("--apply refuses"), "{line}");
        assert_eq!(all(&home), before, "{line}");
        assert_eq!(world.state(), "no", "{line}");
    }
    // No agent is called like that, so it has no registry either.
    fs::write(world.beside("no agent.removals.log"), format!("{valid}\n")).unwrap();
    let request = Request {
        skip_unreadable: true,
        ..world.request(true)
    };
    let done = run(&request).unwrap().value;
    assert_eq!(done["removed"]["cards"], 1);
    assert_eq!(done["unreadableLines"]["no agent.removals.log"], 1);
    assert_eq!(world.state(), "yes");
    assert!(!world.served(9));
}

/// The directory of the records holds more than these. What is known to say nothing about a deletion is left;
/// what nobody knows may say something, and is named.
#[test]
fn a_file_nobody_knows_stops_the_proof() {
    let world = World::new();
    let home = world.scratch.path().join("home");
    let before = all(&home);
    for name in [
        "agent-alpha.later.log",
        "agent-alpha.jsonl.bak",
        "notes.txt",
    ] {
        fs::write(world.beside(name), "").unwrap();
        let refused = world.refused();
        assert_eq!(refused.reason, "source-unknown-file", "{name}");
        assert!(refused.message.contains(name), "{}", refused.message);
        let preview = run(&world.request(false)).unwrap();
        assert_eq!(preview.value["unknownFiles"], json!([name]));
        assert!(preview.human.contains(name), "{}", preview.human);
        assert_eq!(all(&home), before, "{name}");
        assert_eq!(world.state(), "no", "{name}");
        fs::remove_file(world.beside(name)).unwrap();
    }
    fs::create_dir(world.beside("older")).unwrap();
    assert_eq!(world.refused().reason, "source-unknown-file");
    let request = Request {
        skip_unreadable: true,
        ..world.request(true)
    };
    assert_eq!(
        run(&request).unwrap().value["unknownFiles"],
        json!(["older"])
    );
    assert_eq!(world.state(), "yes");

    let world = World::new();
    for name in [
        "agent-alpha.jsonl.lock",
        "agent-alpha.removals.log.lock.rel-1f",
        "agent-alpha.jsonl.7.0123456789ab.tmp",
        "._agent-alpha.jsonl",
        ".DS_Store",
    ] {
        fs::write(world.beside(name), "x").unwrap();
    }
    fs::write(world.beside("agent-alpha.removals.corrupt.log"), "x\n").unwrap();
    fs::write(world.beside("agent-alpha.mirrors.log"), "x\n").unwrap();
    let done = world.takes_over();
    assert_eq!(done.value["unknownFiles"], json!([]));
    assert_eq!(done.value["setAsideByThePlugin"], 1);
    assert_eq!(done.value["leftBehind"], json!(["agent-alpha.mirrors.log"]));
    assert!(
        done.human.contains("agent-alpha.mirrors.log"),
        "{}",
        done.human
    );
    assert_eq!(world.state(), "yes");
}

#[cfg(unix)]
#[test]
fn a_link_in_the_place_of_the_notes_is_refused() {
    let world = World::new();
    world.notes(&[note(9, "memory_forget", &json!({}))]);
    let file = world.beside(&format!("{AGENT}.removals.log"));
    let aside = world.scratch.path().join("aside");
    fs::rename(&file, &aside).unwrap();
    std::os::unix::fs::symlink(&aside, &file).unwrap();
    assert_eq!(world.refused().reason, "source-untrusted");
    assert_eq!(world.state(), "no");
}

/// Cut off before the proof, the store says that nothing is proved. An agent that has only notes counts too,
/// and a record that is lost is missed.
#[test]
fn the_proof_counts_the_notes() {
    let world = World::new();
    fs::remove_file(world.records()).unwrap();
    world.notes(&[note(
        9,
        "memory_forget",
        &json!({"previousVersions":[card_id(5)]}),
    )]);
    let cut = |step: &str| match step == "verdicts.jsonl" {
        true => Err(Failure {
            error: "E_INTERNAL",
            reason: "cut",
            message: String::new(),
        }),
        false => Ok(()),
    };
    run_with(&world.request(true), &cut).map(drop).unwrap_err();
    assert_eq!(world.state(), "no");
    let lines = world.lines();
    world.takes_over();
    assert_eq!((world.lines(), world.state()), (lines, "yes"));
    // The receipt, the card and its earlier version.
    assert_eq!(world.registry().adopted().unwrap(), 3);
    let records = fs::read_to_string(world.registry().path()).unwrap();
    let whole: Vec<_> = records.lines().collect();
    fs::write(world.registry().path(), whole[..2].join("\n") + "\n").unwrap();
    assert_eq!(world.state(), "incomplete");
}

/// The id of an imported card follows from its key. Where a record hides it, the import says so and stores
/// nothing nobody would see.
#[test]
fn an_import_does_not_store_a_card_a_note_hides() {
    let world = World::new();
    let id = import_card_id(AGENT, "fixture-key");
    let mut undone = note(1, "memory_unimport", &json!({}));
    undone["memoryId"] = json!(id);
    world.notes(&[undone]);
    world.takes_over();
    let (engine, _host) = engine_in(&world.scratch.path().join("home"));
    let principal = json!({"agentId":AGENT,"workspace":"workspace:v1:fixture","channel":"cli",
        "accountId":"fixture","chat":{"id":"fixture","kind":"direct"},"trust":"inferred"});
    let import = |key: &str| {
        let card = json!({"provenance":"imported","text":format!("A card under {key}."),
            "kind":"fact","sourceRef":"fixture:note","createdAt":5_000,"idempotencyKey":key});
        let request = json!({"agentId":AGENT,"principal":principal,"dryRun":false,
            "importRunId":"fixture-run","cards":[card]});
        let call = json!({"req":request,"p":principal,"a":{"origin":"system","background":false}});
        let done = methods::dispatch(&engine, "engine.memory.import", &call, &Cancel::never());
        done.unwrap_or_else(|error| panic!("{error:?}")).to_string()
    };
    let refused = import("fixture-key");
    assert!(refused.contains("previously-imported-deleted"), "{refused}");
    let created = import("another-key");
    assert!(created.contains("created"), "{created}");
    engine.close(None).unwrap();
}
