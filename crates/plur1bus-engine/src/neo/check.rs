//! The state of Neo for `1staid check`: whether the roots still have their IDs, and what became of
//! decisions that were cut off, and whose Neo does not go on. Files only; it may run beside an engine, and it names no path.
use super::{
    journal_io, merged::optional, merged_order::field, revision_io, root_adoption::NeoFiles,
    sources::name,
};
use crate::{
    contract::{Cancel, StoreError},
    store::{directory::TrustedDirectory, root_id},
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

/// How long a decision that was given up is told.
const TOLD_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// How long a plan or a capture may be open before somebody is told. The engine finishes both within
/// seconds, and comes back for them by itself.
const STILL_MS: i64 = 10 * 60 * 1000;

/// From here on a journal is nearly full: nine tenths of the rows or of the bytes it can have. Beyond
/// either limit nothing is recorded in it any more.
const FULL_ROWS: usize = journal_io::MAX_ROWS / 10 * 9;
const FULL_BYTES: u64 = journal_io::MAX_BYTES as u64 / 10 * 9;
/// No journal with so few bytes has [`FULL_ROWS`] rows; it is not read.
const FEW_BYTES: u64 = FULL_ROWS as u64 * 64;

/// What is remembered of rows that left the journals. Once it is full nothing can leave them any more.
const HISTORY: &str = "native-append-history.json";
/// The most entries it has for one journal.
fn remembered(bytes: &[u8]) -> usize {
    #[derive(serde::Deserialize)]
    struct History {
        records: Vec<Vec<serde::de::IgnoredAny>>,
    }
    let history = serde_json::from_slice::<History>(bytes);
    let lengths = history.map_or_else(|_| Vec::new(), |history| history.records);
    lengths.iter().map(Vec::len).max().unwrap_or(0)
}

/// The journals of this workspace directory that are nearly full, each with the agent it names.
fn nearly_full(directory: &TrustedDirectory, cancel: &Cancel) -> Vec<Value> {
    let mut full = Vec::new();
    let names = super::append_cap::FILES.into_iter().chain([HISTORY]);
    for file in names {
        let size = directory
            .open_file(file)
            .ok()
            .and_then(|open| open.metadata().ok())
            .map_or(0, |meta| meta.len());
        if size < FEW_BYTES {
            continue;
        }
        // One that is over the limit cannot be read any more.
        let bytes = journal_io::bytes(directory, file, cancel).ok().flatten();
        let rows = bytes.as_deref().map_or(0, |bytes| match file {
            HISTORY => remembered(bytes),
            _ => bytes.iter().filter(|byte| **byte == b'\n').count(),
        });
        if size < FULL_BYTES && rows < FULL_ROWS {
            continue;
        }
        let first = bytes
            .as_deref()
            .and_then(|bytes| bytes.split(|byte| *byte == b'\n').next())
            .and_then(|line| serde_json::from_slice::<Value>(line).ok());
        let agent = first.and_then(|row| row["agentId"].as_str().map(str::to_owned));
        full.push(json!({"agent":agent,"journal":file,"rows":rows,"bytes":size}));
    }
    full
}

/// The agents whose Neo does not go on, each with what waits, what was set aside and since when.
fn standing(base: &Path, neo: &Path, now_ms: i64) -> Vec<Value> {
    #[derive(Default)]
    struct Still {
        waiting: u64,
        aside: BTreeMap<String, u64>,
        plans: BTreeSet<&'static str>,
        since: Option<i64>,
    }
    let old = |at: i64| now_ms.saturating_sub(at) >= STILL_MS;
    let mut agents: BTreeMap<String, Still> = BTreeMap::new();
    let mut note = |agent: String, at: i64, what: &dyn Fn(&mut Still)| {
        let still = agents.entry(agent).or_default();
        still.since = Some(still.since.map_or(at, |since| since.min(at)));
        what(still);
    };
    for capture in crate::capture::unfinished(base).unwrap_or_default() {
        match capture.reason {
            Some(reason) => note(capture.agent, capture.at_ms, &|still| {
                *still.aside.entry(reason.clone()).or_default() += 1;
            }),
            None if old(capture.at_ms) => {
                note(capture.agent, capture.at_ms, &|still| still.waiting += 1);
            }
            None => {}
        }
    }
    for plan in super::capture_journal::open_plans(neo).unwrap_or_default() {
        if old(plan.written_ms) {
            note(plan.agent, plan.written_ms, &|still| {
                still.plans.insert(plan.kind);
            });
        }
    }
    agents
        .into_iter()
        .map(|(agent, still)| {
            json!({"agent":agent,"waiting":still.waiting,"setAside":still.aside,
                "plans":still.plans,"sinceMs":still.since})
        })
        .collect()
}

/// The state of the Neo root at `neo` and of the open captures below the store base.
///
/// # Errors
///
/// A directory cannot be listed.
pub fn check(base: &Path, neo: &Path, now_ms: i64) -> Result<Value, StoreError> {
    let captures = optional(TrustedDirectory::open(base))?
        .and_then(|base| crate::capture::admission_fault(&base));
    let Some(root) = optional(TrustedDirectory::open(neo))? else {
        return Ok(
            json!({"root":null,"captures":captures,"cutOff":0,"givenUp":0,
            "standing":standing(base, neo, now_ms)}),
        );
    };
    let (mut cut_off, mut given_up) = (0u64, 0u64);
    let mut full = Vec::new();
    if let Some(parent) = optional(root.open_child("workspaces"))? {
        for entry in std::fs::read_dir(parent.path())? {
            let Ok(name_of) = entry?.file_name().into_string() else {
                continue;
            };
            let Ok(directory) = parent.open_child(&name_of) else {
                continue;
            };
            let cancel = Cancel::never();
            full.extend(nearly_full(&directory, &cancel));
            cut_off += u64::from(matches!(
                revision_io::unfinished(&directory, &cancel),
                Ok(Some(_))
            ));
            let notes = revision_io::withdrawn(&directory, &cancel).unwrap_or_default();
            let recent = notes.iter().filter(|note| {
                field(note, "timestamp").is_some()
                    && chrono::DateTime::parse_from_rfc3339(&name(note, "timestamp"))
                        .is_ok_and(|at| now_ms.saturating_sub(at.timestamp_millis()) <= TOLD_MS)
            });
            given_up += recent.count() as u64;
        }
    }
    let root = root_id::fault(&root, &NeoFiles);
    Ok(
        json!({"nearlyFull":full,"root":root,"captures":captures,"cutOff":cut_off,"givenUp":given_up,
        "standing":standing(base, neo, now_ms)}),
    )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "test assertions")]
    use super::*;

    #[test]
    fn a_journal_is_told_before_it_is_full() {
        let root = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let directory = root.path().join("_neo/workspaces/one");
        std::fs::create_dir_all(&directory).unwrap();
        let row = format!(
            "{}\n",
            json!({"id":"turn_1","agentId":"bernd","content":"x".repeat(80)})
        );
        let told = |file: &str, rows: usize| {
            std::fs::write(directory.join(file), row.repeat(rows)).unwrap();
            let state = check(root.path(), &root.path().join("_neo"), 0).unwrap();
            state["nearlyFull"].clone()
        };
        assert_eq!(told("turn-journal.jsonl", FULL_ROWS - 1), json!([]));
        let full = told("turn-journal.jsonl", FULL_ROWS);
        assert_eq!(
            (&full[0]["agent"], &full[0]["journal"], &full[0]["rows"]),
            (
                &json!("bernd"),
                &json!("turn-journal.jsonl"),
                &json!(FULL_ROWS)
            )
        );
        std::fs::remove_file(directory.join("turn-journal.jsonl")).unwrap();
        let history = |rows: usize| {
            let known: Vec<_> = (0..rows)
                .map(|row| json!({"id":format!("turn_{row}"),"agentId":"bernd","words":"x".repeat(40)}))
                .collect();
            let history = json!({"version":"1","records":[[],known,[],[],[]]});
            std::fs::write(directory.join(HISTORY), history.to_string()).unwrap();
            let state = check(root.path(), &root.path().join("_neo"), 0).unwrap();
            state["nearlyFull"].clone()
        };
        assert_eq!(history(FULL_ROWS - 1), json!([]));
        assert_eq!(history(FULL_ROWS)[0]["journal"], HISTORY);
        std::fs::remove_file(directory.join(HISTORY)).unwrap();
        // Over the limit it cannot be read any more, and is told all the same.
        let beyond = usize::try_from(journal_io::MAX_BYTES as u64 / row.len() as u64).unwrap() + 1;
        assert_eq!(
            told("turn-journal.jsonl", beyond).as_array().unwrap().len(),
            1
        );
    }
}
