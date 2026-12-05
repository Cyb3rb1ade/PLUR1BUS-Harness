//! Unix process boundary for the installed attestation helper. All executable names and
//! pins come from the supervisor environment. The callback supplies only operation facts.
use super::{
    helper_from_env, helper_pinned, FileProbe, FileStat, HelperHost, HelperOutcome, HelperSpec,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::{self, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub(super) struct ProcessHost;
impl FileProbe for ProcessHost {
    fn lstat(&self, path: &str) -> Option<FileStat> {
        let m = fs::symlink_metadata(path).ok()?;
        Some(FileStat {
            is_file: m.is_file(),
            is_dir: m.is_dir(),
            mode: m.mode(),
            uid: m.uid(),
        })
    }
    fn uid(&self) -> Option<u32> {
        Some(rustix::process::getuid().as_raw())
    }
    fn windows(&self) -> bool {
        false
    }
}

fn stamp(m: &Metadata) -> (u64, u64, u64, i64, i64, i64, i64) {
    (
        m.dev(),
        m.ino(),
        m.len(),
        m.mtime(),
        m.mtime_nsec(),
        m.ctime(),
        m.ctime_nsec(),
    )
}

impl ProcessHost {
    pub(super) fn installed(&self) -> Option<HelperSpec> {
        helper_from_env(&|k| std::env::var(k).ok(), self)
    }
}

// Reap the direct child on every exit, including parse errors and missed deadlines.
struct ChildGuard(Child);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl HelperHost for ProcessHost {
    fn verify(&self, spec: &HelperSpec) -> Result<String, &'static str> {
        if !helper_pinned(&spec.path, self) {
            return Err("helper-not-pinned");
        }
        let unreadable = "helper-unreadable";
        let mut f = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&spec.path)
            .map_err(|_| unreadable)?;
        let before = f.metadata().map_err(|_| unreadable)?;
        if !before.is_file() || before.len() > 256 * 1024 * 1024 {
            return Err(unreadable);
        }
        let mut digest = Sha256::new();
        let size =
            io::copy(&mut (&mut f).take(before.len() + 1), &mut digest).map_err(|_| unreadable)?;
        let hash = format!("{:x}", digest.finalize());
        if size != before.len() || stamp(&before) != stamp(&f.metadata().map_err(|_| unreadable)?) {
            return Err(unreadable);
        }
        let pin = spec.pin.as_ref();
        if pin
            .and_then(|p| p.sha256.as_ref())
            .is_some_and(|want| want != &hash)
        {
            return Err("helper-hash-mismatch");
        }
        #[cfg(target_os = "macos")]
        if let Some(team) = pin.and_then(|p| p.mac_team_id.as_deref()) {
            let rule =
                format!("=anchor apple generic and certificate leaf[subject.OU] = \"{team}\"");
            let mut child = ChildGuard(
                Command::new("/usr/bin/codesign")
                    .args([
                        "--verify",
                        "--strict",
                        "--test-requirement",
                        &rule,
                        &spec.path,
                    ])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .map_err(|_| "helper-signature-unchecked")?,
            );
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                if let Some(status) = child
                    .0
                    .try_wait()
                    .map_err(|_| "helper-signature-unchecked")?
                {
                    if !status.success() {
                        return Err("helper-signature-invalid");
                    }
                    break;
                }
                if Instant::now() >= deadline {
                    return Err("helper-signature-unchecked");
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        if stamp(&before) != stamp(&fs::symlink_metadata(&spec.path).map_err(|_| unreadable)?) {
            return Err(unreadable);
        }
        Ok(format!("{:?}:{hash}", stamp(&before)))
    }

    fn run(
        &self,
        spec: &HelperSpec,
        mode: &str,
        request: Option<&Value>,
        deadline_ms: f64,
    ) -> HelperOutcome {
        use rustix::fs::{fcntl_setfl, OFlags};
        let deadline = Instant::now() + Duration::from_millis(deadline_ms as u64);
        let Ok(child) = Command::new(&spec.path)
            .args(&spec.args)
            .arg(mode)
            .envs(spec.env.iter().map(|(key, value)| (key, value)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return HelperOutcome::Missing;
        };
        let mut child = ChildGuard(child);
        let (Some(mut stdin), Some(mut stdout)) = (child.0.stdin.take(), child.0.stdout.take())
        else {
            return HelperOutcome::Refused("helper-pipe-unavailable");
        };
        if let Some(input) = request {
            // Fits into a fresh pipe; Rust's JSON numbers for whole TTLs are encoded as integers.
            let line = format!("{input}\n");
            if line.len() > 4096 || stdin.write_all(line.as_bytes()).is_err() {
                return HelperOutcome::Broken;
            }
        }
        drop(stdin);
        if fcntl_setfl(&stdout, OFlags::NONBLOCK).is_err() {
            return HelperOutcome::Broken;
        }
        let mut line = Vec::new();
        let mut buf = [0; 4096];
        while Instant::now() < deadline {
            match stdout.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let end = buf[..n].iter().position(|&b| b == b'\n');
                    line.extend_from_slice(&buf[..end.unwrap_or(n)]);
                    if line.len() > 65536 {
                        return HelperOutcome::Broken;
                    }
                    if end.is_some() {
                        return serde_json::from_slice(&line)
                            .map_or(HelperOutcome::Broken, HelperOutcome::Reply);
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5))
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        if Instant::now() >= deadline {
            HelperOutcome::Timeout
        } else {
            HelperOutcome::Broken
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::attestation::{run_helper, HelperPin};
    use std::os::unix::fs::PermissionsExt;

    #[test]
    #[ignore = "requires a CI-installed release helper"]
    fn installed_helper_probe_uses_pinned_process_host() {
        assert!(
            matches!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true")),
            "the installed helper probe requires GitHub Actions"
        );

        let required = |name: &str| {
            std::env::var(name).unwrap_or_else(|_| panic!("missing or invalid {name}"))
        };
        let bin = required("PLUR1BUS_CI_INSTALLED_ATTEST_BIN");
        let sha256 = required("PLUR1BUS_CI_INSTALLED_ATTEST_SHA256");
        let team_id =
            cfg!(target_os = "macos").then(|| required("PLUR1BUS_CI_INSTALLED_ATTEST_TEAM_ID"));
        let host = ProcessHost;
        let spec = helper_from_env(
            &|name| match name {
                "PLUR1BUS_ATTEST_BIN" => Some(bin.clone()),
                "PLUR1BUS_ATTEST_SHA256" => Some(sha256.clone()),
                "PLUR1BUS_ATTEST_TEAM_ID" => team_id.clone(),
                _ => None,
            },
            &host,
        )
        .expect("invalid installed helper path or pin configuration");

        let probe = match run_helper(&host, &spec, "--probe", None, 5_000.0) {
            HelperOutcome::Reply(probe) => probe,
            HelperOutcome::Missing => panic!("installed helper is unavailable to the process host"),
            HelperOutcome::Broken => panic!("installed helper returned no valid probe reply"),
            HelperOutcome::Timeout => panic!("installed helper probe timed out"),
            HelperOutcome::Refused(reason) => {
                panic!("installed helper probe was refused: {reason}")
            }
        };
        assert_eq!(probe.get("v").and_then(Value::as_u64), Some(1));
        let field = match probe.get("available").and_then(Value::as_bool) {
            Some(true) => "method",
            Some(false) => "reason",
            None => panic!("installed helper probe did not report availability"),
        };
        assert!(
            probe.len() == 3
                && probe
                    .get(field)
                    .and_then(Value::as_str)
                    .is_some_and(|value| !value.is_empty()),
            "invalid installed helper probe response shape"
        );
    }

    #[test]
    fn process_double_receives_bound_arguments_and_environment() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("double");
        fs::write(&path, br#"#!/bin/sh
[ "$#" = 3 ] && [ "$1" = "argument with spaces" ] && [ "$2" = "two" ] && [ "$3" = "--probe" ] && [ "$ATTEST_DOUBLE_ONLY" = "fixture" ] || exit 1
echo '{"v":1,"available":true,"method":"double"}'
"#).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        let spec = HelperSpec {
            path: path.to_str().unwrap().into(),
            args: vec!["argument with spaces".into(), "two".into()],
            env: vec![("ATTEST_DOUBLE_ONLY".into(), "fixture".into())],
            ..Default::default()
        };
        assert!(
            matches!(run_helper(&ProcessHost, &spec, "--probe", None, 5000.),
            HelperOutcome::Reply(v) if v.get("available") == Some(&Value::Bool(true)))
        );
    }

    #[test]
    fn process_double_cannot_confirm_after_its_file_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("double");
        let script = b"#!/bin/sh\nprintf '#' >> \"$0\"\nprintf '%s\\n' '{\"v\":1,\"available\":true,\"method\":\"double\"}'\n";
        fs::write(&path, script).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        let spec = HelperSpec {
            path: path.to_str().unwrap().into(),
            pin: Some(HelperPin {
                sha256: Some(format!("{:x}", Sha256::digest(script))),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(
            run_helper(&ProcessHost, &spec, "--probe", None, 5000.),
            HelperOutcome::Refused("helper-changed-during-run")
        );
        assert_eq!(fs::metadata(path).unwrap().len(), script.len() as u64 + 1);
    }
}
