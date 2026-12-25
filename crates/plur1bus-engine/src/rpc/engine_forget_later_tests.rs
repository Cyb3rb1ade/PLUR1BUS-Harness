//! A tombstone that does not name the message of its card gets that later, in the background.
//! It never hides less than before, unless the message is known for certain.
use super::{
    forget_neo::{
        call, card, forget, journal, lines, long, open, say, scratch, turns, without_runs,
    },
    *,
};
use crate::{
    neo::{
        forgotten_source::message_key, merged::RecordKind, sources::Forgotten,
        turn_batch::MessageMetadata,
    },
    ops::tombstone_refs::{MissingRefs, Run},
    store::{tombstone::content_fingerprint, RowPatch},
};

/// Forget a card as an earlier version or the Node plugin did: nothing names its message.
fn bury(root: &Path, card: &MemoryRow, refs: &Value) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    let mut row = json!({"schemaVersion":1,"tombstoneId":id,"memoryId":card.id,
        "canonicalOriginId":card.id,"agentId":"agent","scope":card.scope,
        "workspaceId":card.workspace_id,"workspaceKey":card.workspace_key,
        "ownerUserId":card.owner_user_id,"storedBy":card.stored_by,
        "deletedAt":"2026-12-20T10:00:00.000Z","actor":"person","actorType":"human","reason":"",
        "sourceOp":"forget","archiveRef":"","previousVersion":"",
        "contentFingerprint":content_fingerprint(&card.text),"sourceFingerprint":"",
        "refs":refs,"status":"attempted"});
    let mut said = format!("{row}\n");
    row["status"] = json!("committed");
    said.push_str(&format!("{row}\n"));
    let path = registry(root);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut before = fs::read_to_string(&path).unwrap_or_default();
    before.push_str(&said);
    fs::write(&path, before).unwrap();
    let store = Store::open(&root.join("db/current/agent"), OpenMode::ReadWrite, None).unwrap();
    let patch = RowPatch {
        status: Some("deleted".into()),
        ..RowPatch::default()
    };
    store.patch(&card.id, &patch).unwrap();
    id
}
fn registry(root: &Path) -> PathBuf {
    root.join("_tombstones/agent.jsonl")
}
/// The card is not in its table any more.
fn remove(root: &Path, card: &MemoryRow) {
    let store = Store::open(&root.join("db/current/agent"), OpenMode::ReadWrite, None).unwrap();
    store.delete(&[card.id.as_str()]).unwrap();
}
/// The engine starts, does what waits, and ends.
fn start(root: &Path) {
    let engine = open(root);
    composed(&engine, root);
    engine.close(None).unwrap();
}
fn composed(engine: &ProcessEngine, root: &Path) {
    engine_capture::ProcessCapture::open(engine, &root.join("db")).unwrap();
    recovery_settled(engine);
}
/// What the records written later say about the message.
fn later(root: &Path) -> Vec<Value> {
    lines(&registry(root))
        .into_iter()
        .filter(|row| row["purpose"] == "refs")
        .map(|row| {
            assert_eq!(row["status"], "attempted");
            row["refs"]["neo"].clone()
        })
        .collect()
}
fn named(refs: &Value) -> Vec<String> {
    let mut ids: Vec<_> = refs["turns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|turn| turn["id"].as_str().unwrap().to_owned())
        .collect();
    ids.sort();
    ids
}
/// The turns that no reader gets.
fn hidden(root: &Path) -> Vec<String> {
    let forgotten = Forgotten::read(&root.join("db"), "agent").unwrap();
    let mut ids: Vec<_> = lines(&journal(root, "turn-journal.jsonl"))
        .iter()
        .filter(|row| {
            let row = crate::text::json::parse_json(&row.to_string()).unwrap();
            forgotten.hides(RecordKind::Turns, &row)
        })
        .map(|row| row["id"].as_str().unwrap().to_owned())
        .collect();
    ids.sort();
    ids
}
fn sorted(mut ids: Vec<String>) -> Vec<String> {
    ids.sort();
    ids
}

/// The tombstone of a piece hid nothing: nobody could know the rest of the message. One record
/// is added, the file keeps the others, and it stays at that.
#[test]
fn the_tombstone_of_a_piece_gets_the_whole_message() {
    for old in [false, true] {
        let scratch = scratch();
        let root = scratch.path();
        let engine = open(root);
        let (harbor, garden) = (long("harbor project"), long("garden project"));
        for (run, message) in [("run-harbor", &harbor), ("run-garden", &garden)] {
            capture(&engine, say(root, "owner-a", run, &[("user", message)]));
        }
        engine.close(None).unwrap();
        if old {
            without_runs(root);
        }
        let piece = card(root, "owner-a", |row| {
            row.text.contains("harbor") && row.text.len() < harbor.len() / 2
        });
        let id = bury(root, &piece, &json!({"kept":[1]}));
        assert!(hidden(root).is_empty());
        let before = fs::read(registry(root)).unwrap();
        start(root);
        let after = fs::read(registry(root)).unwrap();
        assert!(after.starts_with(&before));
        let records = lines(&registry(root));
        assert_eq!(records.len(), 3);
        // The same deletion, apart from what it is about.
        let (mut first, mut last) = (records[1].clone(), records[2].clone());
        assert_eq!(last["tombstoneId"], json!(id));
        assert_eq!(last["refs"]["kept"], json!([1]));
        for row in [&mut first, &mut last] {
            for key in ["refs", "status", "purpose"] {
                row.as_object_mut().unwrap().remove(key);
            }
        }
        assert_eq!(first, last);
        let refs = later(root).remove(0);
        assert_eq!(refs["match"], if old { "text" } else { "run" });
        assert_eq!(named(&refs), turns(root, "owner-a", "user", &harbor));
        assert_eq!(hidden(root), named(&refs));
        // Once is enough. S5 leaves it alone, and it is still one deletion.
        start(root);
        assert_eq!(fs::read(registry(root)).unwrap(), after);
        let engine = open(root);
        let state = call(&engine, root, "owner-a", "engine.memory.state", json!({}));
        assert_eq!(state["tombstones"], 1);
        let again = call(
            &engine,
            root,
            "owner-a",
            "engine.memory.forget",
            json!({"id":piece.id}),
        );
        assert_eq!(again["tombstoneId"], json!(id));
        assert_eq!(again["alreadyForgotten"], true);
        engine.close(None).unwrap();
        assert_eq!(fs::read(registry(root)).unwrap(), after);
    }
}

/// The assistant repeats a message word for word. The run of the card tells which of the two
/// it was, and the other is back. Without runs nobody knows, and both stay hidden.
#[test]
fn a_repetition_is_back_only_if_the_message_is_certain() {
    for old in [false, true] {
        let scratch = scratch();
        let root = scratch.path();
        let engine = open(root);
        capture(&engine, say(root, "owner-a", "run-1", &[("user", USER)]));
        capture(
            &engine,
            say(root, "owner-a", "run-2", &[("assistant", USER)]),
        );
        engine.close(None).unwrap();
        if old {
            without_runs(root);
        }
        let mine = card(root, "owner-a", |row| row.source_message_role == "user");
        let said = turns(root, "owner-a", "user", USER);
        let mut both = turns(root, "owner-a", "assistant", USER);
        both.extend(said.clone());
        assert_eq!(both.len(), 2);
        bury(root, &mine, &json!({}));
        assert_eq!(hidden(root), sorted(both.clone()));
        start(root);
        let refs = later(root).remove(0);
        assert_eq!(refs["match"], if old { "wide" } else { "run" }, "{refs}");
        // An episode names its turns only, so the one that is known is named either way.
        assert_eq!(named(&refs), said);
        assert_eq!(hidden(root), if old { sorted(both) } else { said });
        let after = fs::read(registry(root)).unwrap();
        start(root);
        assert_eq!(fs::read(registry(root)).unwrap(), after);
    }
}

/// Of a merged card the run has to lead to every message. That of the card itself is gone here,
/// so a repetition of it stays hidden, whatever was found for the other one.
#[test]
fn a_merged_card_is_certain_only_with_all_its_messages() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = open(root);
    let other = "The backup of the test project runs every night at two.";
    for (run, role, text) in [
        ("run-1", "user", USER),
        ("run-2", "user", other),
        ("run-3", "assistant", USER),
    ] {
        capture(&engine, say(root, "owner-a", run, &[(role, text)]));
    }
    engine.close(None).unwrap();
    let source = card(root, "owner-a", |row| row.text == other);
    let merged = card(root, "owner-a", |row| {
        row.source_message_role == "user" && row.text == USER
    });
    let store = Store::open(&root.join("db/current/agent"), OpenMode::ReadWrite, None).unwrap();
    let patch = RowPatch {
        merged_from: Some(json!([source.id]).to_string()),
        ..RowPatch::default()
    };
    store.patch(&merged.id, &patch).unwrap();
    drop(store);
    let gone = turns(root, "owner-a", "user", USER);
    let path = journal(root, "turn-journal.jsonl");
    let left: String = lines(&path)
        .iter()
        .filter(|row| row["id"] != json!(gone[0]))
        .map(|row| format!("{row}\n"))
        .collect();
    fs::write(path, left).unwrap();
    bury(root, &merged, &json!({}));
    start(root);
    let refs = later(root).remove(0);
    let found = turns(root, "owner-a", "user", other);
    assert_eq!(refs["match"], "wide", "{refs}");
    assert_eq!(named(&refs), found);
    let mut expected = turns(root, "owner-a", "assistant", USER);
    expected.extend(found);
    assert_eq!(hidden(root), sorted(expected));
}

