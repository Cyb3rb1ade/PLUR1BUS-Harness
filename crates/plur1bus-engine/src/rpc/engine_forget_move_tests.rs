//! The move to a new computer: forget, back up, restore where nothing is yet. What the backup carries is copied here as
//! `plur1bus backup` does it, and the record of what was forgotten goes through its own code.
use super::*;
use crate::store::tombstone::blocking;
use std::collections::BTreeSet;

#[path = "../../../plur1bus/src/backup/forgotten.rs"]
#[allow(dead_code, missing_docs, reason = "a module of the CLI, linted there")]
mod record;
use record::{Record, What};

/// What the registry of the home holds after the backup was added.
fn merged(home: &[u8], backup: &[u8], agent: &str) -> String {
    let read = |bytes| Record::read(bytes, agent, What::Forgotten).ok().unwrap();
    let added = read(home).missing(&read(backup));
    let home = String::from_utf8(home.to_vec()).unwrap();
    added
        .iter()
        .fold(home, |all, line| format!("{all}{line}\n"))
}

struct Told {
    dream: MemoryRow,
    pattern: &'static str,
    /// The heading of the copy in `memory/KNOWLEDGE.md`.
    section: String,
    diary: PathBuf,
}
impl World {
    /// Who still tells of the message.
    fn tells(&self, told: &Told) -> BTreeSet<&'static str> {
        let asks = json!({"query":{"query":"Was steht im archive note number 12?",
            "principal":user_turn_value(self.root(), "owner-a", "caller")["principal"],
            "agent":{"origin":"user","background":false}},"options":{"reranker":"off"}});
        let recalled = methods::dispatch(&self.engine, "engine.recall", &asks, &Cancel::never());
        let recalled = recalled.unwrap()["blocks"].to_string();
        [
            ("message", self.block().contains(self.marker)),
            (
                "episode",
                self.read_episodes().concat().contains(self.marker),
            ),
            ("pattern", recalled.contains(told.pattern)),
            ("dream", self.sees(&told.dream)),
            ("knowledge", recalled.contains(&told.section)),
            ("diary", text(&told.diary).contains(TOLD)),
        ]
        .into_iter()
        .filter_map(|(who, tells)| tells.then_some(who))
        .collect()
    }
    /// Nothing is there, and then what the backup brings. Without the registry the store does not know either
    /// that there was one, as with an older version, or it would stay closed.
    fn arrives(&mut self, backup: &Path, registry: bool) {
        self.engine.close(None).unwrap();
        for entry in fs::read_dir(self.root()).unwrap().flatten() {
            fs::remove_dir_all(entry.path()).unwrap();
        }
        copy(backup, self.root());
        let path = super::registry(self.root());
        let theirs = fs::read(&path).unwrap();
        fs::remove_file(&path).unwrap();
        if registry {
            fs::write(&path, merged(b"", &theirs, "agent")).unwrap();
        } else {
            fs::remove_file(self.root().join("db/control/deletions.json")).unwrap();
        }
        self.starts();
    }
}

#[test]
fn what_is_forgotten_does_not_come_back_on_a_new_computer() {
    let mut world = world("Felsenbirnspeicher", false);
    let mut config = serde_json::to_value(world.host.config()).unwrap();
    config["continuityEngine"] = json!({"patternSurfacing":{"enabled":true}});
    config["schicht15"] = json!({"enabled":true});
    world
        .host
        .set_config(serde_json::from_value(config).unwrap());
    world.restart();
    let forgotten = card(world.root(), "owner-a", |row| {
        row.text.contains("number 12") && !row.text.contains("Felsenbirnspeicher")
    });
    world.run_when_due(JobName::PostTurnRefine);
    let dream = world.dream_into(JobName::LightDream, true);
    let told = Told {
        dream,
        pattern: "Felsenbirnmuster",
        section: format!("· {} —", forgotten.id),
        diary: world.diary(true),
    };
    let members: Vec<_> = rows(world.root(), "agent")
        .into_iter()
        .filter(|row| row.memory_class != "dream")
        .map(|row| row.id)
        .collect();
    let pattern = json!({"id":"p1","scope":"agent_private","agentId":"agent",
        "workspaceKey":forgotten.workspace_key,"ownerUserId":forgotten.owner_user_id,
        "patternName":told.pattern,"description":"Der Speicher kehrt wieder.",
        "patternKey":told.pattern,"relatedTopics":["archiv"],"participants":[],"memberCount":members.len(),
        "memberIds":members,"confidence":1,"trend":"neu","previousPatternId":null,
        "createdAt":chrono::DateTime::from_timestamp_millis(world.host.now_ms()).unwrap().to_rfc3339()});
    fs::write(
        journal(world.root(), "turn-journal.jsonl").with_file_name("pattern-analysis.jsonl"),
        format!("{pattern}\n"),
    )
    .unwrap();
    // It is not marked as anything yet, so that it can be promoted.
    let mut row = forgotten.clone();
    row.importance_status = String::new();
    world.table().upsert(&[row]).unwrap();
    let promoted = world.asks(
        "engine.memory.promote",
        json!({"req":{"ids":[forgotten.id]}}),
    );
    let promoted = promoted.unwrap();
    assert_eq!(promoted["items"][0]["outcome"], "promoted", "{promoted}");
    let everybody = [
        "diary",
        "dream",
        "episode",
        "knowledge",
        "message",
        "pattern",
    ];
    let everybody: BTreeSet<_> = everybody.into_iter().collect();
    assert_eq!(world.tells(&told), everybody);

    // The backup has the diary and the promoted copy from before.
    let entry = text(&told.diary);
    let knowledge = world.host.workspace_dir(&"agent".parse().unwrap());
    let knowledge = knowledge.unwrap().unwrap().join("memory/KNOWLEDGE.md");
    let copied = text(&knowledge);
    world.forget();
    assert_eq!(world.tells(&told), BTreeSet::new());
    let backup = tempfile::tempdir().unwrap();
    world.engine.close(None).unwrap();
    copy(world.root(), backup.path());
    let diary = told.diary.strip_prefix(world.root()).unwrap().to_owned();
    fs::write(backup.path().join(diary), &entry).unwrap();
    let inside = knowledge.strip_prefix(world.root()).unwrap();
    fs::write(backup.path().join(inside), &copied).unwrap();

    // Without the record they all are back, so this test would see it.
    world.arrives(backup.path(), false);
    assert_eq!(world.tells(&told), everybody);
    assert_eq!(text(&knowledge), copied);
    world.arrives(backup.path(), true);
    assert_eq!(world.tells(&told), BTreeSet::new());
    assert_eq!(text(&knowledge), "# Knowledge\n");

    // Nor does it become a card again when it is said once more.
    world.later(DAY);
    let again = [("user", forgotten.text.clone())];
    capture(&world.engine, turn_of(world.root(), "run-again", &again));
    let live = rows(world.root(), "agent");
    let mut live = live.iter().filter(|row| row.status != "deleted");
    assert!(live.all(|row| row.text != forgotten.text));
    world.engine.close(None).unwrap();
}

