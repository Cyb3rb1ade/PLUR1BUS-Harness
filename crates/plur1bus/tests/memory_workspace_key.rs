//! `plur1bus memory workspace-key` against a stand-in for the engine binary: which locks it takes, when it asks, what
//! it passes on, and that no path of a key leaves it. What the engine does with the store is tested there
//! (`crates/plur1bus-engine/src/workspace_key/tests.rs`).
#![cfg(unix)]
use assert_cmd::Command;
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

struct Home {
    dir: tempfile::TempDir,
}

const REVISION: &str = "0123abcd";

fn plan() -> Value {
    json!({"ok": true, "schema": "memory.workspace-key.set/1", "exit": 0, "human": "alpha\n  then wk-2",
        "value": {"action": "set", "agentId": "alpha", "changes": true, "applied": false, "backedUp": false,
            "revision": REVISION, "undo": ["plur1bus memory workspace-key clear --agent alpha"],
            "agents": [{"agentId": "alpha", "from": {"key": "wk-1"}, "to": {"key": "wk-2"}}]}})
}

impl Home {
    /// The engine answers `plan`, and once it is told to apply something, `done`.
    fn new(plan: &str, done: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(
            root.join("config.json"),
            json!({"schemaVersion": 1, "agents": {"alpha": {}}}).to_string(),
        )
        .unwrap();
        std::fs::write(root.join("plan"), plan).unwrap();
        std::fs::write(root.join("done"), done).unwrap();
        let engine = root.join("fake-engine");
        let script = format!(
            "#!/bin/sh\necho \"$*\" >> '{0}/calls'\ncase \"$*\" in *--apply=*) cat '{0}/done';; *) cat '{0}/plan';; esac\n",
            root.display()
        );
        std::fs::write(&engine, script).unwrap();
        std::fs::set_permissions(&engine, std::fs::Permissions::from_mode(0o755)).unwrap();
        Self { dir }
    }

    fn changing() -> Self {
        let mut done = plan();
        done["value"]["applied"] = true.into();
        done["value"]["backedUp"] = true.into();
        done["human"] = "done".into();
        Self::new(&plan().to_string(), &done.to_string())
    }

    fn run(&self, args: &[&str]) -> (i32, String, String) {
        let out = Command::cargo_bin("plur1bus")
            .unwrap()
            .env("PLUR1BUS_ENGINE_BIN", self.dir.path().join("fake-engine"))
            .arg("--home")
            .arg(self.dir.path())
            .args(args)
            .output()
            .unwrap();
        (
            out.status.code().unwrap(),
            String::from_utf8(out.stdout).unwrap(),
            String::from_utf8(out.stderr).unwrap(),
        )
    }

    fn json(&self, args: &[&str]) -> (i32, Value) {
        let mut full = vec!["--json", "memory", "workspace-key"];
        full.extend(args);
        let (code, stdout, _) = self.run(&full);
        (code, serde_json::from_str(&stdout).unwrap())
    }

    fn calls(&self) -> Vec<String> {
        let calls = std::fs::read_to_string(self.dir.path().join("calls")).unwrap_or_default();
        calls.lines().map(str::to_owned).collect()
    }

    fn home_flag(&self) -> String {
        format!("--home {}", self.dir.path().display())
    }

    fn hold_engine_lock(&self) -> std::fs::File {
        let run = self.dir.path().join("run");
        std::fs::create_dir_all(&run).unwrap();
        let file = std::fs::File::create(run.join("engine.process.lock")).unwrap();
        file.try_lock().unwrap();
        file
    }
}

const SET: [&str; 6] = ["set", "--agent", "alpha", "--key", "wk-2", "--yes"];

#[test]
fn show_needs_no_lock_and_asks_for_no_path_away_from_a_terminal() {
    let answer = json!({"ok": true, "schema": "memory.workspace-key.show/1", "exit": 0, "human": "alpha",
        "value": {"file": "none", "agents": []}});
    let home = Home::new(&answer.to_string(), "");
    let _held = home.hold_engine_lock();
    let (code, document) = home.json(&["show", "--agent", "alpha"]);
    assert_eq!(code, 0);
    assert_eq!(document["schema"], "memory.workspace-key.show/1");
    let (code, stdout, _) = home.run(&["memory", "workspace-key", "show"]);
    assert_eq!((code, stdout.as_str()), (0, "alpha\n"));
    assert_eq!(
        home.calls(),
        [
            format!("workspace-key show --agent=alpha {}", home.home_flag()),
            format!("workspace-key show {}", home.home_flag()),
        ]
    );
    assert!(!home.dir.path().join("state").exists());
}

