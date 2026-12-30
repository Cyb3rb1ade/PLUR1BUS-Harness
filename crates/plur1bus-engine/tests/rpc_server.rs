// Tests fail immediately with diagnostics on invalid fixtures, RPC responses or cleanup; these panics are test-only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod rpc_process_support;

use rpc_process_support::{
    assert_unauthorized, home, process_test, supervisor_token, EngineProcess, RawConnection, GRACE,
};
use serde_json::{json, Value};
use std::fs;
use std::io::ErrorKind;
use std::time::{Duration, Instant, UNIX_EPOCH};

const INSTANCE: &str = "00000000-0000-4000-8000-000000000081";

#[test]
fn token_rpc_requires_the_pinned_file_only_when_requested() {
    let _serial = process_test();
    let empty = tempfile::tempdir().unwrap();
    let run = |required: &str| {
        std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "token_rpc_counts_two_hundred_items_and_reserves_observations_for_core",
                "--nocapture",
            ])
            .env("PLUR1BUS_TOKENIZER_DIR", empty.path())
            .env("PLUR1BUS_TOKENIZER_FILES_REQUIRED", required)
            .output()
            .unwrap()
    };
    let optional = run("0");
    let log = String::from_utf8_lossy(&optional.stderr);
    assert!(optional.status.success(), "{log}");
    assert!(
        log.contains("200 token counts over the warm native RPC"),
        "{log}"
    );

    let required = run("1");
    let log = String::from_utf8_lossy(&required.stderr);
    assert!(
        !required.status.success(),
        "required RPC accepted a missing tokenizer"
    );
    assert!(
        log.contains("the native token RPC must use the verified o200k file in CI"),
        "{log}"
    );
}

#[test]
fn token_rpc_counts_two_hundred_items_and_reserves_observations_for_core() {
    let _serial = process_test();
    let home = home();
    let engine = EngineProcess::start(home.path(), Some(INSTANCE));
    let mut client = engine.connect();
    let started = Instant::now();
    let families = client.call("engine.tokens.families", json!({}));
    eprintln!(
        "First token family RPC in a fresh engine: {} us",
        started.elapsed().as_micros()
    );
    let families = families.unwrap();
    let family = families
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["family"] == "o200k")
        .unwrap();
    if std::env::var("PLUR1BUS_TOKENIZER_FILES_REQUIRED").as_deref() == Ok("1") {
        assert_eq!(
            family["artifactState"], "present",
            "the native token RPC must use the verified o200k file in CI"
        );
    }
    let expected = if family["artifactState"] == "present" {
        "exact"
    } else {
        "heuristic"
    };
    let items: Vec<_> = (0..200)
        .map(|id| json!({ "id": format!("item-{id}"), "text": "Hello world" }))
        .collect();
    let params = json!({ "family": "o200k", "items": items });
    client.call("engine.tokens.count", params.clone()).unwrap();
    let start = Instant::now();
    let result = client.call("engine.tokens.count", params).unwrap();
    eprintln!(
        "200 token counts over the warm native RPC: {:?}",
        start.elapsed()
    );
    assert_eq!(result["method"], expected);
    assert_eq!(result["items"].as_array().unwrap().len(), 200);
    assert_eq!(result["items"][199]["id"], "item-199");
    if expected == "exact" {
        assert_eq!(result["items"][0]["tokens"], 2);
    }
    assert!(client
        .call(
            "engine.tokens.count",
            json!({ "family": "o200k", "items": [
        { "id": "ambiguous", "text": "Hello", "messages": [] }
    ] })
        )
        .is_err());
    assert!(client
        .call("engine.tokens.observe", json!({ "observations": [] }))
        .is_err());
    let state = home.path().join("state/token-calibration.json");
    assert!(!state.exists());
    let mut core = core_peer(&engine, home.path());
    let response = core.call(
        2,
        "engine.tokens.observe",
        json!({"observations": [{
            "route":{"provider":"openai","platform":"first-party","wire":"responses","model":"gpt-4o"},
            "family":"o200k","estimated":{"tokens":10,"method":"heuristic","version":1},
            "reported":{"inputTotal":15,"cacheRead":5}
        }]}),
    );
    assert_eq!(
        response["result"],
        json!({"accepted":1,"missingInput":0}),
        "{response}"
    );
    let saved = fs::read_to_string(&state).unwrap();
    assert!(saved.contains("gpt-4o"));
    assert!(!saved.contains("Hello world"));
}

fn assert_process_status(status: &Value) {
    // The host store base is configured: recall, capture, journal, jobs and the schema marker
    // are composed (RE-D157), so the engine is ready; model warming degrades as at the pin.
    assert_eq!(status["ready"], true, "{status}");
    assert!(
        status["degraded"].is_null() || status["degraded"]["reason"] == "models-warming",
        "{status}"
    );
    assert_eq!(status["jobs"]["ledger"], "ok", "{status}");
    assert_eq!(status["storeSchema"]["expected"], "1", "{status}");
}

#[test]
fn auth_with_the_token_file_lists_the_engine_capabilities() {
    let _serial = process_test();
    let home = home();
    let mut engine = EngineProcess::start(home.path(), Some(INSTANCE));
    let token = engine.token();
    assert_eq!(token.len(), 64, "the token encodes 32 random bytes");
    assert!(token.bytes().all(|byte| byte.is_ascii_hexdigit()));
    let pid_file = fs::read_to_string(home.path().join("run/engine.pid")).unwrap();
    let fields: Vec<_> = pid_file.split_whitespace().collect();
    assert_eq!(fields.len(), 2);
    assert_eq!(fields[0].parse::<u32>().unwrap(), engine.pid());
    assert_eq!(fields[1], INSTANCE);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{FileTypeExt, PermissionsExt};
        assert_eq!(
            fs::canonicalize(engine.address()).unwrap(),
            fs::canonicalize(home.path().join("run/engine.sock")).unwrap()
        );
        assert!(fs::metadata(engine.address())
            .unwrap()
            .file_type()
            .is_socket());
        for (path, mode) in [
            ("run", 0o700),
            ("run/engine.token", 0o600),
            ("run/engine.pid", 0o600),
            ("run/engine.sock", 0o600),
        ] {
            assert_eq!(
                fs::metadata(home.path().join(path))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                mode,
                "{path}"
            );
        }
    }
    #[cfg(windows)]
    assert!(engine.address().starts_with(r"\\.\pipe\"));

    let mut client = engine.connect();
    let hello = client.hello();
    assert_eq!(hello["instanceId"], INSTANCE);
    assert_eq!(hello["pid"], engine.pid());
    assert_eq!(hello["rpc"], plur1bus_rpc::RPC_VERSION);
    assert!(hello["contract"]
        .as_str()
        .is_some_and(|version| !version.is_empty()));
    let expected = plur1bus_rpc::capabilities("engine", &[]);
    assert_eq!(hello["capabilities"]["methods"], expected["methods"]);
    assert_eq!(
        hello["capabilities"]["notifications"],
        expected["notifications"]
    );
    let methods = hello["capabilities"]["methods"].as_object().unwrap();
    assert!(methods.contains_key("engine.status"));
    assert!(methods.contains_key("engine.recall"));
    assert!(methods.contains_key("engine.capture"));
    assert!(methods.keys().all(|method| method.starts_with("engine.")));
    let contract = hello["contract"].clone();
    let status = client.call("engine.status", json!({})).unwrap();
    assert_process_status(&status);
    assert_eq!(status["contract"], contract);
    assert_eq!(
        client.call("engine.shutdown", json!({})).unwrap(),
        json!({})
    );
    assert!(engine.wait_for_exit().success(), "{}", engine.diagnostics());
}

#[test]
fn a_wrong_token_is_refused_before_any_method() {
    let _serial = process_test();
    let home = home();
    let mut engine = EngineProcess::start(home.path(), None);
    let token_before = engine.token();
    let mut wrong_token = token_before.clone();
    wrong_token.replace_range(
        0..1,
        if token_before.starts_with('0') {
            "1"
        } else {
            "0"
        },
    );
    let destination = home.path().join("unauthorized-snapshot");
    let mut raw = RawConnection::connect(engine.address());
    // Pipeline a privileged write behind failed authentication. Its invalid params must never be validated or used.
    raw.send_batch(&[
        json!({"jsonrpc":"2.0", "id":1, "method":"engine.auth", "params":{"token":wrong_token, "clientId":"wrong-token"}}),
        json!({"jsonrpc":"2.0", "id":2, "method":"engine.snapshot.create", "params":{"out":destination, "unexpected":"private-marker-do-not-echo"}}),
    ]);
    let refusal = raw.response().unwrap().expect("auth refusal");
    assert_eq!(refusal["id"], 1);
    assert_unauthorized(&refusal);
    assert!(!refusal.to_string().contains("private-marker-do-not-echo"));
    match raw.response() {
        Ok(None) => {}
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::ConnectionReset | ErrorKind::BrokenPipe | ErrorKind::UnexpectedEof
            ) => {}
        result => {
            panic!("a failed auth must close before dispatching the next request: {result:?}")
        }
    }
    assert!(!destination.exists());
    assert_eq!(engine.token(), token_before);
    assert!(!engine.diagnostics().contains("private-marker-do-not-echo"));
    assert!(!engine.diagnostics().contains(&token_before));
    let mut client = engine.connect();
    assert_eq!(
        client.call("engine.status", json!({})).unwrap()["agents"],
        0
    );
    client.call("engine.shutdown", json!({})).unwrap();
    assert!(engine.wait_for_exit().success());
}

#[test]
fn unauthenticated_methods_are_refused_before_parameter_validation() {
    let _serial = process_test();
    let home = home();
    let mut engine = EngineProcess::start(home.path(), None);
    for (index, method) in [
        "engine.capture",
        "engine.shutdown",
        "engine.adopt",
        "host.secret.get",
        "unknown.private.method",
    ]
    .into_iter()
    .enumerate()
    {
        let mut raw = RawConnection::connect(engine.address());
        let response = raw.call(
            index as u64 + 1,
            method,
            json!(["private-marker-do-not-echo"]),
        );
        assert_unauthorized(&response);
        assert!(!response.to_string().contains("private-marker-do-not-echo"));
        assert!(!response.to_string().contains("invalid params"));
    }
    assert!(!engine.diagnostics().contains("private-marker-do-not-echo"));
    let mut client = engine.connect();
    assert_eq!(
        client.call("engine.status", json!({})).unwrap()["agents"],
        0
    );
    client.call("engine.shutdown", json!({})).unwrap();
    assert!(engine.wait_for_exit().success());
}

#[test]
fn shutdown_closes_cleanly_and_removes_only_its_run_files() {
    let _serial = process_test();
    let home = home();
    let mut engine = EngineProcess::start(home.path(), None);
    let token = "a".repeat(64);
    supervisor_token(home.path(), &token);
    fs::write(home.path().join("run/keep.me"), "unrelated-run-file").unwrap();
    let mut client = engine.connect();
    assert_eq!(
        client
            .call("engine.shutdown", json!({"budgetMs":1000}))
            .unwrap(),
        json!({})
    );
    assert!(engine.wait_for_exit().success(), "{}", engine.diagnostics());
    engine.assert_run_files_removed();
    assert_eq!(
        fs::read_to_string(home.path().join("run/supervisor.token")).unwrap(),
        token
    );
    assert_eq!(
        fs::read_to_string(home.path().join("run/keep.me")).unwrap(),
        "unrelated-run-file"
    );
}

#[test]
fn a_second_engine_on_the_same_home_exits_3_without_removing_the_firsts_files() {
    let _serial = process_test();
    let home = home();
    let mut first = EngineProcess::start(home.path(), Some(INSTANCE));
    let token = fs::read(home.path().join("run/engine.token")).unwrap();
    let pid = fs::read(home.path().join("run/engine.pid")).unwrap();
    #[cfg(unix)]
    let inode = {
        use std::os::unix::fs::MetadataExt;
        fs::metadata(first.address()).unwrap().ino()
    };
    // The refused instance loads the new configuration but may not initialize its new base.
    assert!(home.path().join("state/lancedb/_schema.json").is_file());
    let config_path = home.path().join("config.json");
    let mut config: Value = serde_json::from_slice(&fs::read(&config_path).unwrap()).unwrap();
    let second_base = home.path().join("state/second-base");
    config["engine"]["baseDbPathOverride"] = json!(second_base);
    fs::write(config_path, serde_json::to_vec(&config).unwrap()).unwrap();
    let mut second = EngineProcess::spawn(home.path(), None);
    assert_eq!(
        second.wait_for_exit().code(),
        Some(3),
        "{}",
        second.diagnostics()
    );
    assert!(!second_base.exists());
    let refusals: Vec<Value> = second
        .stderr()
        .lines()
        .map(|line| {
            plur1bus_log_schema::validate_line(line).unwrap();
            serde_json::from_str(line).unwrap()
        })
        .collect();
    assert!(
        refusals
            .iter()
            .any(|record| record["event"] == "engine.process.lifecycle"
                && record["attrs"]["reason"] == "process-lock-held"),
        "{}",
        second.diagnostics()
    );
    assert_eq!(
        fs::read(home.path().join("run/engine.token")).unwrap(),
        token
    );
    assert_eq!(fs::read(home.path().join("run/engine.pid")).unwrap(), pid);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(fs::metadata(first.address()).unwrap().ino(), inode);
    }
    let mut client = first.connect();
    assert_eq!(client.hello()["instanceId"], INSTANCE);
    assert_process_status(&client.call("engine.status", json!({})).unwrap());
    client.call("engine.shutdown", json!({})).unwrap();
    assert!(first.wait_for_exit().success());
    first.assert_run_files_removed();
}

#[test]
fn a_live_engine_lock_is_not_stolen_after_the_nonce_hard_ceiling() {
    let _serial = process_test();
    let home = home();
    let mut first = EngineProcess::start(home.path(), Some(INSTANCE));
    let run = home.path().join("run");
    let nonce = run.join("engine.lock");
    let process_lock = run.join("engine.process.lock");
    let nonce_bytes = fs::read(&nonce).unwrap();
    let assert_process_lock_held = || {
        let contender = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&process_lock)
            .unwrap();
        assert!(matches!(
            contender.try_lock(),
            Err(fs::TryLockError::WouldBlock)
        ));
    };
    assert_process_lock_held();
    for path in [&nonce, &process_lock] {
        // Age metadata beyond the nonce protocol's hard ceiling without waiting or changing ownership bytes.
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(1)))
            .unwrap();
    }
    let mut second = EngineProcess::spawn(home.path(), None);
    assert_eq!(
        second.wait_for_exit().code(),
        Some(3),
        "{}",
        second.diagnostics()
    );
    assert_process_lock_held();
    assert_eq!(
        fs::read(&nonce).unwrap(),
        nonce_bytes,
        "the live owner's nonce changed"
    );
    let mut client = first.connect();
    assert_eq!(client.hello()["instanceId"], INSTANCE);
    assert_process_status(&client.call("engine.status", json!({})).unwrap());
    client.call("engine.shutdown", json!({})).unwrap();
    assert!(first.wait_for_exit().success());
    first.assert_run_files_removed();
}

