//! Capture, recovery and reads with `control/workspace-keys.json` (Z1): what a file that cannot
//! be used holds back and what comes back with its repair, and what a move with a fixed key does
//! to the state beside the cards.
#![allow(clippy::panic, reason = "isolated fixture errors are fatal")]

use super::*;
use std::collections::BTreeSet;

fn key_file(root: &Path) -> PathBuf {
    root.join("db/control/workspace-keys.json")
}

fn key_of(directory: &Path) -> String {
    format!("workspace-dir:v1:{}", directory.display())
}

/// Write the file; `(agent, key, the agents it is shared with)`.
fn write_keys(root: &Path, entries: &[(&str, &str, &[&str])]) {
    let agents: Vec<_> = entries
        .iter()
        .map(|(agent, key, shared)| {
            json!({"agentId":agent, "workspaceKey":key, "source":"import",
                "recordedAt":1_768_305_600_000_i64, "sharedWith":shared})
        })
        .collect();
    crate::store::state_file::StateFile::store(
        &key_file(root),
        &json!({"schemaVersion":1, "agents":agents}),
    )
    .unwrap();
}

/// The file as an interrupted edit by hand leaves it.
fn damage_keys(root: &Path) {
    write_keys(root, &[]);
    fs::write(key_file(root), b"{\"schemaVersion\":1,").unwrap();
}

fn open(host: Arc<FakeHost>, root: &Path) -> ProcessEngine {
    let engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
    engine_capture::ProcessCapture::open(&engine, &root.join("db")).unwrap();
    recovery_settled(&engine);
    engine
}

/// The rows of every journal of `root`'s Neo store, by workspace folder and file.
fn journal_rows(root: &Path) -> Vec<(String, String, Vec<Value>)> {
    let mut found = Vec::new();
    for workspace in fs::read_dir(root.join("db/_neo/workspaces"))
        .into_iter()
        .flatten()
        .flatten()
    {
        for file in fs::read_dir(workspace.path()).unwrap().flatten() {
            let name = file.file_name().into_string().unwrap();
            if name.ends_with(".jsonl") {
                let rows = fs::read_to_string(file.path())
                    .unwrap()
                    .lines()
                    .map(|line| serde_json::from_str(line).unwrap())
                    .collect();
                let folder = workspace.file_name().into_string().unwrap();
                found.push((folder, name, rows));
            }
        }
    }
    found.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    found
}

pub(super) fn turn_ids(root: &Path) -> Vec<String> {
    journal_rows(root)
        .into_iter()
        .filter(|(_, name, _)| name == "turn-journal.jsonl")
        .flat_map(|(_, _, rows)| rows)
        .map(|row| row["id"].as_str().unwrap().to_owned())
        .collect()
}

/// The turns every episode is made of, episode by episode. An open episode that goes on has a row
/// for each time it grew; the last one counts.
pub(super) fn episode_turns(root: &Path) -> Vec<String> {
    let rows = journal_rows(root)
        .into_iter()
        .filter(|(_, name, _)| name == "episodes.jsonl")
        .flat_map(|(_, _, rows)| rows);
    let last: BTreeMap<_, _> = rows
        .map(|row| {
            let turns = row["memoryIds"].as_array().unwrap().clone();
            (row["id"].as_str().unwrap().to_owned(), turns)
        })
        .collect();
    last.into_values()
        .flatten()
        .map(|id| id.as_str().unwrap().to_owned())
        .collect()
}

fn unique(ids: &[String]) -> usize {
    ids.iter().collect::<BTreeSet<_>>().len()
}

