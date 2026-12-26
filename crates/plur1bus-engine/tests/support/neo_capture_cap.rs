use super::*;
use std::io::Read;
fn seeded() -> (Fixture, Vec<u8>) {
    seeded_to(700)
}
fn seeded_to(count: usize) -> (Fixture, Vec<u8>) {
    let f = setup_config(json!({"neo":{"maxRecords":500}}));
    f.journal
        .record(&f.turn, &f.context, &Cancel::never())
        .unwrap();
    let mut records = rows(&f.directory, "turn-journal.jsonl");
    for i in records.len()..count {
        let mut row = records[0].clone();
        row["id"] = json!(format!("synthetic-{i}"));
        records.push(row);
    }
    let bytes = records
        .iter()
        .map(|row| format!("{row}\n"))
        .collect::<String>()
        .into_bytes();
    fs::write(f.directory.join("turn-journal.jsonl"), &bytes).unwrap();
    (f, bytes)
}
#[test]
fn growth_during_capture_rechecks_the_cap_before_releasing_the_writer() {
    let (f, _) = seeded_to(500);
    let mut next = f.turn.clone();
    next.session_key = Some("next-session".into());
    next.run_id = Some("next-run".into());
    next.messages.truncate(1);
    let stored = f
        .journal
        .record(&next, &f.context, &Cancel::never())
        .unwrap();
    assert_eq!(stored.turns, 1);
    let live = rows(&f.directory, "turn-journal.jsonl");
    assert_eq!(live.len(), 500);
    assert_eq!(live.last().unwrap()["sessionId"], "next-session");
    assert!(fs::read_dir(f.directory.join("archives"))
        .unwrap()
        .next()
        .is_some());
}

#[test]
fn archive_does_not_forget_ids_of_trimmed_original_turns() {
    let (f, original) = seeded();
    let result = f
        .journal
        .record(&f.turn, &f.context, &Cancel::never())
        .unwrap();
    assert_eq!(result.turns, 0);
    assert_eq!(rows(&f.directory, "turn-journal.jsonl").len(), 500);
    // When a message was said tells it from a later one with the same words.
    let first: Value =
        serde_json::from_slice(original.split(|byte| *byte == b'\n').next().unwrap()).unwrap();
    let history = rows(&f.directory, "native-append-history.json").remove(0);
    for key in ["id", "createdAt", "captureContext"] {
        assert!(!first[key].is_null(), "{key}");
        assert_eq!(history["records"][0][0][key], first[key]);
    }
    assert!(history["records"][0][0]["content"].is_null());
    assert_eq!(
        f.journal
            .record(&f.turn, &f.context, &Cancel::never())
            .unwrap()
            .turns,
        0
    );
    let archive = fs::read_dir(f.directory.join("archives"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    let gzip = fs::read(archive.path()).unwrap();
    let mut recovered = Vec::new();
    flate2::read::MultiGzDecoder::new(gzip.as_slice())
        .read_to_end(&mut recovered)
        .unwrap();
    recovered.extend(fs::read(f.directory.join("turn-journal.jsonl")).unwrap());
    assert_eq!(recovered, original);
}
#[test]
fn failed_archive_refuses_new_capture_before_appending() {
    let (f, original) = seeded();
    fs::write(f.directory.join("archives"), b"blocked").unwrap();
    let mut next = f.turn.clone();
    next.session_key = Some("different-session".into());
    assert!(f
        .journal
        .record(&next, &f.context, &Cancel::never())
        .is_err());
    assert_eq!(
        fs::read(f.directory.join("turn-journal.jsonl")).unwrap(),
        original
    );
}
#[test]
fn foreign_owner_and_active_receipt_fence_cap_housekeeping() {
    let (f, original) = seeded();
    let mut records = rows(&f.directory, "turn-journal.jsonl");
    records[0]["ownerUserId"] = json!(harness_user_principal("another-owner"));
    let foreign = records
        .iter()
        .map(|row| format!("{row}\n"))
        .collect::<String>();
    fs::write(f.directory.join("turn-journal.jsonl"), &foreign).unwrap();
    assert!(f
        .journal
        .record(&f.turn, &f.context, &Cancel::never())
        .is_err());
    assert_eq!(
        fs::read_to_string(f.directory.join("turn-journal.jsonl")).unwrap(),
        foreign
    );
    assert!(!f.directory.join("archives").exists());
    fs::write(f.directory.join("turn-journal.jsonl"), &original).unwrap();
    fs::write(
        f.directory.join("native-capture-pending-fixture.json"),
        json!({"records":[[{"id":"pending"}],[],[],[],[]]}).to_string(),
    )
    .unwrap();
    // The plan somebody still has open keeps the cap away, not the turn.
    let mut next = f.turn.clone();
    next.run_id = Some("run-beside".into());
    next.messages = serde_json::from_value(json!([
        {"role":"user","content":"Remember that the harbour project moves its crates on Monday"}
    ]))
    .unwrap();
    let recorded = f
        .journal
        .record(&next, &f.context, &Cancel::never())
        .unwrap();
    assert_eq!(recorded.turns, 1);
    let grown = fs::read(f.directory.join("turn-journal.jsonl")).unwrap();
    assert!(grown.starts_with(&original) && grown.len() > original.len());
    assert!(!f.directory.join("archives").exists());
    // Once it is closed the next turn caps.
    fs::remove_file(f.directory.join("native-capture-pending-fixture.json")).unwrap();
    f.journal
        .record(&next, &f.context, &Cancel::never())
        .unwrap();
    assert!(f.directory.join("archives").exists());
}

/// RS1b (R-CAP-7): the dedupe history is written only when rows leave the journal, so every
/// live candidate counts for content dedupe, whatever `appendDedupeTailRecords` says.
/// (Before RS1b, without a history only the configured tail counted: `[5, 0]`.)
#[test]
fn unindexed_content_fallback_uses_configured_tail_independent_of_live_cap() {
    let mut accepted = Vec::new();
    for tail in [100, 5000] {
        let f = setup_config(json!({"neo":{"maxRecords":40000,"appendDedupeTailRecords":tail}}));
        f.journal
            .record(&f.turn, &f.context, &Cancel::never())
            .unwrap();
        let mut candidates = rows(&f.directory, "memory-candidates.jsonl");
        for index in candidates.len()..600 {
            let mut row = candidates[0].clone();
            row["id"] = json!(format!("synthetic-candidate-{index}"));
            row["normalizedStatement"] = json!(format!("unrelated candidate {index}"));
            candidates.push(row);
        }
        fs::write(
            f.directory.join("memory-candidates.jsonl"),
            candidates
                .iter()
                .map(|row| format!("{row}\n"))
                .collect::<String>(),
        )
        .unwrap();
        // No history is written by a capture any more; remove one if a cap left it.
        let _ = fs::remove_file(f.directory.join("native-append-history.json"));
        let mut next = f.turn.clone();
        next.session_key = Some("new-session".into());
        accepted.push(
            f.journal
                .record(&next, &f.context, &Cancel::never())
                .unwrap()
                .candidates,
        );
    }
    assert_eq!(accepted, vec![0, 0]);
}
