//! `plur1bus memory workspace-key show|set|clear`: the workspace key an agent keeps when its directory changes. The
//! engine binary reads and writes the store (`plur1bus-engine workspace-key`); this side holds the locks of the home,
//! asks, and prints the one envelope line the engine answers with. No core and no network.
//!
//! A key holds a path with the name of a person in it. The engine names keys by their ids and shows paths only when it
//! is told to, which is when a person reads them on a terminal: never with `--json`, in an error or in the audit log.

use super::import::parse_envelope;
use super::module::confirm;
use crate::backup::{self, create::ensure_backups_dir};
use crate::cli::WorkspaceKeyCmd;
use crate::output::Out;
use crate::paths::Layout;
use serde_json::{json, Value};
use std::ffi::OsString;
use std::io::IsTerminal;
use std::process::{Command, Stdio};

/// What the engine is told of the parsed command.
fn engine_args(cmd: &WorkspaceKeyCmd) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec!["workspace-key".into()];
    // One word each, so that a value that starts with a dash stays a value.
    match cmd {
        WorkspaceKeyCmd::Show { agent } => {
            args.push("show".into());
            args.extend(agent.iter().map(|agent| format!("--agent={agent}").into()));
        }
        WorkspaceKeyCmd::Set {
            agent,
            key,
            share_with,
            ..
        } => {
            args.push("set".into());
            args.push(format!("--agent={agent}").into());
            args.push(format!("--key={key}").into());
            let shared = share_with.iter();
            args.extend(shared.map(|agent| format!("--share-with={agent}").into()));
        }
        WorkspaceKeyCmd::Clear { agent, .. } => {
            args.push("clear".into());
            args.push(format!("--agent={agent}").into());
        }
    }
    args
}

/// One run of the engine binary; a refusal of the engine ends the command.
fn engine(out: &Out, layout: &Layout, args: &[OsString], paths: bool) -> Value {
    let missing = |detail: &str| -> ! {
        out.fail(
            "E_NOT_AVAILABLE",
            &format!(
                "cannot run the engine binary: {detail} (set PLUR1BUS_ENGINE_BIN, or run setup)"
            ),
            json!({ "reason": "engine-missing" }),
        )
    };
    let program = match crate::engine_process::executable() {
        Ok(program) => program,
        Err(error) => missing(error),
    };
    let mut command = Command::new(&program);
    command.args(args).arg("--home").arg(&layout.home);
    if paths {
        command.arg("--paths");
    }
    // stderr is dropped: a storage library error on a damaged file may quote its content.
    let output = command.stdin(Stdio::null()).stderr(Stdio::null()).output();
    let output = match output {
        Ok(output) => output,
        Err(error) => missing(&error.to_string()),
    };
    let Some(answer) = parse_envelope(&output.stdout) else {
        out.fail(
            "E_INTERNAL",
            "the engine ended without a result; if a change was under way, run the same command again",
            json!({ "reason": "workspace-key-crashed" }),
        );
    };
    if answer["ok"] != true {
        out.fail(
            answer["error"].as_str().unwrap_or("E_INTERNAL"),
            answer["message"].as_str().unwrap_or("the engine refused"),
            json!({ "reason": answer["reason"] }),
        );
    }
    answer
}