/// Eight starts with a damaged file, three more than the attempt bound: the work of before the
/// damage stays, costs no attempt, and is stored exactly once after the repair.
#[test]
fn retained_work_outlasts_a_damaged_key_file_and_is_stored_once_after_its_repair() {
    for phase in ["admitted", "admitted-user", "first-row", "neo-plan"] {
        let neo = matches!(phase, "neo-plan" | "admitted-user");
        let scratch = killed(phase);
        let root = scratch.path().to_path_buf();
        let host = || if neo { neo_host(&root) } else { host(&root) };
        let crashed = || {
            if neo {
                user_turn(&root, "owner-a", "run-crash")
            } else {
                turn("agent", "run-crash")
            }
        };
        let kept = (
            admissions_with_content(&root),
            neo_plans_with_content(&root),
        );
        assert!(kept.0 + kept.1 > 0, "{phase}");
        assert_eq!(waiting(&root), kept, "{phase}");
        damage_keys(&root);
        for round in 0..8 {
            let engine = open(host(), &root);
            assert!(engine.status().ready, "{phase} {round}");
            assert_eq!(
                capture_state(&engine),
                Some((
                    "capture-recovery-deferred".into(),
                    engine_capture::Served::Deferred
                )),
                "{phase} {round}"
            );
            // A turn that would join the recovery of its owner's work is refused itself.
            let refused = capture(&engine, crashed());
            assert_eq!(
                refused,
                json!({"stored":0,"skipped":1,"reason":"workspace-keys-unusable"}),
                "{phase} {round}"
            );
            engine.close(None).unwrap();
            assert_eq!(
                (
                    admissions_with_content(&root),
                    neo_plans_with_content(&root)
                ),
                kept,
                "{phase} {round}"
            );
        }
        for path in admission_files(&root) {
            let Ok(record) = serde_json::from_slice::<Value>(&fs::read(&path).unwrap()) else {
                continue;
            };
            assert!(record["record"]["recoveryAttempts"].is_null(), "{phase}");
        }

        // Repaired: the entry is the agent's own directory. The other agent is known to the
        // file, so the Neo recovery meets the question about it, too.
        let (own, other) = (
            key_of(&root.join("workspace-agent")),
            key_of(&root.join("workspace-other")),
        );
        write_keys(&root, &[("agent", &own, &[]), ("other", &other, &[])]);
        let engine = open(host(), &root);
        assert_eq!(capture_state(&engine), None, "{phase}");
        assert_eq!(admissions_with_content(&root), 0, "{phase}");
        assert_eq!(neo_plans_with_content(&root), 0, "{phase}");
        let stored = rows(&root, "agent");
        assert_eq!(stored.len(), 2, "{phase}");
        assert_eq!(
            capture(&engine, crashed())["reason"],
            "duplicate-turn",
            "{phase}"
        );
        assert_eq!(rows(&root, "agent").len(), 2, "{phase}");
        if neo {
            let ids = turn_ids(&root);
            assert_eq!((ids.len(), unique(&ids)), (2, 2), "{phase}: {ids:?}");
        }
        engine.close(None).unwrap();
    }
}

/// What the operator's command counts as unfinished work of the agent; it reads the files alone.
fn waiting(root: &Path) -> (usize, usize) {
    let of = |(found, unreadable): (Vec<(String, String)>, u64)| {
        assert_eq!(unreadable, 0);
        assert!(found.iter().all(|(agent, _)| agent == "agent"), "{found:?}");
        found.len()
    };
    let base = root.join("db");
    (
        of(crate::capture::retained_work(&base).unwrap()),
        of(crate::neo::capture_journal::pending_work(&base.join("_neo")).unwrap()),
    )
}

/// `plur1bus memory workspace-key` does not give an agent another key while a capture of it
/// waits: the capture is bound to the old one. Once it is finished, the command goes through.
#[test]
fn a_waiting_capture_keeps_its_agent_from_getting_another_key() {
    use crate::workspace_key::{run, Action, Request};
    for phase in ["first-row", "neo-plan"] {
        let scratch = killed(phase);
        let root = scratch.path();
        fs::write(
            root.join("config.json"),
            json!({"schemaVersion":1, "engine":{"baseDbPathOverride":root.join("db")},
                "agents":{"agent":{}}})
            .to_string(),
        )
        .unwrap();
        if phase == "neo-plan" {
            // The plan alone holds the command back, too.
            fs::remove_dir_all(root.join("db/_capture-admissions")).unwrap();
            assert_eq!(waiting(root), (0, 1));
        }
        // The key is the directory of before; without it the agent has that of the home.
        let old = key_of(&root.join("workspace-agent"));
        write_keys(root, &[("agent", &old, &[])]);
        let clear = || {
            run(&Request {
                home: root.to_owned(),
                action: Action::Clear {
                    agent: "agent".into(),
                },
                apply: None,
                paths: false,
            })
        };
        let refused = clear().unwrap_err();
        assert_eq!(refused.reason, "captures-pending", "{phase}");
        assert!(refused.message.contains("agent ("), "{}", refused.message);

        let host = if phase == "neo-plan" {
            neo_host(root)
        } else {
            host(root)
        };
        open(host, root).close(None).unwrap();
        assert_eq!(waiting(root), (0, 0), "{phase}");
        assert_eq!(clear().unwrap().value["changes"], true, "{phase}");
    }
}

