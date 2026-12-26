//! The engine writes each agent's workspace key down behind its opening (Z2): what it writes,
//! when it does not, that nobody is refused meanwhile, and that only the first write of an agent
//! waits for it, for a short time.
#![allow(clippy::panic, reason = "isolated fixture errors are fatal")]

use super::*;

const KEYS: &str = "db/control/workspace-keys.json";
const NOTES: &str = "db/_workspace-keys";
const FINDINGS: &str = "db/control/workspace-keys-findings.json";

fn scratch() -> tempfile::TempDir {
    tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap()
}

fn key_of(directory: &Path) -> String {
    format!("workspace-dir:v1:{}", directory.display())
}

fn engine(host: Arc<FakeHost>) -> ProcessEngine {
    ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap()
}

fn recorder(engine: &ProcessEngine) -> &engine_keys::KeyRecorder {
    engine.keys.as_ref().unwrap()
}

/// The file's entries as `(agent, key, source, shared with)`.
fn entries(root: &Path) -> Vec<(String, String, String, Vec<String>)> {
    let Ok(text) = fs::read_to_string(root.join(KEYS)) else {
        return Vec::new();
    };
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["schemaVersion"], 1);
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    value["agents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            assert!(entry["recordedAt"].as_u64().unwrap() > 0);
            (
                text(&entry["agentId"]),
                text(&entry["workspaceKey"]),
                text(&entry["source"]),
                entry["sharedWith"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(text)
                    .collect(),
            )
        })
        .collect()
}

/// What `1staid check` is told, as `(agent, category)`. There is nothing else in the file but when.
fn findings(root: &Path) -> Vec<(String, String)> {
    let Ok(text) = fs::read_to_string(root.join(FINDINGS)) else {
        return Vec::new();
    };
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["schemaVersion"], 1);
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    let findings = value["findings"].as_array().unwrap().iter();
    findings
        .map(|found| {
            assert_eq!(found.as_object().unwrap().len(), 3, "{found}");
            assert!(found["at"].as_u64().unwrap() > 0);
            (text(&found["agentId"]), text(&found["category"]))
        })
        .collect()
}

fn recorded(
    agent: &str,
    directory: &Path,
    shared: &[&str],
) -> (String, String, String, Vec<String>) {
    (
        agent.into(),
        key_of(directory),
        "recorded".into(),
        shared.iter().map(|&other| other.into()).collect(),
    )
}

fn note(root: &Path, agent: &str) -> Option<String> {
    let text = fs::read_to_string(root.join(NOTES).join(format!("{agent}.json"))).ok()?;
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["agentId"], agent);
    Some(value["workspaceKey"].as_str().unwrap().to_owned())
}

/// A proved turn of `agent` from the directory `at`, as the Core sends it.
fn turn_in(agent: &str, at: &Path, run: &str) -> TurnRecord {
    let mut value = turn_value(
        agent,
        run,
        &json!([{"role":"user","content":USER},{"role":"assistant","content":ASSISTANT}]),
    );
    value["principal"] = principal_in(agent, at);
    serde_json::from_value(value).unwrap()
}

fn principal_in(agent: &str, at: &Path) -> Value {
    json!({"agentId":agent, "workspace":key_of(at),
        "user":crate::context::harness_user_principal("owner-a"), "channel":"telegram",
        "accountId":"fixture", "chat":{"id":"fixture","kind":"direct"}, "trust":"proved"})
}

fn recall(engine: &ProcessEngine, agent: &str, at: &Path) -> Result<(), &'static str> {
    methods::dispatch(
        engine,
        "engine.recall",
        &json!({"query":{"query":"Which labels does the archive test project use?",
            "principal":principal_in(agent, at), "agent":{"origin":"user","background":false}},
            "options":{"reranker":"off"}}),
        &Cancel::never(),
    )
    .map(drop)
    .map_err(|error| error.reason)
}

fn place(host: &FakeHost, agent: &str, directory: &Path) {
    fs::create_dir_all(directory).unwrap();
    host.set_workspace(&agent.parse().unwrap(), directory.to_owned());
}

fn neo_folders(root: &Path) -> usize {
    fs::read_dir(root.join("db/_neo/workspaces"))
        .unwrap()
        .count()
}

#[test]
fn an_opened_agent_keeps_its_key_when_it_moves() {
    let scratch = scratch();
    let root = scratch.path();
    let old = root.join("workspace-agent");
    let host = neo_host(root);
    let first = engine(host.clone());
    first.open(&"agent".parse().unwrap()).unwrap();
    keys_settled(&first);
    assert_eq!(entries(root), [recorded("agent", &old, &[])]);
    assert_eq!(note(root, "agent"), Some(key_of(&old)));
    assert_eq!(
        capture(&first, turn_in("agent", &old, "run-1"))["stored"],
        2
    );
    let before = fs::read(root.join(KEYS)).unwrap();

    // It moves while the engine runs, and again before the next start.
    for (at, name) in ["second", "third"].into_iter().enumerate() {
        let new = root.join(name);
        place(&host, "agent", &new);
        let engine = if at == 0 {
            None
        } else {
            Some(engine(host.clone()))
        };
        let engine = engine.as_ref().unwrap_or(&first);
        assert_eq!(recall(engine, "agent", &new), Ok(()));
        let result = capture(engine, turn_in("agent", &new, &format!("run-{name}")));
        assert_eq!(result["stored"], 2, "{result}");
        keys_settled(engine);
        assert!(recorder(engine).reports().is_empty());
    }
    assert_eq!(fs::read(root.join(KEYS)).unwrap(), before);
    assert!(rows(root, "agent")
        .iter()
        .all(|row| row.workspace_key == key_of(&old)));
    assert_eq!(neo_folders(root), 1);
}

#[cfg(unix)]
#[test]
fn both_files_are_private_and_nothing_temporary_stays() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = scratch();
    let root = scratch.path();
    let engine = engine(neo_host(root));
    engine.open(&"agent".parse().unwrap()).unwrap();
    keys_settled(&engine);
    for (path, mode) in [
        (KEYS, 0o600),
        ("db/_workspace-keys/agent.json", 0o600),
        (NOTES, 0o700),
    ] {
        let found = fs::metadata(root.join(path)).unwrap().permissions().mode();
        assert_eq!(found & 0o777, mode, "{path}");
    }
    let names = |path: &str| {
        let mut names: Vec<_> = fs::read_dir(root.join(path))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    };
    assert_eq!(names("db/control"), ["workspace-keys.json"]);
    assert_eq!(names(NOTES), ["agent.json"]);
}

