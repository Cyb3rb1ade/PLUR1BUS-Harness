//! Today's state after moving a plugin 7.29.3 installation into a new workspace directory, per way
//! the plugin writes a row: what the read check allows, what is served, what background jobs
//! maintain. These tests record what happens, not what is wanted.
//!
//! KNOWN-GAP Z1 (the directory is the workspace key), Z2 (the key is not recorded), Z3 (no
//! mapping after an import), Z4 (`user:v1:` persons), Z5 (cards that name no person or workspace).
//!
//! The read lock of R-Ü9-5 refuses a plugin table before any of this. "Served" is measured with the
//! test-only switch that lifts it on this thread; what ships refuses all of these cards
//! (`engine_plugin_7293_tests`).
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "isolated fixture errors are fatal"
)]

use super::plugin_7293_tests::plugin_7293::{self, card_id, Fixture};
use super::*;
use crate::{
    context::{harness_user_principal, principal_key, RequestContext},
    contract::{testing::FakeHost, MemoryRow},
    jobs::authority::JobAuthority,
    recall::acl,
    rpc::methods,
    store::{identity::canonical_identity, lance::without_read_lock, OpenMode, Store},
};
use std::{fs, path::Path};

const AGENT: &str = plugin_7293::FRESH_AGENT;
/// A day after the cards of the fixture were written.
const NOW: i64 = 1_796_169_600_000;
/// A card of the Harness itself, to show that the job ran.
const CONTROL: u32 = 90;

#[derive(Clone, Copy, PartialEq)]
enum Person {
    /// What the Harness asks with and what a job is granted: `user:v2:`.
    Harness,
    /// What the plugin wrote; recall asks for it once `identity link` joined the two.
    Linked,
}

fn linked() -> String {
    principal_key("telegram", "bot", "peer-1")
}

impl Person {
    fn principal(self) -> String {
        match self {
            Self::Harness => harness_user_principal("fixture-person"),
            Self::Linked => linked(),
        }
    }
}

struct Moved {
    _scratch: tempfile::TempDir,
    host: Arc<FakeHost>,
    engine: ProcessEngine,
    fixture: Fixture,
    workspace: String,
}

fn identity_of(directory: &Path) -> String {
    format!("workspace-dir:v1:{}", directory.display())
}

/// The installation behind a Harness whose agent works in `<root>/workspace`. With `moved`, the
/// plugin had written its cards in another directory.
fn installation(moved: bool) -> Moved {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path().to_owned();
    let host = Arc::new(FakeHost::new(
        root.join("state"),
        serde_json::from_value(json!({
            "baseDbPath":root.join("memory/lancedb-namespaced"),
            "neo":{"enabled":true}, "dailyConsolidation":{"enabled":true}
        }))
        .unwrap(),
    ));
    host.set_now_ms(NOW);
    let directory = root.join("workspace");
    fs::create_dir_all(&directory).unwrap();
    host.set_workspace(&AGENT.parse().unwrap(), directory.clone());
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    let space = engine.embedding().identities().remove(0).space.unwrap();
    let (identity, identity_json, identity_id) = canonical_identity(&space).unwrap();
    let workspace = identity_of(&directory);
    let written_in = if moved {
        identity_of(&root.join("plugin/workspace"))
    } else {
        workspace.clone()
    };
    let person = linked();
    let fixture = plugin_7293::build(
        &root,
        &plugin_7293::Setup {
            identity_json: &identity_json,
            identity_id: &identity_id,
            dimension: usize::try_from(identity.dimension.as_u64().unwrap()).unwrap(),
            workspace_identity: &written_in,
            user_principal: &person,
        },
    );
    Moved {
        _scratch: scratch,
        host,
        engine,
        fixture,
        workspace,
    }
}

impl Moved {
    /// A proved request from the direct chat the cards came from.
    fn principal(&self, person: Person) -> Value {
        json!({"agentId":AGENT, "workspace":self.workspace, "user":person.principal(),
            "channel":"telegram", "accountId":"bot",
            "chat":{"id":"peer-1","kind":"direct"}, "trust":"proved"})
    }

    fn context(&self, person: Person) -> RequestContext {
        RequestContext::build(
            &serde_json::from_value(self.principal(person)).unwrap(),
            &serde_json::from_value(json!({"origin":"user","background":false})).unwrap(),
            self.host.as_ref(),
        )
        .unwrap()
    }

