//! `engine.memory.curation.resolve` is cut off half-way: the process is gone, or a step failed.
//! The decision is carried out once, or given up and said to be. It stops nobody.
use super::*;
use crate::neo::revisions::CUT_OFF;

/// After each of them something durable is written.
const STAGES: [&str; 4] = ["prepared", "audit", "revision", "queue"];

fn resolve(world: &World, id: &str) -> Result<Value, String> {
    let caller = user_turn_value(world.root(), "owner-a", "caller");
    let request = json!({"id":id,"p":caller["principal"],"a":caller["agent"]});
    let method = "engine.memory.curation.keep";
    methods::dispatch(&world.engine, method, &request, &Cancel::never())
        .map_err(|error| error.reason.to_string())
}
fn items(world: &World) -> Vec<Value> {
    world.curation()["items"].as_array().unwrap().clone()
}
fn listed(world: &World, id: &str) -> Option<Value> {
    items(world).into_iter().find(|item| item["id"] == id)
}
/// Decide about an entry that says `text`, and stop after `stage`.
fn cut_off(world: &World, stage: &'static str, text: &str) -> String {
    let item = items(world)
        .into_iter()
        .find(|item| item.to_string().contains(text))
        .unwrap();
    let id = item["id"].as_str().unwrap().to_owned();
    CUT_OFF.set(Some(stage));
    let cut = resolve(world, &id);
    CUT_OFF.set(None);
    assert!(cut.is_err(), "{stage}: {cut:?}");
    assert!(open_decision(world.root()), "{stage}");
    id
}
fn state_file(root: &Path) -> PathBuf {
    journal(root, "native-revision-state.json")
}
/// What `1staid check` hears after `days`: the decisions that are open, and those given up.
fn told(world: &World, days: i64) -> (u64, u64) {
    let base = world.root().join("db");
    let now = world.host.now_ms() + days * 24 * HOUR;
    let state = crate::neo::check::check(&base, &base.join("_neo"), now).unwrap();
    assert_eq!(
        (&state["root"], &state["captures"]),
        (&Value::Null, &Value::Null)
    );
    let count = |key: &str| state[key].as_u64().unwrap();
    (count("cutOff"), count("givenUp"))
}
fn open_decision(root: &Path) -> bool {
    fs::read(state_file(root)).is_ok_and(|state| {
        let state: Value = serde_json::from_slice(&state).unwrap();
        state["complete"] == false
    })
}
/// The rows of this entry in both journals of entries, without those that only say that its text
/// is embedded.
fn revisions(root: &Path, id: &str) -> Vec<Value> {
    ["memory-candidates.jsonl", "behavior-cards.jsonl"]
        .iter()
        .flat_map(|file| lines(&journal(root, file)))
        .filter(|row| row["id"] == id && row["embeddingStatus"] != "fresh")
        .collect()
}
/// What the audit says about this entry: `None` for the decision, or its outcome.
fn audit(root: &Path, id: &str) -> Vec<Value> {
    lines(&root.join("workspace-agent/.adaptive-learning/destructive-ops.jsonl"))
        .into_iter()
        .filter(|row| row["recordId"] == id)
        .map(|row| row["outcome"].clone())
        .collect()
}
impl World {
    fn stop(&self) {
        self.engine.close(None).unwrap();
    }
}

#[test]
fn a_decision_that_was_cut_off_is_carried_out_once_and_stops_nobody() {
    let marker = "Kornblumenspeicher";
    for copied in [false, true] {
        for stage in STAGES {
            let case = format!("{stage} copied={copied}");
            let mut world = world(marker, false);
            let id = cut_off(&world, stage, "");
            world.stop();
            if copied {
                renewed(&world.root().join("db"));
            }
            world.restart_only();
            assert!(!open_decision(world.root()), "{case}");
            world.hears("run-1");
            assert!(listed(&world, &id).is_none(), "{case}");
            assert_eq!(revisions(world.root(), &id).len(), 2, "{case}");
            assert_eq!(audit(world.root(), &id), [Value::Null], "{case}");
            let next = items(&world)[0]["id"].as_str().unwrap().to_owned();
            assert_eq!(resolve(&world, &next).unwrap()["ok"], true, "{case}");
            assert!(listed(&world, &next).is_none(), "{case}");
            world.stop();
        }
    }
}

/// The decision is bound to the workspace key: `workspace-key` counts it as unfinished work.
#[test]
fn a_decision_that_was_cut_off_holds_back_another_workspace_key() {
    let mut world = world("Waldmeisterspeicher", false);
    cut_off(&world, "audit", "");
    world.stop();
    let neo = world.root().join("db/_neo");
    let waiting = || crate::neo::capture_journal::pending_work(&neo).unwrap();
    let (work, unreadable) = waiting();
    assert!(
        work.len() == 1 && work[0].0 == "agent" && unreadable == 0,
        "{work:?}"
    );
    assert!(work[0].1.starts_with("workspace-dir:"), "{work:?}");
    world.restart_only();
    world.stop();
    assert_eq!(waiting(), (vec![], 0));
}

