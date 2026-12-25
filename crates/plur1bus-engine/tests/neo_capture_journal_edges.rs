//! Publication edges: retained global history, collision ownership and filesystem redirection.
#![allow(clippy::unwrap_used, clippy::panic, reason = "fixture assertions")]
#[allow(dead_code, reason = "this suite only uses the fixture copy helper")]
#[path = "support/plugin_store.rs"]
mod plugin_store;
#[path = "recall_support.rs"]
mod support;
use plur1bus_engine::neo::sources::Forgotten;
use plur1bus_engine::store::row::arrow_schema;
use plur1bus_engine::{
    capture::shared_scope::CapturePolicy,
    context::{harness_user_principal, RequestContext},
    contract::{Cancel, EngineError, TurnRecord},
    neo::{capture_journal::CaptureJournal, merged::Layout},
};
use serde_json::{json, Value};
use std::{fs, io::Write, path::PathBuf, sync::Arc};
struct Allow;
impl CapturePolicy for Allow {
    fn allowed(&self, _: &RequestContext) -> Result<bool, EngineError> {
        Ok(true)
    }
}
fn setup() -> (
    tempfile::TempDir,
    Arc<support::TestHost>,
    CaptureJournal,
    TurnRecord,
    RequestContext,
    PathBuf,
) {
    let root = support::canonical_tempdir();
    let host = Arc::new(support::TestHost::new(root.path().join("state")));
    host.set_workspace("alpha", root.path().into());
    let turn: TurnRecord = serde_json::from_value(json!({"agentId":"alpha",
        "principal":{"agentId":"alpha","workspace":format!("workspace-dir:v1:{}",root.path().display()),
            "user":harness_user_principal("one"),"channel":"telegram","accountId":"fixture",
            "chat":{"id":"fixture","kind":"direct"},"trust":"proved"},
        "agent":{"origin":"user","background":false},"runId":"run","sessionKey":"session",
        "incognito":false,"messages":[{"role":"user","content":"Architecture decision chosen"}]})).unwrap();
    let ctx = RequestContext::build(&turn.principal, &turn.agent, host.as_ref()).unwrap();
    let directory = root
        .path()
        .join("workspaces")
        .join(Layout::for_key(&ctx.workspace_key).canonical);
    let journal = CaptureJournal::open(root.path(), host.clone(), Arc::new(Allow)).unwrap();
    journal.record(&turn, &ctx, &Cancel::never()).unwrap();
    (root, host, journal, turn, ctx, directory)
}
fn rows(path: &std::path::Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}
fn append(path: &std::path::Path, row: &Value) {
    writeln!(
        fs::OpenOptions::new().append(true).open(path).unwrap(),
        "{row}"
    )
    .unwrap();
}
#[test]
fn publication_retains_global_history_and_newer_status_and_old_dedupe_keys() {
    let (_root, _host, journal, mut turn, ctx, dir) = setup();
    let index = dir.join("candidate-index.jsonl");
    let original = rows(&index)[0].clone();
    let mut retained = original.clone();
    retained["id"] = json!("retained-history");
    append(&index, &retained);
    let mut tombstone = original.clone();
    tombstone["status"] = json!("tombstoned");
    tombstone["updatedAt"] = json!("2099-01-01T00:00:00.000Z");
    append(&index, &tombstone);
    let record_index = dir.join("record-index.json");
    let mut old: Value = serde_json::from_slice(&fs::read(&record_index).unwrap()).unwrap();
    old["ids"]["turns"]
        .as_array_mut()
        .unwrap()
        .push(json!("pruned-history-id"));
    fs::write(&record_index, serde_json::to_vec(&old).unwrap()).unwrap();
    turn.messages[0].content = "another unique project fact".into();
    journal.record(&turn, &ctx, &Cancel::never()).unwrap();
    let final_rows = rows(&index);
    assert!(final_rows.iter().any(|r| r["id"] == retained["id"]));
    assert_eq!(
        final_rows
            .iter()
            .find(|r| r["id"] == original["id"])
            .unwrap()["status"],
        "tombstoned"
    );
    let final_index: Value = serde_json::from_slice(&fs::read(&record_index).unwrap()).unwrap();
    assert!(final_index["ids"]["turns"]
        .as_array()
        .unwrap()
        .contains(&json!("pruned-history-id")));
}
#[test]
fn d139_rebuild_preserves_sensitivity_on_journal_and_index_only_candidates() {
    use plugin_store::copy_and_hash;
    use plur1bus_engine::{
        neo::{global::Options, merged::MetadataReader},
        store::neo_files::{Generation, NeoFiles},
    };
    let (root, host, journal, mut turn, ctx, dir) = setup();
    drop(journal);
    let index = dir.join("candidate-index.jsonl");
    let source = dir.join("memory-candidates.jsonl");
    let mut revision = rows(&source)[0].clone();
    revision["updatedAt"] = json!("2099-01-01T00:00:00.000Z");
    revision["sensitivity"] = json!("confidential");
    revision["sensitivitySource"] = json!("rules");
    append(&source, &revision);

    let mut index_only = rows(&index)[0].clone();
    index_only["id"] = json!("d139-index-only-candidate");
    index_only["sensitivity"] = json!("personal");
    index_only["sensitivitySource"] = json!("llm");
    index_only["embeddingDims"] = json!(1);
    append(&index, &index_only);
    let id = index_only["id"].as_str().unwrap().to_owned();
    NeoFiles::open(&dir)
        .unwrap()
        .write_generation(&Generation::new(0), &[(id.clone(), vec![1.])])
        .unwrap();
    assert!(!rows(&source)
        .iter()
        .any(|row| row["id"] == index_only["id"]));

    let copied = support::canonical_tempdir();
    let original = copy_and_hash(root.path(), Some(copied.path()));
    let copied_journal = CaptureJournal::open(copied.path(), host, Arc::new(Allow)).unwrap();
    turn.messages[0].content = "another unique project fact".into();
    copied_journal
        .record(&turn, &ctx, &Cancel::never())
        .unwrap();

    let rebuilt = rows(&copied.path().join(index.strip_prefix(root.path()).unwrap()));
    for expected in [revision, index_only] {
        let row = rebuilt
            .iter()
            .find(|row| row["id"] == expected["id"])
            .unwrap();
        assert_eq!(row["sensitivity"], expected["sensitivity"]);
        assert_eq!(row["sensitivitySource"], expected["sensitivitySource"]);
        for key in ["scope", "ownerUserId", "visibility"] {
            assert_eq!(row[key], expected[key], "{key}");
        }
    }
    let reader =
        MetadataReader::open(copied.path(), &ctx.workspace_key, Forgotten::none()).unwrap();
    let result = reader
        .search_global(
            &Options {
                query_vector: &[1.],
                top_k: 10,
                min_similarity: 0.,
                half_life_days: 30.,
                max_candidates: 100,
                exclude_ids: &[],
                now_ms: 1_800_000_000_000.,
            },
            &ctx,
            &Cancel::never(),
        )
        .unwrap();
    assert!(result.from_index);
    assert_eq!(result.with_vector, 1);
    assert_eq!(result.hits.len(), 1);
    assert_eq!(copy_and_hash(root.path(), None), original);
}

