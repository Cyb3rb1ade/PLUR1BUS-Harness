//! The store lies in other files and directories than before: restored from a backup, copied to
//! a new disk, moved with its home. Neo and the open captures go on as in the original.
use super::*;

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
/// Windows does not move a directory while anybody, such as a virus scanner, has a file in it open.
fn moved(from: &Path, to: &Path) {
    let started = std::time::Instant::now();
    while let Err(error) = fs::rename(from, to) {
        let waits = cfg!(windows) && started.elapsed() < Duration::from_secs(10);
        assert!(waits, "{error}");
        std::thread::sleep(Duration::from_millis(20));
    }
}
/// The same bytes under the same path, in new files and directories.
fn renewed(dir: &Path) {
    let aside = dir.with_file_name("aside");
    moved(dir, &aside);
    all_of(&aside, dir);
    fs::remove_dir_all(&aside).unwrap();
}
/// The store as a version without IDs left it.
fn as_before(root: &Path) {
    use sha2::{Digest, Sha256};
    let neo = root.join("db/_neo");
    let _ = fs::remove_file(neo.join("root-id.json"));
    let _ = fs::remove_file(root.join("db/_capture-admissions/root-id.json"));
    let workspace = root.join("workspace-agent");
    for dir in fs::read_dir(neo.join("workspaces")).unwrap().flatten() {
        for file in fs::read_dir(dir.path()).unwrap().flatten() {
            let name = file.file_name().into_string().unwrap();
            // The seal of the derived files names no owner.
            if !name.starts_with("native-") || name == "native-derived-seal.json" {
                continue;
            }
            let mut value: Value = serde_json::from_slice(&fs::read(file.path()).unwrap()).unwrap();
            let space = name == "native-vector-space.json";
            let own = if space {
                value.clone()
            } else {
                value["ownership"].clone()
            };
            let paths = format!(
                r#""workspaceDirectory":{},"neoRoot":{}}}"#,
                json!(workspace),
                json!(neo)
            );
            let head = format!(
                r#"{{"version":1,"agentId":{},"ownerUserId":{},"workspaceIdentity":{},{paths}"#,
                own["agentId"], own["ownerUserId"], own["workspaceIdentity"],
            );
            let mut proof: Value = serde_json::from_str(&head).unwrap();
            proof["workspaceFileIdentity"] = json!("1:2");
            proof["neoRootFileIdentity"] = json!("1:3");
            fs::remove_file(file.path()).unwrap();
            if space {
                proof.as_object_mut().unwrap().remove("agentId");
                proof.as_object_mut().unwrap().remove("ownerUserId");
                proof["spaceId"] = value["spaceId"].clone();
                proof["dimensions"] = value["dimensions"].clone();
                fs::write(file.path(), proof.to_string()).unwrap();
                continue;
            }
            value["ownership"] = proof;
            let digest = format!("{:x}", Sha256::digest(head.as_bytes()));
            let kind = name.rsplit_once('-').unwrap().0;
            let earlier = file.path().with_file_name(format!("{kind}-{digest}.json"));
            fs::write(earlier, value.to_string()).unwrap();
        }
    }
}
fn said(root: &Path, text: &str) -> usize {
    let mut found = 0;
    for dir in fs::read_dir(root.join("db/_neo/workspaces"))
        .unwrap()
        .flatten()
    {
        found += lines(&dir.path().join("turn-journal.jsonl"))
            .iter()
            .filter(|row| row["content"].as_str().unwrap().contains(text))
            .count();
    }
    found
}
fn vectors(root: &Path) -> usize {
    let index = fs::read(journal(root, "vector-index.json")).unwrap();
    let index: Value = serde_json::from_slice(&index).unwrap();
    index["entries"].as_object().unwrap().len()
}
impl World {
    /// A turn is recorded, its session counted on and its text embedded.
    fn hears(&self, run: &str) {
        let text = format!("Der Zaun am Hafen ist nach {run} grün gestrichen worden.");
        let turn = turn_of(self.root(), run, &[("user", text.clone())]);
        capture(&self.engine, turn);
        assert_eq!(said(self.root(), &text), 1, "{run}");
        let drained = self.run(JobName::EmbeddingDrain);
        assert_eq!(drained.reason, None, "{drained:?}");
    }
    /// The files of this world in another home, with an engine of its own.
    fn moved(&self) -> World {
        let scratch = scratch();
        all_of(self.root(), scratch.path());
        let host = neo_host(scratch.path());
        let mut config = serde_json::to_value(self.host.config()).unwrap();
        config["baseDbPath"] = serde_json::to_value(host.config()).unwrap()["baseDbPath"].clone();
        host.set_config(serde_json::from_value(config).unwrap());
        let engine = started(&host, &self.completion);
        World {
            marker: self.marker,
            scratch,
            host,
            engine,
            completion: self.completion.clone(),
            prompts: self.prompts.clone(),
            meanwhile: self.meanwhile.clone(),
        }
    }
}