/// After a restore the command may come before the first start. Plans from before the root had an
/// ID count, and so do those that wait for their place behind another one.
#[test]
fn plans_that_wait_after_a_restore_keep_their_agent_from_getting_another_key() {
    use crate::workspace_key::{run, Action, Request};
    let scratch = killed("neo-plan");
    let root = scratch.path();
    fs::write(
        root.join("config.json"),
        json!({"schemaVersion":1, "engine":{"baseDbPathOverride":root.join("db")},
            "agents":{"agent":{}}})
        .to_string(),
    )
    .unwrap();
    fs::remove_dir_all(root.join("db/_capture-admissions")).unwrap();
    let old = key_of(&root.join("workspace-agent"));
    write_keys(root, &[("agent", &old, &[])]);
    let refused = || {
        let request = Request {
            home: root.to_owned(),
            action: Action::Clear {
                agent: "agent".into(),
            },
            apply: None,
            paths: false,
        };
        run(&request).unwrap_err().reason
    };
    let plan = neo_plan_files(root)
        .into_iter()
        .find(|path| path.to_str().unwrap().contains("native-capture-pending-"))
        .unwrap();
    let directory = plan.parent().unwrap().to_owned();
    let mut value: Value = serde_json::from_slice(&fs::read(&plan).unwrap()).unwrap();
    fs::remove_file(&plan).unwrap();
    assert_eq!(waiting(root), (0, 0));

    // Not taken over yet: the owner is named by the directories, and the ID of the root is not
    // there.
    fs::remove_file(root.join("db/_neo/root-id.json")).unwrap();
    let mut ownership = value["ownership"].clone();
    ownership.as_object_mut().unwrap().remove("neoRootId");
    ownership["version"] = json!(1);
    for (key, at) in [
        ("workspaceDirectory", "/before/workspace"),
        ("neoRoot", "/before/neo"),
        ("workspaceFileIdentity", "1:2"),
        ("neoRootFileIdentity", "1:3"),
    ] {
        ownership[key] = json!(at);
    }
    value["ownership"] = ownership;
    let earlier = directory.join(format!("native-capture-pending-{}.json", "a".repeat(64)));
    fs::write(&earlier, value.to_string()).unwrap();
    assert_eq!(waiting(root), (0, 1));
    assert_eq!(refused(), "captures-pending");
    fs::remove_file(earlier).unwrap();

    // Taken over, and behind another plan.
    let episode = json!({"ownership":value["ownership"],
        "plan":{"caller":value["caller"], "session":"fixture", "content":USER}});
    let queue = directory.join(".native-waiting-plans");
    fs::create_dir(&queue).unwrap();
    let name = |ending: &str| format!("{}.{}{ending}", "a".repeat(64), "b".repeat(64));
    for (ending, value) in [(".json", &value), (".episode.json", &episode)] {
        let file = queue.join(name(ending));
        fs::write(&file, value.to_string()).unwrap();
        assert_eq!(waiting(root), (0, 1), "{ending}");
        assert_eq!(refused(), "captures-pending", "{ending}");
        fs::remove_file(file).unwrap();
    }
    assert_eq!(waiting(root), (0, 0));
}

/// No restart is needed: after the repair the owner's next turn finishes what waited.
#[test]
fn the_owners_next_turn_after_the_repair_finishes_what_waited() {
    let scratch = killed("admitted-user");
    let root = scratch.path();
    damage_keys(root);
    let engine = open(neo_host(root), root);
    assert_eq!(admissions_with_content(root), 1);
    let own = key_of(&root.join("workspace-agent"));
    write_keys(root, &[("agent", &own, &[])]);
    let next = capture(&engine, user_turn(root, "owner-a", "run-next"));
    assert_eq!(next["stored"], 2, "{next}");
    assert_eq!(admissions_with_content(root), 0);
    assert_eq!(rows(root, "agent").len(), 4);
    assert_eq!(capture_state(&engine), None);
}

/// The recovery of a Neo plan asks the host about its own agent only, once and before it holds
/// a lease. What the key file needs to know of the other agents is settled at that point, so the
/// plan is finished by the first attempt even if no request came before it.
#[test]
fn a_plan_is_the_first_work_of_a_process_that_finds_a_fixed_key() {
    let scratch = killed("neo-plan");
    let root = scratch.path();
    fs::remove_dir_all(root.join("db/_capture-admissions")).unwrap();
    assert_eq!(neo_plans_with_content(root), 1);
    let own = key_of(&root.join("workspace-agent"));
    let other = key_of(&root.join("workspace-other"));
    write_keys(root, &[("agent", &own, &[]), ("other", &other, &[])]);
    let engine = open(neo_host(root), root);
    assert_eq!(capture_state(&engine), None);
    assert_eq!(neo_plans_with_content(root), 0);
    assert_eq!(turn_ids(root).len(), 2);
}

/// Nor does work that waits go on under the directory when the file is taken away. It is there
/// again, and so is the work.
#[test]
fn a_file_taken_away_holds_retained_work_and_new_turns_until_it_is_back() {
    let scratch = killed("admitted-user");
    let root = scratch.path();
    damage_keys(root);
    let engine = open(neo_host(root), root);
    fs::remove_file(key_file(root)).unwrap();
    let turn = || user_turn(root, "owner-a", "run-next");
    for _ in 0..7 {
        assert_eq!(
            capture(&engine, turn()),
            json!({"stored":0,"skipped":1,"reason":"workspace-keys-unusable"})
        );
        assert_eq!(admissions_with_content(root), 1);
    }
    assert!(rows(root, "agent").is_empty());
    write_keys(
        root,
        &[("agent", &key_of(&root.join("workspace-agent")), &[])],
    );
    assert_eq!(capture(&engine, turn())["stored"], 2);
    assert_eq!(admissions_with_content(root), 0);
    assert_eq!(rows(root, "agent").len(), 4);
}

