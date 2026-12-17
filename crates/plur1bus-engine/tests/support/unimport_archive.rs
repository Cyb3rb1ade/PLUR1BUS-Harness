//! Interrupted rollbacks recover only the full-row archive this engine writes
//! (`archive::raw`, the closed MemoryRow). The checkpoints come from the
//! golden fixture. An archive in any other layout, including one carrying the
//! plugin's extra columns, is refused without being rewritten.
use super::*;

const RECEIPTS: &str = "store/_imports/agent.jsonl";
const SIDECAR: &str = "store/_unimports/agent/run-1.jsonl";
/// The sixteen physical plugin columns that the closed row does not carry.
const PLUGIN_KEYS: [&str; 16] = [
    "sessionKey",
    "speakerName",
    "speakerId",
    "speakerKind",
    "groupTitle",
    "threadId",
    "replyToId",
    "sensitivity",
    "sensitivitySource",
    "embeddingTextMode",
    "addressedToAgent",
    "embeddingContextHeader",
    "embeddingContextVersion",
    "reminderDeliveryChannel",
    "reminderQuestionText",
    "sourceMessageId",
];

/// The golden checkpoint's own archive, in the layout `archive::raw` writes.
fn checkpoint_archive(case: &Value) -> (String, String) {
    let (path, text) = case["checkpoints"][0]["files"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(k, _)| k.contains("/_archive/"))
        .unwrap();
    (path.clone(), text.as_str().unwrap().to_owned())
}

fn interrupted(stage: &str, cleanup: bool) -> (Fixture, PathBuf, Value, String) {
    let g = golden();
    let mut c = g["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["crash"] == stage)
        .unwrap()
        .clone();
    c["cleanup"] = json!(cleanup);
    let (path, archive) = checkpoint_archive(&c);
    let record: Value = serde_json::from_str(&archive).unwrap();
    assert!(PLUGIN_KEYS.iter().all(|key| record.get(key).is_none()));
    serde_json::from_str::<MemoryRow>(&archive).unwrap();
    let f = Fixture::new(&g, &c, true);
    let archive_path = f.root.path().join(path);
    (f, archive_path, c["results"][1].clone(), archive)
}

fn count(f: &Fixture, path: &str, kind: &str) -> usize {
    fs::read_to_string(f.root.path().join(path))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|record| record["kind"] == kind)
        .count()
}

#[test]
fn unimport_recovers_both_checkpoints_without_rewriting_or_double_release() {
    for stage in ["afterTombstone", "afterLedger"] {
        let (f, path, expected, archive) = interrupted(stage, false);
        assert_eq!(
            count(&f, RECEIPTS, "unimported"),
            usize::from(stage == "afterLedger")
        );
        assert_eq!(count(&f, SIDECAR, "done"), 0);
        same(f.call(), expected, stage);
        let receipts = fs::read(f.root.path().join(RECEIPTS)).unwrap();
        assert_eq!(f.call()["value"]["alreadyUnimported"].as_f64(), Some(1.));
        assert_eq!(count(&f, RECEIPTS, "unimported"), 1);
        assert_eq!(count(&f, SIDECAR, "done"), 1);
        assert_eq!(fs::read(f.root.path().join(RECEIPTS)).unwrap(), receipts);
        assert_eq!(fs::read_to_string(path).unwrap(), archive);
    }
}

fn refused(bytes: &str, second: bool) {
    let (f, path, _, archive) = interrupted("afterTombstone", true);
    fs::write(&path, bytes).unwrap();
    if second {
        let name = path.file_name().unwrap().to_str().unwrap();
        fs::write(path.with_file_name(format!("older-{name}")), &archive).unwrap();
    }
    for preview in [true, false] {
        let mut req = f.req.clone();
        req.dry_run = Some(preview);
        let result = wire(f.ops.unimport(&req, &f.p, &f.a, &f.cancel));
        let outcome = result["value"]["cards"][0]["outcome"].as_str().unwrap();
        assert!(matches!(outcome, "failed" | "kept-modified"), "{result}");
        assert_eq!(count(&f, RECEIPTS, "unimported"), 0);
        assert_eq!(count(&f, SIDECAR, "done"), 0);
        assert!(f.effects.cleanup_calls.lock().unwrap().is_empty());
        assert_eq!(fs::read_to_string(&path).unwrap(), bytes);
    }
}

fn legacy() -> Value {
    let (_, _, _, archive) = interrupted("afterTombstone", false);
    serde_json::from_str(&archive).unwrap()
}