/// A registry with these lines in a file of its own. The engine only ever adds to a registry, so it reads one
/// again if its time or its length changed. A test that writes another text of the same length over it can be
/// answered from the old one, where the clock of the files is coarse.
fn registry_of(scratch: &Path, lines: &str) -> TombstoneRegistry {
    let home = tempfile::tempdir_in(scratch).unwrap().keep();
    let registry = TombstoneRegistry::new(&home.join("db"), "agent").unwrap();
    fs::create_dir(registry.path().parent().unwrap()).unwrap();
    fs::write(registry.path(), lines).unwrap();
    registry
}

/// The line of one deletion, and what it names.
fn line(status: &str, turns: &[&str]) -> String {
    let id = "00000001-0000-4000-8000-000000000000";
    let mut row = json!({"schemaVersion":1,"tombstoneId":"t","memoryId":id,"canonicalOriginId":id,
        "agentId":"agent","scope":"agent-private","status":status,
        "deletedAt":"2026-01-01T00:00:00.000Z","contentFingerprint":"a".repeat(64)});
    if !turns.is_empty() {
        let named: Vec<_> = turns
            .iter()
            .map(|id| json!({"id":id,"extent":"message"}))
            .collect();
        row["refs"] = json!({"neo":{"v":1,"match":"run","turns":named,"derived":[],
            "sources":[],"dreams":turns}});
    }
    format!("{row}\n")
}

/// Whatever two homes have on record of a deletion, the engine hides afterwards what either of them hid.
#[test]
fn a_merged_registry_hides_what_either_did() {
    let scratch = scratch();
    let hides = |lines: &str| -> BTreeSet<String> {
        let registry = registry_of(scratch.path(), lines);
        let rows = registry.read(false).unwrap();
        assert_eq!(rows.corrupt_lines, 0, "{lines}");
        let latest = blocking(&rows.tombstones).first().map(|(_, row)| {
            let row: Value = serde_json::from_str(&crate::text::json::write_json(row)).unwrap();
            let turns = row["refs"]["neo"]["turns"].as_array().cloned();
            let turns = turns.unwrap_or_default().into_iter();
            turns
                .map(|turn| format!("turn {}", turn["id"]))
                .collect::<Vec<_>>()
        });
        let cards = registry.recall_blocked_origins().unwrap();
        cards
            .into_iter()
            .chain(latest.into_iter().flatten())
            .collect()
    };
    let (tried, done, failed) = (
        line("attempted", &[]),
        line("committed", &[]),
        line("failed", &[]),
    );
    let named = |turns: &[&str]| line("attempted", turns);
    let mut histories = vec![String::new(), tried.clone(), format!("{tried}{failed}")];
    histories.push(format!("{tried}{failed}{tried}"));
    for turns in [&[][..], &["a"], &["b"], &["a", "b"], &["b", "c"]] {
        let begun = format!("{tried}{done}");
        histories.push(if turns.is_empty() {
            begun
        } else {
            format!("{begun}{}", named(turns))
        });
    }
    for home in &histories {
        for backup in &histories {
            let all = merged(home.as_bytes(), backup.as_bytes(), "agent");
            assert!(all.starts_with(home.as_str()));
            assert_eq!(merged(all.as_bytes(), backup.as_bytes(), "agent"), all);
            let after = hides(&all);
            for before in [home, backup] {
                assert!(after.is_superset(&hides(before)), "{home}\n{backup}\n{all}");
            }
        }
    }
}

/// The CLI refuses a registry before a restore if the engine would not start with it, and no other. Its own test reads
/// the same lines (`crates/plur1bus/src/backup/tombstones_tests.rs`).
#[test]
fn a_line_is_read_or_refused_as_the_cli_expects_it() {
    let scratch = scratch();
    let cases = include_str!("../../tests/fixtures/tombstones/lines.jsonl");
    for case in cases.lines() {
        let case: Value = serde_json::from_str(case).unwrap();
        let registry = registry_of(scratch.path(), case["text"].as_str().unwrap());
        let rows = registry.read(false).unwrap();
        let is = match (rows.torn_tail, rows.corrupt_lines) {
            (true, 1) => "interrupted",
            (false, 0) => "whole",
            _ => "damaged",
        };
        assert_eq!(is, case["is"], "{}", case["why"]);
    }
}