#[test]
fn a_change_is_planned_then_applied_with_the_revision_of_the_plan() {
    let home = Home::changing();
    let mut args = SET.to_vec();
    args.extend(["--share-with", "beta", "--share-with", "gamma"]);
    let (code, document) = home.json(&args);
    assert_eq!(code, 0, "{document}");
    assert_eq!(document["applied"], true);
    assert!(document.get("revision").is_none());
    let copy = document["backup"].as_str().unwrap();
    assert!(copy.starts_with("backups/workspace-keys-"), "{copy}");
    let backups = home.dir.path().join("backups");
    let mode = std::fs::metadata(&backups).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);

    let asked = "workspace-key set --agent=alpha --key=wk-2 --share-with=beta --share-with=gamma";
    let place = home.dir.path().join(copy);
    assert_eq!(
        home.calls(),
        [
            format!("{asked} {}", home.home_flag()),
            format!(
                "{asked} --apply={REVISION} --backup {} {}",
                place.display(),
                home.home_flag()
            ),
        ]
    );
    let audit: PathBuf = home.dir.path().join("logs/audit.log");
    let audit = std::fs::read_to_string(audit).unwrap();
    assert!(audit.contains("memory.workspace-key.set"), "{audit}");
    assert!(audit.contains("wk-2"), "{audit}");
}

/// The same locks, question and copies as the others; sharing is part of the question.
#[test]
fn a_repair_asks_and_says_whom_it_believed() {
    let mut plan = plan();
    plan["schema"] = "memory.workspace-key.repair/1".into();
    plan["value"]["action"] = "repair".into();
    plan["value"]["agentId"] = Value::Null;
    plan["value"]["agents"] = json!([]);
    plan["value"]["from"] = "notes".into();
    plan["value"]["kept"] = json!([{"agentId": "alpha", "key": "wk-2", "sharedWith": ["beta"]}]);
    let mut done = plan.clone();
    done["value"]["applied"] = true.into();
    done["value"]["backedUp"] = true.into();
    let home = Home::new(&plan.to_string(), &done.to_string());
    let held = home.hold_engine_lock();
    assert_eq!(home.json(&["repair", "--yes"]).0, 3);
    drop(held);
    let (code, document) = home.json(&["repair", "--from", "notes"]);
    assert_eq!(code, 2);
    let message = document["message"].as_str().unwrap();
    let expected = "alpha keeps wk-2, shared with beta";
    assert!(message.contains(expected), "{message}");
    assert!(home.calls()[0].starts_with("workspace-key repair --from=notes --home"));
    let (code, document) = home.json(&["repair", "--yes"]);
    assert_eq!((code, &document["applied"]), (0, &json!(true)));
    assert!(document["backup"].is_string());
    let audit = std::fs::read_to_string(home.dir.path().join("logs/audit.log")).unwrap();
    assert!(audit.contains("memory.workspace-key.repair"), "{audit}");
}

/// `1staid check` and the change of the engine ask the same one-shot, and only if there is something.
#[test]
fn the_check_and_the_change_of_the_engine_say_what_is_not_in_order() {
    let state = json!({"file": "ok", "refused": [{"agentId": "alpha", "reason": "contradicted"}],
        "findings": [], "moved": [{"agentId": "alpha", "captureOnWithNode": true}]});
    let answer = json!({"ok": true, "schema": "memory.workspace-key.check/1", "exit": 0, "human": "",
        "value": state});
    let home = Home::new(&answer.to_string(), "");
    let row = || {
        let (_, stdout, _) = home.run(&["--json", "1staid", "check"]);
        let checks: Value = serde_json::from_str(&stdout).unwrap();
        let checks = checks["checks"].as_array().unwrap().clone();
        let mut rows = checks.into_iter();
        rows.find(|row| row["id"] == "engine.workspace-keys")
            .unwrap()
    };
    let change = |to: &str| {
        let args = ["config", "set", "engine.implementation", to, "--dry-run"];
        let (code, _, stderr) = home.run(&args);
        assert_eq!(code, 0, "{stderr}");
        stderr
    };
    assert_eq!(row()["status"], "ok");
    assert!(!change("rust").contains("workspace key"));
    assert_eq!(home.calls(), [""; 0]);

    let store = home.dir.path().join("state/lancedb/control");
    std::fs::create_dir_all(&store).unwrap();
    std::fs::write(store.join("workspace-keys.json"), "{}").unwrap();
    // The Node engine is selected.
    assert_eq!(row()["status"], "warn");
    let hint = change("rust");
    assert!(hint.contains("workspace-key repair"), "{hint}");
    assert!(!change("node").contains("workspace key"), "no change");
    let config =
        json!({"schemaVersion": 1, "agents": {"alpha": {}}, "engine": {"implementation": "rust"}});
    std::fs::write(home.dir.path().join("config.json"), config.to_string()).unwrap();
    let failed = row();
    assert_eq!(failed["status"], "fail", "{failed}");
    assert_eq!(failed["detail"], state);
    let hint = change("node");
    assert!(
        hint.contains("automatic capture is switched off for alpha"),
        "{hint}"
    );
    let asked = format!("workspace-key check {}", home.home_flag());
    let calls = home.calls();
    let mine: Vec<_> = calls
        .iter()
        .filter(|call| call.starts_with("workspace-key"))
        .collect();
    assert_eq!(mine, [&asked; 4]);
}

