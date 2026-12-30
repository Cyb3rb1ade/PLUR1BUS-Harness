//! `import-deletions` behind the engine: what was forgotten in the plugin stays forgotten once the tables
//! are read, and the proof holds exactly as long as the records are there. The store is what an import
//! leaves: the tables of the synthetic 7.29.3 installation and nothing beside them.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "isolated fixture errors are fatal"
)]

use super::plugin_7293_tests::plugin_7293::{self, card_id, Fixture};
use super::*;
use crate::{
    contract::testing::FakeHost,
    ops::import_deletions::{run, run_with, state, Failure, Outcome, Request},
    rpc::methods,
    store::{
        identity::canonical_identity,
        imported_deletions::taken_over,
        lance::without_read_lock,
        tombstone::{content_fingerprint, TombstoneContext, TombstoneRegistry},
        OpenMode, Store,
    },
};
use std::{
    fs,
    path::{Path, PathBuf},
};

const AGENT: &str = plugin_7293::FRESH_AGENT;
const NOW: i64 = 1_796_169_600_000;
const NOTE: &str = "control/imported-deletions.json";

struct World {
    scratch: tempfile::TempDir,
    fixture: Fixture,
    workspace: PathBuf,
}
fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}
/// Every file below `directory` with its bytes.
fn all(directory: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    for entry in fs::read_dir(directory).unwrap().flatten() {
        if entry.path().is_dir() {
            found.extend(all(&entry.path()));
        } else {
            found.push((entry.path(), fs::read(entry.path()).unwrap()));
        }
    }
    found.sort();
    found
}
/// A record as the plugin writes it.
fn record(number: u32, words: &str, more: &Value) -> Value {
    let mut row = json!({"schemaVersion":1,"tombstoneId":uuid::Uuid::new_v4(),
        "memoryId":card_id(number),"canonicalOriginId":card_id(number),"agentId":AGENT,
        "scope":"agent-private","workspaceId":"","workspaceKey":"","ownerUserId":"",
        "storedBy":AGENT,"deletedAt":"2026-12-02T00:00:00.000Z","actor":AGENT,
        "actorType":"human","reason":"fixture","sourceOp":"forget","archiveRef":"",
        "previousVersion":"","contentFingerprint":content_fingerprint(words),
        "sourceFingerprint":"","refs":{},"status":"committed"});
    for (key, value) in more.as_object().unwrap() {
        row[key] = value.clone();
    }
    row
}

/// The Harness in this home, which recalls the cards of the plugin in their own chat.
fn engine_in(home: &Path) -> (ProcessEngine, Arc<FakeHost>) {
    let host = Arc::new(FakeHost::new(
        home.join("state"),
        serde_json::from_value(json!({
            "baseDbPath":home.join("state/lancedb"), "neo":{"enabled":true},
            "recall":{"contextWeighting":{"recall":"imported"}},
        }))
        .unwrap(),
    ));
    host.set_now_ms(NOW);
    host.set_workspace(&AGENT.parse().unwrap(), home.join("workspace"));
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    (engine, host)
}

