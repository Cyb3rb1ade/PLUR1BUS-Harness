//! `plur1bus import verify`: the read-only store check. The engine binary reads the stores
//! (`plur1bus-engine verify-store`); this side resolves the default tree, forwards the paths
//! and prints the one envelope line the engine answers with. No core, no network, no write.

use super::{exit_code, parse_envelope};
use crate::cli::{ImportArgs, ImportSource};
use crate::output::Out;
use crate::paths::Layout;
use serde_json::{json, Value};
use std::ffi::OsString;
use std::process::{Command, Stdio};

/// Flags of the importers, which `verify` and, but for `--apply`, `deletions` do not take.
fn importer_flags(a: &ImportArgs) -> [(bool, &'static str); 28] {
    [
        (a.detect, "--detect"),
        (a.skills, "--skills"),
        (a.rollback.is_some(), "--rollback"),
        (a.source.is_some(), "--source"),
        (!a.map.is_empty(), "--map"),
        (a.profile.is_some(), "--profile"),
        (a.apply, "--apply"),
        (a.enable, "--enable"),
        (a.on_conflict.is_some(), "--on-conflict"),
        (a.migrate_secrets, "--migrate-secrets"),
        (a.max_skill_bytes.is_some(), "--max-skill-bytes"),
        (a.resume.is_some(), "--resume"),
        (a.force, "--force"),
        (a.adopt_store.is_some(), "--adopt-store"),
        (a.agent.is_some(), "--agent"),
        (a.adopt_strategy.is_some(), "--adopt-strategy"),
        (a.merge_profiles, "--merge-profiles"),
        (a.ssh.is_some(), "--ssh"),
        (a.connection.is_some(), "--connection"),
        (a.key.is_some(), "--key"),
        (a.allow_private, "--allow-private"),
        (a.allow_egress, "--allow-egress"),
        (a.probe_host_key, "--probe-host-key"),
        (a.trust_host_key.is_some(), "--trust-host-key"),
        (a.probe_id.is_some(), "--probe-id"),
        (a.remove_connection, "--remove-connection"),
        (
            a.run_status.is_some() || a.abort_run.is_some(),
            "--run-status/--abort-run",
        ),
        (a.runs || a.rollback_run.is_some(), "--runs/--rollback-run"),
    ]
}

/// The first flag that does not belong to the chosen source.
pub(crate) fn misplaced_flag(a: &ImportArgs) -> Option<&'static str> {
    let skip = (a.skip_unreadable, "--skip-unreadable");
    let counted = [
        (a.report.is_some(), "--report"),
        (!a.workspaces.is_empty(), "--workspace"),
    ];
    let flags = match a.source_type {
        ImportSource::Verify => {
            let mut flags = importer_flags(a).to_vec();
            flags.push(skip);
            flags
        }
        ImportSource::Deletions => {
            let mut flags = importer_flags(a).to_vec();
            flags.retain(|(_, name)| *name != "--apply");
            flags.extend(counted);
            flags
        }
        _ => vec![
            (a.store.is_some(), "--store"),
            counted[0],
            (a.against.is_some(), "--against"),
            counted[1],
            skip,
        ],
    };
    flags
        .into_iter()
        .find_map(|(given, name)| given.then_some(name))
}

/// The engine's argv for the parsed flags.
pub(crate) fn engine_args(a: &ImportArgs, layout: &Layout) -> Vec<OsString> {
    let store = a
        .store
        .clone()
        .unwrap_or_else(|| layout.state().join("lancedb"));
    let mut v: Vec<OsString> = vec!["verify-store".into(), "--root".into(), store.into()];
    for (flag, path) in [("--report", &a.report), ("--against", &a.against)] {
        if let Some(path) = path {
            v.push(flag.into());
            v.push(path.into());
        }
    }
    for workspace in &a.workspaces {
        v.push("--workspace".into());
        v.push(workspace.into());
    }
    v
}

