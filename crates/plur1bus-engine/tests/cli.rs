//! The binary exists, answers `--version` with the workspace version and refuses an unknown subcommand with the
//! usage exit code of docs/errors.md.
#![cfg_attr(test, allow(clippy::unwrap_used))]

use std::process::Command;

#[test]
fn version_flag_prints_the_workspace_version() {
    let out = Command::new(env!("CARGO_BIN_EXE_plur1bus-engine"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(
        text.trim(),
        format!("plur1bus-engine {}", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn an_unknown_subcommand_exits_with_the_usage_code() {
    let out = Command::new(env!("CARGO_BIN_EXE_plur1bus-engine"))
        .arg("frobnicate")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
}

/// Without `--apply` the command prints numbers and creates nothing, and a base that is not there is an
/// error and not an empty answer.
#[test]
fn knowledge_to_person_prints_numbers_and_creates_nothing() {
    let scratch = tempfile::tempdir().unwrap();
    let base = scratch.path().join("db");
    let run = |more: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_plur1bus-engine"))
            .args(["knowledge-to-person", "--root"])
            .arg(&base)
            .args(more)
            .output()
            .unwrap()
    };
    assert_eq!(run(&[]).status.code(), Some(2));
    assert!(!base.exists());
    std::fs::create_dir(&base).unwrap();
    for (more, applied) in [(&[][..], false), (&["--apply"][..], true)] {
        let out = run(more);
        assert!(out.status.success(), "{out:?}");
        let numbers = serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap();
        assert_eq!(numbers["applied"], applied, "{numbers}");
        assert_eq!(numbers["files"], 0, "{numbers}");
        assert_eq!(std::fs::read_dir(&base).unwrap().count(), 0);
    }
}

/// The wiring of `workspace-key`; what it does is tested in `src/workspace_key/tests.rs`.
#[test]
fn workspace_key_answers_with_one_envelope_and_its_exit_code() {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(
        home.path().join("config.json"),
        r#"{"schemaVersion":1,"agents":{"alpha":{},"beta":{}}}"#,
    )
    .unwrap();
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_plur1bus-engine"))
            .arg("workspace-key")
            .args(args)
            .arg("--home")
            .arg(home.path())
            .output()
            .unwrap();
        let envelope: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        (out.status.code(), envelope)
    };
    let (code, shown) = run(&["show"]);
    assert_eq!((code, &shown["ok"]), (Some(0), &true.into()), "{shown}");
    assert_eq!(shown["schema"], "memory.workspace-key.show/1");
    let own = shown["value"]["agents"][0]["directory"].as_str().unwrap();

    let set = ["set", "--agent=alpha", &format!("--key={own}")];
    let (code, plan) = run(&set);
    assert_eq!(code, Some(0), "{plan}");
    assert_eq!(plan["value"]["applied"], false);
    let revision = format!("--apply={}", plan["value"]["revision"].as_str().unwrap());
    let backup = format!("--backup={}", home.path().join("copies").display());
    let (_, done) = run(&[&set[..], &[&revision, &backup]].concat());
    assert_eq!(done["value"]["applied"], true, "{done}");
    let (_, shown) = run(&["show", "--agent=alpha"]);
    assert_eq!(shown["value"]["agents"][0]["fixed"]["key"], own);
    let (_, plan) = run(&["clear", "--agent=alpha"]);
    assert_eq!(plan["value"]["changes"], true);

    let (code, state) = run(&["check"]);
    assert_eq!((code, &state["value"]["file"]), (Some(0), &"ok".into()));
    let notes = home.path().join("state/lancedb/_workspace-keys/alpha.json");
    std::fs::write(notes, "{").unwrap();
    for from in ["--from=file", "--from=notes"] {
        let (code, plan) = run(&["repair", from]);
        assert_eq!(code, Some(0), "{plan}");
        assert_eq!(plan["schema"], "memory.workspace-key.repair/1");
        assert_eq!(plan["value"]["changes"], true);
    }

    let (code, refused) = run(&["set", "--agent=alpha", "--key=wk-none"]);
    assert_eq!(code, Some(1));
    assert_eq!(refused["reason"], "workspace-key-not-found");
}
