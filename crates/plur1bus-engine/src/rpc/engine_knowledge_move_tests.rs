//! `knowledge-to-person`: what dreams promoted into the workspace goes to the file of its person, and what
//! somebody wrote there stays. On files a real promotion wrote.
use super::handover::{asks, call, core, files_under, id_of};
use super::*;
use crate::{
    context::harness_user_principal,
    contract::EngineError,
    ops::{knowledge_to_person, move_copies},
    recall::knowledge::{private_key_of, PRIVATE_MAX_BYTES},
    store::lock::Lock,
};
use std::{collections::BTreeMap, path::PathBuf, time::Duration};

const NOW: i64 = 1_768_305_600_000;
const ME: &str = "local-owner";
const OTHER: &str = "somebody-else";

const DIRECT_CARD: &str = "The gate <green> & the \"wall\" &amp; the roof:\n\n> are old.";
const GROUP_CARD: &str = "The garden meeting begins at seven.";
const THEIR_CARD: &str = "The river is where somebody else likes to walk.";
const NOBODYS_CARD: &str = "The cellar key hangs behind the door.";
const OLD_CARD: &str = "The house was built a long time ago.";
const CHANGED_CARD: &str = "The fence is made of larch.";
const GONE_CARD: &str = "The boat lies at the pier.";
const NOTE: &str = "\nMy own note: paint it again.\n";
const OWN: &str = "\n## House\n\nThe roof is made of slate, says the owner.\n";

struct Fixture {
    scratch: tempfile::TempDir,
    host: Arc<FakeHost>,
}

impl Fixture {
    fn root(&self) -> &Path {
        self.scratch.path()
    }
    fn base(&self) -> PathBuf {
        self.root().join("db")
    }
    fn engine(&self) -> ProcessEngine {
        ProcessEngine::new(self.host.clone(), Some(Seam::FlatEmbedder)).unwrap()
    }
    fn set_mode(&self, mode: &str) {
        let mut config = serde_json::to_value(self.host.config()).unwrap();
        config["recall"]["contextWeighting"] = json!({"mode":mode});
        config["recall"]["canonicalMinScore"] = json!(-1);
        config["neo"] = json!({"enabled":true});
        config["schicht15"] = json!({"enabled":true});
        self.host
            .set_config(serde_json::from_value(config).unwrap());
    }
    fn workspace(&self) -> PathBuf {
        self.root().join("workspace-agent/memory/KNOWLEDGE.md")
    }
    fn workspace_text(&self) -> String {
        fs::read_to_string(self.workspace()).unwrap()
    }
    fn person(&self, person: &str) -> PathBuf {
        let directory = fs::canonicalize(self.root().join("workspace-agent")).unwrap();
        let workspace = format!("workspace-dir:v1:{}", directory.display());
        let key = private_key_of("agent", &harness_user_principal(person), &workspace).unwrap();
        self.base()
            .join("_knowledge")
            .join(key)
            .join("KNOWLEDGE.md")
    }
    fn person_text(&self, person: &str) -> String {
        fs::read_to_string(self.person(person)).unwrap_or_default()
    }
    fn sql(&self, id: &str, columns: &[(&str, &str)]) {
        let table = self.root().join("db/current/agent");
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let database = lancedb::connect(table.to_str().unwrap()).execute().await;
            let table = database.unwrap().open_table("memories").execute().await;
            let mut update = table.unwrap().update().only_if(format!("id = '{id}'"));
            for (column, value) in columns {
                update = update.column(*column, *value);
            }
            update.execute().await.unwrap();
        });
    }
    fn say(&self, engine: &ProcessEngine, chat: Chat, person: &str, text: &str) -> String {
        let said = json!([{"role":"user","content":text}]);
        let mut turn = chat.turn(self.root(), &format!("run-{text}"), &said);
        turn["principal"]["user"] = json!(harness_user_principal(person));
        capture(engine, serde_json::from_value(turn).unwrap());
        let id = id_of(self.root(), text);
        let settled = [("importance", "0.9"), ("importanceStatus", "'complete'")];
        self.sql(&id, &settled);
        id
    }
    /// As a dream does it.
    fn promote(&self, engine: &ProcessEngine, ids: &[&String]) -> Vec<String> {
        let mut request = asks(self.root(), TERMINAL, &json!({"req":{"ids":ids}}));
        request["p"]["user"] = json!(harness_user_principal("host-and-user"));
        request["a"] = json!({"origin":"system","background":false});
        let done = call(engine, "engine.memory.promote", &request).unwrap();
        let items = done["items"].as_array().unwrap().iter();
        items
            .map(|item| item["reason"].as_str().unwrap().to_owned())
            .collect()
    }
    /// Every file below the scratch directory with its bytes.
    fn everything(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut files = Vec::new();
        files_under(self.root(), &mut files);
        let files = files.into_iter();
        files
            .map(|path| (path.clone(), fs::read(path).unwrap()))
            .collect()
    }
}