/// The first turn of an agent waits for the recorder, two seconds at most and never as long as it
/// has itself. Then it goes on under the same key as after, and no later turn waits.
#[test]
fn nobody_waits_for_the_recorder() {
    use std::time::Instant;
    let scratch = scratch();
    let root = scratch.path();
    let at = root.join("workspace-agent");
    let engine = engine(neo_host(root));
    recorder(&engine).hold(true);
    let gate = recorder(&engine).gate();
    let took = |agent: &str, cancel: &Cancel| {
        let started = Instant::now();
        gate.before_write(&agent.parse().unwrap(), cancel);
        started.elapsed()
    };
    let instantly = Duration::from_millis(500);
    // Somebody with little time left gives half of it away.
    let hurried = took(
        "hurried",
        &Cancel::with_deadline(Instant::now() + Duration::from_millis(400)),
    );
    assert!(hurried < Duration::from_millis(400), "{hurried:?}");
    let first = took("patient", &Cancel::never());
    assert!(first >= Duration::from_millis(1_900), "{first:?}");
    assert!(first < Duration::from_secs(4), "{first:?}");
    assert!(took("patient", &Cancel::never()) < instantly);

    // The recall that comes first is served while the recorder is held.
    assert_eq!(recall(&engine, "agent", &at), Ok(()));
    let turn = |run: &str| capture(&engine, turn_in("agent", &at, run))["stored"].clone();
    assert_eq!(turn("run-1"), 2);
    assert!(took("agent", &Cancel::never()) < instantly);
    assert!(entries(root).is_empty());
    recorder(&engine).hold(false);
    keys_settled(&engine);
    assert!(entries(root).contains(&recorded("agent", &at, &[])));
    assert_eq!(turn("run-2"), 2);
    assert_eq!(recall(&engine, "agent", &at), Ok(()));
    assert!(rows(root, "agent")
        .iter()
        .all(|row| row.workspace_key == key_of(&at)));
    assert_eq!(neo_folders(root), 1);
}

/// Who has a key already waits for no search, neither its own nor that of another agent, and
/// waiting looks at no file.
#[test]
fn an_agent_with_a_key_does_not_wait_and_nothing_more_is_read() {
    use crate::context::workspace_keys::LOADS;
    use std::time::Instant;
    let scratch = scratch();
    let root = scratch.path();
    let host = neo_host(root);
    let first = engine(host.clone());
    first.open(&"agent".parse().unwrap()).unwrap();
    keys_settled(&first);
    drop(first);
    let second = engine(host);
    let (go_on, held) = mpsc::channel::<()>();
    let (reached, at_write) = mpsc::channel();
    let hook = Mutex::new((reached, held));
    recorder(&second).set_before_write(Box::new(move || {
        let hook = hook.lock().unwrap();
        let _ = hook.0.send(());
        let _ = hook.1.recv();
    }));
    // The recorder is busy with somebody new.
    second.open(&"other".parse().unwrap()).unwrap();
    at_write.recv_timeout(Duration::from_secs(60)).unwrap();
    let loads = || LOADS.lock().unwrap().get(&root.join("db")).copied();
    let (before, started) = (loads(), Instant::now());
    let gate = recorder(&second).gate();
    for _ in 0..1_000 {
        gate.before_write(&"agent".parse().unwrap(), &Cancel::never());
    }
    let took = started.elapsed();
    assert!(took < Duration::from_millis(500), "{took:?}");
    assert_eq!(loads(), before);
    drop(go_on);
    keys_settled(&second);
    assert_eq!(entries(root).len(), 2);
}

#[test]
fn closing_does_not_wait_and_nothing_is_written_after_it() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = engine(neo_host(root));
    recorder(&engine).hold(true);
    engine.open(&"agent".parse().unwrap()).unwrap();
    engine.close(Some(Duration::from_secs(5))).unwrap();
    recorder(&engine).hold(false);
    keys_settled(&engine);
    assert!(entries(root).is_empty());
    assert_eq!(note(root, "agent"), None);
}

/// The engine closes after the search and before the write: the write does not happen.
#[test]
fn a_close_before_the_write_keeps_it_from_happening() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = engine(neo_host(root));
    let (reached, at_write) = mpsc::channel();
    let (go_on, closed) = mpsc::channel::<()>();
    let gate = Mutex::new((reached, closed));
    recorder(&engine).set_before_write(Box::new(move || {
        let gate = gate.lock().unwrap();
        gate.0.send(()).unwrap();
        gate.1.recv().unwrap();
    }));
    engine.open(&"agent".parse().unwrap()).unwrap();
    at_write.recv_timeout(Duration::from_secs(60)).unwrap();
    engine.close(Some(Duration::from_secs(5))).unwrap();
    go_on.send(()).unwrap();
    keys_settled(&engine);
    assert!(entries(root).is_empty());
    assert_eq!(note(root, "agent"), None);
}

/// Two agents in one directory, which is allowed without a file. Neither is refused at any point,
/// one write names both, and a third that comes to them is taken in the same way.
#[test]
fn agents_that_work_in_one_directory_go_on_sharing_it() {
    let scratch = scratch();
    let root = scratch.path();
    let shared = root.join("shared");
    let host = neo_host(root);
    for agent in ["agent", "other"] {
        place(&host, agent, &shared);
    }
    let first = engine(host.clone());
    recorder(&first).hold(true);
    let mut runs = 0;
    let mut served = |engine: &ProcessEngine, agent: &str, at: &Path| {
        runs += 1;
        // The recall comes first: the engine has not seen the agent yet.
        assert_eq!(recall(engine, agent, at), Ok(()), "{agent} {runs}");
        let result = capture(engine, turn_in(agent, at, &format!("run-{runs}")));
        assert_eq!(result["stored"], 2, "{agent} {runs}: {result}");
    };
    served(&first, "agent", &shared);
    served(&first, "other", &shared);
    recorder(&first).hold(false);
    keys_settled(&first);
    let both = [
        recorded("agent", &shared, &["other"]),
        recorded("other", &shared, &["agent"]),
    ];
    assert_eq!(entries(root), both);
    for agent in ["agent", "other"] {
        served(&first, agent, &shared);
        assert_eq!(note(root, agent), Some(key_of(&shared)));
    }

    // The third is served before anything is written for it.
    place(&host, "third", &shared);
    recorder(&first).hold(true);
    served(&first, "third", &shared);
    served(&first, "agent", &shared);
    assert_eq!(entries(root), both);
    recorder(&first).hold(false);
    keys_settled(&first);
    let all = [
        recorded("agent", &shared, &["other", "third"]),
        recorded("other", &shared, &["agent", "third"]),
        recorded("third", &shared, &["agent", "other"]),
    ];
    assert_eq!(entries(root), all);
    let second = engine(host.clone());
    for agent in ["agent", "other", "third"] {
        served(&second, agent, &shared);
    }

    // One of them moves and keeps sharing. A fourth in the old directory is not one of them.
    let elsewhere = root.join("elsewhere");
    place(&host, "agent", &elsewhere);
    place(&host, "fourth", &shared);
    let third = engine(host.clone());
    served(&third, "agent", &elsewhere);
    served(&third, "other", &shared);
    assert_eq!(
        recall(&third, "fourth", &shared),
        Err("workspace-key-conflict")
    );
    let refused = capture(&third, turn_in("fourth", &shared, "run-fourth"));
    assert_eq!(refused["reason"], "workspace-key-conflict");
    keys_settled(&third);
    assert_eq!(entries(root), all);
    assert!(recorder(&third).reports().is_empty());
}

