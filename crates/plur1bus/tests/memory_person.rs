//! `plur1bus memory person` against a stand-in for the engine binary: what it tells the engine of the people here, which
//! locks it takes and what the audit log holds. What the engine does with the store is tested there
//! (`crates/plur1bus-engine/src/rpc/engine_linked_persons_tests.rs`).
#![cfg(unix)]
use assert_cmd::Command;
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;

struct Home(tempfile::TempDir);

impl Home {
    fn new(answer: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let config = json!({"schemaVersion": 1, "agents": {"alpha": {}}});
        std::fs::write(root.join("config.json"), config.to_string()).unwrap();
        std::fs::write(root.join("answer"), answer).unwrap();
        let engine = root.join("fake-engine");
        let at = root.display();
        let script = format!(
            "#!/bin/sh\necho \"$*\" >> '{at}/calls'\ncat > '{at}/told'\ncat '{at}/answer'\n"
        );
        std::fs::write(&engine, script).unwrap();
        std::fs::set_permissions(&engine, std::fs::Permissions::from_mode(0o755)).unwrap();
        Self(dir)
    }

    fn json(&self, args: &[&str]) -> (i32, Value) {
        let out = Command::cargo_bin("plur1bus")
            .unwrap()
            .env("PLUR1BUS_ENGINE_BIN", self.0.path().join("fake-engine"))
            .arg("--home")
            .arg(self.0.path())
            .args(["--json", "memory", "person"])
            .args(args)
            .output()
            .unwrap();
        (
            out.status.code().unwrap(),
            serde_json::from_slice(&out.stdout).unwrap(),
        )
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.0.path().join(name)).unwrap_or_default()
    }

    fn told(&self) -> Value {
        serde_json::from_str(&self.read("told")).unwrap()
    }

    fn database(&self, name: &str, sql: &str) {
        let state = self.0.path().join("state");
        std::fs::create_dir_all(&state).unwrap();
        let db = rusqlite::Connection::open(state.join(name)).unwrap();
        db.execute_batch(sql).unwrap();
    }
}

const SET: [&str; 3] = ["set", "--former", "fp-0123456789ab"];

fn answer(applied: bool) -> String {
    json!({"ok": true, "schema": "memory.person/1", "exit": 0, "human": "fp-0123456789ab: 12 shared cards",
        "value": {"action": "set", "changes": true, "applied": applied, "count": 1, "cards": 12, "reminders": 2,
            "persons": [{"id": "fp-0123456789ab", "personId": "human-1"}]}})
    .to_string()
}

/// The engine hears of everybody here and of the identities that are linked now, over stdin and not as an argument,
/// which other users of the computer could read.
#[test]
fn the_engine_is_told_who_there_is() {
    let home = Home::new(&answer(false));
    assert_eq!(home.json(&["show"]).0, 0);
    let told = home.told();
    let owner = json!([{"id": "local-owner", "name": "owner of this installation"}]);
    assert_eq!(told["people"], owner);
    let [terminal] = told["identities"].as_array().unwrap().as_slice() else {
        panic!("{told}");
    };
    assert_eq!(terminal["channel"], "cli");
    assert_eq!(terminal["personId"], "local-owner");

    // As the Core lays them out (`packages/core/src/identity`), in WAL mode.
    home.database(
        "identity.sqlite",
        "PRAGMA journal_mode = WAL;
         CREATE TABLE humans (id TEXT PRIMARY KEY, display_name TEXT NOT NULL, created_at INTEGER NOT NULL, created_by TEXT NOT NULL) STRICT;
         CREATE TABLE identities (id TEXT PRIMARY KEY, human_id TEXT NOT NULL, channel TEXT NOT NULL, account_id TEXT NOT NULL,
           channel_user_id TEXT NOT NULL, revoked_at INTEGER) STRICT;
         INSERT INTO humans VALUES ('human-1', 'Ann', 2, 'x'), ('human-2', 'Ben', 1, 'x');
         INSERT INTO identities VALUES ('l1', 'human-1', 'telegram', '4711', '123456789', NULL),
           ('l2', 'human-2', 'telegram', '4711', '987654321', 5);",
    );
    home.database(
        "admin.sqlite",
        "CREATE TABLE admin_roles (user_id TEXT PRIMARY KEY, role TEXT NOT NULL) STRICT;
         INSERT INTO admin_roles VALUES ('local-owner', 'owner'), ('human-1', 'member'), ('human-3', 'admin');",
    );
    assert_eq!(home.json(&["show"]).0, 0);
    let told = home.told();
    let people = json!([{"id": "local-owner", "name": "owner of this installation"}, {"id": "human-2", "name": "Ben"},
        {"id": "human-1", "name": "Ann"}, {"id": "human-3", "name": "human-3"}]);
    assert_eq!(told["people"], people);
    // The one that was taken back proves nothing any more.
    let linked = json!({"channel": "telegram", "accountId": "4711", "userId": "123456789", "personId": "human-1"});
    assert_eq!(told["identities"].as_array().unwrap().len(), 2, "{told}");
    assert_eq!(told["identities"][0], linked);
    let calls = home.read("calls");
    for private in ["123456789", "Ann", "human-1"] {
        assert!(!calls.contains(private), "{calls}");
    }
}

