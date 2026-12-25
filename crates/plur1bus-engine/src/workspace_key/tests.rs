//! The command on a Harness home as an import of a plugin 7.29.3 store leaves it: the tables are
//! copied, the agents work in directories of their own, and nobody has started a Core yet.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "isolated fixture errors are fatal"
)]

#[path = "../../tests/support/plugin_7293.rs"]
mod plugin_7293;
#[path = "repair_tests.rs"]
mod repair_tests;

use super::*;
use crate::{
    context::workspace_keys::STOP_BEFORE_NOTES, store::identity::canonical_identity,
    store::state_file::StateFile,
};
use plugin_7293::{FRESH_AGENT as ALPHA, MIGRATED_AGENT as BETA};

/// Registered, and without a card.
const GAMMA: &str = "agent-gamma";
const KEYS: &str = "control/workspace-keys.json";

struct Imported {
    _scratch: tempfile::TempDir,
    home: PathBuf,
    base: PathBuf,
    /// The key the plugin's cards carry.
    old: String,
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().map(Result::unwrap) {
        let destination = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &destination);
        } else {
            fs::copy(entry.path(), destination).unwrap();
        }
    }
}

fn imported() -> Imported {
    let scratch = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let root = scratch.path().to_owned();
    let (_, identity, identity_id) = canonical_identity(
        &serde_json::from_value(json!({
            "provider":"local-transformers", "model":"fixture-space", "revision":"1",
            "dimension":4, "normalization":"l2", "prefixScheme":"[]", "instruction":"",
            "dtype":"float32", "tokenCap":null, "pooling":"mean", "artifacts":[]
        }))
        .unwrap(),
    )
    .unwrap();
    let old = format!(
        "workspace-dir:v1:{}",
        root.join("plugin/workspace").display()
    );
    let source = plugin_7293::build(
        &root,
        &plugin_7293::Setup {
            identity_json: &identity,
            identity_id: &identity_id,
            dimension: 4,
            workspace_identity: &old,
            user_principal: "user:v1:fixture",
        },
    );
    let home = root.join("home");
    let base = home.join("state/lancedb");
    for partition in &source.partitions {
        let relative = &partition.relative;
        copy(&source.base.join(relative), &base.join(relative));
    }
    for agent in [ALPHA, BETA, GAMMA] {
        fs::create_dir_all(home.join("agents").join(agent).join("workspace")).unwrap();
    }
    let config = json!({"schemaVersion":1, "agents":{ALPHA:{}, BETA:{}, GAMMA:{}}});
    fs::write(home.join("config.json"), config.to_string()).unwrap();
    Imported {
        _scratch: scratch,
        home,
        base,
        old,
    }
}

impl Imported {
    fn directory(&self, agent: &str) -> String {
        directory_key(&Home(self.home.clone()), agent)
            .unwrap()
            .unwrap()
    }

    fn call(&self, action: Action, apply: Option<Apply>, paths: bool) -> Result<Outcome, Failure> {
        run(&Request {
            home: self.home.clone(),
            action,
            apply,
            paths,
        })
    }

    fn set(&self, agent: &str, key: &str, share_with: &[&str]) -> Action {
        Action::Set {
            agent: agent.into(),
            key: id_of(key),
            share_with: share_with.iter().map(|&other| other.into()).collect(),
        }
    }

    fn clear(&self, agent: &str) -> Action {
        Action::Clear {
            agent: agent.into(),
        }
    }

    /// Plan and apply, as the CLI does after the question.
    fn apply(&self, action: impl Fn() -> Action) -> Result<Outcome, Failure> {
        let plan = self.call(action(), None, false)?;
        self.call(action(), Some(self.as_planned(&plan)), false)
    }

    fn as_planned(&self, plan: &Outcome) -> Apply {
        Apply {
            revision: plan.value["revision"].as_str().unwrap().into(),
            backup: self.home.join("backups/copy"),
        }
    }

    fn show(&self, agent: &str) -> Value {
        let action = Action::Show {
            agent: Some(agent.into()),
        };
        self.call(action, None, false).unwrap().value["agents"][0].clone()
    }