#[cfg(unix)]
#[test]
fn startup_refusals_distinguish_a_live_owner_from_the_stamp_age_rule() {
    let _serial = process_test();
    let mut live = nonce_for_pid(std::process::id());
    live["privateMarker"] = json!("PRIVATE-STAMP-CONTENT");
    for (stamp, aged, reason) in [
        (serde_json::to_vec(&live).unwrap(), true, "stamp-owner-live"),
        (b"{PRIVATE-STAMP-CONTENT".to_vec(), false, "stamp-age-rule"),
    ] {
        let home = home();
        let run = home.path().join("run");
        plur1bus_engine::store::paths::secure_dir(&run).unwrap();
        let path = run.join("engine.lock");
        fs::write(&path, &stamp).unwrap();
        plur1bus_engine::store::paths::secure_file(&path).unwrap();
        if aged {
            fs::OpenOptions::new()
                .write(true)
                .open(&path)
                .unwrap()
                .set_times(fs::FileTimes::new().set_modified(UNIX_EPOCH))
                .unwrap();
        }
        let mut engine = EngineProcess::spawn(home.path(), None);
        assert_eq!(
            engine.wait_for_exit().code(),
            Some(3),
            "{}",
            engine.diagnostics()
        );
        assert_eq!(fs::read(&path).unwrap(), stamp);
        assert!(!engine.stderr().contains("PRIVATE-STAMP-CONTENT"));
        let records: Vec<Value> = engine
            .stderr()
            .lines()
            .map(|line| {
                plur1bus_log_schema::validate_line(line).unwrap();
                serde_json::from_str(line).unwrap()
            })
            .collect();
        assert!(
            records
                .iter()
                .any(|record| record["event"] == "engine.process.lifecycle"
                    && record["attrs"]["state"] == "stopped"
                    && record["attrs"]["reason"] == reason),
            "{}",
            engine.diagnostics()
        );
    }
}

#[cfg(unix)]
#[test]
fn startup_refuses_a_live_endpoint_with_a_content_free_reason() {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};

    let _serial = process_test();
    let home = home();
    let run = home.path().join("run");
    plur1bus_engine::store::paths::secure_dir(&run).unwrap();
    let endpoint = run.join("engine.sock");
    let _listener = UnixListener::bind(&endpoint).unwrap();
    fs::set_permissions(&endpoint, fs::Permissions::from_mode(0o600)).unwrap();
    let mut engine = EngineProcess::spawn(home.path(), None);
    assert_eq!(
        engine.wait_for_exit().code(),
        Some(3),
        "{}",
        engine.diagnostics()
    );
    let stderr = engine.stderr();
    assert!(!stderr.contains(&home.path().to_string_lossy().to_string()));
    let records: Vec<Value> = stderr
        .lines()
        .map(|line| {
            plur1bus_log_schema::validate_line(line).unwrap();
            serde_json::from_str(line).unwrap()
        })
        .collect();
    assert!(
        records
            .iter()
            .any(|record| record["event"] == "engine.process.lifecycle"
                && record["attrs"]["state"] == "stopped"
                && record["attrs"]["reason"] == "endpoint-live"),
        "{stderr}"
    );
    assert!(
        UnixStream::connect(&endpoint).is_ok(),
        "the foreign endpoint must remain live"
    );
    assert!(!run.join("engine.pid").exists());
    assert!(!run.join("engine.token").exists());
}

#[cfg(unix)]
fn nonce_for_pid(pid: u32) -> Value {
    json!({
        "nonce":uuid::Uuid::new_v4().to_string(),
        "pid":pid,
        "host":plur1bus_rpc::process::hostname().unwrap(),
        "procStart":plur1bus_rpc::process::incarnation().unwrap(),
        "acquiredAt":"2020-01-01T00:00:00Z"
    })
}

#[cfg(unix)]
fn assert_aged_stamp_recovers_and_stops_on_sigterm(stamp: &[u8]) {
    let _serial = process_test();
    let home = home();
    let run = home.path().join("run");
    plur1bus_engine::store::paths::secure_dir(&run).unwrap();
    let path = run.join("engine.lock");
    fs::write(&path, stamp).unwrap();
    plur1bus_engine::store::paths::secure_file(&path).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(1)))
        .unwrap();
    let mut engine = EngineProcess::start(home.path(), Some(INSTANCE));
    assert_ne!(fs::read(&path).unwrap(), stamp);
    let mut client = engine.connect();
    assert_eq!(client.hello()["instanceId"], INSTANCE);
    assert_process_status(&client.call("engine.status", json!({})).unwrap());
    // SAFETY: this positive PID names only the child held and reaped by EngineProcess.
    assert_eq!(
        unsafe { libc::kill(engine.pid().try_into().unwrap(), libc::SIGTERM) },
        0
    );
    assert!(engine.wait_for_exit().success(), "{}", engine.diagnostics());
    engine.assert_run_files_removed();
    assert!(!engine.diagnostics().contains("PRIVATE-STAMP-CONTENT"));
}

#[cfg(unix)]
#[test]
fn aged_foreign_host_stamp_recovers_and_stops_cleanly() {
    let mut stamp = nonce_for_pid(std::process::id());
    stamp["host"] = json!(format!(
        "{}-previous-container",
        stamp["host"].as_str().unwrap()
    ));
    assert_aged_stamp_recovers_and_stops_on_sigterm(&serde_json::to_vec(&stamp).unwrap());
}

#[cfg(unix)]
#[test]
fn aged_empty_stamp_recovers_and_stops_cleanly() {
    assert_aged_stamp_recovers_and_stops_on_sigterm(b"");
}

#[cfg(unix)]
#[test]
fn aged_broken_json_stamp_recovers_and_stops_cleanly() {
    assert_aged_stamp_recovers_and_stops_on_sigterm(br#"{"PRIVATE-STAMP-CONTENT":"#);
}

#[cfg(unix)]
#[test]
fn aged_invalid_utf8_stamp_recovers_and_stops_cleanly() {
    assert_aged_stamp_recovers_and_stops_on_sigterm(&[b'{', b'"', 0xff, b'"', b':']);
}

#[cfg(unix)]
#[test]
fn aged_stamp_for_another_users_pid_recovers_and_stops_cleanly() {
    use plur1bus_rpc::process::{alive, Liveness};

    // Root can probe every UID, so the ruling scopes this process case to non-root runners.
    // SAFETY: geteuid has no preconditions and cannot fail.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let pid = (alive(1) == Liveness::OtherUser).then_some(1);
    #[cfg(target_os = "linux")]
    let pid = pid.or_else(|| {
        fs::read_dir("/proc")
            .unwrap()
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
            .find(|candidate| alive(*candidate) == Liveness::OtherUser)
    });
    let pid = pid.expect("a non-root process test needs a live foreign UID (normally PID1)");
    assert_eq!(alive(pid), Liveness::OtherUser);
    // Current boot prevents the earlier boot-mismatch branch from masking this EPERM case.
    let stamp = nonce_for_pid(pid);
    assert_aged_stamp_recovers_and_stops_on_sigterm(&serde_json::to_vec(&stamp).unwrap());
}

#[test]
fn a_crashed_engine_is_restarted_immediately_on_the_same_home() {
    let _serial = process_test();
    let home = home();
    let mut first = EngineProcess::start(home.path(), Some(INSTANCE));
    let previous_pid = first.pid();
    let previous_nonce = fs::read(home.path().join("run/engine.lock")).unwrap();
    assert!(!first.kill_and_wait().success());
    assert!(home.path().join("run/engine.token").exists());
    assert!(home.path().join("run/engine.lock").exists());

    // Leave the fresh nonce untouched: restart must use the dead owner's identity, rather than its age.
    let restarted_instance = "00000000-0000-4000-8000-000000000082";
    let mut restarted = EngineProcess::start(home.path(), Some(restarted_instance));
    assert_ne!(restarted.pid(), previous_pid);
    assert_ne!(
        fs::read(home.path().join("run/engine.lock")).unwrap(),
        previous_nonce
    );
    let mut client = restarted.connect();
    assert_eq!(client.hello()["instanceId"], restarted_instance);
    assert_process_status(&client.call("engine.status", json!({})).unwrap());
    client.call("engine.shutdown", json!({})).unwrap();
    assert!(restarted.wait_for_exit().success());
    restarted.assert_run_files_removed();
}

#[cfg(unix)]
#[test]
fn a_crashed_engine_restarts_immediately_with_child_umask_022_and_private_nonces() {
    use std::os::unix::fs::PermissionsExt;

    let _serial = process_test();
    let home = home();
    let mut first = EngineProcess::start_with_umask_022(home.path(), Some(INSTANCE));
    let path = home.path().join("run/engine.lock");
    let first_mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert!(!first.kill_and_wait().success());
    assert!(path.exists());

    // Exercise recovery before checking the recorded mode, so the old 0644
    // creation bug fails at the real immediate restart rather than a fixture assertion.
    let restarted_instance = "00000000-0000-4000-8000-000000000083";
    let mut restarted = EngineProcess::start_with_umask_022(home.path(), Some(restarted_instance));
    assert_eq!(first_mode, 0o600);
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let mut client = restarted.connect();
    assert_eq!(client.hello()["instanceId"], restarted_instance);
    assert_process_status(&client.call("engine.status", json!({})).unwrap());
    client.call("engine.shutdown", json!({})).unwrap();
    assert!(restarted.wait_for_exit().success());
    restarted.assert_run_files_removed();
}

#[cfg(unix)]
#[test]
fn a_crashed_engine_with_a_legacy_0644_nonce_restarts_immediately() {
    use std::os::unix::fs::PermissionsExt;

    let _serial = process_test();
    let home = home();
    let mut first = EngineProcess::start_with_umask_022(home.path(), Some(INSTANCE));
    let path = home.path().join("run/engine.lock");
    let original = fs::read(&path).unwrap();
    // This is the known child we started, reproducing metadata written by the previous release.
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(!first.kill_and_wait().success());
    let restarted_instance = "00000000-0000-4000-8000-000000000084";
    let mut restarted = EngineProcess::start_with_umask_022(home.path(), Some(restarted_instance));
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_ne!(fs::read(&path).unwrap(), original);
    let mut client = restarted.connect();
    assert_eq!(client.hello()["instanceId"], restarted_instance);
    assert_process_status(&client.call("engine.status", json!({})).unwrap());
    client.call("engine.shutdown", json!({})).unwrap();
    assert!(restarted.wait_for_exit().success());
    restarted.assert_run_files_removed();
}

#[cfg(unix)]
fn signal_closes_the_engine_and_removes_its_run_files(signal: libc::c_int) {
    let _serial = process_test();
    let home = home();
    let mut engine = EngineProcess::start(home.path(), None);
    let mut client = engine.connect();
    assert_process_status(&client.call("engine.status", json!({})).unwrap());
    let token = engine.token();
    let private_marker = "private-memory-signal-canary";
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../packages/rpc-schema/fixtures/methods/engine.recall.json"
    ))
    .unwrap();
    let mut params = fixture["params"].clone();
    params["query"]["query"] = json!(private_marker);
    // Recall is served (RE-D150); the call only carries a private marker into the process.
    assert!(client.call("engine.recall", params.clone()).is_ok());
    // SAFETY: this positive PID names the live child held and reaped by EngineProcess.
    assert_eq!(
        unsafe { libc::kill(engine.pid().try_into().unwrap(), signal) },
        0
    );
    assert!(engine.wait_for_exit().success(), "{}", engine.diagnostics());
    engine.assert_run_files_removed();
    // Nothing is served after the signal: the open connection answers no further call.
    assert!(client.call("engine.recall", params).is_err());
    let stderr = engine.stderr();
    let records: Vec<Value> = stderr
        .lines()
        .map(|line| {
            assert!(
                plur1bus_log_schema::validate_line(line).is_ok(),
                "unregistered process diagnostic: {line}"
            );
            serde_json::from_str(line).unwrap()
        })
        .collect();
    for (state, reason) in [
        ("started", "ready"),
        ("stopping", "signal"),
        ("stopped", "signal"),
    ] {
        assert!(
            records.iter().any(|record| {
                record["event"] == "engine.process.lifecycle"
                    && record["source"]["id"] == "engine"
                    && record["attrs"]["pid"] == engine.pid()
                    && record["attrs"]["state"] == state
                    && record["attrs"]["reason"] == reason
            }),
            "missing lifecycle {state}/{reason}: {stderr}"
        );
    }
    assert!(!stderr.contains(private_marker));
    assert!(!stderr.contains(&token));
}

#[cfg(unix)]
#[test]
fn sigterm_closes_the_engine_and_removes_its_run_files() {
    signal_closes_the_engine_and_removes_its_run_files(libc::SIGTERM);
}

#[cfg(unix)]
#[test]
fn sigint_closes_the_engine_and_removes_its_run_files() {
    signal_closes_the_engine_and_removes_its_run_files(libc::SIGINT);
}

#[test]
fn a_hand_started_engine_has_no_implicit_stdin_lifeline() {
    let _serial = process_test();
    let home = home();
    let mut engine = EngineProcess::start_without_lifeline(home.path());
    engine.close_stdin();
    engine.assert_running_for(GRACE + Duration::from_millis(350));
    let mut client = engine.connect();
    assert_process_status(&client.call("engine.status", json!({})).unwrap());
    client.call("engine.shutdown", json!({})).unwrap();
    assert!(engine.wait_for_exit().success());
    engine.assert_run_files_removed();
}

#[test]
fn stdin_eof_starts_the_configured_grace_then_exits_cleanly() {
    let _serial = process_test();
    let home = home();
    let mut engine = EngineProcess::start(home.path(), None);
    engine.close_stdin();
    engine.assert_running_for(Duration::from_millis(150));
    assert!(engine.wait_for_exit().success(), "{}", engine.diagnostics());
    engine.assert_run_files_removed();
}

#[test]
fn adoption_replaces_stdin_and_the_adopted_connection_becomes_the_lifeline() {
    let _serial = process_test();
    let home = home();
    let mut engine = EngineProcess::start(home.path(), None);
    let nonce = "b".repeat(64);
    supervisor_token(home.path(), &nonce);
    let mut supervisor = engine.connect();
    let adoption = supervisor
        .call("engine.adopt", json!({"nonce":nonce}))
        .unwrap();
    assert_process_status(&adoption["status"]);
    // An EOF from the supervisor that started us must not orphan the newly adopted engine.
    engine.close_stdin();
    engine.assert_running_for(GRACE + Duration::from_millis(350));
    assert_process_status(&supervisor.call("engine.status", json!({})).unwrap());
    drop(supervisor);
    engine.assert_running_for(Duration::from_millis(150));
    assert!(engine.wait_for_exit().success(), "{}", engine.diagnostics());
    engine.assert_run_files_removed();
}

#[test]
fn a_restarted_supervisor_can_adopt_during_the_stdin_eof_grace() {
    let _serial = process_test();
    let home = home();
    let mut engine = EngineProcess::start(home.path(), None);
    engine.close_stdin();
    engine.assert_running_for(Duration::from_millis(100));
    let nonce = "c".repeat(64);
    supervisor_token(home.path(), &nonce);
    let mut supervisor = engine.connect();
    assert_process_status(
        &supervisor
            .call("engine.adopt", json!({"nonce":nonce}))
            .unwrap()["status"],
    );
    engine.assert_running_for(GRACE + Duration::from_millis(350));
    assert_process_status(&supervisor.call("engine.status", json!({})).unwrap());
    drop(supervisor);
    assert!(engine.wait_for_exit().success(), "{}", engine.diagnostics());
    engine.assert_run_files_removed();
}

#[test]
fn the_binary_refuses_a_cli_seam_without_the_explicit_allow_flag() {
    let _serial = process_test();
    let home = home();
    let mut engine = EngineProcess::spawn_with_seam(home.path(), "flat-embedder", false);
    assert_eq!(engine.wait_for_exit().code(), Some(2));
    assert!(
        engine
            .diagnostics()
            .contains("PLUR1BUS_ALLOW_TEST_INTERNALS=1"),
        "{}",
        engine.diagnostics()
    );
    engine.assert_run_files_removed();
    assert!(!home.path().join("run").exists());
}

