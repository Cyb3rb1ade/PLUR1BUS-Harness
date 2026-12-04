//! The audit chain across languages (P4-K K2, plan P4-21): the Rust core's sink (`plur1bus_core::audit::ChainSink`, over
//! `plur1bus-audit`) writes, the TypeScript verifier reads (`tests/core-parity/audit-chain-driver.ts`), the TypeScript core
//! appends to the same file, and the Rust sink appends after it. The chain stays one verified chain and no secret-keyed
//! value reaches it. Needs Node (`PLUR1BUS_NODE` or `node` on PATH) with the workspace's TypeScript sources.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use plur1bus_core::audit::ChainSink;
use plur1bus_core::rbac::audit::{detail_redactor, AuditEvent, AuditSink};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn driver(command: &str, dir: &Path) -> Value {
    let node = std::env::var_os("PLUR1BUS_NODE").unwrap_or_else(|| "node".into());
    let output = Command::new(&node)
        .current_dir(root())
        .args([
            "--experimental-strip-types",
            "--conditions=source",
            "--no-warnings=ExperimentalWarning",
            "tests/core-parity/audit-chain-driver.ts",
            command,
        ])
        .arg(dir)
        .output()
        .unwrap_or_else(|e| {
            panic!("could not run Node {node:?}: {e}. Install Node and run `pnpm test:prep`.")
        });
    assert!(
        output.status.success(),
        "audit-chain-driver {command}: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn event(at: i64, action: &str, detail: Vec<(&str, Value)>) -> AuditEvent {
    AuditEvent {
        at,
        user: "christian".into(),
        host: "h1".into(),
        action: action.into(),
        target: "tool:fs.read".into(),
        detail: detail.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
    }
}

#[test]
fn the_typescript_verifier_accepts_a_chain_the_rust_sink_writes_and_both_writers_share_it() {
    let redactor = detail_redactor().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut sink = ChainSink::new(
        dir.path().to_path_buf(),
        "core",
        "h1",
        "plur1bus-core",
        &redactor,
    );
    sink.append(&event(
        1,
        "policy.decision",
        vec![("rule", json!("approval-class")), ("über", json!("✓ 😀"))],
    ))
    .unwrap();
    sink.append(&event(
        2,
        "policy.decision",
        vec![("apiKey", json!("not-a-real-key-value")), ("n", json!(1.5))],
    ))
    .unwrap();

    let first = driver("verify", dir.path());
    assert_eq!(first["result"]["ok"], true, "{first}");
    assert_eq!(first["result"]["records"], 2);
    assert_eq!(first["result"]["anchor"]["status"], "match");
    assert_eq!(first["records"][0]["detail"]["über"], "✓ 😀");
    assert!(
        !first.to_string().contains("not-a-real-key-value"),
        "the secret-keyed value is redacted"
    );

    driver("append", dir.path());
    sink.append(&event(4, "grant.used", vec![("grantId", json!("g9"))]))
        .unwrap();
    let last = driver("verify", dir.path());
    assert_eq!(last["result"]["ok"], true, "{last}");
    assert_eq!(last["result"]["records"], 4);
    assert_eq!(last["result"]["lastSeq"], 4);
    let actions: Vec<&str> = last["records"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["action"].as_str().unwrap())
        .collect();
    assert_eq!(
        actions,
        [
            "policy.decision",
            "policy.decision",
            "grant.created",
            "grant.used"
        ]
    );
}

#[test]
fn copied_chain_survives_writer_restart_and_verifiers_agree() {
    use plur1bus_audit::chain::{self, verify};
    const CHILD: &str = "PLUR1BUS_TEST_COPIED_CHAIN_WRITER";
    if let Some(dir) = std::env::var_os(CHILD) {
        let actor = chain::Actor {
            user: "fixture",
            host: "other-host",
            writer: "cli",
        };
        chain::append(
            Path::new(&dir),
            &actor,
            &json!({"action":"fixture", "actor":{"user":"fixture","host":"other-host"}}),
        )
        .unwrap();
        return;
    }
    let original = tempfile::tempdir().unwrap();
    let copy = tempfile::tempdir().unwrap();
    let append = |dir: &Path| {
        assert!(Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "copied_chain_survives_writer_restart_and_verifiers_agree"
            ])
            .env(CHILD, dir)
            .status()
            .unwrap()
            .success());
    };
    let compare = |dir: &Path| {
        let ts = driver("profile", dir);
        let native = verify::read(dir, None).unwrap();
        assert_eq!(native, ts);
        native
    };
    append(original.path());
    driver("append", original.path());
    assert_eq!(compare(original.path())["records"], 2);
    for entry in std::fs::read_dir(original.path()).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), copy.path().join(entry.file_name())).unwrap();
    }
    driver("append", copy.path());
    append(copy.path());
    assert_eq!(compare(copy.path())["records"], 4);
    let active = copy.path().join(chain::ACTIVE);
    let good = std::fs::read_to_string(&active).unwrap();
    let lines: Vec<_> = good.lines().collect();
    for (bytes, code) in [
        (format!("{}\n", lines[..3].join("\n")), "truncated"),
        (format!("{good}torn"), "torn-tail"),
        (format!("{good}{}\n", lines[0]), "hash-mismatch"),
        (good.replacen("fixture", "changed", 1), "hash-mismatch"),
    ] {
        std::fs::write(&active, bytes).unwrap();
        let result = compare(copy.path());
        assert_eq!(result["findings"][0]["code"], code);
    }
    std::fs::write(&active, good).unwrap();
    std::fs::write(
        copy.path().join(chain::ANCHOR),
        json!({"v":1,"seq":4,"hash":chain::GENESIS}).to_string(),
    )
    .unwrap();
    assert_eq!(
        compare(copy.path())["findings"][0]["code"],
        "anchor-mismatch"
    );
}