/// Several messages that fit equally well are all meant.
#[test]
fn all_messages_that_fit_equally_well_stay_hidden() {
    for gone in [false, true] {
        let scratch = scratch();
        let root = scratch.path();
        let engine = open(root);
        for run in ["run-1", "run-2"] {
            let mut turn =
                serde_json::to_value(say(root, "owner-a", run, &[("user", USER)])).unwrap();
            turn["sessionKey"] = json!(format!("agent:agent:{run}"));
            capture(&engine, serde_json::from_value(turn).unwrap());
        }
        engine.close(None).unwrap();
        without_runs(root);
        let mine = card(root, "owner-a", |row| row.text == USER);
        let both = sorted(turns(root, "owner-a", "user", USER));
        assert_eq!(both.len(), 2);
        bury(root, &mine, &json!({}));
        if gone {
            remove(root, &mine);
        }
        assert_eq!(hidden(root), both);
        start(root);
        let refs = later(root).remove(0);
        assert_eq!(refs["match"], "text", "{refs}");
        assert_eq!(named(&refs), both);
        assert_eq!(hidden(root), both);
    }
}

/// Only the fingerprint is left. Between two persons with the same sentence nobody is guessed;
/// if the tombstone names one, the other's stays visible as before.
#[test]
fn without_the_card_no_person_is_guessed() {
    for known in [false, true] {
        let scratch = scratch();
        let root = scratch.path();
        let engine = open(root);
        for owner in ["owner-a", "owner-b"] {
            let run = format!("run-{owner}");
            let mut turn = serde_json::to_value(say(root, owner, &run, &[("user", USER)])).unwrap();
            turn["sessionKey"] = json!(format!("agent:agent:{owner}"));
            capture(&engine, serde_json::from_value(turn).unwrap());
        }
        engine.close(None).unwrap();
        let mine = card(root, "owner-a", |row| row.text == USER);
        let said = turns(root, "owner-a", "user", USER);
        let mut both = turns(root, "owner-b", "user", USER);
        both.extend(said.clone());
        assert_eq!(both.len(), 2);
        let before = MemoryRow {
            owner_user_id: if known {
                mine.owner_user_id.clone()
            } else {
                String::new()
            },
            ..mine.clone()
        };
        bury(root, &before, &json!({}));
        remove(root, &mine);
        let expected = if known { said.clone() } else { sorted(both) };
        assert_eq!(hidden(root), expected);
        start(root);
        let refs = later(root).remove(0);
        if known {
            assert_eq!(refs["match"], "text", "{refs}");
            assert_eq!(named(&refs), said);
        } else {
            assert_eq!(refs["match"], "wide", "{refs}");
            assert!(named(&refs).is_empty());
        }
        assert_eq!(hidden(root), expected);
    }
}