pub(super) fn run(out: &Out, layout: &Layout, config: &Value, cmd: &WorkspaceKeyCmd) {
    let args = engine_args(cmd);
    let (dry_run, yes) = match cmd {
        WorkspaceKeyCmd::Show { .. } => {
            let paths = !out.json && std::io::stdout().is_terminal();
            let answer = engine(out, layout, &args, paths);
            return print(out, &answer, answer["value"].clone());
        }
        WorkspaceKeyCmd::Set { dry_run, yes, .. } | WorkspaceKeyCmd::Clear { dry_run, yes, .. } => {
            (*dry_run, *yes)
        }
    };
    // Held over the question: what was shown is what is written.
    let fence = (!dry_run).then(|| {
        backup::fence(layout).unwrap_or_else(|error| {
            let (code, _) = error.code();
            out.fail(
                code,
                &error.to_string(),
                json!({ "reason": error.reason, "applied": false }),
            )
        })
    });
    let terminal = std::io::stdout().is_terminal() && std::io::stderr().is_terminal();
    let plan = engine(out, layout, &args, terminal && !out.json);
    if !crate::engine_process::selected(config).unwrap_or(true) {
        crate::output::say_err("note: the Node engine is selected; it does not know kept keys, so this counts once the Rust engine runs");
    }
    if dry_run || plan["value"]["changes"] != true {
        return print(out, &plan, document(&plan, None));
    }
    let question = question(&plan["value"]);
    if !yes && !out.json && std::io::stdin().is_terminal() {
        crate::output::say_err(plan["human"].as_str().unwrap_or_default());
    }
    confirm(out, &question, yes);

    let name = format!(
        "workspace-keys-{}-{}",
        backup::utc_stamp(backup::now_ms()),
        backup::short_id()
    );
    let copies = ensure_backups_dir(layout).unwrap_or_else(|error| {
        out.fail(
            "E_STORAGE",
            &format!("cannot create the directory for the copies: {error}"),
            json!({ "reason": "io", "applied": false }),
        )
    });
    let mut apply = args;
    let revision = plan["value"]["revision"].as_str().unwrap_or_default();
    apply.push(format!("--apply={revision}").into());
    apply.push("--backup".into());
    apply.push(copies.join(&name).into());
    let done = engine(out, layout, &apply, terminal && !out.json);
    drop(fence);
    let copy = (done["value"]["backedUp"] == true).then(|| format!("backups/{name}"));
    let value = document(&done, copy.as_deref());
    let agent = value["agentId"].as_str().unwrap_or_default();
    let action = format!(
        "memory.workspace-key.{}",
        value["action"].as_str().unwrap_or("set")
    );
    let detail = json!({ "agents": value["agents"], "backup": value["backup"] });
    // Best effort, as for a restore: the change is made.
    if let Err(error) = crate::audit::append(layout, &action, agent, detail) {
        crate::output::say_err(&format!("could not write the audit log: {error}"));
    }
    print(out, &done, value);
}

/// The engine's document with the place of the copies, relative to the home.
fn document(answer: &Value, copy: Option<&str>) -> Value {
    let mut value = answer["value"].clone();
    if let Some(fields) = value.as_object_mut() {
        fields.remove("revision");
        fields.remove("backedUp");
        fields.insert("backup".into(), json!(copy));
    }
    value
}

fn print(out: &Out, answer: &Value, value: Value) {
    let human = answer["human"].as_str().unwrap_or_default();
    let copy = value["backup"].as_str().map(str::to_owned);
    out.ok(
        answer["schema"].as_str().unwrap_or_default(),
        &value,
        || match copy {
            Some(copy) => format!("{human}\nthe files of before are in {copy}"),
            None => human.to_owned(),
        },
    );
}

/// Ids only: without a terminal this is the text of an error.
fn question(plan: &Value) -> String {
    let steps = plan["agents"].as_array().map_or(&[][..], Vec::as_slice);
    let changes: Vec<_> = steps
        .iter()
        .map(|step| {
            let id = |side: &str| step[side]["key"].as_str().unwrap_or("?").to_owned();
            let agent = step["agentId"].as_str().unwrap_or("?");
            format!("{agent}: {} -> {}", id("from"), id("to"))
        })
        .collect();
    if changes.is_empty() {
        return "complete the key file and the notes?".into();
    }
    format!("change the workspace key ({})?", changes.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_question_names_ids_only() {
        let step =
            |agent: &str| json!({"agentId": agent, "from": {"key": "wk-1"}, "to": {"key": "wk-2"}});
        assert_eq!(
            question(&json!({"agents": [step("a"), step("b")]})),
            "change the workspace key (a: wk-1 -> wk-2, b: wk-1 -> wk-2)?"
        );
        assert_eq!(
            question(&json!({"agents": []})),
            "complete the key file and the notes?"
        );
    }

    #[test]
    fn a_value_cannot_become_a_flag() {
        let set = WorkspaceKeyCmd::Set {
            agent: "alpha".into(),
            key: "--apply".into(),
            share_with: vec!["beta".into(), "--paths".into()],
            dry_run: true,
            yes: false,
        };
        assert_eq!(
            engine_args(&set),
            [
                "workspace-key",
                "set",
                "--agent=alpha",
                "--key=--apply",
                "--share-with=beta",
                "--share-with=--paths",
            ]
        );
    }
}