/// The first of the two writes for both, also when the other has not spoken in this process. Its
/// own folder in the store says that it exists.
#[test]
fn a_known_agent_in_the_same_directory_is_written_down_with_the_first() {
    let scratch = scratch();
    let root = scratch.path();
    let shared = root.join("shared");
    let host = neo_host(root);
    for agent in ["agent", "other"] {
        place(&host, agent, &shared);
    }
    let first = engine(host.clone());
    recorder(&first).hold(true);
    assert_eq!(
        capture(&first, turn_in("other", &shared, "run-1"))["stored"],
        2
    );
    drop(first);
    // `db/current` is a namespace: known are the agents in it.
    let second = engine(host);
    second.open(&"agent".parse().unwrap()).unwrap();
    keys_settled(&second);
    assert_eq!(
        entries(root),
        [
            recorded("agent", &shared, &["other"]),
            recorded("other", &shared, &["agent"])
        ]
    );
}

/// A key that an operator gave is never shared by the engine itself.
#[test]
fn an_entry_of_an_operator_is_not_extended() {
    let scratch = scratch();
    let root = scratch.path();
    let shared = root.join("shared");
    let host = neo_host(root);
    for agent in ["agent", "other"] {
        place(&host, agent, &shared);
    }
    let file = json!({"schemaVersion":1, "agents":[{"agentId":"agent",
        "workspaceKey":key_of(&shared), "source":"import", "recordedAt":5}]});
    crate::store::state_file::StateFile::store(&root.join(KEYS), &file).unwrap();
    let before = fs::read(root.join(KEYS)).unwrap();
    // The store knows both.
    fs::create_dir_all(root.join("db/current/other")).unwrap();
    let engine = engine(host);
    for agent in ["agent", "other"] {
        engine.open(&agent.parse().unwrap()).unwrap();
        keys_settled(&engine);
        assert_eq!(
            recall(&engine, agent, &shared),
            Err("workspace-key-conflict"),
            "{agent}"
        );
    }
    assert_eq!(fs::read(root.join(KEYS)).unwrap(), before);
}

/// Agents whose keys were written down may change places. Each keeps its own.
#[test]
fn recorded_agents_can_move_into_each_others_directories() {
    let scratch = scratch();
    let root = scratch.path();
    let (one, two) = (root.join("workspace-agent"), root.join("workspace-other"));
    let host = neo_host(root);
    let first = engine(host.clone());
    for (agent, at) in [("agent", &one), ("other", &two)] {
        assert_eq!(capture(&first, turn_in(agent, at, agent))["stored"], 2);
        keys_settled(&first);
    }
    drop(first);
    place(&host, "agent", &two);
    place(&host, "other", &one);
    let second = engine(host);
    for (agent, at) in [("agent", &two), ("other", &one)] {
        assert_eq!(recall(&second, agent, at), Ok(()), "{agent}");
        let run = format!("{agent}-moved");
        assert_eq!(capture(&second, turn_in(agent, at, &run))["stored"], 2);
    }
    for (agent, at) in [("agent", &one), ("other", &two)] {
        assert!(rows(root, agent)
            .iter()
            .all(|row| row.workspace_key == key_of(at)));
    }
}

/// What the store holds of the agent under another key says that the directory has changed
/// already. The new one is not written down then; the agent goes on as before and it is said.
#[test]
fn a_store_that_moved_before_is_not_written_down() {
    for trace in ["cards", "shared", "journal", "switch"] {
        let scratch = scratch();
        let root = scratch.path();
        let (old, new) = (root.join("old"), root.join("new"));
        let host = neo_host(root);
        place(&host, "agent", &old);
        let first = engine(host.clone());
        recorder(&first).hold(true);
        if trace == "switch" {
            crate::ops::workspace_policy::PolicyStore::new(&root.join("db"))
                .unwrap()
                .set(
                    &json!({"agentId":"agent", "workspaceIdentity":key_of(&old),
                        "expectedRevision":0, "enabled":false, "actorId":"system"}),
                    10_000,
                )
                .unwrap();
        } else {
            assert_eq!(
                capture(&first, turn_in("agent", &old, "run-1"))["stored"],
                2
            );
        }
        if trace == "shared" {
            let id = rows(root, "agent")[0].id.clone();
            let call = json!({"p":principal_in("agent", &old),
                "a":{"origin":"user","background":false}, "id":id, "target":"workspace"});
            methods::dispatch(&first, "engine.memory.share", &call, &Cancel::never())
                .unwrap_or_else(|error| panic!("{}", error.reason));
        }
        drop(first);
        // Leave the one trace.
        if matches!(trace, "shared" | "journal") {
            fs::remove_dir_all(root.join("db/current/agent")).unwrap();
        }
        if matches!(trace, "shared" | "cards") {
            fs::remove_dir_all(root.join("db/_neo")).unwrap();
        }
        place(&host, "agent", &new);
        let second = engine(host.clone());
        second.open(&"agent".parse().unwrap()).unwrap();
        keys_settled(&second);
        assert_eq!(
            recorder(&second).reports(),
            ["earlier-key-found"],
            "{trace}"
        );
        let found = ("agent".into(), "earlier-key-found".into());
        assert_eq!(findings(root), [found], "{trace}");
        assert!(entries(root).is_empty(), "{trace}");
        assert_eq!(note(root, "agent"), None);
        assert_eq!(recall(&second, "agent", &new), Ok(()), "{trace}");
        assert_eq!(
            capture(&second, turn_in("agent", &new, "run-2"))["stored"],
            2
        );
    }
}

/// What `plur1bus memory workspace-key set` does, with the question answered.
fn set_key(root: &Path, key: &str) -> Result<(), crate::workspace_key::Failure> {
    use crate::workspace_key::{id_of, run, Action, Apply, Request};
    let config = json!({"schemaVersion":1, "engine":{"baseDbPathOverride":root.join("db")},
        "agents":{"agent":{}}});
    fs::write(root.join("config.json"), config.to_string()).unwrap();
    let call = |apply| {
        run(&Request {
            home: root.to_owned(),
            action: Action::Set {
                agent: "agent".into(),
                key: id_of(key),
                share_with: Vec::new(),
            },
            apply,
            paths: false,
        })
    };
    let plan = call(None)?;
    call(Some(Apply {
        revision: plan.value["revision"].as_str().unwrap().into(),
        backup: root.join("backups/copy"),
    }))
    .map(drop)
}