pub(super) fn run(out: &Out, layout: &Layout, a: &ImportArgs) {
    let missing = |detail: &str| -> ! {
        out.fail(
            "E_NOT_AVAILABLE",
            &format!(
                "cannot run the engine binary: {detail} (set PLUR1BUS_ENGINE_BIN, or run setup)"
            ),
            json!({ "reason": "engine-missing" }),
        )
    };
    let engine = match crate::engine_process::executable() {
        Ok(engine) => engine,
        Err(error) => missing(error),
    };
    // stderr is dropped: a storage library error on a damaged file may quote its content.
    let output = Command::new(&engine)
        .args(engine_args(a, layout))
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    let output = match output {
        Ok(output) => output,
        Err(error) => missing(&format!("{}: {error}", engine.display())),
    };
    let Some(env) = parse_envelope(&output.stdout) else {
        out.fail(
            "E_INTERNAL",
            &format!(
                "the store check ended ({}) without a result",
                output
                    .status
                    .code()
                    .map_or("signal".to_string(), |c| c.to_string())
            ),
            json!({ "reason": "verify-crashed" }),
        );
    };
    if env["ok"] == Value::Bool(true) {
        let schema = env["schema"].as_str().unwrap_or("import.verify/1");
        let human = env["human"].as_str().unwrap_or_default().to_string();
        let value = env.get("value").cloned().unwrap_or_else(|| json!({}));
        out.ok(schema, &value, || human);
        if env["exit"].as_i64() != Some(0) {
            crate::output::exit(exit_code(&env));
        }
    } else {
        // The exit comes from the table, which the engine's exits follow.
        out.fail(
            env["error"].as_str().unwrap_or("E_INTERNAL"),
            env["message"].as_str().unwrap_or("the store check failed"),
            json!({ "reason": env["reason"].as_str().unwrap_or("verify-failed") }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::{Cli, Cmd};
    use clap::Parser;
    use std::path::PathBuf;

    fn args(argv: &[&str]) -> ImportArgs {
        match Cli::parse_from(argv).cmd {
            Cmd::Import(a) => a,
            other => panic!("not an import: {other:?}"),
        }
    }

    #[test]
    fn the_default_tree_is_the_homes_store() {
        let layout = Layout::new(PathBuf::from("/h"));
        let got = engine_args(&args(&["plur1bus", "import", "verify"]), &layout);
        assert_eq!(
            got,
            [
                OsString::from("verify-store"),
                OsString::from("--root"),
                layout.state().join("lancedb").into_os_string(),
            ]
        );
    }

    #[test]
    fn forwards_every_path() {
        let layout = Layout::new(PathBuf::from("/h"));
        let got = engine_args(
            &args(&[
                "plur1bus",
                "import",
                "verify",
                "--store",
                "/t",
                "--report",
                "/r.json",
                "--against",
                "/s",
                "--workspace",
                "/w1",
                "--workspace",
                "/w2",
            ]),
            &layout,
        );
        assert_eq!(
            got,
            [
                "verify-store",
                "--root",
                "/t",
                "--report",
                "/r.json",
                "--against",
                "/s",
                "--workspace",
                "/w1",
                "--workspace",
                "/w2"
            ]
            .map(OsString::from)
        );
    }

    #[test]
    fn flags_belong_to_their_source() {
        for (argv, flag) in [
            (vec!["verify", "--apply"], Some("--apply")),
            (vec!["verify", "--source", "/s"], Some("--source")),
            (vec!["verify", "--ssh", "u@h"], Some("--ssh")),
            (vec!["verify", "--report", "/r"], None),
            (vec!["backfill", "--report", "/r"], Some("--report")),
            (vec!["hermes", "--store", "/s"], Some("--store")),
            (vec!["ssh", "--against", "/s"], Some("--against")),
            (vec!["hermes", "--workspace", "/w"], Some("--workspace")),
            (vec!["hermes", "--detect"], None),
            (vec!["deletions", "--apply", "--skip-unreadable"], None),
            (vec!["deletions", "--store", "/t", "--against", "/s"], None),
            (vec!["deletions", "--source", "/s"], Some("--source")),
            (vec!["deletions", "--report", "/r"], Some("--report")),
            (
                vec!["verify", "--skip-unreadable"],
                Some("--skip-unreadable"),
            ),
            (
                vec!["openclaw", "--skip-unreadable"],
                Some("--skip-unreadable"),
            ),
        ] {
            let mut full = vec!["plur1bus", "import"];
            full.extend(&argv);
            assert_eq!(misplaced_flag(&args(&full)), flag, "{argv:?}");
        }
    }
}