#[test]
fn the_allowed_cold_cli_seam_delays_only_the_first_two_query_calls_over_rpc() {
    let _serial = process_test();
    let home = home();
    let mut engine = EngineProcess::start_with_seam(home.path(), "flat-embedder-cold");
    let mut client = engine.connect();
    let identities = client
        .call("engine.embedding.identities", json!({}))
        .unwrap();
    let identity = identities.as_array().unwrap().first().unwrap();
    let dimensions = usize::try_from(identity["dimensions"].as_u64().unwrap()).unwrap();
    assert!(dimensions > 0);
    let mut embed = |kind: &str, text: &str| {
        let started = Instant::now();
        let result = client
            .call(
                "engine.embedding.embed",
                json!({"texts":[text],"kind":kind,"identity":identity}),
            )
            .unwrap();
        let elapsed = started.elapsed();
        let vectors = result.as_array().unwrap();
        assert_eq!(vectors.len(), 1);
        let vector = vectors[0].as_array().unwrap();
        assert_eq!(vector.len(), dimensions);
        assert_eq!(vector[0].as_f64(), Some(1.0));
        assert!(vector[1..].iter().all(|value| value.as_f64() == Some(0.0)));
        elapsed
    };
    let passage = embed("passage", "synthetic acceptance passage");
    // Distinct texts keep the embedding cache from hiding either cold provider call.
    let mut cold = Duration::ZERO;
    for text in ["synthetic cold query one", "synthetic cold query two"] {
        let elapsed = embed("query", text);
        assert!(elapsed >= Duration::from_millis(300), "{elapsed:?}");
        cold += elapsed;
    }
    let warm = embed("query", "synthetic warm query three");
    assert!(
        cold.saturating_sub(passage + warm) >= Duration::from_millis(400),
        "cold queries {cold:?}, passage {passage:?}, warm query {warm:?}"
    );
    client.call("engine.shutdown", json!({})).unwrap();
    assert!(engine.wait_for_exit().success(), "{}", engine.diagnostics());
    engine.assert_run_files_removed();
}

/// Pin `engine/create-engine.js` (`baseDbPathIsFreshStore`): a missing or empty `baseDbPath` starts at schema 1 at
/// engine creation, so `admin.migrate {0 -> 1}` answers `conflict` and `{1 -> 1}` is `applied: false`. Rust answers
/// the same without writing anything to the store base (a store is initialised when it is first created).
#[test]
fn migration_on_a_fresh_store_base_conflicts_like_the_pin_and_writes_nothing() {
    for empty_dir in [false, true] {
        let _serial = process_test();
        let home = home();
        let base = home.path().join("state/lancedb");
        if empty_dir {
            fs::create_dir_all(&base).unwrap();
        }
        let mut engine = EngineProcess::start_with_seam(home.path(), "flat-embedder");
        let mut peer = RawConnection::connect(engine.address());
        peer.call(
            1,
            "engine.auth",
            json!({"token":engine.token(),"clientId":"core-fixture"}),
        );
        let pid_file = home.path().join("run/core.pid");
        fs::write(&pid_file, format!("{} {INSTANCE}\n", std::process::id())).unwrap();
        plur1bus_engine::store::paths::secure_file(&pid_file).unwrap();
        let before = listing(&base);
        let migrate = |peer: &mut RawConnection, id, from: &str, to: &str| {
            peer.call(id, "engine.admin.migrate", json!({"from":from,"to":to}))
        };
        let conflict = migrate(&mut peer, 2, "0", "1");
        assert_eq!(
            conflict["error"]["data"]["reason"], "conflict",
            "{conflict}"
        );
        let same = migrate(&mut peer, 3, "1", "1");
        assert_eq!(
            same["result"],
            json!({"from":"1","to":"1","applied":false}),
            "{same}"
        );
        assert_eq!(listing(&base), before, "empty_dir: {empty_dir}");
        // The process start initialised the fresh base like the pin's engine creation (RE-D175, revised);
        // the migration itself added nothing to it.
        assert!(
            base.join("_schema.json").is_file(),
            "empty_dir: {empty_dir}"
        );
        drop(peer);
        engine.close_stdin();
        assert!(engine.wait_for_exit().success());
    }
}

#[test]
fn schema_migration_requires_the_live_core_peer_and_audits_the_actual_change() {
    let _serial = process_test();
    let home = home();
    let base = home.path().join("state/lancedb");
    let marker = base.join("_schema.json");
    fs::create_dir_all(&base).unwrap();
    fs::write(&marker, b"{\"schemaVersion\":\"0\"}").unwrap();
    let mut engine = EngineProcess::start_with_seam(home.path(), "flat-embedder");
    let mut peer = RawConnection::connect(engine.address());
    let hello = peer.call(
        1,
        "engine.auth",
        json!({"token":engine.token(),"clientId":"core-fixture"}),
    );
    assert_eq!(hello["result"]["pid"], engine.pid());

    let migrate = |peer: &mut RawConnection, id, from: &str, to: &str| {
        peer.call(id, "engine.admin.migrate", json!({"from":from,"to":to}))
    };
    let audit_path = home.path().join("state/engine-maintenance.jsonl");
    let no_core = migrate(&mut peer, 2, "0", "1");
    assert_unauthorized(&no_core);
    assert_eq!(no_core["error"]["data"]["reason"], "core-link-required");

    let pid_file = home.path().join("run/core.pid");
    let publish = |pid| {
        fs::write(&pid_file, format!("{pid} {INSTANCE}\n")).unwrap();
        plur1bus_engine::store::paths::secure_file(&pid_file).unwrap();
    };
    publish(engine.pid());
    let wrong_peer = migrate(&mut peer, 3, "0", "1");
    assert_unauthorized(&wrong_peer);
    assert!(!audit_path.exists());
    assert_eq!(
        fs::read_to_string(&marker).unwrap(),
        "{\"schemaVersion\":\"0\"}"
    );

    // The Core can establish the EngineClient before publishing its own run files.
    // The first authorized maintenance call uses the same authenticated socket.
    publish(std::process::id());
    let result = migrate(&mut peer, 4, "0", "1");
    assert_eq!(
        result["result"],
        json!({"from":"0","to":"1","applied":true}),
        "{result}"
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&marker).unwrap()).unwrap()["schemaVersion"],
        "1"
    );
    let conflict = migrate(&mut peer, 5, "0", "1");
    assert_eq!(conflict["error"]["data"]["reason"], "conflict");
    let empty_status = peer.call(6, "engine.admin.reembedding.status", json!({}));
    assert_eq!(
        empty_status["error"]["data"]["reason"],
        "operation-unavailable"
    );
    let targeted_status = peer.call(
        7,
        "engine.admin.reembedding.status",
        json!({"id":"fixture"}),
    );
    // Re-embedding is served over the same grant (RE-D166): an unknown migration has no record.
    assert_eq!(targeted_status["result"], Value::Null, "{targeted_status}");
    fs::remove_file(&pid_file).unwrap();
    assert_unauthorized(&migrate(&mut peer, 8, "1", "1"));
    let entries: Vec<Value> = fs::read_to_string(&audit_path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(entries.len(), 3);
    // The targeted status is audited like every served maintenance call; the empty one was
    // refused at the wire before reaching the grant.
    assert_eq!(entries[2]["method"], "engine.admin.reembedding.status");
    assert_eq!(entries[2]["target"], json!({"id":"fixture"}));
    assert_eq!(entries[2]["actor"], "core-maintenance");
    for entry in entries.into_iter().take(2) {
        assert_eq!(entry["method"], "engine.admin.migrate");
        assert_eq!(entry["actor"], "core-maintenance");
        assert!(entry["coreLink"].as_str().unwrap().starts_with(INSTANCE));
        assert_eq!(entry["target"], json!({"from":"0","to":"1"}));
        assert!(entry.get("token").is_none());
        assert!(entry.get("principal").is_none());
    }
    drop(peer);
    engine.close_stdin();
    assert!(engine.wait_for_exit().success());
}

/// An authenticated Core peer with a live core pid file (the maintenance grant of the pin).
fn core_peer(engine: &EngineProcess, home: &std::path::Path) -> RawConnection {
    let mut peer = RawConnection::connect(engine.address());
    let hello = peer.call(
        1,
        "engine.auth",
        json!({"token":engine.token(),"clientId":"core-fixture"}),
    );
    assert!(hello["result"].is_object(), "{hello}");
    let pid_file = home.join("run/core.pid");
    fs::write(&pid_file, format!("{} {INSTANCE}\n", std::process::id())).unwrap();
    plur1bus_engine::store::paths::secure_file(&pid_file).unwrap();
    peer
}

/// Like `RawConnection::call`, but skips server notifications (a capture reports its completion that way).
fn call_skipping_events(peer: &mut RawConnection, id: u64, method: &str, params: &Value) -> Value {
    peer.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}));
    loop {
        let response = peer.response().unwrap().expect("RPC response before EOF");
        if response["id"] == id {
            return response;
        }
    }
}

/// Every entry below `dir`, recursively and sorted; empty when `dir` does not exist.
fn listing(dir: &std::path::Path) -> Vec<String> {
    fn walk(dir: &std::path::Path, prefix: &str, out: &mut Vec<String>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries {
            let entry = entry.unwrap();
            let name = format!("{prefix}/{}", entry.file_name().to_string_lossy());
            out.push(name.clone());
            if entry.path().is_dir() {
                walk(&entry.path(), &name, out);
            }
        }
    }
    let mut out = vec![];
    walk(dir, "", &mut out);
    out.sort();
    out
}

fn status_schema(peer: &mut RawConnection, id: u64) -> Value {
    let status = call_skipping_events(peer, id, "engine.status", &json!({}));
    status["result"]["storeSchema"].clone()
}

/// RE-D175 (fix2): the pin reports `storeMigrator.current()` (`status-reporter.js:159`), the marker written at
/// engine creation for a fresh base, so status and `admin.migrate` never disagree. A base with content but no
/// marker is a legacy store: schema 0 in both, and the migration applies.
#[test]
fn status_and_migrate_read_a_fresh_store_base_alike() {
    for empty_dir in [false, true] {
        let _serial = process_test();
        let home = home();
        let base = home.path().join("state/lancedb");
        if empty_dir {
            fs::create_dir_all(&base).unwrap();
        }
        let mut engine = EngineProcess::start_with_seam(home.path(), "flat-embedder");
        let mut peer = core_peer(&engine, home.path());
        // The process start wrote the marker of the fresh base (RE-D175, revised); status and the migration
        // only read it.
        assert!(
            base.join("_schema.json").is_file(),
            "empty_dir: {empty_dir}"
        );
        let before = listing(&base);
        assert_eq!(
            status_schema(&mut peer, 2),
            json!({"current":"1","expected":"1"}),
            "empty_dir: {empty_dir}"
        );
        let conflict = peer.call(3, "engine.admin.migrate", json!({"from":"0","to":"1"}));
        assert_eq!(
            conflict["error"]["data"]["reason"], "conflict",
            "{conflict}"
        );
        assert_eq!(listing(&base), before, "status and migrate wrote nothing");
        drop(peer);
        engine.close_stdin();
        assert!(engine.wait_for_exit().success());
    }
}

#[test]
fn status_and_migrate_read_a_legacy_store_base_without_a_marker_as_schema_zero() {
    let _serial = process_test();
    let home = home();
    let base = home.path().join("state/lancedb");
    fs::create_dir_all(base.join("a1")).unwrap();
    let mut engine = EngineProcess::start_with_seam(home.path(), "flat-embedder");
    let mut peer = core_peer(&engine, home.path());
    assert_eq!(
        status_schema(&mut peer, 2),
        json!({"current":"0","expected":"1"})
    );
    let applied = peer.call(3, "engine.admin.migrate", json!({"from":"0","to":"1"}));
    assert_eq!(
        applied["result"],
        json!({"from":"0","to":"1","applied":true}),
        "{applied}"
    );
    assert_eq!(
        status_schema(&mut peer, 4),
        json!({"current":"1","expected":"1"})
    );
    drop(peer);
    engine.close_stdin();
    assert!(engine.wait_for_exit().success());
}

/// RE-D175 (fix2, finding 2): a real job run on a home without any store creates `_jobs` inside the base. The
/// pin writes the marker at engine start, before any such access, so a new installation always carries it.
#[test]
fn a_job_run_before_the_first_store_leaves_the_base_at_the_current_schema() {
    let _serial = process_test();
    let home = home();
    let base = home.path().join("state/lancedb");
    // The native embedding drain is installed only while the neo engine is off (F13).
    let config_path = home.path().join("config.json");
    let mut config: Value = serde_json::from_slice(&fs::read(&config_path).unwrap()).unwrap();
    config["engine"]["neo"] = json!({"enabled": false});
    fs::write(&config_path, serde_json::to_vec(&config).unwrap()).unwrap();
    let mut engine = EngineProcess::start_with_seam(home.path(), "flat-embedder");
    let mut peer = core_peer(&engine, home.path());
    let run = peer.call(
        2,
        "engine.jobs.run",
        json!({"job":"embedding-drain","agentId":"a1","trigger":"manual","dryRun":false}),
    );
    assert!(run["result"].is_object(), "{run}");
    assert!(
        base.join("_jobs").is_dir(),
        "the run created its ledger root"
    );
    assert!(base.join("_schema.json").is_file(), "{run}");
    assert_eq!(
        status_schema(&mut peer, 3),
        json!({"current":"1","expected":"1"}),
        "{run}"
    );
    drop(peer);
    engine.close_stdin();
    assert!(engine.wait_for_exit().success());
}

fn principal() -> Value {
    json!({"agentId":"a1","workspace":"workspace:v1:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","channel":"telegram","accountId":"fixture","chat":{"id":"parity-direct","kind":"direct"},"trust":"inferred"})
}

/// Every wire method that can be the first thing to write into a new store base, with the entry it leaves there.
fn first_writes() -> Vec<(&'static str, &'static str, Value, &'static str)> {
    vec![
        (
            "jobs.run",
            "engine.jobs.run",
            json!({"job":"embedding-drain","agentId":"a1","trigger":"manual","dryRun":false}),
            "_jobs",
        ),
        (
            "capture",
            "engine.capture",
            json!({"turn":{"agentId":"a1","principal":principal(),"agent":{"origin":"user","background":false},"sessionKey":"agent:a1:main","runId":"first-write","incognito":false,"messages":[{"role":"user","content":"Please remember that the archive test project always uses blue labels."},{"role":"assistant","content":"Recorded."}]}}),
            ".capture-leases",
        ),
    ]
}

fn first_write_home(legacy: bool) -> tempfile::TempDir {
    let home = home();
    // The native embedding drain is installed only while the neo engine is off (F13).
    let config_path = home.path().join("config.json");
    let mut config: Value = serde_json::from_slice(&fs::read(&config_path).unwrap()).unwrap();
    config["engine"]["neo"] = json!({"enabled": false});
    fs::write(&config_path, serde_json::to_vec(&config).unwrap()).unwrap();
    if legacy {
        fs::create_dir_all(home.path().join("state/lancedb/a1")).unwrap();
    }
    home
}