/// A turn of this run that the host gives with the time of its message.
fn hear(engine: &ProcessEngine, root: &Path, run: &str, text: &str, minute: i64) {
    let turn = say(root, "owner-a", run, &[("user", text)]);
    let time = MessageMetadata {
        timestamp_ms: Some(1_768_000_000_000 + minute * 60_000),
        ..MessageMetadata::default()
    };
    done(
        &engine
            .capture_host_turn(turn, options(), Some(vec![time]))
            .unwrap(),
    );
}

/// A sentence is said twice, its card is forgotten, and it is said once more. Both earlier
/// messages are hidden. The later one is a new message and is there, unless the tombstone names
/// no message for certain: then everything with that text stays hidden. No card comes back.
#[test]
fn what_is_said_again_after_forgetting_is_a_new_message() {
    for certain in [true, false] {
        let scratch = scratch();
        let root = scratch.path();
        let engine = open(root);
        hear(&engine, root, "run-1", USER, 1);
        hear(&engine, root, "run-2", USER, 2);
        let both = turns(root, "owner-a", "user", USER);
        assert_eq!(both.len(), 2);
        let mine = card(root, "owner-a", |row| row.text == USER);
        if certain {
            let refs = forget(&engine, root, "owner-a", &mine);
            assert_eq!(named(&refs), sorted(both.clone()));
        } else {
            bury(root, &mine, &json!({}));
        }
        assert_eq!(hidden(root), sorted(both.clone()));
        let cards = rows(root, "agent").len();
        hear(&engine, root, "run-3", USER, 3);
        let all = turns(root, "owner-a", "user", USER);
        assert_eq!(all.len(), 3);
        let expected = if certain { both } else { all };
        assert_eq!(hidden(root), sorted(expected));
        assert_eq!(rows(root, "agent").len(), cards);
        engine.close(None).unwrap();
    }
}

