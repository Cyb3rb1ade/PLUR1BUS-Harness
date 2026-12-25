//! `plur1bus memory chat-account` against a stand-in for the engine binary: which locks it takes, what it passes on and
//! what the audit log holds. What the engine does with the store is tested there
//! (`crates/plur1bus-engine/src/rpc/engine_chat_accounts_tests.rs`).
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
        let script = format!("#!/bin/sh\necho \"$*\" >> '{at}/calls'\ncat '{at}/answer'\n");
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
            .args(["--json", "memory", "chat-account"])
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
}

const SET: [&str; 5] = ["set", "--name", "old-name", "--bot", "4711"];

fn answer(applied: bool) -> String {
    json!({"ok": true, "schema": "memory.chat-account/1", "exit": 0, "human": "old-name: from no bot to bot 4711",
        "value": {"action": "set", "changes": true, "applied": applied, "name": "old-name", "from": null,
            "to": "4711", "cards": 12, "chats": 2}})
    .to_string()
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
        "chat-account show --home {at}\nchat-account set --name=old-name --bot=4711 --home {at}\n"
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
    let (code, document) = home.json(&[&SET[..], &["--apply"]].concat());
    assert_eq!(
        (code, &document["applied"]),
        (0, &json!(true)),
        "{document}"
    );
    assert!(home.read("calls").contains("--bot=4711 --apply --home"));
    let audit = home.read("logs/audit.log");
    assert!(audit.contains("memory.chat-account.set"), "{audit}");
    assert!(audit.contains("\"cards\":12"), "{audit}");
    for told in ["old-name", "4711"] {
        assert!(!audit.contains(told), "{audit}");
    }
}

#[test]
fn a_refusal_and_a_crash_have_a_name() {
    let refusal = json!({"ok": false, "error": "E_NOT_FOUND", "reason": "chat-account-not-found", "message": "no", "exit": 1});
    let home = Home::new(&refusal.to_string());
    let (code, document) = home.json(&SET);
    assert_eq!(
        (code, &document["reason"]),
        (1, &json!("chat-account-not-found"))
    );
    let (code, document) = Home::new("no envelope").json(&["clear", "--apply"]);
    assert_eq!(
        (code, &document["reason"]),
        (1, &json!("chat-account-crashed"))
    );
}