    /// `(agent, key, source, shared with)` of every entry.
    fn entries(&self) -> Vec<(String, String, String, Vec<String>)> {
        let Some(value) = StateFile::<Value>::load(&self.base.join(KEYS)).unwrap() else {
            return Vec::new();
        };
        let text = |value: &Value| value.as_str().unwrap().to_owned();
        let entries = value["agents"].as_array().unwrap().iter();
        entries
            .map(|entry| {
                let shared = entry["sharedWith"].as_array().unwrap();
                (
                    text(&entry["agentId"]),
                    text(&entry["workspaceKey"]),
                    text(&entry["source"]),
                    shared.iter().map(text).collect(),
                )
            })
            .collect()
    }

    fn write_entries(&self, entries: &[(&str, &str, &str, &[&str])]) {
        let agents = entries.iter().map(|(agent, key, source, shared)| {
            json!({"agentId":agent, "workspaceKey":key, "source":source,
                "recordedAt":1_796_083_200_000_i64, "sharedWith":shared})
        });
        let document = json!({"schemaVersion":1, "agents":agents.collect::<Vec<_>>()});
        StateFile::store(&self.base.join(KEYS), &document).unwrap();
    }

    fn note(&self, agent: &str) -> Option<String> {
        let path = self.base.join(format!("_workspace-keys/{agent}.json"));
        let note = StateFile::<Value>::load(&path).unwrap()?;
        Some(note["workspaceKey"].as_str().unwrap().into())
    }

    /// Whether the engine would serve the agent: entries, notes and directories agree.
    fn served(&self, agent: &str) -> bool {
        let keys = KeyFile::load(&self.base).unwrap();
        let fixed = keys.fixed(agent).map(|fixed| fixed.key.to_owned());
        let agrees = match keys.noted(agent) {
            Noted::No => true,
            Noted::Key(noted) => fixed == Some(noted),
            Noted::Unreadable => false,
        };
        agrees && keys.serves(&Home(self.home.clone()), agent).unwrap()
    }
}

/// Every file below `directory` with its bytes.
fn files_of(directory: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    for entry in fs::read_dir(directory).unwrap().map(Result::unwrap) {
        if entry.file_type().unwrap().is_dir() {
            found.extend(files_of(&entry.path()));
        } else {
            found.insert(entry.path(), fs::read(entry.path()).unwrap());
        }
    }
    found
}

fn key_in<'a>(view: &'a Value, key: &str) -> &'a Value {
    let mut keys = view["keys"].as_array().unwrap().iter();
    keys.find(|entry| entry["key"] == id_of(key)).unwrap()
}

#[test]
fn after_an_import_show_names_the_old_key_and_set_fixes_it() {
    let home = imported();
    let untouched = files_of(&home.home);
    let view = home.show(ALPHA);
    assert_eq!(view["fixed"], Value::Null);
    assert_eq!(view["directory"], id_of(&home.directory(ALPHA)));
    // The dream of the workspace, the reminder with the bare path and the one shared card.
    let old = key_in(&view, &home.old);
    let mut expected = json!({"private":1, "reminders":1, "shared":1, "journalLines":0,
        "waitingConversations":0, "unfinished":0, "sessions":0});
    expected["personalFiles"] = json!({"knowledge":0, "style":0, "skillProposals":0, "mood":0});
    assert_eq!(old["cards"], expected);
    assert_eq!(old["directory"], false);
    assert_eq!(view["cardsWithoutKey"], 8);
    // The other agent shared nothing, so nothing of it is under that key.
    assert_eq!(home.show(BETA)["keys"].as_array().unwrap().len(), 1);

    let action = || home.set(ALPHA, &home.old, &[]);
    let plan = home.call(action(), None, false).unwrap();
    assert_eq!(plan.value["changes"], true);
    assert_eq!(plan.value["applied"], false);
    let step = &plan.value["agents"][0];
    assert_eq!(step["from"]["key"], id_of(&home.directory(ALPHA)));
    assert_eq!(step["to"]["workspaceCards"], 1);
    // The agent's own table has the plugin's columns: refused today, and not because of this.
    assert_eq!(step["recallRefused"], true);
    assert_eq!(files_of(&home.home), untouched);

    let done = home
        .call(action(), Some(home.as_planned(&plan)), false)
        .unwrap();
    assert_eq!(done.value["applied"], true);
    assert_eq!(done.value["backedUp"], false);
    let undo = format!("plur1bus memory workspace-key clear --agent {ALPHA}");
    assert_eq!(done.value["undo"], json!([undo]));
    assert_eq!(
        home.entries(),
        [(ALPHA.into(), home.old.clone(), "import".into(), vec![])]
    );
    assert_eq!(home.note(ALPHA), Some(home.old.clone()));
    assert!(home.served(ALPHA) && home.served(BETA));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for file in [KEYS.into(), format!("_workspace-keys/{ALPHA}.json")] {
            let mode = fs::metadata(home.base.join(file)).unwrap().permissions();
            assert_eq!(mode.mode() & 0o777, 0o600);
        }
    }
    // No card changed.
    let after = files_of(&home.home);
    assert!(untouched.iter().all(|(file, bytes)| after[file] == *bytes));

    let again = home.apply(action).unwrap();
    assert_eq!(again.value["changes"], false);
    assert_eq!(again.value["undo"], json!([]));
    assert_eq!(files_of(&home.home), after);
}