/// A new turn is not taken while the file cannot be used. Nothing of it is kept, the caller is
/// told so by name, and the same turn is stored once when it comes again after the repair, in
/// the same process.
#[test]
fn a_new_turn_is_refused_by_name_and_stored_when_it_comes_again() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let engine = open(neo_host(root), root);
    damage_keys(root);
    for new in [
        turn("agent", "run-new"),
        user_turn(root, "owner-a", "run-user"),
        turn("other", "run-other"),
    ] {
        assert_eq!(
            capture(&engine, new),
            json!({"stored":0,"skipped":1,"reason":"workspace-keys-unusable"})
        );
    }
    assert!(admission_files(root).is_empty());
    assert!(journal_rows(root).is_empty());
    assert!(rows(root, "agent").is_empty());

    write_keys(root, &[]);
    let again = || user_turn(root, "owner-a", "run-user");
    assert_eq!(capture(&engine, again())["stored"], 2);
    assert_eq!(capture(&engine, again())["reason"], "duplicate-turn");
    assert_eq!(rows(root, "agent").len(), 2);
}

/// Reads and memory operations name the reason, and nothing in it tells a path or an agent.
#[test]
fn reads_and_memory_operations_say_why_they_refuse() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let engine = open(neo_host(root), root);
    // The file is written by hand here.
    engine.keys.as_ref().unwrap().hold(true);
    let user = serde_json::to_value(user_turn(root, "owner-a", "run-1")).unwrap();
    assert_eq!(
        capture(&engine, serde_json::from_value(user.clone()).unwrap())["stored"],
        2
    );
    let id = rows(root, "agent")[0].id.clone();
    let calls = |principal: &Value| {
        let origin = json!({"origin":"user","background":false});
        let memory = json!({"p":principal, "a":origin, "id":id, "q":{"since":0}});
        let recall = |warm: bool| {
            json!({"query":{"query":"Which labels does the archive test project use?",
                "principal":principal, "agent":origin, "warmOnly":warm},
                "options":{"reranker":"off"}})
        };
        [
            ("engine.recall", recall(false)),
            ("engine.recall", recall(true)),
            ("engine.memory.list", memory.clone()),
            ("engine.memory.show", memory.clone()),
            ("engine.memory.state", memory.clone()),
            ("engine.memory.forget", memory),
        ]
    };
    let check = |principal: &Value, reason: &str| {
        for (method, params) in calls(principal) {
            let error = methods::dispatch(&engine, method, &params, &Cancel::never()).unwrap_err();
            assert_eq!(
                (error.error, error.reason),
                ("E_NOT_AVAILABLE", reason),
                "{method}"
            );
            assert!(!error.message.contains(['/', '\\']), "{}", error.message);
            assert!(!error.message.contains("workspace-"), "{}", error.message);
        }
    };
    damage_keys(root);
    check(&user["principal"], "workspace-keys-unusable");
    check(&principal("agent"), "workspace-keys-unusable");
    let taken = key_of(&root.join("workspace-other"));
    write_keys(
        root,
        &[("agent", &taken, &[]), ("other", "workspace:v1:x", &[])],
    );
    check(&user["principal"], "workspace-key-conflict");

    // A job is not granted either.
    let mut cron = user["principal"].clone();
    cron["workspace"] = json!(key_of(&root.join("workspace-agent")));
    let grant = crate::jobs::authority::JobAuthority::from_host(
        engine.operations.host(),
        JobName::ConsolidateDaily,
        &"agent".parse().unwrap(),
        serde_json::from_value(cron).unwrap(),
        serde_json::from_value(json!({"origin":"cron","background":true})).unwrap(),
        crate::context::RouteVocabulary::shared(),
    );
    assert!(matches!(grant, Err(EngineError::NotAvailable { reason })
        if reason == "workspace-key-conflict"));

    write_keys(root, &[]);
    for (method, params) in calls(&user["principal"]) {
        methods::dispatch(&engine, method, &params, &Cancel::never())
            .unwrap_or_else(|error| panic!("{method}: {}", error.reason));
    }
}

/// The host after a move: the agent works in `workspace-new` and keeps the key of
/// `workspace-agent`, which is still there.
fn move_agent(root: &Path) -> Arc<FakeHost> {
    let moved = root.join("workspace-new");
    fs::create_dir_all(&moved).unwrap();
    write_keys(
        root,
        &[("agent", &key_of(&root.join("workspace-agent")), &[])],
    );
    let host = neo_host(root);
    host.set_workspace(&"agent".parse().unwrap(), moved);
    host
}