/// The cards of a garden, promoted in this order while the check was in `shadow`.
fn garden(cards: &[(Chat, &str, &str)]) -> (Fixture, Vec<String>) {
    let scratch = scratch();
    let host = core(scratch.path(), "shadow");
    let f = Fixture { scratch, host };
    f.set_mode("shadow");
    let engine = f.engine();
    let say = |(chat, person, text): &(Chat, &str, &str)| f.say(&engine, *chat, person, text);
    let ids = cards.iter().map(say).collect::<Vec<_>>();
    let done = f.promote(&engine, &ids.iter().collect::<Vec<_>>());
    assert_eq!(done, vec!["integrated"; cards.len()]);
    engine.close(None).unwrap();
    (f, ids)
}
/// The section of a card, from its marker to the end of its quote.
fn section(text: &str, id: &str) -> String {
    let at = text.find(&format!("· {id}\n")).unwrap();
    let start = text[..at].rfind("<!-- plur1bus-promotion:").unwrap();
    let mut end = at + text[at..].find("\n\n").unwrap() + 2;
    for line in text[end..].split_inclusive('\n') {
        if !line.starts_with('>') {
            break;
        }
        end += line.len();
    }
    text[start..end].to_owned()
}

/// Every kind of section at once: what moves, what stays and why, and that nothing else changes.
#[test]
fn copies_go_to_their_persons_and_everything_else_stays() {
    let (f, ids) = garden(&[
        (DIRECT, ME, DIRECT_CARD),
        (GROUP, ME, GROUP_CARD),
        (GROUP, OTHER, THEIR_CARD),
        (DIRECT, ME, NOBODYS_CARD),
        (DIRECT, ME, OLD_CARD),
        (DIRECT, ME, CHANGED_CARD),
        (DIRECT, ME, GONE_CARD),
    ]);
    let promoted = f.workspace_text();
    let sections = ids
        .iter()
        .map(|id| section(&promoted, id))
        .collect::<Vec<_>>();
    f.sql(&ids[3], &[("ownerUserId", "''")]);
    let nothing = ["sessionKey", "sensitivity", "sensitivitySource"].map(|name| (name, "NULL"));
    f.sql(&ids[4], &nothing);
    let engine = f.engine();
    let forget = asks(f.root(), DIRECT, &json!({"id":ids[6]}));
    call(&engine, "engine.memory.forget", &forget).unwrap();
    engine.close(None).unwrap();
    // Somebody works with the file as well.
    let changed = sections[5].replace("larch", "oak");
    let unmarked = sections[1].split_once('\n').unwrap().1;
    let edited = promoted
        .replace(&sections[5], &changed)
        .replace(&sections[1], &format!("{}{NOTE}", sections[1]));
    let edited = format!("{edited}{OWN}\n{unmarked}");
    fs::write(f.workspace(), &edited).unwrap();

    let expected = |applied: bool, changed: usize, copies: usize, moved: usize, notes: usize| {
        json!({
            "applied": applied, "files": 1, "changedFiles": changed, "copies": copies,
            "moved": moved, "alreadyInPersonFile": 0, "notesKept": notes,
            "stay": {"readInEveryChat": 1, "withoutProvedPerson": 1, "cardGone": 1,
                "changedByHand": 1, "withoutMarker": 1, "personFileFull": 0},
            "busyFiles": 0, "backup": null,
        })
    };
    let before = f.everything();
    let numbers = knowledge_to_person(&f.base(), NOW, false).unwrap();
    assert_eq!(numbers, expected(false, 1, 8, 3, 1), "{numbers:#}");
    assert!(
        f.everything() == before,
        "without --apply nothing is written"
    );

    let mut numbers = knowledge_to_person(&f.base(), NOW, true).unwrap();
    let backup = numbers["backup"].take();
    assert_eq!(numbers, expected(true, 1, 8, 3, 1), "{numbers:#}");
    let date = "2026-01-13";
    let rest = format!(
        "# Knowledge\n## {date}\n{NOTE}\n{}\n{}\n{changed}\n{}{OWN}\n{unmarked}",
        sections[3], sections[4], sections[6]
    );
    let rest = rest.replacen("# Knowledge\n", "# Knowledge\n\n", 1);
    assert_eq!(f.workspace_text(), rest);
    let mine = format!("# Knowledge\n\n{}\n{}", sections[0], sections[1]);
    assert_eq!(f.person_text(ME), mine);
    let theirs = format!("# Knowledge\n\n{}", sections[2]);
    assert_eq!(f.person_text(OTHER), theirs);
    // The old file lies aside with the place it came from, and no card changed.
    let kept = f.base().join(backup.as_str().unwrap()).join("0");
    let aside = fs::read_to_string(kept.join("workspace.md")).unwrap();
    assert_eq!(aside, edited);
    let place = fs::read_to_string(kept.join("place.json")).unwrap();
    let place = serde_json::from_str::<Value>(&place).unwrap();
    let place = PathBuf::from(place["workspace.md"].as_str().unwrap());
    assert_eq!(
        fs::canonicalize(place).unwrap(),
        fs::canonicalize(f.workspace()).unwrap()
    );
    let after = f.everything();
    let is_file = |path: &&PathBuf| !path.to_string_lossy().to_lowercase().contains("knowledge");
    for path in before.keys().chain(after.keys()).filter(is_file) {
        let lock = path.extension().is_some_and(|end| end == "lock");
        assert!(lock || before.get(path) == after.get(path), "{path:?}");
    }

    // There is nothing left to do, and that writes nothing.
    let numbers = knowledge_to_person(&f.base(), NOW, true).unwrap();
    assert_eq!(numbers, expected(true, 0, 5, 0, 0), "{numbers:#}");
    assert!(f.everything() == after);
}

