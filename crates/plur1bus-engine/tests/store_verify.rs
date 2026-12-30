//! `plur1bus-engine verify-store` over the synthetic 7.29.3 installation: what it reports, that
//! it changes nothing, and that every deviation has a name and an exit code.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "fixture assertions"
)]

#[path = "support/plugin_7293.rs"]
mod plugin_7293;
use lancedb::{
    query::{ExecutableQuery, QueryBase},
    table::NewColumnTransform,
};
use plugin_7293::{Fixture, Setup, FRESH_AGENT, MIGRATED_AGENT};
use plur1bus_engine::store::identity::canonical_identity;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

/// Text that exists only inside cards and companion files.
const CONTENT: [&str; 10] = [
    "raised beds",
    "fixture library",
    "Water the",
    "green tea",
    "forgotten",
    "Fixture Speaker",
    "Fixture Room",
    "peer-1",
    "invented conversation",
    "2026-12-01-fixture-episode",
];

struct Installed {
    _scratch: tempfile::TempDir,
    root: PathBuf,
    /// The plugin installation: the source of the import.
    source: Fixture,
    /// The harness tree an import leaves: the partitions, copied.
    target: PathBuf,
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().map(Result::unwrap) {
        let destination = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &destination);
        } else {
            fs::copy(entry.path(), destination).unwrap();
        }
    }
}

/// Names and bytes of everything below `directory`.
fn hash(directory: &Path) -> String {
    fn walk(directory: &Path, sha: &mut Sha256) {
        let mut entries: Vec<_> = fs::read_dir(directory)
            .unwrap()
            .map(Result::unwrap)
            .collect();
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            sha.update(entry.path().to_string_lossy().as_bytes());
            if entry.file_type().unwrap().is_dir() {
                walk(&entry.path(), sha);
            } else {
                sha.update(fs::read(entry.path()).unwrap());
            }
        }
    }
    let mut sha = Sha256::new();
    walk(directory, &mut sha);
    format!("{:x}", sha.finalize())
}

fn installed() -> Installed {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    let (_, identity, identity_id) = canonical_identity(
        &serde_json::from_value(json!({
            "provider":"local-transformers", "model":"fixture-space", "revision":"1",
            "dimension":4, "normalization":"l2", "prefixScheme":"[]", "instruction":"",
            "dtype":"float32", "tokenCap":null, "pooling":"mean", "artifacts":[]
        }))
        .unwrap(),
    )
    .unwrap();
    let source = plugin_7293::build(
        &root,
        &Setup {
            identity_json: &identity,
            identity_id: &identity_id,
            dimension: 4,
            workspace_identity: "workspace:v1:fixture",
            user_principal: "user:v1:fixture",
        },
    );
    let target = root.join("home/state/lancedb");
    for partition in &source.partitions {
        copy(
            &source.base.join(&partition.relative),
            &target.join(&partition.relative),
        );
    }
    Installed {
        _scratch: scratch,
        root,
        source,
        target,
    }
}

impl Installed {
    /// The report of the import that produced `target`.
    fn report(&self) -> Value {
        let stores: Vec<Value> = self
            .source
            .partitions
            .iter()
            .map(|p| json!({"storeId":p.store_id, "action":"taken-over", "rows":p.physical, "reasons":[]}))
            .collect();
        json!({"mode":"apply", "stores":stores, "profilesOrAgents":[]})
    }

    fn write_report(&self, report: &Value) -> PathBuf {
        let path = self.root.join("report.json");
        fs::write(&path, report.to_string()).unwrap();
        path
    }

    /// The table of `agent` in the checked tree.
    fn with_table<F, Fut>(&self, agent: &str, change: F)
    where
        F: FnOnce(lancedb::Table) -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let directory = self.target.join(agent);
            let table = lancedb::connect(directory.to_str().unwrap())
                .execute()
                .await
                .unwrap()
                .open_table("memories")
                .execute()
                .await
                .unwrap();
            change(table).await;
        });
    }
}

/// Exit code, envelope and raw stdout of one run.
fn verify(args: &[&dyn AsRef<std::ffi::OsStr>]) -> (i32, Value, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_plur1bus-engine"));
    command.arg("verify-store");
    for arg in args {
        command.arg(arg.as_ref());
    }
    let output = command.output().unwrap();
    assert!(
        output.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let envelope = serde_json::from_str(stdout.lines().last().unwrap()).unwrap();
    (output.status.code().expect("no crash"), envelope, stdout)
}

fn store<'a>(envelope: &'a Value, store_id: &str) -> &'a Value {
    find(&envelope["value"]["checked"]["stores"], "storeId", store_id)
}

