//! `plur1bus import deletions`: what the plugin store knows of forgotten and of private cards goes with the tables an
//! import took over. The engine binary reads and writes (`plur1bus-engine import-deletions`); this side holds the locks
//! of the home, finds the store the import read from, and prints the one envelope line. No core and no network.

use super::parse_envelope;
use crate::backup;
use crate::cli::ImportArgs;
use crate::output::Out;
use crate::paths::Layout;
use serde_json::{json, Value};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The store that the last import which took over a store read from, by the ledgers of the import runs.
fn last_source(imports: &Path) -> Option<PathBuf> {
    let mut last: Option<(String, PathBuf)> = None;
    for run in std::fs::read_dir(imports).ok()?.flatten() {
        let Ok(ledger) = std::fs::read_to_string(run.path().join("ledger.jsonl")) else {
            continue;
        };
        for entry in ledger
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        {
            let took_over = entry["entity"] == "store"
                && matches!(entry["action"].as_str(), Some("adopted" | "replace"));
            let (Some(at), Some(from)) = (entry["ts"].as_str(), entry["sourceRef"].as_str()) else {
                continue;
            };
            // The times are ISO 8601 in UTC, so their order is that of the text.
            if took_over && last.as_ref().is_none_or(|(before, _)| before.as_str() < at) {
                last = Some((at.to_owned(), from.into()));
            }
        }
    }
    last.map(|(_, from)| from)
}

fn engine_args(a: &ImportArgs, layout: &Layout, from: PathBuf) -> Vec<OsString> {
    let store = a
        .store
        .clone()
        .unwrap_or_else(|| layout.state().join("lancedb"));
    let mut args: Vec<OsString> = vec!["import-deletions".into(), "--root".into(), store.into()];
    args.extend(["--from".into(), from.into()]);
    if a.apply {
        args.push("--apply".into());
    }
    if a.skip_unreadable {
        args.push("--skip-unreadable".into());
    }
    args
}

pub(super) fn run(out: &Out, layout: &Layout, a: &ImportArgs) {
    let from = a
        .against
        .clone()
        .or_else(|| last_source(&layout.home.join("imports")));
    let Some(from) = from else {
        out.fail(
            "E_NOT_FOUND",
            "no import took over a store in this home; name the store of the old installation with --against",
            json!({ "reason": "source-unknown" }),
        );
    };
    // Held from the first look to the last line: nobody else writes the records meanwhile.
    let fence = a.apply.then(|| {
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
    let engine = match crate::engine_process::executable() {
        Ok(engine) => engine,
        Err(error) => missing(error),
    };
    // stderr is dropped: a storage library error on a damaged file may quote its content.
    let output = Command::new(&engine)
        .args(engine_args(a, layout, from))
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    let output = match output {
        Ok(output) => output,
        Err(error) => missing(&format!("{}: {error}", engine.display())),
    };
    let Some(answer) = parse_envelope(&output.stdout) else {
        out.fail(
            "E_INTERNAL",
            "the engine ended without a result; run the same command again, it goes on where it stopped",
            json!({ "reason": "deletions-crashed" }),
        );
    };
    drop(fence);
    if answer["ok"] != true {
        out.fail(
            answer["error"].as_str().unwrap_or("E_INTERNAL"),
            answer["message"].as_str().unwrap_or("the engine refused"),
            json!({ "reason": answer["reason"] }),
        );
    }
    let value = &answer["value"];
    if value["applied"] == true {
        let detail = json!({ "forgotten": value["forgotten"], "removed": value["removed"],
            "verdicts": value["verdicts"], "unreadableLines": value["unreadableLines"],
            "unknownFiles": value["unknownFiles"], "tables": value["tables"] });
        // Best effort, as for a restore: the change is made.
        if let Err(error) = crate::audit::append(layout, "import.deletions", "", detail) {
            crate::output::say_err(&format!("could not write the audit log: {error}"));
        }
    }
    let human = answer["human"].as_str().unwrap_or_default().to_owned();
    out.ok(
        answer["schema"].as_str().unwrap_or("import.deletions/1"),
        value,
        || human,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::{Cli, Cmd};
    use clap::Parser;

    #[test]
    fn the_store_of_the_last_import_is_the_source() {
        let imports = tempfile::tempdir().unwrap();
        assert_eq!(last_source(&imports.path().join("none")), None);
        assert_eq!(last_source(imports.path()), None);
        let run = |name: &str, lines: &str| {
            std::fs::create_dir(imports.path().join(name)).unwrap();
            std::fs::write(imports.path().join(name).join("ledger.jsonl"), lines).unwrap();
        };
        run(
            "b",
            "{\"ts\":\"2026-12-02T10:00:00.000Z\",\"entity\":\"store\",\"action\":\"replace\",\"sourceRef\":\"/new\"}\n",
        );
        run(
            "c",
            "not json\n{\"ts\":\"2026-12-01T10:00:00.000Z\",\"entity\":\"store\",\"action\":\"adopted\",\"sourceRef\":\"/old\"}\n\
             {\"ts\":\"2026-12-03T10:00:00.000Z\",\"entity\":\"file\",\"action\":\"created\",\"sourceRef\":\"/file\"}\n\
             {\"ts\":\"2026-12-04T10:00:00.000Z\",\"entity\":\"store\",\"action\":\"skipped\",\"sourceRef\":\"/skipped\"}\n",
        );
        assert_eq!(last_source(imports.path()), Some("/new".into()));
    }

    #[test]
    fn the_engine_is_told_what_was_asked() {
        let layout = Layout::new("/home/x".into());
        let args = |argv: &[&str]| {
            let Cmd::Import(a) = Cli::parse_from(argv).cmd else {
                panic!("not an import");
            };
            engine_args(&a, &layout, "/old".into())
        };
        let expected = |more: &[&str]| -> Vec<OsString> {
            let store = layout.state().join("lancedb");
            let mut all: Vec<OsString> =
                vec!["import-deletions".into(), "--root".into(), store.into()];
            all.extend(["--from", "/old"].iter().chain(more).map(OsString::from));
            all
        };
        assert_eq!(args(&["plur1bus", "import", "deletions"]), expected(&[]));
        let all = [
            "plur1bus",
            "import",
            "deletions",
            "--apply",
            "--skip-unreadable",
        ];
        assert_eq!(args(&all), expected(&["--apply", "--skip-unreadable"]));
    }
}