#[test]
fn a_preview_takes_no_lock_and_a_change_needs_a_stopped_core() {
    let home = Home::new(&answer(false));
    let run = home.0.path().join("run");
    std::fs::create_dir_all(&run).unwrap();
    let held = std::fs::File::create(run.join("engine.process.lock")).unwrap();
    held.try_lock().unwrap();
    assert_eq!(home.json(&["show"]).0, 0);
    let (code, document) = home.json(&SET);
    assert_eq!((code, &document["applied"]), (0, &json!(false)));
    let at = home.0.path().display();
    let calls = format!(
        "linked-person show --home {at}\nlinked-person set --former=fp-0123456789ab --home {at}\n"
    );
    assert_eq!(home.read("calls"), calls);
    assert_eq!(home.read("logs/audit.log"), "");

    let (code, document) = home.json(&[&SET[..], &["--apply"]].concat());
    assert_eq!((code, &document["reason"]), (3, &json!("core-running")));
    assert_eq!(home.read("calls"), calls);
}

#[test]
fn a_change_is_audited_in_numbers() {
    let home = Home::new(&answer(true));
    let set = [&SET[..], &["--person", "human-1", "--apply"]].concat();
    let (code, document) = home.json(&set);
    assert_eq!(
        (code, &document["applied"]),
        (0, &json!(true)),
        "{document}"
    );
    assert!(home
        .read("calls")
        .contains("--person=human-1 --apply --home"));
    let audit = home.read("logs/audit.log");
    assert!(audit.contains("memory.person.set"), "{audit}");
    assert!(audit.contains("\"cards\":12"), "{audit}");
    for told in ["fp-0123456789ab", "human-1"] {
        assert!(!audit.contains(told), "{audit}");
    }
}

#[test]
fn a_refusal_and_a_fault_have_a_name() {
    let refusal = json!({"ok": false, "error": "E_CONFLICT", "reason": "linked-person-unproved", "message": "no", "exit": 1});
    let home = Home::new(&refusal.to_string());
    let reason = |(code, document): (i32, Value)| (code, document["reason"].clone());
    assert_eq!(
        reason(home.json(&SET)),
        (1, json!("linked-person-unproved"))
    );
    let crashed = Home::new("no envelope");
    assert_eq!(
        reason(crashed.json(&["clear", "--apply"])),
        (1, json!("linked-person-crashed"))
    );
    // `--person` alone says nothing.
    let alone = Command::cargo_bin("plur1bus").unwrap();
    let mut alone = alone;
    alone
        .args(["memory", "person", "set", "--person", "human-1"])
        .assert()
        .code(2);
    // A file of the Core that cannot be read is said, and nothing is asked of the engine without it.
    let home = Home::new(&answer(false));
    std::fs::create_dir_all(home.0.path().join("state")).unwrap();
    std::fs::write(
        home.0.path().join("state/identity.sqlite"),
        "not a database",
    )
    .unwrap();
    assert_eq!(
        reason(home.json(&["show"])),
        (1, json!("persons-unreadable"))
    );
    assert_eq!(home.read("calls"), "");
}