/// `turn` as the Core sends it after the move: with the key of the new directory.
fn from_new_directory(root: &Path, turn: TurnRecord) -> TurnRecord {
    let mut value = serde_json::to_value(turn).unwrap();
    value["principal"]["workspace"] = json!(key_of(&root.join("workspace-new")));
    serde_json::from_value(value).unwrap()
}

fn listing(directory: &Path, prefix: &str) -> Vec<(String, Vec<u8>)> {
    let mut found: Vec<_> = fs::read_dir(directory)
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(prefix))
        .map(|entry| {
            (
                entry.file_name().into_string().unwrap(),
                fs::read(entry.path()).unwrap(),
            )
        })
        .collect();
    found.sort();
    found
}

/// The journals, the session state and the mood go on where they were: the same turn adds nothing, and
/// a new one adds what it adds to an agent that stayed.
#[test]
fn a_move_with_a_fixed_key_stores_nothing_twice_and_shows_nothing_foreign() {
    let run = |moves: bool| {
        let scratch =
            tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let root = scratch.path().to_path_buf();
        let sent = |run: &str| {
            let turn = user_turn(&root, "owner-a", run);
            if moves {
                from_new_directory(&root, turn)
            } else {
                turn
            }
        };
        // A recall sets the mood.
        let feel = |engine: &ProcessEngine, turn: TurnRecord| {
            let call = json!({"query":{"query":"I am so happy about the green labels, thank you!",
                "principal":turn.principal, "agent":{"origin":"user","background":false}},
                "options":{"reranker":"off"}});
            methods::dispatch(engine, "engine.recall", &call, &Cancel::never()).unwrap();
        };
        let engine = open(neo_host(&root), &root);
        let first = user_turn(&root, "owner-a", "run-1");
        assert_eq!(capture(&engine, first.clone())["stored"], 2);
        feel(&engine, first);
        engine.close(None).unwrap();
        let old = root.join("workspace-agent");
        let mood = listing(&old, ".emotional-state");
        assert_eq!(mood.len(), 1);
        let folder = {
            let found = journal_rows(&root);
            let folders: BTreeSet<_> = found.iter().map(|(folder, _, _)| folder.clone()).collect();
            assert_eq!(folders.len(), 1, "{folders:?}");
            folders.into_iter().next().unwrap()
        };
        let states = || {
            listing(
                &root.join("db/_neo/workspaces").join(&folder),
                "native-hook-state-",
            )
        };
        let first_state = states();
        assert_eq!(first_state.len(), 1);

        let host = if moves {
            let host = move_agent(&root);
            // What lies in the directory comes along.
            let display = listing(&old, ".current-mood");
            for (name, bytes) in mood.iter().chain(&display) {
                fs::write(root.join("workspace-new").join(name), bytes).unwrap();
            }
            host
        } else {
            neo_host(&root)
        };
        let engine = open(host, &root);
        let before = journal_rows(&root);
        assert_eq!(capture(&engine, sent("run-1"))["reason"], "duplicate-turn");
        assert_eq!(rows(&root, "agent").len(), 2);
        assert_eq!(journal_rows(&root), before);
        feel(&engine, sent("run-1"));

        let mut other_words = sent("run-2");
        for message in &mut other_words.messages {
            message.content = message.content.replace("green", "amber");
        }
        assert_eq!(capture(&engine, other_words)["stored"], 2);
        let ids = turn_ids(&root);
        assert_eq!((ids.len(), unique(&ids)), (4, 4), "{ids:?}");
        let told = episode_turns(&root);
        assert_eq!(
            unique(&told),
            told.len(),
            "no turn in two episodes: {told:?}"
        );
        let sizes: Vec<_> = journal_rows(&root)
            .into_iter()
            .map(|(at, name, rows)| {
                assert_eq!(at, folder, "one folder for the one key");
                (name, rows.len())
            })
            // Where an episode ends is no matter of this test.
            .filter(|(name, _)| name != "episodes.jsonl")
            .collect();
        let state = states();
        assert_eq!(state.len(), 1, "the session goes on");
        assert_eq!(state[0].0, first_state[0].0);
        assert_ne!(state[0].1, first_state[0].1);

        if moves {
            assert_eq!(listing(&old, ".emotional-state"), mood, "left as it was");
        }
        let now = if moves {
            "workspace-new"
        } else {
            "workspace-agent"
        };
        let felt: Vec<_> = listing(&root.join(now), ".emotional-state")
            .into_iter()
            .map(|(_, bytes)| serde_json::from_slice::<Value>(&bytes).unwrap()["state"].clone())
            .max_by(|a, b| {
                let joy = |state: &Value| state["current"]["joy"].as_f64().unwrap();
                joy(a).total_cmp(&joy(b))
            })
            .into_iter()
            .collect();
        let first: Value = serde_json::from_slice(&mood[0].1).unwrap();
        assert_ne!(
            felt,
            [first["state"].clone()],
            "the second recall adds to the first"
        );

        // Another agent, the same person: none of it.
        let mut request = json!({"a":{"origin":"user","background":false}, "q":{"since":0}});
        let mut person =
            serde_json::to_value(foreign_owner_turn(&root, "x")).unwrap()["principal"].clone();
        person["user"] = json!(crate::context::harness_user_principal("owner-a"));
        request["p"] = person;
        let list =
            methods::dispatch(&engine, "engine.memory.list", &request, &Cancel::never()).unwrap();
        assert_eq!(list["items"], json!([]), "{list}");
        assert!(listing(&root.join("workspace-other"), ".emotional-state").is_empty());
        (sizes, rows(&root, "agent").len(), ids.len(), felt)
    };
    assert_eq!(run(true), run(false));
}