#[test]
fn unimport_refuses_ambiguous_incomplete_or_plugin_extended_archives() {
    let record = legacy();
    // Even neutral plugin columns are not a layout this engine writes.
    let mut extended = record.clone();
    for key in PLUGIN_KEYS {
        extended[key] = match key {
            "embeddingContextVersion" => json!(0),
            "embeddingTextMode" => json!("raw"),
            _ => json!(""),
        };
    }
    refused(&extended.to_string(), false);
    for key in PLUGIN_KEYS {
        let mut one = record.clone();
        one[key] = json!("");
        refused(&one.to_string(), false);
    }
    let mut incomplete = record.clone();
    incomplete.as_object_mut().unwrap().remove("storedBy");
    refused(&incomplete.to_string(), false);
    let text = record.to_string();
    for field in [r#""more":false"#, r#""agentId":"other""#] {
        refused(&text.replacen('{', &format!("{{{field},"), 1), false);
    }
    refused(&text, true);
}

#[test]
fn deleted_row_cannot_authorize_foreign_archive_or_cleanup_replay() {
    let mut foreign = legacy();
    foreign["agentId"] = json!("other");
    refused(&foreign.to_string(), false);
    let (f, path, _, _) = interrupted("afterLedger", true);
    assert_eq!(f.call()["value"]["unimported"].as_f64(), Some(1.));
    assert_eq!(f.effects.cleanup_calls.lock().unwrap().len(), 1);
    fs::write(&path, foreign.to_string()).unwrap();
    let _ = f.call();
    assert_eq!(f.effects.cleanup_calls.lock().unwrap().len(), 1);
    assert_eq!(count(&f, RECEIPTS, "unimported"), 1);
    assert_eq!(count(&f, SIDECAR, "done"), 1);
}

#[test]
fn recovery_checks_both_the_original_receipt_and_the_deleted_row() {
    // Either stamp can establish basic agent ACL. A rollback must still
    // match the recorded writer on the surviving tombstone.
    let mut unstamped = legacy();
    unstamped["storedBy"] = json!("");
    refused(&unstamped.to_string(), false);
    for key in ["ownerUserId", "storedBy", "id"] {
        let mut swapped = legacy();
        swapped[key] = json!("different");
        refused(&swapped.to_string(), false);
    }
    let (f, path, _, archive) = interrupted("afterTombstone", false);
    let mut row: MemoryRow = f
        .routes
        .store
        .scan(&RowFilter::default(), 2)
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(row.status, "deleted");
    row.workspace_key = "changed".into();
    f.routes.store.upsert(&[row]).unwrap();
    assert_eq!(f.call()["value"]["cards"][0]["outcome"], "kept-modified");
    assert_eq!(count(&f, RECEIPTS, "unimported"), 0);
    assert_eq!(fs::read_to_string(path).unwrap(), archive);
}

#[test]
fn absent_row_requires_an_authorized_archive_even_for_a_legacy_receipt() {
    // The fallback storedBy still authorizes the same private scope.
    // Only the digest on the original receipt proves the lost agent stamp.
    let (f, path, _, archive) = interrupted("afterTombstone", false);
    let mut backup: Value = serde_json::from_str(&archive).unwrap();
    let id = backup["id"].as_str().unwrap().to_owned();
    assert_eq!(f.routes.store.delete(&[id.as_str()]).unwrap(), 1);
    backup["agentId"] = json!("");
    fs::write(path, backup.to_string()).unwrap();
    assert_eq!(f.call()["value"]["cards"][0]["outcome"], "kept-modified");
    assert_eq!(count(&f, RECEIPTS, "unimported"), 0);
    assert_eq!(count(&f, SIDECAR, "done"), 0);
    for key in ["original", "agentId", "ownerUserId", "storedBy"] {
        let (f, path, expected, archive) = interrupted("afterTombstone", false);
        let mut backup: Value = serde_json::from_str(&archive).unwrap();
        let id = backup["id"].as_str().unwrap().to_owned();
        assert_eq!(f.routes.store.delete(&[id.as_str()]).unwrap(), 1);
        if key == "agentId" || key == "storedBy" {
            let ledger = f.root.path().join(RECEIPTS);
            let mut receipt: Value = serde_json::from_slice(&fs::read(&ledger).unwrap()).unwrap();
            receipt.as_object_mut().unwrap().remove("digest").unwrap();
            fs::write(ledger, format!("{receipt}\n")).unwrap();
        }
        if key == "original" {
            same(f.call(), expected, "archived source");
            assert_eq!(count(&f, RECEIPTS, "unimported"), 1);
        } else {
            backup[key] = json!("other");
            fs::write(path, backup.to_string()).unwrap();
            assert_eq!(
                f.call()["value"]["cards"][0]["outcome"],
                "kept-modified",
                "{key}"
            );
            assert_eq!(count(&f, RECEIPTS, "unimported"), 0);
        }
    }
}