#[test]
fn verification_charges_bytes_and_entries_across_files_at_the_exact_limits() {
    use plur1bus_audit::chain::{self, verify};
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("audit-chain.lock"), []).unwrap();
    let rotated = root.join("audit-chain.0000000001.jsonl");
    let active = root.join(chain::ACTIVE);
    fs::write(&rotated, b"\n").unwrap();
    fs::write(&active, vec![b' '; verify::MAX_BYTES - 1]).unwrap();
    assert!(verify::read(root, None).is_ok(), "exact byte budget");
    fs::write(&active, vec![b' '; verify::MAX_BYTES]).unwrap();
    let mut cursor = verify::Verification::new(root, None);
    assert!(
        cursor.step().unwrap().is_none(),
        "must yield at the byte limit"
    );
    assert_eq!(cursor.step().unwrap().unwrap()["findingsTotal"], 2);
    fs::write(&active, vec![b'\n'; verify::MAX_ENTRIES - 1]).unwrap();
    assert_eq!(
        verify::read(root, None).unwrap()["findingsTotal"],
        verify::MAX_ENTRIES
    );
    fs::write(&active, vec![b'\n'; verify::MAX_ENTRIES]).unwrap();
    let mut cursor = verify::Verification::new(root, None);
    assert!(
        cursor.step().unwrap().is_none(),
        "must yield at the entry limit"
    );
    assert_eq!(
        cursor.step().unwrap().unwrap()["findingsTotal"],
        verify::MAX_ENTRIES + 1
    );
}