fn compared<'a>(envelope: &'a Value, store_id: &str) -> &'a Value {
    find(
        &envelope["value"]["comparison"]["stores"],
        "storeId",
        store_id,
    )
}

fn find<'a>(list: &'a Value, key: &str, value: &str) -> &'a Value {
    list.as_array()
        .unwrap()
        .iter()
        .find(|item| item[key] == value)
        .unwrap_or_else(|| panic!("no {value} in {list}"))
}

const ALPHA: &str = "agent:agent-alpha";
const BETA: &str = "agent:agent-beta";

#[test]
fn an_exact_copy_matches_and_no_byte_changes_anywhere() {
    let installed = installed();
    let report = installed.write_report(&installed.report());
    let before = hash(&installed.root);
    let (exit, envelope, stdout) = verify(&[
        &"--root",
        &installed.target,
        &"--report",
        &report,
        &"--against",
        &installed.source.base,
        &"--workspace",
        &installed.source.workspace,
    ]);
    assert_eq!(hash(&installed.root), before);
    assert_eq!(
        (exit, &envelope["value"]["verdict"]),
        (0, &json!("ok")),
        "{stdout}"
    );
    assert_eq!(envelope["schema"], "import.verify/1");
    let comparison = &envelope["value"]["comparison"];
    assert_eq!(comparison["basis"], "report+source");
    assert_eq!(comparison["activeRowsCompared"], true);
    assert_eq!(comparison["stores"].as_array().unwrap().len(), 4);
    assert_eq!(
        compared(&envelope, ALPHA)["active"],
        json!({"expected":10,"found":10})
    );
    assert_eq!(
        compared(&envelope, ALPHA)["physical"],
        json!({"expected":13,"found":13})
    );
    // Only the tree that was imported into is asked whether it has the deletions of the other one.
    let value = &envelope["value"];
    assert_eq!(value["checked"]["deletionsTakenOver"]["state"], "no");
    assert!(value["source"].is_object());
    assert_eq!(value["source"].get("deletionsTakenOver"), None);
    let human = envelope["human"].as_str().unwrap();
    assert_eq!(human.matches("NOT taken over").count(), 1, "{human}");
    // The way to recall, for that tree alone and with the step that is still to do.
    for step in [
        "plur1bus import deletions --apply",
        "plur1bus memory chat-account show",
        "contextWeighting.recall imported",
    ] {
        assert_eq!(human.matches(step).count(), 1, "{human}");
    }
    assert_eq!(human.matches("    tombstones: ").count(), 2, "{human}");
    for content in CONTENT {
        assert!(!stdout.contains(content), "content in output: {content}");
    }
}

#[test]
fn each_store_reports_rows_identity_columns_and_the_companion_data() {
    let installed = installed();
    let (exit, envelope, stdout) = verify(&[
        &"--root",
        &installed.source.base,
        &"--workspace",
        &installed.source.workspace,
    ]);
    assert_eq!(exit, 0, "{stdout}");
    for partition in &installed.source.partitions {
        let found = store(&envelope, &partition.store_id);
        assert_eq!(found["status"], "ok", "{found}");
        assert_eq!(
            found["rows"],
            json!({"physical":partition.physical, "active":partition.active,
                "archived":partition.archived, "superseded":partition.superseded,
                "deleted":partition.deleted, "other":0}),
            "{}",
            partition.store_id
        );
        assert_eq!(found["embeddingIdentity"]["state"], "recorded");
        assert_eq!(found["embeddingIdentity"]["model"], "fixture-space");
        assert_eq!(found["embeddingIdentity"]["dimension"], 4);
        assert_eq!(found["vectorDimension"], 4);
        assert_eq!(found["columns"]["plugin"].as_array().unwrap().len(), 16);
        assert_eq!(found["columns"]["unknown"], json!([]));
        assert_eq!(found["columns"]["mismatched"], json!([]));
    }
    assert_eq!(store(&envelope, ALPHA)["columns"]["known"], 85);
    let tree = &envelope["value"]["checked"];
    assert_eq!(
        tree["tombstones"],
        json!([{"agentId":FRESH_AGENT, "records":1, "unreadableLines":0}])
    );
    let item = |kind: &str| find(&tree["notCarriedByImport"], "kind", kind);
    assert_eq!(item("tombstones")["records"], 1);
    assert_eq!(item("proposals")["files"], 1);
    assert_eq!(item("neo")["files"], 4);
    assert!(item("media")["files"].as_u64().unwrap() > 1);
    assert_eq!(item("semantic-lens")["files"], 2);
    assert_eq!(item("episodes")["files"], 1);
    assert_eq!(item("adaptive-learning")["records"], 1);
    assert_eq!(tree["unrecognised"], json!([]));
    let human = envelope["human"].as_str().unwrap();
    assert!(human.contains("does NOT take over"), "{human}");
    for content in CONTENT {
        assert!(!stdout.contains(content), "content in output: {content}");
    }
}