impl World {
    fn new() -> Self {
        let scratch =
            tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let root = scratch.path();
        let workspace = root.join("home/workspace");
        fs::create_dir_all(&workspace).unwrap();
        let world = Self {
            fixture: Self::plugin(&root.join("plugin"), &workspace),
            workspace,
            scratch,
        };
        world.import();
        world
    }
    fn plugin(root: &Path, workspace: &Path) -> Fixture {
        // The engine is only asked for its embedding identity.
        let host = Arc::new(FakeHost::new(
            root.join("probe/state"),
            serde_json::from_value(json!({"baseDbPath":root.join("probe/db")})).unwrap(),
        ));
        let engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
        let space = engine.embedding().identities().remove(0).space.unwrap();
        engine.close(None).unwrap();
        let (identity, identity_json, identity_id) = canonical_identity(&space).unwrap();
        plugin_7293::build(
            root,
            &plugin_7293::Setup {
                identity_json: &identity_json,
                identity_id: &identity_id,
                dimension: usize::try_from(identity.dimension.as_u64().unwrap()).unwrap(),
                // As with the old workspace key fixed, so that shared cards are found.
                workspace_identity: &format!("workspace-dir:v1:{}", workspace.display()),
                user_principal: "user:v1:fixture",
            },
        )
    }
    /// The tables come over, in the place of whatever was there.
    fn import(&self) {
        let store = self.store();
        let _ = fs::remove_dir_all(&store);
        for partition in &self.fixture.partitions {
            copy(
                &self.fixture.base.join(&partition.relative),
                &store.join(&partition.relative),
            );
        }
        let marker = "_schema.json";
        fs::copy(self.fixture.base.join(marker), store.join(marker)).unwrap();
    }
    fn store(&self) -> PathBuf {
        self.scratch.path().join("home/state/lancedb")
    }
    fn records(&self) -> PathBuf {
        self.fixture
            .memory
            .join("_tombstones")
            .join(format!("{AGENT}.jsonl"))
    }
    /// The plugin forgot something more.
    fn forgets(&self, rows: &[Value]) {
        let mut content = fs::read_to_string(self.records()).unwrap_or_default();
        for row in rows {
            content.push_str(&format!("{row}\n"));
        }
        fs::write(self.records(), content).unwrap();
    }
    fn request(&self, apply: bool) -> Request {
        Request {
            root: self.store(),
            from: self.fixture.base.clone(),
            apply,
            skip_unreadable: false,
            now_ms: NOW,
        }
    }
    fn takes_over(&self) -> Outcome {
        run(&self.request(true)).unwrap_or_else(|failure| panic!("{}", failure.message))
    }
    fn state(&self) -> &'static str {
        let tables: Vec<_> = self
            .fixture
            .partitions
            .iter()
            .map(|partition| self.store().join(&partition.relative))
            .filter(|table| table.exists())
            .collect();
        let answer = state(&self.store(), &tables).0;
        // Recall asks for itself (`store/imported_deletions.rs`), and both read the proof alike.
        let open =
            |table: &PathBuf| Arc::new(Store::open(table, OpenMode::ReadOnly, None).unwrap());
        let stores: Vec<_> = tables.iter().map(open).collect();
        let recall = taken_over(&self.store(), &self.store(), &stores);
        assert_eq!(recall.is_some(), answer == "yes", "{answer}");
        answer
    }
    fn registry(&self) -> TombstoneRegistry {
        TombstoneRegistry::new(&self.store(), AGENT).unwrap()
    }
    fn lines(&self) -> usize {
        let file = fs::read_to_string(self.registry().path()).unwrap_or_default();
        file.lines().count()
    }
    fn engine(&self) -> ProcessEngine {
        engine_in(&self.scratch.path().join("home")).0
    }
    /// Whether the card is shown once the read lock is lifted.
    fn served(&self, number: u32) -> bool {
        let engine = self.engine();
        let call = json!({"id":card_id(number), "a":{"origin":"user","background":false},
            "p":{"agentId":AGENT,"workspace":"workspace:v1:fixture","user":"user:v1:fixture",
                "channel":"telegram","accountId":"bot","chat":{"id":"peer-1","kind":"direct"},
                "trust":"proved"}});
        let shown = without_read_lock(|| {
            methods::dispatch(&engine, "engine.memory.show", &call, &Cancel::never())
        });
        engine.close(None).unwrap();
        shown.is_ok()
    }
    fn blocks(&self, words: &str, scope: &str, workspace: &str, person: &str) -> bool {
        let context = TombstoneContext {
            agent_id: AGENT,
            scope,
            workspace_identity: workspace,
            owner_user_id: person,
        };
        let found = self.registry().find_blocking(words, context).unwrap();
        found.is_some()
    }
}

/// Both cards are untouched in their tables: the plugin was cut off before it marked them, or a later
/// copy brought them back. Only the record hides them, also the one that was shared.
#[test]
fn what_only_the_record_hides_stays_hidden() {
    let world = World::new();
    let hidden = [plugin_7293::AUTO_CAPTURED, plugin_7293::WORKSPACE_SHARED];
    world.forgets(&hidden.map(|number| record(number, "words of the card", &json!({}))));
    for number in hidden {
        assert!(world.served(number), "{number}: nothing hides it yet");
    }
    assert_eq!(world.state(), "no");
    let done = world.takes_over();
    assert_eq!(done.value["applied"], true);
    assert_eq!(done.value["forgotten"], 3);
    for number in hidden {
        assert!(!world.served(number), "{number}");
    }
    assert!(world.served(plugin_7293::TOOL_SAVED));
    assert_eq!(world.state(), "yes");
}

