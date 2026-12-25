//! A Neo root is known by its ID, which goes with a copy, and not by device and inode.
#![allow(clippy::unwrap_used, clippy::panic, reason = "fixture assertions")]
#[path = "recall_support.rs"]
mod support;
use plur1bus_engine::{
    capture::{emotion_pool::EmotionalPool, shared_scope::CapturePolicy},
    context::{harness_user_principal, RequestContext},
    contract::{Cancel, EngineError, StoreError, TurnRecord},
    neo::{
        capture_journal::CaptureJournal,
        episode_store::EpisodeStore,
        merged::Layout,
        session_store::{Change, SessionStore},
    },
    text::js::JsString,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
#[allow(dead_code, reason = "shared real-file setup")]
#[path = "support/neo_episode.rs"]
mod fixtures;
use fixtures::*;
#[path = "support/neo_former.rs"]
mod former;
use former::former_ownership;

const KINDS: [&str; 4] = [
    "native-capture-pending-",
    "native-episode-pending-",
    "native-embedding-pending-",
    "native-hook-state-",
];
const SESSION: &str = "stable-session";

/// The same bytes under the same path, in new files and directories.
fn renewed(dir: &Path) {
    fn all_of(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap().flatten() {
            let target = to.join(entry.file_name());
            if entry.path().is_dir() {
                all_of(&entry.path(), &target);
            } else {
                fs::copy(entry.path(), target).unwrap();
            }
        }
    }
    let aside = dir.with_extension("aside");
    fs::rename(dir, &aside).unwrap();
    all_of(&aside, dir);
    fs::remove_dir_all(&aside).unwrap();
}
fn native_files(directory: &Path) -> Vec<(String, &'static str)> {
    let mut found: Vec<_> = fs::read_dir(directory)
        .unwrap()
        .filter_map(|entry| {
            let name = entry.unwrap().file_name().into_string().unwrap();
            let kind = KINDS.into_iter().find(|kind| name.starts_with(kind))?;
            Some((name, kind))
        })
        .collect();
    found.sort();
    found
}
/// What `directory` looks like if a version without IDs had written it for these paths.
fn as_before(f: &Fixture, workspace: &str, neo: &str) {
    for (name, kind) in native_files(&f.directory) {
        let path = f.directory.join(&name);
        let mut value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let (ownership, digest) = former_ownership(&value["ownership"], workspace, neo);
        value["ownership"] = ownership;
        fs::remove_file(&path).unwrap();
        fs::write(
            f.directory.join(format!("{kind}{digest}.json")),
            value.to_string(),
        )
        .unwrap();
    }
    fs::remove_file(id_file(f)).unwrap();
}
fn as_before_here(f: &Fixture) {
    let here = f.root.path().to_str().unwrap();
    as_before(f, here, here);
}
fn id_file(f: &Fixture) -> PathBuf {
    f.root.path().join("root-id.json")
}
fn mark(f: &Fixture) -> Value {
    serde_json::from_slice(&fs::read(id_file(f)).unwrap()).unwrap()
}
fn reopened(f: &Fixture) -> EpisodeStore {
    let mood = Arc::new(EmotionalPool::new(f.host.clone(), json!({})));
    EpisodeStore::open(f.root.path(), f.host.clone(), f.policy.clone(), mood).unwrap()
}
fn sessions(f: &Fixture) -> SessionStore {
    SessionStore::open(f.root.path(), f.host.clone()).unwrap()
}
fn count_of(f: &Fixture, session: &str) -> Result<f64, EngineError> {
    let session = JsString::from(session);
    sessions(f)
        .read(&f.turn.principal, &f.turn.agent, &session, &Cancel::never())
        .map(|watermark| watermark.count)
}
/// The conversation of the fixture, and two messages more.
fn next(f: &Fixture) -> TurnRecord {
    let mut value = serde_json::to_value(&f.turn).unwrap();
    value["runId"] = json!("run-two");
    let said = value["messages"].as_array_mut().unwrap();
    said.push(json!({"role":"user","content":"Please remember the blue door"}));
    said.push(json!({"role":"assistant","content":"The blue door is noted"}));
    serde_json::from_value(value).unwrap()
}
fn goes_on(f: &Fixture) {
    assert_eq!(count_of(f, SESSION).unwrap(), 5.);
    let store = reopened(f);
    store
        .process(&next(f), &f.context, &Cancel::never())
        .unwrap();
    assert_eq!(rows(&f.directory, "turn-journal.jsonl").len(), 7);
    assert_eq!(count_of(f, SESSION).unwrap(), 7.);
    let checkpoints: Vec<_> = native_files(&f.directory)
        .into_iter()
        .filter(|(_, kind)| *kind == "native-hook-state-")
        .collect();
    assert_eq!(checkpoints.len(), 1, "{checkpoints:?}");
}
fn refusal(error: &EngineError) -> &str {
    match error {
        EngineError::NotAvailable { reason } => reason,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_copy_of_the_root_goes_on_where_it_stopped() {
    let f = setup();
    f.journal
        .process(&f.turn, &f.context, &Cancel::never())
        .unwrap();
    let before = mark(&f);
    renewed(f.root.path());
    goes_on(&f);
    assert_eq!(mark(&f), before);
}

#[test]
fn files_from_before_the_id_are_taken_over_in_the_same_place() {
    let f = setup();
    f.journal
        .process(&f.turn, &f.context, &Cancel::never())
        .unwrap();
    as_before_here(&f);
    let names = native_files(&f.directory);
    renewed(f.root.path());
    goes_on(&f);
    let now = native_files(&f.directory);
    assert!(names.iter().all(|name| !now.contains(name)), "{now:?}");
    assert_eq!(mark(&f)["adopting"], false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(id_file(&f)).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn files_from_before_the_id_are_taken_over_only_with_the_id() {
    let f = setup();
    f.journal
        .process(&f.turn, &f.context, &Cancel::never())
        .unwrap();
    // One that comes later, for example with a single directory out of an old backup.
    let (name, _) = native_files(&f.directory)
        .into_iter()
        .find(|(_, kind)| *kind == "native-hook-state-")
        .unwrap();
    let mut late: Value =
        serde_json::from_slice(&fs::read(f.directory.join(&name)).unwrap()).unwrap();
    let (ownership, digest) = former_ownership(&late["ownership"], "/old/work", "/old/neo");
    late["ownership"] = ownership;
    late["agentEnd"]["sessionWatermarks"][format!("s:{SESSION}")]["count"] = json!(99);
    let path = f.directory.join(format!("native-hook-state-{digest}.json"));
    fs::write(&path, late.to_string()).unwrap();
    assert_eq!(count_of(&f, SESSION).unwrap(), 5.);
    reopened(&f)
        .process(&next(&f), &f.context, &Cancel::never())
        .unwrap();
    assert_eq!(count_of(&f, SESSION).unwrap(), 7.);
    assert_eq!(fs::read_to_string(&path).unwrap(), late.to_string());
}

#[test]
fn a_takeover_that_was_cut_off_is_finished_under_the_same_id() {
    let f = setup();
    f.journal
        .process(&f.turn, &f.context, &Cancel::never())
        .unwrap();
    let id = mark(&f)["id"].clone();
    // The new checkpoint is written, the old one still there, and the other files not begun.
    let (name, _) = native_files(&f.directory)
        .into_iter()
        .find(|(_, kind)| *kind == "native-hook-state-")
        .unwrap();
    let written = fs::read(f.directory.join(&name)).unwrap();
    as_before_here(&f);
    fs::write(f.directory.join(&name), written).unwrap();
    let begun = json!({"version":1,"id":id,"adopting":true});
    fs::write(id_file(&f), begun.to_string()).unwrap();
    goes_on(&f);
    assert_eq!(mark(&f), json!({"version":1,"id":id,"adopting":false}));
}

/// The directory of the workspace key was used from two paths, and each has its own files.
#[test]
fn of_several_earlier_checkpoints_each_session_has_its_furthest_state() {
    let f = setup();
    let key = JsString::from("one");
    sessions(&f)
        .apply(
            &f.turn.principal,
            &f.turn.agent,
            &key,
            Change::Advance {
                baseline: 0,
                to: 12,
            },
            &Cancel::never(),
        )
        .unwrap();
    let (name, _) = native_files(&f.directory).remove(0);
    let path = f.directory.join(name);
    let value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    fs::remove_file(&path).unwrap();
    fs::remove_file(id_file(&f)).unwrap();
    let mark = |count: u64| json!({"count":count,"failures":0,"at":"2026-11-08T12:00:00.000Z"});
    let states = [
        (
            "/a",
            json!({"sessionWatermarks":{"s:one":mark(12),"s:two":mark(3)},
                "lastProcessedMessageCount":12,"postProcessingFailures":0,
                "episodeSessions":{"s:one":{"openEpisode":null,"episodedTurnIds":["a","b"]}}}),
        ),
        (
            "/b",
            json!({"sessionWatermarks":{"s:one":mark(7),"s:two":mark(9)},
                "lastProcessedMessageCount":9,"postProcessingFailures":0,
                "episodeSessions":{"s:one":{"openEpisode":null,"episodedTurnIds":["b","c"]},
                    "s:two":{"openEpisode":null,"episodedTurnIds":["d"]}}}),
        ),
    ];
    for (at, state) in states {
        let (ownership, digest) = former_ownership(&value["ownership"], at, at);
        let file = f.directory.join(format!("native-hook-state-{digest}.json"));
        fs::write(
            file,
            json!({"ownership":ownership,"agentEnd":state}).to_string(),
        )
        .unwrap();
    }
    assert_eq!(count_of(&f, "one").unwrap(), 12.);
    assert_eq!(count_of(&f, "two").unwrap(), 9.);
    let files = native_files(&f.directory);
    assert_eq!(files.len(), 1, "{files:?}");
    let state: Value =
        serde_json::from_slice(&fs::read(f.directory.join(&files[0].0)).unwrap()).unwrap();
    let mut told: Vec<_> = state["agentEnd"]["episodeSessions"]["s:one"]["episodedTurnIds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_str().unwrap())
        .collect();
    told.sort_unstable();
    assert_eq!(told, ["a", "b", "c"]);
    assert_eq!(
        state["agentEnd"]["episodeSessions"]["s:two"]["episodedTurnIds"],
        json!(["d"])
    );
}

fn journal(f: &Fixture, policy: &Arc<Policy>) -> CaptureJournal {
    CaptureJournal::open(f.root.path(), f.host.clone(), policy.clone()).unwrap()
}
/// The capture plan of a turn whose publication was cut off after its first row.
fn cut_off(f: &Fixture, turn: &TurnRecord) -> Value {
    let policy = Arc::new(Policy {
        allowed: AtomicBool::new(true),
        stop_after_first: AtomicBool::new(true),
        journal: f.directory.join("turn-journal.jsonl"),
    });
    let context = RequestContext::build(&turn.principal, &turn.agent, f.host.as_ref()).unwrap();
    assert!(journal(f, &policy)
        .record(turn, &context, &Cancel::never())
        .is_err());
    let path = native_file(&f.directory, "native-capture-pending-");
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
fn an_open_plan_is_finished_in_the_copy_and_writes_nothing_twice() {
    let f = setup();
    cut_off(&f, &f.turn);
    assert_eq!(rows(&f.directory, "turn-journal.jsonl").len(), 1);
    renewed(f.root.path());
    let journal = journal(&f, &f.policy);
    let recover = || journal.recover(&f.turn.principal, &f.turn.agent, &Cancel::never());
    assert!(recover().unwrap() > 0);
    assert_eq!(rows(&f.directory, "turn-journal.jsonl").len(), 5);
    assert_eq!(recover().unwrap(), 0);
}

#[test]
fn every_open_plan_of_several_earlier_ones_is_finished() {
    let f = setup();
    let first = cut_off(&f, &f.turn);
    fs::remove_dir_all(&f.directory).unwrap();
    let mut other = serde_json::to_value(&f.turn).unwrap();
    other["runId"] = json!("run-two");
    other["sessionKey"] = json!("other-session");
    other["messages"] = json!([{"role":"user","content":"Please remember the blue door"}]);
    let second = cut_off(&f, &serde_json::from_value(other).unwrap());
    fs::remove_dir_all(&f.directory).unwrap();
    fs::create_dir_all(&f.directory).unwrap();
    fs::remove_file(id_file(&f)).unwrap();
    for (at, mut plan) in [("/a", first), ("/b", second)] {
        let (ownership, digest) = former_ownership(&plan["ownership"], at, at);
        plan["ownership"] = ownership;
        let file = format!("native-capture-pending-{digest}.json");
        fs::write(f.directory.join(file), plan.to_string()).unwrap();
    }
    let journal = journal(&f, &f.policy);
    let recover = || journal.recover(&f.turn.principal, &f.turn.agent, &Cancel::never());
    // The first call of all gives the root its ID and finds a plan in its place.
    assert!(recover().unwrap() > 0);
    let said: Vec<_> = rows(&f.directory, "turn-journal.jsonl")
        .iter()
        .map(|row| row["content"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(said.len(), 6, "{said:?}");
    assert!(said.iter().any(|text| text.contains("blue door")));
    assert!(said.iter().any(|text| text.contains("Architecture")));
    assert!(!f.directory.join(".native-waiting-plans").exists());
    assert_eq!(recover().unwrap(), 0);
}

#[test]
fn an_open_episode_is_finished_in_the_copy_once() {
    let f = setup();
    f.policy.stop_after_first.store(true, Ordering::SeqCst);
    assert!(f
        .journal
        .process(&f.turn, &f.context, &Cancel::never())
        .is_err());
    f.policy.stop_after_first.store(false, Ordering::SeqCst);
    f.policy.allowed.store(true, Ordering::SeqCst);
    for before in [false, true] {
        if before {
            as_before_here(&f);
        }
        renewed(f.root.path());
    }
    reopened(&f)
        .process(&f.turn, &f.context, &Cancel::never())
        .unwrap();
    assert_eq!(rows(&f.directory, "episodes.jsonl").len(), 1);
    assert_eq!(count_of(&f, SESSION).unwrap(), 5.);
}

#[test]
fn a_root_that_lost_its_id_is_refused_and_gets_no_new_one() {
    let f = setup();
    f.journal
        .process(&f.turn, &f.context, &Cancel::never())
        .unwrap();
    let id = fs::read(id_file(&f)).unwrap();
    let files = native_files(&f.directory);
    let journal = rows(&f.directory, "turn-journal.jsonl");
    let refused = |reason: &str| {
        let error = reopened(&f)
            .process(&next(&f), &f.context, &Cancel::never())
            .unwrap_err();
        assert_eq!(refusal(&error), reason);
        assert_eq!(refusal(&count_of(&f, SESSION).unwrap_err()), reason);
        assert_eq!(native_files(&f.directory), files);
        assert_eq!(rows(&f.directory, "turn-journal.jsonl"), journal);
    };
    fs::remove_file(id_file(&f)).unwrap();
    refused("root-id-missing");
    assert!(!id_file(&f).exists());
    for damaged in [
        "",
        "{",
        r#"{"version":2}"#,
        r#"{"version":1,"id":"00000000-0000-0000-0000-000000000000","adopting":false}"#,
    ] {
        fs::write(id_file(&f), damaged).unwrap();
        refused("root-id-damaged");
        assert_eq!(fs::read_to_string(id_file(&f)).unwrap(), damaged);
    }
    #[cfg(unix)]
    {
        let elsewhere = f.root.path().join("elsewhere.json");
        fs::write(&elsewhere, &id).unwrap();
        fs::remove_file(id_file(&f)).unwrap();
        std::os::unix::fs::symlink(&elsewhere, id_file(&f)).unwrap();
        refused("root-id-damaged");
    }
    fs::remove_file(id_file(&f)).unwrap();
    fs::write(id_file(&f), id).unwrap();
    goes_on(&f);
}

/// Starting at zero beside a checkpoint that cannot be read would not be noticed.
#[test]
fn an_earlier_checkpoint_that_cannot_be_read_is_not_begun_anew() {
    let f = setup();
    f.journal
        .process(&f.turn, &f.context, &Cancel::never())
        .unwrap();
    as_before_here(&f);
    let checkpoint = native_file(&f.directory, "native-hook-state-");
    fs::write(&checkpoint, "{").unwrap();
    assert!(matches!(
        count_of(&f, SESSION),
        Err(EngineError::Store(StoreError::Corrupt))
    ));
    assert_eq!(fs::read_to_string(&checkpoint).unwrap(), "{");
}

/// Merges, inserts, duplicates, interferences and confirmed conflicts are not connected yet. A
/// receipt of one from before is not taken over, and it is in nobody's way.
#[test]
fn an_open_receipt_from_before_keeps_nobody_waiting() {
    let f = setup();
    f.journal
        .process(&f.turn, &f.context, &Cancel::never())
        .unwrap();
    as_before_here(&f);
    let kinds = [
        "durable-merge",
        "normal-store",
        "normal-duplicate",
        "interference",
        "conflict-application",
    ];
    let receipt =
        json!({"version":1,"proof":{"version":1,"agentId":"alpha"},"stage":0,"complete":false});
    let name = |kind: &str| format!("native-{kind}-{}.json", "0".repeat(64));
    for kind in kinds {
        fs::write(f.directory.join(name(kind)), receipt.to_string()).unwrap();
    }
    goes_on(&f);
    for kind in kinds {
        assert!(f.directory.join(name(kind)).exists());
        // One that names the ID is work of this store and does keep the others waiting.
        let mut own = receipt.clone();
        own["proof"]["neoRootId"] = mark(&f)["id"].clone();
        fs::write(f.directory.join(name(kind)), own.to_string()).unwrap();
        assert!(reopened(&f)
            .process(&next(&f), &f.context, &Cancel::never())
            .is_err());
        fs::remove_file(f.directory.join(name(kind))).unwrap();
    }
}

/// Three conversations, each with a person's session of its own.
fn conversation(f: &Fixture, name: &str) -> TurnRecord {
    let mut value = serde_json::to_value(&f.turn).unwrap();
    value["runId"] = json!(format!("run-{name}"));
    value["sessionKey"] = json!(format!("session-{name}"));
    value["messages"] = json!([
        {"role":"user","content":format!("Architecture decision about the {name} gate chosen")},
        {"role":"assistant","content":format!("I will plan the {name} gate implementation")}
    ]);
    serde_json::from_value(value).unwrap()
}
/// The turns that the latest revision of each episode tells.
fn told(f: &Fixture) -> Vec<String> {
    let mut latest = std::collections::BTreeMap::new();
    for row in rows(&f.directory, "episodes.jsonl") {
        let turns = row["memoryIds"].as_array().unwrap().clone();
        latest.insert(row["id"].as_str().unwrap().to_owned(), turns);
    }
    let mut told: Vec<_> = latest
        .into_values()
        .flatten()
        .map(|id| id.as_str().unwrap().to_owned())
        .collect();
    told.sort();
    told
}
/// Each host turn is sent once. If the plan of its episode is given up, nobody tells it any more.
#[test]
fn no_message_falls_out_of_an_episode_when_several_open_plans_meet() {
    let f = setup();
    let cut_off = |turn: &TurnRecord| -> Value {
        let episodes = f.directory.join("episodes.jsonl");
        let before = fs::read(&episodes).ok();
        // The policy stops the publication as soon as the journal has a row.
        fs::remove_file(&episodes).ok();
        f.policy.stop_after_first.store(true, Ordering::SeqCst);
        let cut = reopened(&f).process(turn, &f.context, &Cancel::never());
        assert!(cut.is_err());
        f.policy.stop_after_first.store(false, Ordering::SeqCst);
        f.policy.allowed.store(true, Ordering::SeqCst);
        match before {
            Some(before) => fs::write(&episodes, before).unwrap(),
            None => fs::remove_file(&episodes).unwrap(),
        }
        let path = native_file(&f.directory, "native-episode-pending-");
        let plan = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        fs::remove_file(path).unwrap();
        plan
    };
    // One plan from the time without any checkpoint, one that fits the checkpoint, and one
    // whose turns are told already.
    let first = cut_off(&conversation(&f, "north"));
    let done = cut_off(&conversation(&f, "south"));
    reopened(&f)
        .process(&conversation(&f, "south"), &f.context, &Cancel::never())
        .unwrap();
    let last = cut_off(&conversation(&f, "west"));
    as_before(&f, "/c", "/c");
    for (at, mut plan) in [("/a", first), ("/b", done), ("/c", last)] {
        let (ownership, digest) = former_ownership(&plan["ownership"], at, at);
        plan["ownership"] = ownership;
        let file = f
            .directory
            .join(format!("native-episode-pending-{digest}.json"));
        fs::write(file, plan.to_string()).unwrap();
    }
    reopened(&f)
        .process(&conversation(&f, "east"), &f.context, &Cancel::never())
        .unwrap();
    let mut said: Vec<_> = rows(&f.directory, "turn-journal.jsonl")
        .iter()
        .map(|row| row["id"].as_str().unwrap().to_owned())
        .collect();
    said.sort();
    assert_eq!(said.len(), 8);
    assert_eq!(told(&f), said, "each message in one episode");
    for name in ["north", "south", "west", "east"] {
        assert_eq!(
            count_of(&f, &format!("session-{name}")).unwrap(),
            2.,
            "{name}"
        );
    }
    assert!(!f.directory.join(".native-waiting-plans").exists());
}
