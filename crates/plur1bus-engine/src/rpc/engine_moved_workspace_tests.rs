//! Today's state after moving a plugin 7.29.3 installation into a new workspace directory, per way
//! the plugin writes a row: what the read check allows, what is served, what background jobs
//! maintain. These tests record what happens, not what is wanted.
//!
//! Z1 and Z2 are there: an entry in `control/workspace-keys.json` keeps the old key, and the
//! engine writes the entry of an agent it knew before the move. After an import an operator does
//! (`workspace_key`, Z3). So is Z5: the run of the agent's owner maintains the private cards that name
//! no person. And Z4: `control/linked-persons.json` says whose a `user:v1:` is (`linked_persons` below);
//! what is measured here without that file is what holds until somebody says so.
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
    /// Somebody else of the Harness.
    Other,
}

fn linked() -> String {
    principal_key("telegram", "bot", "peer-1")
}

impl Person {
    fn principal(self) -> String {
        match self {
            Self::Harness => harness_user_principal("fixture-person"),
            Self::Linked => linked(),
            Self::Other => harness_user_principal("somebody-else"),
        }
    }
}

struct Moved {
    _scratch: tempfile::TempDir,
    host: Arc<FakeHost>,
    engine: ProcessEngine,
    fixture: Fixture,
    /// The key of the directory the agent works in, which is what the Core sends.
    workspace: String,
    /// The key the plugin's rows carry.
    written_in: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Move {
    /// The agent works where the plugin worked.
    None,
    /// In another directory, and no file says so.
    Unrecorded,
    /// In another directory, with the old key as its fixed one.
    Fixed,
    /// As after an import: in the directory the home gives it, and an operator has set the key
    /// before the first start.
    Set,
}

/// `plur1bus memory workspace-key set` with the key the cards in `base` carry.
fn set_by_command(home: &Path, base: &Path, key: &str) {
    use crate::workspace_key::{id_of, run, Action, Apply, Request};
    let config = json!({"schemaVersion":1, "engine":{"baseDbPathOverride":base},
        "agents":{AGENT:{}}});
    fs::write(home.join("config.json"), config.to_string()).unwrap();
    let call = |apply| {
        run(&Request {
            home: home.to_owned(),
            action: Action::Set {
                agent: AGENT.into(),
                key: id_of(key),
                share_with: Vec::new(),
            },
            apply,
            paths: false,
        })
        .unwrap()
        .value
    };
    let revision = call(None)["revision"].as_str().unwrap().to_owned();
    let done = call(Some(Apply {
        revision,
        backup: home.join("backups/copy"),
    }));
    assert_eq!(done["applied"], true);
}

fn write_keys(base: &Path, agent: &str, key: &str) {
    crate::store::state_file::StateFile::store(
        &base.join("control/workspace-keys.json"),
        &json!({"schemaVersion":1, "agents":[{"agentId":agent, "workspaceKey":key,
            "source":"import", "recordedAt":NOW}]}),
    )
    .unwrap();
}

fn identity_of(directory: &Path) -> String {
    format!("workspace-dir:v1:{}", directory.display())
}

/// The installation behind a Harness whose agent works in `<root>/workspace`. After a move, the
/// plugin had written its cards in another directory.
fn installation(moved: Move) -> Moved {
    installation_of(moved, &linked())
}

/// The same with cards and a reminder of `person`, as the plugin names one.
fn installation_of(moved: Move, person: &str) -> Moved {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path().to_owned();
    let host = Arc::new(FakeHost::new(
        root.join("state"),
        serde_json::from_value(json!({
            "baseDbPath":root.join("memory/lancedb-namespaced"),
            "neo":{"enabled":true}, "dailyConsolidation":{"enabled":true},
            "duplicateThreshold":1.01
        }))
        .unwrap(),
    ));
    host.set_now_ms(NOW);
    let home = root.join("home");
    let directory = if moved == Move::Set {
        home.join("agents").join(AGENT).join("workspace")
    } else {
        root.join("workspace")
    };
    fs::create_dir_all(&directory).unwrap();
    host.set_workspace(&AGENT.parse().unwrap(), directory.clone());
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    let space = engine.embedding().identities().remove(0).space.unwrap();
    let (identity, identity_json, identity_id) = canonical_identity(&space).unwrap();
    let workspace = identity_of(&directory);
    let written_in = if moved == Move::None {
        workspace.clone()
    } else {
        identity_of(&root.join("plugin/workspace"))
    };
    let fixture = plugin_7293::build(
        &root,
        &plugin_7293::Setup {
            identity_json: &identity_json,
            identity_id: &identity_id,
            dimension: usize::try_from(identity.dimension.as_u64().unwrap()).unwrap(),
            workspace_identity: &written_in,
            user_principal: person,
        },
    );
    if moved == Move::Fixed {
        write_keys(&fixture.base, AGENT, &written_in);
    }
    if moved == Move::Set {
        set_by_command(&home, &fixture.base, &written_in);
    }
    Moved {
        _scratch: scratch,
        host,
        engine,
        fixture,
        workspace,
        written_in,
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

    /// Put a copy of card `from` into the agent's table that names the agent, `person` and the
    /// workspace of its requests.
    fn add_control(&self, from: u32, person: Person) {
        let mut row = self.row(from);
        row.id = card_id(CONTROL);
        row.agent_id = AGENT.into();
        row.owner_user_id = person.principal();
        let key = self.context(person).workspace_key;
        row.workspace_id = key.clone();
        row.workspace_key = key;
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

    /// Run `consolidate-daily` for `person`, as the owner of the agent or not, and report which of
    /// `numbers` it decayed. The read lock stays in place: this part of the job runs on a plugin table
    /// (R-Ü9-8).
    fn maintained(&self, person: Person, owner: bool, numbers: &[u32]) -> Vec<u32> {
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
        let authority = if owner {
            authority.with_agent_owner()
        } else {
            authority
        };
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
        readable(&installation(Move::None)),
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

/// The old key as the fixed one gives back what a move takes away, and nothing beyond it; the
/// command writes it as a file by hand would.
#[test]
fn with_the_old_key_a_move_takes_nothing_away() {
    for moved in [Move::Fixed, Move::Set] {
        assert_eq!(
            readable(&installation(moved)),
            readable(&installation(Move::None)),
            "{moved:?}"
        );
    }
}

/// RS2-11a, with the lock in place and over the tables as 7.29.3 writes them: recall in the direct chat
/// the cards came from reads these and no others, and another direct chat reads none.
#[test]
fn recall_opens_the_installation_to_the_chat_the_cards_came_from() {
    for person in [Person::Harness, Person::Linked] {
        let installation = installation(Move::None);
        let mut config = serde_json::to_value(installation.host.config()).unwrap();
        config["recall"] = json!({"contextWeighting":{"recall":"imported"}});
        let config = serde_json::from_value(config).unwrap();
        installation.host.set_config(config);
        let recall = |peer: &str| {
            let mut principal = installation.principal(person);
            principal["chat"]["id"] = json!(peer);
            let call = json!({"query":{"query":"What about the fixture garden?",
                "principal":principal, "agent":{"origin":"user","background":false}},
                "options":{"reranker":"off"}});
            methods::dispatch(
                &installation.engine,
                "engine.recall",
                &call,
                &Cancel::never(),
            )
            .map(|answer| answer.to_string())
            .map_err(|error| error.reason)
        };
        assert_eq!(
            recall("peer-1").unwrap_err(),
            "native-recall-deletions-unverified"
        );
        let partitions = installation.fixture.partitions.iter();
        let tables = partitions
            .map(|partition| partition.relative.to_str().unwrap().replace('\\', "/"))
            .collect::<Vec<_>>();
        imported_tests::record(&installation.fixture.base, &tables);
        let (own, other) = (recall("peer-1").unwrap(), recall("peer-2").unwrap());
        for number in [1, plugin_7293::AUTO_CAPTURED, plugin_7293::TOOL_SAVED] {
            assert!(own.contains(&card_id(number)), "{number}: {own}");
            assert!(!other.contains(&card_id(number)), "{number}: {other}");
        }
        // Two parts of a group message, a card without a chat, a dream and a forgotten card.
        for number in [3, 4, 7, 8, plugin_7293::DREAM_PRIVATE] {
            for text in [&own, &other] {
                assert!(!text.contains(&card_id(number)), "{number}: {text}");
            }
        }
    }
}

/// Without the entry the move takes the workspace share away.
#[test]
fn what_is_readable_after_a_move_nobody_recorded() {
    assert_eq!(
        readable(&installation(Move::Unrecorded)),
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

/// The private cards the plugin filed under the agent alone are maintained by the run of the agent's
/// owner and by nobody else's. They name no workspace, so a move changes nothing. What is shared, a
/// reminder and a dream are maintained by no run (KNOWN-GAP Z4 for those of a person).
#[test]
fn background_jobs_maintain_the_cards_without_a_person_for_the_owner_alone() {
    for moved in [Move::None, Move::Unrecorded, Move::Fixed] {
        for person in [Person::Harness, Person::Linked] {
            for owner in [false, true] {
                let installation = installation(moved);
                installation.add_control(plugin_7293::TOOL_SAVED, person);
                let mut numbers: Vec<_> = ROWS.iter().map(|&(_, number)| number).collect();
                numbers.push(CONTROL);
                let without_a_person: &[u32] = if owner {
                    &[plugin_7293::AUTO_CAPTURED, plugin_7293::TOOL_SAVED]
                } else {
                    &[]
                };
                assert_eq!(
                    installation.maintained(person, owner, &numbers),
                    [without_a_person, &[CONTROL]].concat(),
                    "{moved:?} linked={} owner={owner}",
                    person == Person::Linked
                );
            }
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

/// A plugin reminder that names no person but its direct chat comes up in that chat, for whoever
/// is there, and only with the key of the directory it says. After a move that is the fixed key.
#[test]
fn a_plugin_reminder_without_a_person_comes_up_in_its_chat() {
    for (moved, count) in [(Move::None, 1), (Move::Unrecorded, 0), (Move::Fixed, 1)] {
        for person in [Person::Harness, Person::Linked] {
            let installation = installation(moved);
            let table = installation.fixture.base.join(AGENT);
            let runtime = tokio::runtime::Runtime::new().unwrap();
            runtime.block_on(async {
                let connection = lancedb::connect(table.to_str().unwrap());
                let connection = connection.execute().await.unwrap();
                let memories = connection.open_table("memories").execute().await.unwrap();
                let reminder = format!("id = '{}'", card_id(plugin_7293::REMINDER));
                let update = memories.update().only_if(reminder);
                let update = update.column("ownerUserId", "''");
                update.execute().await.unwrap();
            });
            installation.host.set_now_ms(NOW + 40 * 86_400_000);
            let due = installation.due_reminders(person);
            let found = due.matches("Water the fixture garden.").count();
            assert_eq!(found, count, "{moved:?} {due}");
        }
    }
}

/// The plugin's reminder that names a person falls due for that person, in the workspace whose
/// directory it says; after a move that is the fixed key. Until somebody says who that is
/// (`linked_persons`), nobody of the Harness is.
#[test]
fn the_plugins_reminder_falls_due_for_its_person_alone() {
    for (moved, count) in [(Move::None, 1), (Move::Unrecorded, 0), (Move::Fixed, 1)] {
        for person in [Person::Harness, Person::Linked] {
            let installation = installation(moved);
            // Forty days on: the fixture's reminder time has passed.
            installation.host.set_now_ms(NOW + 40 * 86_400_000);
            let due = installation.due_reminders(person);
            let found = due.matches("Water the fixture garden.").count();
            let expected = if person == Person::Linked { count } else { 0 };
            assert_eq!(found, expected, "{moved:?} {due}");
            if found > 0 {
                // It was shown, and comes up once.
                assert_eq!(installation.due_reminders(person), "");
                continue;
            }
            // Control: the same card with agent, person and this workspace falls due.
            installation.add_control(plugin_7293::REMINDER, person);
            let due = installation.due_reminders(person);
            assert_eq!(due.matches("Water the fixture garden.").count(), 1, "{due}");
        }
    }
}

/// The switch that turns capture off for a workspace is filed under the workspace key, and no
/// entry means enabled. The engine wrote the key down when the agent first spoke, so the switch
/// holds in a new directory. After an import nobody has written it down, and capture runs again:
/// the import does not take the switch over.
#[test]
fn a_disabled_capture_stays_off_in_a_new_directory() {
    for (known, stored) in [(true, 0), (false, 1)] {
        let scratch =
            tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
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
        let keys = engine.keys.as_ref().unwrap();
        let capture = |directory: &Path, run: &str| {
            fs::create_dir_all(directory).unwrap();
            host.set_workspace(&AGENT.parse().unwrap(), directory.to_owned());
            let turn = serde_json::from_value(json!({"agentId":AGENT,
                "principal":{"agentId":AGENT, "workspace":identity_of(directory), "channel":"cli",
                    "accountId":"fixture", "chat":{"id":"fixture","kind":"direct"},
                    "trust":"inferred"},
                "agent":{"origin":"user","background":false}, "sessionKey":"fixture-session",
                "runId":run, "incognito":false,
                "messages":[{"role":"user","content":
                    "Please remember that the fixture test project always uses green labels."}]}))
            .unwrap();
            let handle = engine
                .capture(turn, serde_json::from_value(json!({})).unwrap())
                .unwrap();
            let result = handle.done.recv_timeout(Duration::from_secs(60)).unwrap();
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
        keys.hold(!known);
        assert_eq!(capture(&old, "run-before"), 0);
        if known {
            assert!(keys.settled(Duration::from_secs(60)));
        }
        assert_eq!(capture(&root.join("new-workspace"), "run-after"), stored);
        keys.hold(false);
        assert!(keys.settled(Duration::from_secs(60)));
        // The switch names the old key, so the new directory is not taken for the right one.
        let expected: &[&str] = if known { &[] } else { &["earlier-key-found"] };
        assert_eq!(keys.reports(), expected);
    }
}

/// The read lock on plugin tables stands. A fixed key makes the plugin's shared folder reachable
/// again, and with it an agent whose own table is the engine's loses every read until the lock
/// is lifted; without the entry it does not see the folder and is served. Capture goes on.
#[test]
fn the_reopened_share_of_a_plugin_locks_the_reads_of_an_agent_with_a_clean_table() {
    const CLEAN: &str = "agent-clean";
    let installation = installation(Move::Unrecorded);
    // The file is written by hand here.
    installation.engine.keys.as_ref().unwrap().hold(true);
    let directory = installation._scratch.path().join("clean-workspace");
    fs::create_dir_all(&directory).unwrap();
    installation
        .host
        .set_workspace(&CLEAN.parse().unwrap(), directory.clone());
    let mut principal = installation.principal(Person::Harness);
    principal["agentId"] = json!(CLEAN);
    principal["workspace"] = json!(identity_of(&directory));
    let origin = json!({"origin":"user","background":false});
    let capture = |run: &str, text: &str| {
        let turn = serde_json::from_value(json!({"agentId":CLEAN, "principal":principal,
            "agent":origin, "sessionKey":"fixture-session", "runId":run, "incognito":false,
            "messages":[{"role":"user","content":text}]}))
        .unwrap();
        let handle = installation
            .engine
            .capture(turn, serde_json::from_value(json!({})).unwrap())
            .unwrap();
        let result = handle.done.recv_timeout(Duration::from_secs(60)).unwrap();
        serde_json::to_value(result).unwrap()
    };
    let read = || {
        [
            (
                "engine.recall",
                json!({"query":{"query":"Which labels does the test project use?",
                "principal":principal, "agent":origin}, "options":{"reranker":"off"}}),
            ),
            (
                "engine.memory.list",
                json!({"p":principal, "a":origin, "q":{"since":0}}),
            ),
        ]
        .map(|(method, params)| {
            methods::dispatch(&installation.engine, method, &params, &Cancel::never())
                .map(drop)
                .map_err(|error| error.reason)
        })
    };
    let first = capture(
        "run-1",
        "Please remember that the fixture test project always uses green labels.",
    );
    assert_eq!(first["stored"], 1, "{first}");
    assert_eq!(read(), [Ok(()), Ok(())]);

    write_keys(&installation.fixture.base, CLEAN, &installation.written_in);
    let locked = Err("native-recall-origin-unverified");
    assert_eq!(read(), [locked, locked]);
    let second = capture(
        "run-2",
        "Please remember that the harbour inventory is counted every second Friday.",
    );
    assert_eq!(second["stored"], 1, "{second}");

    // What waits behind the lock: the share, with the two cards of its own beside it.
    without_read_lock(|| assert_eq!(read(), [Ok(()), Ok(())]));
    let share = json!({"p":principal, "a":origin, "id":card_id(plugin_7293::WORKSPACE_SHARED)});
    let show = || {
        methods::dispatch(
            &installation.engine,
            "engine.memory.show",
            &share,
            &Cancel::never(),
        )
        .is_ok()
    };
    assert!(without_read_lock(show));
    assert!(!show());
}

#[path = "engine_linked_persons_tests.rs"]
mod linked_persons;