#[test]
fn a_restored_store_records_and_embeds_on() {
    for (marker, before) in [("Elsbeerspeicher", false), ("Schlehdornspeicher", true)] {
        let mut world = world(marker, false);
        world.hears("run-0");
        let embedded = vectors(world.root());
        world.engine.close(None).unwrap();
        if before {
            as_before(world.root());
        }
        renewed(&world.root().join("db"));
        world.engine = started(&world.host, &world.completion);
        recovery_settled(&world.engine);
        world.hears("run-1");
        let after = vectors(world.root());
        assert!(after > embedded, "{after} {embedded}");
        world.restart();
        world.hears("run-2");
        let files = fs::read_dir(journal(world.root(), "").as_path()).unwrap();
        let checkpoints = files
            .flatten()
            .filter(|file| {
                file.file_name()
                    .to_string_lossy()
                    .starts_with("native-hook-state-")
            })
            .count();
        assert_eq!(checkpoints, 1, "the sessions go on in one file");
        world.engine.close(None).unwrap();
    }
}

#[test]
fn a_moved_home_records_and_embeds_on() {
    for (marker, before) in [("Kornellspeicher", false), ("Traubenkirschspeicher", true)] {
        let world = world(marker, false);
        world.hears("run-0");
        world.engine.close(None).unwrap();
        if before {
            as_before(world.root());
        }
        let moved = world.moved();
        recovery_settled(&moved.engine);
        let embedded = vectors(moved.root());
        moved.hears("run-1");
        assert!(vectors(moved.root()) > embedded);
        moved.engine.close(None).unwrap();
    }
}

/// An ordinary store from before the ID is taken over without a report that something is left.
/// With a file that does not belong there it says so.
#[test]
fn a_takeover_reports_only_what_it_leaves() {
    use crate::{neo::session_store::SessionStore, rpc::diagnostics::reported};
    let world = world("Apfelrosenspeicher", false);
    world.hears("run-0");
    world.engine.close(None).unwrap();
    let turn = user_turn(world.root(), "owner-a", "run-0");
    for foreign in [false, true] {
        as_before(world.root());
        if foreign {
            let name = format!("native-hook-state-{}.json", "0".repeat(64));
            fs::write(journal(world.root(), &name), "{}").unwrap();
        }
        reported::take();
        let neo = SessionStore::open(&world.root().join("db/_neo"), world.host.clone()).unwrap();
        let session = crate::text::js::JsString::from("agent:agent:main");
        neo.read(&turn.principal, &turn.agent, &session, &Cancel::never())
            .unwrap();
        let left: &[_] = if foreign {
            &[("neo-root", "earlier-file-left")]
        } else {
            &[]
        };
        assert_eq!(reported::take(), left);
    }
}

/// Receipts of merges, inserts, duplicates, interferences and conflicts from before the ID.
#[test]
fn what_does_not_run_yet_stops_neither_recording_nor_embedding() {
    let mut world = world("Felsenbirnenspeicher", false);
    world.hears("run-0");
    world.engine.close(None).unwrap();
    as_before(world.root());
    renewed(&world.root().join("db"));
    for kind in [
        "durable-merge",
        "normal-store",
        "normal-duplicate",
        "interference",
        "conflict-application",
    ] {
        let name = format!("native-{kind}-{}.json", "0".repeat(64));
        let receipt = json!({"version":1,"proof":{"version":1},"stage":0,"complete":false});
        fs::write(journal(world.root(), &name), receipt.to_string()).unwrap();
    }
    world.engine = started(&world.host, &world.completion);
    recovery_settled(&world.engine);
    world.hears("run-1");
    world.curation();
    world.engine.close(None).unwrap();
}

