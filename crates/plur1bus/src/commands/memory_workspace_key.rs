//! `plur1bus memory workspace-key show|set|clear|repair`: the workspace key an agent keeps when its directory changes. The
//! engine binary reads and writes the store (`plur1bus-engine workspace-key`); this side holds the locks of the home,
//! asks, and prints the one envelope line the engine answers with. No core and no network.
//!
//! A key holds a path with the name of a person in it. The engine names keys by their ids and shows paths only when it
//! is told to, which is when a person reads them on a terminal: never with `--json`, in an error or in the audit log.

use super::import::parse_envelope;
use super::module::confirm;
use crate::backup::{self, create::ensure_backups_dir};
use crate::cli::{KeySource, WorkspaceKeyCmd};
use crate::output::Out;
use crate::paths::Layout;
use serde_json::{json, Value};
use std::ffi::OsString;
use std::io::IsTerminal;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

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
        WorkspaceKeyCmd::Repair { from, .. } => {
            args.push("repair".into());
            args.extend(from.map(|from| {
                OsString::from(match from {
                    KeySource::File => "--from=file",
                    KeySource::Notes => "--from=notes",
                })
            }));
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
        WorkspaceKeyCmd::Set { dry_run, yes, .. }
        | WorkspaceKeyCmd::Clear { dry_run, yes, .. }
        | WorkspaceKeyCmd::Repair { dry_run, yes, .. } => (*dry_run, *yes),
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
    let mut detail = json!({ "agents": value["agents"], "backup": value["backup"] });
    if value["action"] == "repair" {
        detail["from"] = value["from"].clone();
        detail["kept"] = value["kept"].clone();
    }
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
    if plan["action"] == "repair" {
        return repair_question(plan);
    }
    let steps = plan["agents"].as_array().map_or(&[][..], Vec::as_slice);
    let changes: Vec<_> = steps
        .iter()
        .map(|step| {
            let id = |side: &str| step[side]["key"].as_str().unwrap_or("?").to_owned();
            let agent = step["agentId"].as_str().unwrap_or("?");
            let unread = match step["filesNoLongerRead"].as_u64() {
                None | Some(0) => String::new(),
                Some(1) => ", 1 personal file no longer read".into(),
                Some(files) => format!(", {files} personal files no longer read"),
            };
            format!("{agent}: {} -> {}{unread}", id("from"), id("to"))
        })
        .collect();
    if changes.is_empty() {
        return "complete the key file and the notes?".into();
    }
    format!("change the workspace key ({})?", changes.join(", "))
}

/// Sharing is part of the question: the notes do not say that it was wanted, only that two of them name one key.
fn repair_question(plan: &Value) -> String {
    let kept = plan["kept"].as_array().map_or(&[][..], Vec::as_slice);
    let kept: Vec<_> = kept
        .iter()
        .map(|entry| {
            let text = |key: &str| entry[key].as_str().unwrap_or("?").to_owned();
            let others = entry["sharedWith"]
                .as_array()
                .map_or(&[][..], Vec::as_slice);
            let others: Vec<_> = others.iter().filter_map(Value::as_str).collect();
            let shared = if others.is_empty() {
                String::new()
            } else {
                format!(", shared with {}", others.join(" and "))
            };
            format!("{} keeps {}{shared}", text("agentId"), text("key"))
        })
        .collect();
    if kept.is_empty() {
        return "write a key file in which no agent keeps a key?".into();
    }
    format!("repair the key file and the notes ({})?", kept.join("; "))
}

/// How long a restore waits for the answer. It reads the whole store once.
const AFTER_RESTORE: Duration = Duration::from_secs(20);