/// After the move recall finds the copies where their cards are, in the file of the person, and a dream
/// does not promote the cards again.
#[test]
fn a_moved_copy_is_recalled_from_the_file_of_the_person() {
    let (f, ids) = garden(&[(DIRECT, ME, GONE_CARD), (GROUP, ME, GROUP_CARD)]);
    // Recall in the workspace has made its cache, which holds the texts too.
    let cache = f
        .root()
        .join("workspace-agent/.adaptive-learning/knowledge-cache.json");
    fs::write(
        &cache,
        format!("{{\"chunks\":[{{\"text\":\"{GONE_CARD}\"}}]}}"),
    )
    .unwrap();
    knowledge_to_person(&f.base(), NOW, true).unwrap();
    assert!(!cache.exists());
    assert_eq!(f.workspace_text(), "# Knowledge\n");
    f.set_mode("active");
    let engine = f.engine();
    let recalled = |chat: Chat| {
        let asked = asks(f.root(), chat, &json!({}));
        let query =
            json!({"query":"What about the house?","principal":asked["p"],"agent":asked["a"]});
        let request = json!({"query":query,"options":{"reranker":"off"}});
        call(&engine, "engine.recall", &request)
            .unwrap()
            .to_string()
    };
    let copy = |id: &str| format!("· {id}");
    let found = recalled(DIRECT);
    assert!(found.contains(&copy(&ids[0])), "{found}");
    assert!(!found.contains(GROUP_CARD), "{found}");
    for chat in [GROUP, TERMINAL] {
        let found = recalled(chat);
        assert!(!ids.iter().any(|id| found.contains(&copy(id))), "{chat:?}");
    }
}

/// Cut off at any point, no copy is lost, and the next run ends where one that was not cut off does.
#[test]
fn a_run_that_was_cut_off_is_finished_by_the_next() {
    for (at, there) in [("kept-aside", 0), ("in-person-file", 2)] {
        let (f, ids) = garden(&[(DIRECT, ME, DIRECT_CARD), (GROUP, ME, GROUP_CARD)]);
        let promoted = f.workspace_text();
        let stop = |step: &str| {
            if step == at {
                return Err(EngineError::from(StoreError::Unavailable));
            }
            Ok(())
        };
        assert!(move_copies(&f.base(), NOW, true, &stop).is_err(), "{at}");
        assert_eq!(f.workspace_text(), promoted, "{at}");
        assert_eq!(f.person_text(ME).matches("## ").count(), there, "{at}");
        let numbers = knowledge_to_person(&f.base(), NOW, true).unwrap();
        assert_eq!(numbers["alreadyInPersonFile"], there, "{at}");
        assert_eq!(numbers["moved"], 2 - there, "{at}");
        assert_eq!(f.workspace_text(), "# Knowledge\n", "{at}");
        let [one, two] = [&ids[0], &ids[1]].map(|id| section(&promoted, id));
        let mine = format!("# Knowledge\n\n{one}\n{two}");
        assert_eq!(f.person_text(ME), mine, "{at}");
    }
}

