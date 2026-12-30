//! `plur1bus memory person show|set|clear`: whose the persons are that a plugin or the Node engine named by the hash of
//! channel, account and user id. The engine binary reads and writes the store (`plur1bus-engine linked-person`); this
//! side tells it who there is (the Core's own files, read only), holds the locks of the home while something is written,
//! and prints the one envelope line the engine answers with. No core and no network.

use super::import::parse_envelope;
use crate::backup;
use crate::cli::PersonCmd;
use crate::identity;
use crate::output::Out;
use crate::paths::Layout;
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use std::ffi::OsString;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

/// The person behind the token of the installation, as the Core names it. Whoever runs this command is that person.
const LOCAL_OWNER: &str = "local-owner";

/// What the engine is told of the parsed command, and whether it writes.
fn engine_args(cmd: &PersonCmd) -> (Vec<OsString>, bool) {
    // One word each, so that a value that starts with a dash stays a value.
    let given = |name: &str, value: &Option<String>| {
        value.as_ref().map(|value| format!("--{name}={value}"))
    };
    let (args, apply): (Vec<Option<String>>, bool) = match cmd {
        PersonCmd::Show => (vec![Some("show".into())], false),
        PersonCmd::Set {
            former,
            person,
            apply,
        } => (
            vec![
                Some("set".into()),
                given("former", former),
                given("person", person),
            ],
            *apply,
        ),
        PersonCmd::Clear { former, apply } => {
            (vec![Some("clear".into()), given("former", former)], *apply)
        }
    };
    let apply_flag = apply.then(|| "--apply".to_owned());
    let command = [Some("linked-person".to_owned())].into_iter().chain(args);
    let command = command.chain([apply_flag]).flatten();
    (command.map(OsString::from).collect(), apply)
}

/// The rows of one read of a file of the Core. A home without that file has none.
fn rows(file: &Path, sql: &str, names: &[&str]) -> rusqlite::Result<Vec<Value>> {
    if !file.exists() {
        return Ok(Vec::new());
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let db = Connection::open_with_flags(file, flags)?;
    let mut read = db.prepare(sql)?;
    let row = |row: &rusqlite::Row<'_>| {
        let fields = names.iter().enumerate();
        fields
            .map(|(at, name)| Ok(((*name).to_owned(), row.get::<_, String>(at)?.into())))
            .collect::<rusqlite::Result<serde_json::Map<_, _>>>()
            .map(Value::Object)
    };
    let found = read.query_map([], row)?;
    found.collect()
}

/// Everybody somebody can be, and the identities that say who is who.
fn people(layout: &Layout) -> rusqlite::Result<Value> {
    let known = layout.state().join("identity.sqlite");
    let mut people = vec![json!({"id": LOCAL_OWNER, "name": "owner of this installation"})];
    people.extend(rows(
        &known,
        "SELECT id, display_name FROM humans ORDER BY created_at, id",
        &["id", "name"],
    )?);
    // Some have a role and no name.
    let roles = rows(
        &layout.state().join("admin.sqlite"),
        "SELECT user_id, user_id FROM admin_roles ORDER BY user_id",
        &["id", "name"],
    )?;
    for role in roles {
        if people.iter().all(|person| person["id"] != role["id"]) {
            people.push(role);
        }
    }
    let mut identities = rows(
        &known,
        "SELECT channel, account_id, channel_user_id, human_id FROM identities WHERE revoked_at IS NULL",
        &["channel", "accountId", "userId", "personId"],
    )?;
    // Without a link the Node engine named the one at the terminal by computer and login.
    let caller = identity::caller();
    identities.push(
        json!({"channel": caller.channel, "accountId": caller.account_id,
        "userId": caller.user_id, "personId": LOCAL_OWNER}),
    );
    Ok(json!({"people": people, "identities": identities}))
}

pub(super) fn run(out: &Out, layout: &Layout, cmd: &PersonCmd) {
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
    let people = people(layout).unwrap_or_else(|_| {
        out.fail(
            "E_STORAGE",
            "the persons of this installation cannot be read (state/identity.sqlite, state/admin.sqlite)",
            json!({ "reason": "persons-unreadable", "applied": false }),
        )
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
    // stderr is dropped: a storage library error on a damaged file may quote its content. What is linked to whom goes
    // over stdin: other users of the computer can read an argument.
    let child = Command::new(&program)
        .args(&args)
        .arg("--home")
        .arg(&layout.home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let output = child.and_then(|mut child| {
        if let Some(mut stdin) = child.stdin.take() {
            // An engine that ended before it read has its own answer, or none.
            let _ = stdin.write_all(people.to_string().as_bytes());
        }
        child.wait_with_output()
    });
    let output = match output {
        Ok(output) => output,
        Err(error) => missing(&error.to_string()),
    };
    drop(fence);
    let Some(answer) = parse_envelope(&output.stdout) else {
        out.fail(
            "E_INTERNAL",
            "the engine ended without a result; run the same command again",
            json!({ "reason": "linked-person-crashed" }),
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
            "memory.person.{}",
            value["action"].as_str().unwrap_or("set")
        );
        // Numbers only. Best effort, as for a restore: the change is made.
        let detail = json!({ "persons": value["count"], "cards": value["cards"], "reminders": value["reminders"] });
        if let Err(error) = crate::audit::append(layout, &action, "", detail) {
            crate::output::say_err(&format!("could not write the audit log: {error}"));
        }
    }
    let human = answer["human"].as_str().unwrap_or_default().to_owned();
    out.ok(
        answer["schema"].as_str().unwrap_or("memory.person/1"),
        value,
        || human,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_cannot_become_a_flag() {
        let set = PersonCmd::Set {
            former: Some("--apply".into()),
            person: Some("--home".into()),
            apply: false,
        };
        let expected = [
            "linked-person",
            "set",
            "--former=--apply",
            "--person=--home",
        ];
        assert_eq!(
            engine_args(&set),
            (expected.map(OsString::from).to_vec(), false)
        );
        let clear = PersonCmd::Clear {
            former: None,
            apply: true,
        };
        let expected = ["linked-person", "clear", "--apply"];
        assert_eq!(
            engine_args(&clear),
            (expected.map(OsString::from).to_vec(), true)
        );
    }
}
