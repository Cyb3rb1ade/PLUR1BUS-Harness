//! A held Core that misses one call deadline is asked again; a refusal and a Core that stays silent still fail.
use super::super::{child, Log};
use super::tests::fixture;
use super::*;
use crate::supervisor::import_records as records;

/// Speaks just enough of the Core's protocol. `mode` says what happens to the first status calls; every status call
/// leaves one line in `calls`.
const HELD_CORE: &str = r#"
const net = require("net"), fs = require("fs");
const [address, calls, mode] = process.argv.slice(1);
let asked = 0;
net.createServer(socket => {
  let text = "";
  socket.on("error", () => {});
  socket.on("data", bytes => {
    text += bytes;
    for (let end; (end = text.indexOf("\n")) >= 0;) {
      const { id, method, params } = JSON.parse(text.slice(0, end));
      text = text.slice(end + 1);
      const send = answer => socket.write(JSON.stringify({ jsonrpc: "2.0", id, ...answer }) + "\n");
      const run = { runId: params.runId, completed: 0 };
      if (method === "core.auth") send({ result: { contract: "1.4.1", rpc: "1.12.0", instanceId: "fixture", pid: process.pid } });
      if (method === "core.status") send({ result: { process: { state: "ready" } } });
      if (method === "admin.import.runtime.complete") send({ result: { ...run, state: "pending" } });
      if (method === "core.shutdown") process.exit(0);
      if (method !== "admin.import.runtime.status") continue;
      fs.appendFileSync(calls, "status\n");
      asked++;
      if (mode === "refuse") send({ error: { code: -32000, message: "changed", data: { error: "E_CONFLICT", reason: "import-job-changed" } } });
      else if (mode === "miss-one" && asked > 1) send({ result: { ...run, state: "completed", restartRequired: false } });
    }
  });
}).listen(address);
process.stdin.resume();
process.stdin.on("end", () => process.exit(0));
"#;

/// Whether the held runtime completed, how often its status was asked, and the supervisor's log.
fn complete_against(mode: &str) -> (bool, usize, String) {
    let (_temp, layout, mut shared, job) = fixture();
    records::directory(&layout, &["logs"]).unwrap();
    records::directory(&layout, &["run"]).unwrap();
    Arc::get_mut(&mut shared).unwrap().log = Log::open(&layout, 1 << 20, 1);
    std::fs::write(layout.core_token(), "a".repeat(64)).unwrap();
    let address = core_address(
        &layout.home,
        if cfg!(windows) { "windows" } else { "posix" },
    );
    let calls = layout.home.join("status-calls");
    let node = crate::supervisor::spawn_secrets::executable(std::path::Path::new("node"))
        .expect("the pinned Node prerequisite must be installed");
    let monitor = child::Monitor::start(
        shared.clone(),
        &layout,
        Role::core(),
        child::ChildSpec {
            role: "core".into(),
            program: node,
            args: vec![
                "-e".into(),
                HELD_CORE.into(),
                address.into(),
                calls.clone().into(),
                mode.into(),
            ],
            env: Vec::new(),
            cwd: None,
        },
    );
    let mut monitors = Monitors::from([("core".into(), monitor)]);
    let result = complete_runtime(
        &shared,
        &layout,
        "token",
        &mut monitors,
        &job,
        Instant::now() + Duration::from_secs(60),
    );
    monitors
        .get_mut("core")
        .unwrap()
        .stop(Duration::from_secs(1));
    let asked = std::fs::read_to_string(calls).unwrap().lines().count();
    let log = std::fs::read_to_string(layout.log_file("supervisor")).unwrap();
    (result.is_ok(), asked, log)
}

#[test]
fn a_held_core_that_misses_one_status_deadline_still_completes() {
    let (completed, asked, log) = complete_against("miss-one");
    assert!(completed, "one late answer must not undo the import: {log}");
    assert_eq!(asked, 2);
    assert!(log.contains(r#""cause":"call-timeout""#), "{log}");
}

#[test]
fn a_refused_status_fails_at_once_and_names_the_refusal() {
    let (completed, asked, log) = complete_against("refuse");
    assert!(!completed);
    assert_eq!(asked, 1, "a refusal is an answer and is not asked again");
    assert!(log.contains(r#""cause":"import-job-changed""#), "{log}");
}

#[test]
fn a_held_core_that_never_answers_its_status_fails_after_the_last_retry() {
    let (completed, asked, log) = complete_against("silent");
    assert!(!completed);
    assert_eq!(asked, 1 + RUNTIME_CALL_RETRIES, "{log}");
}
