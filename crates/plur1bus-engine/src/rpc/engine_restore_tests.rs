//! An older state of the store comes back: from a backup, or because the embedding goes back to an earlier
//! generation. Whatever was taken away since then stays away, in whichever way it was taken away.
#![allow(clippy::unwrap_used, reason = "isolated fixture errors are fatal")]

use super::*;
use crate::{
    context::{harness_user_principal, RequestContext},
    contract::testing::FakeHost,
    rpc::{methods, snapshot::ProcessSnapshots},
    store::{RowPatch, Store},
};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

const NOW: i64 = 1_798_600_000_000;
const HOUR: i64 = 3_600_000;
const MARKER: &str = ".restore-reapply-tombstones";
const GATE: &str = "The orchard gate is painted in dark green.";
const LAMP: &str = "The lamp in the hall needs a warm bulb.";
const WELL: &str = "The old well behind the barn is covered with oak boards.";

/// A home with one agent, and what somebody made of it since the backup.
struct Home {
    temp: tempfile::TempDir,
    config: Value,
    host: Arc<FakeHost>,
    engine: ProcessEngine,
}

/// As a restore leaves it: open to nobody else, or the shared pools could not be written to.
fn copy(from: &Path, to: &Path) {
    crate::store::paths::secure_dir(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn start(root: &Path, config: &Value, now: i64) -> (Arc<FakeHost>, ProcessEngine) {
    let host = Arc::new(FakeHost::new(
        root.join("state"),
        serde_json::from_value(config.clone()).unwrap(),
    ));
    let workspace = root.join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    for agent in ["agent", "peer"] {
        host.set_workspace(&agent.parse().unwrap(), workspace.clone());
    }
    host.set_now_ms(now);
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    (host, engine)
}

impl Home {
    fn new() -> Self {
        Self::with(&json!({}))
    }
    fn with(more: &Value) -> Self {
        let temp =
            tempfile::tempdir_in(std::fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        // The flat test embedder resembles every text to every other; no write is a duplicate.
        let mut config = json!({"baseDbPath":temp.path().join("state/db"),"duplicateThreshold":1.01,
            "neo":{"enabled":false}});
        for (key, value) in more.as_object().unwrap() {
            config[key] = value.clone();
        }
        let (host, engine) = start(temp.path(), &config, NOW);
        Self {
            temp,
            config,
            host,
            engine,
        }
    }
    fn root(&self) -> &Path {
        self.temp.path()
    }
    fn base(&self) -> PathBuf {
        self.root().join("state/db")
    }
    fn stop(&self) {
        self.engine.close(None).unwrap();
    }
    fn starts(&mut self) {
        let now = self.host.now_ms();
        crate::context::workspace_keys::forget_store(&self.base());
        (self.host, self.engine) = start(self.root(), &self.config, now);
    }

    /// A person of this home, proved, in the workspace of its agents.
    fn asks(&self, agent: &str, person: &str, more: &Value) -> Value {
        let mut request = json!({"p":{"agentId":agent,"workspace":"workspace:v1:fixture","channel":"cli",
            "accountId":"fixture","chat":{"id":"fixture","kind":"direct"},"trust":"inferred"},
            "a":{"origin":"user","background":false}});
        let context = RequestContext::build(
            &serde_json::from_value(request["p"].clone()).unwrap(),
            &serde_json::from_value(request["a"].clone()).unwrap(),
            self.host.as_ref(),
        )
        .unwrap();
        request["p"]["workspace"] = json!(context.workspace_key);
        request["p"]["trust"] = json!("proved");
        request["p"]["channel"] = json!("telegram");
        request["p"]["user"] = json!(harness_user_principal(person));
        for (key, value) in more.as_object().unwrap() {
            request[key] = value.clone();
        }
        request
    }
    fn call_as(
        &self,
        agent: &str,
        person: &str,
        method: &str,
        more: &Value,
    ) -> Result<Value, String> {
        let request = self.asks(agent, person, more);
        let method = format!("engine.memory.{method}");
        methods::dispatch(&self.engine, &method, &request, &Cancel::never())
            .map_err(|error| error.reason.to_owned())
    }
    fn done(&self, method: &str, more: &Value) -> Value {
        let done = self.call_as("agent", "anna", method, more);
        done.unwrap_or_else(|reason| {
            let file = self.root().join("state/_tombstones/agent.jsonl");
            let file = std::fs::read_to_string(file).unwrap_or_default();
            unreachable!("{method} {more}: {reason}\n{file}")
        })
    }
    fn forget(&self, id: &str) {
        self.done("forget", &json!({"id":id}));
    }
    fn share(&self, id: &str, target: &str) -> String {
        let shared = self.done("share", &json!({"id":id,"target":target}));
        shared["sharedId"].as_str().unwrap().to_owned()
    }
    fn correct(&self, id: &str, text: &str) -> String {
        let done = self.done("correct", &json!({"id":id,"newText":text}));
        done["id"].as_str().unwrap().to_owned()
    }
    /// A request of the importer, which is no person.
    fn system(&self, method: &str, req: Value) -> Value {
        let mut request = self.asks("agent", "anna", &json!({}));
        request["a"]["origin"] = json!("system");
        request["req"] = req;
        if method == "import" {
            request["req"]["principal"] = request["p"].clone();
        }
        let method = format!("engine.memory.{method}");
        methods::dispatch(&self.engine, &method, &request, &Cancel::never()).unwrap()
    }
    fn import(&self, run: &str) -> Vec<String> {
        let note = |key: &str, text: &str| {
            json!({"idempotencyKey":key,"text":text,"kind":"fact","provenance":"imported",
                "sourceRef":format!("fixture:{key}"),"createdAt":5_000})
        };
        let done = self.system(
            "import",
            json!({"agentId":"agent","dryRun":false,"importRunId":run,
                "cards":[note("note-1", GATE), note("note-2", LAMP)]}),
        );
        assert_eq!(done["created"], 2.0, "{done}");
        let cards = done["cards"].as_array().unwrap().iter();
        cards
            .map(|card| card["id"].as_str().unwrap().to_owned())
            .collect()
    }
    fn unimport(&self, run: &str) {
        let done = self.system(
            "unimport",
            json!({"agentId":"agent","importRunId":run,"dryRun":false}),
        );
        assert_eq!(done["unimported"], 2.0, "{done}");
    }

    /// The table the engine writes to.
    fn table(&self) -> Arc<Store> {
        let pools = self.engine.live_stores.recall_pools().unwrap();
        pools.write_store("agent").unwrap()
    }
    fn card(&self, text: &str) -> String {
        self.card_like(text, |_| {})
    }
    fn card_like(&self, text: &str, change: impl FnOnce(&mut MemoryRow)) -> String {
        let table = self.table();
        let width = table.identity().unwrap().dimension.as_u64().unwrap() as usize;
        let mut row = adopt_tests::row(vec![1.; width]);
        row.id = uuid::Uuid::new_v4().to_string();
        row.stored_by = "agent".into();
        row.text = text.into();
        row.summary = text.into();
        row.memory_kind = "memory".into();
        row.created_at = (self.host.now_ms() - HOUR).into();
        row.version_number = 1.into();
        row.merged_from = "[]".into();
        change(&mut row);
        table.upsert(std::slice::from_ref(&row)).unwrap();
        row.id
    }
    /// What a merge or a decision about duplicates makes of a card.
    fn replaced(&self, id: &str, by: &str) {
        let patch = RowPatch {
            status: Some("superseded".into()),
            superseded_by: Some(by.into()),
            ..RowPatch::default()
        };
        self.table().patch(id, &patch).unwrap();
    }

    /// Whether `show` has the card.
    fn sees_as(&self, agent: &str, person: &str, id: &str) -> bool {
        match self.call_as(agent, person, "show", &json!({"id":id})) {
            Ok(_) => true,
            Err(reason) => {
                assert_eq!(reason, "not-found");
                false
            }
        }
    }
    fn sees(&self, id: &str) -> bool {
        self.sees_as("agent", "anna", id)
    }
    fn recall(&self) -> Result<String, String> {
        let asks = self.asks("agent", "anna", &json!({}));
        let asks = json!({"query":{"query":"What do you know about the house?","principal":asks["p"],
            "agent":asks["a"]},"options":{"reranker":"off"}});
        methods::dispatch(&self.engine, "engine.recall", &asks, &Cancel::never())
            .map(|told| told["blocks"].to_string())
            .map_err(|error| error.reason.to_owned())
    }
    /// Whether recall or the list tells it.
    fn tells(&self, text: &str) -> bool {
        let told = self.recall().unwrap().contains(text);
        let listed = self.done("list", &json!({"q":{"since":0,"limit":100}}));
        told || listed.to_string().contains(text)
    }

    /// The store as it is now, as `plur1bus backup` copies it. The records lie beside it.
    fn back_up(&mut self) -> PathBuf {
        self.stop();
        let at = self
            .root()
            .join(format!("backup-{}", uuid::Uuid::new_v4().simple()));
        copy(&self.base(), &at);
        self.starts();
        at
    }
    /// What `plur1bus backup restore` leaves: the older store, the records of this home and the marker.
    fn swap(&mut self, backup: &Path) {
        self.stop();
        std::fs::remove_dir_all(self.base()).unwrap();
        copy(backup, &self.base());
        std::fs::write(self.root().join("state").join(MARKER), "{}").unwrap();
        self.starts();
    }
    fn restore(&mut self, backup: &Path) {
        self.swap(backup);
        self.recover().unwrap();
        assert!(!self.root().join("state").join(MARKER).exists());
    }
    fn recover(&self) -> std::io::Result<()> {
        ProcessSnapshots::new(self.host.clone(), self.engine.snapshot_routes()).recover_restore()
    }
    /// One of the files that lie beside the store and say what was taken away.
    fn records(&self, name: &str) -> PathBuf {
        self.root().join("state/_tombstones").join(name)
    }
    /// As an older version writes the tombstones: they name no other cards.
    fn without_refs(&mut self) {
        self.stop();
        let registry = self.records("agent.jsonl");
        let lines = std::fs::read_to_string(&registry).unwrap();
        let lines = lines.lines().map(|line| {
            let mut line: Value = serde_json::from_str(line).unwrap();
            line["refs"] = json!({});
            format!("{line}\n")
        });
        std::fs::write(&registry, lines.collect::<String>()).unwrap();
        self.starts();
    }
    fn all_records(&self) -> Vec<String> {
        let files = ["agent.jsonl", "agent.withdrawn.log"].map(|name| self.records(name));
        let imports = self.base().join("_imports/agent.jsonl");
        let files = files.into_iter().chain([imports]);
        files
            .map(|file| std::fs::read_to_string(file).unwrap())
            .collect()
    }
    /// The status of this card in every table that has it.
    fn status(&self, id: &str) -> Vec<String> {
        let rows = self.rows().into_iter();
        rows.filter(|(_, card, _)| card == id)
            .map(|(_, _, status)| status)
            .collect()
    }
    /// Every row of the store with its status, for what may not change once more.
    fn rows(&self) -> BTreeSet<(String, String, String)> {
        let base = self.base();
        let tables = crate::verify::inventory::agent_tables(&base)
            .into_iter()
            .chain(crate::verify::inventory::shared_tables(&base));
        tables
            .flat_map(|path| {
                let store = Store::open(&path, crate::store::OpenMode::ReadOnly, None).unwrap();
                let place = path.strip_prefix(&base).unwrap().display().to_string();
                let rows = store.scan(&crate::store::RowFilter::default(), 1_000);
                let rows = rows.unwrap().into_iter();
                rows.map(move |row| (place.clone(), row.id, row.status))
                    .collect::<Vec<_>>()
            })
            .collect()
    }
}

/// The one case that was right before: the forgotten card itself.
#[test]
fn a_forgotten_card_stays_away_after_a_restore() {
    let mut home = Home::new();
    let gate = home.card(GATE);
    let lamp = home.card(LAMP);
    let backup = home.back_up();
    home.forget(&gate);
    home.restore(&backup);
    assert!(!home.sees(&gate) && !home.tells(GATE));
    assert!(home.sees(&lamp) && home.tells(LAMP));
}

#[test]
fn a_copy_that_was_taken_back_stays_away_after_a_restore() {
    for target in ["workspace", "user"] {
        let mut home = Home::new();
        let gate = home.card(GATE);
        let taken_back = home.share(&gate, target);
        let backup = home.back_up();
        home.forget(&taken_back);
        assert!(!home.sees(&taken_back), "{target}");
        home.restore(&backup);
        assert!(!home.sees(&taken_back), "{target}");
        // The original stays, and it can be shared once more.
        assert!(home.sees(&gate) && home.tells(GATE), "{target}");
        let again = home.share(&gate, target);
        assert_ne!(again, taken_back, "{target}");
        assert!(home.sees(&again), "{target}");
    }
}

#[test]
fn an_earlier_version_of_a_forgotten_card_stays_away_after_a_restore() {
    let mut home = Home::new();
    let first = home.card(GATE);
    let backup = home.back_up();
    let second = home.correct(&first, "The orchard gate is painted in light blue.");
    let third = home.correct(&second, "The orchard gate has no paint left.");
    home.forget(&third);
    home.restore(&backup);
    assert!(!home.sees(&first) && !home.tells(GATE));
}

#[test]
fn what_a_forgotten_card_was_merged_from_stays_away_after_a_restore() {
    let mut home = Home::new();
    let sources = [home.card(GATE), home.card(LAMP)];
    let well = home.card(WELL);
    let backup = home.back_up();
    let merged = home.card_like("The gate is green and the lamp is warm.", |row| {
        row.merged_from = json!([sources[0], sources[1], "valid-time:0:0"]).to_string();
    });
    sources.iter().for_each(|id| home.replaced(id, &merged));
    home.forget(&merged);
    home.restore(&backup);
    for (id, text) in sources.iter().zip([GATE, LAMP]) {
        assert!(!home.sees(id) && !home.tells(text), "{text}");
    }
    assert!(home.sees(&well) && home.tells(WELL));
}

/// The backup has a second card with the same words. It had been put aside before the other was forgotten.
#[test]
fn a_second_card_with_the_forgotten_words_stays_away_after_a_restore() {
    let mut home = Home::new();
    let gate = home.card(GATE);
    let twin = home.card(&GATE.to_uppercase());
    let backup = home.back_up();
    home.replaced(&twin, &gate);
    home.forget(&gate);
    home.restore(&backup);
    assert!(!home.sees(&gate) && !home.sees(&twin));
    assert!(!home.tells(GATE) && !home.tells(&GATE.to_uppercase()));
}

#[test]
fn an_undone_import_stays_undone_after_a_restore() {
    let mut home = Home::new();
    let imported = home.import("run-1");
    let well = home.card(WELL);
    let backup = home.back_up();
    home.unimport("run-1");
    home.restore(&backup);
    for (id, text) in imported.iter().zip([GATE, LAMP]) {
        assert!(!home.sees(id) && !home.tells(text), "{text}");
    }
    assert!(home.sees(&well));
    // As before the restore, the same notes can be imported again.
    assert_eq!(home.import("run-2"), imported);
    assert!(imported.iter().all(|id| home.sees(id)));
}

/// The tables of the generation are copied from the older ones, as a new embedding does it.
fn next_generation(home: &mut Home) {
    let identity = home.engine.embedding().identities().remove(0);
    home.stop();
    let generation = home.base().join("generations/selected");
    crate::store::paths::secure_dir(&generation).unwrap();
    for name in ["agent", ".plur1bus-shared"] {
        let from = home.base().join(name);
        if from.is_dir() {
            copy(&from, &generation.join(name));
        }
    }
    let manifest = json!({"schemaVersion":1,"generation":"selected","fingerprintId":identity.fingerprint_id,
        "dimensions":identity.dimensions,
        "tables":{"agent/memories":{"sourceVersion":"1","sourceRows":0,"writtenRows":0}}});
    std::fs::write(generation.join("generation.json"), manifest.to_string()).unwrap();
    home.config["reembedding"] = selected(home);
    home.starts();
}
/// The configuration that names the generation.
fn selected(home: &Home) -> Value {
    let identity = home.engine.embedding().identities().remove(0);
    json!({"activeGeneration":"selected","fingerprintId":identity.fingerprint_id,
        "dimensions":identity.dimensions})
}
fn former_generation(home: &mut Home) {
    home.stop();
    home.config.as_object_mut().unwrap().remove("reembedding");
    home.starts();
}

#[test]
fn going_back_to_an_earlier_generation_brings_nothing_back() {
    let mut home = Home::new();
    let (gate, lamp, well) = (home.card(GATE), home.card(LAMP), home.card(WELL));
    let shared = home.share(&well, "workspace");
    next_generation(&mut home);
    home.forget(&gate);
    let corrected = home.correct(&lamp, "The lamp in the hall is broken.");
    home.forget(&corrected);
    home.forget(&shared);
    former_generation(&mut home);
    let back = [
        ("the card", home.sees(&gate) || home.tells(GATE)),
        ("its earlier version", home.sees(&lamp) || home.tells(LAMP)),
        ("the copy", home.sees(&shared)),
    ];
    let back: Vec<_> = back.iter().filter(|(_, is)| *is).collect();
    assert!(back.is_empty(), "{back:?}");
    assert!(home.sees(&well) && home.tells(WELL));
}

/// A card that says the same and was still there when the other was forgotten was not forgotten.
#[test]
fn a_second_card_that_stayed_stays_after_a_restore_too() {
    let mut home = Home::new();
    let gate = home.card(GATE);
    let twin = home.card(&GATE.to_uppercase());
    let backup = home.back_up();
    home.forget(&gate);
    assert!(home.sees(&twin));
    home.restore(&backup);
    assert!(!home.sees(&gate) && home.sees(&twin));
}

/// A tombstone of an older version names neither what the card replaced nor which cards stayed. The first
/// stands in the card. The second nobody knows, so every card with these words is closed after a restore, and
/// none in a store that simply goes on.
#[test]
fn tombstones_of_older_versions_are_read_strictly_after_a_restore() {
    let mut home = Home::new();
    let first = home.card(LAMP);
    let second = home.card_like("The lamp in the hall is broken.", |row| {
        row.previous_version = first.clone();
    });
    let (gate, twin) = (home.card(GATE), home.card(&GATE.to_uppercase()));
    let backup = home.back_up();
    home.replaced(&first, &second);
    [&second, &gate].iter().for_each(|id| home.forget(id));
    home.without_refs();
    assert!(!home.sees(&gate) && home.sees(&twin));
    home.restore(&backup);
    for id in [&first, &second, &gate, &twin] {
        assert!(!home.sees(id));
    }
}

/// Where the tombstones do not say which cards with these words stayed, the state that was in use until then
/// does, whichever way the generation changes.
#[test]
fn a_change_of_the_generation_takes_no_card_that_stayed() {
    let mut home = Home::new();
    let (gate, twin) = (home.card(GATE), home.card(&GATE.to_uppercase()));
    let lower = home.card(&GATE.to_lowercase());
    let spaced = home.card(&format!(" {GATE}"));
    next_generation(&mut home);
    home.replaced(&lower, &twin);
    home.forget(&gate);
    home.without_refs();
    assert!(!home.sees(&gate) && home.sees(&twin) && home.sees(&spaced));
    former_generation(&mut home);
    assert!(!home.sees(&gate) && home.sees(&twin));
    assert!(!home.sees(&lower) && home.sees(&spaced));
    // The other generation still has this one, and the store does not know what was applied there.
    home.replaced(&spaced, &twin);
    home.config["reembedding"] = selected(&home);
    home.stop();
    home.starts();
    assert!(!home.sees(&gate) && home.sees(&twin));
    assert!(!home.sees(&lower) && !home.sees(&spaced));
}

/// Whoever forgets a card takes the copies along that they shared. What another person shared stays with
/// that person.
#[test]
fn a_forgotten_card_takes_its_own_copies_along() {
    let mut home = Home::new();
    let gate = home.card(GATE);
    let own = [home.share(&gate, "workspace"), home.share(&gate, "user")];
    let shared = home.call_as(
        "agent",
        "bert",
        "share",
        &json!({"id":gate,"target":"user"}),
    );
    let of_bert = shared.unwrap()["sharedId"].as_str().unwrap().to_owned();
    let backup = home.back_up();
    home.forget(&gate);
    let check = |home: &Home, when: &str| {
        for copy in &own {
            assert!(!home.sees(copy), "{when}");
            assert!(!home.sees_as("peer", "bert", copy), "{when}");
            assert_eq!(home.status(copy), ["deleted"], "{when}");
        }
        assert!(home.sees_as("agent", "bert", &of_bert), "{when}");
        assert!(!home.sees(&of_bert), "{when}");
        assert_eq!(home.status(&of_bert), ["active"], "{when}");
    };
    check(&home, "at once");
    home.restore(&backup);
    check(&home, "after the restore");
    // Bert can take his back, and it stays away like any other.
    let backup = home.back_up();
    let taken = home.call_as("agent", "bert", "forget", &json!({"id":of_bert}));
    taken.unwrap();
    home.restore(&backup);
    assert!(!home.sees_as("agent", "bert", &of_bert));
}

/// A correction of a shared text replaces the copy. That is no deletion: the older state has the older text.
#[test]
fn a_copy_that_was_only_replaced_comes_back_with_the_older_state() {
    let mut home = Home::new();
    let gate = home.card(GATE);
    let first = home.share(&gate, "workspace");
    let backup = home.back_up();
    let second = home.correct(&first, "The orchard gate is painted in light blue.");
    assert!(!home.sees(&first) && home.sees(&second));
    home.restore(&backup);
    assert!(home.sees(&first) && !home.sees(&second));
}

#[test]
fn a_replaced_copy_goes_with_the_one_that_took_its_place() {
    let mut home = Home::new();
    let gate = home.card(GATE);
    let first = home.share(&gate, "workspace");
    let backup = home.back_up();
    let second = home.correct(&first, "The orchard gate is painted in light blue.");
    let third = home.correct(&second, "The orchard gate has no paint left.");
    home.forget(&third);
    home.restore(&backup);
    assert!(!home.sees(&first));
    assert!(home.sees(&gate));
}

#[test]
fn doing_it_once_more_changes_nothing() {
    let mut home = Home::new();
    let imported = home.import("run-1");
    let (gate, well) = (home.card(&GATE.to_uppercase()), home.card(WELL));
    let shared = home.share(&well, "workspace");
    let backup = home.back_up();
    home.unimport("run-1");
    home.forget(&gate);
    home.forget(&shared);
    home.restore(&backup);
    let (rows, records) = (home.rows(), home.all_records());
    for id in imported.iter().chain([&gate, &shared]) {
        assert_eq!(home.status(id), ["deleted"]);
    }
    for _ in 0..2 {
        home.stop();
        std::fs::write(home.root().join("state").join(MARKER), "{}").unwrap();
        home.starts();
        home.recover().unwrap();
        assert_eq!(home.rows(), rows);
        assert_eq!(home.all_records(), records);
    }
    assert!(imported.iter().all(|id| !home.sees(id)));
}

/// The same notes are imported once more, into the restored store. The next start leaves them alone.
#[test]
fn what_is_imported_again_after_a_restore_stays() {
    for imported_before in [true, false] {
        let mut home = Home::new();
        let well = home.card(WELL);
        let mut backup = home.back_up();
        let imported = home.import("run-1");
        if imported_before {
            backup = home.back_up();
        }
        home.unimport("run-1");
        home.restore(&backup);
        assert!(imported.iter().all(|id| !home.sees(id)));
        assert_eq!(home.import("run-2"), imported);
        for _ in 0..2 {
            assert!(imported.iter().all(|id| home.sees(id)), "{imported_before}");
            home.stop();
            home.starts();
        }
        // Undone once more, they are gone in every older state as well.
        home.unimport("run-2");
        home.restore(&backup);
        assert!(
            imported.iter().all(|id| !home.sees(id)),
            "{imported_before}"
        );
        assert!(home.sees(&well), "{imported_before}");
    }
}

/// The process ended after a record was written and before the card was closed.
#[test]
fn what_was_begun_is_finished_at_the_next_start() {
    let mut home = Home::new();
    let (gate, well) = (home.card(GATE), home.card(WELL));
    let shared = home.share(&well, "workspace");
    home.forget(&gate);
    home.forget(&shared);
    let done = home.rows();
    // As it was before the tables were changed.
    home.table()
        .patch(
            &gate,
            &RowPatch {
                status: Some("active".into()),
                ..RowPatch::default()
            },
        )
        .unwrap();
    home.stop();
    let pool = crate::verify::inventory::shared_tables(&home.base()).remove(0);
    let store = Store::open_shared_write(&pool).unwrap();
    store
        .patch(
            &shared,
            &RowPatch {
                status: Some("active".into()),
                ..RowPatch::default()
            },
        )
        .unwrap();
    drop(store);
    let registry = home.records("agent.jsonl");
    let lines = std::fs::read_to_string(&registry).unwrap();
    let begun = lines.lines().next().unwrap();
    assert!(begun.contains("\"status\":\"attempted\""));
    std::fs::write(&registry, format!("{begun}\n")).unwrap();
    // That record is all there is now, so the store cannot have known more.
    std::fs::remove_file(home.base().join("control/deletions.json")).unwrap();
    assert_ne!(home.rows(), done);
    home.starts();
    assert!(!home.sees(&gate) && !home.sees(&shared) && home.sees(&well));
    assert_eq!(home.rows(), done);
    let lines = std::fs::read_to_string(&registry).unwrap();
    assert!(lines
        .lines()
        .last()
        .unwrap()
        .contains("\"status\":\"committed\""));
}

/// Nobody reads while a record is damaged or missing, and every request says why. As soon as the records are
/// back, they are applied and the store is open.
#[test]
fn a_store_stays_closed_while_records_are_missing_or_damaged() {
    const WHY: &str = "deletion-records-unverified";
    for file in ["agent.jsonl", "agent.withdrawn.log"] {
        for restored in [true, false] {
            for damaged in [true, false] {
                let case = format!("{file} restored={restored} damaged={damaged}");
                let mut home = Home::new();
                let (gate, well) = (home.card(GATE), home.card(WELL));
                let shared = home.share(&well, "workspace");
                let backup = home.back_up();
                home.forget(&gate);
                home.forget(&shared);
                let path = home.records(file);
                let whole = std::fs::read(&path).unwrap();
                if restored {
                    // The archive knew of these records too.
                    let known = home.base().join("control/deletions.json");
                    std::fs::create_dir_all(backup.join("control")).unwrap();
                    std::fs::copy(known, backup.join("control/deletions.json")).unwrap();
                    home.swap(&backup);
                }
                home.stop();
                if damaged {
                    std::fs::write(&path, [b"{}\n".as_slice(), &whole].concat()).unwrap();
                } else {
                    std::fs::remove_file(&path).unwrap();
                }
                home.starts();
                home.recover().unwrap();
                let marker = home.root().join("state").join(MARKER);
                assert_eq!(marker.exists(), restored, "{case}");
                let read = |method: &str, more: Value| {
                    let read = home.call_as("agent", "anna", method, &more);
                    read.err().unwrap_or_else(|| "open".to_owned())
                };
                assert_eq!(read("show", json!({"id":well})), WHY, "{case}");
                assert_eq!(
                    read("list", json!({"q":{"since":0,"limit":9}})),
                    WHY,
                    "{case}"
                );
                assert_eq!(home.recall().unwrap_err(), WHY, "{case}");
                std::fs::write(&path, &whole).unwrap();
                assert!(home.sees(&well) && home.tells(WELL), "{case}");
                assert!(!home.sees(&gate) && !home.sees(&shared), "{case}");
                home.stop();
                home.starts();
                home.recover().unwrap();
                assert!(!marker.exists(), "{case}");
            }
        }
    }
}

/// The tables of a namespace that is only read, and of a generation that is not in use, are closed as well.
#[test]
fn every_namespace_and_generation_is_brought_up_to_date() {
    let namespaces = json!({"namespaces":{"activeWriteNamespace":"now",
        "activeRecallNamespaces":["now"],"legacyReadOnlyNamespaces":["former"],
        "crossNamespaceRecall":true}});
    let mut home = Home::with(&namespaces);
    let (gate, lamp, well) = (home.card(GATE), home.card(LAMP), home.card(WELL));
    let shared = home.share(&well, "workspace");
    home.stop();
    let base = home.base();
    copy(&base.join("now/agent"), &base.join("former/agent"));
    for name in ["now", ".plur1bus-shared"] {
        copy(&base.join(name), &base.join("generations/older").join(name));
    }
    home.starts();
    let backup = home.back_up();
    let corrected = home.correct(&lamp, "The lamp in the hall is broken.");
    home.forget(&corrected);
    home.forget(&gate);
    home.forget(&shared);
    // The former namespace still has them, and nobody is told.
    assert!(!home.tells(GATE) && !home.tells(LAMP));
    home.restore(&backup);
    assert!(!home.tells(GATE) && !home.tells(LAMP) && home.tells(WELL));
    for (id, places) in [(&gate, 3), (&lamp, 3), (&shared, 2)] {
        assert_eq!(home.status(id), vec!["deleted"; places]);
    }
    assert_eq!(home.status(&well), vec!["active"; 3]);
}

/// Whoever changes the generation can bring the other one up to date first.
#[test]
fn a_generation_is_brought_up_to_date_before_it_is_used() {
    let mut home = Home::new();
    let (gate, lamp, well) = (home.card(GATE), home.card(LAMP), home.card(WELL));
    home.forget(&lamp);
    let former = home.host.config();
    next_generation(&mut home);
    home.forget(&gate);
    let base = home.base();
    let go_back = || {
        let never = Cancel::never();
        crate::ops::catch_up::on_opening(&base, &former, false, &never)
    };
    let closed = BTreeSet::from([("agent".to_owned(), gate.clone())]);
    assert_eq!(go_back().unwrap(), closed);
    assert!(go_back().unwrap().is_empty());
    assert_eq!(home.status(&gate), ["deleted"; 2]);
    assert_eq!(home.status(&well), ["active"; 2]);
    // Without the records it says no.
    let path = home.records("agent.jsonl");
    std::fs::rename(&path, path.with_extension("aside")).unwrap();
    let refused = go_back().unwrap_err();
    assert!(crate::ops::catch_up::is_refusal(&refused));
}

/// A table in an old generation is damaged. Nobody can read it, so it keeps nobody waiting, and the store does
/// not claim that its cards were closed.
#[test]
fn a_table_that_nobody_can_open_holds_nobody_up() {
    let mut home = Home::new();
    let (gate, well) = (home.card(GATE), home.card(WELL));
    let broken = home.base().join("generations/broken/agent/memories.lance");
    crate::store::paths::secure_dir(&broken).unwrap();
    std::fs::write(broken.join("nothing"), "").unwrap();
    let backup = home.back_up();
    home.forget(&gate);
    home.restore(&backup);
    assert!(!home.sees(&gate) && home.sees(&well));
    let said = std::fs::read_to_string(home.base().join("control/deletions.json")).unwrap();
    let said: Value = serde_json::from_str(&said).unwrap();
    assert_eq!(said["applied"][""]["agent"]["deletions"], 2, "{said}");
    assert_eq!(
        said["applied"]
            .get("generations/broken")
            .and_then(|it| it.get("agent")),
        None
    );
}

/// Records that were taken over from a plugin: they name persons in another way, a copy by its own ID, and
/// not which cards with the same words stayed.
#[test]
fn records_from_a_plugin_close_what_they_name() {
    let mut home = Home::new();
    let (gate, twin) = (home.card(GATE), home.card(&GATE.to_uppercase()));
    let (well, lamp) = (home.card(WELL), home.card(LAMP));
    let copies = [home.share(&gate, "user"), home.share(&well, "user")];
    home.stop();
    let record = |card: &str, words: &str, more: Value| {
        let mut record = json!({"schemaVersion":1,"tombstoneId":uuid::Uuid::new_v4(),"memoryId":card,
            "canonicalOriginId":card,"agentId":"agent","scope":"agent-private","status":"committed",
            "actor":"telegram:somebody","deletedAt":"2026-12-29T00:00:00.000Z","adopted":1,
            "contentFingerprint":crate::store::tombstone::content_fingerprint(words)});
        for (key, value) in more.as_object().unwrap() {
            record[key] = value.clone();
        }
        format!("{record}\n")
    };
    let records = [
        record(
            &uuid::Uuid::new_v4().to_string(),
            "other words",
            json!({"refs":{"previousVersions":[gate]}}),
        ),
        record(&copies[1], "removed without its words", json!({})),
        record(
            &uuid::Uuid::new_v4().to_string(),
            GATE,
            json!({"deletedAt":"2027-12-29T00:00:00.000Z"}),
        ),
    ];
    let path = home.records("agent.jsonl");
    crate::store::paths::secure_dir(path.parent().unwrap()).unwrap();
    std::fs::write(path, records.concat()).unwrap();
    home.starts();
    assert!(!home.sees(&gate) && !home.sees(&copies[0]) && !home.sees(&copies[1]));
    // The other card with these words was not named, and this store did not come from a backup.
    assert!(home.sees(&twin) && home.sees(&well) && home.sees(&lamp));
    let backup = home.back_up();
    home.restore(&backup);
    assert!(!home.sees(&twin));
    assert!(home.sees(&well) && home.sees(&lamp));
}