#[test]
fn recovery_rechecks_authority_after_the_audit_before_key_release() {
    let (f, path, _, _) = interrupted("afterTombstone", true);
    let mut foreign = legacy();
    foreign["agentId"] = json!("other");
    *f.effects.after_audit.lock().unwrap() = Some(Box::new(move || {
        fs::write(path, foreign.to_string()).unwrap();
    }));
    assert_eq!(f.call()["value"]["cards"][0]["outcome"], "kept-modified");
    assert_eq!(count(&f, RECEIPTS, "unimported"), 0);
    assert_eq!(count(&f, SIDECAR, "done"), 0);
    assert!(f.effects.cleanup_calls.lock().unwrap().is_empty());
}

/// An older backup of the same card (an earlier import generation with other
/// text, and a human-operation card projection) must not block recovery: the
/// archive that matches this checkpoint is selected, as `main` did by time.
#[test]
fn recovery_selects_the_archive_of_its_own_checkpoint_among_older_backups() {
    for stage in ["afterTombstone", "afterLedger"] {
        let (f, path, expected, archive) = interrupted(stage, false);
        let mut earlier: Value = serde_json::from_str(&archive).unwrap();
        let id = earlier["id"].as_str().unwrap().to_owned();
        earlier["text"] = json!("An earlier generation of the synthetic fact.");
        earlier["summary"] = json!("An earlier generation of the synthetic fact.");
        let older = path.with_file_name(format!("1970-01-01T00-00-00-000Z-{id}.json"));
        fs::write(&older, earlier.to_string()).unwrap();
        let projection = path.with_file_name(format!("1970-01-02T00-00-00-000Z-{id}.json"));
        fs::write(&projection, json!({"id": id, "title": "card"}).to_string()).unwrap();
        same(f.call(), expected, stage);
        assert_eq!(count(&f, RECEIPTS, "unimported"), 1);
        assert_eq!(count(&f, SIDECAR, "done"), 1);
        assert_eq!(fs::read_to_string(&path).unwrap(), archive);
        assert_eq!(fs::read_to_string(&older).unwrap(), earlier.to_string());
    }
}

/// The same, with the later file names: a newer backup of another generation of
/// the card and a newer card projection sort after the matching archive, and
/// "take the newest" would pick either of them. The checkpoint decides.
#[test]
fn recovery_ignores_a_newer_backup_that_does_not_match_its_checkpoint() {
    for stage in ["afterTombstone", "afterLedger"] {
        let (f, path, expected, archive) = interrupted(stage, false);
        let mut later: Value = serde_json::from_str(&archive).unwrap();
        let id = later["id"].as_str().unwrap().to_owned();
        later["text"] = json!("A later generation of the synthetic fact.");
        later["summary"] = json!("A later generation of the synthetic fact.");
        let newer = path.with_file_name(format!("9998-01-01T00-00-00-000Z-{id}.json"));
        fs::write(&newer, later.to_string()).unwrap();
        let projection = path.with_file_name(format!("9999-01-01T00-00-00-000Z-{id}.json"));
        fs::write(&projection, json!({"id": id, "title": "card"}).to_string()).unwrap();
        same(f.call(), expected, stage);
        assert_eq!(count(&f, RECEIPTS, "unimported"), 1);
        assert_eq!(count(&f, SIDECAR, "done"), 1);
        assert_eq!(fs::read_to_string(&path).unwrap(), archive);
        assert_eq!(fs::read_to_string(&newer).unwrap(), later.to_string());
    }
}

/// Two backups that both match the checkpoint cannot be told apart.
#[test]
fn two_backups_matching_the_checkpoint_fail_closed() {
    let record = legacy();
    let id = record["id"].as_str().unwrap().to_owned();
    let (f, path, _, archive) = interrupted("afterTombstone", true);
    fs::write(
        path.with_file_name(format!("1970-01-01T00-00-00-000Z-{id}.json")),
        &archive,
    )
    .unwrap();
    let result = f.call();
    assert_eq!(result["value"]["cards"][0]["outcome"], "failed", "{result}");
    assert_eq!(count(&f, RECEIPTS, "unimported"), 0);
    assert_eq!(count(&f, SIDECAR, "done"), 0);
    assert!(f.effects.cleanup_calls.lock().unwrap().is_empty());
}