/// What the plugin keeps beside a store since 7.29.5 is named where it is, with a word about it.
#[test]
fn what_newer_plugins_keep_beside_a_store_has_a_name_and_a_reason() {
    let installed = installed();
    let source = &installed.source;
    let removal = json!({"schemaVersion":1, "memoryId":"00000000-0000-4000-8000-000000000009",
        "agentId":FRESH_AGENT, "status":"removed", "source":"memory_forget",
        "at":"2026-12-03T00:00:00.000Z", "previousVersions":[]});
    let zeros = "0".repeat(64);
    let neo = plugin_7293::neo_workspace_dir("fixture-workspace");
    let beside = [
        (
            "agent-alpha.removals.log",
            format!("{removal}\n{{\"broken\n"),
        ),
        ("agent-gamma.removals.log", format!("{removal}\n")),
        ("agent-alpha.mirrors.log", "x 1\n".to_owned()),
    ];
    let below = [
        format!("_neo/workspaces/{neo}/turn-history-{zeros}.json"),
        "_neo/.retrieval-receipts/user/receipts.jsonl".into(),
        "_critical-review/agent-alpha.json".into(),
        ".plur1bus-authority/generated/agent-alpha.json".into(),
        ".plur1bus-authority/legacy-exports/0123456789abcdef/memories/a.md".into(),
        ".plur1bus-authority/legacy-exports/0123456789abcdef/memories/b.md".into(),
    ];
    let evidence = source
        .workspace
        .join(".adaptive-learning/conflict-evidence/a.json");
    let files = beside
        .map(|(name, text)| (source.memory.join("_tombstones").join(name), text))
        .into_iter()
        .chain(below.map(|name| (source.base.join(name), "raised beds".to_owned())))
        .chain([(evidence, "green tea".to_owned())]);
    for (path, text) in files {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let args: [&dyn AsRef<std::ffi::OsStr>; 4] =
        [&"--root", &source.base, &"--workspace", &source.workspace];
    let (exit, envelope, stdout) = verify(&args);
    assert_eq!(exit, 0, "{stdout}");
    let tree = &envelope["value"]["checked"];
    assert_eq!(
        tree["tombstones"],
        json!([{"agentId":FRESH_AGENT, "records":1, "removals":1, "unreadableLines":1},
            {"agentId":"agent-gamma", "records":0, "removals":1, "unreadableLines":0}])
    );
    let item = |kind: &str| find(&tree["notCarriedByImport"], "kind", kind);
    assert_eq!(item("tombstones")["files"], 3);
    assert_eq!(item("tombstones")["records"], 3);
    let human = envelope["human"].as_str().unwrap();
    assert!(
        human.contains(", notes of other removals: 1 (1 unreadable lines)"),
        "{human}"
    );
    for (kind, files) in [
        ("neo-turn-history", 1),
        ("neo-retrieval-receipts", 1),
        ("conflict-evidence", 1),
        ("critical-review", 1),
        ("vault-mirrors", 1),
        ("vault-records", 1),
        ("vault-originals", 2),
    ] {
        assert_eq!(item(kind)["files"], files, "{kind}");
        let note = item(kind)["note"].as_str().unwrap();
        assert!(human.contains(&format!(" ({note})\n")), "{kind}: {human}");
    }
    // What has a name of its own is not counted twice.
    assert_eq!(item("neo")["files"], 4);
    assert_eq!(item("adaptive-learning")["files"], 1);
    assert_eq!(tree["unrecognised"], json!([]));
    for content in CONTENT {
        assert!(!stdout.contains(content), "content in output: {content}");
    }
}

/// What a capture leaves beside the tables is the engine's own; a name that only begins like it is not.
#[test]
fn the_directories_of_a_capture_are_known() {
    let installed = installed();
    let base = &installed.source.base;
    let leases = format!(".capture-leases-{}", "0a".repeat(32));
    for name in ["_capture-admissions", "_capture-turns", &leases] {
        fs::create_dir(base.join(name)).unwrap();
    }
    let unrecognised = || {
        let (_, envelope, _) = verify(&[&"--root", base]);
        envelope["value"]["checked"]["unrecognised"].clone()
    };
    assert_eq!(unrecognised(), json!([]));
    for name in ["_capture-notes", ".capture-leases-notes"] {
        fs::create_dir(base.join(name)).unwrap();
    }
    assert_eq!(unrecognised().as_array().unwrap().len(), 2);
}

#[test]
fn without_workspaces_the_workspace_files_are_named_as_not_inspected() {
    let installed = installed();
    let (_, envelope, _) = verify(&[&"--root", &installed.source.base]);
    let list = &envelope["value"]["checked"]["notCarriedByImport"];
    assert_eq!(find(list, "kind", "episodes")["inspected"], false);
    assert_eq!(find(list, "kind", "neo")["inspected"], true);
}

#[test]
fn a_report_alone_compares_physical_rows_and_says_that_active_rows_were_not() {
    let installed = installed();
    let report = installed.write_report(&installed.report());
    let (exit, envelope, _) = verify(&[&"--root", &installed.target, &"--report", &report]);
    assert_eq!(exit, 0);
    assert_eq!(envelope["value"]["comparison"]["activeRowsCompared"], false);
    assert!(compared(&envelope, ALPHA).get("active").is_none());
    assert!(envelope["human"]
        .as_str()
        .unwrap()
        .contains("Active rows were NOT compared"));
}

#[test]
fn a_lost_row_is_a_mismatch_with_exit_code_1() {
    let installed = installed();
    let report = installed.write_report(&installed.report());
    installed.with_table(FRESH_AGENT, |table| async move {
        table
            .delete("id = '00000000-0000-4000-8000-000000000001'")
            .await
            .unwrap();
    });
    let (exit, envelope, _) = verify(&[&"--root", &installed.target, &"--report", &report]);
    assert_eq!(
        (exit, &envelope["value"]["verdict"]),
        (1, &json!("mismatch"))
    );
    let line = compared(&envelope, ALPHA);
    assert_eq!(line["result"], "mismatch");
    assert_eq!(line["physical"], json!({"expected":13,"found":12}));
    assert_eq!(compared(&envelope, BETA)["result"], "match");
}

#[test]
fn a_changed_status_is_caught_by_the_active_rows_only() {
    let installed = installed();
    let report = installed.write_report(&installed.report());
    installed.with_table(FRESH_AGENT, |table| async move {
        table
            .update()
            .only_if("id = '00000000-0000-4000-8000-000000000001'")
            .column("status", "'archived'")
            .execute()
            .await
            .unwrap();
    });
    let (exit, envelope, _) = verify(&[&"--root", &installed.target, &"--report", &report]);
    assert_eq!(exit, 0, "physical rows are unchanged: {envelope}");
    let (exit, envelope, _) = verify(&[
        &"--root",
        &installed.target,
        &"--against",
        &installed.source.base,
    ]);
    assert_eq!(exit, 1);
    let line = compared(&envelope, ALPHA);
    assert_eq!(line["result"], "mismatch");
    assert_eq!(line["active"], json!({"expected":10,"found":9}));
    assert_eq!(line["physical"], json!({"expected":13,"found":13}));
}

#[test]
fn imported_memory_cards_are_expected_on_top_of_the_copied_rows() {
    let installed = installed();
    let mut report = installed.report();
    report["profilesOrAgents"] =
        json!([{"harnessAgentId":FRESH_AGENT, "memory":{"importedCount":1}}]);
    let report = installed.write_report(&report);
    let args: [&dyn AsRef<std::ffi::OsStr>; 6] = [
        &"--root",
        &installed.target,
        &"--report",
        &report,
        &"--against",
        &installed.source.base,
    ];
    let (exit, envelope, _) = verify(&args);
    assert_eq!(exit, 1, "the card is not there yet");
    installed.with_table(FRESH_AGENT, |table| async move {
        let row: Vec<_> = futures::TryStreamExt::try_collect(
            table
                .query()
                .only_if("id = '00000000-0000-4000-8000-000000000001'")
                .execute()
                .await
                .unwrap(),
        )
        .await
        .unwrap();
        let schema = table.schema().await.unwrap();
        table
            .add(Box::new(arrow_array::RecordBatchIterator::new(
                row.into_iter().map(Ok),
                schema,
            )))
            .execute()
            .await
            .unwrap();
    });
    let (after, envelope_after, _) = verify(&args);
    assert_eq!(after, 0, "{envelope} {envelope_after}");
    let line = compared(&envelope_after, ALPHA);
    assert_eq!(line["importedCards"], 1);
    assert_eq!(line["active"], json!({"expected":11,"found":11}));
}

#[test]
fn a_store_that_was_not_taken_over_is_a_deviation() {
    let installed = installed();
    let mut report = installed.report();
    let beta = report["stores"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|s| s["storeId"] == BETA)
        .unwrap();
    beta["action"] = json!("skipped");
    let report = installed.write_report(&report);
    let (exit, envelope, _) = verify(&[&"--root", &installed.target, &"--report", &report]);
    assert_eq!(exit, 1);
    assert_eq!(compared(&envelope, BETA)["result"], "not-taken-over");

    // Missing from the checked tree although the report says it was taken over.
    fs::remove_dir_all(installed.target.join(MIGRATED_AGENT)).unwrap();
    let report = installed.write_report(&installed.report());
    let (exit, envelope, _) = verify(&[&"--root", &installed.target, &"--report", &report]);
    assert_eq!(exit, 1);
    assert_eq!(compared(&envelope, BETA)["result"], "missing");
}

#[test]
fn a_newer_store_is_named_and_not_a_crash() {
    let installed = installed();
    installed.with_table(FRESH_AGENT, |table| async move {
        table
            .add_columns(
                NewColumnTransform::SqlExpressions(vec![("futureColumn".into(), "''".into())]),
                None,
            )
            .await
            .unwrap();
    });
    let (exit, envelope, _) = verify(&[&"--root", &installed.target]);
    assert_eq!((exit, &envelope["value"]["verdict"]), (1, &json!("failed")));
    let found = store(&envelope, ALPHA);
    assert_eq!(found["status"], "newer-schema");
    assert_eq!(found["columns"]["unknown"], json!(["futureColumn"]));
    assert_eq!(found["rows"]["physical"], 13);
}

#[test]
fn a_newer_schema_marker_is_named() {
    let installed = installed();
    fs::write(
        installed.target.join("_schema.json"),
        r#"{"schemaVersion":"2"}"#,
    )
    .unwrap();
    let (exit, envelope, _) = verify(&[&"--root", &installed.target]);
    assert_eq!(exit, 1);
    assert_eq!(store(&envelope, ALPHA)["status"], "newer-schema");
}

#[test]
fn columns_appended_by_a_migration_are_ok_and_the_grown_form_is_named() {
    let installed = installed();
    installed.with_table(FRESH_AGENT, |table| async move {
        for (name, sql) in [("chunkGroupId", "''"), ("halfLifeDays", "30")] {
            table.drop_columns(&[name]).await.unwrap();
            table
                .add_columns(
                    NewColumnTransform::SqlExpressions(vec![(name.into(), sql.into())]),
                    None,
                )
                .await
                .unwrap();
        }
    });
    let (exit, envelope, _) = verify(&[&"--root", &installed.target]);
    assert_eq!(exit, 0, "{envelope}");
    let found = store(&envelope, ALPHA);
    assert_eq!(found["status"], "ok", "{found}");
    assert_eq!(
        found["columns"]["appended"],
        json!(["chunkGroupId", "halfLifeDays"])
    );
    assert_eq!(
        found["columns"]["wholeNumbersOnly"],
        json!(["halfLifeDays"])
    );
    let human = envelope["human"].as_str().unwrap();
    assert!(human.contains("grown form: 2 baseline columns"), "{human}");
    assert!(human.contains("rounded to whole days"), "{human}");
}

#[test]
fn a_column_appended_in_an_unproven_form_is_named() {
    let installed = installed();
    installed.with_table(FRESH_AGENT, |table| async move {
        table.drop_columns(&["memoryStrength"]).await.unwrap();
        table
            .add_columns(
                NewColumnTransform::SqlExpressions(vec![("memoryStrength".into(), "1".into())]),
                None,
            )
            .await
            .unwrap();
    });
    let (exit, envelope, _) = verify(&[&"--root", &installed.target]);
    assert_eq!(exit, 1);
    let found = store(&envelope, ALPHA);
    assert_eq!(found["status"], "schema-mismatch", "{found}");
    let column = find(&found["columns"]["mismatched"], "column", "memoryStrength");
    assert_eq!(column["problem"], "type");
}

/// A table that lacks columns the current plugin appends is refused, and the report names the
/// way out. A lost column that no plugin version appends has none.
#[test]
fn missing_columns_that_the_current_plugin_appends_name_the_way_out() {
    for (column, remedy) in [
        ("validFrom", json!("open-once-with-current-plugin")),
        ("category", Value::Null),
    ] {
        let installed = installed();
        installed.with_table(FRESH_AGENT, |table| async move {
            table.drop_columns(&[column]).await.unwrap();
        });
        let (exit, envelope, _) = verify(&[&"--root", &installed.target]);
        assert_eq!(exit, 1);
        let found = store(&envelope, ALPHA);
        assert_eq!(found["status"], "schema-mismatch", "{found}");
        assert_eq!(found["remedy"], remedy, "{column}: {found}");
        let human = envelope["human"].as_str().unwrap();
        assert_eq!(
            human.contains("once for writing with the current plugin"),
            !remedy.is_null(),
            "{column}: {human}"
        );
    }
}

#[test]
fn a_damaged_store_is_named_and_the_others_are_still_reported() {
    let installed = installed();
    let data = installed
        .target
        .join(FRESH_AGENT)
        .join("memories.lance/data");
    for entry in fs::read_dir(data).unwrap().map(Result::unwrap) {
        let length = entry.metadata().unwrap().len();
        fs::write(
            entry.path(),
            vec![0xff; usize::try_from(length).unwrap() / 2],
        )
        .unwrap();
    }
    let (exit, envelope, _) = verify(&[&"--root", &installed.target]);
    assert_eq!((exit, &envelope["value"]["verdict"]), (1, &json!("failed")));
    assert_eq!(store(&envelope, ALPHA)["status"], "corrupt");
    assert!(store(&envelope, ALPHA).get("rows").is_none());
    assert_eq!(store(&envelope, BETA)["status"], "ok");
}

#[test]
fn unusable_inputs_are_refused_by_reason() {
    let installed = installed();
    let missing = installed.root.join("nowhere");
    let (exit, envelope, _) = verify(&[&"--root", &missing]);
    assert_eq!(
        (exit, &envelope["ok"], &envelope["reason"]),
        (1, &json!(false), &json!("store-root-missing"))
    );
    assert!(!missing.exists(), "a check never creates a directory");

    for (report, reason) in [
        (json!({"mode":"dry-run", "stores":[]}), "report-not-applied"),
        (json!({"mode":"apply"}), "report-without-stores"),
        (json!([1]), "report-unreadable"),
    ] {
        let report = installed.write_report(&report);
        let (exit, envelope, _) = verify(&[&"--root", &installed.target, &"--report", &report]);
        assert_eq!((exit, &envelope["reason"]), (2, &json!(reason)));
    }

    let empty = installed.root.join("empty");
    fs::create_dir(&empty).unwrap();
    let (exit, envelope, _) = verify(&[&"--root", &empty]);
    assert_eq!(exit, 1);
    assert_eq!(envelope["value"]["problems"][0]["status"], "no-store-found");
}

/// The origin columns the engine gave its own table are no plugin columns: recall reads the table.
#[test]
fn the_engines_own_origin_columns_are_told_from_a_plugins() {
    let scratch = tempfile::tempdir().unwrap();
    let base = scratch.path().canonicalize().unwrap().join("db");
    let identity = serde_json::from_value(json!({
        "provider":"local-transformers", "model":"fixture-space", "revision":"1",
        "dimension":4, "normalization":"l2", "prefixScheme":"[]", "instruction":"",
        "dtype":"float32", "tokenCap":null, "pooling":"mean", "artifacts":[]
    }))
    .unwrap();
    drop(plur1bus_engine::store::Store::create_own(&base.join("agent"), &identity, 4).unwrap());
    let (exit, envelope, stdout) = verify(&[&"--root", &base]);
    assert_eq!(exit, 0, "{stdout}");
    let found = store(&envelope, "agent:agent");
    assert_eq!(found["status"], "ok", "{found}");
    assert_eq!(found["columns"]["known"], 72);
    assert_eq!(found["columns"]["plugin"], json!([]));
    let own = json!(["sessionKey", "sensitivity", "sensitivitySource"]);
    assert_eq!(found["columns"]["own"], own);
    let human = envelope["human"].as_str().unwrap();
    assert!(!human.contains("native recall refuses"), "{human}");
    assert!(human.contains("origin of new cards recorded"), "{human}");
}