    /// The row `number`, from whichever store holds it.
    fn row(&self, number: u32) -> MemoryRow {
        self.fixture
            .partitions
            .iter()
            .find_map(|partition| {
                let store = Store::open(
                    &self.fixture.base.join(&partition.relative),
                    OpenMode::ReadOnly,
                    None,
                )
                .unwrap();
                store.get(&card_id(number)).unwrap()
            })
            .unwrap_or_else(|| panic!("no row {number}"))
    }

    /// Whether the read check of the store allows the row.
    fn allowed(&self, number: u32, person: Person) -> bool {
        acl::allowed(&self.row(number), &self.context(person)).is_ok()
    }

    /// Whether `memory.show` answers with the card once the read lock is lifted.
    fn served(&self, number: u32, person: Person) -> bool {
        let call = json!({"p":self.principal(person), "a":{"origin":"user","background":false},
            "id":card_id(number)});
        without_read_lock(|| {
            methods::dispatch(&self.engine, "engine.memory.show", &call, &Cancel::never())
        })
        .is_ok()
    }

    /// Put a copy of card `from` into the agent's table that names the agent, `person` and this
    /// workspace.
    fn add_control(&self, from: u32, person: Person) {
        let mut row = self.row(from);
        row.id = card_id(CONTROL);
        row.agent_id = AGENT.into();
        row.owner_user_id = person.principal();
        row.workspace_id = self.workspace.clone();
        row.workspace_key = self.workspace.clone();
        let space = self
            .engine
            .embedding()
            .identities()
            .remove(0)
            .space
            .unwrap();
        let store = Store::open(
            &self.fixture.base.join(AGENT),
            OpenMode::ReadWrite,
            Some(&canonical_identity(&space).unwrap().0),
        )
        .unwrap();
        store.upsert(&[row]).unwrap();
    }

    /// Run `consolidate-daily` for `person` and report which of `numbers` it decayed. The read
    /// lock stays in place: this part of the job runs on a plugin table (R-Ü9-8).
    fn maintained(&self, person: Person, numbers: &[u32]) -> Vec<u32> {
        let before: Vec<_> = numbers
            .iter()
            .map(|&number| self.row(number).last_dynamics_at)
            .collect();
        let authority = JobAuthority::from_host(
            self.host.as_ref(),
            JobName::ConsolidateDaily,
            &AGENT.parse().unwrap(),
            serde_json::from_value(self.principal(person)).unwrap(),
            serde_json::from_value(json!({"origin":"cron","background":true})).unwrap(),
            crate::context::RouteVocabulary::shared(),
        )
        .unwrap();
        self.engine
            .run_authorized_job(
                authority,
                serde_json::from_value(json!({"trigger":"harness"})).unwrap(),
                &Cancel::never(),
            )
            .unwrap();
        numbers
            .iter()
            .zip(before)
            .filter(|&(&number, ref before)| self.row(number).last_dynamics_at != *before)
            .map(|(&number, _)| number)
            .collect()
    }
}

const ROWS: [(&str, u32); 8] = [
    ("captured automatically", plugin_7293::AUTO_CAPTURED),
    ("saved with the tool", plugin_7293::TOOL_SAVED),
    ("shared in the workspace", plugin_7293::WORKSPACE_SHARED),
    ("shared with the person", plugin_7293::USER_SHARED),
    ("reminder", plugin_7293::REMINDER),
    ("dream, private", plugin_7293::DREAM_PRIVATE),
    ("dream, workspace", plugin_7293::DREAM_WORKSPACE),
    ("dream, person", plugin_7293::DREAM_USER),
];

/// `(kind, read check as Harness person, served as Harness person, served as linked person)`.
fn readable(installation: &Moved) -> Vec<(&'static str, bool, bool, bool)> {
    ROWS.iter()
        .map(|&(kind, number)| {
            (
                kind,
                installation.allowed(number, Person::Harness),
                installation.served(number, Person::Harness),
                installation.served(number, Person::Linked),
            )
        })
        .collect()
}

#[test]
fn what_is_readable_without_a_move() {
    assert_eq!(
        readable(&installation(false)),
        [
            ("captured automatically", true, true, true),
            ("saved with the tool", true, true, true),
            ("shared in the workspace", true, true, true),
            ("shared with the person", false, false, true),
            ("reminder", true, true, true),
            ("dream, private", false, false, false),
            ("dream, workspace", false, false, false),
            ("dream, person", false, false, false),
        ]
    );
}

