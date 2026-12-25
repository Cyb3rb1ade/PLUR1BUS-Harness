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
fn open_decision(root: &Path) -> bool {
    fs::read(state_file(root)).is_ok_and(|state| {
        let state: Value = serde_json::from_slice(&state).unwrap();
        state["complete"] == false
    })
}
/// The rows of this entry in both journals of entries.
fn revisions(root: &Path, id: &str) -> Vec<Value> {
    ["memory-candidates.jsonl", "behavior-cards.jsonl"]
        .iter()
        .flat_map(|file| lines(&journal(root, file)))
        .filter(|row| row["id"] == id)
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

/// A step failed and the engine runs on. The next turn finishes the decision, or the next one.
#[test]
fn a_decision_that_failed_half_way_is_finished_without_a_restart() {
    for by_turn in [true, false] {
        let world = world("Ginsterspeicher", false);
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
        newer["updatedAt"] = json!("2199-01-01T00:00:00.000Z");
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
    world.restart_only();
    assert!(!open_decision(world.root()));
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
        let saved = fs::read(&keys).unwrap();
        let state = fs::read(state_file(world.root())).unwrap();
        if gone {
            fs::remove_file(&keys).unwrap();
        } else {
            fs::write(&keys, b"{\"schemaVersion\":1,").unwrap();
        }
        for _ in 0..7 {
            world.restart_only();
            world.stop();
            assert_eq!(fs::read(state_file(world.root())).unwrap(), state);
        }
        assert_eq!(audit(world.root(), &id), [Value::Null]);
        fs::write(&keys, saved).unwrap();
        world.restart_only();
        world.hears("run-1");
        assert!(listed(&world, &id).is_none(), "gone={gone}");
        assert_eq!(revisions(world.root(), &id).len(), 2, "gone={gone}");
        assert_eq!(audit(world.root(), &id), [Value::Null], "gone={gone}");
        world.stop();
    }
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