/// If the very same words are said again in the same session after a move, the turns are stored
/// once as before, and no second episode is made of them: another run wrote them.
#[test]
fn the_same_words_again_after_a_move_make_no_second_episode() {
    for moves in [false, true] {
        let scratch =
            tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let root = scratch.path();
        let engine = open(neo_host(root), root);
        capture(&engine, user_turn(root, "owner-a", "run-1"));
        engine.close(None).unwrap();
        let again = user_turn(root, "owner-a", "run-2");
        let (host, again) = if moves {
            (move_agent(root), from_new_directory(root, again))
        } else {
            (neo_host(root), again)
        };
        let engine = open(host, root);
        assert_eq!(capture(&engine, again)["stored"], 2);
        assert_eq!(turn_ids(root).len(), 2, "moves={moves}");
        let told = episode_turns(root);
        assert_eq!((unique(&told), told.len()), (2, 2), "{told:?}");
    }
}

/// A host that names no run and sends the whole conversation each time: only the session state and
/// the episodes themselves say what was told. When the state begins anew because its file is
/// lost, the episodes do.
#[test]
fn what_an_episode_tells_is_not_told_again_when_the_session_state_begins_anew() {
    for (moves, lost) in [(false, false), (true, false), (false, true)] {
        let scratch =
            tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let root = scratch.path();
        let conversation = |more: &[&str]| {
            let mut value = user_turn_value(root, "owner-a", "run");
            value.as_object_mut().unwrap().remove("runId");
            let messages = value["messages"].as_array_mut().unwrap();
            for (index, text) in more.iter().enumerate() {
                let role = if index % 2 == 0 { "user" } else { "assistant" };
                messages.push(json!({"role":role, "content":text}));
            }
            let turn: TurnRecord = serde_json::from_value(value).unwrap();
            assert!(turn.run_id.is_none());
            turn
        };
        let engine = open(neo_host(root), root);
        capture(&engine, conversation(&[]));
        engine.close(None).unwrap();
        assert_eq!(episode_turns(root).len(), 2);
        if lost {
            let mut gone = 0;
            for workspace in fs::read_dir(root.join("db/_neo/workspaces")).unwrap() {
                let workspace = workspace.unwrap().path();
                for (name, _) in listing(&workspace, "native-hook-state-") {
                    fs::remove_file(workspace.join(name)).unwrap();
                    gone += 1;
                }
            }
            assert_eq!(gone, 1);
        }
        let more = [
            "Please also remember that the spare labels are in the blue drawer.",
            "Noted, the spare labels are in the blue drawer.",
        ];
        let (host, turn) = if moves {
            (
                move_agent(root),
                from_new_directory(root, conversation(&more)),
            )
        } else {
            (neo_host(root), conversation(&more))
        };
        let engine = open(host, root);
        capture(&engine, turn);
        let turns = turn_ids(root);
        assert_eq!((turns.len(), unique(&turns)), (4, 4), "{moves} {lost}");
        let told = episode_turns(root);
        let case = format!("moves={moves} lost={lost}: {told:?}");
        assert_eq!((told.len(), unique(&told)), (4, 4), "{case}");
    }
}

/// Unfinished work names the key and the ID of the store, not the directory. After a move it
/// is finished, and the turn is not stored again when it comes again.
#[test]
fn unfinished_work_is_finished_after_a_move_and_never_doubled() {
    for phase in ["admitted-user", "neo-plan"] {
        let scratch = killed(phase);
        let root = scratch.path().to_path_buf();
        let engine = open(move_agent(&root), &root);
        assert_eq!(admissions_with_content(&root), 0, "{phase}");
        assert_eq!(neo_plans_with_content(&root), 0, "{phase}");
        assert_eq!(capture_state(&engine), None, "{phase}");
        assert_eq!(rows(&root, "agent").len(), 2, "{phase}");
        assert_eq!(turn_ids(&root).len(), 2, "{phase}");
        // The likely case: the work is finished at the start, then the same turn comes again.
        let again = || from_new_directory(&root, user_turn(&root, "owner-a", "run-crash"));
        capture(&engine, again());
        assert_eq!(rows(&root, "agent").len(), 2, "{phase}");
        assert_eq!(turn_ids(&root).len(), 2, "{phase}");
        assert_eq!(capture(&engine, again())["reason"], "duplicate-turn");
        assert_eq!(rows(&root, "agent").len(), 2, "{phase}");
        let ids = turn_ids(&root);
        assert_eq!(unique(&ids), ids.len(), "{phase}: {ids:?}");
        engine.close(None).unwrap();
    }
}