/// Nothing is found: that is on record too, and the wider rule stays for what comes later.
#[test]
fn a_search_without_a_result_is_not_repeated() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = open(root);
    capture(&engine, user_turn(root, "owner-a", "run-a"));
    engine.close(None).unwrap();
    let mine = card(root, "owner-a", |row| row.text == USER);
    let other = MemoryRow {
        text: "Nobody ever said this.".into(),
        ..mine.clone()
    };
    bury(root, &other, &json!({}));
    remove(root, &mine);
    start(root);
    let refs = later(root).remove(0);
    assert_eq!(
        refs,
        json!({"v":1,"match":"wide","turns":[],"derived":[],"sources":[],"dreams":[]})
    );
    let after = fs::read(registry(root)).unwrap();
    start(root);
    assert_eq!(fs::read(registry(root)).unwrap(), after);
    // It comes now, as a late Neo step or a moved journal brings it.
    let path = journal(root, "turn-journal.jsonl");
    let mut row = lines(&path).remove(0);
    row["id"] = json!("turn_late");
    row["content"] = json!("Nobody ever said this.");
    let mut text = fs::read_to_string(&path).unwrap();
    text.push_str(&format!("{row}\n"));
    fs::write(&path, text).unwrap();
    assert_eq!(hidden(root), ["turn_late"]);
}

/// A journal that cannot be read: nothing is written, and the next run finds the message. The
/// rule of `open` goes by the beginning of the message too, and that is kept as well.
#[test]
fn a_damaged_journal_is_waited_for() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = open(root);
    capture(&engine, user_turn(root, "owner-a", "run-a"));
    let path = journal(root, "turn-journal.jsonl");
    let whole = fs::read(&path).unwrap();
    let said = turns(root, "owner-a", "user", USER);
    // Another workspace has a message too, and its journal is fine.
    let elsewhere = root.join("db/_neo/workspaces/elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let mut other = lines(&path).remove(0);
    other["id"] = json!("turn_elsewhere");
    other["content"] = json!("The bridge is closed.");
    fs::write(elsewhere.join("turn-journal.jsonl"), format!("{other}\n")).unwrap();
    fs::write(&path, "{\"id\":\n").unwrap();
    let mine = card(root, "owner-a", |row| row.text == USER);
    call(
        &engine,
        root,
        "owner-a",
        "engine.memory.forget",
        json!({"id":mine.id}),
    );
    engine.close(None).unwrap();
    let before = fs::read(registry(root)).unwrap();
    assert_eq!(lines(&registry(root))[1]["refs"]["neo"]["match"], "open");
    start(root);
    assert_eq!(fs::read(registry(root)).unwrap(), before);
    fs::write(&path, whole).unwrap();
    start(root);
    let refs = later(root).remove(0);
    assert_eq!(refs["match"], "run", "{refs}");
    assert_eq!(named(&refs), said);
    assert_eq!(refs["sources"][0]["messageKey"], json!(message_key(USER)));
}