/// Open captures and plans and the state of a session name the key they were begun under, also
/// when there is nothing else of the agent. None is dropped while nobody has said which key the
/// agent keeps, new turns go on, and after `workspace-key set` each is finished once.
#[test]
fn unfinished_work_from_another_directory_waits_for_the_key() {
    for trace in ["capture", "plan", "waiting plan", "session"] {
        let scratch = match trace {
            "capture" => killed("admitted-user"),
            "session" => scratch(),
            _ => killed("neo-plan"),
        };
        let root = scratch.path();
        let (old, new) = (root.join("workspace-agent"), root.join("new"));
        let host = neo_host(root);
        if trace == "session" {
            let first = engine(host.clone());
            capture(&first, turn_in("agent", &old, "run-0"));
            drop(first);
            for (name, folder) in subfolders(&root.join("db/_neo/workspaces")) {
                for file in fs::read_dir(&folder).unwrap().flatten() {
                    let file_name = file.file_name().into_string().unwrap();
                    if !file_name.starts_with("native-hook-state-") && file.path().is_file() {
                        fs::remove_file(file.path()).unwrap();
                    }
                }
                assert!(fs::read_dir(&folder).unwrap().count() > 0, "{name}");
            }
        }
        if trace != "capture" {
            let _ = fs::remove_dir_all(root.join("db/_capture-admissions"));
        }
        if trace == "waiting plan" {
            let plan = neo_plan_files(root)
                .into_iter()
                .find(|path| path.to_str().unwrap().contains("native-capture-pending-"))
                .unwrap();
            let queue = plan.with_file_name(".native-waiting-plans");
            fs::create_dir(&queue).unwrap();
            let digest = plan.file_stem().unwrap().to_str().unwrap();
            let digest = digest.strip_prefix("native-capture-pending-").unwrap();
            let name = format!("{digest}.{}.json", "b".repeat(64));
            fs::rename(plan, queue.join(name)).unwrap();
        }
        // As if it had never been written down, and without a card.
        for gone in ["db/control", NOTES, "db/current/agent"] {
            let _ = fs::remove_dir_all(root.join(gone));
        }
        crate::context::workspace_keys::forget_store(&root.join("db"));
        let kept = open_work(root);
        assert_eq!(kept, usize::from(trace != "session"), "{trace}");
        place(&host, "agent", &new);
        for round in 0..7 {
            let engine = engine(host.clone());
            engine_capture::ProcessCapture::open(&engine, &root.join("db")).unwrap();
            engine.open(&"agent".parse().unwrap()).unwrap();
            // The attempt is counted and given back again, so the record is replaced twice. Whoever looks in
            // between may be told that it cannot be read.
            recovery_settled(&engine);
            assert_eq!(
                recorder(&engine).reports(),
                ["earlier-key-found"],
                "{trace}"
            );
            assert!(entries(root).is_empty(), "{trace}");
            if round == 3 {
                let next = capture(&engine, turn_in("agent", &new, "run-new"));
                assert_eq!(next["stored"], 2, "{trace}: {next}");
            }
            assert_eq!(open_work(root), kept, "{trace} {round}");
            engine.close(None).unwrap();
        }
        let of_old = || {
            let rows = rows(root, "agent");
            rows.iter()
                .filter(|row| row.workspace_key == key_of(&old))
                .count()
        };
        assert_eq!(of_old(), 0, "{trace}");
        if trace != "session" {
            // The other way round it would be dropped, and the refusal says what to do.
            let refused = set_key(root, &key_of(&new)).unwrap_err();
            assert_eq!(refused.reason, "captures-pending", "{trace}");
            let first = crate::workspace_key::id_of(&key_of(&old));
            assert!(refused.message.contains(&first), "{}", refused.message);
        }
        set_key(root, &key_of(&old)).unwrap_or_else(|failure| panic!("{}", failure.message));
        for _ in 0..2 {
            let engine = engine(host.clone());
            engine_capture::ProcessCapture::open(&engine, &root.join("db")).unwrap();
            recovery_settled(&engine);
            if trace == "waiting plan" {
                // Nothing is in its place: the person's next turn takes it from the queue.
                capture(&engine, turn_in("agent", &new, "run-after"));
            }
            assert_eq!(open_work(root), 0, "{trace}");
            engine.close(None).unwrap();
        }
        if trace == "capture" {
            assert_eq!(of_old(), 2);
        }
    }
}