/// What was forgotten before the move is not brought back by the work that waited, nor by the
/// same turn when it comes again.
#[test]
fn unfinished_work_brings_back_nothing_that_was_forgotten_before_the_move() {
    let forget = |engine: &ProcessEngine, root: &Path| {
        let cards = rows(root, "agent");
        assert_eq!(cards.len(), 2);
        for card in cards {
            let request = json!({"id":card.id});
            forget_neo::call(engine, root, "owner-a", "engine.memory.forget", request);
        }
    };
    for phase in ["admitted-user", "neo-plan"] {
        let scratch = killed(phase);
        let root = scratch.path().to_path_buf();
        // The deletion comes from where the turn was finished, as with a restored backup.
        let twin = forget_neo::scratch();
        let engine = open(neo_host(twin.path()), twin.path());
        capture(&engine, user_turn(twin.path(), "owner-a", "run-crash"));
        forget(&engine, twin.path());
        engine.close(None).unwrap();
        let (from, to) = (twin.path().join("_tombstones"), root.join("_tombstones"));
        fs::create_dir_all(&to).unwrap();
        for file in fs::read_dir(from).unwrap().flatten() {
            fs::copy(file.path(), to.join(file.file_name())).unwrap();
        }
        let engine = open(move_agent(&root), &root);
        let nothing = |when: &str| {
            assert_eq!(admissions_with_content(&root), 0, "{phase} {when}");
            assert_eq!(neo_plans_with_content(&root), 0, "{phase} {when}");
            let cards = rows(&root, "agent");
            let left = cards.iter().filter(|row| row.status != "deleted").count();
            assert_eq!(left, 0, "{phase} {when}");
            assert_eq!(turn_ids(&root).len(), 0, "{phase} {when}");
        };
        nothing("after the start");
        let again = from_new_directory(&root, user_turn(&root, "owner-a", "run-crash"));
        capture(&engine, again);
        let cards = rows(&root, "agent");
        assert!(cards.iter().all(|row| row.status == "deleted"), "{phase}");
        engine.close(None).unwrap();
    }
}

/// A reminder is recognised by the path in the key, and it names the key like a card. After a move
/// the same request is not stored a second time, and it comes up once for the person who made it.
/// The same holds for one from before reminders named their person: it says the bare directory and
/// its direct chat, whether that directory is still there or not. The delivery job finds the one that
/// names its person, too, and once; the other it finds without a move neither.
#[test]
fn a_reminder_is_recognised_and_comes_up_after_a_move() {
    for (unnamed, gone) in [(false, false), (true, false), (true, true)] {
        for job in [false, true] {
            reminder_after_a_move(unnamed, gone, job);
        }
    }
}