/// How many captures are open.
fn open_captures(root: &Path) -> usize {
    let (retained, unreadable) = crate::capture::retained_by_agent(&root.join("db")).unwrap();
    assert_eq!(unreadable, 0);
    usize::try_from(retained.values().sum::<u64>()).unwrap()
}
const OPEN: &str = "ist die Werkstatt am Hafen montags geschlossen";

/// The store as a backup finds it while `turn` is being captured.
fn picture(world: &World, turn: TurnRecord, text: &'static str) -> PathBuf {
    let picture = world.root().join("picture");
    let (from, to) = (world.root().join("db"), picture.clone());
    let hook = EmbedHook::on(text, move |_, _| {
        if !to.exists() {
            all_of(&from, &to);
        }
    });
    capture(&world.engine, turn);
    drop(hook);
    assert!(picture.exists());
    picture
}
fn put_back(world: &mut World, picture: &Path) {
    let base = world.root().join("db");
    fs::remove_dir_all(&base).unwrap();
    moved(picture, &base);
    assert_eq!(open_captures(world.root()), 1);
    world.engine = started(&world.host, &world.completion);
    engine_capture::ProcessCapture::open(&world.engine, &base).unwrap();
    recovery_settled(&world.engine);
}

#[test]
fn an_open_capture_is_finished_in_the_copy() {
    for (marker, before) in [("Weissdornspeicher", false), ("Schwarzdornspeicher", true)] {
        let mut world = world(marker, false);
        let text = format!("Bitte merke dir: Wegen {marker} {OPEN}.");
        let turn = turn_of(world.root(), "run-open", &[("user", text.clone())]);
        let picture = picture(&world, turn, marker);
        world.engine.close(None).unwrap();
        if before {
            earlier_records(&picture, world.root());
        }
        put_back(&mut world, &picture);
        assert_eq!(open_captures(world.root()), 0);
        let cards = rows(world.root(), "agent");
        let cards = cards.iter().filter(|row| row.text.contains(OPEN)).count();
        assert_eq!(cards, 1, "{marker}");
        assert_eq!(said(world.root(), OPEN), 1, "{marker}");
        world.engine.close(None).unwrap();
    }
}
/// The open records as a version without IDs wrote them.
fn earlier_records(picture: &Path, root: &Path) {
    let admissions = picture.join("_capture-admissions");
    fs::remove_file(admissions.join("root-id.json")).unwrap();
    for scope in fs::read_dir(&admissions).unwrap().flatten() {
        if !scope.path().is_dir() || scope.file_name() == ".leases" {
            continue;
        }
        for file in fs::read_dir(scope.path()).unwrap().flatten() {
            let mut value: Value = serde_json::from_slice(&fs::read(file.path()).unwrap()).unwrap();
            let proof = value["record"]["proof"].as_object_mut().unwrap();
            proof.remove("rootId").unwrap();
            proof.insert("workspacePath".into(), json!(root));
            proof.insert("workspaceIdentity".into(), json!("1:2"));
            proof.insert(
                "rootPath".into(),
                json!(root.join("db/_capture-admissions")),
            );
            proof.insert("rootIdentity".into(), json!("1:3"));
            fs::write(file.path(), value.to_string()).unwrap();
        }
    }
}