/// The text with one `/` between the parts of a path, however they were separated: with `\\` on Windows, and
/// with two of them in JSON.
fn with_plain_paths(text: &str) -> String {
    let mut plain = String::new();
    for (at, part) in text.split(['/', '\\']).enumerate() {
        if at > 0 && !plain.ends_with('/') {
            plain.push('/');
        }
        plain.push_str(part);
    }
    plain
}

/// Only the readable text shows a path, and only when it is asked for.
#[test]
fn a_path_is_shown_only_where_it_was_asked_for() {
    let home = imported();
    // Every path of this test goes through the directory with this name.
    let scratch = home.home.parent().unwrap().file_name().unwrap();
    let hidden = [scratch.to_str().unwrap(), "plugin/workspace"];
    let shows = |text: &str, path: &str| with_plain_paths(text).contains(path);
    let clean = |text: &str| hidden.iter().all(|path| !shows(text, path));
    // This would see them, in a text as in JSON.
    let path = home.old.replace('/', std::path::MAIN_SEPARATOR_STR);
    for text in [json!(path).to_string(), path] {
        assert!(hidden.iter().all(|path| shows(&text, path)), "{text}");
    }
    let all = || Action::Show { agent: None };
    let set = || home.set(ALPHA, &home.old, &[]);
    for action in [all(), set()] {
        let out = home.call(action, None, false).unwrap();
        assert!(clean(&out.human), "{}", out.human);
        assert!(clean(&out.value.to_string()), "{}", out.value);
    }
    for action in [all(), set()] {
        let out = home.call(action, None, true).unwrap();
        assert!(shows(&out.human, "plugin/workspace"), "{}", out.human);
        assert!(clean(&out.value.to_string()), "{}", out.value);
    }
    home.apply(set).unwrap();
    home.apply(|| home.set(BETA, &home.old, &[ALPHA])).unwrap();
    for refused in [
        home.apply(|| home.set(ALPHA, "workspace:v1:nobody", &[])),
        home.apply(|| home.set(ALPHA, &home.old, &[])),
        home.apply(|| home.set(GAMMA, &home.old, &[ALPHA, BETA])),
        home.apply(|| home.set(ALPHA, &home.directory(BETA), &[BETA])),
        home.apply(|| home.clear("agent-unknown")),
    ] {
        let message = refused.unwrap_err().message;
        assert!(clean(&message), "{message}");
    }
}

#[test]
fn a_key_nobody_named_has_cannot_be_set() {
    let home = imported();
    let refused = |action: Action| home.call(action, None, false).unwrap_err().reason;
    // Beta shared nothing in that workspace.
    let alone = home.set(BETA, &home.old, &[]);
    assert_eq!(refused(alone), "workspace-key-not-found");
    let invented = home.set(ALPHA, "workspace-dir:v1:/invented", &[]);
    assert_eq!(refused(invented), "workspace-key-not-found");
    let unknown = home.set("agent-unknown", &home.old, &[ALPHA]);
    assert_eq!(refused(unknown), "agent-unknown");

    // Together with the one who has it, it can.
    home.apply(|| home.set(BETA, &home.old, &[ALPHA])).unwrap();
    let mut entries = home.entries();
    entries.sort();
    assert_eq!(
        entries,
        [
            (
                ALPHA.into(),
                home.old.clone(),
                "import".into(),
                vec![BETA.into()]
            ),
            (
                BETA.into(),
                home.old.clone(),
                "import".into(),
                vec![ALPHA.into()]
            ),
        ]
    );
    assert!(home.served(ALPHA) && home.served(BETA));
}

