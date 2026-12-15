//! Same on-disk checkpoint captured twice with the installed 7.29.2, at
//! b892946fde292af99568eb754d06526d80d9b352. Both crash points produce
//! identical bytes. The legacy fixture remains a separate regression oracle.
use super::*;

const ARCHIVE: &str = include_str!("../fixtures/ops/unimport-archive-7292.json");
const RECEIPTS: &str = "store/_imports/agent.jsonl";
const SIDECAR: &str = "store/_unimports/agent/run-1.jsonl";

fn interrupted(stage: &str, cleanup: bool) -> (Fixture, PathBuf, Value) {
    let g = golden();
    let mut c = g["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["crash"] == stage)
        .unwrap()
        .clone();
    c["cleanup"] = json!(cleanup);
    let files = c["checkpoints"][0]["files"].as_object_mut().unwrap();
    let path = files
        .keys()
        .find(|p| p.contains("/_archive/"))
        .unwrap()
        .clone();
    let old: Value = serde_json::from_str(files[&path].as_str().unwrap()).unwrap();
    let new: Value = serde_json::from_str(ARCHIVE).unwrap();
    assert_eq!(new.as_object().unwrap().len(), 85);
    for (k, v) in old.as_object().unwrap() {
        assert_eq!(&new[k], v, "{k}");
    }
    files.insert(path.clone(), json!(ARCHIVE));
    let f = Fixture::new(&g, &c, true);
    let archive = f.root.path().join(path);
    (f, archive, c["results"][1].clone())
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
fn unimport_recovers_both_current_archives_without_rewriting_or_double_release() {
    assert_eq!(
        format!("{:x}", Sha256::digest(ARCHIVE.as_bytes())),
        "2ba8ee00091a388e69d669f03833835607a899a411461290d08cbcf249a69d51"
    );
    for stage in ["afterTombstone", "afterLedger"] {
        let (f, path, expected) = interrupted(stage, false);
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
        assert_eq!(fs::read_to_string(path).unwrap(), ARCHIVE);
    }
}

fn refused(bytes: &str, second: bool) {
    let (f, path, _) = interrupted("afterTombstone", true);
    fs::write(&path, bytes).unwrap();
    if second {
        let name = path.file_name().unwrap().to_str().unwrap();
        fs::write(path.with_file_name(format!("older-{name}")), ARCHIVE).unwrap();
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

#[test]
fn unimport_refuses_ambiguous_or_non_neutral_archive_extensions() {
    let record: Value = serde_json::from_str(ARCHIVE).unwrap();
    let original = record.as_object().unwrap();
    let legacy = golden();
    let checkpoint = legacy["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["crash"] == "afterTombstone")
        .unwrap();
    let path = checkpoint["checkpoints"][0]["files"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(k, _)| k.contains("/_archive/"))
        .unwrap()
        .1;
    let old: Value = serde_json::from_str(path.as_str().unwrap()).unwrap();
    let extra: Vec<_> = original
        .keys()
        .filter(|k| old.get(k.as_str()).is_none())
        .collect();
    assert_eq!(extra.len(), 16);
    for key in extra {
        let mut changed = record.clone();
        changed[key] = if key == "embeddingContextVersion" {
            json!(1)
        } else {
            json!("different")
        };
        refused(&changed.to_string(), false);
    }
    let mut incomplete = record.clone();
    incomplete.as_object_mut().unwrap().remove("speakerKind");
    refused(&incomplete.to_string(), false);
    for field in [
        r#""more":false"#,
        r#""sessionKey":"""#,
        r#""agentId":"other""#,
    ] {
        refused(&ARCHIVE.replacen('{', &format!("{{{field},"), 1), false);
    }
    refused(ARCHIVE, true);
}

#[test]
fn deleted_row_cannot_authorize_foreign_archive_or_cleanup_replay() {
    let mut foreign: Value = serde_json::from_str(ARCHIVE).unwrap();
    foreign["agentId"] = json!("other");
    refused(&foreign.to_string(), false);
    let (f, path, _) = interrupted("afterLedger", true);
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
    let mut unstamped: Value = serde_json::from_str(ARCHIVE).unwrap();
    unstamped["storedBy"] = json!("");
    refused(&unstamped.to_string(), false);
    for key in ["ownerUserId", "storedBy", "id"] {
        let mut swapped: Value = serde_json::from_str(ARCHIVE).unwrap();
        swapped[key] = json!("different");
        refused(&swapped.to_string(), false);
    }
    let (f, path, _) = interrupted("afterTombstone", false);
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
    assert_eq!(fs::read_to_string(path).unwrap(), ARCHIVE);
}

#[test]
fn absent_row_requires_an_authorized_archive_even_for_a_legacy_receipt() {
    // The fallback storedBy still authorizes the same private scope.
    // Only the digest on the original receipt proves the lost agent stamp.
    let (f, path, _) = interrupted("afterTombstone", false);
    let mut backup: Value = serde_json::from_str(ARCHIVE).unwrap();
    let id = backup["id"].as_str().unwrap();
    assert_eq!(f.routes.store.delete(&[id]).unwrap(), 1);
    backup["agentId"] = json!("");
    fs::write(path, backup.to_string()).unwrap();
    assert_eq!(f.call()["value"]["cards"][0]["outcome"], "kept-modified");
    assert_eq!(count(&f, RECEIPTS, "unimported"), 0);
    assert_eq!(count(&f, SIDECAR, "done"), 0);
    for key in ["original", "agentId", "ownerUserId", "storedBy"] {
        let (f, path, expected) = interrupted("afterTombstone", false);
        let mut backup: Value = serde_json::from_str(ARCHIVE).unwrap();
        let id = backup["id"].as_str().unwrap();
        assert_eq!(f.routes.store.delete(&[id]).unwrap(), 1);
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
    let (f, path, _) = interrupted("afterTombstone", true);
    let mut foreign: Value = serde_json::from_str(ARCHIVE).unwrap();
    foreign["agentId"] = json!("other");
    *f.effects.after_audit.lock().unwrap() = Some(Box::new(move || {
        fs::write(path, foreign.to_string()).unwrap();
    }));
    assert_eq!(f.call()["value"]["cards"][0]["outcome"], "kept-modified");
    assert_eq!(count(&f, RECEIPTS, "unimported"), 0);
    assert_eq!(count(&f, SIDECAR, "done"), 0);
    assert!(f.effects.cleanup_calls.lock().unwrap().is_empty());
}
