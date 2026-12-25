//! `plur1bus memory chat-account show|set|clear`: which Telegram bot an account name from an imported store stands for.
//! The engine binary reads and writes the store (`plur1bus-engine chat-account`); this side holds the locks of the home
//! while something is written, and prints the one envelope line the engine answers with. No core and no network.

use super::import::parse_envelope;
use crate::backup;
use crate::cli::ChatAccountCmd;
use crate::output::Out;
use crate::paths::Layout;
use serde_json::json;
use std::ffi::OsString;
use std::process::{Command, Stdio};

/// What the engine is told of the parsed command, and whether it writes.
fn engine_args(cmd: &ChatAccountCmd) -> (Vec<OsString>, bool) {
    // One word each, so that a value that starts with a dash stays a value.
    let (mut args, apply): (Vec<String>, bool) = match cmd {
        ChatAccountCmd::Show => (vec!["show".into()], false),
        ChatAccountCmd::Set { name, bot, apply } => (
            vec![
                "set".into(),
                format!("--name={name}"),
                format!("--bot={bot}"),
            ],
            *apply,
        ),
        ChatAccountCmd::Clear { name, apply } => {
            let name = name.iter().map(|name| format!("--name={name}"));
            (
                ["clear".to_owned()].into_iter().chain(name).collect(),
                *apply,
            )
        }
    };
    if apply {
        args.push("--apply".into());
    }
    let command = ["chat-account".to_owned()].into_iter().chain(args);
    (command.map(OsString::from).collect(), apply)
}

pub(super) fn run(out: &Out, layout: &Layout, cmd: &ChatAccountCmd) {
    let (args, apply) = engine_args(cmd);
    let fence = apply.then(|| {
        backup::fence(layout).unwrap_or_else(|error| {
            let (code, _) = error.code();
            out.fail(
                code,
                &error.to_string(),
                json!({ "reason": error.reason, "applied": false }),
            )
        })
    });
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
    // stderr is dropped: a storage library error on a damaged file may quote its content.
    let output = Command::new(&program)
        .args(&args)
        .arg("--home")
        .arg(&layout.home)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    let output = match output {
        Ok(output) => output,
        Err(error) => missing(&error.to_string()),
    };
    drop(fence);
    let Some(answer) = parse_envelope(&output.stdout) else {
        out.fail(
            "E_INTERNAL",
            "the engine ended without a result; run the same command again",
            json!({ "reason": "chat-account-crashed" }),
        );
    };
    if answer["ok"] != true {
        out.fail(
            answer["error"].as_str().unwrap_or("E_INTERNAL"),
            answer["message"].as_str().unwrap_or("the engine refused"),
            json!({ "reason": answer["reason"] }),
        );
    }
    let value = &answer["value"];
    if value["applied"] == true {
        let action = format!(
            "memory.chat-account.{}",
            value["action"].as_str().unwrap_or("set")
        );
        // Numbers only. Best effort, as for a restore: the change is made.
        let detail = json!({ "cards": value["cards"], "chats": value["chats"] });
        if let Err(error) = crate::audit::append(layout, &action, "", detail) {
            crate::output::say_err(&format!("could not write the audit log: {error}"));
        }
    }
    let human = answer["human"].as_str().unwrap_or_default().to_owned();
    out.ok(
        answer["schema"].as_str().unwrap_or("memory.chat-account/1"),
        value,
        || human,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_cannot_become_a_flag() {
        let set = ChatAccountCmd::Set {
            name: "--apply".into(),
            bot: "--home".into(),
            apply: false,
        };
        let expected = ["chat-account", "set", "--name=--apply", "--bot=--home"];
        assert_eq!(engine_args(&set).0, expected);
        let clear = ChatAccountCmd::Clear {
            name: None,
            apply: true,
        };
        assert_eq!(engine_args(&clear).0, ["chat-account", "clear", "--apply"]);
    }
}