#[test]
fn whoever_keeps_a_key_has_to_be_named_by_the_next_one() {
    let home = imported();
    let common = home.directory(ALPHA);
    home.apply(|| home.set(ALPHA, &common, &[BETA])).unwrap();
    let refused = home
        .apply(|| home.set(GAMMA, &common, &[ALPHA]))
        .unwrap_err();
    assert_eq!(refused.reason, "workspace-key-conflict");
    let flags = format!("--share-with {ALPHA} --share-with {BETA}");
    assert!(refused.message.contains(&flags), "{}", refused.message);
    home.apply(|| home.set(GAMMA, &common, &[ALPHA, BETA]))
        .unwrap();
    assert!(home.entries().iter().all(|entry| entry.3.len() == 2));

    // One who keeps another key is not moved along.
    home.apply(|| home.clear(GAMMA)).unwrap();
    home.apply(|| home.set(GAMMA, &home.directory(GAMMA), &[]))
        .unwrap();
    let refused = home
        .apply(|| home.set(ALPHA, &common, &[BETA, GAMMA]))
        .unwrap_err();
    assert_eq!(refused.reason, "other-key-fixed");
}

/// Between the file and the notes the agent is refused, and the same command gets it out of there.
#[test]
fn an_interrupted_change_is_finished_by_the_same_command() {
    let home = imported();
    let own = home.directory(ALPHA);
    let interrupted = |action: &dyn Fn() -> Action| {
        let plan = home.call(action(), None, false).unwrap();
        STOP_BEFORE_NOTES.set(true);
        let stopped = home.call(action(), Some(home.as_planned(&plan)), false);
        STOP_BEFORE_NOTES.set(false);
        assert_eq!(stopped.unwrap_err().reason, "workspace-keys-not-written");
    };
    // Without a note yet nothing contradicts the file.
    let to_own = || home.set(ALPHA, &own, &[]);
    interrupted(&to_own);
    assert!(home.served(ALPHA));
    assert_eq!(home.note(ALPHA), None);
    home.apply(to_own).unwrap();
    assert_eq!(home.note(ALPHA), Some(own.clone()));

    let to_old = || home.set(ALPHA, &home.old, &[BETA]);
    interrupted(&to_old);
    assert!(!home.served(ALPHA));
    assert_eq!(home.show(ALPHA)["contradicted"], true);
    let finished = home.apply(to_old).unwrap();
    assert_eq!(finished.value["applied"], true);
    assert_eq!(finished.value["agents"], json!([]));
    assert_eq!(home.note(ALPHA), Some(home.old.clone()));
    assert_eq!(home.note(BETA), Some(home.old.clone()));
    assert!(home.served(ALPHA) && home.served(BETA));

    let away = || home.clear(ALPHA);
    interrupted(&away);
    assert!(!home.served(ALPHA));
    assert!(home.served(BETA));
    home.apply(away).unwrap();
    assert_eq!(home.note(ALPHA), None);
    assert!(home.served(ALPHA) && home.served(BETA));
}

/// After an interruption the operator may also go back, but not to a third key.
#[test]
fn a_contradiction_is_settled_by_one_of_its_two_keys() {
    let home = imported();
    let own = home.directory(ALPHA);
    let contradicted = || {
        home.write_entries(&[(ALPHA, &home.old, "import", &[])]);
        let note = json!({"schemaVersion":1, "agentId":ALPHA, "workspaceKey":own});
        let path = home.base.join(format!("_workspace-keys/{ALPHA}.json"));
        StateFile::store(&path, &note).unwrap();
        assert!(!home.served(ALPHA));
    };
    for key in [&own, &home.old] {
        contradicted();
        home.apply(|| home.set(ALPHA, key, &[])).unwrap();
        assert_eq!(home.note(ALPHA).as_ref(), Some(key));
        assert!(home.served(ALPHA));
    }
    contradicted();
    let third = home.set(ALPHA, &home.directory(BETA), &[BETA]);
    let refused = home.call(third, None, false).unwrap_err();
    assert_eq!(refused.reason, "workspace-key-contradicted");
    home.apply(|| home.clear(ALPHA)).unwrap();
    assert!(home.served(ALPHA));
}

