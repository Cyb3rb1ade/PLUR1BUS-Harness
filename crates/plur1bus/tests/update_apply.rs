//! `plur1bus update` (apply), `update --rollback`, `update status` and the `daemon start` recovery hook (M8, D78).
//! Hermetic: the "binary" the update swaps is a native fixture executable (`PLUR1BUS_UPDATE_TARGET_BIN`, test internals), the feed
//! is a local file signed with a throwaway minisign key, the service manager is the recording fake
//! (`PLUR1BUS_SERVICE_FAKE`), user directories are temporary. Native fixtures use the existing Rust toolchain.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// Native executable bytes, compiled once per suite with the already-required toolchain.
fn fixture_binary(new: bool) -> &'static [u8] {
    static BINARIES: std::sync::OnceLock<[Vec<u8>; 2]> = std::sync::OnceLock::new();
    let binaries = BINARIES.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("fixture.rs");
        fs::write(&source, r##"
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let version = if cfg!(fixture_new) { "0.2.0" } else { "0.1.0" };
    if args.iter().any(|a| a == "--version") { println!("plur1bus {version}"); return; }
    if !cfg!(fixture_new) { return; }
    let has = |a: &str, b: &str| args.windows(2).any(|w| w[0] == a && w[1] == b);
    if has("daemon", "start") { println!("{}", r#"{"started":true}"#); }
    else if has("daemon", "status") { println!("{}", r#"{"children":[{"kind":"core","process":{"state":"ready"}}]}"#); }
    else if has("1staid", "check") {
        let root = std::env::var_os("PLUR1BUS_FIXTURE_UPDATE_ROOT").expect("fixture root");
        if std::path::Path::new(&root).join("gate-fail").exists() {
            println!("{}", r#"{"ok":false,"checks":[{"id":"runtime.core","status":"fail"}]}"#);
            std::process::exit(1);
        }
        println!("{}", r#"{"ok":true,"checks":[]}"#);
    }
}
"##).unwrap();
        [false, true].map(|new| {
            let name = if cfg!(windows) { "fixture.exe" } else { "fixture" };
            let out = dir.path().join(name);
            let mut command = Command::new("rustc");
            command.args(["--edition=2024", "--crate-name", "update_fixture"]);
            if new { command.args(["--cfg", "fixture_new"]); }
            let result = command.arg(&source).arg("-o").arg(&out).output().unwrap();
            assert!(result.status.success(), "fixture compilation: {}", String::from_utf8_lossy(&result.stderr));
            fs::read(out).unwrap()
        })
    });
    &binaries[usize::from(new)]
}

fn sha(b: &[u8]) -> String {
    format!("{:x}", Sha256::digest(b))
}

struct Env {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
    /// The binary the update swaps (a script).
    target: PathBuf,
}

const HOST: &str = if cfg!(target_os = "windows") {
    if cfg!(target_arch = "aarch64") {
        "win-arm64"
    } else {
        "win-x64"
    }
} else if cfg!(target_arch = "aarch64") && cfg!(target_os = "macos") {
    "darwin-arm64"
} else if cfg!(target_arch = "aarch64") {
    "linux-arm64"
} else if cfg!(target_os = "macos") {
    "darwin-arm64"
} else {
    "linux-x64"
};

fn env() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    let home = root.join("h");
    fs::create_dir_all(home.join("runtime/core")).unwrap();
    fs::create_dir_all(root.join("fake")).unwrap();
    fs::create_dir_all(root.join("user")).unwrap();
    fs::write(home.join("runtime/core/core.js"), "old core").unwrap();
    fs::write(home.join("config.json"), "{\"engine\":{}}\n").unwrap();
    let target = root.join(if cfg!(windows) {
        "plur1bus-installed.exe"
    } else {
        "plur1bus-installed"
    });
    fs::write(&target, fixture_binary(false)).unwrap();
    fs::write(tools_path(&target), b"old tools").unwrap();
    let h = "a".repeat(64);
    let manifest = json!({
        "schemaVersion": 1, "installedAt": 1, "updatedAt": 1, "channel": "stable", "target": HOST,
        "binary": { "version": "0.1.0", "sha256": sha(fixture_binary(false)) },
        "node": { "version": "24.21.0", "archiveSha256": h, "binarySha256": h, "path": "/n" },
        "core": { "version": "0.1.0", "contract": "1.9.0", "rpc": "1.3.0", "sha256": null, "source": "local" },
        "modules": [], "skills": [],
    });
    fs::write(
        home.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    Env {
        _tmp: tmp,
        root,
        home,
        target,
    }
}

struct Feed {
    path: PathBuf,
    pubkey: String,
    binary: PathBuf,
    tools: PathBuf,
}

/// Writes the new binary, a core payload and a signed `stable.json` (0.2.0) into `<root>/feed`.
fn feed(e: &Env, with_core: bool) -> Feed {
    feed_options(e, with_core, true)
}

fn feed_options(e: &Env, with_core: bool, with_tools: bool) -> Feed {
    let dir = e.root.join("feed");
    fs::create_dir_all(&dir).unwrap();
    let script = fixture_binary(true);
    let binary = dir.join(if cfg!(windows) {
        "plur1bus-new.exe"
    } else {
        "plur1bus-new"
    });
    fs::write(&binary, script).unwrap();
    let tools = dir.join("tools-new");
    fs::write(&tools, b"new tools").unwrap();
    let mut native = json!({
        "binary": { HOST: { "url": binary.to_string_lossy(), "sha256": sha(script) } },
        "tools": { HOST: { "url": tools.to_string_lossy(), "sha256": sha(b"new tools") } },
        "core": { "version": "0.1.0", "contract": "1.9.0", "rpc": "1.3.0",
                  "payload": { HOST: { "url": "https://example.invalid/core.tar.gz", "sha256": "a".repeat(64) } } },
        "node": { "version": "24.21.0" },
        "modules": [],
        "configSchemaVersion": 1,
    });
    if with_core {
        let src = dir.join("core-src");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("core.js"), "new core").unwrap();
        let tar = dir.join("core.tar.gz");
        let mut b = tar::Builder::new(flate2::write::GzEncoder::new(
            fs::File::create(&tar).unwrap(),
            flate2::Compression::fast(),
        ));
        b.append_dir_all(".", &src).unwrap();
        b.into_inner().unwrap().finish().unwrap();
        native["core"] = json!({ "version": "0.2.0", "contract": "1.10.0", "rpc": "1.3.0",
            "payload": { HOST: { "url": tar.to_string_lossy(), "sha256": sha(&fs::read(&tar).unwrap()) } } });
    }
    if !with_tools {
        native.as_object_mut().unwrap().remove("tools");
    }
    let doc = json!({
        "version": "0.2.0", "channel": "stable", "kind": "minor", "security": false,
        "minFromVersion": "0.1.0", "notes": { "en": "test release" }, "native": native,
    });
    let bytes = serde_json::to_vec(&doc).unwrap();
    let path = dir.join("stable.json");
    fs::write(&path, &bytes).unwrap();
    let kp = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
    let sig = minisign::sign(
        Some(&kp.pk),
        &kp.sk,
        &bytes[..],
        Some("update test"),
        Some("TEST ONLY"),
    )
    .unwrap();
    fs::write(dir.join("stable.json.minisig"), sig.into_string()).unwrap();
    Feed {
        path,
        pubkey: kp.pk.to_base64(),
        binary,
        tools,
    }
}

fn cmd(e: &Env, f: Option<&Feed>, args: &[&str]) -> Command {
    cmd_of(&assert_cmd::cargo::cargo_bin("plur1bus"), e, f, args)
}

fn cmd_of(program: &Path, e: &Env, f: Option<&Feed>, args: &[&str]) -> Command {
    let mut c = Command::new(program);
    c.arg("--json")
        .arg("--home")
        .arg(&e.home)
        .args(args)
        .env("HOME", e.root.join("user"))
        .env("USERPROFILE", e.root.join("user"))
        .env("LOCALAPPDATA", e.root.join("user/AppData/Local"))
        .env("PLUR1BUS_FIXTURE_UPDATE_ROOT", &e.root)
        .env("PLUR1BUS_ALLOW_TEST_INTERNALS", "1")
        .env("PLUR1BUS_SERVICE_FAKE", e.root.join("fake"))
        .env("PLUR1BUS_UPDATE_TARGET_BIN", &e.target)
        .env("PLUR1BUS_UPDATE_GATE_TIMEOUT_MS", "1500")
        .env_remove("PLUR1BUS_CONTAINER")
        .env_remove("PLUR1BUS_TEST_UPDATE_KILL_AT")
        .env_remove("PLUR1BUS_TEST_RELEASE_PUBKEY")
        .stdin(Stdio::null());
    if let Some(f) = f {
        c.env("PLUR1BUS_TEST_RELEASE_PUBKEY", &f.pubkey)
            .args(["--manifest", f.path.to_str().unwrap()]);
    }
    c
}

fn run(c: &mut Command) -> (i32, Value) {
    let o: Output = c.output().unwrap();
    let text = String::from_utf8_lossy(&o.stdout).trim().to_string();
    let doc = serde_json::from_str(&text).unwrap_or_else(|e| {
        panic!(
            "not JSON ({e}): {text:?} {:?}",
            String::from_utf8_lossy(&o.stderr)
        )
    });
    (o.status.code().unwrap_or(-1), doc)
}

fn update(e: &Env, f: &Feed, extra: &[&str]) -> Command {
    let mut args = vec!["update", "--yes"];
    args.extend_from_slice(extra);
    cmd(e, Some(f), &args)
}

fn snapshot_of(e: &Env) -> (Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>) {
    (
        fs::read(&e.target).unwrap(),
        fs::read(e.home.join("config.json")).unwrap(),
        fs::read(e.home.join("manifest.json")).unwrap(),
        fs::read(tools_path(&e.target)).unwrap(),
    )
}

fn manifest_binary_version(e: &Env) -> String {
    let m: Value =
        serde_json::from_slice(&fs::read(e.home.join("manifest.json")).unwrap()).unwrap();
    m["binary"]["version"].as_str().unwrap().to_string()
}

fn no_service_manager_was_used(e: &Env) {
    let calls = e.root.join("fake/calls.jsonl");
    let text = fs::read_to_string(calls).unwrap_or_default();
    assert!(
        !text.contains("\"start\"") && !text.contains("enable"),
        "the update touched the service manager: {text}"
    );
}

#[test]
fn happy_path_applies_then_status_and_manual_rollback_work() {
    let e = env();
    let f = feed(&e, true);
    let before = snapshot_of(&e);
    let (code, doc) = run(&mut update(&e, &f, &[]));
    assert_eq!(code, 0, "{doc}");
    assert_eq!(
        (doc["schema"].as_str(), doc["outcome"].as_str()),
        (Some("update.apply/1"), Some("committed"))
    );
    assert_eq!(fs::read(&e.target).unwrap(), fs::read(&f.binary).unwrap());
    assert_eq!(
        fs::read(tools_path(&e.target)).unwrap(),
        fs::read(&f.tools).unwrap()
    );
    assert_eq!(manifest_binary_version(&e), "0.2.0");
    assert_eq!(
        fs::read(e.home.join("runtime/core/core.js")).unwrap(),
        b"new core"
    );

    let (code, st) = run(&mut cmd(&e, None, &["update", "status"]));
    assert_eq!(code, 0, "{st}");
    assert_eq!(
        (
            st["schema"].as_str(),
            st["phase"].as_str(),
            st["canRollback"].as_bool()
        ),
        (Some("update.status/1"), Some("committed"), Some(true))
    );

    let (code, doc) = run(&mut cmd(&e, None, &["update", "--rollback"]));
    assert_eq!(code, 0, "{doc}");
    assert_eq!(doc["schema"], "update.rollback/1");
    assert_eq!(snapshot_of(&e), before);
    assert_eq!(
        fs::read(e.home.join("runtime/core/core.js")).unwrap(),
        b"old core"
    );
    let (_, st) = run(&mut cmd(&e, None, &["update", "status"]));
    assert_eq!(
        (st["phase"].as_str(), st["canRollback"].as_bool()),
        (Some("rolled-back"), Some(false))
    );
    no_service_manager_was_used(&e);
}

#[test]
fn a_failing_health_gate_rolls_back_byte_identically_and_says_why() {
    let e = env();
    let f = feed(&e, true);
    fs::write(e.root.join("gate-fail"), "").unwrap();
    let before = snapshot_of(&e);
    let (code, doc) = run(&mut update(&e, &f, &[]));
    assert_eq!(code, 1, "{doc}");
    assert_eq!(doc["outcome"], "rolled-back");
    assert_eq!(doc["reason"], "health-gate-failed");
    assert!(
        doc["message"].as_str().unwrap().contains("runtime.core"),
        "{doc}"
    );
    assert_eq!(snapshot_of(&e), before);
    assert_eq!(
        fs::read(e.home.join("runtime/core/core.js")).unwrap(),
        b"old core"
    );
    no_service_manager_was_used(&e);
}

/// The updater is the installed program, so after the swap the program on that path is the new one. One that cannot
/// even run `daemon stop` must not keep the previous version from coming back.
#[cfg(unix)]
#[test]
fn a_new_program_that_only_fails_is_rolled_back_when_nothing_runs() {
    let e = env();
    let f = feed(&e, true);
    let installed = fs::read(assert_cmd::cargo::cargo_bin("plur1bus")).unwrap();
    fs::copy(assert_cmd::cargo::cargo_bin("plur1bus"), &e.target).unwrap();
    let manifest_file = e.home.join("manifest.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&manifest_file).unwrap()).unwrap();
    manifest["binary"]["sha256"] = json!(sha(&installed));
    fs::write(
        &manifest_file,
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    // The release's program: it exits with an error whatever it is asked.
    let broken = b"#!/bin/sh\nexit 1\n";
    fs::write(&f.binary, broken).unwrap();
    let mut doc: Value = serde_json::from_slice(&fs::read(&f.path).unwrap()).unwrap();
    doc["native"]["binary"][HOST]["sha256"] = json!(sha(broken));
    let f = resign(f, &doc);
    let before = snapshot_of(&e);
    let (code, doc) = run(&mut cmd_of(&e.target, &e, Some(&f), &["update", "--yes"]));
    assert_eq!(code, 1, "{doc}");
    assert_eq!(doc["outcome"], "rolled-back", "{doc}");
    assert_eq!(snapshot_of(&e), before);
}

/// Writes `doc` as the feed again, signed with a new key.
#[cfg(unix)]
fn resign(mut f: Feed, doc: &Value) -> Feed {
    let bytes = serde_json::to_vec(doc).unwrap();
    fs::write(&f.path, &bytes).unwrap();
    let kp = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
    let sig = minisign::sign(
        Some(&kp.pk),
        &kp.sk,
        &bytes[..],
        Some("update test"),
        Some("TEST ONLY"),
    )
    .unwrap();
    fs::write(f.path.with_extension("json.minisig"), sig.into_string()).unwrap();
    f.pubkey = kp.pk.to_base64();
    f
}

#[test]
fn a_tampered_feed_or_checksum_is_refused_and_nothing_changes() {
    let e = env();
    let f = feed(&e, false);
    let before = snapshot_of(&e);

    // 1. the feed bytes changed after signing
    let mut bytes = fs::read(&f.path).unwrap();
    let at = bytes.windows(4).position(|w| w == b"test").unwrap();
    bytes[at] = b'T';
    fs::write(&f.path, &bytes).unwrap();
    let (code, doc) = run(&mut update(&e, &f, &[]));
    assert_eq!(
        (code, doc["reason"].as_str()),
        (2, Some("release-signature-invalid")),
        "{doc}"
    );
    assert_eq!(snapshot_of(&e), before);

    // 2. a correctly signed feed whose binary does not match its checksum
    let e2 = env();
    let f2 = feed(&e2, false);
    fs::write(&f2.binary, "tampered fixture").unwrap();
    let (code, doc) = run(&mut update(&e2, &f2, &[]));
    assert_eq!(
        (code, doc["reason"].as_str()),
        (2, Some("digest-mismatch")),
        "{doc}"
    );
    assert_eq!(snapshot_of(&e2).0, fixture_binary(false));
    assert!(!e2.home.join("update/staging").exists());
    let (_, st) = run(&mut cmd(&e2, None, &["update", "status"]));
    assert_eq!(
        st["phase"], "idle",
        "a refused download leaves no state behind"
    );

    // 3. an unsigned-key build refuses to apply at all
    let e3 = env();
    let f3 = feed(&e3, false);
    let mut c = update(&e3, &f3, &[]);
    c.env_remove("PLUR1BUS_TEST_RELEASE_PUBKEY")
        .env_remove("PLUR1BUS_ALLOW_TEST_INTERNALS");
    let (code, doc) = run(&mut c);
    assert_eq!(
        (code, doc["reason"].as_str()),
        (2, Some("release-unverified")),
        "{doc}"
    );
    assert_eq!(snapshot_of(&e3).0, fixture_binary(false));
}

#[test]
fn without_a_yes_and_without_a_terminal_nothing_happens() {
    let e = env();
    let f = feed(&e, false);
    let before = snapshot_of(&e);
    let (code, doc) = run(&mut cmd(&e, Some(&f), &["update"]));
    assert_eq!(
        (code, doc["reason"].as_str()),
        (2, Some("confirmation-required")),
        "{doc}"
    );
    assert_eq!(snapshot_of(&e), before);
}

#[test]
fn a_release_that_changes_the_node_runtime_is_refused() {
    let e = env();
    let f = feed(&e, false);
    let mut doc: Value = serde_json::from_slice(&fs::read(&f.path).unwrap()).unwrap();
    doc["native"]["node"]["version"] = json!("24.22.0");
    let bytes = serde_json::to_vec(&doc).unwrap();
    fs::write(&f.path, &bytes).unwrap();
    let kp = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
    let sig = minisign::sign(Some(&kp.pk), &kp.sk, &bytes[..], None, None).unwrap();
    fs::write(f.path.with_extension("json.minisig"), sig.into_string()).unwrap();
    let f = Feed {
        pubkey: kp.pk.to_base64(),
        ..f
    };
    let (code, out) = run(&mut update(&e, &f, &[]));
    assert_eq!(
        (code, out["reason"].as_str()),
        (2, Some("unit-unsupported")),
        "{out}"
    );
    assert_eq!(out["units"], json!(["node"]));
}

#[test]
fn a_crash_after_the_swap_is_rolled_back_by_the_next_daemon_start() {
    let e = env();
    let f = feed(&e, true);
    let before = snapshot_of(&e);
    let (code, _) = {
        let o = update(&e, &f, &[])
            .env("PLUR1BUS_TEST_UPDATE_KILL_AT", "swapped")
            .output()
            .unwrap();
        (o.status.code().unwrap(), ())
    };
    assert_eq!(code, 137);
    assert_ne!(
        snapshot_of(&e),
        before,
        "the crash left the new binary in place"
    );
    let (_, st) = run(&mut cmd(&e, None, &["update", "status"]));
    assert_eq!(
        (st["phase"].as_str(), st["recoveryPending"].as_bool()),
        (Some("swapped"), Some(true))
    );

    // `daemon start` settles it first, then starts the (fake-core) daemon of the restored install.
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-core.mjs");
    let o = cmd(&e, None, &["daemon", "start"])
        .env("PLUR1BUS_SUPERVISOR_TIME_SCALE", "0.02")
        .env("PLUR1BUS_CORE_JS", &fixture)
        .env("PLUR1BUS_NODE", {
            let output = Command::new("node")
                .args(["-p", "process.execPath"])
                .output()
                .unwrap();
            String::from_utf8(output.stdout).unwrap().trim().to_string()
        })
        .env("FAKE_CORE_MODE", "ok")
        .output()
        .unwrap();
    let stop = cmd(&e, None, &["daemon", "stop"])
        .env("PLUR1BUS_SUPERVISOR_TIME_SCALE", "0.02")
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "{} {}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    let _ = stop;
    assert_eq!(snapshot_of(&e), before);
    assert_eq!(
        fs::read(e.home.join("runtime/core/core.js")).unwrap(),
        b"old core"
    );
    let (_, st) = run(&mut cmd(&e, None, &["update", "status"]));
    assert_eq!(
        (st["phase"].as_str(), st["recoveryPending"].as_bool()),
        (Some("rolled-back"), Some(false))
    );
}

#[test]
fn a_crash_after_the_gate_is_rolled_forward_by_the_next_update() {
    let e = env();
    let f = feed(&e, false);
    let o = update(&e, &f, &[])
        .env("PLUR1BUS_TEST_UPDATE_KILL_AT", "gated")
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(137));
    assert_eq!(
        manifest_binary_version(&e),
        "0.1.0",
        "the manifest is written only after the gate"
    );
    let (code, doc) = run(&mut update(&e, &f, &[]));
    assert_eq!(code, 0, "{doc}");
    assert_eq!(doc["outcome"], "up-to-date");
    assert_eq!(manifest_binary_version(&e), "0.2.0");
    let (_, st) = run(&mut cmd(&e, None, &["update", "status"]));
    assert_eq!(st["phase"], "committed");
}

fn tools_path(cli: &Path) -> PathBuf {
    cli.with_file_name(if cfg!(windows) {
        "plur1bus-tools.exe"
    } else {
        "plur1bus-tools"
    })
}

#[test]
fn tampered_tools_are_refused_before_the_release_pair_changes() {
    let e = env();
    let f = feed(&e, false);
    let before = snapshot_of(&e);
    fs::write(&f.tools, "tampered tools").unwrap();
    let (code, doc) = run(&mut update(&e, &f, &[]));
    assert_eq!(
        (code, doc["reason"].as_str()),
        (2, Some("digest-mismatch")),
        "{doc}"
    );
    assert_eq!(snapshot_of(&e), before);
}

#[test]
fn recovery_after_kill_between_binary_and_core_swaps_restores_both_binaries() {
    let e = env();
    let f = feed(&e, true);
    let before = snapshot_of(&e);
    let status = update(&e, &f, &[])
        .env("PLUR1BUS_TEST_UPDATE_KILL_AT", "tools-swapped")
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(137));
    assert_eq!(fs::read(tools_path(&e.target)).unwrap(), b"new tools");
    // --rollback first settles the dead owner's transaction, then reports that no committed update remains.
    let (_, doc) = run(&mut cmd(&e, None, &["update", "--rollback"]));
    assert_eq!(doc["reason"], "nothing-to-roll-back", "{doc}");
    assert_eq!(snapshot_of(&e), before);
}

#[test]
fn a_signed_legacy_feed_without_tools_is_readable_but_cannot_apply_a_partial_release() {
    let e = env();
    let f = feed_options(&e, false, false);
    let before = snapshot_of(&e);
    let (code, doc) = run(&mut cmd(&e, Some(&f), &["update", "--check"]));
    assert_eq!(code, 0, "{doc}");
    let (code, doc) = run(&mut update(&e, &f, &[]));
    assert_eq!(
        (code, doc["reason"].as_str()),
        (2, Some("tools-missing")),
        "{doc}"
    );
    assert_eq!(snapshot_of(&e), before);
    assert!(!e.home.join("update/state.json").exists());
}
