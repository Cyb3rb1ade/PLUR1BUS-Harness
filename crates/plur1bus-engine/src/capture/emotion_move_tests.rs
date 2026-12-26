//! The mood of an agent with a fixed workspace key goes with its directory. The files from before
//! are written as the engine wrote them: their name and their owner hold the path.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "isolated fixture errors are fatal"
)]

use super::*;
use crate::{
    context::{harness_user_principal, principal_key, workspace_keys::forget_store},
    contract::testing::FakeHost,
    rpc::diagnostics::reported,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

const NOW: i64 = 1_768_305_600_000;
const HOUR: i64 = 3_600_000;
const AGENT: &str = "alpha";
const PREFIX: &str = ".emotional-state-";

/// One home: a store with its key file, and the directory of the agent.
struct Home {
    base: PathBuf,
    directory: PathBuf,
    host: Arc<FakeHost>,
}

fn scratch() -> tempfile::TempDir {
    tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap()
}
fn key_of(directory: &Path) -> String {
    format!("workspace-dir:v1:{}", directory.display())
}
fn person(name: &str) -> String {
    harness_user_principal(name)
}
fn agent() -> AgentContext {
    serde_json::from_value(json!({"origin":"user","background":false})).unwrap()
}
/// Every file in `directory` with its bytes.
fn listing(directory: &Path) -> Vec<(String, Vec<u8>)> {
    let entries = fs::read_dir(directory).unwrap().flatten();
    let files = entries.filter(|entry| entry.path().is_file());
    let mut found: Vec<_> = files
        .map(|entry| {
            let name = entry.file_name().into_string().unwrap();
            (name, fs::read(entry.path()).unwrap())
        })
        .collect();
    found.sort();
    found
}
/// The owner as it stood in the file while the path was a part of it. The order counts for the name.
fn earlier_owner(agent: &str, user: &str, key: &str, directory: &Path) -> String {
    let [key, directory] = [json!(key), json!(directory)];
    format!(
        r#"{{"version":1,"agentId":"{agent}","workspaceIdentity":{key},"ownerUserId":"{user}","directory":{directory}}}"#
    )
}
fn earlier_name(owner: &str) -> String {
    format!("{PREFIX}{:x}.json", Sha256::digest(owner.as_bytes()))
}
/// A state with that much joy, as it was at `at`. The Node engine writes it so, without an owner.
fn state_of(agent: &str, joy: f64, at: i64) -> Value {
    json!({"agentId":agent, "ts":at, "label":"x", "state":{"version":2, "current":{"joy":joy},
        "nuanceState":{}, "lastUpdateAt":at}})
}
fn earlier(owner: &str, joy: f64, at: i64) -> String {
    let agent = serde_json::from_str::<Value>(owner).unwrap()["agentId"].clone();
    let mut record = state_of(agent.as_str().unwrap(), joy, at);
    record["ownership"] = Value::Null;
    record.to_string().replace("null", owner)
}

impl Home {
    fn new(root: &Path, directory: PathBuf) -> Self {
        fs::create_dir_all(&directory).unwrap();
        let base = root.join("db");
        fs::create_dir_all(&base).unwrap();
        let host = Arc::new(FakeHost::new(
            root.join("state"),
            serde_json::from_value(json!({"baseDbPath":base})).unwrap(),
        ));
        host.set_now_ms(NOW);
        host.set_workspace(&AGENT.parse().unwrap(), directory.clone());
        Self {
            base,
            directory,
            host,
        }
    }
    fn fix(&self, key: &str) {
        StateFile::store(
            &self.base.join("control/workspace-keys.json"),
            &json!({"schemaVersion":1, "agents":[{"agentId":AGENT, "workspaceKey":key,
                "source":"import", "recordedAt":NOW}]}),
        )
        .unwrap();
    }
    /// The whole directory is somewhere else, and the host says so.
    fn moves(&mut self, to: PathBuf) {
        fs::rename(&self.directory, &to).unwrap();
        self.host.set_workspace(&AGENT.parse().unwrap(), to.clone());
        self.directory = to;
    }
    /// As after a restart.
    fn store(&self) -> MoodStore {
        MoodStore::new(self.host.clone(), Json::Null).unwrap()
    }
    fn principal(&self, user: &str) -> Principal {
        serde_json::from_value(
            json!({"agentId":AGENT, "workspace":key_of(&self.directory), "user":user,
            "channel":"telegram", "accountId":"fixture",
            "chat":{"id":"fixture","kind":"direct"}, "trust":"proved"}),
        )
        .unwrap()
    }
    fn try_joy(&self, user: &str) -> Result<f64, EngineError> {
        let project = |state: &mut EmotionalState, now| {
            let state: Value =
                serde_json::from_str(&write_json(&state.serialize_state(now)?)).unwrap();
            Ok(state["current"]["joy"].as_f64().unwrap())
        };
        self.store()
            .read(&self.principal(user), &agent(), &Cancel::never(), project)
    }
    fn joy(&self, user: &str) -> f64 {
        self.try_joy(user).unwrap()
    }
    fn try_feel(&self, user: &str) -> Result<MoodCommit<()>, EngineError> {
        let score = parse_json(r#"{"joy":0.8,"trust":0.4,"emotionalIntensity":0.7}"#).unwrap();
        self.store().update(
            &self.principal(user),
            &agent(),
            &Cancel::never(),
            |state, now| state.apply_emotion(&score, now),
        )
    }
    fn feel(&self, user: &str) {
        assert!(self.try_feel(user).unwrap().display_written);
    }
    fn put(&self, name: &str, content: &str) {
        fs::write(self.directory.join(name), content).unwrap();
    }
    /// An earlier file of `user` from when the agent worked in `directory`.
    fn put_earlier(&self, user: &str, key: &str, directory: &Path, joy: f64, at: i64) -> PathBuf {
        let owner = earlier_owner(AGENT, user, key, directory);
        let name = earlier_name(&owner);
        self.put(&name, &earlier(&owner, joy, at));
        self.directory.join(name)
    }
    fn states(&self) -> Vec<String> {
        let names = listing(&self.directory).into_iter().map(|file| file.0);
        names.filter(|name| name.starts_with(PREFIX)).collect()
    }
}
fn owner_in(path: &Path) -> Value {
    let record: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    record["ownership"].clone()
}

/// The helpers above write what the engine wrote: it reads such a file where nothing has changed.
#[test]
fn without_a_fixed_key_nothing_is_different() {
    let root = scratch();
    let mut home = Home::new(root.path(), root.path().join("one"));
    let (ann, key) = (person("ann"), key_of(&home.directory));
    let fresh = home.joy(&ann);
    let file = home.put_earlier(&ann, &key, &home.directory, 0.9, NOW);
    assert_eq!(home.joy(&ann), 0.9);
    fs::remove_file(&file).unwrap();
    home.feel(&ann);
    assert_eq!(home.states(), [file.file_name().unwrap().to_str().unwrap()]);
    let owner = earlier_owner(AGENT, &ann, &key, &home.directory);
    let expected: Value = serde_json::from_str(&owner).unwrap();
    assert_eq!(owner_in(&file), expected);
    // Nor is the shared file of an older identity taken that names another directory.
    let old = principal_key("telegram", "fixture", "ann");
    let owner = earlier_owner(AGENT, &old, &key, &root.path().join("elsewhere"));
    home.put(STATE, &earlier(&owner, 0.9, NOW));
    assert!(home.try_joy(&old).is_err());
    // A move without a fixed key gives another key, and with it another mood.
    home.moves(root.path().join("two"));
    assert_eq!(home.joy(&ann), fresh);
    home.feel(&ann);
    assert_eq!(home.states().len(), 2);
}

#[test]
fn the_mood_goes_with_the_directory_and_its_file_no_longer_names_it() {
    let root = scratch();
    let mut home = Home::new(root.path(), root.path().join("one"));
    let (ann, key) = (person("ann"), key_of(&home.directory));
    let fresh = home.joy(&ann);
    home.feel(&ann);
    let (felt, before) = (home.joy(&ann), listing(&home.directory));
    assert!(felt > fresh);
    home.fix(&key);
    home.moves(root.path().join("two"));
    assert_eq!(home.joy(&ann), felt);
    assert_eq!(listing(&home.directory), before, "reading writes nothing");
    home.feel(&ann);
    let after = listing(&home.directory);
    assert!(
        before.iter().all(|file| after.contains(file)),
        "left as it was"
    );
    let new: Vec<_> = after.iter().filter(|file| !before.contains(file)).collect();
    let [display, state] = &new[..] else {
        panic!("{} new files", new.len())
    };
    assert!(display.0.starts_with(".current-mood-"));
    assert!(String::from_utf8_lossy(&display.1).contains("agent: alpha"));
    let expected =
        json!({"version":2, "agentId":AGENT, "workspaceIdentity":key, "ownerUserId":ann});
    assert_eq!(owner_in(&home.directory.join(&state.0)), expected);
    // From now on a move changes nothing at all, and what lies there from before is not asked again.
    let felt = home.joy(&ann);
    home.moves(root.path().join("three"));
    home.put_earlier(&ann, &key, &root.path().join("one"), 0.01, NOW + HOUR);
    assert_eq!(home.joy(&ann), felt);
    home.feel(&ann);
    assert_eq!(home.states().len(), 2);
}

/// The engine writes the key of every agent down by itself. That must not cost the mood either.
#[test]
fn a_key_that_is_fixed_in_place_keeps_the_mood() {
    let root = scratch();
    let home = Home::new(root.path(), root.path().join("one"));
    let ann = person("ann");
    home.feel(&ann);
    let felt = home.joy(&ann);
    home.fix(&key_of(&home.directory));
    assert_eq!(home.joy(&ann), felt);
    home.feel(&ann);
    assert_eq!(home.states().len(), 2);
    assert!(home.joy(&ann) > felt);
}

#[test]
fn of_several_earlier_moods_the_newest_by_content_counts_and_the_others_are_named() {
    let root = scratch();
    let home = Home::new(root.path(), root.path().join("three"));
    let (ann, one) = (person("ann"), root.path().join("one"));
    let key = key_of(&one);
    home.fix(&key);
    let files = [
        home.put_earlier(&ann, &key, &one, 0.2, NOW - 3 * HOUR),
        home.put_earlier(&ann, &key, &root.path().join("two"), 0.9, NOW),
        home.put_earlier(&ann, &key, &home.directory, 0.3, NOW - 2 * HOUR),
    ];
    // The time of the file says the opposite: a copy or a backup sets it anew.
    for (hours, file) in [3, 1, 2].into_iter().zip(&files) {
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + hours * 3600);
        let file = fs::OpenOptions::new().write(true).open(file).unwrap();
        file.set_modified(at).unwrap();
    }
    let before = listing(&home.directory);
    reported::take();
    assert_eq!(home.joy(&ann), 0.9);
    assert_eq!(reported::take(), [], "nothing is taken over by reading");
    home.feel(&ann);
    assert_eq!(reported::take(), [("mood", "earlier-file-left")]);
    assert!(home.joy(&ann) > 0.8);
    home.feel(&ann);
    assert_eq!(reported::take(), [], "said once");
    let after = listing(&home.directory);
    assert!(before.iter().all(|file| after.contains(file)));
}

#[test]
fn only_what_is_proved_to_be_of_this_agent_person_and_key_is_taken() {
    let root = scratch();
    let home = Home::new(root.path(), root.path().join("two"));
    let (ann, one) = (person("ann"), root.path().join("one"));
    let key = key_of(&one);
    home.fix(&key);
    let fresh = home.joy(&ann);
    home.put_earlier(&person("bob"), &key, &one, 0.9, NOW);
    home.put_earlier(&ann, &key_of(&home.directory), &home.directory, 0.9, NOW);
    let owner = earlier_owner("beta", &ann, &key, &one);
    home.put(&earlier_name(&owner), &earlier(&owner, 0.9, NOW));
    // Hers by what it says, under a name that says otherwise.
    let owner = earlier_owner(AGENT, &ann, &key, &one);
    let other_name = format!("{PREFIX}{}.json", "0".repeat(64));
    home.put(&other_name, &earlier(&owner, 0.9, NOW));
    // The Node engine names no owner.
    home.put(STATE, &state_of(AGENT, 0.9, NOW).to_string());
    let before = listing(&home.directory);
    reported::take();
    assert_eq!(home.joy(&ann), fresh);
    home.feel(&ann);
    assert_eq!(reported::take(), [], "none of this is hers");
    let after = listing(&home.directory);
    assert!(before.iter().all(|file| after.contains(file)));

    // One that cannot be read may be hers. It is left, and said.
    let cy = person("cy");
    home.put(&format!("{PREFIX}{}.json", "1".repeat(64)), "{\"agentId\":");
    home.feel(&cy);
    assert_eq!(reported::take(), [("mood", "earlier-file-unreadable")]);
}

#[cfg(unix)]
#[test]
fn an_earlier_file_behind_a_link_is_not_followed() {
    let root = scratch();
    let home = Home::new(root.path(), root.path().join("two"));
    let (ann, one) = (person("ann"), root.path().join("one"));
    home.fix(&key_of(&one));
    let fresh = home.joy(&ann);
    let file = home.put_earlier(&ann, &key_of(&one), &one, 0.9, NOW);
    let target = root.path().join("elsewhere.json");
    fs::rename(&file, &target).unwrap();
    std::os::unix::fs::symlink(&target, &file).unwrap();
    assert_eq!(home.joy(&ann), fresh);
}

/// What was not taken over is there for the next attempt.
#[test]
fn an_update_that_is_given_up_takes_nothing_over() {
    let root = scratch();
    let home = Home::new(root.path(), root.path().join("two"));
    let (ann, one) = (person("ann"), root.path().join("one"));
    home.fix(&key_of(&one));
    home.put_earlier(&ann, &key_of(&one), &one, 0.9, NOW);
    let before = listing(&home.directory);
    let store = Arc::new(home.store());
    let update = || {
        let (p, a) = (home.principal(&ann), agent());
        store.update_deferred(&p, &a, &Cancel::never(), |state, now| state.snapshot(now))
    };
    drop(update().unwrap());
    assert_eq!(listing(&home.directory), before);
    let cancelled = Cancel::never();
    cancelled.cancel();
    assert!(update().unwrap().1.commit(&cancelled).is_err());
    assert_eq!(listing(&home.directory), before);
    assert_eq!(home.joy(&ann), 0.9);
    assert!(update().unwrap().1.commit(&Cancel::never()).unwrap());
    assert_eq!(home.states().len(), 2);
    assert_eq!(home.joy(&ann), 0.9);
}

#[test]
fn while_the_key_file_is_damaged_nothing_is_taken_over() {
    let root = scratch();
    let mut home = Home::new(root.path(), root.path().join("one"));
    let (ann, key) = (person("ann"), key_of(&home.directory));
    home.feel(&ann);
    let felt = home.joy(&ann);
    home.fix(&key);
    let file = home.base.join("control/workspace-keys.json");
    let good = fs::read(&file).unwrap();
    let aside = home.base.join("aside.json");
    home.moves(root.path().join("two"));
    let before = listing(&home.directory);
    fs::write(&file, "{\"schemaVersion\":1,").unwrap();
    assert!(home.try_joy(&ann).is_err());
    assert!(home.try_feel(&ann).is_err());
    fs::rename(&file, &aside).unwrap();
    assert!(home.try_feel(&ann).is_err(), "nor while it is gone");
    assert_eq!(listing(&home.directory), before);
    fs::rename(&aside, &file).unwrap();
    fs::write(&file, good).unwrap();
    assert_eq!(home.joy(&ann), felt);
}

/// Both copies have the same key and find the same files, each in its own directory.
#[test]
fn two_copies_of_one_home_go_on_for_themselves() {
    let root = scratch();
    let original = Home::new(&root.path().join("a"), root.path().join("a/work"));
    let (ann, key) = (person("ann"), key_of(&original.directory));
    original.feel(&ann);
    let felt = original.joy(&ann);
    let copy = Home::new(&root.path().join("b"), root.path().join("b/work"));
    for (name, bytes) in listing(&original.directory) {
        fs::write(copy.directory.join(name), bytes).unwrap();
    }
    original.fix(&key);
    copy.fix(&key);
    let untouched = listing(&original.directory);
    assert_eq!(copy.joy(&ann), felt);
    copy.feel(&ann);
    assert_eq!(listing(&original.directory), untouched);
    assert_eq!(original.joy(&ann), felt);
    let copied = listing(&copy.directory);
    original.feel(&ann);
    original.feel(&ann);
    assert_eq!(listing(&copy.directory), copied);
    assert_eq!(original.states(), copy.states(), "the names hold no path");
    assert!(original.joy(&ann) > copy.joy(&ann));
}

/// Persons from before the local identities share one file name in a directory. Only its owner changes.
#[test]
fn the_shared_file_of_an_older_identity_goes_on_as_well() {
    let root = scratch();
    let mut home = Home::new(root.path(), root.path().join("one"));
    let old = principal_key("telegram", "fixture", "ann");
    let other = principal_key("telegram", "fixture", "bob");
    let key = key_of(&home.directory);
    home.feel(&old);
    let felt = home.joy(&old);
    home.fix(&key);
    home.moves(root.path().join("two"));
    assert_eq!(home.joy(&old), felt);
    assert!(home.try_joy(&other).is_err(), "still nobody else's");
    home.feel(&old);
    let names: Vec<_> = listing(&home.directory)
        .into_iter()
        .map(|it| it.0)
        .collect();
    assert_eq!(names, [DISPLAY, STATE]);
    assert_eq!(owner_in(&home.directory.join(STATE))["version"], 2);
    assert!(home.try_feel(&other).is_err());
    let felt = home.joy(&old);
    // Back in the old place and without a fixed key the same key is the directory's.
    home.moves(root.path().join("one"));
    fs::remove_file(home.base.join("control/workspace-keys.json")).unwrap();
    forget_store(&home.base);
    assert_eq!(home.joy(&old), felt);
    home.feel(&old);
    assert_eq!(owner_in(&home.directory.join(STATE))["version"], 1);
}