/// The others keep the key and no longer name the one who left, or the file would be unusable.
#[test]
fn clearing_a_shared_key_leaves_a_valid_file() {
    let home = imported();
    let common = home.directory(ALPHA);
    home.apply(|| home.set(ALPHA, &common, &[BETA, GAMMA]))
        .unwrap();
    let done = home.apply(|| home.clear(BETA)).unwrap();
    assert_eq!(done.value["backedUp"], true);
    let mut entries = home.entries();
    entries.sort();
    assert_eq!(
        entries,
        [
            (
                ALPHA.into(),
                common.clone(),
                "import".into(),
                vec![GAMMA.into()]
            ),
            (
                GAMMA.into(),
                common.clone(),
                "import".into(),
                vec![ALPHA.into()]
            ),
        ]
    );
    assert_eq!(home.note(BETA), None);
    for agent in [ALPHA, BETA, GAMMA] {
        assert!(home.served(agent), "{agent}");
    }
    // The copy is the state before.
    let copy: Value = StateFile::load(&home.home.join("backups/copy").join(KEYS))
        .unwrap()
        .unwrap();
    assert_eq!(copy["agents"].as_array().unwrap().len(), 3);

    home.apply(|| home.clear(GAMMA)).unwrap();
    home.apply(|| home.clear(ALPHA)).unwrap();
    assert_eq!(home.entries(), []);
    assert!(KeyFile::load(&home.base).is_ok_and(|keys| keys.is_empty()));
    let nothing = home.apply(|| home.clear(ALPHA)).unwrap();
    assert_eq!(nothing.value["changes"], false);
}

/// What the printed way back does restores the entries, the one that shared included.
#[test]
fn the_way_back_restores_what_was_there() {
    let home = imported();
    home.apply(|| home.set(ALPHA, &home.old, &[BETA])).unwrap();
    let before = home.entries();
    let done = home.apply(|| home.clear(ALPHA)).unwrap();
    let expected = format!(
        "plur1bus memory workspace-key set --agent {ALPHA} --key {} --share-with {BETA}",
        id_of(&home.old)
    );
    assert_eq!(done.value["undo"], json!([expected]));
    home.apply(|| home.set(ALPHA, &home.old, &[BETA])).unwrap();
    let mut after = home.entries();
    after.sort();
    assert_eq!(after, before);
}

/// An agent whose directory is somebody else's key would be refused without its entry.
#[test]
fn nobody_is_shut_out() {
    let home = imported();
    let hers = home.directory(ALPHA);
    let refused = home.apply(|| home.set(BETA, &hers, &[])).unwrap_err();
    assert_eq!(refused.reason, "workspace-key-not-found");
    home.apply(|| home.set(BETA, &hers, &[ALPHA])).unwrap();
    let refused = home.apply(|| home.clear(ALPHA)).unwrap_err();
    assert_eq!(refused.reason, "workspace-key-conflict");
    assert!(refused.message.contains(ALPHA), "{}", refused.message);
    assert!(home.served(ALPHA));
    home.apply(|| home.clear(BETA)).unwrap();
    home.apply(|| home.clear(ALPHA)).unwrap();
}

/// The agent that came into a recorded directory whose holder then left: without this command both
/// are refused after the next start.
#[cfg(unix)]
#[test]
fn an_agent_left_alone_in_a_recorded_directory_shares_it_or_the_holder_gives_it_up() {
    for share in [true, false] {
        let home = imported();
        let place = home.home.join("place");
        fs::create_dir_all(&place).unwrap();
        let key = format!("workspace-dir:v1:{}", place.display());
        let hers = home.home.join("agents").join(GAMMA).join("workspace");
        fs::remove_dir(&hers).unwrap();
        std::os::unix::fs::symlink(&place, &hers).unwrap();
        home.write_entries(&[(BETA, &key, "recorded", &[])]);
        // The engine asks for the directories of the agents the store knows.
        fs::create_dir_all(home.base.join(GAMMA)).unwrap();
        assert!(!home.served(BETA) && !home.served(GAMMA));
        if share {
            home.apply(|| home.set(GAMMA, &key, &[BETA])).unwrap();
            assert_eq!(home.entries().len(), 2);
        } else {
            home.apply(|| home.clear(BETA)).unwrap();
        }
        assert!(home.served(BETA) && home.served(GAMMA), "{share}");
    }
}