/// The restore of a backup adds the deletions that were recorded since. This backup has the
/// journal rows of the message already: like all rows of forgotten messages they stay in the
/// file and no reader gets them, and the capture that goes on adds none. Without them it writes
/// none: `unfinished_work_brings_back_nothing_that_was_forgotten_before_the_move`.
#[test]
fn an_open_capture_of_a_message_forgotten_since_stays_forgotten() {
    let mut world = world("Eibischspeicher", false);
    let marker = world.marker;
    let text = format!("Bitte merke dir: Wegen {marker} {OPEN}.");
    let turn = turn_of(world.root(), "run-open", &[("user", text.clone())]);
    let picture = picture(&world, turn, "Eibischspeicher");
    let card = card(world.root(), "owner-a", |row| row.text.contains(OPEN));
    world.forget_card(&card.id);
    world.engine.close(None).unwrap();
    // Beside the store: a restore adds to the record and never takes it back.
    assert!(world.root().join("_tombstones").is_dir());
    let told = |base: &Path| -> Vec<(RecordKind, Value)> {
        let partition = fs::read_dir(base.join("_neo/workspaces")).unwrap();
        let partition = partition.flatten().next().unwrap().path();
        let files = [
            (RecordKind::Turns, "turn-journal.jsonl"),
            (RecordKind::Candidates, "memory-candidates.jsonl"),
            (RecordKind::Episodes, "episodes.jsonl"),
        ];
        let rows = files.into_iter().flat_map(|(kind, name)| {
            let rows = lines(&partition.join(name)).into_iter();
            rows.map(move |row| (kind, row))
        });
        rows.filter(|(_, row)| row.to_string().contains(OPEN))
            .collect()
    };
    let backed_up = told(&picture);
    assert!(!backed_up.is_empty());
    put_back(&mut world, &picture);
    assert_eq!(open_captures(world.root()), 0);
    let cards = rows(world.root(), "agent");
    assert!(cards.iter().all(|row| !row.text.contains(OPEN)));
    let base = world.root().join("db");
    let left = told(&base);
    let texts = |told: &[(RecordKind, Value)]| -> Vec<String> {
        told.iter().map(|(_, row)| row.to_string()).collect()
    };
    assert_eq!(texts(&left), texts(&backed_up));
    let forgotten = crate::neo::sources::Forgotten::read(&base, "agent").unwrap();
    for (kind, row) in left {
        let row = crate::text::json::parse_json(&row.to_string()).unwrap();
        assert!(forgotten.hides(kind, &row));
    }
    world.engine.close(None).unwrap();
}

/// A restored engine does not capture under a new ID while the old one is lost.
#[test]
fn captures_wait_for_the_lost_id_of_their_open_records() {
    let mut world = world("Ligusterspeicher", false);
    let marker = world.marker;
    let text = format!("Bitte merke dir: Wegen {marker} {OPEN}.");
    let turn = turn_of(world.root(), "run-open", &[("user", text)]);
    let picture = picture(&world, turn, "Ligusterspeicher");
    world.engine.close(None).unwrap();
    let id = picture.join("_capture-admissions/root-id.json");
    let saved = fs::read(&id).unwrap();
    fs::remove_file(&id).unwrap();
    let base = world.root().join("db");
    let state = || crate::neo::check::check(&base, &base.join("_neo"), 0).unwrap();
    assert_eq!(
        (&state()["root"], &state()["captures"]),
        (&Value::Null, &Value::Null)
    );
    put_back(&mut world, &picture);
    assert_eq!(open_captures(world.root()), 1, "it waits");
    world.engine.close(None).unwrap();
    // The check says it from the files alone, and changes nothing.
    assert_eq!(state()["captures"], "root-id-missing");
    let neo = base.join("_neo/root-id.json");
    let whole = fs::read(&neo).unwrap();
    fs::write(&neo, b"{").unwrap();
    assert_eq!(state()["root"], "root-id-damaged");
    fs::write(&neo, whole).unwrap();
    assert_eq!(state()["root"], Value::Null);
    let id = world.root().join("db/_capture-admissions/root-id.json");
    assert!(!id.exists());
    fs::write(&id, saved).unwrap();
    world.restart_only();
    assert_eq!(open_captures(world.root()), 0);
    assert_eq!(said(world.root(), OPEN), 1);
    world.engine.close(None).unwrap();
}
impl World {
    /// Start again after the engine was closed, and finish what is open.
    fn restart_only(&mut self) {
        self.engine = started(&self.host, &self.completion);
        engine_capture::ProcessCapture::open(&self.engine, &self.root().join("db")).unwrap();
        recovery_settled(&self.engine);
    }
}

#[path = "engine_cut_off_decision_tests.rs"]
mod decisions;
