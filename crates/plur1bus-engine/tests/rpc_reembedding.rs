//! RE-D166: re-embedding plan/apply/resume/status/validate over the authenticated Core
//! maintenance grant in the engine process, with the library's single-batch calls.
// Process fixtures panic on a failed setup or RPC answer so a test cannot pass vacuously.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[allow(
    dead_code,
    reason = "This integration test uses only part of the shared engine process fixture."
)]
mod rpc_process_support;

use rpc_process_support::{assert_unauthorized, home, process_test, EngineProcess, RawConnection};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const INSTANCE: &str = "00000000-0000-4000-8000-000000000166";
/// Private process hook: while `<dir>/hold` exists, the flat target provider waits in its
/// passage batch (it writes `<dir>/held`), until the file is removed or the call is cancelled.
const HOLD: &str = "PLUR1BUS_TEST_REEMBEDDING_HOLD";
const BATCH: u64 = 8;
const WAIT: Duration = Duration::from_secs(20);

struct Fixture {
    home: tempfile::TempDir,
    hold: PathBuf,
}

impl Fixture {
    fn home(&self) -> &Path {
        self.home.path()
    }
    fn start(&self) -> EngineProcess {
        EngineProcess::start_with_seam_env(self.home(), "flat-embedder", &[(HOLD, &self.hold)])
    }
    fn hold(&self) {
        fs::write(self.hold.join("hold"), b"").unwrap();
    }
    fn release(&self) {
        fs::remove_file(self.hold.join("hold")).unwrap();
    }
    fn wait_held(&self) {
        let deadline = Instant::now() + WAIT;
        while !self.hold.join("held").exists() {
            assert!(
                Instant::now() < deadline,
                "the apply never reached its hook"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fn generation(&self, migration: &str) -> PathBuf {
        self.home()
            .join("state/lancedb/generations")
            .join(format!("generation-{migration}"))
    }
}

fn private_dir(path: &Path) {
    fs::create_dir_all(path).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }
}

fn copy_tree(from: &Path, to: &Path) {
    private_dir(to);
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).unwrap();
        }
    }
}

/// The committed store-v1 fixture as agent a1's active table, as the parity lane copies it.
fn fixture() -> Fixture {
    let home = home();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/store-v1");
    let base = home.path().join("state/lancedb");
    private_dir(&home.path().join("state"));
    private_dir(&base);
    for name in ["memories.lance", "_embedding_identity.lance"] {
        copy_tree(&source.join(name), &base.join("a1").join(name));
    }
    fs::copy(source.join("_schema.json"), base.join("_schema.json")).unwrap();
    let hold = home.path().join("hook");
    private_dir(&hold);
    Fixture { home, hold }
}

fn write_config(fixture: &Fixture, config: &Value) {
    let path = fixture.home().join("config.json");
    fs::write(path, serde_json::to_vec(config).unwrap()).unwrap();
}

fn publish_core(home: &Path) {
    let pid_file = home.join("run/core.pid");
    fs::write(&pid_file, format!("{} {INSTANCE}\n", std::process::id())).unwrap();
    plur1bus_engine::store::paths::secure_file(&pid_file).unwrap();
}

fn connect(engine: &EngineProcess) -> RawConnection {
    let mut peer = RawConnection::connect(engine.address());
    peer.set_read_timeout(WAIT);
    let hello = peer.call(
        1,
        "engine.auth",
        json!({"token":engine.token(),"clientId":"core-fixture"}),
    );
    assert_eq!(hello["result"]["pid"], engine.pid());
    peer
}

/// The answer to `id`, skipping engine notifications on the same socket.
fn reply(peer: &mut RawConnection, id: u64) -> Value {
    loop {
        let response = peer.response().unwrap().expect("RPC response before EOF");
        if response.get("id") == Some(&json!(id)) {
            return response;
        }
        assert!(response.get("method").is_some(), "{response}");
    }
}

fn send(peer: &mut RawConnection, id: u64, method: &str, params: Value) {
    let mut request = json!({"jsonrpc":"2.0","id":id,"method":method});
    request["params"] = params;
    peer.send(request);
}

fn call(peer: &mut RawConnection, id: u64, method: &str, params: Value) -> Value {
    send(peer, id, method, params);
    reply(peer, id)
}

fn ok(mut response: Value) -> Value {
    assert!(response.get("error").is_none(), "{response}");
    response["result"].take()
}

fn reason(response: &Value) -> &str {
    assert!(response.get("result").is_none(), "{response}");
    response["error"]["data"]["reason"].as_str().unwrap()
}