/// Switched off under the key it leaves, capture must not run again under the next one.
#[test]
fn a_disabled_capture_stays_off_under_another_key() {
    for (off_under, clear) in [(0, true), (1, false), (2, false)] {
        let home = imported();
        let own = home.directory(ALPHA);
        // The agent moved here from `gone` and kept that key.
        let gone = "workspace-dir:v1:/gone/before";
        home.write_entries(&[(ALPHA, gone, "recorded", &[])]);
        let policy = PolicyStore::new(&home.base).unwrap();
        let ask = |key: &str| json!({"agentId":ALPHA, "workspaceIdentity":key});
        let mut switch = ask([gone, gone, own.as_str()][off_under]);
        switch["enabled"] = false.into();
        switch["expectedRevision"] = 0.into();
        switch["actorId"] = "fixture".into();
        policy.set(&switch, 1).unwrap();
        let action = || {
            if clear {
                home.clear(ALPHA)
            } else {
                home.set(ALPHA, &home.old, &[])
            }
        };
        let done = home.apply(action).unwrap();
        // Under the directory it is off for every key.
        let carried = off_under != 2;
        assert_eq!(done.value["agents"][0]["captureStaysOff"], carried);
        let mut asked = ask(if clear { &own } else { &home.old });
        asked["directoryIdentity"] = own.as_str().into();
        assert_eq!(policy.get_effective(&asked).unwrap()["enabled"], false);
        // The other agents are not touched.
        let mut other = asked.clone();
        other["agentId"] = BETA.into();
        assert_eq!(policy.get_effective(&other).unwrap()["enabled"], true);
    }
}

/// An agent that is served today does not lose recall to a table the engine refuses to read.
#[test]
fn a_locked_workspace_is_not_given_to_an_agent_that_is_served() {
    let home = imported();
    let refused = home
        .apply(|| home.set(GAMMA, &home.old, &[ALPHA]))
        .unwrap_err();
    assert_eq!(refused.reason, "workspace-pool-locked");
    assert!(refused.message.contains(GAMMA), "{}", refused.message);
    assert_eq!(home.entries(), []);
}

#[test]
fn a_file_that_cannot_be_used_is_shown_and_never_replaced() {
    let home = imported();
    let change = || home.set(ALPHA, &home.old, &[]);
    home.apply(change).unwrap();
    let state = |file: &str| {
        let all = Action::Show { agent: None };
        assert_eq!(home.call(all, None, false).unwrap().value["file"], file);
    };
    state("ok");
    for (bytes, file, reason) in [
        (
            Some("{\"schemaVersion\":1,"),
            "unusable",
            "workspace-keys-unusable",
        ),
        (None, "gone", "workspace-keys-gone"),
    ] {
        match bytes {
            Some(bytes) => fs::write(home.base.join(KEYS), bytes).unwrap(),
            None => fs::remove_file(home.base.join(KEYS)).unwrap(),
        }
        state(file);
        for action in [change(), home.clear(ALPHA)] {
            let before = files_of(&home.home);
            assert_eq!(home.call(action, None, false).unwrap_err().reason, reason);
            assert_eq!(files_of(&home.home), before);
        }
    }
}

#[test]
fn a_store_that_changed_since_the_preview_is_left_alone() {
    let home = imported();
    let action = || home.set(ALPHA, &home.old, &[]);
    let plan = home.call(action(), None, false).unwrap();
    home.write_entries(&[(BETA, &home.directory(BETA), "recorded", &[])]);
    let refused = home
        .call(action(), Some(home.as_planned(&plan)), false)
        .unwrap_err();
    assert_eq!(refused.reason, "workspace-keys-changed");
    assert_eq!(home.entries().len(), 1);
}