#[test]
fn the_preview_writes_nothing_and_the_source_is_never_changed() {
    let world = World::new();
    world.forgets(&[record(9, "words", &json!({"status":"attempted"}))]);
    // A broken-off last line, which the plugin would repair with the next line it writes.
    let mut content = fs::read_to_string(world.records()).unwrap();
    content.push_str(r#"{"schemaVersion":1,"tomb"#);
    fs::write(world.records(), content).unwrap();
    let (home, plugin) = (
        world.scratch.path().join("home"),
        world.scratch.path().join("plugin"),
    );
    let (before, source) = (all(&home), all(&plugin));
    let preview = run(&world.request(false)).unwrap().value;
    assert_eq!(
        (&preview["applied"], &preview["changes"]),
        (&json!(false), &json!(true))
    );
    assert_eq!(preview["unreadableLines"][format!("{AGENT}.jsonl")], 1);
    assert_eq!(all(&home), before);
    let refused = run(&world.request(true)).map(drop).unwrap_err();
    assert_eq!(refused.reason, "source-damaged");
    assert!(refused.message.contains("1 lines"), "{}", refused.message);
    assert_eq!(all(&home), before);
    let request = Request {
        skip_unreadable: true,
        ..world.request(true)
    };
    let done = run(&request).unwrap().value;
    assert_eq!(done["unreadableLines"][format!("{AGENT}.jsonl")], 1);
    assert_eq!(world.state(), "yes");
    assert_eq!(all(&plugin), source);
}

#[test]
fn a_second_run_adds_nothing_and_a_later_one_adds_what_is_new() {
    let world = World::new();
    world.takes_over();
    let home = world.scratch.path().join("home/state");
    let before = all(&home);
    let again = world.takes_over().value;
    assert_eq!(
        (&again["applied"], &again["changes"]),
        (&json!(false), &json!(false))
    );
    assert_eq!(all(&home), before);
    let lines = world.lines();
    world.forgets(&[record(10, "one more", &json!({}))]);
    let more = world.takes_over().value;
    assert_eq!(more["applied"], true);
    assert!(world.lines() > lines);
    assert!(world.blocks("one more", "agent-private", "", ""));
    assert_eq!(world.state(), "yes");
}

/// The record says until when the cards of a table are known to be from before the takeover: as long as the
/// newest one is that both stores have, and nothing that was stored since on either side.
#[test]
fn the_record_says_how_old_the_newest_card_of_both_stores_is() {
    let world = World::new();
    let (there, here) = (world.fixture.base.join(AGENT), world.store().join(AGENT));
    let until = || {
        let record = fs::read_to_string(world.store().join(NOTE)).unwrap();
        serde_json::from_str::<Value>(&record).unwrap()["cardsUntil"][AGENT].clone()
    };
    let newest = |table: &Path| {
        let store = Store::open(table, OpenMode::ReadOnly, None).unwrap();
        store.stored_at().unwrap().into_values().max().unwrap()
    };
    // One more card without a key, as the Harness or the plugin stores it later.
    let later = |table: &Path, number: u32, at: i64| {
        let store = Store::open(table, OpenMode::ReadWrite, None).unwrap();
        let mut row = store
            .get(&card_id(plugin_7293::TOOL_SAVED))
            .unwrap()
            .unwrap();
        row.id = card_id(number);
        row.created_at = at.into();
        store.upsert(&[row]).unwrap();
    };
    let taken = newest(&here);
    assert!(taken < NOW - 10);
    world.takes_over();
    assert_eq!(until(), json!(taken));
    later(&here, 900, NOW - 5);
    later(&there, 901, NOW - 5);
    let again = world.takes_over().value;
    assert_eq!(again["changes"], false, "{again}");
    assert_eq!(until(), json!(taken));
    // A card from both stores whose time has not come yet tells nothing.
    later(&here, 902, NOW + 5);
    later(&there, 902, NOW + 5);
    world.takes_over();
    assert_eq!(until(), json!(taken));
    // The Harness had the old store before. What it stored there looks like a card of the plugin.
    fs::create_dir(world.fixture.base.join("control")).unwrap();
    let again = world.takes_over().value;
    assert_eq!(again["applied"], true, "{again}");
    assert_eq!(until(), Value::Null);
    assert_eq!(world.state(), "yes");
}

/// The proof comes last. Cut off before it, the store says that nothing is proved, and the same command
/// goes on without writing a line twice.
#[test]
fn a_run_that_is_cut_off_proves_nothing_and_can_be_done_again() {
    let whole = {
        let world = World::new();
        world.takes_over();
        world.lines()
    };
    for at in [AGENT, "agent-beta", "verdicts.jsonl"] {
        let world = World::new();
        let cut = |step: &str| match step == at {
            true => Err(Failure {
                error: "E_INTERNAL",
                reason: "cut",
                message: String::new(),
            }),
            false => Ok(()),
        };
        let failure = run_with(&world.request(true), &cut).map(drop).unwrap_err();
        assert_eq!(failure.reason, "cut", "{at}");
        assert_eq!(world.state(), "no", "{at}");
        world.takes_over();
        assert_eq!(world.state(), "yes", "{at}");
        assert_eq!(world.lines(), whole, "{at}");
    }
}

/// In doubt it stays forgotten: an attempt whose end nobody recorded counts, also after the start of the
/// engine, which gives up its own attempts. One that failed left the card there on purpose.
#[test]
fn a_deletion_that_was_cut_off_counts_and_one_that_failed_does_not() {
    let world = World::new();
    let (open, failed) = (
        record(9, "cut off", &json!({"status":"attempted"})),
        record(10, "failed", &json!({"status":"attempted"})),
    );
    let mut end = failed.clone();
    end["status"] = json!("failed");
    world.forgets(&[open, failed, end]);
    let done = world.takes_over().value;
    assert_eq!(done["openAttemptsCountedAsForgotten"], 1);
    assert_eq!(done["failedAttemptsLeftOut"], 1);
    assert!(!world.served(9));
    assert!(world.served(10));
    assert!(!world.served(9), "nor after another start");
    assert!(world.blocks("cut off", "agent-private", "", ""));
    assert!(!world.blocks("failed", "agent-private", "", ""));
}

/// 7.18.4 took the fingerprint of the whole text, 7.29.3 leaves out the line with the speaker. Said
/// again in the Harness, with that line or without, neither becomes a card.
#[test]
fn a_forgotten_group_message_is_known_with_and_without_its_speaker() {
    let whole = |words: &str| format!("Anna in „Verein“: {words}");
    let (older, newer, gone) = (
        "The key lies under the mat.",
        "The boat is behind the shed.",
        "The ladder is at the neighbours.",
    );
    let world = World::new();
    let table = world.store().join(AGENT);
    let store = Store::open(&table, OpenMode::ReadWrite, None).unwrap();
    let mut row = store.get(&card_id(9)).unwrap().unwrap();
    for (number, words) in [(71, older), (72, newer)] {
        row.id = card_id(number);
        row.text = whole(words);
        store.upsert(std::slice::from_ref(&row)).unwrap();
    }
    drop(store);
    world.forgets(&[
        record(71, &whole(older), &json!({})),
        record(72, newer, &json!({})),
        // Its card is not in any table any more.
        record(73, gone, &json!({})),
    ]);
    world.takes_over();
    for words in [older, newer, gone] {
        for said in [words.to_owned(), whole(words), format!("„Anna“: {words}")] {
            assert!(world.blocks(&said, "agent-private", "", ""), "{said}");
        }
    }
    assert!(!world.blocks("Anna in „Verein“: something else", "agent-private", "", ""));
    assert!(!world.blocks("Note: The key lies here.", "agent-private", "", ""));
    // A deletion of the Harness itself holds for the words as they stood on the card.
    let own = record(74, "The oven is off.", &json!({})).to_string();
    let own = crate::text::json::parse_json(&own).unwrap();
    world.registry().append(&own).unwrap();
    assert!(world.blocks("The oven is off.", "agent-private", "", ""));
    assert!(!world.blocks(&whole("The oven is off."), "agent-private", "", ""));
}

/// The plugin names a workspace and a person otherwise than the Harness, with a fixed key or without.
/// Whose record it was cannot be said for certain, so it holds for every request to that agent.
#[test]
fn a_record_holds_whatever_the_harness_calls_the_workspace_and_the_person() {
    let world = World::new();
    world.forgets(&[
        record(
            21,
            "said to all",
            &json!({"scope":"workspace","workspaceKey":"workspace:v1:old","workspaceId":""}),
        ),
        record(
            33,
            "said to one",
            &json!({"scope":"user","ownerUserId":"user:v1:old"}),
        ),
    ]);
    world.takes_over();
    for key in ["workspace:v1:old", "workspace-dir:v1:/new"] {
        assert!(world.blocks("said to all", "workspace", key, ""), "{key}");
    }
    for person in ["user:v1:old", "user:v2:new"] {
        assert!(world.blocks("said to one", "user", "", person), "{person}");
    }
    // The kind of card still counts, as in the plugin.
    assert!(!world.blocks("said to all", "agent-private", "", ""));
    assert!(!world.blocks("said to one", "workspace", "w", ""));
    // A deletion of the Harness itself still holds for its own workspace alone.
    let own = record(
        22,
        "own words",
        &json!({"scope":"workspace","workspaceId":"w"}),
    );
    let own = crate::text::json::parse_json(&own.to_string()).unwrap();
    world.registry().append(&own).unwrap();
    assert!(world.blocks("own words", "workspace", "w", ""));
    assert!(!world.blocks("own words", "workspace", "other", ""));
}

/// A verdict from there can only hold something back. What the Harness has stays.
#[test]
fn verdicts_only_tighten() {
    let world = World::new();
    let there = world.fixture.base.join("_sensitivity");
    fs::create_dir_all(&there).unwrap();
    fs::write(
        there.join("verdicts.jsonl"),
        "{\"id\":\"a\",\"sensitivity\":\"banal\",\"at\":1}\n\
         {\"id\":\"b\",\"sensitivity\":\"confidential\",\"at\":2}\n\
         {\"id\":\"b\",\"sensitivity\":\"personal\",\"at\":3}\n\
         {\"id\":\"c\",\"sensitivity\":\"no such word\",\"at\":4}\n\
         {\"id\":\"d\",\"sensitivity\":\"personal\",\"at\":5}\n",
    )
    .unwrap();
    let here = world.store().join("_sensitivity/verdicts.jsonl");
    crate::store::state_file::store_serialized(
        &here,
        b"{\"id\":\"a\",\"sensitivity\":\"confidential\",\"at\":9}\n{\"id\":\"d\",\"sensitivity\":\"confidential\",\"at\":9}",
    )
    .unwrap();
    let done = world.takes_over().value;
    let expected = json!({"inSource":3,"added":2,"releasingLeftOut":1});
    assert_eq!(done["verdicts"], expected);
    let lines: Vec<Value> = fs::read_to_string(&here)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let level = |id: &str| {
        let of = lines.iter().filter(|line| line["id"] == id);
        of.map(|line| line["sensitivity"].as_str().unwrap())
            .collect::<Vec<_>>()
    };
    for id in ["a", "b", "c", "d"] {
        assert_eq!(level(id), ["confidential"], "{id}");
    }
    assert_eq!(world.state(), "yes");
    // Without the file the proof does not hold.
    fs::remove_file(here).unwrap();
    assert_eq!(world.state(), "incomplete");
}

/// The proof lies in the store and the records beside it. It holds only where both are.
#[test]
fn the_proof_holds_only_with_the_records_it_counts() {
    let world = World::new();
    world.takes_over();
    let records = world.registry().path().to_owned();
    let earlier = fs::read(&records).unwrap();
    world.forgets(&[record(10, "one more", &json!({}))]);
    world.takes_over();
    assert_eq!(world.state(), "yes");
    // A backup that copied the records before the proof.
    let whole = fs::read(&records).unwrap();
    fs::write(&records, earlier).unwrap();
    assert_eq!(world.state(), "incomplete");
    // Only the store was copied.
    fs::remove_file(&records).unwrap();
    assert_eq!(world.state(), "incomplete");
    fs::write(&records, whole).unwrap();
    assert_eq!(world.state(), "yes");
    // Another format, and none.
    let note = world.store().join(NOTE);
    let proof = fs::read_to_string(&note).unwrap();
    fs::write(
        &note,
        proof.replace("\"schemaVersion\":1", "\"schemaVersion\":2"),
    )
    .unwrap();
    assert_eq!(world.state(), "incomplete");
    fs::remove_file(&note).unwrap();
    assert_eq!(world.state(), "no");
    // Rights for others, which recall does not accept: the command writes it anew.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        world.takes_over();
        fs::set_permissions(&note, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(world.state(), "incomplete");
        world.takes_over();
        assert_eq!(world.state(), "yes");
    }
}

/// An import replaces the store as a whole, and the proof goes with the old one, although the records
/// of the first import are still beside it.
#[test]
fn another_import_begins_without_a_proof() {
    let world = World::new();
    world.takes_over();
    world.import();
    assert_eq!(world.state(), "no");
    world.takes_over();
    assert_eq!(world.state(), "yes");
}

/// The import for Hermes copies the whole directory of a store. A proof from another Harness comes along
/// and says nothing here, even if there was nothing to forget.
#[test]
fn a_proof_from_another_home_is_none_here() {
    let world = World::new();
    fs::remove_file(world.records()).unwrap();
    let done = world.takes_over().value;
    assert_eq!(done["forgotten"], 0);
    assert_eq!(world.state(), "yes", "there was nothing, and that is known");
    let foreign = fs::read(world.store().join(NOTE)).unwrap();
    let other = World::new();
    fs::create_dir_all(other.store().join("control")).unwrap();
    fs::write(other.store().join(NOTE), foreign).unwrap();
    assert_eq!(other.state(), "incomplete");
    other.takes_over();
    assert_eq!(other.state(), "yes");
}

/// The engine makes up later for what a record does not name, with a further line. The mark stays on it,
/// and the number the proof counts does not change.
#[test]
fn records_that_are_completed_later_still_count() {
    let world = World::new();
    world.takes_over();
    let lines = world.lines();
    // Without a journal the engine waits with it.
    copy(
        &world.fixture.base.join("_neo"),
        &world.store().join("_neo"),
    );
    let engine = world.engine();
    let _ = engine.open(&AGENT.parse().unwrap()).unwrap();
    let base = world.store();
    engine_capture::ProcessCapture::open(&engine, &base).unwrap();
    assert!(engine.capture.recovered_for_test(Duration::from_secs(180)));
    engine.close(None).unwrap();
    assert!(world.lines() > lines, "nothing was made up");
    assert_eq!(world.state(), "yes");
    let again = world.takes_over().value;
    assert_eq!(again["changes"], false);
}

/// Only tables that the old store has are proved. A directory with none of them is the wrong one.
#[test]
fn a_table_the_old_store_does_not_have_is_not_proved() {
    let world = World::new();
    fs::remove_dir_all(world.fixture.base.join(plugin_7293::MIGRATED_AGENT)).unwrap();
    let done = world.takes_over().value;
    assert_eq!(
        done["tablesNotInSource"],
        json!([plugin_7293::MIGRATED_AGENT])
    );
    assert_eq!(world.state(), "incomplete");
    let note: Value = serde_json::from_slice(&fs::read(world.store().join(NOTE)).unwrap()).unwrap();
    assert!(note["tables"].as_array().unwrap().contains(&json!(AGENT)));

    let empty = world.scratch.path().join("elsewhere/store");
    fs::create_dir_all(&empty).unwrap();
    for (from, reason) in [
        (empty, "source-has-no-such-table"),
        (world.store(), "source-is-target"),
        (world.scratch.path().join("nothing"), "source-root-missing"),
    ] {
        let request = Request {
            from,
            ..world.request(true)
        };
        assert_eq!(run(&request).map(drop).unwrap_err().reason, reason);
    }
}

/// A table that was embedded anew lies in a generation and is still the same table.
#[test]
fn a_new_generation_of_a_table_needs_no_new_proof() {
    let world = World::new();
    world.takes_over();
    let generation = world.store().join("generations/g1");
    copy(&world.store().join(AGENT), &generation.join(AGENT));
    let (state, not_named) = state(&world.store(), &[generation.join(AGENT)]);
    assert_eq!((state, not_named), ("yes", Vec::new()));
}

#[cfg(unix)]
#[test]
fn a_link_in_the_source_is_refused() {
    let world = World::new();
    let records = world.records();
    let aside = records.with_file_name("elsewhere");
    fs::rename(&records, &aside).unwrap();
    std::os::unix::fs::symlink(&aside, &records).unwrap();
    for apply in [false, true] {
        let refused = run(&world.request(apply)).map(drop).unwrap_err();
        assert_eq!(refused.reason, "source-untrusted");
    }
    assert_eq!(world.state(), "no");
}

#[path = "engine_whole_move_tests.rs"]
mod whole_move;