#[test]
fn distinct_principals_keep_separate_content_and_the_shared_index_keeps_both() {
    let (root, host, journal, mut turn, _, dir) = setup();
    let first = rows(&dir.join("memory-candidates.jsonl"));
    turn.principal.user =
        Some(serde_json::from_value(json!(harness_user_principal("two"))).unwrap());
    turn.session_key = Some("other-session".into());
    let ctx = RequestContext::build(&turn.principal, &turn.agent, host.as_ref()).unwrap();
    assert_eq!(
        journal
            .record(&turn, &ctx, &Cancel::never())
            .unwrap()
            .candidates,
        1
    );
    let candidates = rows(&dir.join("memory-candidates.jsonl"));
    assert_eq!(candidates.len(), 2);
    assert_eq!(candidates[0], first[0]);
    assert_ne!(candidates[0]["ownerUserId"], candidates[1]["ownerUserId"]);
    assert_eq!(rows(&dir.join("candidate-index.jsonl")).len(), 2);
    drop(root);
}
#[cfg(unix)]
#[test]
fn replaced_journal_links_never_write_outside_the_trusted_root() {
    let (_root, _host, journal, mut turn, ctx, dir) = setup();
    let outside = support::canonical_tempdir();
    let target = outside.path().join("target");
    fs::write(&target, b"outside sentinel\n").unwrap();
    let leaf = dir.join("turn-journal.jsonl");
    let original = fs::read(&leaf).unwrap();
    turn.messages[0].content = "another unique message".into();
    for hard in [false, true] {
        fs::remove_file(&leaf).unwrap();
        if hard {
            fs::hard_link(&target, &leaf).unwrap();
        } else {
            std::os::unix::fs::symlink(&target, &leaf).unwrap();
        }
        assert!(journal.record(&turn, &ctx, &Cancel::never()).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"outside sentinel\n");
        fs::remove_file(&leaf).unwrap();
        fs::write(&leaf, &original).unwrap();
    }
}