/// A step failed and the engine runs on. The next turn finishes the decision, or the next one.
#[test]
fn a_decision_that_failed_half_way_is_finished_without_a_restart() {
    for by_turn in [true, false] {
        let world = world("Ginsterspeicher", false);
        // Once capture is open nobody looks for a decision by himself.
        world.hears("run-0");
        recovery_settled(&world.engine);
        let id = cut_off(&world, "audit", "");
        if by_turn {
            world.hears("run-1");
        } else {
            // The caller asks again: it is done already.
            assert_eq!(resolve(&world, &id).unwrap_err(), "not-found");
        }
        assert!(listed(&world, &id).is_none());
        assert_eq!(revisions(world.root(), &id).len(), 2);
        assert_eq!(audit(world.root(), &id), [Value::Null]);
        world.stop();
    }
}

/// Whoever finds the decision, it stays the one of the person who made it.
#[test]
fn a_decision_is_finished_for_its_own_person_by_the_turn_of_another() {
    let world = world("Brombeerspeicher", false);
    // Once capture is open nobody looks for a decision by himself.
    world.hears("run-0");
    recovery_settled(&world.engine);
    let id = cut_off(&world, "audit", "");
    let owner = revisions(world.root(), &id)[0]["ownerUserId"].clone();
    let theirs = "The other person keeps a spare key in the red box.";
    let turn = say(world.root(), "owner-b", "run-b", &[("user", theirs)]);
    capture(&world.engine, turn);
    assert_eq!(said(world.root(), theirs), 1);
    assert!(!open_decision(world.root()));
    let rows = revisions(world.root(), &id);
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter().all(|row| row["ownerUserId"] == owner),
        "{rows:?}"
    );
    assert_eq!(audit(world.root(), &id), [Value::Null]);
    assert!(listed(&world, &id).is_none());
    world.stop();
}