/// RE-D175: the process initialises a fresh base at its start, so the marker is there before the first write; this
/// test shows that the first writes of the wire methods keep it and that status and `admin.migrate` agree with the
/// pin afterwards. That a first entry brings the marker without the start initialisation is shown in-process
/// (`the_first_run_in_a_fresh_base_brings_the_marker_in_the_library_composition`, `store_fresh_base_marker`).
#[test]
fn every_first_write_into_a_fresh_store_base_leaves_the_current_marker() {
    for (name, method, params, entry) in first_writes() {
        let _serial = process_test();
        let home = first_write_home(false);
        let base = home.path().join("state/lancedb");
        let mut engine = EngineProcess::start_with_seam(home.path(), "flat-embedder");
        let mut peer = core_peer(&engine, home.path());
        let reply = peer.call(2, method, params);
        if method == "engine.capture" {
            // Admission creates the lease before the write settles. Observe the
            // terminal RPC result before examining the completed store and stopping.
            let id = reply["result"]["id"].as_str().expect("capture receipt");
            peer.set_read_timeout(Duration::from_secs(10));
            let settled = call_skipping_events(
                &mut peer,
                5,
                "engine.capture.wait",
                &json!({"id":id,"timeoutMs":9_000}),
            );
            assert!(settled["result"]["stored"].is_u64(), "{name}: {settled}");
        }
        let listing: Vec<String> = fs::read_dir(&base)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            listing.iter().any(|n| n.starts_with(entry)),
            "{name}: expected {entry} in {listing:?}; {reply}"
        );
        assert!(base.join("_schema.json").is_file(), "{name}: {listing:?}");
        assert_eq!(
            status_schema(&mut peer, 3),
            json!({"current":"1","expected":"1"}),
            "{name}"
        );
        let conflict = call_skipping_events(
            &mut peer,
            4,
            "engine.admin.migrate",
            &json!({"from":"0","to":"1"}),
        );
        assert_eq!(
            conflict["error"]["data"]["reason"], "conflict",
            "{name}: {conflict}"
        );
        drop(peer);
        engine.close_stdin();
        assert!(engine.wait_for_exit().success());
    }
}

/// The counter case: a legacy store (content, no marker) is never silently raised to 1 by the same calls.
#[test]
fn the_same_first_writes_leave_a_legacy_store_base_at_schema_zero() {
    for (name, method, params, _) in first_writes() {
        let _serial = process_test();
        let home = first_write_home(true);
        let base = home.path().join("state/lancedb");
        let mut engine = EngineProcess::start_with_seam(home.path(), "flat-embedder");
        let mut peer = core_peer(&engine, home.path());
        let _ = peer.call(2, method, params);
        assert!(!base.join("_schema.json").exists(), "{name}");
        assert_eq!(
            status_schema(&mut peer, 3),
            json!({"current":"0","expected":"1"}),
            "{name}"
        );
        let applied = call_skipping_events(
            &mut peer,
            4,
            "engine.admin.migrate",
            &json!({"from":"0","to":"1"}),
        );
        assert_eq!(
            applied["result"],
            json!({"from":"0","to":"1","applied":true}),
            "{name}: {applied}"
        );
        drop(peer);
        engine.close_stdin();
        assert!(engine.wait_for_exit().success());
    }
}

#[test]
fn media_index_is_core_only_and_has_no_unbound_runtime_fallback() {
    let _guard = process_test();
    let home = home();
    let engine = EngineProcess::start_with_seam(home.path(), "flat-embedder");
    let mut client = RawConnection::connect(engine.address());
    client.set_read_timeout(Duration::from_secs(10));
    let hello = client.call(
        1,
        "engine.auth",
        json!({"token":engine.token(),"clientId":"media-fixture"}),
    );
    assert_eq!(hello["result"]["pid"], engine.pid());
    let request = json!({
        "mediaId": "fixture-image", "kind": "image", "mime": "image/png",
        "source": {"bytes": [0, 1, 2]},
        "scope": {
            "agentId": "a1", "workspace": "workspace:v1:fixture",
            "channel": "local", "accountId": "fixture",
            "chat": {"id": "fixture", "kind": "direct"}, "trust": "inferred"
        }
    });

    let unauthorized = client.call(2, "engine.media.index", request.clone());
    assert_unauthorized(&unauthorized);
    assert_eq!(
        unauthorized["error"]["data"]["reason"],
        "core-link-required"
    );

    let mut core = core_peer(&engine, home.path());
    let unbound = core.call(2, "engine.media.index", request);
    assert_eq!(unbound["error"]["data"]["reason"], "operation-unavailable");
    assert!(unbound.get("result").is_none());
}

/// Due reminders go to the connected Core alone, and only where it is the one that delivers them.
#[test]
fn reminders_are_handed_to_the_core_that_delivers_them() {
    let _guard = process_test();
    let claim = json!({"agentId":"a1","channels":["telegram"]});
    let settle = json!({
        "agentId":"a1","user":"user:v1:nobody","attempt":1,"outcome":"delivered",
        "id":"6f1c8a52-3d1e-4b7a-9c55-0a2f4d6e8b10",
    });
    for delivers in [false, true] {
        let home = home();
        if delivers {
            let path = home.path().join("config.json");
            let mut config: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            config["engine"]["reminders"] = json!({"deliveryMode":"host_callback"});
            fs::write(&path, serde_json::to_vec(&config).unwrap()).unwrap();
        }
        let engine = EngineProcess::start_with_seam(home.path(), "flat-embedder");
        let mut client = RawConnection::connect(engine.address());
        let auth = json!({"token":engine.token(),"clientId":"reminder-fixture"});
        assert!(client.call(1, "engine.auth", auth)["result"].is_object());
        for (id, method, params) in [
            (2, "engine.reminders.claim", &claim),
            (3, "engine.reminders.settle", &settle),
        ] {
            let refused = client.call(id, method, params.clone());
            assert_unauthorized(&refused);
            assert_eq!(refused["error"]["data"]["reason"], "core-link-required");
        }

        let mut core = core_peer(&engine, home.path());
        let claimed = core.call(2, "engine.reminders.claim", claim.clone());
        if delivers {
            // There is no Core here that could say whose reminders may be read.
            let reason = &claimed["error"]["data"]["reason"];
            assert_eq!(reason, "job-authority-unbound", "{claimed}");
        } else {
            let nothing = json!({"deliveries":[],"questions":[]});
            assert_eq!(claimed["result"], nothing, "{claimed}");
        }
        let mut lost = settle.clone();
        lost["outcome"] = json!("lost");
        for (id, method, params) in [
            (3, "engine.reminders.claim", json!({"agentId":"a1"})),
            (
                4,
                "engine.reminders.claim",
                json!({"agentId":"a1","channels":[""]}),
            ),
            (5, "engine.reminders.settle", lost),
        ] {
            let refused = core.call(id, method, params);
            assert_eq!(
                refused["error"]["data"]["code"], "E_INVALID_PARAMS",
                "{refused}"
            );
        }
    }
}

const CHECKPOINT_GET: &str = "engine.admin.reembedding.checkpoint.get";
const CHECKPOINT_PUT: &str = "engine.admin.reembedding.checkpoint.put";

fn assert_checkpoint_denied(peer: &mut RawConnection) {
    for (method, params) in [
        (CHECKPOINT_GET, json!({})),
        (
            CHECKPOINT_PUT,
            json!({"revision":null,"checkpoint":{"v":1,"id":"checkpoint-fixture"}}),
        ),
    ] {
        let reply = peer.call(2, method, params);
        assert_unauthorized(&reply);
        assert_eq!(reply["error"]["data"]["reason"], "core-link-required");
    }
}

