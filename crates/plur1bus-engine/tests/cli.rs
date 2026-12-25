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