/// The entry says something else by now. What the list shows is what the journal has, and the
/// audit does not claim a decision that was never carried out.
#[test]
fn a_decision_that_fits_no_longer_is_given_up_and_the_audit_says_so() {
    for stage in STAGES {
        let mut world = world("Arnikaspeicher", false);
        let id = cut_off(&world, stage, "");
        world.stop();
        let mut newer = revisions(world.root(), &id).remove(0);
        newer["statement"] = json!("Something else entirely");
        let now = chrono::DateTime::from_timestamp_millis(world.host.now_ms()).unwrap();
        newer["updatedAt"] = json!(now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        let file = ["memory-candidates.jsonl", "behavior-cards.jsonl"]
            .map(|file| journal(world.root(), file))
            .into_iter()
            .find(|file| lines(file).iter().any(|row| row["id"] == *id))
            .unwrap();
        let mut text = fs::read_to_string(&file).unwrap();
        text.push_str(&format!("{newer}\n"));
        fs::write(&file, &text).unwrap();
        world.restart_only();
        assert!(!open_decision(world.root()), "{stage}");
        let kept = fs::read_to_string(&file).unwrap();
        assert!(kept.starts_with(&text), "{stage}: no row is taken away");
        let shown = listed(&world, &id).unwrap().to_string();
        assert!(
            shown.contains("Something else entirely"),
            "{stage}: {shown}"
        );
        let expected: &[Value] = match stage {
            "prepared" => &[],
            "audit" => &[Value::Null, json!("withdrawn")],
            // It was carried out, and changed again afterwards.
            _ => &[Value::Null],
        };
        assert_eq!(audit(world.root(), &id), expected, "{stage}");
        world.hears("run-1");
        assert_eq!(resolve(&world, &id).unwrap()["ok"], true, "{stage}");
        world.stop();
    }
}

#[test]
fn a_decision_about_a_message_forgotten_since_is_given_up() {
    let mut world = world("Lavendelspeicher", false);
    let marker = world.marker;
    let id = cut_off(&world, "audit", marker);
    let before = revisions(world.root(), &id);
    world.forget();
    world.stop();
    assert_eq!(told(&world, 0), (1, 0));
    world.restart_only();
    assert!(!open_decision(world.root()));
    // It is told for a week.
    assert_eq!(told(&world, 0), (0, 1));
    assert_eq!(told(&world, 7), (0, 1));
    assert_eq!(told(&world, 8), (0, 0));
    assert!(listed(&world, &id).is_none());
    assert_eq!(revisions(world.root(), &id), before);
    let said = audit(world.root(), &id);
    assert_eq!(said, [Value::Null, json!("withdrawn")]);
    world.hears("run-1");
    world.stop();
}

/// Capture was switched off for the workspace: the person may not decide there any more.
#[test]
fn a_decision_in_a_workspace_that_was_switched_off_is_given_up() {
    let mut world = world("Vogelbeerspeicher", false);
    let id = cut_off(&world, "audit", "");
    world.stop();
    let turn = turn_of(world.root(), "run-1", &[("user", "x".into())]);
    let context =
        crate::context::RequestContext::build(&turn.principal, &turn.agent, world.host.as_ref())
            .unwrap();
    crate::ops::workspace_policy::PolicyStore::new(&world.root().join("db"))
        .unwrap()
        .set(
            &json!({"agentId":"agent","workspaceIdentity":context.workspace_key,
                "expectedRevision":0,"enabled":false,"actorId":"system"}),
            10_000,
        )
        .unwrap();
    world.restart_only();
    assert!(!open_decision(world.root()));
    assert_eq!(revisions(world.root(), &id).len(), 1);
    let said = audit(world.root(), &id);
    assert_eq!(said, [Value::Null, json!("withdrawn")]);
    world.stop();
}

/// A key file that cannot be used is no answer about the workspace: the decision waits for the
/// repair like everything else, however often the engine starts.
#[test]
fn a_decision_waits_while_the_key_file_cannot_be_used() {
    for gone in [false, true] {
        let mut world = world("Kreuzdornspeicher", false);
        let id = cut_off(&world, "audit", "");
        world.stop();
        let keys = world.root().join("db/control/workspace-keys.json");
        // Put back as it was, also with its mode: a file others can read is refused.
        let saved = world.root().join("workspace-keys.saved");
        let state = fs::read(state_file(world.root())).unwrap();
        fs::rename(&keys, &saved).unwrap();
        if !gone {
            fs::write(&keys, b"{\"schemaVersion\":1,").unwrap();
        }
        for _ in 0..7 {
            world.restart_only();
            world.stop();
            assert_eq!(fs::read(state_file(world.root())).unwrap(), state);
        }
        assert_eq!(audit(world.root(), &id), [Value::Null]);
        fs::rename(&saved, &keys).unwrap();
        world.restart_only();
        world.hears("run-1");
        assert!(listed(&world, &id).is_none(), "gone={gone}");
        assert_eq!(revisions(world.root(), &id).len(), 2, "gone={gone}");
        assert_eq!(audit(world.root(), &id), [Value::Null], "gone={gone}");
        world.stop();
    }
}

/// The agent has moved and no key is written down: the decision waits, and it alone is a sign of the
/// earlier key. With that key it is carried out once.
#[test]
fn a_decision_waits_while_nobody_has_said_which_key_the_agent_keeps() {
    let mut world = world("Elsbeerenspeicher", false);
    let id = cut_off(&world, "audit", "");
    world.stop();
    let root = world.root().to_owned();
    let control = root.join("db/control");
    let keys = control.join("workspace-keys.json");
    let (saved, notes) = (root.join("saved.json"), root.join("db/_workspace-keys"));
    fs::rename(&keys, &saved).unwrap();
    moved(&notes, &root.join("saved-notes"));
    // This process has met the file; a new root is one that it has not.
    let state = fs::read(state_file(&root)).unwrap();
    let (work, _) = crate::neo::capture_journal::pending_work(&root.join("db/_neo")).unwrap();
    let old = work[0].1.clone();
    assert_eq!(
        old,
        format!(
            "workspace-dir:v1:{}",
            root.join("workspace-agent").display()
        )
    );
    let new = root.join("moved");
    fs::create_dir_all(&new).unwrap();
    let agent = "agent".parse().unwrap();
    world.host.set_workspace(&agent, new);
    crate::context::workspace_keys::forget_store(&root.join("db"));
    assert!(crate::context::workspace_keys::undecided(world.host.as_ref(), &agent, &old).unwrap());
    for _ in 0..7 {
        world.restart_only();
        world.stop();
        assert_eq!(fs::read(state_file(&root)).unwrap(), state);
        assert!(!keys.exists());
    }
    assert_eq!(audit(&root, &id), [Value::Null]);
    moved(&root.join("saved-notes"), &notes);
    fs::rename(&saved, &keys).unwrap();
    world.restart_only();
    world.stop();
    assert!(!open_decision(&root));
    assert_eq!(revisions(&root, &id).len(), 2);
}

/// Nor is a configuration that cannot be read: the host then does not say where the agent works,
/// which is not the same as an agent without a workspace.
#[test]
fn a_decision_waits_while_the_host_cannot_name_the_workspace() {
    let mut world = world("Zaubernussspeicher", false);
    let id = cut_off(&world, "audit", "");
    world.stop();
    let state = fs::read(state_file(world.root())).unwrap();
    fs::write(world.root().join("fail"), "").unwrap();
    let host = Arc::new(CrashHost {
        inner: world.host.clone(),
        root: world.root().to_owned(),
        phase: "recovery-fails".into(),
    });
    let engine =
        ProcessEngine::with_job_completion(host, Some(Seam::FlatEmbedder), &world.completion)
            .unwrap();
    engine_capture::ProcessCapture::open(&engine, &world.root().join("db")).unwrap();
    recovery_settled(&engine);
    engine.close(None).unwrap();
    assert_eq!(fs::read(state_file(world.root())).unwrap(), state);
    assert_eq!(audit(world.root(), &id), [Value::Null]);
    world.restart_only();
    assert!(!open_decision(world.root()));
    assert_eq!(audit(world.root(), &id), [Value::Null]);
    world.stop();
}

/// So does a policy file that cannot be read: it does not say that capture is off.
#[test]
fn a_decision_waits_while_the_policy_cannot_be_read() {
    let mut world = world("Heckenrosenspeicher", false);
    let id = cut_off(&world, "audit", "");
    world.stop();
    let policy = world.root().join("db/control/workspace-policy.json");
    assert!(!policy.exists());
    fs::create_dir_all(policy.parent().unwrap()).unwrap();
    fs::write(&policy, b"{").unwrap();
    world.restart_only();
    assert!(open_decision(world.root()));
    world.stop();
    fs::remove_file(&policy).unwrap();
    world.restart_only();
    assert!(!open_decision(world.root()));
    assert_eq!(audit(world.root(), &id), [Value::Null]);
    world.stop();
}

/// What this process has open at or below `dir`.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn held_below(dir: &Path) -> Vec<PathBuf> {
    let list = if cfg!(target_os = "linux") {
        "/proc/self/fd"
    } else {
        "/dev/fd"
    };
    let entries = fs::read_dir(list).unwrap().flatten();
    let numbers = entries.filter_map(|entry| entry.file_name().to_str()?.parse::<i32>().ok());
    let mut held: Vec<_> = numbers
        .collect::<Vec<_>>()
        .into_iter()
        .filter_map(path_of)
        .filter_map(|path| Some(path.strip_prefix(dir).ok()?.to_owned()))
        .collect();
    held.sort();
    held
}
#[cfg(target_os = "linux")]
fn path_of(number: i32) -> Option<PathBuf> {
    fs::read_link(format!("/proc/self/fd/{number}")).ok()
}
#[cfg(target_os = "macos")]
fn path_of(number: i32) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let mut path = [0_u8; libc::PATH_MAX as usize];
    // SAFETY: F_GETPATH writes at most PATH_MAX bytes; a number that is closed by now only fails.
    let found = unsafe { libc::fcntl(number, libc::F_GETPATH, path.as_mut_ptr()) };
    let end = path.iter().position(|byte| *byte == 0)?;
    (found != -1).then(|| std::ffi::OsStr::from_bytes(&path[..end]).into())
}