fn plan_params(migration: &str) -> Value {
    json!({"request":{"id":migration,"target":{"fingerprint":{
        "provider":"openai","model":"synthetic-target","dimensions":8
    }}}})
}

fn token_params(migration: &str, token: &str) -> Value {
    json!({"request":{"id":migration,"token":token}})
}

fn completed(record: &Value) -> u64 {
    record["cursor"]["completedRows"].as_u64().unwrap()
}

/// Plan and run the first durable batch; returns (token, total source rows).
fn plan_and_first_batch(peer: &mut RawConnection, migration: &str) -> (String, u64) {
    let planned = ok(call(
        peer,
        10,
        "engine.admin.reembedding.plan",
        plan_params(migration),
    ));
    let token = planned["confirmation"]["token"]
        .as_str()
        .unwrap()
        .to_owned();
    let rows: u64 = planned["plan"]["source"]["tables"]
        .as_array()
        .unwrap()
        .iter()
        .map(|table| table["rowCount"].as_u64().unwrap())
        .sum();
    assert!(
        rows > BATCH,
        "the fixture needs at least two batches: {rows}"
    );
    let applied = ok(call(
        peer,
        11,
        "engine.admin.reembedding.apply",
        token_params(migration, &token),
    ));
    assert_eq!(applied["state"], "running", "{applied}");
    assert_eq!(completed(&applied), BATCH, "{applied}");
    (token, rows)
}

/// Explicit resumes, one durable batch each, until the copy reaches validating.
fn resume_to_validating(peer: &mut RawConnection, migration: &str, token: &str, rows: u64) -> u64 {
    let mut calls = 0;
    for id in 100..120 {
        let record = ok(call(
            peer,
            id,
            "engine.admin.reembedding.resume",
            token_params(migration, token),
        ));
        calls += 1;
        if record["state"] == "validating" {
            assert_eq!(completed(&record), rows, "{record}");
            return calls;
        }
        assert_eq!(record["state"], "running", "{record}");
    }
    panic!("resume did not reach validating");
}

fn status(peer: &mut RawConnection, id: u64, migration: &str) -> Value {
    ok(call(
        peer,
        id,
        "engine.admin.reembedding.status",
        json!({"id":migration}),
    ))
}

fn validate(peer: &mut RawConnection, id: u64, migration: &str) -> Value {
    call(
        peer,
        id,
        "engine.admin.reembedding.validate",
        json!({"request":{"id":migration}}),
    )
}

fn assert_copied(fixture: &Fixture, migration: &str) {
    let manifest: Value = serde_json::from_slice(
        &fs::read(fixture.generation(migration).join("generation.json")).unwrap(),
    )
    .unwrap();
    let tables = manifest["tables"].as_object().unwrap();
    assert!(!tables.is_empty());
    for (table, declaration) in tables {
        assert_eq!(
            declaration["writtenRows"], declaration["sourceRows"],
            "{table}: {manifest}"
        );
    }
    assert_eq!(manifest["dimensions"], 8);
}

