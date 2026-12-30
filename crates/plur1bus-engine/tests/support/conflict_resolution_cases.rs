//! Durable recommendations remain separate from an authorized actual application.
use super::*;
use plur1bus_engine::{ops::conflicts::ResolutionRequest, text::json::parse_json};
#[test]
fn actual_sources_back_a_durable_proposal_but_both_memories_remain_unchanged() {
    let f = setup();
    let cancel = Cancel::never();
    f.ledger
        .record(&f.request, &f.principal, &f.agent, &cancel)
        .unwrap();
    let decision =
        parse_json(r#"{"resolution":"keep_a","confidence":0.95,"reason":"fixture"}"#).unwrap();
    let request = ResolutionRequest {
        operation_id: uuid::Uuid::new_v4(),
        conflict: &f.request,
        decision: &decision,
    };
    let first = f
        .ledger
        .propose_resolution(&request, &f.principal, &f.agent, &cancel)
        .unwrap();
    assert_eq!(first["recommendation"], "apply_via_safe_reconsolidation");
    assert_eq!(first["scope"], "agent_private");
    assert_eq!(
        f.ledger
            .propose_resolution(&request, &f.principal, &f.agent, &cancel)
            .unwrap(),
        first
    );
    assert_eq!(
        f.ledger
            .find_resolution(&f.request.new.row.id, &f.principal, &f.agent, &cancel)
            .unwrap(),
        Some(first)
    );
    assert_eq!(
        f.store.get(&f.request.new.row.id).unwrap().unwrap().text,
        f.request.new.row.text
    );
    assert_eq!(
        f.store
            .get(&f.request.existing.row.id)
            .unwrap()
            .unwrap()
            .text,
        f.request.existing.row.text
    );
}
#[test]
fn proposals_require_a_current_owned_observation_and_current_source_snapshots() {
    for mode in ["absent", "changed", "revoked"] {
        let f = setup();
        let cancel = Cancel::never();
        if mode != "absent" {
            f.ledger
                .record(&f.request, &f.principal, &f.agent, &cancel)
                .unwrap();
        }
        if mode == "changed" {
            f.store
                .patch(
                    &f.request.existing.row.id,
                    &RowPatch {
                        text: Some("changed source".into()),
                        ..RowPatch::default()
                    },
                )
                .unwrap();
        }
        if mode == "revoked" {
            f.policy.allowed.store(false, Ordering::SeqCst);
        }
        let decision =
            parse_json(r#"{"resolution":"keep_a","confidence":0.95,"reason":"fixture"}"#).unwrap();
        let request = ResolutionRequest {
            operation_id: uuid::Uuid::new_v4(),
            conflict: &f.request,
            decision: &decision,
        };
        assert!(
            f.ledger
                .propose_resolution(&request, &f.principal, &f.agent, &cancel)
                .is_err(),
            "{mode}"
        );
        assert!(!f
            .root
            .path()
            .join("workspace/.adaptive-learning/conflict-resolved.jsonl")
            .exists());
    }
}
#[test]
fn removed_observation_cannot_leave_an_applicable_recommendation() {
    let f = setup();
    let cancel = Cancel::never();
    f.ledger
        .record(&f.request, &f.principal, &f.agent, &cancel)
        .unwrap();
    let decision =
        parse_json(r#"{"resolution":"keep_a","confidence":0.95,"reason":"fixture"}"#).unwrap();
    let request = ResolutionRequest {
        operation_id: uuid::Uuid::new_v4(),
        conflict: &f.request,
        decision: &decision,
    };
    f.ledger
        .propose_resolution(&request, &f.principal, &f.agent, &cancel)
        .unwrap();
    fs::write(
        f.root
            .path()
            .join("workspace/.adaptive-learning/conflict-log.jsonl"),
        "",
    )
    .unwrap();
    assert!(f
        .ledger
        .find_resolution(&f.request.new.row.id, &f.principal, &f.agent, &cancel)
        .is_err());
}
#[test]
fn concurrent_proposal_retries_are_single_and_colliding_decisions_refuse() {
    let f = setup();
    let cancel = Cancel::never();
    f.ledger
        .record(&f.request, &f.principal, &f.agent, &cancel)
        .unwrap();
    let decision=parse_json(r#"{"resolution":"merge","confidence":0.95,"reason":"fixture","mergedText":"Combined synthetic decision"}"#).unwrap();
    let operation_id = uuid::Uuid::new_v4();
    let request = ResolutionRequest {
        operation_id,
        conflict: &f.request,
        decision: &decision,
    };
    std::thread::scope(|scope| {
        let hs = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    f.ledger
                        .propose_resolution(&request, &f.principal, &f.agent, &cancel)
                })
            })
            .collect::<Vec<_>>();
        for h in hs {
            h.join().unwrap().unwrap();
        }
    });
    let file = f
        .root
        .path()
        .join("workspace/.adaptive-learning/conflict-resolved.jsonl");
    let before = fs::read(&file).unwrap();
    assert_eq!(std::str::from_utf8(&before).unwrap().lines().count(), 1);
    let changed =
        parse_json(r#"{"resolution":"keep_b","confidence":0.95,"reason":"fixture"}"#).unwrap();
    let request = ResolutionRequest {
        operation_id,
        conflict: &f.request,
        decision: &changed,
    };
    assert!(f
        .ledger
        .propose_resolution(&request, &f.principal, &f.agent, &cancel)
        .is_err());
    assert_eq!(fs::read(file).unwrap(), before);
}
#[test]
fn recommendation_lookup_filters_before_tail_and_rechecks_current_access() {
    let f = setup();
    let cancel = Cancel::never();
    f.ledger
        .record(&f.request, &f.principal, &f.agent, &cancel)
        .unwrap();
    let decision =
        parse_json(r#"{"resolution":"keep_a","confidence":0.95,"reason":"fixture"}"#).unwrap();
    let request = ResolutionRequest {
        operation_id: uuid::Uuid::new_v4(),
        conflict: &f.request,
        decision: &decision,
    };
    let row = f
        .ledger
        .propose_resolution(&request, &f.principal, &f.agent, &cancel)
        .unwrap();
    let file = f
        .root
        .path()
        .join("workspace/.adaptive-learning/conflict-resolved.jsonl");
    let mut bytes = fs::read(&file).unwrap();
    let mut foreign = row.clone();
    foreign["ownerUserId"] = json!("foreign-owner");
    let line = serde_json::to_string(&foreign).unwrap() + "\n";
    for _ in 0..1100 {
        bytes.extend_from_slice(line.as_bytes());
    }
    fs::write(&file, bytes).unwrap();
    assert_eq!(
        f.ledger
            .find_resolution(&f.request.new.row.id, &f.principal, &f.agent, &cancel)
            .unwrap(),
        Some(row)
    );
    f.store
        .patch(
            &f.request.existing.row.id,
            &RowPatch {
                status: Some("deleted".into()),
                ..RowPatch::default()
            },
        )
        .unwrap();
    assert!(f
        .ledger
        .find_resolution(&f.request.new.row.id, &f.principal, &f.agent, &cancel)
        .is_err());
}
#[test]
fn review_only_is_not_selected_and_an_unfinished_line_changes_nothing() {
    let f = setup();
    let cancel = Cancel::never();
    f.ledger
        .record(&f.request, &f.principal, &f.agent, &cancel)
        .unwrap();
    let decision = parse_json(
        r#"{"resolution":"merge","confidence":0.8,"reason":"fixture","mergedText":"Review"}"#,
    )
    .unwrap();
    let request = ResolutionRequest {
        operation_id: uuid::Uuid::new_v4(),
        conflict: &f.request,
        decision: &decision,
    };
    f.ledger
        .propose_resolution(&request, &f.principal, &f.agent, &cancel)
        .unwrap();
    assert!(f
        .ledger
        .find_resolution(&f.request.new.row.id, &f.principal, &f.agent, &cancel)
        .unwrap()
        .is_none());
    let file = f
        .root
        .path()
        .join("workspace/.adaptive-learning/conflict-resolved.jsonl");
    let mut bytes = fs::read(&file).unwrap();
    bytes.push(b'{');
    fs::write(&file, &bytes).unwrap();
    let found = |of: &str| {
        f.ledger
            .find_resolution(of, &f.principal, &f.agent, &cancel)
            .unwrap()
    };
    assert!(found(&f.request.new.row.id).is_none());
    f.ledger
        .propose_resolution(&request, &f.principal, &f.agent, &cancel)
        .unwrap();
    assert_eq!(fs::read(&file).unwrap(), bytes);
    // The next proposal stands on a line of its own.
    let decision =
        parse_json(r#"{"resolution":"keep_a","confidence":0.95,"reason":"fixture"}"#).unwrap();
    let strong = ResolutionRequest {
        operation_id: uuid::Uuid::new_v4(),
        conflict: &f.request,
        decision: &decision,
    };
    let proposed = f
        .ledger
        .propose_resolution(&strong, &f.principal, &f.agent, &cancel)
        .unwrap();
    assert_eq!(found(&f.request.new.row.id), Some(proposed));
    assert!(fs::read(&file).unwrap().starts_with(&bytes));
}
/// An observed pair and the merge that is proposed for it, with both logs.
fn merged(f: &Fixture) -> (Value, [std::path::PathBuf; 2]) {
    let cancel = Cancel::never();
    f.ledger
        .record(&f.request, &f.principal, &f.agent, &cancel)
        .unwrap();
    let decision = parse_json(
        r#"{"resolution":"merge","confidence":0.95,"reason":"fixture","mergedText":"Combined synthetic decision"}"#,
    )
    .unwrap();
    let request = ResolutionRequest {
        operation_id: uuid::Uuid::from_u128(7),
        conflict: &f.request,
        decision: &decision,
    };
    let row = f
        .ledger
        .propose_resolution(&request, &f.principal, &f.agent, &cancel)
        .unwrap();
    assert_eq!(
        f.ledger
            .propose_resolution(&request, &f.principal, &f.agent, &cancel)
            .unwrap(),
        row
    );
    let logs = f.root.path().join("workspace/.adaptive-learning");
    let logs = ["conflict-log.jsonl", "conflict-resolved.jsonl"].map(|name| logs.join(name));
    (row, logs)
}
/// Neither the cards nor the model are quoted in a log, and nobody makes do with half of what was proposed.
#[test]
fn neither_log_holds_a_word_and_without_its_file_a_proposal_is_none() {
    for lost in [0, 1] {
        let f = setup();
        let (row, logs) = merged(&f);
        let lines = logs.each_ref().map(|log| {
            let text = fs::read_to_string(log).unwrap();
            for word in ["synthetic", "fixture\"", "Combined"] {
                assert!(!text.contains(word), "{text}");
            }
            serde_json::from_str::<Value>(&text).unwrap()
        });
        assert_eq!(entry(&logs[1], &lines[1]), row);
        assert_eq!(entry(&logs[0], &lines[0]), row["original"]);
        let id = lines[lost]["evidenceId"].as_str().unwrap();
        let files = logs[0].with_file_name("conflict-evidence");
        fs::remove_file(files.join(format!("{id}.json"))).unwrap();
        let of = &f.request.new.row.id;
        let found = f
            .ledger
            .find_resolution(of, &f.principal, &f.agent, &Cancel::never());
        assert!(found.is_err());
    }
}
/// Entries of an earlier version hold everything themselves. They are read, and stay as they are.
#[test]
fn entries_of_an_earlier_version_are_still_read() {
    let f = setup();
    let (row, logs) = merged(&f);
    fs::remove_dir_all(logs[0].with_file_name("conflict-evidence")).unwrap();
    let before = [&row["original"], &row].map(|entry| format!("{entry}\n"));
    for (log, text) in logs.iter().zip(&before) {
        fs::write(log, text).unwrap();
    }
    let of = &f.request.new.row.id;
    let found = f
        .ledger
        .find_resolution(of, &f.principal, &f.agent, &Cancel::never());
    assert_eq!(found.unwrap(), Some(row.clone()));
    assert_eq!(merged(&f).0, row);
    assert_eq!(logs.map(|log| fs::read_to_string(log).unwrap()), before);
}