/// The engine closes each time an attempt has just been counted, before it is clear that the work
/// waits for its key. That is no attempt either: five such starts do not use the work up.
#[test]
fn closing_in_the_middle_does_not_use_up_work_that_waits_for_its_key() {
    for trace in ["capture", "plan"] {
        let scratch = killed(if trace == "plan" {
            "neo-plan"
        } else {
            "admitted-user"
        });
        let root = scratch.path();
        let (old, new) = (root.join("workspace-agent"), root.join("new"));
        let host = neo_host(root);
        if trace == "plan" {
            fs::remove_dir_all(root.join("db/_capture-admissions")).unwrap();
        }
        for gone in ["db/control", NOTES, "db/current/agent"] {
            let _ = fs::remove_dir_all(root.join(gone));
        }
        crate::context::workspace_keys::forget_store(&root.join("db"));
        place(&host, "agent", &new);
        let (reached, counted) = mpsc::channel();
        let reached = Mutex::new(reached);
        let cutting = Arc::new(AtomicBool::new(true));
        let still = cutting.clone();
        crate::capture::retained::counted::at(root.join("state"), move |shutdown| {
            if still.load(Ordering::SeqCst) {
                let _ = reached.lock().unwrap().send(());
                while !shutdown.is_cancelled() {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        });
        for round in 0..5 {
            let engine = engine(host.clone());
            engine_capture::ProcessCapture::open(&engine, &root.join("db")).unwrap();
            counted
                .recv_timeout(Duration::from_secs(60))
                .unwrap_or_else(|_| panic!("{trace} {round}: no attempt"));
            engine.close(None).unwrap();
            assert_eq!(open_work(root), 1, "{trace} {round}");
        }
        cutting.store(false, Ordering::SeqCst);
        set_key(root, &key_of(&old)).unwrap_or_else(|failure| panic!("{}", failure.message));
        let engine = engine(host);
        engine_capture::ProcessCapture::open(&engine, &root.join("db")).unwrap();
        recovery_settled(&engine);
        assert_eq!(open_work(root), 0, "{trace}");
        assert_eq!(
            keys::turn_ids(root).len(),
            2,
            "{trace}: not finished but dropped"
        );
        if trace == "capture" {
            assert_eq!(rows(root, "agent").len(), 2);
        }
    }
}

fn subfolders(at: &Path) -> Vec<(String, PathBuf)> {
    fs::read_dir(at)
        .unwrap()
        .flatten()
        .map(|entry| (entry.file_name().into_string().unwrap(), entry.path()))
        .collect()
}

/// Unfinished captures and plans, wherever they wait.
fn open_work(root: &Path) -> usize {
    let base = root.join("db");
    let (captures, unreadable) = crate::capture::retained_work(&base).unwrap();
    assert_eq!(unreadable, 0, "captures: {}", captures.len());
    let (plans, unreadable) =
        crate::neo::capture_journal::pending_work(&base.join("_neo")).unwrap();
    assert_eq!(unreadable, 0, "plans: {}", plans.len());
    captures.len() + plans.len()
}

/// One of two has worked elsewhere: neither is written down, because the first alone would later
/// lock the second out of its own directory.
#[test]
fn a_shared_directory_is_written_down_for_all_or_for_nobody() {
    let scratch = scratch();
    let root = scratch.path();
    let (shared, before) = (root.join("shared"), root.join("before"));
    let host = neo_host(root);
    place(&host, "agent", &shared);
    place(&host, "other", &before);
    let first = engine(host.clone());
    recorder(&first).hold(true);
    assert_eq!(
        capture(&first, turn_in("other", &before, "run-1"))["stored"],
        2
    );
    drop(first);
    place(&host, "other", &shared);
    let second = engine(host);
    second.open(&"agent".parse().unwrap()).unwrap();
    keys_settled(&second);
    assert_eq!(recorder(&second).reports(), ["earlier-key-found"]);
    assert!(entries(root).is_empty());
    for agent in ["agent", "other"] {
        assert_eq!(recall(&second, agent, &shared), Ok(()), "{agent}");
    }
}

/// The directory can change between the search and the write. Then the search was for the wrong
/// one, and it starts over; if it never holds still, nothing is written.
#[test]
fn a_directory_that_changes_before_the_write_is_searched_again() {
    let scratch = scratch();
    let root = scratch.path();
    let host = neo_host(root);
    let engine = engine(host.clone());
    let (count, mover, base) = (
        std::sync::atomic::AtomicUsize::new(0),
        host.clone(),
        root.to_path_buf(),
    );
    recorder(&engine).set_before_write(Box::new(move || {
        if count.fetch_add(1, Ordering::SeqCst) == 0 {
            place(&mover, "agent", &base.join("moved"));
        }
    }));
    engine.open(&"agent".parse().unwrap()).unwrap();
    keys_settled(&engine);
    assert_eq!(entries(root), [recorded("agent", &root.join("moved"), &[])]);
    assert!(recorder(&engine).reports().is_empty());

    let (count, mover, base) = (
        std::sync::atomic::AtomicUsize::new(0),
        host.clone(),
        root.to_path_buf(),
    );
    recorder(&engine).set_before_write(Box::new(move || {
        let at = count.fetch_add(1, Ordering::SeqCst);
        place(&mover, "other", &base.join(format!("restless-{at}")));
    }));
    engine.open(&"other".parse().unwrap()).unwrap();
    keys_settled(&engine);
    assert_eq!(recorder(&engine).reports(), ["not-recorded"]);
    assert_eq!(entries(root).len(), 1);
    assert_eq!(note(root, "other"), None);
}

#[test]
fn a_search_that_runs_out_of_time_writes_nothing_and_the_next_start_searches_again() {
    let scratch = scratch();
    let root = scratch.path();
    let at = root.join("workspace-agent");
    let host = neo_host(root);
    let earlier = engine(host.clone());
    recorder(&earlier).hold(true);
    assert_eq!(
        capture(&earlier, turn_in("agent", &at, "run-1"))["stored"],
        2
    );
    drop(earlier);
    let first = engine(host.clone());
    recorder(&first).set_budget(Duration::ZERO);
    first.open(&"agent".parse().unwrap()).unwrap();
    keys_settled(&first);
    assert_eq!(recorder(&first).reports(), ["search-incomplete"]);
    assert_eq!(
        findings(root),
        [("agent".into(), "search-incomplete".into())]
    );
    assert!(entries(root).is_empty());
    assert_eq!(capture(&first, turn_in("agent", &at, "run-2"))["stored"], 2);
    drop(first);
    let second = engine(host);
    second.open(&"agent".parse().unwrap()).unwrap();
    keys_settled(&second);
    assert_eq!(entries(root), [recorded("agent", &at, &[])]);
    // Put right, and no longer said.
    assert!(!root.join(FINDINGS).exists());
}

/// What makes the store writes the key down as well, also when nobody has opened the agent. What only
/// asks makes no store.
#[test]
fn an_import_into_a_new_store_has_its_key() {
    let scratch = scratch();
    let root = scratch.path();
    let at = root.join("workspace-agent");
    let engine = engine(neo_host(root));
    let import = |dry: bool| {
        let principal = principal_in("agent", &at);
        let call = json!({"p":principal, "a":{"origin":"system","background":false},
            "req":{"agentId":"agent", "principal":principal, "dryRun":dry, "importRunId":"run",
                "cards":[{"idempotencyKey":"note-1", "text":USER, "kind":"decision",
                    "provenance":"imported", "sourceRef":"fixture:note", "createdAt":5_000}]}});
        methods::dispatch(&engine, "engine.memory.import", &call, &Cancel::never())
            .unwrap_or_else(|error| panic!("{}", error.reason))
    };
    assert_eq!(import(true)["created"], 1.0);
    assert!(!root.join("db").exists());
    assert_eq!(import(false)["created"], 1.0);
    assert_eq!(entries(root), [recorded("agent", &at, &[])]);
    assert_eq!(note(root, "agent"), Some(key_of(&at)));
}

/// The agent is opened while the search runs, and its table is being made: that is no table with
/// something in it, and nothing that keeps the key from being written down.
#[test]
fn a_table_that_is_just_being_made_holds_nothing() {
    let scratch = scratch();
    let root = scratch.path();
    for (agent, inside) in [
        ("agent", "memories.lance/data"),
        ("other", "memories.lance/_versions"),
    ] {
        fs::create_dir_all(root.join("db/current").join(agent).join(inside)).unwrap();
    }
    let engine = engine(neo_host(root));
    for agent in ["agent", "other"] {
        recorder(&engine).remember(&agent.parse().unwrap());
        keys_settled(&engine);
        let at = root.join(format!("workspace-{agent}"));
        assert!(
            entries(root).contains(&recorded(agent, &at, &[])),
            "{agent}"
        );
    }
    assert!(recorder(&engine).reports().is_empty());
}

/// No request looks at the findings: whatever is in their place, everything goes on, and the next
/// time there is something to say it is replaced.
#[test]
fn damaged_findings_hold_nobody_up() {
    let old = json!({"schemaVersion":7, "findings":"of a later version"}).to_string();
    // `None`: something that cannot be replaced either.
    for text in [Some("{"), Some(""), Some(old.as_str()), None] {
        let scratch = scratch();
        let root = scratch.path();
        let at = root.join("workspace-agent");
        let path = root.join(FINDINGS);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        match text {
            Some(text) => fs::write(&path, text).unwrap(),
            None => fs::create_dir_all(path.join("in the way")).unwrap(),
        }
        let engine = engine(neo_host(root));
        let result = capture(&engine, turn_in("agent", &at, "run-1"));
        assert_eq!(result["stored"], 2, "{text:?}: {result}");
        assert_eq!(recall(&engine, "agent", &at), Ok(()));
        keys_settled(&engine);
        assert_eq!(entries(root), [recorded("agent", &at, &[])]);
        assert!(recorder(&engine).reports().is_empty(), "{text:?}");
        assert_eq!(path.exists(), text.is_none(), "{text:?}");
    }
}

/// Without a place to write everything goes on as without the file, and it is said.
#[cfg(unix)]
#[test]
fn a_key_that_cannot_be_written_stops_nobody() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = scratch();
    let root = scratch.path();
    let at = root.join("workspace-agent");
    let control = root.join("db/control");
    fs::create_dir_all(&control).unwrap();
    let mode = |mode| fs::set_permissions(&control, fs::Permissions::from_mode(mode)).unwrap();
    let host = neo_host(root);
    mode(0o500);
    if fs::write(control.join("probe"), "").is_ok() {
        return; // This user may write everywhere.
    }
    let first = engine(host.clone());
    assert_eq!(capture(&first, turn_in("agent", &at, "run-1"))["stored"], 2);
    keys_settled(&first);
    assert_eq!(recorder(&first).reports(), ["not-recorded"]);
    assert_eq!(recall(&first, "agent", &at), Ok(()));
    assert_eq!(capture(&first, turn_in("agent", &at, "run-2"))["stored"], 2);
    drop(first);
    mode(0o700);
    assert!(entries(root).is_empty());
    assert_eq!(note(root, "agent"), None);
    let second = engine(host);
    second.open(&"agent".parse().unwrap()).unwrap();
    keys_settled(&second);
    assert_eq!(entries(root), [recorded("agent", &at, &[])]);
}

fn copy_store(from: &Path, to: &Path) {
    for entry in fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            fs::create_dir_all(&target).unwrap();
            copy_store(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// The engine's own snapshot of the store of `root`, put into a new home which this process has
/// never seen: as after a restart, and with the agent in another directory, as after a restore
/// elsewhere.
fn restored(root: &Path, change: impl Fn(&Path)) -> (tempfile::TempDir, ProcessEngine) {
    restored_while(root, None, change)
}
/// [`restored`], with something that happens while the files are copied.
fn restored_while(
    root: &Path,
    progress: Option<crate::ops::snapshot::snapshot_create::Progress<'_>>,
    change: impl Fn(&Path),
) -> (tempfile::TempDir, ProcessEngine) {
    let home = scratch();
    fs::create_dir(home.path().join("db")).unwrap();
    let state = root.join("state");
    let out = state.join("memory/.snapshots");
    let snapshot = crate::ops::snapshot::snapshot_create::prepare(
        &crate::ops::snapshot::snapshot_create::SnapshotRoots::new(&state),
        crate::ops::snapshot::snapshot_create::CreateRequest {
            state_dir: &state,
            base: &root.join("db"),
            out: &out,
            label: None,
            now_ms: 1_767_268_800_123,
            free_bytes: None,
            progress,
            stopped: None,
        },
    )
    .unwrap()
    .execute(&Cancel::never())
    .unwrap();
    copy_store(&snapshot.dir.join("store"), &home.path().join("db"));
    #[cfg(unix)]
    for path in [NOTES, "db/control", "db"] {
        use std::os::unix::fs::PermissionsExt;
        let path = home.path().join(path);
        if path.exists() {
            fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        }
    }
    change(home.path());
    let engine = engine(neo_host(home.path()));
    (home, engine)
}

/// The first thing that carries the key of an agent is stored after the key: a backup of any
/// moment later names it, and the copy elsewhere goes on under it.
#[test]
fn a_backup_right_after_the_first_turn_names_its_key() {
    let scratch = scratch();
    let root = scratch.path();
    let at = root.join("workspace-agent");
    let first = engine(neo_host(root));
    recorder(&first).set_before_write(Box::new(|| {
        std::thread::sleep(Duration::from_millis(1200));
    }));
    assert_eq!(capture(&first, turn_in("agent", &at, "run-1"))["stored"], 2);
    let (home, copy) = restored(root, |_| {});
    let home = home.path();
    assert_eq!(entries(home), [recorded("agent", &at, &[])]);
    assert_eq!(note(home, "agent"), Some(key_of(&at)));
    let there = home.join("workspace-agent");
    assert_eq!(
        capture(&copy, turn_in("agent", &there, "run-2"))["stored"],
        2
    );
    keys_settled(&copy);
    assert_eq!(neo_folders(home), 1);
    assert!(findings(home).is_empty());
    keys_settled(&first);
}

/// An agent speaks for the first time while a backup is made. Its key goes with its cards: notes and
/// key file are copied after everything else, and the switch for capture keeps its place before the
/// data, so that the copy never captures more than the store did when the backup began.
#[test]
fn a_backup_during_the_first_turn_names_its_key() {
    let scratch = scratch();
    let root = scratch.path();
    let at = root.join("workspace-agent");
    let first = engine(neo_host(root));
    first.open(&"other".parse().unwrap()).unwrap();
    keys_settled(&first);
    // By its name this file is copied after `control` and before the tables in `current`.
    let between = "cq";
    fs::write(root.join("db").join(between), "").unwrap();
    crate::ops::workspace_policy::PolicyStore::new(&root.join("db"))
        .unwrap()
        .set(
            &json!({"agentId":"third", "workspaceIdentity":key_of(&at),
                "expectedRevision":0, "enabled":false, "actorId":"system"}),
            10_000,
        )
        .unwrap();
    let spoken = std::cell::Cell::new(false);
    let copied = std::cell::RefCell::new(Vec::new());
    let progress = |path: &str| {
        copied.borrow_mut().push(path.to_owned());
        if path == format!("store/{between}") {
            let stored = capture(&first, turn_in("agent", &at, "run-1"));
            assert_eq!(stored["stored"], 2);
            keys_settled(&first);
            spoken.set(true);
        }
        Ok(())
    };
    let (home, _copy) = restored_while(root, Some(&progress), |_| {});
    assert!(spoken.get());
    let copied = copied.into_inner();
    let at_place = |path: &str| copied.iter().position(|copied| copied == path).unwrap();
    let last = at_place("store/control/workspace-keys.json");
    for agent in ["agent", "other"] {
        let note = at_place(&format!("store/_workspace-keys/{agent}.json"));
        assert!(note < last, "{copied:?}");
        let data = |path: &String| !path.starts_with("store/_workspace-keys");
        assert!(
            copied[note..last].iter().all(|path| !data(path)),
            "{copied:?}"
        );
    }
    assert_eq!(last, copied.len() - 1, "{copied:?}");
    assert!(at_place("store/control/workspace-policy.json") < at_place("store/cq"));
    let home = home.path();
    assert_eq!(rows(home, "agent").len(), 2);
    assert!(entries(home).contains(&recorded("agent", &at, &[])));
    assert_eq!(note(home, "agent"), Some(key_of(&at)));
}

/// File and note agree, or one of them is missing. A missing note is written again, because the
/// file is written first; a note without its entry means that the entry was lost.
#[test]
fn a_restart_tells_a_lost_file_from_one_that_never_was() {
    let scratch = scratch();
    let root = scratch.path();
    let at = root.join("workspace-agent");
    let first = engine(neo_host(root));
    assert_eq!(capture(&first, turn_in("agent", &at, "run-1"))["stored"], 2);
    keys_settled(&first);
    drop(first);
    let keep = |_: &Path| {};
    let lost_file = |home: &Path| fs::remove_file(home.join(KEYS)).unwrap();
    let lost_entry = |home: &Path| {
        let empty = json!({"schemaVersion":1, "agents":[]});
        crate::store::state_file::StateFile::store(&home.join(KEYS), &empty).unwrap();
    };
    let other_key = |home: &Path| {
        let text = fs::read_to_string(home.join(KEYS)).unwrap();
        fs::write(
            home.join(KEYS),
            text.replace("workspace-agent", "elsewhere"),
        )
        .unwrap();
    };
    let broken_note =
        |home: &Path| fs::write(home.join("db/_workspace-keys/agent.json"), "{").unwrap();
    let lost_note = |home: &Path| fs::remove_dir_all(home.join(NOTES)).unwrap();
    let lost_both = |home: &Path| {
        lost_file(home);
        lost_note(home);
    };
    let unusable = Err("workspace-keys-unusable");
    // What is done to the restored copy, and what `agent` and `other` then get.
    type Case<'a> = (
        &'a str,
        &'a dyn Fn(&Path),
        Result<(), &'static str>,
        Result<(), &'static str>,
    );
    let cases: [Case<'_>; 7] = [
        ("kept", &keep, Ok(()), Ok(())),
        ("file lost", &lost_file, unusable, unusable),
        ("entry lost", &lost_entry, unusable, Ok(())),
        ("another key", &other_key, unusable, Ok(())),
        ("note broken", &broken_note, unusable, Ok(())),
        ("note lost", &lost_note, Ok(()), Ok(())),
        ("both lost", &lost_both, Ok(()), Ok(())),
    ];
    for (case, change, agent, other) in cases {
        let (home, engine) = restored(root, change);
        let home = home.path();
        for (name, expected) in [("agent", agent), ("other", other)] {
            let at = home.join(format!("workspace-{name}"));
            assert_eq!(recall(&engine, name, &at), expected, "{case} {name}");
            let result = capture(&engine, turn_in(name, &at, &format!("run-{name}")));
            match expected {
                Ok(()) => assert_eq!(result["stored"], 2, "{case} {name}: {result}"),
                Err(reason) => assert_eq!(result["reason"], reason, "{case} {name}"),
            }
        }
        keys_settled(&engine);
        let old = key_of(&at);
        match case {
            // Restored elsewhere, the agent still has the key its cards carry.
            "kept" | "note lost" => {
                assert_eq!(note(home, "agent"), Some(old.clone()), "{case}");
                assert_eq!(entries(home)[0].1, old, "{case}");
                assert!(rows(home, "agent")
                    .iter()
                    .all(|row| row.workspace_key == old));
                assert!(recorder(&engine).reports().is_empty(), "{case}");
            }
            // A backup from before the file: the cards tell.
            "both lost" => {
                assert_eq!(recorder(&engine).reports(), ["earlier-key-found"]);
                assert_eq!(note(home, "agent"), None);
            }
            _ => {}
        }
    }
}

/// Killed between the file and the note, the next start writes the note.
#[test]
fn a_stop_between_the_file_and_the_note_is_finished_by_the_next_start() {
    use crate::context::workspace_keys::{record, STOP_BEFORE_NOTES};
    let scratch = scratch();
    let root = scratch.path();
    let at = root.join("workspace-agent");
    let host = neo_host(root);
    fs::create_dir_all(root.join("db")).unwrap();
    STOP_BEFORE_NOTES.set(true);
    record(&root.join("db"), &key_of(&at), &["agent".to_owned()], 7).unwrap();
    STOP_BEFORE_NOTES.set(false);
    assert_eq!(entries(root), [recorded("agent", &at, &[])]);
    assert_eq!(note(root, "agent"), None);
    // The other half of it, an interrupted write, is no note.
    fs::create_dir_all(root.join(NOTES)).unwrap();
    fs::write(root.join(NOTES).join(".agent.json.1.000000000001.tmp"), "{").unwrap();
    let engine = engine(host);
    assert_eq!(recall(&engine, "agent", &at), Ok(()));
    engine.open(&"agent".parse().unwrap()).unwrap();
    keys_settled(&engine);
    assert_eq!(note(root, "agent"), Some(key_of(&at)));
    assert!(recorder(&engine).reports().is_empty());
}

/// The recovery of a Neo plan asks the host about its own agent only. That the agent may share
/// the directory of a recorded one is settled before it.
#[test]
fn a_plan_of_an_agent_that_shares_a_recorded_directory_is_recovered_first() {
    let scratch = killed("neo-plan");
    let root = scratch.path();
    let at = root.join("workspace-agent");
    for gone in ["db/_capture-admissions", "db/control", NOTES] {
        let _ = fs::remove_dir_all(root.join(gone));
    }
    crate::context::workspace_keys::record(
        &root.join("db"),
        &key_of(&at),
        &["other".to_owned()],
        7,
    )
    .unwrap();
    let host = neo_host(root);
    place(&host, "other", &at);
    assert_eq!(neo_plans_with_content(root), 1);
    let engine = engine(host);
    engine_capture::ProcessCapture::open(&engine, &root.join("db")).unwrap();
    recovery_settled(&engine);
    assert_eq!(neo_plans_with_content(root), 0);
    assert_eq!(capture_state(&engine), None);
}

/// The Node engine files under the directory. What it left there while the agent keeps another
/// key is reported and left alone.
#[test]
fn cards_under_the_new_directory_are_reported() {
    let scratch = scratch();
    let root = scratch.path();
    let (old, new) = (root.join("workspace-agent"), root.join("new"));
    let host = neo_host(root);
    let first = engine(host.clone());
    assert_eq!(
        capture(&first, turn_in("agent", &old, "run-1"))["stored"],
        2
    );
    keys_settled(&first);
    drop(first);
    place(&host, "agent", &new);
    let second = engine(host.clone());
    second.open(&"agent".parse().unwrap()).unwrap();
    keys_settled(&second);
    assert!(recorder(&second).reports().is_empty());
    drop(second);

    let mut row = rows(root, "agent").remove(0);
    row.id = uuid::Uuid::new_v4().to_string();
    row.workspace_id = key_of(&new);
    row.workspace_key = key_of(&new);
    Store::open(&root.join("db/current/agent"), OpenMode::ReadWrite, None)
        .unwrap()
        .upsert(&[row])
        .unwrap();
    let before = fs::read(root.join(KEYS)).unwrap();
    let third = engine(host);
    third.open(&"agent".parse().unwrap()).unwrap();
    keys_settled(&third);
    assert_eq!(recorder(&third).reports(), ["cards-under-the-directory"]);
    let found = ("agent".into(), "cards-under-the-directory".into());
    assert_eq!(findings(root), [found]);
    assert_eq!(recall(&third, "agent", &new), Ok(()));
    assert_eq!(fs::read(root.join(KEYS)).unwrap(), before);
}

struct NoCache;
impl crate::ops::workspace_policy_ops::PolicyInvalidation for NoCache {
    fn invalidate(
        &self,
        _: &str,
        _: &str,
    ) -> Result<(), crate::ops::workspace_policy::PolicyError> {
        Ok(())
    }
}

/// Switched off under the key or under the directory is switched off. Switching on clears both,
/// or it could never be switched on again; switching off sets both, so that the Node engine,
/// which knows the directory only, keeps to it.
#[test]
fn a_switch_under_either_key_holds_and_can_be_turned_back() {
    use crate::contract::WorkspacePolicyOps;
    let scratch = scratch();
    let root = scratch.path();
    let (old, new) = (root.join("workspace-agent"), root.join("new"));
    let host = neo_host(root);
    let first = engine(host.clone());
    first.open(&"agent".parse().unwrap()).unwrap();
    keys_settled(&first);
    drop(first);
    place(&host, "agent", &new);
    let engine = engine(host);
    let store = Arc::new(crate::ops::workspace_policy::PolicyStore::new(&root.join("db")).unwrap());
    let policies = crate::ops::workspace_policy_ops::CallerPolicy::new(
        engine.operations.clone(),
        store.clone(),
        Arc::new(NoCache),
    );
    let who = serde_json::from_value(principal_in("agent", &new)).unwrap();
    let user = serde_json::from_value(json!({"origin":"user","background":false})).unwrap();
    let raw = |at: &Path| {
        store
            .get(&json!({"agentId":"agent","workspaceIdentity":key_of(at)}))
            .unwrap()["enabled"]
            .clone()
    };
    let mut run = 0;
    let mut runs = |expected: bool| {
        run += 1;
        let result = capture(&engine, turn_in("agent", &new, &format!("run-{run}")));
        assert_eq!(result["stored"] == 2, expected, "{run}: {result}");
        let shown = policies.get(&who, &user).unwrap();
        assert_eq!(shown["enabled"], expected);
        assert_eq!(shown["workspaceIdentity"], key_of(&old));
        let listed = policies.list(&who, &user).unwrap();
        let off = listed
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["enabled"] == false);
        assert_eq!(off, !expected, "{listed}");
        shown["revision"].clone()
    };
    let mut revision = runs(true);
    for off_under in [&new, &old] {
        // As the Node engine does it, or as it was before the move.
        let current = store
            .get(&json!({"agentId":"agent","workspaceIdentity":key_of(off_under)}))
            .unwrap();
        store
            .set(
                &json!({"agentId":"agent","workspaceIdentity":key_of(off_under),
                    "enabled":false,"expectedRevision":current["revision"],"actorId":"system"}),
                5,
            )
            .unwrap();
        revision = runs(false);
        let on = json!({"enabled":true,"expectedRevision":revision});
        assert_eq!(policies.set(on, &who, &user).unwrap()["enabled"], true);
        assert_eq!((raw(&old), raw(&new)), (json!(true), json!(true)));
        revision = runs(true);
    }
    let off = json!({"enabled":false,"expectedRevision":revision});
    policies.set(off, &who, &user).unwrap();
    assert_eq!((raw(&old), raw(&new)), (json!(false), json!(false)));
    runs(false);
    // The second key is the engine's own business and not the caller's.
    let forged = json!({"enabled":true,"expectedRevision":1,"directoryIdentity":key_of(&old)});
    assert!(policies.set(forged, &who, &user).is_err());
}

/// `cargo test -p plur1bus-engine --lib -- --ignored --nocapture search_cost`
#[test]
#[ignore = "measurement"]
#[allow(clippy::print_stderr, reason = "the measurement is the output")]
fn search_cost() {
    use std::time::Instant;
    let scratch = scratch();
    let root = scratch.path();
    let at = root.join("workspace-agent");
    let host = neo_host(root);
    let first = engine(host.clone());
    recorder(&first).hold(true);
    capture(&first, turn_in("agent", &at, "run-1"));
    drop(first);
    let store = Store::open(&root.join("db/current/agent"), OpenMode::ReadWrite, None).unwrap();
    let template = rows(root, "agent").remove(0);
    let mut total = 2;
    for size in [1_000, 10_000, 100_000] {
        while total < size {
            let batch: Vec<_> = (0..(size - total).min(5_000))
                .map(|_| {
                    let mut row = template.clone();
                    row.id = uuid::Uuid::new_v4().to_string();
                    row
                })
                .collect();
            total += batch.len();
            store.upsert(&batch).unwrap();
        }
        let _ = fs::remove_dir_all(root.join("db/control"));
        let _ = fs::remove_dir_all(root.join(NOTES));
        // Another path, so that this process has met no file there.
        let (home, unused) = restored(root, |_| {});
        drop(unused);
        // The rows name the directory of the first home.
        let host = neo_host(home.path());
        host.set_workspace(&"agent".parse().unwrap(), at.clone());
        let probe = engine(host);
        let started = Instant::now();
        probe.open(&"agent".parse().unwrap()).unwrap();
        let opened = started.elapsed();
        keys_settled(&probe);
        eprintln!(
            "{size} rows: open {opened:?}, recorded after {:?}, {:?}, {} entries",
            started.elapsed(),
            recorder(&probe).reports(),
            entries(home.path()).len()
        );
    }
}