/// Windows moves no directory in which a closed engine still has something open, and a restored backup
/// takes the place of the store by a move. Elsewhere only the open handle shows it.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_closed_engine_has_nothing_of_the_store_open() {
    type Use = fn(&World);
    let uses: [(&str, Use); 5] = [
        ("nothing", |_| {}),
        ("a list", |world| drop(items(world))),
        ("a decision", |world| {
            let id = items(world)[0]["id"].as_str().unwrap().to_owned();
            resolve(world, &id).unwrap();
        }),
        ("a decision that was cut off", |world| {
            cut_off(world, "audit", "");
        }),
        ("a turn and a job", |world| world.hears("run-1")),
    ];
    let left: Vec<_> = uses
        .into_iter()
        .filter_map(|(what, act)| {
            let world = world("Schneeballspeicher", false);
            act(&world);
            world.stop();
            // What was still running when it closed may ask once more.
            let native = &world.engine.memory.as_ref().unwrap().native;
            assert!(!native.has_a_journal(), "{what}");
            let held = held_below(&world.root().join("db"));
            (!held.is_empty()).then_some((what, held))
        })
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

/// A decision that failed keeps no lease: what is open afterwards is what one that was carried out leaves.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_decision_that_failed_holds_no_lock() {
    let open = |stage: Option<&'static str>| {
        let world = world("Pfaffenhutspeicher", false);
        match stage {
            Some(stage) => drop(cut_off(&world, stage, "")),
            None => {
                let id = items(&world)[0]["id"].as_str().unwrap().to_owned();
                resolve(&world, &id).unwrap();
            }
        }
        let held = held_below(world.root());
        world.stop();
        held
    };
    let carried_out = open(None);
    assert!(
        !carried_out.is_empty(),
        "the running engine has its store open"
    );
    for stage in STAGES {
        assert_eq!(open(Some(stage)), carried_out, "{stage}");
    }
}