fn reminder_after_a_move(unnamed: bool, gone: bool, job: bool) {
    let case = format!("unnamed={unnamed} gone={gone} job={job}");
    let text = "Bitte erinnere mich in 2 Minuten an den Testbericht.";
    let reminder = |root: &Path, run: &str| {
        let mut turn = user_turn(root, "owner-a", run);
        turn.messages.truncate(1);
        turn.messages[0].content = text.into();
        turn
    };
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let reminders = || {
        rows(root, "agent")
            .into_iter()
            .filter(|row| row.memory_kind == "reminder")
            .map(|row| row.workspace_key)
            .collect::<Vec<_>>()
    };
    let old = root.join("workspace-agent");
    let engine = open(neo_host(root), root);
    capture(&engine, reminder(root, "run-1"));
    assert_eq!(reminders(), [key_of(&old)], "{case}");
    engine.close(None).unwrap();
    let again = from_new_directory(root, reminder(root, "run-2"));
    let mut filed = key_of(&old);
    if unnamed {
        filed = old.display().to_string();
        forget_the_person(&root.join("db/current/agent"), &filed);
    }
    let host = move_agent(root);
    if gone {
        fs::remove_dir_all(&old).unwrap();
    }
    let engine = open(host.clone(), root);
    capture(&engine, again.clone());
    assert_eq!(reminders(), [filed], "{case}");

    let due = || {
        let call = json!({"query":{"query":"Testbericht", "principal":again.principal,
            "agent":{"origin":"user","background":false}}, "options":{"reranker":"off"}});
        let out = methods::dispatch(&engine, "engine.recall", &call, &Cancel::never()).unwrap();
        let blocks = out["blocks"].as_array().unwrap();
        let block = blocks.iter().find(|block| block["name"] == "reminder");
        block.map_or(0, |block| {
            block["text"]
                .as_str()
                .unwrap()
                .matches("Testbericht")
                .count()
        })
    };
    let dispatched = || {
        let grant = crate::jobs::authority::JobAuthority::from_host(
            host.as_ref(),
            JobName::ReminderDispatch,
            &again.principal.agent_id,
            again.principal.clone(),
            serde_json::from_value(json!({"origin":"cron","background":true})).unwrap(),
            crate::context::RouteVocabulary::shared(),
        );
        let options = serde_json::from_value(json!({"trigger":"harness"})).unwrap();
        let run = engine.run_authorized_job(grant.unwrap(), options, &Cancel::never());
        let run = serde_json::to_value(run.unwrap()).unwrap();
        assert_eq!(run["outcome"], "completed", "{case}: {run}");
        assert_eq!(run["counts"]["withoutPerson"], 0, "{case}: {run}");
        run["counts"]["dispatched"].clone()
    };
    assert_eq!(due(), 0, "{case}: not yet");
    if job {
        assert_eq!(dispatched(), 0, "{case}: not yet");
    }
    host.set_now_ms(host.now_ms() + 180_000);
    if job {
        assert_eq!(dispatched(), usize::from(!unnamed), "{case}");
        assert_eq!(dispatched(), 0, "{case}: once");
    }
    assert_eq!(due(), 1, "{case}");
    assert_eq!(due(), 0, "{case}: once");
}

/// Make the reminder in the table at `table` one that an earlier version wrote in `directory`.
fn forget_the_person(table: &Path, directory: &str) {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let connection = lancedb::connect(table.to_str().unwrap());
        let connection = connection.execute().await.unwrap();
        let memories = connection.open_table("memories").execute().await.unwrap();
        let mut update = memories.update().only_if("memoryKind = 'reminder'");
        for column in ["agentId", "ownerUserId", "workspaceId"] {
            update = update.column(column, "''");
        }
        let update = update.column("workspaceKey", format!("'{directory}'"));
        update.execute().await.unwrap();
    });
}

/// `cargo test -p plur1bus-engine --lib -- --ignored --nocapture key_file_cost_per_call`
#[test]
#[ignore = "measurement"]
#[allow(clippy::print_stderr, reason = "the measurement is the output")]
fn key_file_cost_per_call() {
    use crate::context::workspace_keys::LOADS;
    use std::time::Instant;
    // Two stores with the same history, because a file cannot be taken away again. They are
    // asked in turns, so that a load on the machine meets both.
    let stores = [false, true].map(|with_file| {
        let scratch =
            tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let root = scratch.path().to_path_buf();
        if with_file {
            write_keys(
                &root,
                &[("agent", &key_of(&root.join("workspace-agent")), &[])],
            );
        }
        let engine = open(neo_host(&root), &root);
        engine.keys.as_ref().unwrap().hold(!with_file);
        capture(&engine, user_turn(&root, "owner-a", "run-0"));
        (scratch, root, engine)
    });
    let stamp = Instant::now();
    for block in 0..4 {
        let measure = |what: &str, rounds: u32, call: &dyn Fn(&Path, &ProcessEngine, u32)| {
            let mut found = [("no file", Vec::new(), 0), ("one entry", Vec::new(), 0)];
            for round in 0..rounds {
                for ((_, root, engine), (_, took, loads)) in stores.iter().zip(&mut found) {
                    let base = root.join("db");
                    LOADS.lock().unwrap().remove(&base);
                    let started = Instant::now();
                    call(root, engine, round);
                    took.push(started.elapsed());
                    *loads = LOADS.lock().unwrap().get(&base).copied().unwrap_or(0);
                }
            }
            for (label, mut took, loads) in found {
                took.sort();
                let median = took[took.len() / 2];
                eprintln!("block {block}, {what}, {label}: median {median:?}, {loads} contexts");
            }
        };
        measure("recall", 40, &|root, engine, _| {
            let principal = user_turn(root, "owner-a", "run-0").principal;
            let recall = json!({"query":{"query":"Which labels does the archive test project use?",
                "principal":principal, "agent":{"origin":"user","background":false}},
                "options":{"reranker":"off"}});
            methods::dispatch(engine, "engine.recall", &recall, &Cancel::never()).unwrap();
        });
        measure("capture", 10, &|root, engine, round| {
            let run = format!("run-{block}-{round}-{stamp:?}");
            capture(engine, user_turn(root, "owner-a", &run));
        });
    }
}