/// What an agent keeps for a person outside of the tables hangs on the key as well. It is counted, and
/// a change says beforehand what is no longer read. Nothing of it is moved.
#[test]
fn personal_files_count_and_are_named_before_a_change() {
    use crate::recall::knowledge::private_key_of;
    let home = imported();
    // The cards of the plugin name this person.
    let person = "user:v1:fixture";
    let own = home.directory(ALPHA);
    let place = |key: &str, owner: &str, file: &str| {
        let (root, name) = file.split_once('/').unwrap();
        let folder = home.base.join(root);
        let folder = folder.join(private_key_of(ALPHA, owner, key).unwrap());
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(name), "{}").unwrap();
    };
    for file in [
        "_knowledge/KNOWLEDGE.md",
        "_reflection/persona-voice-direct.json",
        "_reflection/persona-voice.json",
        "_reflection/feedback-report.json",
        "_skills/skill-proposals.jsonl",
        "_post-turn/1-a.json",
        "_post-turn/2-b.json",
    ] {
        place(&own, person, file);
    }
    place(&home.old, person, "_knowledge/KNOWLEDGE.md");
    place(&own, "user:v2:nobody-knows", "_knowledge/KNOWLEDGE.md");

    let all = home
        .call(Action::Show { agent: None }, None, false)
        .unwrap();
    assert_eq!(all.value["unassignedFolders"], 1);
    let view = home.show(ALPHA);
    let files = |view: &Value, key: &str| key_in(view, key)["cards"]["personalFiles"].clone();
    let expected = json!({"knowledge":1, "style":1, "skillProposals":1, "mood":0});
    assert_eq!(files(&view, &own), expected);
    assert_eq!(key_in(&view, &own)["cards"]["waitingConversations"], 2);
    let expected = json!({"knowledge":1, "style":0, "skillProposals":0, "mood":0});
    assert_eq!(files(&view, &home.old), expected);

    let before = files_of(&home.home);
    let action = || home.set(ALPHA, &home.old, &[]);
    let plan = home.call(action(), None, false).unwrap();
    assert_eq!(plan.value["agents"][0]["filesNoLongerRead"], 3);
    assert_eq!(plan.value["unassignedFolders"], 1);
    for said in [
        "3 personal files under the key that is given up are no longer read (1 knowledge file, 1 style profile, 1 file of skill proposals)",
        "2 conversations waiting for their episode; there will be none",
        // Nobody can say whose it is, so the number may be too low.
        "not in these numbers: 1 folder with",
    ] {
        assert!(plan.human.contains(said), "{}", plan.human);
    }
    home.apply(action).unwrap();
    let after = files_of(&home.home);
    assert!(before.iter().all(|(file, bytes)| after[file] == *bytes));
    let plan = home.call(home.clear(ALPHA), None, false).unwrap();
    assert_eq!(plan.value["agents"][0]["filesNoLongerRead"], 1);

    // The mood lies in the directory, and only that of a proved person is filed by key.
    let person = "user:v2:somebody";
    let journal = home.base.join("_neo/workspaces");
    let journal = journal.join(crate::neo::merged::Layout::for_key(&own).canonical);
    fs::create_dir_all(&journal).unwrap();
    let line = json!({"agentId":ALPHA, "workspaceKey":own, "ownerUserId":person});
    fs::write(journal.join("turn-journal.jsonl"), format!("{line}\n")).unwrap();
    let directory = own.strip_prefix("workspace-dir:v1:").unwrap();
    // Written before the key was fixed, in the directory the agent worked in then.
    let owner = format!(
        r#"{{"version":1,"agentId":"{ALPHA}","workspaceIdentity":{},"ownerUserId":"{person}","directory":"/before"}}"#,
        json!(own)
    );
    let name = |owner: &str| {
        use sha2::{Digest, Sha256};
        let hash = format!("{:x}", Sha256::digest(owner.as_bytes()));
        Path::new(directory).join(format!(".emotional-state-{hash}.json"))
    };
    let record = format!(
        r#"{{"agentId":"{ALPHA}","ts":1,"state":{{"current":{{"joy":1}}}},"ownership":{owner}}}"#
    );
    let before = name(&owner);
    fs::write(&before, &record).unwrap();
    assert_eq!(files(&home.show(ALPHA), &own)["mood"], 1);
    assert_eq!(files(&home.show(ALPHA), &home.old)["mood"], 0);
    // The file of the fixed key beside it is the same mood.
    let owner = owner
        .replace(r#","directory":"/before""#, "")
        .replace(r#""version":1"#, r#""version":2"#);
    fs::write(name(&owner), "{}").unwrap();
    assert_eq!(files(&home.show(ALPHA), &own)["mood"], 1);
    fs::remove_file(before).unwrap();
    assert_eq!(files(&home.show(ALPHA), &own)["mood"], 1);
}

/// The generation of a re-embedding holds the same cards again; they count once.
#[test]
fn a_card_counts_once_over_all_generations() {
    let home = imported();
    let before = home.show(ALPHA);
    for table in [ALPHA, ".plur1bus-shared"] {
        let generation = home.base.join("generations/next");
        copy(&home.base.join(table), &generation.join(table));
    }
    assert_eq!(home.show(ALPHA), before);
}
