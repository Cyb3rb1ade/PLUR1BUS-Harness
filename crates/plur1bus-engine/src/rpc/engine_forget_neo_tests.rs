//! A tombstone names the Neo turn of the message its card came from (`refs.neo`), and only
//! that one. Every case is a real capture and a real `engine.memory.forget`.
use super::*;
use crate::store::{tombstone::TombstoneRegistry, RowPatch};

pub(super) fn scratch() -> tempfile::TempDir {
    tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap()
}

pub(super) fn open(root: &Path) -> ProcessEngine {
    ProcessEngine::new(neo_host(root), Some(Seam::FlatEmbedder)).unwrap()
}

/// `owner` says `messages` (role and text) in one run.
pub(super) fn say(root: &Path, owner: &str, run: &str, messages: &[(&str, &str)]) -> TurnRecord {
    let mut value = user_turn_value(root, owner, run);
    value["messages"] = messages
        .iter()
        .map(|(role, text)| json!({"role":role,"content":text}))
        .collect();
    serde_json::from_value(value).unwrap()
}

/// A message that is stored as a whole and in pieces. It begins as every other one does, and
/// only the pieces of its end tell it from them.
pub(super) fn long(subject: &str) -> String {
    (1..=12)
        .map(|n| {
            let what = if n < 6 { "shared preface" } else { subject };
            format!("Fact number {n} of the {what} says the label is {}.", n * 7)
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

pub(super) fn journal(root: &Path, name: &str) -> PathBuf {
    let partition = fs::read_dir(root.join("db/_neo/workspaces"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    partition.join(name)
}
pub(super) fn lines(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}
/// The IDs of the turns with this content, of this person and role.
pub(super) fn turns(root: &Path, owner: &str, role: &str, content: &str) -> Vec<String> {
    let owner = crate::context::harness_user_principal(owner);
    lines(&journal(root, "turn-journal.jsonl"))
        .into_iter()
        .filter(|row| {
            row["content"] == content && row["role"] == role && row["ownerUserId"] == json!(owner)
        })
        .map(|row| row["id"].as_str().unwrap().to_owned())
        .collect()
}

/// A journal as it was before run IDs, and as the Node plugin writes it.
pub(super) fn without_runs(root: &Path) {
    let path = journal(root, "turn-journal.jsonl");
    let old: String = lines(&path)
        .into_iter()
        .map(|mut row| {
            row["captureContext"]
                .as_object_mut()
                .unwrap()
                .remove("runId");
            format!("{row}\n")
        })
        .collect();
    fs::write(path, old).unwrap();
}

pub(super) fn card(root: &Path, owner: &str, wanted: impl Fn(&MemoryRow) -> bool) -> MemoryRow {
    let owner = crate::context::harness_user_principal(owner);
    let mut found: Vec<_> = rows(root, "agent")
        .into_iter()
        .filter(|row| row.owner_user_id == owner && row.status == "active" && wanted(row))
        .collect();
    assert!(!found.is_empty());
    found.remove(0)
}

pub(super) fn call(
    engine: &ProcessEngine,
    root: &Path,
    owner: &str,
    method: &str,
    request: Value,
) -> Value {
    let caller = user_turn_value(root, owner, "caller");
    let mut request = request;
    request["p"] = caller["principal"].clone();
    request["a"] = caller["agent"].clone();
    methods::dispatch(engine, method, &request, &Cancel::never())
        .map_err(|error| error.reason)
        .unwrap()
}

/// Forget a card; what its tombstone says about the message, in every line written for it.
pub(super) fn forget(engine: &ProcessEngine, root: &Path, owner: &str, card: &MemoryRow) -> Value {
    let receipt = call(
        engine,
        root,
        owner,
        "engine.memory.forget",
        json!({"id":card.id}),
    );
    assert_eq!(receipt["alreadyForgotten"], false);
    let registry = TombstoneRegistry::new(&root.join("db"), "agent").unwrap();
    let written: Vec<_> = lines(registry.path())
        .into_iter()
        .filter(|row| row["memoryId"] == json!(card.id))
        .collect();
    // Before the card changes: a process that dies in between has said it already.
    let states: Vec<_> = written.iter().map(|row| row["status"].clone()).collect();
    assert_eq!(states, ["attempted", "committed"]);
    assert_eq!(written[0]["refs"], written[1]["refs"]);
    let refs = written[1]["refs"]["neo"].clone();
    let texts = [&card.text, &card.evidence_quote];
    let plain = refs.to_string();
    assert!(texts.iter().all(|text| !plain.contains(text.as_str())));
    assert!(rows(root, "agent")
        .iter()
        .any(|row| row.id == card.id && row.status == "deleted"));
    refs
}
fn named(refs: &Value) -> Vec<String> {
    assert_eq!(refs["v"], 1, "{refs}");
    let turns = refs["turns"].as_array().unwrap();
    assert!(turns.iter().all(|turn| turn["extent"] == "message"));
    turns
        .iter()
        .map(|turn| turn["id"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn a_tombstone_names_the_message_of_its_card_and_no_other() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = open(root);
    assert_eq!(
        capture(&engine, user_turn(root, "owner-a", "run-a"))["stored"],
        2
    );
    // The same words from somebody else, in a chat of their own.
    let mut theirs = serde_json::to_value(user_turn(root, "owner-b", "run-b")).unwrap();
    theirs["sessionKey"] = json!("agent:agent:somebody-else");
    let theirs: TurnRecord = serde_json::from_value(theirs).unwrap();
    assert_eq!(capture(&engine, theirs)["stored"], 2);
    assert_eq!(turns(root, "owner-b", "user", USER).len(), 1);
    // The same words from the assistant, and a longer message that begins with them.
    let longer = format!("{USER} The bridge is closed.");
    let more = [("assistant", USER), ("user", longer.as_str())];
    assert_eq!(
        capture(&engine, say(root, "owner-a", "run-c", &more))["stored"],
        2
    );
    let mine = card(root, "owner-a", |row| {
        row.text == USER && row.source_message_role == "user"
    });
    let refs = forget(&engine, root, "owner-a", &mine);
    assert_eq!(refs["match"], "run", "{refs}");
    assert_eq!(named(&refs), turns(root, "owner-a", "user", USER));
    assert_eq!(named(&refs).len(), 1);
    engine.close(None).unwrap();
}

/// A piece of a long message leads to the whole of it, with and without run IDs. Another
/// message with the same first two hundred characters stays.
#[test]
fn a_piece_leads_to_its_message_and_not_to_one_that_begins_alike() {
    for old in [false, true] {
        let scratch = scratch();
        let root = scratch.path();
        let engine = open(root);
        let (harbor, garden) = (long("harbor project"), long("garden project"));
        assert_eq!(harbor[..200], garden[..200]);
        for (run, message) in [("run-harbor", &harbor), ("run-garden", &garden)] {
            capture(&engine, say(root, "owner-a", run, &[("user", message)]));
        }
        if old {
            without_runs(root);
        }
        let piece = card(root, "owner-a", |row| {
            row.text.contains("harbor") && row.text.len() < harbor.len() / 2
        });
        let refs = forget(&engine, root, "owner-a", &piece);
        assert_eq!(refs["match"], if old { "text" } else { "run" }, "{refs}");
        assert_eq!(named(&refs), turns(root, "owner-a", "user", &harbor));
        assert_eq!(named(&refs).len(), 1);
        engine.close(None).unwrap();
    }
}

/// The Node plugin puts who spoke in which group before the text of a card, not of a message.
#[test]
fn a_piece_from_a_group_leads_to_its_message() {
    for (origin, expected) in [("group", 1), ("dm", 0)] {
        let scratch = scratch();
        let root = scratch.path();
        let engine = open(root);
        let harbor = long("harbor project");
        let said = say(root, "owner-a", "run-harbor", &[("user", &harbor)]);
        capture(&engine, said);
        without_runs(root);
        let piece = card(root, "owner-a", |row| {
            row.text.contains("harbor") && row.text.len() < harbor.len() / 2
        });
        let table = root.join("db/current/agent");
        let store = Store::open(&table, OpenMode::ReadWrite, None).unwrap();
        let patch = RowPatch {
            text: Some(format!("Anna in „Garden Trees“: {}", piece.text)),
            origin: Some(origin.into()),
            ..RowPatch::default()
        };
        store.patch(&piece.id, &patch).unwrap();
        drop(store);
        let piece = card(root, "owner-a", |row| row.id == piece.id);
        let refs = forget(&engine, root, "owner-a", &piece);
        assert_eq!(named(&refs).len(), expected, "{refs}");
        engine.close(None).unwrap();
    }
}

/// A corrected card has another text than its message. The run leads there, and without one
/// the card it replaced.
#[test]
fn a_corrected_card_leads_to_the_message_of_the_first_one() {
    for old in [false, true] {
        let scratch = scratch();
        let root = scratch.path();
        let engine = open(root);
        let (harbor, garden) = (long("harbor project"), long("garden project"));
        for (run, message) in [("run-harbor", &harbor), ("run-garden", &garden)] {
            capture(&engine, say(root, "owner-a", run, &[("user", message)]));
        }
        if old {
            without_runs(root);
        }
        let piece = card(root, "owner-a", |row| {
            row.text.contains("harbor") && row.text.len() < harbor.len() / 2
        });
        let corrected = "The harbor labels are all grey now.";
        call(
            &engine,
            root,
            "owner-a",
            "engine.memory.correct",
            json!({"id":piece.id,"newText":corrected}),
        );
        if !old {
            // The replaced card need not be there any more.
            let table = root.join("db/current/agent");
            let store = Store::open(&table, OpenMode::ReadWrite, None).unwrap();
            store.delete(&[piece.id.as_str()]).unwrap();
        }
        let successor = card(root, "owner-a", |row| row.text == corrected);
        let refs = forget(&engine, root, "owner-a", &successor);
        assert_eq!(refs["match"], if old { "text" } else { "run" }, "{refs}");
        assert_eq!(named(&refs), turns(root, "owner-a", "user", &harbor));
        assert_eq!(named(&refs).len(), 1);
        engine.close(None).unwrap();
    }
}

/// A merged card leads to the messages of the cards in it.
#[test]
fn a_merged_card_leads_to_the_messages_of_its_sources() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = open(root);
    let other = "The backup of the test project runs every night at two.";
    capture(&engine, say(root, "owner-a", "run-1", &[("user", USER)]));
    capture(&engine, say(root, "owner-a", "run-2", &[("user", other)]));
    let source = card(root, "owner-a", |row| row.text == other);
    let merged = card(root, "owner-a", |row| row.text == USER);
    let store = Store::open(&root.join("db/current/agent"), OpenMode::ReadWrite, None).unwrap();
    let lineage = json!([source.id, "valid-time:0:0"]).to_string();
    let patch = RowPatch {
        merged_from: Some(lineage),
        ..RowPatch::default()
    };
    store.patch(&merged.id, &patch).unwrap();
    drop(store);
    let merged = card(root, "owner-a", |row| row.text == USER);
    let mut expected = turns(root, "owner-a", "user", USER);
    expected.extend(turns(root, "owner-a", "user", other));
    expected.sort();
    assert_eq!(expected.len(), 2);
    assert_eq!(named(&forget(&engine, root, "owner-a", &merged)), expected);
    engine.close(None).unwrap();
}

/// A behavior card names the reaction it came from and not the turn, so it is listed.
#[test]
fn the_behavior_cards_of_the_message_are_named_too() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = open(root);
    let wrong = "Nein, das ist falsch, bitte antworte immer kurz und auf Deutsch.";
    let praise = "Ja, genau so ist es richtig, bitte antworte weiter so ausführlich.";
    capture(&engine, say(root, "owner-a", "run-1", &[("user", wrong)]));
    capture(&engine, say(root, "owner-a", "run-2", &[("user", praise)]));
    let turn = turns(root, "owner-a", "user", wrong);
    let reactions: Vec<_> = lines(&journal(root, "reaction-ledger.jsonl"))
        .into_iter()
        .filter(|row| row["turnId"] == json!(turn[0]))
        .map(|row| row["id"].clone())
        .collect();
    let behavior = lines(&journal(root, "behavior-cards.jsonl"));
    let mine: Vec<_> = behavior
        .iter()
        .filter(|row| reactions.contains(&row["sourceSignals"][0]))
        .map(|row| row["id"].clone())
        .collect();
    assert!(!mine.is_empty() && mine.len() < behavior.len());
    let refs = forget(
        &engine,
        root,
        "owner-a",
        &card(root, "owner-a", |row| row.text == wrong),
    );
    assert_eq!(refs["derived"], json!(mine), "{refs}");
    engine.close(None).unwrap();
}

/// Forgetting never depends on the journals: one that is damaged leaves the search open, one
/// that is not there has nothing to find.
#[test]
fn a_card_is_forgotten_whatever_the_journals_are() {
    for (how, expected) in [("damaged", "open"), ("directory", "open"), ("gone", "none")] {
        let scratch = scratch();
        let root = scratch.path();
        let engine = open(root);
        capture(&engine, user_turn(root, "owner-a", "run-a"));
        let path = journal(root, "turn-journal.jsonl");
        match how {
            "damaged" => fs::write(&path, "{\"id\":\n").unwrap(),
            _ => fs::remove_file(&path).unwrap(),
        }
        if how == "directory" {
            fs::create_dir(&path).unwrap();
        }
        let mine = card(root, "owner-a", |row| row.text == USER);
        let refs = forget(&engine, root, "owner-a", &mine);
        assert_eq!(refs["match"], expected, "{how}: {refs}");
        assert!(named(&refs).is_empty());
        engine.close(None).unwrap();
    }
}

/// A turn can reach the journal after its card is gone (its Neo step was put off). The
/// tombstone says how to recognize it.
#[test]
fn a_turn_that_comes_later_can_be_recognized() {
    use crate::neo::forgotten_source::message_key;
    let media = "<!-- media-output-id: 0a1b2c3d-4e5f -->\n";
    let spaced = format!("  \n {}", long("harbor project"));
    for (role, message) in [
        ("user", USER.to_owned()),
        ("user", spaced),
        ("assistant", format!("{media}{ASSISTANT}")),
    ] {
        let scratch = scratch();
        let root = scratch.path();
        let engine = open(root);
        capture(&engine, say(root, "owner-a", "run-a", &[(role, &message)]));
        let path = journal(root, "turn-journal.jsonl");
        let turn = lines(&path).remove(0);
        fs::remove_file(&path).unwrap();
        let refs = forget(&engine, root, "owner-a", &card(root, "owner-a", |_| true));
        let key = message_key(turn["content"].as_str().unwrap());
        let source = json!({"runId":"run-a","role":role,"messageKey":key});
        assert_eq!(refs["sources"], json!([source]), "{refs}");
        assert_eq!(turn["captureContext"]["runId"], "run-a");
        assert_eq!(turn["role"], role);
        engine.close(None).unwrap();
    }
}

/// The card leaves out a media marker at the beginning, the turn keeps it.
#[test]
fn a_media_marker_does_not_hide_the_message() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = open(root);
    let message = format!("<!-- media-output-id: 0a1b2c3d-4e5f -->\n{ASSISTANT}");
    let said = say(root, "owner-a", "run-a", &[("assistant", &message)]);
    capture(&engine, said);
    without_runs(root);
    let mine = card(root, "owner-a", |row| row.text == ASSISTANT);
    let refs = forget(&engine, root, "owner-a", &mine);
    assert_eq!(refs["match"], "text", "{refs}");
    assert_eq!(named(&refs).len(), 1);
    engine.close(None).unwrap();
}

/// Two people in one session: the second says a sentence of the first and one of their own.
/// Both messages reach the journal, a repetition adds nothing, and forgetting one person's card
/// names that person's message and leaves the other's as it is.
#[test]
fn two_people_can_say_the_same_in_one_session() {
    let own = "The harbor crane is painted green.";
    for (forgets, stays) in [("owner-b", "owner-a"), ("owner-a", "owner-b")] {
        let scratch = scratch();
        let root = scratch.path();
        let engine = open(root);
        capture(&engine, say(root, "owner-a", "run-a", &[("user", USER)]));
        let path = journal(root, "turn-journal.jsonl");
        let first = fs::read_to_string(&path).unwrap();
        let both = [("user", USER), ("user", own)];
        capture(&engine, say(root, "owner-b", "run-b", &both));
        let written = fs::read_to_string(&path).unwrap();
        assert!(written.starts_with(&first));
        assert_eq!(lines(&path).len(), 3);
        for (owner, said) in [("owner-a", &both[..1]), ("owner-b", &both[..])] {
            // The same person says it again.
            capture(&engine, say(root, owner, "run-again", said));
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), written);
        assert_eq!(turns(root, "owner-b", "user", own).len(), 1);
        let (gone, kept) = (
            turns(root, forgets, "user", USER),
            turns(root, stays, "user", USER),
        );
        assert_eq!((gone.len(), kept.len()), (1, 1));
        assert_ne!(gone, kept);
        let mine = card(root, forgets, |row| row.text == USER);
        let refs = forget(&engine, root, forgets, &mine);
        assert_eq!(named(&refs), gone, "{refs}");
        assert!(!refs.to_string().contains(&kept[0]), "{refs}");
        assert_eq!(fs::read_to_string(&path).unwrap(), written);
        let theirs = card(root, stays, |row| row.text == USER);
        assert_eq!(named(&forget(&engine, root, stays, &theirs)), kept);
        engine.close(None).unwrap();
    }
}

/// The Node plugin shares the registry and the journals. It reads both as before, refuses the
/// deleted text, and what it appends is read here.
#[test]
fn the_node_plugin_reads_what_a_forget_wrote() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = open(root);
    capture(&engine, user_turn(root, "owner-a", "run-a"));
    let mine = card(root, "owner-a", |row| row.text == USER);
    let refs = forget(&engine, root, "owner-a", &mine);
    assert_eq!(named(&refs).len(), 1);
    let turn = lines(&journal(root, "turn-journal.jsonl")).remove(0);
    let script = r#"
import {createRequire} from 'node:module';import path from 'node:path';import {pathToFileURL} from 'node:url';
let root;try{root=path.dirname(createRequire(path.join(process.cwd(),'package.json')).resolve('@cyb3rb1ade/plur1bus-memory/package.json'));}
catch{throw new Error('run pnpm test:prep (the engine package is not installed)');}
const load=(file)=>import(pathToFileURL(path.join(root,file)));
const [api,guard,neo]=[await load('lib/tombstone.js'),await load('lib/tombstone-write-guard.js'),await load('lib/neo-arch.js')];
const [base,turnText,cardText]=process.argv.slice(1);const turn=JSON.parse(turnText);const card=JSON.parse(cardText);
const registry=api.readTombstonesFromRegistry(base,'agent');
const write=(text)=>guard.assertCardWriteAllowed({baseDbPath:base,agentId:'agent',text,ownerUserId:card.ownerUserId,workspaceKey:card.workspaceKey});
const refused=write(card.text).blocking?.memoryId,allowed=write('Another text altogether.').allowed;
const requester={requesterAgentId:turn.agentId,requesterWorkspaceKey:turn.workspaceKey};
const turns=neo.createNeoStore(path.join(base,'_neo'),turn.workspaceKey,{readOnly:true}).readTurns(200,requester);
const origin=api.findTombstoneByOriginId(base,'agent',card.id)?.memoryId;
api.appendTombstoneToRegistry(base,'agent',{...registry.at(-1),memoryId:'10000000-0000-4000-8000-000000000002'});
console.log(JSON.stringify({statuses:registry.map(row=>row.status),refs:registry.at(-1).refs,refused,allowed,origin,
  turns:turns.map(row=>({id:row.id,captureContext:row.captureContext}))}));
"#;
    let core = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/core");
    let output = std::process::Command::new("node")
        .args(["--input-type=module", "-e", script])
        .arg(root.join("db"))
        .arg(turn.to_string())
        .arg(serde_json::to_string(&mine).unwrap())
        .current_dir(core)
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{error}");
    let node: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(node["statuses"], json!(["attempted", "committed"]));
    assert_eq!(node["refs"]["neo"], refs);
    assert_eq!(node["origin"], json!(mine.id));
    // By this tombstone and not because the registry seems damaged.
    assert_eq!(node["refused"], json!(mine.id), "{node}");
    assert_eq!(node["allowed"], true, "{node}");
    let turns = node["turns"].as_array().unwrap();
    assert_eq!(turns.len(), 2, "{node}");
    assert!(turns
        .iter()
        .all(|turn| turn["captureContext"]["runId"] == "run-a"));
    // The line that Node appended kept what it does not know.
    let registry = TombstoneRegistry::new(&root.join("db"), "agent").unwrap();
    let read = registry.read(false).unwrap();
    assert_eq!((read.tombstones.len(), read.corrupt_lines), (3, 0));
    assert_eq!(lines(registry.path())[2]["refs"]["neo"], refs);
    engine.close(None).unwrap();
}