/// While a promotion holds its locks the file is left alone and counted.
#[test]
fn a_file_somebody_writes_is_left_alone() {
    for name in ["knowledge-update.lock", "knowledge-pending.lock"] {
        let (f, _) = garden(&[(DIRECT, ME, DIRECT_CARD)]);
        let place = f.root().join("workspace-agent/.adaptive-learning");
        let lock = Lock::try_acquire(&place.join(name), Duration::from_secs(300), None);
        let lock = lock.unwrap().unwrap();
        let before = f.everything();
        let numbers = knowledge_to_person(&f.base(), NOW, true).unwrap();
        assert_eq!(numbers["busyFiles"], 1, "{name}: {numbers:#}");
        assert_eq!(numbers["changedFiles"], 0, "{name}: {numbers:#}");
        assert_eq!(numbers["backup"], Value::Null, "{name}");
        assert!(f.everything() == before, "{name}");
        drop(lock);
        let numbers = knowledge_to_person(&f.base(), NOW, true).unwrap();
        assert_eq!(numbers["moved"], 1, "{name}: {numbers:#}");
    }
}

/// Recall reads no file of a person beyond its limit, so a copy that does not fit stays where it is. The
/// file of a person is kept aside as well before it grows.
#[test]
fn a_full_file_of_a_person_takes_no_more() {
    let (f, ids) = garden(&[(DIRECT, ME, DIRECT_CARD), (GROUP, OTHER, THEIR_CARD)]);
    let promoted = f.workspace_text();
    let full = "x".repeat(PRIVATE_MAX_BYTES - 10);
    for (person, text) in [(ME, full.as_str()), (OTHER, "# Mine")] {
        fs::create_dir_all(f.person(person).parent().unwrap()).unwrap();
        fs::write(f.person(person), text).unwrap();
    }
    let numbers = knowledge_to_person(&f.base(), NOW, true).unwrap();
    assert_eq!(numbers["stay"]["personFileFull"], 1, "{numbers:#}");
    assert_eq!(numbers["moved"], 1, "{numbers:#}");
    assert_eq!(f.person_text(ME), full);
    let [mine, theirs] = [&ids[0], &ids[1]].map(|id| section(&promoted, id));
    assert_eq!(f.person_text(OTHER), format!("# Mine\n\n{theirs}"));
    assert_eq!(f.workspace_text(), format!("# Knowledge\n\n{mine}"));
    let mut aside = Vec::new();
    files_under(&f.base().join("_knowledge-backup"), &mut aside);
    let kept = |path: &&PathBuf| path.to_string_lossy().contains("person-");
    let kept = aside.iter().filter(kept).collect::<Vec<_>>();
    assert_eq!(kept.len(), 1, "{aside:?}");
    assert_eq!(fs::read_to_string(kept[0]).unwrap(), "# Mine");
}

/// A card whose rows name two persons, one the Harness does not know, and one shared from another agent
/// are nobody's for sure.
#[test]
fn a_copy_moves_only_to_a_certain_person() {
    let known = format!("'{}'", harness_user_principal(ME));
    let earlier = format!("'user:v1:{}'", "ab".repeat(32));
    for (column, value, moves) in [
        ("ownerUserId", known.as_str(), 1),
        ("ownerUserId", earlier.as_str(), 0),
        ("storedBy", "'other'", 0),
        ("workspaceId", "'workspace:v1:elsewhere'", 0),
    ] {
        let (f, ids) = garden(&[(DIRECT, ME, DIRECT_CARD)]);
        f.sql(&ids[0], &[(column, value)]);
        let numbers = knowledge_to_person(&f.base(), NOW, false).unwrap();
        assert_eq!(numbers["moved"], moves, "{column} {value}: {numbers:#}");
    }
    // The same card in a second namespace, of somebody else.
    for (person, moves) in [(ME, 1), (OTHER, 0)] {
        let (f, ids) = garden(&[(DIRECT, ME, DIRECT_CARD)]);
        let mut files = Vec::new();
        let table = f.base().join("current/agent");
        files_under(&table, &mut files);
        for file in files {
            let copy = f.base().join("second/agent");
            let copy = copy.join(file.strip_prefix(&table).unwrap());
            fs::create_dir_all(copy.parent().unwrap()).unwrap();
            fs::copy(&file, copy).unwrap();
        }
        let owner = format!("'{}'", harness_user_principal(person));
        f.sql(&ids[0], &[("ownerUserId", &owner)]);
        let numbers = knowledge_to_person(&f.base(), NOW, false).unwrap();
        assert_eq!(numbers["moved"], moves, "{person}: {numbers:#}");
        assert_eq!(numbers["stay"]["withoutProvedPerson"], 1 - moves);
    }
}