/// After a restore and before the first start: what to tell if the store has data of an agent under the key of another
/// directory and nothing says that the agent keeps it. That is so with an archive of an earlier version in a home of
/// another path. Only the Rust engine keeps keys. Nothing is changed here, and no answer is no error.
pub(super) fn after_restore(layout: &Layout) -> Option<String> {
    let config = plur1bus_config::read(&layout.config_path()).ok()?;
    if !crate::engine_process::selected(&config).unwrap_or(false) {
        return None;
    }
    let args = [
        "workspace-key".as_ref(),
        "show".as_ref(),
        "--home".as_ref(),
        layout.home.as_os_str(),
    ];
    let answer = crate::engine_process::one_shot(&args, Instant::now() + AFTER_RESTORE);
    let elsewhere = (layout.home != crate::paths::default_home()).then_some(&*layout.home);
    match answer {
        Some(answer) if answer["ok"] == true => unkept(&answer["value"], elsewhere),
        _ => Some(
            "it could not be checked whether every agent keeps its workspace key. `plur1bus memory workspace-key show` says it before the first start of the core, `plur1bus 1staid check` after it"
                .into(),
        ),
    }
}

/// `value` is that of `show`, `home` the one the commands have to name.
fn unkept(value: &Value, home: Option<&Path>) -> Option<String> {
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let agents = list(&value["agents"]);
    let command =
        |rest: String| format!("  plur1bus{} memory workspace-key {rest}", home_flag(home));
    let damaged = matches!(value["file"].as_str(), Some("gone" | "unusable"));
    if damaged || agents.iter().any(|agent| agent["contradicted"] == true) {
        return Some(format!(
            "WARNING: the workspace keys of the archive are damaged or contradict each other, and the Rust engine refuses the agents concerned. Before the first start of the core:\n{}",
            command("repair".into())
        ));
    }
    let (mut set, mut look) = (Vec::new(), Vec::new());
    for agent in agents.iter().filter(|agent| agent["fixed"].is_null()) {
        let Some(name) = agent["agentId"].as_str() else {
            continue;
        };
        let keys = list(&agent["keys"]);
        let (own, other): (Vec<_>, Vec<_>) = keys
            .iter()
            .filter(|key| holds(&key["cards"]) || key["captureOff"] == true)
            .partition(|key| key["directory"] == true);
        match (own.as_slice(), other.as_slice()) {
            (_, []) => {}
            // Whoever shares a workspace has to be named, and that is a decision.
            ([], [key])
                if key["workspace"]["otherAgents"]
                    .as_array()
                    .is_none_or(Vec::is_empty) =>
            {
                let key = key["key"].as_str().unwrap_or_default();
                set.push(command(format!("set --agent {name} --key {key}")));
            }
            _ => look.push(name.to_owned()),
        }
    }
    if set.is_empty() && look.is_empty() {
        return None;
    }
    let mut text = "WARNING: the archive has memories that were filed in another directory, and does not say that their agent keeps them. Shared cards, reminders and journals stay invisible until it does. Set that BEFORE the first start of the core, or new ones are filed apart from them".to_owned();
    if !set.is_empty() {
        text.push_str(&format!(":\n{}", set.join("\n")));
    }
    if !look.is_empty() {
        text.push_str(&format!(
            "\nFor {} there is more than one possibility. See which, then `set` the right one:\n{}",
            look.join(", "),
            command("show".into())
        ));
    }
    Some(text)
}

/// Whether anything is counted.
fn holds(counts: &Value) -> bool {
    match counts {
        Value::Object(fields) => fields.values().any(holds),
        count => count.as_u64().is_some_and(|count| count > 0),
    }
}