/// The Node engine does not start with a setting it does not know. That is said when such a setting comes to
/// it and when it comes to the setting, not for one that has long been there.
#[test]
fn a_setting_only_the_rust_engine_has_is_said_before_the_node_engine_meets_it() {
    let home = Home::new("", "");
    let write = |implementation: &str, critical: Value| {
        let config = json!({"schemaVersion": 1, "agents": {"alpha": {}},
            "engine": {"implementation": implementation, "criticalPush": critical}});
        std::fs::write(home.dir.path().join("config.json"), config.to_string()).unwrap();
    };
    let change = |key: &str, to: &str| {
        let (code, _, stderr) = home.run(&["config", "set", key, to, "--dry-run"]);
        assert_eq!(code, 0, "{stderr}");
        stderr.contains("does not know engine.criticalPush.lookbackHours")
    };
    write("rust", json!({"lookbackHours": 48}));
    assert!(change("engine.implementation", "node"));
    assert!(!change("engine.language", "de"));
    write("node", json!({}));
    assert!(change("engine.criticalPush.lookbackHours", "48"));
    write("node", json!({"lookbackHours": 48}));
    assert!(!change("engine.language", "de"));
    assert!(!change("engine.implementation", "rust"));
}

#[test]
fn without_a_terminal_and_without_yes_nothing_is_applied() {
    let home = Home::changing();
    let (code, document) = home.json(&SET[..5]);
    assert_eq!(code, 2);
    assert_eq!(document["error"], "E_INVALID_PARAMS");
    assert_eq!(document["applied"], false);
    let message = document["message"].as_str().unwrap();
    assert!(message.contains("alpha: wk-1 -> wk-2"), "{message}");
    assert_eq!(home.calls().len(), 1);
    assert!(!home.dir.path().join("backups").exists());
}

#[test]
fn a_running_engine_refuses_the_change_but_not_the_preview() {
    let home = Home::changing();
    let held = home.hold_engine_lock();
    let (code, document) = home.json(&SET);
    assert_eq!(code, 3, "{document}");
    assert_eq!(document["reason"], "core-running");
    let message = document["message"].as_str().unwrap();
    assert!(!message.contains("restor"), "{message}");
    assert_eq!(home.calls(), [""; 0]);

    let (code, document) = home.json(&["clear", "--agent", "alpha", "--dry-run"]);
    assert_eq!((code, &document["applied"]), (0, &json!(false)));
    assert_eq!(home.calls().len(), 1);
    drop(held);
    assert_eq!(home.json(&SET).0, 0);
}

#[test]
fn nothing_to_change_asks_nothing() {
    let mut nothing = plan();
    nothing["value"]["changes"] = false.into();
    let home = Home::new(&nothing.to_string(), "");
    let (code, document) = home.json(&SET[..5]);
    assert_eq!((code, &document["changes"]), (0, &json!(false)));
    assert_eq!(home.calls().len(), 1);
}

#[test]
fn a_refusal_and_a_crash_have_a_name() {
    let refusal = json!({"ok": false, "error": "E_CONFLICT", "reason": "captures-pending", "message": "unfinished", "exit": 1});
    let home = Home::new(&refusal.to_string(), "");
    let (code, document) = home.json(&SET);
    assert_eq!((code, &document["reason"]), (1, &json!("captures-pending")));

    let home = Home::new(&plan().to_string(), "no envelope");
    let (code, document) = home.json(&SET);
    assert_eq!(
        (code, &document["reason"]),
        (1, &json!("workspace-key-crashed"))
    );
    let message = document["message"].as_str().unwrap();
    assert!(message.contains("run the same command again"), "{message}");
}