/// `open` hides what begins alike. A journal without runs leads to the right message, and one
/// that only begins like it stays hidden all the same: nobody is sure.
#[test]
fn what_an_open_search_hid_by_its_beginning_stays_hidden() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = open(root);
    let (harbor, garden) = (long("harbor project"), long("garden project"));
    for (run, message) in [("run-harbor", &harbor), ("run-garden", &garden)] {
        capture(&engine, say(root, "owner-a", run, &[("user", message)]));
    }
    engine.close(None).unwrap();
    without_runs(root);
    let mine = card(root, "owner-a", |row| row.text == harbor);
    let sources = json!([{"runId":mine.source_turn_id,"role":"user",
        "messageKey":message_key(&mine.evidence_quote)}]);
    let refs = json!({"neo":{"v":1,"match":"open","turns":[],"derived":[],"sources":sources}});
    bury(root, &mine, &refs);
    let before = hidden(root);
    assert_eq!(before.len(), 2);
    start(root);
    let refs = later(root).remove(0);
    assert_eq!(refs["match"], "wide", "{refs}");
    assert_eq!(refs["sources"], sources);
    assert_eq!(named(&refs), turns(root, "owner-a", "user", &harbor));
    assert_eq!(hidden(root), before);
}

/// Without any message there is nothing to search yet: a moved journal can still come.
#[test]
fn an_empty_journal_is_not_searched() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = open(root);
    capture(&engine, user_turn(root, "owner-a", "run-a"));
    engine.close(None).unwrap();
    let mine = card(root, "owner-a", |row| row.text == USER);
    bury(root, &mine, &json!({}));
    let path = journal(root, "turn-journal.jsonl");
    let whole = fs::read(&path).unwrap();
    fs::remove_file(&path).unwrap();
    start(root);
    assert!(later(root).is_empty());
    fs::write(&path, whole).unwrap();
    start(root);
    assert_eq!(later(root)[0]["match"], "run");
}

/// An attempt alone is no deletion; S5 decides about it.
#[test]
fn an_interrupted_deletion_is_left_to_its_recovery() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = open(root);
    capture(&engine, user_turn(root, "owner-a", "run-a"));
    engine.close(None).unwrap();
    let mine = card(root, "owner-a", |row| row.text == USER);
    let id = bury(root, &mine, &json!({}));
    let attempt = fs::read_to_string(registry(root)).unwrap();
    let attempt = format!("{}\n", attempt.lines().next().unwrap());
    fs::write(registry(root), attempt).unwrap();
    remove(root, &mine);
    start(root);
    let left = lines(&registry(root));
    assert_eq!(left.len(), 1);
    assert_eq!(left[0]["tombstoneId"], json!(id));
}

/// Neo is switched off after it had journals. The readers may be back tomorrow.
#[test]
fn it_happens_with_neo_switched_off_too() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = open(root);
    capture(&engine, user_turn(root, "owner-a", "run-a"));
    engine.close(None).unwrap();
    let mine = card(root, "owner-a", |row| row.text == USER);
    bury(root, &mine, &json!({}));
    let host = neo_host(root);
    let mut config = serde_json::to_value(host.config()).unwrap();
    config["neo"]["enabled"] = json!(false);
    host.set_config(serde_json::from_value(config).unwrap());
    let engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
    composed(&engine, root);
    engine.close(None).unwrap();
    assert_eq!(later(root)[0]["match"], "run");
}