/// ` --home '…'` for a home that is not the usual one: without it the command would work on another store.
pub(super) fn home_flag(home: Option<&Path>) -> String {
    home.map_or_else(String::new, |home| {
        let home = home.to_string_lossy();
        if cfg!(windows) {
            format!(" --home \"{home}\"")
        } else {
            format!(" --home '{}'", home.replace('\'', r"'\''"))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn under(key: &str, directory: bool, shared: u64, others: &[&str]) -> Value {
        json!({"key": key, "directory": directory, "captureOff": false,
            "cards": {"private": 0, "shared": shared, "personalFiles": {"mood": 0}},
            "workspace": {"cards": shared, "otherAgents": others}})
    }

    fn told(agents: Value) -> Option<String> {
        unkept(&json!({"file": "none", "agents": agents}), None)
    }

    #[test]
    fn a_restore_names_the_command_for_the_one_key_with_data() {
        let agent = |fixed: Value, keys: Value| json!({"agentId": "bernd", "fixed": fixed, "contradicted": false, "keys": keys});
        let (new, old) = (
            under("wk-new", true, 0, &[]),
            under("wk-old", false, 3, &[]),
        );
        let text = told(json!([agent(Value::Null, json!([new, old]))])).unwrap();
        let command = "\n  plur1bus memory workspace-key set --agent bernd --key wk-old";
        assert!(text.ends_with(command), "{text}");
        assert!(text.contains("BEFORE the first start") && !text.contains("show"));

        // Kept, or nothing anywhere else: nothing to say.
        let kept = json!({"key": "wk-old", "source": "recorded", "sharedWith": []});
        assert_eq!(told(json!([agent(kept, json!([new, old]))])), None);
        let here = under("wk-new", true, 3, &[]);
        let empty = under("wk-old", false, 0, &[]);
        assert_eq!(
            told(json!([agent(Value::Null, json!([here, empty]))])),
            None
        );

        // More than one possibility: the person looks. That is two keys, data here as well, and a workspace of several.
        let second = under("wk-older", false, 1, &[]);
        let common = under("wk-old", false, 3, &["clara"]);
        for keys in [
            json!([new, old, second]),
            json!([here, old]),
            json!([new, common]),
        ] {
            let text = told(json!([agent(Value::Null, keys)])).unwrap();
            assert!(text.contains("For bernd there is more than one"), "{text}");
            assert!(text.ends_with("memory workspace-key show") && !text.contains("wk-"));
        }
    }

    #[test]
    fn a_restore_with_damaged_keys_names_the_repair() {
        let contradicted =
            json!([{"agentId": "bernd", "fixed": null, "contradicted": true, "keys": []}]);
        for value in [
            json!({"file": "gone", "agents": []}),
            json!({"file": "unusable", "agents": []}),
            json!({"file": "ok", "agents": contradicted}),
        ] {
            let text = unkept(&value, None).unwrap();
            assert!(
                text.ends_with("plur1bus memory workspace-key repair"),
                "{text}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn another_home_is_part_of_the_command() {
        assert_eq!(home_flag(None), "");
        assert_eq!(
            home_flag(Some(Path::new("/it's here"))),
            r" --home '/it'\''s here'"
        );
    }

    #[test]
    fn a_repair_asks_about_every_shared_workspace() {
        let kept = json!([{"agentId": "a", "key": "wk-1", "sharedWith": ["b"]},
            {"agentId": "b", "key": "wk-1", "sharedWith": ["a"]},
            {"agentId": "c", "key": "wk-2", "sharedWith": []}]);
        assert_eq!(
            question(&json!({"action": "repair", "agents": [], "kept": kept})),
            "repair the key file and the notes (a keeps wk-1, shared with b; b keeps wk-1, shared with a; c keeps wk-2)?"
        );
        assert_eq!(
            question(&json!({"action": "repair", "agents": [], "kept": []})),
            "write a key file in which no agent keeps a key?"
        );
    }

    #[test]
    fn the_question_names_ids_only() {
        let step =
            |agent: &str| json!({"agentId": agent, "from": {"key": "wk-1"}, "to": {"key": "wk-2"}});
        assert_eq!(
            question(&json!({"agents": [step("a"), step("b")]})),
            "change the workspace key (a: wk-1 -> wk-2, b: wk-1 -> wk-2)?"
        );
        let mut unread = step("a");
        unread["filesNoLongerRead"] = 2.into();
        assert_eq!(
            question(&json!({"agents": [unread]})),
            "change the workspace key (a: wk-1 -> wk-2, 2 personal files no longer read)?"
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