#[test]
fn reembedding_is_served_only_over_the_core_grant_and_every_call_is_audited() {
    let _serial = process_test();
    let fixture = fixture();
    let mut engine = fixture.start();
    let audit = fixture.home().join("state/engine-maintenance.jsonl");
    let mut peer = connect(&engine);
    let migration = "rx-served";

    // No live Core peer: refused before any work, nothing audited or planned.
    let refused = call(
        &mut peer,
        2,
        "engine.admin.reembedding.plan",
        plan_params(migration),
    );
    assert_unauthorized(&refused);
    assert_eq!(refused["error"]["data"]["reason"], "core-link-required");
    for (id, method, params) in [
        (
            30,
            "engine.admin.reembedding.apply",
            token_params(migration, "x"),
        ),
        (
            31,
            "engine.admin.reembedding.resume",
            token_params(migration, "x"),
        ),
        (
            32,
            "engine.admin.reembedding.status",
            json!({"id":migration}),
        ),
        (
            33,
            "engine.admin.reembedding.validate",
            json!({"request":{"id":migration}}),
        ),
        (
            34,
            "engine.admin.reembedding.switch",
            token_params(migration, "x"),
        ),
        (
            35,
            "engine.admin.reembedding.rollback",
            json!({"request":{"id":migration,"newId":"reverse"}}),
        ),
    ] {
        let response = call(&mut peer, id, method, params);
        assert_unauthorized(&response);
        assert_eq!(response["error"]["data"]["reason"], "core-link-required");
    }
    assert!(!audit.exists());
    assert!(!fixture.home().join("state/lancedb/generations").exists());

    publish_core(fixture.home());
    let planned = ok(call(
        &mut peer,
        3,
        "engine.admin.reembedding.plan",
        plan_params(migration),
    ));
    let token = planned["confirmation"]["token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(token.starts_with("reemb_v1_"));
    assert_eq!(planned["planDigest"], planned["record"]["planDigest"]);
    assert_eq!(planned["record"]["state"], "planned");
    assert_eq!(planned["plan"]["target"]["probeStatus"], "passed");
    assert_eq!(
        planned["confirmation"]["persisted"],
        planned["record"]["confirmation"]
    );
    // The durable record and its status carry only the proof hash.
    assert!(!planned["record"].to_string().contains(&token));
    let rows: u64 = planned["plan"]["source"]["tables"]
        .as_array()
        .unwrap()
        .iter()
        .map(|table| table["rowCount"].as_u64().unwrap())
        .sum();
    assert!(rows > BATCH);
    let planned_status = status(&mut peer, 4, migration);
    assert_eq!(planned_status["state"], "planned");
    assert!(!planned_status.to_string().contains(&token));
    assert_eq!(status(&mut peer, 5, "missing"), Value::Null);

    // The library's confirmation check: a different proof is refused and changes nothing.
    let mut wrong = token.clone();
    let last = wrong.pop().unwrap();
    wrong.push(if last == 'A' { 'B' } else { 'A' });
    let refused_apply = call(
        &mut peer,
        6,
        "engine.admin.reembedding.apply",
        token_params(migration, &wrong),
    );
    assert_eq!(reason(&refused_apply), "invalid-input");
    assert_eq!(status(&mut peer, 7, migration)["state"], "planned");
    // Validation needs a complete copy.
    assert_eq!(reason(&validate(&mut peer, 8, migration)), "invalid-input");

    let applied = ok(call(
        &mut peer,
        11,
        "engine.admin.reembedding.apply",
        token_params(migration, &token),
    ));
    assert_eq!(applied["state"], "running");
    assert_eq!(completed(&applied), BATCH);
    let resumes = resume_to_validating(&mut peer, migration, &token, rows);
    let validated = ok(validate(&mut peer, 12, migration));
    assert_eq!(validated["state"], "ready_to_switch", "{validated}");
    assert_eq!(validated["receipts"]["validation"]["semanticRecall"], true);
    assert_copied(&fixture, migration);

    let wrong_switch = call(
        &mut peer,
        13,
        "engine.admin.reembedding.switch",
        token_params(migration, &wrong),
    );
    assert_eq!(reason(&wrong_switch), "invalid-input");
    let selection = ok(call(
        &mut peer,
        14,
        "engine.admin.reembedding.switch",
        token_params(migration, &token),
    ));
    assert_eq!(selection["generation"], validated["target"]["generation"]);
    assert_eq!(
        selection["fingerprintId"],
        validated["target"]["fingerprintId"]
    );
    let premature_rollback = call(
        &mut peer,
        16,
        "engine.admin.reembedding.rollback",
        json!({"request":{"id": migration, "newId":"reverse"}}),
    );
    assert_eq!(reason(&premature_rollback), "invalid-input");
    assert_eq!(status(&mut peer, 15, migration)["state"], "ready_to_switch");

    let entries: Vec<Value> = fs::read_to_string(&audit)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let text = fs::read_to_string(&audit).unwrap();
    assert!(!text.contains(&token) && !text.contains(&wrong));
    // plan, four status, refused apply, refused validate, apply, resumes, validate, status.
    assert_eq!(entries.len() as u64, 12 + resumes, "{text}");
    let methods: Vec<&str> = entries
        .iter()
        .map(|entry| entry["method"].as_str().unwrap())
        .collect();
    assert_eq!(methods[0], "engine.admin.reembedding.plan");
    assert_eq!(methods[3], "engine.admin.reembedding.apply");
    assert_eq!(methods[5], "engine.admin.reembedding.validate");
    assert_eq!(
        methods
            .iter()
            .filter(|m| **m == "engine.admin.reembedding.resume")
            .count() as u64,
        resumes
    );
    for entry in &entries {
        assert_eq!(entry["kind"], "engine-maintenance");
        assert_eq!(entry["actor"], "core-maintenance");
        assert!(entry["coreLink"].as_str().unwrap().starts_with(INSTANCE));
        assert!(
            entry["target"] == json!({"id":migration})
                || entry["target"] == json!({"id":"missing"}),
            "{entry}"
        );
        assert!(entry.get("principal").is_none());
    }
    drop(peer);
    engine.close_stdin();
    assert!(engine.wait_for_exit().success(), "{}", engine.diagnostics());
    // Exercise the real backend after the host selects the previously validated generation.
    let mut config = plur1bus_config::read(&fixture.home().join("config.json")).unwrap();
    config["engine"]["embedding"] = json!({
        "provider": "openai",
        "model": "synthetic-target",
        "dimensions": 8,
        "apiKeyEnv": "RY_FIXTURE_EMBEDDING_KEY"
    });
    config["memory"]["embedding"]["privacyAck"] = json!({
        "provider": "openai", "by": "fixture-owner", "acknowledgedAt": "2026-10-18T09:00:00Z"
    });
    config["engine"]["reembedding"] = json!({
        "activeGeneration": selection["generation"],
        "fingerprintId": selection["fingerprintId"],
        "dimensions": 8
    });
    write_config(&fixture, &config);
    let mut activated = fixture.start();
    publish_core(fixture.home());
    let mut peer = connect(&activated);
    let reverse = ok(call(
        &mut peer,
        2,
        "engine.admin.reembedding.rollback",
        json!({"request":{"id":migration,"newId":"reverse"}}),
    ));
    assert_eq!(reverse["id"], "reverse");
    assert_eq!(reverse["reverseOf"], migration);
    assert_eq!(reverse["sourceGeneration"], selection["generation"]);
    assert_eq!(
        reverse["target"]["fingerprint"],
        validated["source"]["fingerprint"]
    );
    assert!(reverse["targetGeneration"]
        .as_str()
        .unwrap()
        .starts_with("rollback-"));
    drop(peer);
    activated.close_stdin();
    assert!(
        activated.wait_for_exit().success(),
        "{}",
        activated.diagnostics()
    );
}

#[test]
fn a_held_apply_refuses_a_second_and_leaves_status_and_recall_running() {
    let _serial = process_test();
    let fixture = fixture();
    let mut engine = fixture.start();
    publish_core(fixture.home());
    let mut peer = connect(&engine);
    let migration = "rx-held";
    let (token, _) = plan_and_first_batch(&mut peer, migration);

    fixture.hold();
    send(
        &mut peer,
        20,
        "engine.admin.reembedding.resume",
        token_params(migration, &token),
    );
    fixture.wait_held();

    // At most one apply/resume per engine: the library's typed busy refusal.
    let mut other = connect(&engine);
    for (id, method) in [
        (2, "engine.admin.reembedding.resume"),
        (3, "engine.admin.reembedding.apply"),
    ] {
        let busy = call(&mut other, id, method, token_params(migration, &token));
        assert_eq!(reason(&busy), "lock-busy", "{busy}");
    }
    // Status reads the record while the batch runs.
    let running = status(&mut other, 4, migration);
    assert_eq!(running["state"], "running");
    assert_eq!(completed(&running), BATCH);

    // Recall of an agent runs against the active generation meanwhile. (Capture needs the
    // Core's workspace callbacks; the in-process test covers it: rpc/maintenance_tests.rs.)
    let mut data = connect(&engine);
    ok(call(&mut data, 2, "engine.open", json!({"agentId":"a1"})));
    let principal = json!({"agentId":"a1","workspace":format!("workspace:v1:{}", "b".repeat(64)),
        "channel":"telegram","accountId":"fixture","chat":{"id":"rx-held","kind":"direct"},"trust":"inferred"});
    let recalled = ok(call(
        &mut data,
        3,
        "engine.recall",
        json!({"query":{"query":"archive test project labels","principal":principal,
            "agent":{"origin":"user","background":false}}}),
    ));
    assert!(recalled["blocks"].is_array(), "{recalled}");

    fixture.release();
    let resumed = ok(reply(&mut peer, 20));
    assert!(
        resumed["state"] == "running" || resumed["state"] == "validating",
        "{resumed}"
    );
    assert!(completed(&resumed) > BATCH, "{resumed}");
    drop((peer, other, data));
    engine.close_stdin();
    assert!(engine.wait_for_exit().success(), "{}", engine.diagnostics());
}

#[test]
fn close_cancels_a_held_apply_within_its_budget_and_resume_continues_after_restart() {
    let _serial = process_test();
    let fixture = fixture();
    let mut engine = fixture.start();
    publish_core(fixture.home());
    let mut peer = connect(&engine);
    let migration = "rx-close";
    let (token, rows) = plan_and_first_batch(&mut peer, migration);

    fixture.hold();
    send(
        &mut peer,
        20,
        "engine.admin.reembedding.resume",
        token_params(migration, &token),
    );
    fixture.wait_held();
    let mut control = connect(&engine);
    send(&mut control, 2, "engine.shutdown", json!({"budgetMs":2000}));
    assert!(engine.wait_for_exit().success(), "{}", engine.diagnostics());
    // The hook saw the revoked grant: close ended the batch, not the end of the process.
    assert!(fixture.hold.join("cancelled").exists());
    // The held call ends without a result: cancelled or cut off with its connection.
    if let Ok(Some(response)) = peer.response() {
        assert!(response.get("result").is_none(), "{response}");
    }
    drop((peer, control));

    fixture.release();
    let mut engine = fixture.start();
    let mut peer = connect(&engine);
    // No step ran after close: the durable cursor is the first batch's.
    let record = status(&mut peer, 2, migration);
    assert_eq!(record["state"], "running", "{record}");
    assert_eq!(completed(&record), BATCH);
    resume_to_validating(&mut peer, migration, &token, rows);
    assert_eq!(
        ok(validate(&mut peer, 3, migration))["state"],
        "ready_to_switch"
    );
    assert_copied(&fixture, migration);
    drop(peer);
    engine.close_stdin();
    assert!(engine.wait_for_exit().success(), "{}", engine.diagnostics());
}

#[test]
fn sigkill_inside_an_apply_batch_resumes_to_a_consistent_validated_generation() {
    let _serial = process_test();
    let fixture = fixture();
    let mut engine = fixture.start();
    publish_core(fixture.home());
    let mut peer = connect(&engine);
    let migration = "rx-kill";
    let (token, rows) = plan_and_first_batch(&mut peer, migration);

    fixture.hold();
    send(
        &mut peer,
        20,
        "engine.admin.reembedding.resume",
        token_params(migration, &token),
    );
    fixture.wait_held();
    engine.kill_and_wait();
    drop(peer);

    fixture.release();
    let mut engine = fixture.start();
    let mut peer = connect(&engine);
    let record = status(&mut peer, 2, migration);
    assert_eq!(record["state"], "running", "{record}");
    assert_eq!(completed(&record), BATCH);
    resume_to_validating(&mut peer, migration, &token, rows);
    let validated = ok(validate(&mut peer, 3, migration));
    assert_eq!(validated["state"], "ready_to_switch");
    assert_eq!(completed(&validated), rows);
    assert_copied(&fixture, migration);
    drop(peer);
    engine.close_stdin();
    assert!(engine.wait_for_exit().success(), "{}", engine.diagnostics());
}

/// The fixture entry for one fixed text, and the wire answer must carry exactly it.
fn assert_fixed_text(response: &Value, text: &str) {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/ops/reembedding-wire-errors.json")).unwrap();
    let entry = fixture["errors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["text"] == text)
        .unwrap_or_else(|| panic!("{text} is not in the fixture"));
    assert!(response.get("result").is_none(), "{response}");
    assert_eq!(response["error"]["message"], text, "{response}");
    assert_eq!(
        response["error"]["data"]["error"], entry["error"],
        "{response}"
    );
    assert_eq!(
        response["error"]["data"]["reason"], entry["reason"],
        "{response}"
    );
}

#[test]
fn wire_errors_carry_the_fixed_pin_texts_the_core_driver_classifies() {
    let _serial = process_test();
    let fixture = fixture();
    let mut engine = fixture.start();
    publish_core(fixture.home());
    let mut peer = connect(&engine);
    let migration = "rx-wire";
    let planned = ok(call(
        &mut peer,
        2,
        "engine.admin.reembedding.plan",
        plan_params(migration),
    ));
    let token = planned["confirmation"]["token"]
        .as_str()
        .unwrap()
        .to_owned();

    // (An unchanged fingerprint is covered in rpc/maintenance_tests.rs: the process's active
    // fingerprint carries fields the closed wire schema of the request does not accept.)
    // Another plan while this one lives: migration-active (driver.ts:187).
    let other = call(
        &mut peer,
        4,
        "engine.admin.reembedding.plan",
        plan_params("rx-other"),
    );
    assert_fixed_text(&other, "another reembedding migration is active");
    // A proof that is not this plan's: final confirmation-invalid (driver.ts:115).
    let mut wrong = token.clone();
    let last = wrong.pop().unwrap();
    wrong.push(if last == 'A' { 'B' } else { 'A' });
    let refused = call(
        &mut peer,
        5,
        "engine.admin.reembedding.apply",
        token_params(migration, &wrong),
    );
    assert_fixed_text(&refused, "invalid or expired reembedding confirmation");

    let applied = ok(call(
        &mut peer,
        6,
        "engine.admin.reembedding.apply",
        token_params(migration, &token),
    ));
    assert_eq!(applied["state"], "running");
    drop(peer);
    engine.close_stdin();
    assert!(engine.wait_for_exit().success(), "{}", engine.diagnostics());
    // Another namespace is selected: final source drift (driver.ts:114).
    let mut config = plur1bus_config::read(&fixture.home().join("config.json")).unwrap();
    config["engine"]["namespaces"] = json!({"activeWriteNamespace":"another"});
    write_config(&fixture, &config);
    let mut engine = fixture.start();
    publish_core(fixture.home());
    let mut peer = connect(&engine);
    let drift = call(
        &mut peer,
        7,
        "engine.admin.reembedding.resume",
        token_params(migration, &token),
    );
    assert_fixed_text(&drift, "reembedding source config revision drift");
    drop(peer);
    engine.close_stdin();
    assert!(engine.wait_for_exit().success(), "{}", engine.diagnostics());
}

#[test]
fn a_closed_core_connection_revokes_the_grant_of_a_held_apply_in_a_running_engine() {
    let _serial = process_test();
    let fixture = fixture();
    let mut engine = fixture.start();
    publish_core(fixture.home());
    let mut peer = connect(&engine);
    let migration = "rx-disconnect";
    let (token, rows) = plan_and_first_batch(&mut peer, migration);

    fixture.hold();
    send(
        &mut peer,
        20,
        "engine.admin.reembedding.resume",
        token_params(migration, &token),
    );
    fixture.wait_held();
    // The Core link goes away; the engine keeps running.
    drop(peer);
    let deadline = Instant::now() + WAIT;
    while !fixture.hold.join("cancelled").exists() {
        assert!(
            Instant::now() < deadline,
            "the revoked grant never reached the batch"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    fixture.release();
    let mut other = connect(&engine);
    // validate needs the coordinator but changes nothing in `running`: once it no longer
    // answers lock-busy, the cancelled batch has ended.
    let mut id = 40;
    loop {
        let answer = validate(&mut other, id, migration);
        if reason(&answer) != "lock-busy" {
            assert_eq!(reason(&answer), "invalid-input", "{answer}");
            break;
        }
        assert!(Instant::now() < deadline, "the cancelled batch never ended");
        std::thread::sleep(Duration::from_millis(5));
        id += 1;
    }
    // Nothing after the revocation: the cursor is still the first batch's.
    let record = status(&mut other, 2, migration);
    assert_eq!(record["state"], "running", "{record}");
    assert_eq!(completed(&record), BATCH);
    // A new link's grant continues the migration.
    resume_to_validating(&mut other, migration, &token, rows);
    assert_eq!(
        ok(validate(&mut other, 3, migration))["state"],
        "ready_to_switch"
    );
    assert_copied(&fixture, migration);
    drop(other);
    engine.close_stdin();
    assert!(engine.wait_for_exit().success(), "{}", engine.diagnostics());
}

/// Ü78, Ü117: the process is killed behind every durable step of a migration, and of the start that
/// brings another generation into use. Another process always finds one side whole.
mod steps {
    use super::*;
    use plur1bus_engine::store::{OpenMode, RowFilter, Store};
    use std::{collections::BTreeMap, sync::mpsc};

    const MIGRATION: &str = "rx-steps";

    impl Fixture {
        /// Agent a1's table as another process sees it, in the new generation or in the old store.
        fn store(&self, new: bool) -> Store {
            let root = if new {
                self.generation(MIGRATION)
            } else {
                self.home().join("state/lancedb")
            };
            Store::open(&root.join("a1"), OpenMode::ReadWrite, None).unwrap()
        }
        /// The cards that a recall could find, with their texts.
        fn cards(&self, new: bool) -> BTreeMap<String, String> {
            let rows = self.store(new).scan(&RowFilter::default(), 1000).unwrap();
            let count = rows.len();
            let ids: BTreeMap<_, _> = rows.iter().map(|row| (row.id.clone(), ())).collect();
            assert_eq!(ids.len(), count, "a card is there twice");
            rows.into_iter()
                .filter(|row| row.status != "deleted")
                .map(|row| (row.id, row.text))
                .collect()
        }
        /// One card is captured and another one forgotten.
        fn change(&self, new: bool, number: usize) {
            let store = self.store(new);
            let mut rows = store.scan(&RowFilter::default(), 1000).unwrap();
            rows.retain(|row| row.status != "deleted");
            rows.sort_by(|a, b| a.id.cmp(&b.id));
            let mut captured = rows[0].clone();
            captured.id = format!("40000000-0000-4000-8000-{number:012}");
            captured.text = format!("Card {number} came meanwhile.");
            let mut forgotten = rows.swap_remove(1);
            forgotten.status = "deleted".into();
            store.upsert(&[captured, forgotten]).unwrap();
        }
        fn hold_step(&self, step: &str) {
            fs::write(self.hold.join(format!("hold-{step}")), b"").unwrap();
        }
        fn is_held(&self, step: &str) -> bool {
            self.hold.join(format!("held-{step}")).exists()
        }
        fn wait_step(&self, step: &str) {
            let deadline = Instant::now() + WAIT;
            while !self.is_held(step) {
                assert!(Instant::now() < deadline, "never came to {step}");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        fn release_step(&self, step: &str) {
            fs::remove_file(self.hold.join(format!("hold-{step}"))).unwrap();
            let _ = fs::remove_file(self.hold.join(format!("held-{step}")));
        }
        fn note(&self) -> String {
            let path = "state/lancedb/control/active-generation.json";
            let note = fs::read(self.home().join(path)).unwrap();
            let note: Value = serde_json::from_slice(&note).unwrap();
            note["generation"].as_str().unwrap().to_owned()
        }
        /// The same store and configuration in another home.
        fn copy(&self) -> Self {
            let home = home();
            copy_tree(&self.home().join("state"), &home.path().join("state"));
            fs::copy(
                self.home().join("config.json"),
                home.path().join("config.json"),
            )
            .unwrap();
            let hold = home.path().join("hook");
            private_dir(&hold);
            Self { home, hold }
        }
    }

    /// Go on as the Core does, one call after the other, until the switch was answered or the process
    /// stops at `held`.
    fn go_on(fixture: &Fixture, peer: RawConnection, token: &str, held: Option<&str>) -> Value {
        let (done, answers) = mpsc::channel();
        let token = token.to_owned();
        std::thread::spawn(move || {
            let mut peer = peer;
            for id in 200.. {
                let request = json!({"jsonrpc":"2.0","id":id,
                    "method":"engine.admin.reembedding.status","params":{"id":MIGRATION}});
                peer.send(request);
                let Some(record) = answer(&mut peer, id) else {
                    return;
                };
                let method = match record["result"]["state"].as_str() {
                    Some("running") => "resume",
                    Some("validating") => "validate",
                    Some("ready_to_switch") => "switch",
                    other => panic!("{other:?}: {record}"),
                };
                let params = if method == "validate" {
                    json!({"request":{"id":MIGRATION}})
                } else {
                    token_params(MIGRATION, &token)
                };
                let id = id + 1000;
                peer.send(json!({"jsonrpc":"2.0","id":id,
                    "method":format!("engine.admin.reembedding.{method}"),"params":params}));
                let Some(answer) = answer(&mut peer, id) else {
                    return;
                };
                assert!(answer.get("error").is_none(), "{method}: {answer}");
                if method == "switch" {
                    let _ = done.send(answer["result"].clone());
                    return;
                }
            }
        });
        let deadline = Instant::now() + 3 * WAIT;
        loop {
            if held.is_some_and(|step| fixture.is_held(step)) {
                return Value::Null;
            }
            match answers.recv_timeout(Duration::from_millis(10)) {
                Ok(selection) => {
                    assert_eq!(held, None, "the switch was answered before the step");
                    return selection;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => assert!(Instant::now() < deadline),
                Err(error) => panic!("{held:?}: {error}"),
            }
        }
    }
    /// The answer, or nothing once the process is gone.
    fn answer(peer: &mut RawConnection, id: u64) -> Option<Value> {
        loop {
            let response = peer.response().ok()??;
            if response.get("id") == Some(&json!(id)) {
                return Some(response);
            }
        }
    }

    #[test]
    fn sigkill_behind_any_step_of_a_migration_leaves_the_store_whole_and_the_copy_goes_on() {
        let _serial = process_test();
        let origin = fixture();
        for step in [
            "embedded",
            "written",
            "carried",
            "followed",
            "declared",
            "validated",
            "switch",
        ] {
            let fixture = origin.copy();
            let mut engine = fixture.start();
            publish_core(fixture.home());
            let mut peer = connect(&engine);
            let (token, _) = plan_and_first_batch(&mut peer, MIGRATION);
            fixture.change(false, 1);
            fixture.hold_step(step);
            go_on(&fixture, peer, &token, Some(step));
            fixture.change(false, 2);
            let whole = fixture.cards(false);
            engine.kill_and_wait();
            // The old store is in use as if nothing had been.
            assert_eq!(fixture.cards(false), whole, "{step}");
            assert!(whole.contains_key("40000000-0000-4000-8000-000000000002"));
            fixture.release_step(step);
            let mut engine = fixture.start();
            publish_core(fixture.home());
            let selection = go_on(&fixture, connect(&engine), &token, None);
            assert_eq!(
                selection["generation"],
                format!("generation-{MIGRATION}"),
                "{step}"
            );
            assert_eq!(fixture.cards(false), whole, "{step}");
            assert_eq!(fixture.cards(true), whole, "{step}");
            engine.close_stdin();
            assert!(engine.wait_for_exit().success(), "{}", engine.diagnostics());
        }
    }

    fn select(fixture: &Fixture, config: &Value, selection: &Value) {
        let mut config = config.clone();
        if !selection.is_null() {
            config["engine"]["embedding"] = json!({"provider":"openai","model":"synthetic-target",
                "dimensions":8,"apiKeyEnv":"RY_FIXTURE_EMBEDDING_KEY"});
            config["memory"]["embedding"]["privacyAck"] = json!({"provider":"openai",
                "by":"fixture-owner","acknowledgedAt":"2026-10-18T09:00:00Z"});
            config["engine"]["reembedding"] = json!({"activeGeneration":selection["generation"],
                "fingerprintId":selection["fingerprintId"],"dimensions":8});
        }
        write_config(fixture, &config);
    }
    /// Start and use the store as the Core does.
    fn open(fixture: &Fixture) {
        let mut engine = fixture.start();
        publish_core(fixture.home());
        let mut peer = connect(&engine);
        let deadline = Instant::now() + WAIT;
        for id in 2.. {
            let opened = call(&mut peer, id, "engine.open", json!({"agentId":"a1"}));
            if opened.get("error").is_none() {
                break;
            }
            // Another generation is being brought into use. The Core asks again.
            assert_eq!(reason(&opened), "operation-unavailable", "{opened}");
            assert!(Instant::now() < deadline, "{}", engine.diagnostics());
        }
        drop(peer);
        engine.close_stdin();
        assert!(engine.wait_for_exit().success(), "{}", engine.diagnostics());
    }

    #[test]
    fn sigkill_while_another_generation_comes_into_use_leaves_one_side_whole_in_both_directions() {
        let _serial = process_test();
        let origin = fixture();
        let config = plur1bus_config::read(&origin.home().join("config.json")).unwrap();
        let mut engine = origin.start();
        publish_core(origin.home());
        let mut peer = connect(&engine);
        let (token, _) = plan_and_first_batch(&mut peer, MIGRATION);
        let selection = go_on(&origin, peer, &token, None);
        engine.close_stdin();
        assert!(engine.wait_for_exit().success(), "{}", engine.diagnostics());
        let (legacy, next) = (
            "legacy-active".to_owned(),
            selection["generation"].as_str().unwrap().to_owned(),
        );
        assert_eq!(origin.note(), legacy);
        for back in [false, true] {
            if back {
                select(&origin, &config, &selection);
                open(&origin);
                assert_eq!(origin.note(), next);
            }
            // What happens after the last look of the migration, or after the switch.
            origin.change(back, 3 + usize::from(back));
            let whole = origin.cards(back);
            for step in [
                "activate", "aligned", "embedded", "deleted", "noted", "recorded",
            ] {
                let fixture = origin.copy();
                let target = if back { &Value::Null } else { &selection };
                select(&fixture, &config, target);
                fixture.hold_step(step);
                let mut engine = fixture.start();
                publish_core(fixture.home());
                fixture.wait_step(step);
                // Nobody sees a store that is not whole yet.
                let mut peer = connect(&engine);
                let refused = call(&mut peer, 2, "engine.open", json!({"agentId":"a1"}));
                assert_eq!(reason(&refused), "operation-unavailable", "{step} {back}");
                engine.kill_and_wait();
                drop(peer);
                let turned = matches!(step, "noted" | "recorded");
                let (from, to) = if back {
                    (&next, &legacy)
                } else {
                    (&legacy, &next)
                };
                let used = if turned { to } else { from };
                assert_eq!(fixture.note(), *used, "{step} {back}");
                assert_eq!(fixture.cards(back != turned), whole, "{step} {back}");
                fixture.release_step(step);
                open(&fixture);
                assert_eq!(fixture.note(), *to, "{step} {back}");
                assert_eq!(fixture.cards(!back), whole, "{step} {back}");
                let records = "state/lancedb/control/reembedding-state.json";
                let records = fs::read(fixture.home().join(records)).unwrap();
                let records: Value = serde_json::from_slice(&records).unwrap();
                let state = if back { "rolled_back" } else { "completed" };
                assert_eq!(
                    records["migrations"][MIGRATION]["state"], state,
                    "{step} {back}"
                );
            }
        }
    }
}