/// Many deletions are written in parts. With nothing missing a run looks at the size and the
/// time of the file and reads nothing.
#[test]
fn many_are_made_up_for_in_parts_and_none_costs_nothing() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = open(root);
    capture(&engine, user_turn(root, "owner-a", "run-a"));
    let mine = card(root, "owner-a", |row| row.text == USER);
    for n in 0..120 {
        let text = if n % 2 == 0 {
            USER.into()
        } else {
            format!("{n}")
        };
        let id = uuid::Uuid::new_v4().to_string();
        let gone = MemoryRow {
            id,
            text,
            ..mine.clone()
        };
        let line = bury_line(&gone);
        let path = registry(root);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut before = fs::read_to_string(&path).unwrap_or_default();
        before.push_str(&line);
        fs::write(&path, before).unwrap();
    }
    recovery_settled(&engine);
    let stores = engine.live_stores.recall_pools().unwrap();
    let missing = MissingRefs::new(root.join("db"), root.join("db/_neo"), stores);
    let make_up = || missing.make_up(&Cancel::never()).unwrap();
    let run = |read, parts, written| Run {
        read,
        parts,
        written,
        waiting: 0,
        guessed: 0,
    };
    assert_eq!(make_up(), run(1, 3, 120));
    assert_eq!(later(root).len(), 120);
    let wide = later(root)
        .iter()
        .filter(|refs| refs["match"] == "wide")
        .count();
    assert_eq!(wide, 60);
    assert_eq!(make_up(), run(1, 0, 0));
    assert_eq!(make_up(), run(0, 0, 0));
    // The file changed: it is looked at again.
    let mut text = fs::read_to_string(registry(root)).unwrap();
    text.push_str(&bury_line(&MemoryRow {
        id: uuid::Uuid::new_v4().to_string(),
        ..mine
    }));
    fs::write(registry(root), text).unwrap();
    assert_eq!(make_up(), run(1, 1, 1));
    engine.close(None).unwrap();
}
/// Only the committed line, for a card that is in no table.
fn bury_line(card: &MemoryRow) -> String {
    let row = json!({"schemaVersion":1,"tombstoneId":uuid::Uuid::new_v4(),"memoryId":card.id,
        "canonicalOriginId":card.id,"agentId":"agent","scope":card.scope,
        "workspaceId":card.workspace_id,"workspaceKey":card.workspace_key,
        "ownerUserId":card.owner_user_id,"deletedAt":"2026-12-20T10:00:00.000Z",
        "contentFingerprint":content_fingerprint(&card.text),"refs":{},"status":"committed"});
    format!("{row}\n")
}

/// A run ends with the engine, and the next one goes on.
#[test]
fn a_run_ends_with_the_engine() {
    let scratch = scratch();
    let root = scratch.path();
    let engine = open(root);
    capture(&engine, user_turn(root, "owner-a", "run-a"));
    let mine = card(root, "owner-a", |row| row.text == USER);
    recovery_settled(&engine);
    bury(root, &mine, &json!({}));
    let stores = engine.live_stores.recall_pools().unwrap();
    let missing = MissingRefs::new(root.join("db"), root.join("db/_neo"), stores);
    let ended = Cancel::never();
    ended.cancel();
    assert!(missing.make_up(&ended).is_err());
    assert!(later(root).is_empty());
    assert_eq!(missing.make_up(&Cancel::never()).unwrap().written, 1);
    engine.close(None).unwrap();
}

/// What comes while the engine runs is looked for within the hour.
#[test]
fn the_hourly_sweep_looks_too() {
    for enabled in [true, false] {
        let scratch = scratch();
        let root = scratch.path();
        let engine = open(root);
        capture(&engine, user_turn(root, "owner-a", "run-a"));
        engine.close(None).unwrap();
        let host = neo_host(root);
        let mut config = serde_json::to_value(host.config()).unwrap();
        config["neo"]["enabled"] = json!(enabled);
        host.set_config(serde_json::from_value(config).unwrap());
        let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
        composed(&engine, root);
        let mine = card(root, "owner-a", |row| row.text == USER);
        bury(root, &mine, &json!({}));
        host.set_now_ms(host.now_ms() + 60 * 60 * 1000);
        let look = engine
            .capture
            .look_at_clock_for_test(Duration::from_secs(60));
        assert_eq!(look, Some(true));
        assert_eq!(later(root)[0]["match"], "run");
        engine.close(None).unwrap();
    }
}