/// KNOWN-GAP Z1, Z3: the move takes the workspace share away.
#[test]
fn what_is_readable_after_a_move() {
    assert_eq!(
        readable(&installation(true)),
        [
            ("captured automatically", true, true, true),
            ("saved with the tool", true, true, true),
            ("shared in the workspace", false, false, false),
            ("shared with the person", false, false, true),
            ("reminder", true, true, true),
            ("dream, private", false, false, false),
            ("dream, workspace", false, false, false),
            ("dream, person", false, false, false),
        ]
    );
}

/// KNOWN-GAP Z5: no row the plugin wrote is maintained, moved or not, for either person.
#[test]
fn background_jobs_maintain_no_plugin_row() {
    for moved in [false, true] {
        for person in [Person::Harness, Person::Linked] {
            let installation = installation(moved);
            installation.add_control(plugin_7293::TOOL_SAVED, person);
            let mut numbers: Vec<_> = ROWS.iter().map(|&(_, number)| number).collect();
            numbers.push(CONTROL);
            assert_eq!(
                installation.maintained(person, &numbers),
                [CONTROL],
                "moved={moved} linked={}",
                person == Person::Linked
            );
        }
    }
}

impl Moved {
    /// The due reminders recall puts into the prompt, once the read lock is lifted.
    fn due_reminders(&self, person: Person) -> String {
        let call = json!({"query":{"query":"water the fixture garden",
            "principal":self.principal(person), "agent":{"origin":"user","background":false}},
            "options":{"reranker":"off"}});
        let out = without_read_lock(|| {
            methods::dispatch(&self.engine, "engine.recall", &call, &Cancel::never())
        })
        .unwrap();
        out["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|block| block["name"] == "reminder")
            .and_then(|block| block["text"].as_str())
            .unwrap_or_default()
            .to_owned()
    }
}

/// KNOWN-GAP Z5: the plugin's reminder names no workspace in `workspaceId` and no agent, so it is
/// a readable card but never a due reminder, moved or not. Delivery asks for the same fields
/// (`jobs/reminder_dispatch.rs`, `filter`).
#[test]
fn the_plugins_reminder_never_falls_due() {
    for moved in [false, true] {
        for person in [Person::Harness, Person::Linked] {
            let installation = installation(moved);
            // Forty days on: the fixture's reminder time has passed.
            installation.host.set_now_ms(NOW + 40 * 86_400_000);
            assert_eq!(installation.due_reminders(person), "", "moved={moved}");
            // Control: the same card with agent, person and this workspace falls due.
            installation.add_control(plugin_7293::REMINDER, person);
            let due = installation.due_reminders(person);
            assert_eq!(due.matches("Water the fixture garden.").count(), 1, "{due}");
        }
    }
}

/// KNOWN-GAP Z1, Z2: the switch that turns capture off for a workspace is filed under the workspace
/// key, and no entry means enabled. A new directory is a new key, so capture runs again.
#[test]
fn a_disabled_capture_comes_back_with_a_new_directory() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let base = root.join("db");
    let host = Arc::new(FakeHost::new(
        root.join("state"),
        serde_json::from_value(json!({"baseDbPath":base, "neo":{"enabled":false},
            "namespaces":{"activeWriteNamespace":"current"}}))
        .unwrap(),
    ));
    host.set_now_ms(NOW);
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    let capture = |directory: &Path, run: &str| {
        fs::create_dir_all(directory).unwrap();
        host.set_workspace(&AGENT.parse().unwrap(), directory.to_owned());
        let turn = serde_json::from_value(json!({"agentId":AGENT,
            "principal":{"agentId":AGENT, "workspace":identity_of(directory), "channel":"cli",
                "accountId":"fixture", "chat":{"id":"fixture","kind":"direct"}, "trust":"inferred"},
            "agent":{"origin":"user","background":false}, "sessionKey":"fixture-session",
            "runId":run, "incognito":false,
            "messages":[{"role":"user","content":
                "Please remember that the fixture test project always uses green labels."}]}))
        .unwrap();
        let handle = engine
            .capture(turn, serde_json::from_value(json!({})).unwrap())
            .unwrap();
        let result = handle
            .done
            .recv_timeout(Duration::from_secs(60))
            .unwrap();
        serde_json::to_value(result).unwrap()["stored"].clone()
    };
    let old = root.join("old-workspace");
    crate::ops::workspace_policy::PolicyStore::new(&base)
        .unwrap()
        .set(
            &json!({"agentId":AGENT, "workspaceIdentity":identity_of(&old),
                "expectedRevision":0, "enabled":false, "actorId":"system"}),
            10_000,
        )
        .unwrap();
    assert_eq!(capture(&old, "run-before"), 0);
    assert_eq!(capture(&root.join("new-workspace"), "run-after"), 1);
}