#[test]
fn checkpoint_requires_the_core_or_its_actual_legacy_child() {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };

    let _guard = process_test();
    let home = home();
    let engine = EngineProcess::start_with_seam(home.path(), "flat-embedder");
    let mut peer = RawConnection::connect(engine.address());
    let hello = peer.call(
        1,
        "engine.auth",
        json!({"token":engine.token(),"clientId":"checkpoint-fixture"}),
    );
    assert_eq!(hello["result"]["pid"], engine.pid());
    assert_checkpoint_denied(&mut peer);
    assert!(!home.path().join("state/reembed/migration.json").exists());

    let mut core = core_peer(&engine, home.path());
    let initial = core.call(2, CHECKPOINT_GET, json!({}));
    assert_eq!(
        initial["result"],
        json!({"revision":null,"checkpoint":null})
    );
    let write = core.call(
        3,
        CHECKPOINT_PUT,
        json!({"revision":null,"checkpoint":{"v":1,"id":"checkpoint-fixture"}}),
    );
    assert!(write["result"]["revision"].is_string(), "{write}");

    for allowed in [true, false] {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "checkpoint_legacy_peer_fixture"])
            .env("PLUR1BUS_CHECKPOINT_FIXTURE_HOME", home.path())
            .env("PLUR1BUS_CHECKPOINT_FIXTURE_ADDRESS", engine.address())
            .env("PLUR1BUS_CHECKPOINT_FIXTURE_ALLOWED", allowed.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let parent = if allowed {
            std::process::id()
        } else {
            engine.pid()
        };
        for (filename, pid) in [
            ("run/core.pid", parent),
            ("run/core-legacy.pid", child.id()),
        ] {
            let pid_file = home.path().join(filename);
            fs::write(&pid_file, format!("{pid} {INSTANCE}\n")).unwrap();
            plur1bus_engine::store::paths::secure_file(&pid_file).unwrap();
        }
        child.stdin.take().unwrap().write_all(b"ready\n").unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{allowed}: {} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn checkpoint_legacy_peer_fixture() {
    let Some(home) = std::env::var_os("PLUR1BUS_CHECKPOINT_FIXTURE_HOME") else {
        return;
    };
    let mut published = String::new();
    std::io::stdin().read_line(&mut published).unwrap();
    assert_eq!(published.trim(), "ready");
    let token =
        fs::read_to_string(std::path::PathBuf::from(home).join("run/engine.token")).unwrap();
    let address = std::env::var("PLUR1BUS_CHECKPOINT_FIXTURE_ADDRESS").unwrap();
    let mut peer = RawConnection::connect(&address);
    peer.set_read_timeout(Duration::from_secs(10));
    let hello = peer.call(
        1,
        "engine.auth",
        json!({"token":token.trim(),"clientId":"legacy-checkpoint-fixture"}),
    );
    assert!(hello["result"].is_object(), "{hello}");
    let migrate = peer.call(4, "engine.admin.migrate", json!({"from":"0","to":"1"}));
    assert_unauthorized(&migrate);
    assert_eq!(migrate["error"]["data"]["reason"], "core-link-required");
    if std::env::var("PLUR1BUS_CHECKPOINT_FIXTURE_ALLOWED").as_deref() == Ok("false") {
        assert_checkpoint_denied(&mut peer);
        return;
    }
    let read = peer.call(2, CHECKPOINT_GET, json!({}));
    assert_eq!(
        read["result"]["checkpoint"]["id"], "checkpoint-fixture",
        "{read}"
    );
    let write = peer.call(
        3,
        CHECKPOINT_PUT,
        json!({"revision":read["result"]["revision"],
        "checkpoint":{"v":1,"id":"checkpoint-fixture","phase":"running"}}),
    );
    assert!(write["result"]["revision"].is_string(), "{write}");
}

#[test]
fn checkpoint_validates_the_id_replays_a_committed_write_and_audits_only_the_commit() {
    let _guard = process_test();
    let home = home();
    let engine = EngineProcess::start_with_seam(home.path(), "flat-embedder");
    let mut core = core_peer(&engine, home.path());
    let audit = home.path().join("state/engine-maintenance.jsonl");
    let request = json!({"revision":null,"checkpoint":{"v":1,"id":"checkpoint-fixture"}});
    let first = core.call(2, CHECKPOINT_GET, json!({}));
    let write = core.call(3, CHECKPOINT_PUT, request.clone());
    let retry = core.call(4, CHECKPOINT_PUT, request);
    let conflict = core.call(
        5,
        CHECKPOINT_PUT,
        json!({"revision":null,"checkpoint":{"v":1,"id":"different"}}),
    );
    let invalid = core.call(
        6,
        CHECKPOINT_PUT,
        json!({"revision":write["result"]["revision"],"checkpoint":{"v":1}}),
    );
    let wrong_version = core.call(
        9,
        CHECKPOINT_PUT,
        json!({"revision":write["result"]["revision"],"checkpoint":{"v":2,"id":"future"}}),
    );
    assert_eq!(
        wrong_version["error"]["data"]["error"], "E_INVALID_PARAMS",
        "{wrong_version}"
    );
    let read = core.call(7, CHECKPOINT_GET, json!({}));
    assert_eq!(
        first["result"],
        json!({"revision":null,"checkpoint":null}),
        "{first}"
    );
    assert!(write["result"]["revision"].is_string(), "{write}");
    assert_eq!(retry["result"], write["result"], "{retry}");
    assert_eq!(
        conflict["error"]["data"]["reason"], "checkpoint-changed",
        "{conflict}"
    );
    assert_eq!(invalid["error"]["code"], -32602, "{invalid}");
    assert_eq!(
        read["result"]["checkpoint"]["id"], "checkpoint-fixture",
        "{read}"
    );
    let audit = fs::read_to_string(audit).unwrap();
    let entries: Vec<Value> = audit
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert_eq!(entries[0]["method"], CHECKPOINT_PUT);
    assert_eq!(entries[0]["target"]["id"], "checkpoint-fixture");

    fs::write(
        home.path().join("state/reembed/migration.json"),
        br#"{"v":1}"#,
    )
    .unwrap();
    let corrupt = core.call(8, CHECKPOINT_GET, json!({}));
    assert_eq!(
        corrupt["error"]["data"]["reason"], "state-corrupt",
        "{corrupt}"
    );
}

#[test]
fn checkpoint_refuses_replay_after_the_grant_is_revoked() {
    let _guard = process_test();
    let home = home();
    let engine = durability_fixture(home.path(), "checkpoint-replay");
    let mut core = core_peer(&engine, home.path());
    let request = json!({"revision":null,"checkpoint":{"v":1,"id":"checkpoint-fixture"}});
    let write = core.call(2, CHECKPOINT_PUT, request.clone());
    assert!(write["result"]["revision"].is_string(), "{write}");
    let replay = core.call(3, CHECKPOINT_PUT, request);
    assert_eq!(
        replay["error"]["data"]["error"], "E_NOT_AVAILABLE",
        "{replay}"
    );
    assert_eq!(replay["error"]["data"]["reason"], "aborted", "{replay}");
    let audit = fs::read_to_string(home.path().join("state/engine-maintenance.jsonl")).unwrap();
    assert_eq!(audit.lines().count(), 1);
}

fn durability_fixture(home: &std::path::Path, step: &str) -> EngineProcess {
    EngineProcess::start_with_seam_env(
        home,
        "flat-embedder",
        &[
            (
                "PLUR1BUS_TEST_INTERNALS",
                std::path::Path::new("flat-embedder"),
            ),
            ("PLUR1BUS_TEST_DURABILITY_STEP", std::path::Path::new(step)),
        ],
    )
}

fn wait_for_durability_step(dir: &std::path::Path) {
    let deadline = Instant::now() + Duration::from_secs(8);
    while !dir.join(".fixture-reached").exists() {
        assert!(
            Instant::now() < deadline,
            "durability step did not reach its hold"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn dream_run_rolls_back_when_the_core_instance_changes_before_commit() {
    let _guard = process_test();
    let home = home();
    let engine = durability_fixture(home.path(), "dream-run-before-commit");
    let mut core = core_peer(&engine, home.path());
    import_dream_ledger(&mut core);
    let state = home.path().join("state");
    let hold = state.join(".fixture-hold");
    fs::write(&hold, "").unwrap();
    let request = json!({"agentId":"a1","transition":{"kind":"begin","runId":"replaced",
        "phase":"rem","trigger":"manual","idempotencyKey":"replaced","claim":true}});
    core.send(json!({"jsonrpc":"2.0","id":2,"method":"engine.dreams.run","params":request}));
    wait_for_durability_step(&state);
    let instance = uuid::Uuid::new_v4();
    fs::write(
        home.path().join("run/core.pid"),
        format!("{} {instance}\n", std::process::id()),
    )
    .unwrap();
    fs::remove_file(hold).unwrap();

    let refused = core.response().unwrap().unwrap();
    assert_eq!(refused["id"], 2);
    assert_eq!(
        refused["error"]["data"]["reason"], "host-denied",
        "{refused}"
    );
    let log = core.call(3, "engine.dreams.log", json!({"agentId":"a1"}));
    assert_eq!(log["result"]["runs"], json!([]), "{log}");
    let retry = core.call(4, "engine.dreams.run", request);
    assert_eq!(retry["result"]["runId"], "replaced", "{retry}");
}

#[test]
fn dream_windows_native_open_waits_until_the_journal_writer_has_committed() {
    let _guard = process_test();
    let home = home();
    let engine = durability_fixture(home.path(), "dream-run-before-commit");
    let mut writer = core_peer(&engine, home.path());
    let mut reader = core_peer(&engine, home.path());
    import_dream_ledger(&mut writer);
    let state = home.path().join("state");
    let hold = state.join(".fixture-hold");
    fs::write(&hold, "").unwrap();
    writer.send(
        json!({"jsonrpc":"2.0","id":2,"method":"engine.dreams.run","params":{
        "agentId":"a1","transition":{"kind":"begin","runId":"held-run","phase":"rem",
            "trigger":"manual","idempotencyKey":"held-run","claim":true}}}),
    );
    wait_for_durability_step(&state);
    assert!(state.join("dreams/engine.sqlite-journal").exists());

    reader.set_read_timeout(Duration::from_secs(1));
    reader.send(json!({"jsonrpc":"2.0","id":3,"method":"engine.dreams.log",
        "params":{"runId":"held-run"}}));
    let before_commit = reader.response();
    fs::remove_file(hold).unwrap();
    assert!(
        before_commit.as_ref().is_err_and(|error| matches!(
            error.kind(),
            ErrorKind::TimedOut | ErrorKind::WouldBlock
        )),
        "the reader passed a held journal writer: {before_commit:?}"
    );

    let persisted = writer.response().unwrap().unwrap();
    assert_eq!(persisted["result"]["runId"], "held-run", "{persisted}");
    reader.set_read_timeout(Duration::from_secs(8));
    let observed = reader.response().unwrap().unwrap();
    assert_eq!(observed["id"], 3);
    assert_eq!(
        observed["result"]["runs"][0]["runId"], "held-run",
        "{observed}"
    );
}

#[test]
fn dream_windows_native_open_waits_until_the_import_has_committed() {
    let _guard = process_test();
    let home = home();
    let legacy = seed_dream_ledger(home.path(), &json!({"schedules":[],"runs":[]}));
    legacy.execute_batch("BEGIN EXCLUSIVE;").unwrap();
    let engine = durability_fixture(home.path(), "dream-run-before-commit");
    let mut writer = core_peer(&engine, home.path());
    let mut reader = core_peer(&engine, home.path());
    writer.send(
        json!({"jsonrpc":"2.0","id":2,"method":"engine.dreams.import",
        "params":{"legacyWriterRetired":true}}),
    );
    let journal = home.path().join("state/dreams/engine.sqlite-journal");
    let deadline = Instant::now() + Duration::from_secs(8);
    while !journal.exists() {
        assert!(Instant::now() < deadline, "import did not take its journal");
        std::thread::sleep(Duration::from_millis(5));
    }

    reader.set_read_timeout(Duration::from_secs(1));
    reader.send(json!({"jsonrpc":"2.0","id":3,"method":"engine.dreams.status","params":{}}));
    let before_commit = reader.response();
    legacy.execute_batch("ROLLBACK").unwrap();
    assert!(
        before_commit.as_ref().is_err_and(|error| matches!(
            error.kind(),
            ErrorKind::TimedOut | ErrorKind::WouldBlock
        )),
        "the reader passed a held native import: {before_commit:?}"
    );
    let imported = writer.response().unwrap().unwrap();
    assert_eq!(imported["result"], json!({"imported":true}), "{imported}");
    reader.set_read_timeout(Duration::from_secs(8));
    let observed = reader.response().unwrap().unwrap();
    assert_eq!(observed["id"], 3);
    assert_eq!(observed["result"]["schemaVersion"], 1, "{observed}");
}

#[test]
fn dream_status_rechecks_native_file_identity_after_sqlite_open() {
    let _guard = process_test();
    let home = home();
    let engine = durability_fixture(home.path(), "dream-native-opened");
    let mut core = core_peer(&engine, home.path());
    import_dream_ledger(&mut core);
    let directory = home.path().join("state/dreams");
    let hold = directory.join(".fixture-hold");
    fs::write(&hold, "").unwrap();
    core.send(json!({"jsonrpc":"2.0","id":2,"method":"engine.dreams.status","params":{}}));
    wait_for_durability_step(&directory);
    let link = directory.join("native-copy.sqlite");
    fs::hard_link(directory.join("engine.sqlite"), &link).unwrap();
    fs::remove_file(hold).unwrap();
    let refused = core.response().unwrap().unwrap();
    assert_eq!(refused["id"], 2);
    assert_eq!(
        refused["error"]["data"]["reason"], "untrusted-path",
        "{refused}"
    );
    fs::remove_file(link).unwrap();
    let status = core.call(3, "engine.dreams.status", json!({}));
    assert_eq!(status["result"]["schemaVersion"], 1, "{status}");
}

#[cfg(unix)]
#[test]
fn dream_status_does_not_reopen_a_removed_wal_or_shm() {
    let _guard = process_test();
    for (step, suffix) in [("dream-wal-opened", "-wal"), ("dream-shm-opened", "-shm")] {
        let home = home();
        let engine = durability_fixture(home.path(), step);
        let mut core = core_peer(&engine, home.path());
        import_dream_ledger(&mut core);
        let directory = home.path().join("state/dreams");
        let sidecar = directory.join(format!("engine.sqlite{suffix}"));
        fs::write(&sidecar, "").unwrap();
        let hold = directory.join(".fixture-hold");
        fs::write(&hold, "").unwrap();
        core.send(json!({"jsonrpc":"2.0","id":2,"method":"engine.dreams.status","params":{}}));
        wait_for_durability_step(&directory);
        fs::remove_file(sidecar).unwrap();
        fs::remove_file(hold).unwrap();
        let refused = core.response().unwrap().unwrap();
        assert_eq!(refused["id"], 2);
        assert_eq!(
            refused["error"]["data"]["reason"], "untrusted-path",
            "{step}: {refused}"
        );
    }
}

#[test]
fn dream_interrupted_import_reads_not_imported_first_and_can_retry() {
    let _guard = process_test();
    let home = home();
    let state = home.path().join("state/dreams");
    plur1bus_engine::store::paths::secure_dir(&state).unwrap();
    let path = state.join("dreams.db");
    let legacy = rusqlite::Connection::open(&path).unwrap();
    plur1bus_engine::store::paths::secure_file(&path).unwrap();
    legacy.execute_batch("PRAGMA journal_mode=WAL;").unwrap();
    legacy
        .execute_batch(include_str!("../../plur1bus-core/src/dreams/store-v1.sql"))
        .unwrap();
    legacy.execute_batch("PRAGMA user_version=1;
        INSERT INTO dream_run (run_id,agent_id,phase,job_id,idempotency_key,trigger,started_at,finished_at,outcome)
        WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM c WHERE x<1000000)
        SELECT 'r'||x,'a1','rem','rem-dream','k'||x,'manual',x,x,'completed' FROM c;").unwrap();
    drop(legacy);

    let mut engine = EngineProcess::start_with_seam(home.path(), "flat-embedder");
    let mut core = core_peer(&engine, home.path());
    core.send(
        json!({"jsonrpc":"2.0","id":2,"method":"engine.dreams.import",
        "params":{"legacyWriterRetired":true}}),
    );
    let native = state.join("engine.sqlite");
    let journal = state.join("engine.sqlite-journal");
    let deadline = Instant::now() + Duration::from_secs(60);
    while !(journal.exists() && native.metadata().map(|m| m.len()).unwrap_or(0) > 4_000_000) {
        assert!(Instant::now() < deadline, "import did not spill");
        std::thread::sleep(Duration::from_millis(5));
    }
    engine.kill_and_wait();
    drop(core);
    let mut engine = EngineProcess::start_with_seam(home.path(), "flat-embedder");
    let mut core = core_peer(&engine, home.path());
    for (id, method, request) in [
        (3, "engine.dreams.status", json!({})),
        (4, "engine.dreams.log", json!({"agentId":"a1"})),
        (5, "engine.dreams.schedule", json!({"agentId":"a1"})),
        (
            6,
            "engine.dreams.run",
            json!({"agentId":"a1","transition":{"kind":"begin",
            "runId":"x1","phase":"rem","trigger":"manual","idempotencyKey":"x1","claim":true}}),
        ),
        (7, "engine.dreams.diary", json!({"agentId":"a1"})),
    ] {
        let response = core.call(id, method, request);
        assert_eq!(
            response["error"]["data"]["reason"], "dream-ledger-not-imported",
            "{method}: {response}"
        );
    }
    core.set_read_timeout(Duration::from_secs(120));
    import_dream_ledger(&mut core);
    let again = core.call(
        8,
        "engine.dreams.import",
        json!({"legacyWriterRetired":true}),
    );
    assert_eq!(again["result"], json!({"imported":false}), "{again}");
    let db =
        rusqlite::Connection::open_with_flags(&native, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    let receipt: (i64, i64) = db
        .query_row(
            "SELECT runs,(SELECT count(*) FROM dream_run) FROM dream_import",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(receipt, (1_000_000, 1_000_000));

    engine.connect().call("engine.shutdown", json!({})).unwrap();
    assert!(engine.wait_for_exit().success(), "{}", engine.diagnostics());
    assert_eq!(
        engine
            .stderr()
            .lines()
            .filter(|line| {
                let record: Value = serde_json::from_str(line).unwrap();
                record["event"] == "engine.dreams.ledger_imported"
            })
            .count(),
        1
    );
}

#[test]
fn dream_reads_require_explicit_import_and_retain_the_latest_wal_rows() {
    let _guard = process_test();
    let home = home();
    let engine = EngineProcess::start_with_seam(home.path(), "flat-embedder");
    let state = home.path().join("state/dreams");
    plur1bus_engine::store::paths::secure_dir(&state).unwrap();
    let legacy_path = state.join("dreams.db");
    let native_path = state.join("engine.sqlite");
    let legacy = rusqlite::Connection::open(&legacy_path).unwrap();
    plur1bus_engine::store::paths::secure_file(&legacy_path).unwrap();
    legacy
        .execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
        .unwrap();
    legacy
        .execute_batch(include_str!("../../plur1bus-core/src/dreams/store-v1.sql"))
        .unwrap();
    legacy.execute_batch("PRAGMA user_version=1; INSERT INTO dream_run (run_id,agent_id,phase,job_id,idempotency_key,trigger,started_at) VALUES ('first','a1','rem','rem-dream','first','manual',42);").unwrap();
    for filename in ["dreams.db-wal", "dreams.db-shm"] {
        plur1bus_engine::store::paths::secure_file(&state.join(filename)).unwrap();
    }

    let mut core = core_peer(&engine, home.path());
    let before = core.call(2, "engine.dreams.status", json!({"agentId":"a1"}));
    let created_by_read = native_path.exists();
    legacy.execute_batch("INSERT INTO dream_run (run_id,agent_id,phase,job_id,idempotency_key,trigger,started_at) VALUES ('second','a1','rem','rem-dream','second','manual',43);").unwrap();
    let after = core.call(3, "engine.dreams.status", json!({"agentId":"a1"}));
    if created_by_read {
        let native = rusqlite::Connection::open(&native_path).unwrap();
        let count: u32 = native
            .query_row("SELECT count(*) FROM dream_run", [], |r| r.get(0))
            .unwrap();
        eprintln!("status imported a running WAL writer at {count} rows; the legacy writer has 2");
    }
    for reply in [before, after] {
        assert_eq!(
            reply["error"]["data"]["reason"], "dream-ledger-not-imported",
            "{reply}"
        );
    }
    for method in [
        "engine.dreams.log",
        "engine.dreams.schedule",
        "engine.dreams.diary",
    ] {
        let response = core.call(4, method, json!({"agentId":"a1"}));
        assert_eq!(
            response["error"]["data"]["reason"], "dream-ledger-not-imported",
            "{method}: {response}"
        );
    }
    let edit = json!({"agentId":"a1","edit":{"phase":"rem",
        "expected":{"cron":"0 3 * * *","timezone":"UTC","enabled":false,"nextRunAt":null},
        "desired":{"cron":"0 4 * * *","timezone":"UTC","enabled":true,"nextRunAt":2400}}});
    let begin = json!({"agentId":"a1","transition":{"kind":"begin","runId":"premature",
        "phase":"rem","trigger":"manual","idempotencyKey":"premature","claim":true}});
    for (method, request) in [
        ("engine.dreams.schedule", edit),
        ("engine.dreams.run", begin),
    ] {
        let response = core.call(4, method, request);
        assert_eq!(
            response["error"]["data"]["reason"], "dream-ledger-not-imported",
            "{method}: {response}"
        );
    }
    for request in [json!({}), json!({"legacyWriterRetired":false})] {
        let not_retired = core.call(5, "engine.dreams.import", request);
        assert_eq!(not_retired["error"]["code"], -32602, "{not_retired}");
        assert!(!native_path.exists());
    }

    let reader = rusqlite::Connection::open_with_flags(
        &legacy_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let count: u32 = reader
        .query_row("SELECT count(*) FROM dream_run", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 2);
    drop(legacy);
    assert!(state.join("dreams.db-wal").metadata().unwrap().len() > 0);
    let imported = core.call(
        6,
        "engine.dreams.import",
        json!({"legacyWriterRetired":true}),
    );
    assert_eq!(imported["result"], json!({"imported":true}), "{imported}");
    let retry = core.call(
        7,
        "engine.dreams.import",
        json!({"legacyWriterRetired":true}),
    );
    assert_eq!(retry["result"], json!({"imported":false}), "{retry}");
    let native = rusqlite::Connection::open(&native_path).unwrap();
    let count: u32 = native
        .query_row("SELECT runs FROM dream_import", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 2);
    let latest = core.call(
        8,
        "engine.dreams.log",
        json!({"agentId":"a1","runId":"second"}),
    );
    assert!(latest.get("result").is_some(), "{latest}");
}

#[test]
fn dream_import_rolls_back_when_the_core_instance_changes_before_commit() {
    let _guard = process_test();
    let home = home();
    let engine = EngineProcess::start_with_seam(home.path(), "flat-embedder");
    let state = home.path().join("state/dreams");
    plur1bus_engine::store::paths::secure_dir(&state).unwrap();
    let path = state.join("dreams.db");
    let legacy = rusqlite::Connection::open(&path).unwrap();
    plur1bus_engine::store::paths::secure_file(&path).unwrap();
    legacy
        .execute_batch(include_str!("../../plur1bus-core/src/dreams/store-v1.sql"))
        .unwrap();
    // Hold the source snapshot until the import has actually started its target transaction.
    legacy
        .execute_batch("PRAGMA user_version=1; BEGIN EXCLUSIVE;")
        .unwrap();
    let mut core = core_peer(&engine, home.path());
    core.send(
        json!({"jsonrpc":"2.0","id":2,"method":"engine.dreams.import",
        "params":{"legacyWriterRetired":true}}),
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while !state.join("engine.sqlite-journal").exists() {
        assert!(
            Instant::now() < deadline,
            "native import did not start writing its schema"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    let next_instance = uuid::Uuid::new_v4();
    let pid_file = home.path().join("run/core.pid");
    fs::write(
        &pid_file,
        format!("{} {next_instance}\n", std::process::id()),
    )
    .unwrap();
    legacy.execute_batch("ROLLBACK").unwrap();
    let reply = core.response().unwrap().expect("import response");
    assert_eq!(reply["id"], 2);
    assert_eq!(reply["error"]["data"]["reason"], "host-denied", "{reply}");
    let still_empty = core.call(3, "engine.dreams.status", json!({"agentId":"a1"}));
    assert_eq!(
        still_empty["error"]["data"]["reason"], "dream-ledger-not-imported",
        "{still_empty}"
    );
    let native = rusqlite::Connection::open(state.join("engine.sqlite")).unwrap();
    assert_eq!(
        native
            .query_row("SELECT count(*) FROM sqlite_schema", [], |row| row
                .get::<_, u32>(0))
            .unwrap(),
        0
    );
    import_dream_ledger(&mut core);
}

fn import_dream_ledger(peer: &mut RawConnection) {
    let reply = peer.call(
        90_000,
        "engine.dreams.import",
        json!({"legacyWriterRetired":true}),
    );
    assert_eq!(reply["result"], json!({"imported":true}), "{reply}");
}

fn begin_candidate_probe(core: &mut RawConnection, run: &str) {
    let begun = core.call(2, "engine.dreams.run", json!({"agentId":"a1","transition":{
        "kind":"begin","runId":run,"phase":"deep","trigger":"manual","idempotencyKey":run,"claim":true
    }}));
    assert_eq!(begun["result"]["claimed"], true, "{begun}");
}

fn candidate_request(run: &str, observations: Vec<Value>) -> Value {
    let mut request = json!({"agentId":"a1","transition":{
        "kind":"prepare-candidates","runId":run
    }});
    request["transition"]["observations"] = Value::Array(observations);
    request
}

#[test]
fn dream_candidate_input_limits_are_checked_before_writing() {
    let _guard = process_test();
    let home = home();
    let engine = EngineProcess::start_with_seam(home.path(), "flat-embedder");
    let mut core = core_peer(&engine, home.path());
    import_dream_ledger(&mut core);
    let many = vec![json!({"content":"fixture"}); 1001];
    let too_long = vec![json!({"content":"x".repeat(65_537)})];
    let too_many_bytes = vec![json!({"content":"é".repeat(32_769)})];
    for (run, observations) in [
        ("many", many),
        ("long", too_long),
        ("bytes", too_many_bytes),
        (
            "four-byte-characters",
            vec![json!({"content":"😀".repeat(16_385)})],
        ),
    ] {
        begin_candidate_probe(&mut core, run);
        let refused = core.call(3, "engine.dreams.run", candidate_request(run, observations));
        assert_eq!(
            refused["error"]["code"], -32602,
            "{run}: {}",
            refused["error"]
        );
        let valid = core.call(
            4,
            "engine.dreams.run",
            candidate_request(run, vec![json!({"content":"y".repeat(65_536)})]),
        );
        assert!(
            valid["result"]["counts"].is_object(),
            "{run}: {}",
            valid["error"]
        );
    }
}

#[test]
fn dream_candidate_selection_limits_accumulated_rows() {
    let _guard = process_test();
    let home = home();
    let engine = EngineProcess::start_with_seam(home.path(), "flat-embedder");
    let mut core = core_peer(&engine, home.path());
    import_dream_ledger(&mut core);
    begin_candidate_probe(&mut core, "first-candidates");
    let first = core.call(
        3,
        "engine.dreams.run",
        candidate_request(
            "first-candidates",
            (0..1000)
                .map(|index| json!({"content":format!("entry-{index}")}))
                .collect(),
        ),
    );
    assert_eq!(first["result"]["counts"]["rejected"], 1000, "{first}");
    assert!(
        first["result"]["counts"].get("truncated").is_none(),
        "{first}"
    );
    let ledger =
        rusqlite::Connection::open(home.path().join("state/dreams/engine.sqlite")).unwrap();
    ledger
        .execute("UPDATE dream_candidate SET decision_json=NULL", [])
        .unwrap();
    begin_candidate_probe(&mut core, "more-candidates");
    let second = core.call(
        4,
        "engine.dreams.run",
        candidate_request(
            "more-candidates",
            vec![json!({"content":"promote-me","memoryId":"m-new","recalls":5,"uniqueQueries":5,"score":1})],
        ),
    );
    assert_eq!(second["result"]["counts"]["candidates"], 1, "{second}");
    assert_eq!(
        second["result"]["eligible"][0]["memoryId"], "m-new",
        "{second}"
    );
    assert_eq!(second["result"]["eligible"].as_array().unwrap().len(), 1);
    assert_eq!(second["result"]["counts"]["rejected"], 999, "{second}");
    assert_eq!(second["result"]["counts"]["truncated"], 1, "{second}");
    let older_decisions = || {
        ledger
            .prepare("SELECT decision_json IS NULL FROM dream_candidate WHERE source_run_id='first-candidates' ORDER BY first_seen_at,candidate_id")
            .unwrap()
            .query_map([], |row| row.get::<_, bool>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    };
    let expected = [vec![false; 999], vec![true]].concat();
    assert_eq!(older_decisions(), expected);

    // The extra probe row can cover the first omitted candidate on the
    // preceding call. With two omitted candidates the bounded older query
    // itself must select the oldest rows, before the final response ordering.
    ledger
        .execute("UPDATE dream_candidate SET decision_json=NULL", [])
        .unwrap();
    begin_candidate_probe(&mut core, "later-candidates");
    let third = core.call(
        5,
        "engine.dreams.run",
        candidate_request(
            "later-candidates",
            vec![json!({"content":"later entry","memoryId":"m-later","recalls":5,"uniqueQueries":5,"score":1})],
        ),
    );
    assert_eq!(
        third["result"]["eligible"][0]["memoryId"], "m-later",
        "{third}"
    );
    assert_eq!(third["result"]["counts"]["truncated"], 1, "{third}");
    assert_eq!(older_decisions(), expected);
    let omitted: i64 = ledger
        .query_row(
            "SELECT count(*) FROM dream_candidate WHERE decision_json IS NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(omitted, 2);
}

#[test]
fn dream_candidate_response_overflow_leaves_the_run_open_for_a_new_preparation() {
    let _guard = process_test();
    let home = home();
    let engine = EngineProcess::start_with_seam(home.path(), "flat-embedder");
    let mut core = core_peer(&engine, home.path());
    core.set_read_timeout(Duration::from_secs(10));
    import_dream_ledger(&mut core);
    let run = "large-response";
    begin_candidate_probe(&mut core, run);
    let observations = (0..1000).map(|index| json!({"content":format!("entry-{index}"),"memoryId":"x".repeat(60),"recalls":3,"uniqueQueries":3,"score":1})).collect();
    let params = candidate_request(run, observations);
    // The transport echoes JSON-valued IDs. Exponent notation makes the request compact,
    // while the normalized echo leaves only enough room for the bounded error response.
    let numbers = "1e4,".repeat(519_999);
    let request = format!("{{\"jsonrpc\":\"2.0\",\"id\":[{numbers}1e4],\"method\":\"engine.dreams.run\",\"params\":{params}}}\n");
    assert!(request.len() <= plur1bus_rpc::client::MAX_LINE);
    core.send_lines(&request);
    let refused = core.response().unwrap().unwrap();
    assert_eq!(
        refused["error"]["data"]["reason"], "response-too-large",
        "{}",
        refused["error"]
    );

    let retry = core.call(5, "engine.dreams.run", candidate_request(run, Vec::new()));
    assert_eq!(
        retry["result"]["counts"],
        json!({"candidates":0,"deduped":0,"expired":0,"rejected":0}),
        "{retry}"
    );
    let db = rusqlite::Connection::open(home.path().join("state/dreams/engine.sqlite")).unwrap();
    let saved: u32 = db
        .query_row("SELECT count(*) FROM dream_candidate", [], |row| row.get(0))
        .unwrap();
    assert_eq!(saved, 0);
}

#[test]
fn dream_ledger_distinguishes_unsupported_native_and_legacy_versions() {
    let _guard = process_test();
    for (filename, method, params) in [
        ("engine.sqlite", "engine.dreams.status", json!({})),
        (
            "dreams.db",
            "engine.dreams.import",
            json!({"legacyWriterRetired":true}),
        ),
    ] {
        let home = home();
        let engine = EngineProcess::start_with_seam(home.path(), "flat-embedder");
        let directory = home.path().join("state/dreams");
        plur1bus_engine::store::paths::secure_dir(&directory).unwrap();
        let source = directory.join(filename);
        rusqlite::Connection::open(&source)
            .unwrap()
            .execute_batch("PRAGMA user_version=2;")
            .unwrap();
        plur1bus_engine::store::paths::secure_file(&source).unwrap();
        let before = fs::read(&source).unwrap();
        let mut core = core_peer(&engine, home.path());
        let reply = core.call(2, method, params);
        assert_eq!(
            reply["error"]["data"]["error"], "E_NOT_AVAILABLE",
            "{reply}"
        );
        assert_eq!(
            reply["error"]["data"]["reason"], "dream-ledger-version-unsupported",
            "{reply}"
        );
        assert_eq!(fs::read(&source).unwrap(), before);
    }
}

#[test]
fn dreams_schedule_uses_the_explicitly_imported_legacy_ledger() {
    let _guard = process_test();
    let home = home();
    let mut engine = EngineProcess::start_with_seam(home.path(), "flat-embedder");
    let state = home.path().join("state/dreams");
    plur1bus_engine::store::paths::secure_dir(&state).unwrap();
    let legacy_path = state.join("dreams.db");
    let legacy = rusqlite::Connection::open(&legacy_path).unwrap();
    plur1bus_engine::store::paths::secure_file(&legacy_path).unwrap();
    legacy
        .execute_batch(include_str!("../../plur1bus-core/src/dreams/store-v1.sql"))
        .unwrap();
    legacy.execute_batch("
        PRAGMA user_version=1;
        INSERT INTO dream_schedule (agent_id,phase,cron,timezone,enabled,next_run_at)
            VALUES ('a1','rem','0 3 * * *','UTC',0,1234);
        INSERT INTO dream_run (run_id,agent_id,phase,job_id,idempotency_key,trigger,started_at)
            VALUES ('fixture-run','a1','rem','rem-dream','fixture-key','manual',42);
        INSERT INTO dream_candidate (candidate_id,agent_id,content_hash,source_run_id,first_seen_at,expires_at,state)
            VALUES ('fixture-candidate','a1','fixture-content','fixture-run',42,1234,'observed');
    ").unwrap();
    drop(legacy);

    let request = json!({"agentId":"a1"});
    let mut unauthorized = RawConnection::connect(engine.address());
    assert!(unauthorized.call(
        1,
        "engine.auth",
        json!({"token":engine.token(),"clientId":"dreams-fixture"})
    )["result"]
        .is_object());
    assert_unauthorized(&unauthorized.call(2, "engine.dreams.schedule", request.clone()));
    let edit = json!({"agentId":"a1","edit":{
        "phase":"rem",
        "expected":{"cron":"0 3 * * *","timezone":"UTC","enabled":false,"nextRunAt":null},
        "desired":{"cron":"0 4 * * *","timezone":"UTC","enabled":true,"nextRunAt":2400}
    }});
    assert_unauthorized(&unauthorized.call(3, "engine.dreams.schedule", edit.clone()));
    assert_unauthorized(&unauthorized.call(
        4,
        "engine.dreams.import",
        json!({"legacyWriterRetired":true}),
    ));
    let destination = state.join("engine.sqlite");
    assert!(!destination.exists());

    let mut core = core_peer(&engine, home.path());
    import_dream_ledger(&mut core);
    let first = core.call(2, "engine.dreams.schedule", request.clone());
    assert_eq!(
        first["result"],
        json!({"schedules":[{
            "agentId":"a1","phase":"rem","cron":"0 3 * * *","timezone":"UTC",
            "enabled":false,"staggerOffsetS":0,"nextRunAt":null
        }]}),
        "{first}"
    );

    let imported = rusqlite::Connection::open(&destination).unwrap();
    for table in ["dream_schedule", "dream_run", "dream_candidate"] {
        let n: u32 = imported
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1, "{table}");
    }
    drop(imported);

    for (side, field, bad) in [
        ("desired", "cron", json!("0 4 * * *\t")),
        ("desired", "timezone", json!("UTC\u{0085}")),
        ("expected", "cron", json!("\n")),
        ("expected", "timezone", json!("UTC\r")),
        ("desired", "cron", json!("1".repeat(257))),
        ("desired", "timezone", json!("A".repeat(129))),
    ] {
        let mut invalid = edit.clone();
        invalid["edit"][side][field] = bad;
        let refusal = core.call(7, "engine.dreams.schedule", invalid);
        assert_eq!(
            refusal["error"]["data"]["error"], "E_INVALID_PARAMS",
            "{side}.{field}: {refusal}"
        );
    }
    let mut invalid_phase = edit.clone();
    invalid_phase["edit"]["phase"] = json!("rem\t");
    let refused_phase = core.call(8, "engine.dreams.schedule", invalid_phase);
    assert_eq!(
        refused_phase["error"]["data"]["error"], "E_INVALID_PARAMS",
        "{refused_phase}"
    );
    let unchanged = core.call(9, "engine.dreams.schedule", request.clone());
    assert_eq!(unchanged["result"], first["result"], "{unchanged}");

    let changed = core.call(3, "engine.dreams.schedule", edit.clone());
    assert_eq!(
        changed["result"],
        json!({"schedules":[{
            "agentId":"a1","phase":"rem","cron":"0 4 * * *","timezone":"UTC",
            "enabled":true,"staggerOffsetS":0,"nextRunAt":2400
        }]}),
        "{changed}"
    );

    let mut stale_edit = edit.clone();
    stale_edit["edit"]["desired"]["cron"] = json!("0 5 * * *");
    let stale = core.call(4, "engine.dreams.schedule", stale_edit);
    assert_eq!(stale["error"]["data"]["error"], "E_CONFLICT", "{stale}");
    let mut missing_edit = edit;
    missing_edit["edit"]["phase"] = json!("light");
    let missing = core.call(5, "engine.dreams.schedule", missing_edit);
    assert_eq!(
        missing["error"]["data"]["error"], "E_NOT_FOUND",
        "{missing}"
    );
    let again = core.call(6, "engine.dreams.schedule", request);
    assert_eq!(again["result"], changed["result"], "{again}");
    let legacy = rusqlite::Connection::open(&legacy_path).unwrap();
    let cron: String = legacy
        .query_row("SELECT cron FROM dream_schedule", [], |r| r.get(0))
        .unwrap();
    assert_eq!(cron, "0 3 * * *");
    drop(legacy);

    engine.connect().call("engine.shutdown", json!({})).unwrap();
    assert!(engine.wait_for_exit().success(), "{}", engine.diagnostics());
    let events: Vec<Value> = engine
        .stderr()
        .lines()
        .filter_map(|line| {
            let record: Value = serde_json::from_str(line).unwrap();
            (record["event"] == "engine.dreams.ledger_imported").then_some(record)
        })
        .collect();
    assert_eq!(events.len(), 1, "{}", engine.diagnostics());
    assert_eq!(
        events[0]["attrs"],
        json!({"runs":1,"schedules":1,"candidates":1})
    );

    let restarted = EngineProcess::start_with_seam(home.path(), "flat-embedder");
    let mut core = core_peer(&restarted, home.path());
    let again = core.call(2, "engine.dreams.schedule", json!({"agentId":"a1"}));
    assert_eq!(
        again["result"]["schedules"][0]["cron"], "0 4 * * *",
        "{again}"
    );
}

#[test]
fn dreams_import_rolls_back_an_incomplete_legacy_ledger() {
    let _guard = process_test();
    let home = home();
    let engine = EngineProcess::start_with_seam(home.path(), "flat-embedder");
    let state = home.path().join("state/dreams");
    plur1bus_engine::store::paths::secure_dir(&state).unwrap();
    let path = state.join("dreams.db");
    let legacy = rusqlite::Connection::open(&path).unwrap();
    plur1bus_engine::store::paths::secure_file(&path).unwrap();
    let ddl = include_str!("../../plur1bus-core/src/dreams/store-v1.sql");
    let candidate_ddl = ddl.find("CREATE TABLE dream_candidate").unwrap();
    legacy.execute_batch(&ddl[..candidate_ddl]).unwrap();
    legacy.execute_batch("
        PRAGMA user_version=1;
        INSERT INTO dream_schedule (agent_id,phase,cron,timezone) VALUES ('a1','rem','0 3 * * *','UTC');
    ").unwrap();
    drop(legacy);
    let mut core = core_peer(&engine, home.path());
    let failed = core.call(
        2,
        "engine.dreams.import",
        json!({"legacyWriterRetired":true}),
    );
    assert!(failed.get("error").is_some(), "{failed}");

    let target = rusqlite::Connection::open(state.join("engine.sqlite")).unwrap();
    assert_eq!(
        target
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        target
            .query_row("SELECT COUNT(*) FROM sqlite_schema", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    drop(target);

    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(&ddl[candidate_ddl..])
        .unwrap();
    import_dream_ledger(&mut core);
    let retry = core.call(3, "engine.dreams.schedule", json!({"agentId":"a1"}));
    assert_eq!(
        retry["result"]["schedules"][0]["cron"], "0 3 * * *",
        "{retry}"
    );
}

#[test]
fn dreams_concurrent_runs_survive_rollback_journal_rotation() {
    let _guard = process_test();
    let home = home();
    let engine = EngineProcess::start_with_seam(home.path(), "flat-embedder");
    let mut cores = std::array::from_fn::<_, 4, _>(|_| core_peer(&engine, home.path()));
    import_dream_ledger(&mut cores[0]);
    let mut claimed = 0;
    for base in (0..100).step_by(24) {
        let mut sizes = [0; 4];
        for (offset, core) in cores.iter_mut().enumerate() {
            let batch = (base + offset..(base + 24).min(100))
                .step_by(4)
                .map(|i| {
                    json!({
                        "jsonrpc":"2.0", "id":i + 100, "method":"engine.dreams.run",
                        "params":{"agentId":"a1","transition":{
                            "kind":"begin","runId":format!("run-{i}"),"phase":"deep",
                            "trigger":"manual","idempotencyKey":"one-claim","claim":true,
                        }},
                    })
                })
                .collect::<Vec<_>>();
            sizes[offset] = batch.len();
            core.send_batch(&batch);
        }
        for (core, count) in cores.iter_mut().zip(sizes) {
            for _ in 0..count {
                let response = core.response().unwrap().expect("dream begin reply");
                let result = &response["result"];
                assert!(result.is_object(), "{response}");
                claimed += usize::from(result["claimed"] == true);
            }
        }
    }
    assert_eq!(claimed, 1);
    let all_runs = cores[0].call(
        300,
        "engine.dreams.log",
        json!({"agentId":"a1","limit":100}),
    );
    assert_eq!(
        all_runs["result"]["runs"].as_array().unwrap().len(),
        100,
        "{all_runs}"
    );

    let state = home.path().join("state/dreams");
    let source = state.join("fixture-hard-link-source");
    fs::write(&source, b"unrelated fixture").unwrap();
    plur1bus_engine::store::paths::secure_file(&source).unwrap();
    let journal = state.join("engine.sqlite-journal");
    fs::hard_link(source, &journal).unwrap();
    let refused = cores[0].call(301, "engine.dreams.status", json!({"agentId":"a1"}));
    assert_eq!(
        refused["error"]["data"]["reason"], "untrusted-path",
        "{refused}"
    );
    fs::remove_file(journal).unwrap();
    let restored = cores[0].call(302, "engine.dreams.status", json!({"agentId":"a1"}));
    assert!(restored["result"].is_object(), "{restored}");
}

#[test]
fn dreams_explicit_import_completes_the_v1_auxiliary_schema() {
    let _guard = process_test();
    let home = home();
    let engine = EngineProcess::start_with_seam(home.path(), "flat-embedder");
    let mut core = core_peer(&engine, home.path());
    import_dream_ledger(&mut core);
    let native =
        rusqlite::Connection::open(home.path().join("state/dreams/engine.sqlite")).unwrap();
    let count = || {
        native.query_row(
        "SELECT count(*) FROM sqlite_schema WHERE name IN ('dream_ledger_writer', 'dream_candidate_preparation',
            'dream_candidate_preparation_finished', 'dream_candidate_preparation_removed')",
        [], |row| row.get::<_, i32>(0),
    ).unwrap()
    };
    assert_eq!(count(), 4);
    native.execute_batch(
        "DROP TRIGGER dream_candidate_preparation_finished; DROP TRIGGER dream_candidate_preparation_removed;
         DROP TABLE dream_candidate_preparation; DROP TABLE dream_ledger_writer;",
    ).unwrap();
    let repaired = core.call(
        200,
        "engine.dreams.import",
        json!({"legacyWriterRetired":true}),
    );
    assert_eq!(repaired["result"], json!({"imported":false}), "{repaired}");
    assert_eq!(count(), 4);
    let receipt_count: i32 = native
        .query_row("SELECT count(*) FROM dream_import", [], |row| row.get(0))
        .unwrap();
    assert_eq!(receipt_count, 1);
}

#[test]
fn dreams_log_reads_imported_rows_and_their_private_log_over_the_core_link() {
    let _guard = process_test();
    let home = home();
    let engine = EngineProcess::start_with_seam(home.path(), "flat-embedder");
    let state = home.path().join("state/dreams");
    plur1bus_engine::store::paths::secure_dir(&state).unwrap();
    let path = state.join("dreams.db");
    let log_dir = state.join("a1/rem");
    plur1bus_engine::store::paths::secure_dir(&log_dir).unwrap();
    let log = log_dir.join("run-one.log");
    fs::write(&log, "fixture dream log\n").unwrap();
    plur1bus_engine::store::paths::secure_file(&log).unwrap();
    let legacy = rusqlite::Connection::open(&path).unwrap();
    plur1bus_engine::store::paths::secure_file(&path).unwrap();
    legacy
        .execute_batch(include_str!("../../plur1bus-core/src/dreams/store-v1.sql"))
        .unwrap();
    legacy.execute_batch(r#"
        PRAGMA user_version=1;
        INSERT INTO dream_run
          (run_id,agent_id,phase,job_id,partition,idempotency_key,trigger,started_at,finished_at,outcome,counts_json)
          VALUES
          ('run-one','a1','rem','rem-dream','agent-private','fixture#run-one','manual',30,10,'completed','{"items":3,"invalid":"text"}'),
          ('run-two','a1','deep','dream-deep',NULL,'fixture-two','cron',30,NULL,NULL,'{}'),
          ('run-three','a2','rem','rem-dream',NULL,'fixture-three','cron',40,NULL,NULL,'{}');
    "#).unwrap();
    legacy
        .execute(
            "UPDATE dream_run SET log_path=? WHERE run_id='run-one'",
            [log.to_str().unwrap()],
        )
        .unwrap();
    drop(legacy);

    let mut unauthorized = RawConnection::connect(engine.address());
    assert!(unauthorized.call(
        1,
        "engine.auth",
        json!({"token":engine.token(),"clientId":"dream-log-fixture"})
    )["result"]
        .is_object());
    assert_unauthorized(&unauthorized.call(2, "engine.dreams.log", json!({})));
    let mut core = core_peer(&engine, home.path());
    import_dream_ledger(&mut core);
    let page = core.call(2, "engine.dreams.log", json!({"agentId":"a1","limit":1}));
    assert_eq!(page["result"]["runs"][0]["runId"], "run-two", "{page}");
    let lookup = core.call(3, "engine.dreams.log", json!({"runId":"run-one"}));
    assert_eq!(lookup["result"]["log"], "fixture dream log\n", "{lookup}");
    assert_eq!(
        lookup["result"]["runs"][0],
        json!({
            "runId":"run-one","agentId":"a1","phase":"rem","jobId":"rem-dream","partition":"agent-private",
            "idempotencyKey":"fixture","claimed":false,"trigger":"manual","scheduledFor":null,
            "startedAt":30,"finishedAt":10,"durationMs":0,"outcome":"completed","reason":null,
            "counts":{"items":3},"tokensIn":null,"tokensOut":null,"logPath":log,"error":null,
        })
    );
    let missing = core.call(4, "engine.dreams.log", json!({"runId":"missing"}));
    assert_eq!(
        missing["error"]["data"]["error"], "E_NOT_FOUND",
        "{missing}"
    );
    for scope in [
        json!({"runId":"run-one","agentId":"a2"}),
        json!({"runId":"run-one","phase":"deep"}),
        json!({"runId":"run-one","agentId":"a2","phase":"rem"}),
    ] {
        let refused = core.call(5, "engine.dreams.log", scope);
        assert_eq!(
            refused["error"]["data"]["error"], "E_NOT_FOUND",
            "{refused}"
        );
    }
    let matched = core.call(
        6,
        "engine.dreams.log",
        json!({"runId":"run-one","agentId":"a1","phase":"rem"}),
    );
    assert_eq!(matched["result"], lookup["result"], "{matched}");
    for params in [
        json!({"limit":0}),
        json!({"limit":1001}),
        json!({"phase":"rem\t"}),
    ] {
        let invalid = core.call(7, "engine.dreams.log", params);
        assert_eq!(
            invalid["error"]["data"]["error"], "E_INVALID_PARAMS",
            "{invalid}"
        );
    }
    fs::write(&log, "A日🌙".repeat(100_000)).unwrap();
    let tail = core.call(10, "engine.dreams.log", json!({"runId":"run-one"}));
    let text = tail["result"]["log"].as_str().expect("private log tail");
    assert_eq!(text.encode_utf16().count(), 262_144);
    assert!(text == "A日🌙".repeat(65_536));
    let native = rusqlite::Connection::open(state.join("engine.sqlite")).unwrap();
    native
        .execute(
            "UPDATE dream_run SET log_path = 'other.log' WHERE run_id = 'run-one'",
            [],
        )
        .unwrap();
    let mismatch = core.call(11, "engine.dreams.log", json!({"runId":"run-one"}));
    assert_eq!(mismatch["error"]["data"]["reason"], "untrusted-path");
    native
        .execute(
            "UPDATE dream_run SET log_path = ? WHERE run_id = 'run-one'",
            [log.to_str().unwrap()],
        )
        .unwrap();
    drop(native);
    fs::remove_file(&log).unwrap();
    let absent = core.call(8, "engine.dreams.log", json!({"runId":"run-one"}));
    assert!(absent["result"].get("log").is_none(), "{absent}");
    assert_eq!(absent["result"]["runs"][0]["runId"], "run-one", "{absent}");
    let source = state.join("log-source.txt");
    fs::write(&source, "hardlinked test log").unwrap();
    fs::hard_link(&source, &log).unwrap();
    let linked = core.call(12, "engine.dreams.log", json!({"runId":"run-one"}));
    assert_eq!(
        linked["error"]["data"]["reason"], "untrusted-path",
        "{linked}"
    );
    fs::remove_file(&log).unwrap();
    plur1bus_engine::store::paths::secure_dir(&log).unwrap();
    let unusable = core.call(9, "engine.dreams.log", json!({"runId":"run-one"}));
    assert_eq!(
        unusable["error"]["data"]["reason"], "untrusted-path",
        "{unusable}"
    );
}

#[test]
fn dreams_status_projects_the_native_ledger_over_the_core_link() {
    let _guard = process_test();
    let home = home();
    let engine = EngineProcess::start_with_seam(home.path(), "flat-embedder");
    let directory = home.path().join("state/dreams");
    plur1bus_engine::store::paths::secure_dir(&directory).unwrap();
    let path = directory.join("dreams.db");
    let legacy = rusqlite::Connection::open(&path).unwrap();
    plur1bus_engine::store::paths::secure_file(&path).unwrap();
    legacy
        .execute_batch(include_str!("../../plur1bus-core/src/dreams/store-v1.sql"))
        .unwrap();
    legacy.execute_batch("
        PRAGMA user_version=1;
        INSERT INTO dream_schedule
            (agent_id,phase,cron,timezone,enabled,stagger_offset_s,next_run_at,breaker_state,breaker_until,breaker_reason,importance_acc,captures_acc)
        VALUES
            ('a2','light','0 4 * * *','UTC',1,10,99,'closed',NULL,NULL,0,0),
            ('a1','rem','15 1 * * *','UTC',0,25,99,'open',256,'breaker_sessions',6.5,3),
            ('a1','light','0 4 * * *','UTC',1,50,128,'closed',NULL,NULL,0,0);
        INSERT INTO dream_run
            (run_id,agent_id,phase,job_id,idempotency_key,trigger,started_at,finished_at,outcome)
        VALUES
            ('original','a1','rem','rem-dream','claim-first','manual',40,45,'completed'),
            ('same-time-later','a1','rem','rem-dream','claim-later','manual',40,49,'completed');
    ").unwrap();
    drop(legacy);

    let mut unauthorized = RawConnection::connect(engine.address());
    assert!(unauthorized.call(
        1,
        "engine.auth",
        json!({"token":engine.token(),"clientId":"dream-status-fixture"})
    )["result"]
        .is_object());
    assert_unauthorized(&unauthorized.call(2, "engine.dreams.status", json!({})));
    assert!(!directory.join("engine.sqlite").exists());

    let mut core = core_peer(&engine, home.path());
    import_dream_ledger(&mut core);
    let first = core.call(2, "engine.dreams.status", json!({"agentId":"a1"}));
    let result = &first["result"];
    assert_eq!(result["schemaVersion"], 1, "{first}");
    let agents = result["agents"].as_array().unwrap();
    assert_eq!(agents.len(), 1);
    assert_eq!(agents[0]["agentId"], "a1");
    let phase = &agents[0]["phases"][1];
    assert_eq!(agents[0]["phases"][0]["phase"], "light");
    assert_eq!(phase["phase"], "rem");
    assert_eq!(phase["nextRunAt"], Value::Null);
    assert_eq!(
        phase["breaker"],
        json!({"state":"open","until":256,"reason":"breaker_sessions"})
    );
    assert_eq!(
        phase["importance"],
        json!({"accumulated":6.5,"capturesSinceRun":3})
    );
    assert_eq!(phase["lastRun"]["runId"], "same-time-later");
    assert_eq!(phase["lastRun"]["durationMs"], 9);
    assert!(agents[0]["phases"][0]["lastRun"].is_null());
    let everyone = core.call(3, "engine.dreams.status", json!({}));
    assert_eq!(
        everyone["result"]["agents"][1]["agentId"], "a2",
        "{everyone}"
    );
    let empty = core.call(4, "engine.dreams.status", json!({"agentId":"absent"}));
    assert_eq!(empty["result"]["agents"], json!([]), "{empty}");
}

/// Install only the legacy ledger so the process must take the real import path.
fn seed_dream_ledger(home: &std::path::Path, input: &Value) -> rusqlite::Connection {
    let directory = home.join("state/dreams");
    plur1bus_engine::store::paths::secure_dir(&directory).unwrap();
    let path = directory.join("dreams.db");
    let legacy = rusqlite::Connection::open(&path).unwrap();
    plur1bus_engine::store::paths::secure_file(&path).unwrap();
    legacy
        .execute_batch(include_str!("../../plur1bus-core/src/dreams/store-v1.sql"))
        .unwrap();
    legacy.pragma_update(None, "user_version", 1).unwrap();
    for (table, rows) in [("dream_schedule", "schedules"), ("dream_run", "runs")] {
        for values in input[rows].as_array().unwrap() {
            let values = values.as_object().unwrap();
            let names = values.keys().cloned().collect::<Vec<_>>().join(",");
            let marks = vec!["?"; values.len()].join(",");
            let params = values.values().map(|value| {
                use rusqlite::types::Value as Sql;
                match value {
                    Value::Null => Sql::Null,
                    Value::String(value) => Sql::Text(value.to_owned()),
                    Value::Number(value) => value
                        .as_i64()
                        .map_or_else(|| Sql::Real(value.as_f64().unwrap()), Sql::Integer),
                    _ => panic!("unsupported value in the TypeScript ledger fixture"),
                }
            });
            legacy
                .execute(
                    &format!("INSERT INTO {table} ({names}) VALUES ({marks})"),
                    rusqlite::params_from_iter(params),
                )
                .unwrap();
        }
    }
    legacy
}

#[test]
fn dreams_import_reconciles_open_runs_and_releases_their_claims_once() {
    let _guard = process_test();
    let home = home();
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../fixtures/parity/dreams/ledger-crash.json"
    ))
    .unwrap();
    let now = fixture["now"].as_i64().unwrap().to_string();
    let engine = EngineProcess::start_with_seam_env(
        home.path(),
        "flat-embedder",
        &[("PLUR1BUS_TEST_CLOCK_MS", std::path::Path::new(&now))],
    );
    drop(seed_dream_ledger(home.path(), &fixture["input"]));
    let mut core = core_peer(&engine, home.path());
    import_dream_ledger(&mut core);
    let query = json!({"phase":"deep"});
    let first = core.call(2, "engine.dreams.log", query.clone());
    assert_eq!(first["result"], fixture["expected"]["log"], "{first}");
    let again = core.call(3, "engine.dreams.log", query);
    assert_eq!(again["result"], first["result"]);

    let native =
        rusqlite::Connection::open(home.path().join("state/dreams/engine.sqlite")).unwrap();
    let schedules: Vec<Value> = native
        .prepare("SELECT agent_id,last_run_id FROM dream_schedule ORDER BY agent_id")
        .unwrap()
        .query_map([], |row| {
            let agent: String = row.get(0)?;
            let run: String = row.get(1)?;
            Ok(json!({"agentId":agent,"lastRunId":run}))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(json!(schedules), fixture["expected"]["latest"]);
    let claims: u32 = native
        .query_row(
            "SELECT count(*) FROM dream_run WHERE idempotency_key = 'next-due' OR outcome IS NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(claims, 0);
    let original_open: u32 = rusqlite::Connection::open(home.path().join("state/dreams/dreams.db"))
        .unwrap()
        .query_row(
            "SELECT count(*) FROM dream_run WHERE outcome IS NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(json!(original_open), fixture["expected"]["reconciled"]);
}

#[test]
fn dreams_phase_transition_serializes_claims_and_scopes_receipts() {
    let _guard = process_test();
    let home = home();
    let engine = EngineProcess::start_with_seam(home.path(), "flat-embedder");
    let report = json!({"agentId":"a1","transition":{
        "kind":"begin","runId":"phase-one","phase":"deep","trigger":"manual",
        "scheduledFor":null,"idempotencyKey":"a1-deep-fixture","claim":true
    }});
    let mut unauthorized = RawConnection::connect(engine.address());
    assert!(unauthorized.call(
        1,
        "engine.auth",
        json!({"token":engine.token(),"clientId":"dream-run-fixture"})
    )["result"]
        .is_object());
    assert_unauthorized(&unauthorized.call(2, "engine.dreams.run", report.clone()));
    assert!(!home.path().join("state/dreams/engine.sqlite").exists());

    let mut core = core_peer(&engine, home.path());
    import_dream_ledger(&mut core);
    let first = core.call(2, "engine.dreams.run", report.clone());
    assert_eq!(first["result"]["claimed"], true, "{first}");
    assert_eq!(first["result"]["outcome"], Value::Null);
    assert_eq!(
        core.call(3, "engine.dreams.run", report.clone())["result"],
        first["result"]
    );

    let mut duplicate = report.clone();
    duplicate["transition"]["runId"] = json!("phase-two");
    let duplicate = core.call(4, "engine.dreams.run", duplicate);
    assert_eq!(duplicate["result"]["claimed"], false, "{duplicate}");
    let mut cross_agent = report.clone();
    cross_agent["agentId"] = json!("a2");
    let cross_agent = core.call(5, "engine.dreams.run", cross_agent);
    assert_eq!(
        cross_agent["error"]["data"]["error"], "E_NOT_FOUND",
        "{cross_agent}"
    );

    let finish = json!({"agentId":"a1","transition":{
        "kind":"finish","runId":"phase-one","outcome":"aborted","reason":"cancelled",
        "counts":{"llmSessions":1}
    }});
    let mut unowned = finish.clone();
    unowned["agentId"] = json!("a2");
    let unowned = core.call(6, "engine.dreams.run", unowned);
    assert_eq!(
        unowned["error"]["data"]["error"], "E_NOT_FOUND",
        "{unowned}"
    );
    let finished = core.call(7, "engine.dreams.run", finish.clone());
    assert_eq!(finished["result"]["outcome"], "aborted", "{finished}");
    assert_eq!(finished["result"]["claimed"], false);
    assert_eq!(finished["result"]["counts"], json!({"llmSessions":1}));
    assert_eq!(
        core.call(8, "engine.dreams.run", finish)["result"],
        finished["result"]
    );

    let mut retry = report;
    retry["transition"]["runId"] = json!("phase-retry");
    let retry = core.call(9, "engine.dreams.run", retry);
    assert_eq!(retry["result"]["claimed"], true, "{retry}");

    let pid_file = home.path().join("run/core.pid");
    fs::write(
        &pid_file,
        format!(
            "{} 00000000-0000-4000-8000-000000000082\n",
            std::process::id()
        ),
    )
    .unwrap();
    let recovered = core.call(
        10,
        "engine.dreams.run",
        json!({"agentId":"a1","transition":{
            "kind":"begin","runId":"new-core-phase","phase":"deep","trigger":"manual",
            "idempotencyKey":"a1-deep-fixture","claim":true
        }}),
    );
    assert_eq!(recovered["result"]["claimed"], true, "{recovered}");
    let interrupted = core.call(11, "engine.dreams.log", json!({"runId":"phase-retry"}));
    assert_eq!(
        interrupted["result"]["runs"][0]["outcome"], "aborted",
        "{interrupted}"
    );
    assert_eq!(interrupted["result"]["runs"][0]["reason"], "crashed");
    assert_eq!(interrupted["result"]["runs"][0]["claimed"], false);
}

#[test]
fn dreams_completion_updates_only_a_claimed_run_and_resets_its_signals() {
    let _guard = process_test();
    let home = home();
    let engine = EngineProcess::start_with_seam(home.path(), "flat-embedder");
    let mut core = core_peer(&engine, home.path());
    import_dream_ledger(&mut core);
    let native =
        rusqlite::Connection::open(home.path().join("state/dreams/engine.sqlite")).unwrap();
    native.execute_batch(
        "INSERT INTO dream_schedule (agent_id, phase, cron, timezone, importance_acc, captures_acc)
         VALUES ('a1','deep','0 1 * * *','UTC',5.5,7), ('a1','rem','0 2 * * *','UTC',2.5,3);",
    ).unwrap();
    let begin = |run_id: &str, key: &str| {
        json!({"agentId":"a1","transition":{
            "kind":"begin","runId":run_id,"phase":"deep","trigger":"manual","idempotencyKey":key,"claim":true,
        }})
    };
    let signal = || {
        native.query_row(
        "SELECT importance_acc, captures_acc FROM dream_schedule WHERE agent_id='a1' AND phase='deep'", [],
        |row| Ok((row.get::<_, f64>(0)?, row.get::<_, i32>(1)?)),
    ).unwrap()
    };
    let invalid_key = core.call(2, "engine.dreams.run", begin("invalid-key", "key#owner"));
    assert_eq!(
        invalid_key["error"]["data"]["error"], "E_INVALID_PARAMS",
        "{invalid_key}"
    );
    let claimed = core.call(3, "engine.dreams.run", begin("claimed", "key"));
    assert_eq!(claimed["result"]["claimed"], true, "{claimed}");
    let duplicate = core.call(4, "engine.dreams.run", begin("duplicate", "key"));
    assert_eq!(duplicate["result"]["claimed"], false, "{duplicate}");
    let finish = |run_id: &str, counts: Value| {
        json!({"agentId":"a1","transition":{
            "kind":"finish","runId":run_id,"outcome":"completed","counts":counts,
        }})
    };
    let refused = core.call(5, "engine.dreams.run", finish("duplicate", json!({})));
    assert_eq!(refused["error"]["data"]["error"], "E_CONFLICT", "{refused}");
    let excess = (0..65)
        .map(|i| (format!("stat{i}"), json!(i)))
        .collect::<serde_json::Map<_, _>>();
    let invalid = core.call(
        6,
        "engine.dreams.run",
        finish("claimed", Value::Object(excess)),
    );
    assert_eq!(
        invalid["error"]["data"]["error"], "E_INVALID_PARAMS",
        "{invalid}"
    );
    assert_eq!(signal(), (5.5, 7));
    let done = core.call(
        7,
        "engine.dreams.run",
        finish("claimed", json!({"check":1})),
    );
    assert_eq!(done["result"]["outcome"], "completed", "{done}");
    assert_eq!(signal(), (0.0, 0));
    let other: f64 = native
        .query_row(
            "SELECT importance_acc FROM dream_schedule WHERE agent_id='a1' AND phase='rem'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(other, 2.5);
}

#[test]
fn dreams_phase_records_candidate_gates_and_replays_preparation() {
    let _guard = process_test();
    let home = home();
    let now = 1_791_244_800_000_i64;
    let time = now.to_string();
    let engine = EngineProcess::start_with_seam_env(
        home.path(),
        "flat-embedder",
        &[("PLUR1BUS_TEST_CLOCK_MS", std::path::Path::new(&time))],
    );
    let mut core = core_peer(&engine, home.path());
    import_dream_ledger(&mut core);
    let begun = core.call(
        2,
        "engine.dreams.run",
        json!({"agentId":"a1","transition":{
            "kind":"begin","runId":"phase-candidates","phase":"deep","trigger":"manual",
            "idempotencyKey":"a1-candidates-fixture","claim":true
        }}),
    );
    assert_eq!(begun["result"]["claimed"], true, "{begun}");
    let request = json!({"agentId":"a1","transition":{
        "kind":"prepare-candidates","runId":"phase-candidates","observations":[
            {"content":"café", "memoryId":"older", "recalls":0, "uniqueQueries":0},
            {"content":"  cafe\u{0301}\u{00a0}", "memoryId":"eligible", "recalls":3, "uniqueQueries":3,"score":0.75},
            {"content":"unobserved", "memoryId":"fallback", "createdAt":0,"importance":1}
        ]
    }});
    let mut other = request.clone();
    other["agentId"] = json!("a2");
    let other = core.call(3, "engine.dreams.run", other);
    assert_eq!(other["error"]["data"]["error"], "E_NOT_FOUND", "{other}");

    let first = core.call(4, "engine.dreams.run", request.clone());
    assert_eq!(
        first["result"]["counts"],
        json!({"candidates":2,"deduped":1,"expired":0,"rejected":1}),
        "{first}"
    );
    assert_eq!(first["result"]["eligible"].as_array().unwrap().len(), 1);
    assert_eq!(first["result"]["eligible"][0]["memoryId"], "eligible");
    assert_eq!(
        core.call(5, "engine.dreams.run", request.clone())["result"],
        first["result"]
    );
    let mut contradictory = request.clone();
    contradictory["transition"]["observations"][1]["recalls"] = json!(0);
    let contradictory = core.call(6, "engine.dreams.run", contradictory);
    assert_eq!(
        contradictory["error"]["data"]["error"], "E_CONFLICT",
        "{contradictory}"
    );

    let closed = core.call(
        7,
        "engine.dreams.run",
        json!({"agentId":"a1","transition":{
            "kind":"finish","runId":"phase-candidates","outcome":"completed","counts":{"jobs":3}
        }}),
    );
    assert_eq!(closed["result"]["outcome"], "completed", "{closed}");
    let after = core.call(8, "engine.dreams.run", request);
    assert_eq!(after["error"]["data"]["error"], "E_CONFLICT", "{after}");

    let native =
        rusqlite::Connection::open(home.path().join("state/dreams/engine.sqlite")).unwrap();
    assert_eq!(
        native
            .query_row(
                "SELECT count(*) FROM dream_candidate_preparation",
                [],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
    let raw: String = native
        .query_row(
            "SELECT decision_json FROM dream_candidate WHERE recalls = 0 AND state = 'shortlisted'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let diagnostic: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(diagnostic["rejectedBy"], "utility");
    assert_eq!(diagnostic["fallback"]["eligible"], true);
    assert_eq!(diagnostic["promote"], false);
    native
        .execute(
            "UPDATE dream_candidate SET expires_at=?1 WHERE recalls=3",
            [now],
        )
        .unwrap();
    let expiry_run = core.call(
        9,
        "engine.dreams.run",
        json!({"agentId":"a1","transition":{
            "kind":"begin","runId":"phase-expiry","phase":"light","trigger":"manual",
            "idempotencyKey":"a1-expiry-fixture","claim":true
        }}),
    );
    assert_eq!(expiry_run["result"]["claimed"], true, "{expiry_run}");
    let expiry = core.call(
        10,
        "engine.dreams.run",
        json!({"agentId":"a1","transition":{
            "kind":"prepare-candidates","runId":"phase-expiry","observations":[
                {"content":"light candidate", "memoryId":"no-promotion", "recalls":3, "uniqueQueries":3, "score":1}
            ]
        }}),
    );
    assert_eq!(expiry["result"]["counts"]["expired"], 1, "{expiry}");
    assert_eq!(expiry["result"]["eligible"], json!([]), "{expiry}");
    let raw: String = native
        .query_row(
            "SELECT decision_json FROM dream_candidate WHERE recalls=3 AND state='expired'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let expired: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(expired, json!({"gate":"expiry","passed":false,"at":now}));
}

#[test]
fn dreams_status_replays_the_typescript_durable_projection() {
    let _guard = process_test();
    let home = home();
    let engine = EngineProcess::start_with_seam(home.path(), "flat-embedder");
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../fixtures/parity/dreams/ledger-status.json"
    ))
    .unwrap();
    drop(seed_dream_ledger(home.path(), &fixture["input"]));
    let mut core = core_peer(&engine, home.path());
    import_dream_ledger(&mut core);
    let status = core.call(2, "engine.dreams.status", json!({}));
    assert_eq!(status["result"], fixture["expected"], "{status}");
}

/// The engine installs no logger: what fails while it serves reaches the operator through the
/// content-free records on stderr. No core listens for the engine's host requests here, so the
/// capture's identity lookup fails and the turn is not stored.
#[test]
fn a_failed_capture_is_named_on_stderr() {
    let _serial = process_test();
    let home = first_write_home(false);
    let mut engine = EngineProcess::start_with_seam(home.path(), "flat-embedder");
    let mut peer = core_peer(&engine, home.path());
    let (_, method, params, _) = first_writes().remove(1);
    let reply = peer.call(2, method, params);
    let id = reply["result"]["id"].as_str().expect("capture receipt");
    peer.set_read_timeout(Duration::from_secs(10));
    let settled = call_skipping_events(
        &mut peer,
        3,
        "engine.capture.wait",
        &json!({"id":id,"timeoutMs":9_000}),
    );
    assert_eq!(settled["result"]["stored"], 0, "{settled}");
    drop(peer);
    engine.close_stdin();
    assert!(engine.wait_for_exit().success());
    let stderr = engine.stderr();
    let failed = stderr
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|record| record["event"] == "engine.capture.failed")
        .unwrap_or_else(|| panic!("no capture record; {settled}; stderr: {stderr}"));
    assert_eq!(failed["source"]["id"], "engine");
    assert_eq!(failed["attrs"]["operation"], "capture-pipeline", "{failed}");
    assert_eq!(failed["attrs"]["reason"], "host-failure", "{failed}");
    for private in ["blue labels", "parity-direct", "lancedb"] {
        assert!(!stderr.contains(private), "{private}: {stderr}");
    }
}