#[test]
fn archived_eras_pins_and_noncanonical_sequences_have_explicit_profiles() {
    use plur1bus_audit::chain::{self, verify};
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let profile = || driver("profile", root);
    assert_eq!(profile(), verify::read(root, None).unwrap());
    driver("append", root);
    let active = root.join(chain::ACTIVE);
    let anchor = root.join(chain::ANCHOR);
    fs::rename(&active, root.join("audit-chain.0000000001.jsonl")).unwrap();
    driver("append", root);
    let first = fs::read_to_string(root.join("audit-chain.0000000001.jsonl")).unwrap();
    let pin = chain::hash_line(first.trim_end());
    let expected = profile();
    assert_eq!(verify::read(root, Some((1, &pin))).unwrap(), expected);
    fs::write(&anchor, "{}").unwrap();
    let actor = chain::Actor {
        user: "fixture",
        host: "h",
        writer: "cli",
    };
    chain::reanchor(root, &actor, "test", false).unwrap();
    let result = profile();
    assert_eq!(verify::read(root, None).unwrap(), result);
    assert_eq!(result["previousChains"][0]["announced"], true);
    assert_eq!(result["previousChains"][0]["anchor"]["status"], "invalid");

    // Preserve the established parser verdicts of the two systems; this case is reported to the controller.
    let bytes = fs::read_to_string(&active)
        .unwrap()
        .replace(r#""seq":1"#, r#""seq":1.0"#);
    fs::write(&active, &bytes).unwrap();
    fs::write(
        anchor,
        json!({"v":1,"seq":1,"hash":chain::hash_line(bytes.trim_end())}).to_string(),
    )
    .unwrap();
    assert_eq!(profile()["ok"], true);
    assert_eq!(
        verify::read(root, None).unwrap()["findings"][0]["code"],
        "line-malformed"
    );
}

#[test]
fn rust_writer_waits_for_the_typescript_writer_transaction() {
    use plur1bus_audit::chain::{self, Actor};
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    let dir = tempfile::tempdir().unwrap();
    let mut child =
        Command::new(std::env::var_os("PLUR1BUS_NODE").unwrap_or_else(|| "node".into()))
            .current_dir(root())
            .args([
                "--experimental-strip-types",
                "--conditions=source",
                "tests/core-parity/audit-chain-driver.ts",
                "hold",
            ])
            .arg(dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert_eq!(line.trim(), "held");
    let actor = Actor {
        user: "fixture",
        host: "h",
        writer: "cli",
    };
    let blocked = chain::append(dir.path(), &actor, &json!({}));
    drop(child.stdin.take());
    assert!(child.wait().unwrap().success());
    assert_eq!(
        chain::refusal_reason(&blocked.unwrap_err()),
        Some("lock-timeout")
    );
    assert!(!dir.path().join(chain::ACTIVE).exists());
    chain::append(dir.path(), &actor, &json!({})).unwrap();
    assert_eq!(driver("profile", dir.path())["ok"], true);
}

#[test]
fn orphaned_evidence_requires_the_writer_to_restore_its_lock() {
    use plur1bus_audit::chain::verify;
    let dir = tempfile::tempdir().unwrap();
    driver("append", dir.path());
    let lock = dir.path().join("audit-chain.lock");
    std::fs::remove_file(&lock).unwrap();
    assert!(verify::read(dir.path(), None).is_err());
    assert!(!lock.exists());
    let legacy = driver("profile", dir.path());
    assert_eq!(legacy["ok"], true);
    assert_eq!(verify::read(dir.path(), None).unwrap(), legacy);
}

#[test]
fn large_intact_chain_matches_typescript_across_both_budgets_and_a_writer_commit() {
    use plur1bus_audit::chain::{self, verify};
    use std::{
        fs,
        io::{BufWriter, Write},
    };
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("audit-chain.lock"), []).unwrap();
    let mut out = BufWriter::new(fs::File::create(root.join(chain::ACTIVE)).unwrap());
    let mut hash = "0".repeat(64);
    let count = verify::MAX_ENTRIES + 2;
    let padding = "a".repeat(480);
    let mut pin = String::new();
    for seq in 1..=count {
        let row =
            json!({"seq":seq,"prev":hash,"rec":{"action":"fixture", "detail":padding}}).to_string();
        writeln!(out, "{row}").unwrap();
        hash = chain::hash_line(&row);
        if seq == 7 {
            pin = hash.clone();
        }
    }
    drop(out);
    assert!(root.join(chain::ACTIVE).metadata().unwrap().len() > verify::MAX_BYTES as u64);
    fs::write(
        root.join(chain::ANCHOR),
        json!({"v":1,"seq":count,"hash":hash}).to_string(),
    )
    .unwrap();
    let expected = driver("profile", root);
    assert_eq!(expected["ok"], true);
    assert_eq!(expected["records"], count);
    assert_eq!(verify::read(root, Some((7, &pin))).unwrap(), expected);
    let wrong = verify::read(root, Some((7, chain::GENESIS))).unwrap();
    assert_eq!(
        wrong["findings"][0],
        json!({"code":"pin-mismatch","file":chain::ACTIVE,"line":7,"seq":7})
    );
    let mut reader = verify::Verification::new(root, None);
    assert!(reader.step().unwrap().is_none());
    // The real TS writer can obtain its lock, rotate the full file and advance the anchor.
    driver("append", root);
    assert!(verify::restart_required(&reader.step().unwrap_err()));
    let final_profile = verify::read(root, None).unwrap();
    assert_eq!(final_profile, driver("profile", root));
    assert_eq!(final_profile["records"], count + 1);
}

#[test]
fn cursor_detects_rotation_replacement_and_changes_to_an_already_read_prefix() {
    use plur1bus_audit::chain::{self, verify};
    use std::{fs, io::Write};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("audit-chain.lock"), []).unwrap();
    let active = root.join(chain::ACTIVE);
    let original = vec![b'\n'; verify::MAX_ENTRIES + 1];
    let begin = || {
        fs::write(&active, &original).unwrap();
        let mut reader = verify::Verification::new(root, None);
        assert!(reader.step().unwrap().is_none());
        reader
    };
    let mut reader = begin();
    fs::rename(&active, root.join("audit-chain.0000000001.jsonl")).unwrap();
    assert!(verify::restart_required(&reader.step().unwrap_err()));
    fs::rename(root.join("audit-chain.0000000001.jsonl"), &active).unwrap();

    let mut reader = begin();
    fs::rename(&active, root.join("old-active")).unwrap();
    fs::write(&active, &original).unwrap();
    assert!(verify::restart_required(&reader.step().unwrap_err()));

    let mut reader = begin();
    fs::OpenOptions::new()
        .write(true)
        .open(&active)
        .unwrap()
        .write_all(b" ")
        .unwrap();
    assert!(verify::restart_required(&reader.step().unwrap_err()));

    let mut reader = begin();
    // A longer file can have different old bytes too. A retained clean prefix alone cannot certify it.
    fs::OpenOptions::new()
        .write(true)
        .open(&active)
        .unwrap()
        .write_all(b" ")
        .unwrap();
    fs::OpenOptions::new()
        .append(true)
        .open(&active)
        .unwrap()
        .write_all(b"\n")
        .unwrap();
    assert!(verify::restart_required(&reader.step().unwrap_err()));
    let updated = verify::read(root, None).unwrap();
    assert_eq!(updated["findingsTotal"], verify::MAX_ENTRIES + 1);
    assert_eq!(updated, driver("profile", root));
}
