//! Unix composition for future audit-required K2/K3 effects. The producer owns its
//! effect and calls it only after both existing sinks have committed.
use super::{writer_identity, AuditTee};
use crate::policy::audit::PolicyAudit;
use crate::rbac::audit::AuditEvent;
use crate::redaction_mirror::RedactionMirror;
use plur1bus_audit::chain::Actor;
use serde_json::Value;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

fn private_logs(dir: &Path) -> io::Result<()> {
    // All participating system writers run as the owner. Only they may replace
    // names in this directory, including the anchor's temporary file on rename.
    plur1bus_rpc::trust::verify_run_dir(dir).map_err(io::Error::other)?;
    let parent = dir.symlink_metadata()?;
    if parent.mode() & 0o077 != 0 {
        return Err(io::Error::other("audit directory is not private"));
    }
    for entry in dir.read_dir()? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name != "audit.log" && !name.starts_with("audit-chain.") {
            continue;
        }
        // A cooperating writer may have just renamed a temp or rotated a file.
        let meta = match entry.path().symlink_metadata() {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        if !meta.is_file()
            || meta.uid() != parent.uid()
            || meta.mode() & 0o077 != 0
            || meta.nlink() != 1
        {
            return Err(io::Error::other("audit file is not private"));
        }
    }
    Ok(())
}

/// A port bound to a single log root, writer identity, clock and live D111 feed.
/// Construction opens no files. There is deliberately no Windows writer.
pub struct AuditPort<'a> {
    dir: &'a Path,
    clock: &'a dyn Fn() -> i64,
    mirror: &'a RedactionMirror,
    user: String,
    host: String,
}

impl<'a> AuditPort<'a> {
    /// Bind the native process identity before the first append.
    pub fn new(dir: &'a Path, clock: &'a dyn Fn() -> i64, mirror: &'a RedactionMirror) -> Self {
        let (user, host) = writer_identity();
        Self {
            dir,
            clock,
            mirror,
            user,
            host,
        }
    }

    /// The effect runs after the durable policy record. A subsequent effect
    /// failure is its own outcome; a committed audit record is never rolled back.
    pub fn required<T>(
        &self,
        action: &'static str,
        fields: &Value,
        effect: impl FnOnce() -> T,
    ) -> Result<T, String> {
        self.mirror.with_audit_redactor(|redactor| {
            private_logs(self.dir).map_err(|e| e.to_string())?;
            let actor = Actor {
                user: &self.user,
                host: &self.host,
                writer: "core",
            };
            let mut tee = AuditTee {
                logs: self.dir.to_owned(),
            };
            let mut append = |event: &AuditEvent| {
                if event.at < 0 {
                    return Err("invalid audit clock".into());
                }
                tee.append_as(event, &actor)
            };
            let mut policy = PolicyAudit::new(&mut append, self.clock, &self.host, redactor);
            policy.record(action, fields)
        })?;
        Ok(effect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logs::redact::SecretSet;
    use crate::redaction_mirror::{ChangesSource, Code};
    use serde_json::json;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::Arc;

    struct Feed;
    impl ChangesSource for Feed {
        fn changes(&self, _: &str, after: u64, _: u64, _: u64) -> Result<Value, Code> {
            let secrets = if after == 0 {
                json!([{"secret":"port-fixture-value","pinned":true}])
            } else {
                json!([])
            };
            Ok(json!({"epoch":"fixture","next":1,"more":false,"secrets":secrets}))
        }
    }

    fn logs() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        dir
    }

    #[test]
    fn unsynchronized_feed_refuses_before_either_append() {
        let dir = logs();
        let mirror = RedactionMirror::new(Arc::new(SecretSet::new()));
        let port = AuditPort::new(dir.path(), &|| 123, &mirror);
        let mut ran = false;
        assert!(port
            .required("policy.decision", &json!({}), || ran = true)
            .is_err());
        assert!(!ran);
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    }

    #[test]
    fn effect_requires_commit_to_both_sinks_and_live_masks() {
        let dir = logs();
        let mirror = RedactionMirror::new(Arc::new(SecretSet::new()));
        mirror.set_source(Arc::new(Feed));
        let port = AuditPort::new(dir.path(), &|| 123, &mirror);
        let fields = json!({"person":"port-fixture-value","rule":"port-fixture-value"});
        let chain = dir.path().join(plur1bus_audit::chain::ACTIVE);
        let anchor = dir.path().join(plur1bus_audit::chain::ANCHOR);
        let log = dir.path().join("audit.log");
        port.required("policy.decision", &fields, || {
            for path in [&log, &chain] {
                let text = fs::read_to_string(path).unwrap();
                assert!(!text.contains("port-fixture-value"));
                assert!(text.contains("policy.decision") && text.contains("123"));
            }
            assert!(anchor.is_file());
        })
        .unwrap();
        fs::write(anchor, "{}").unwrap();
        let mut ran = false;
        assert!(port
            .required("policy.decision", &fields, || ran = true)
            .is_err());
        assert!(!ran);
        assert_eq!(fs::read_to_string(chain).unwrap().lines().count(), 1);
    }

    #[test]
    fn insecure_log_directory_is_refused_before_append() {
        let dir = logs();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
        let mirror = RedactionMirror::new(Arc::new(SecretSet::new()));
        mirror.set_source(Arc::new(Feed));
        assert!(AuditPort::new(dir.path(), &|| 123, &mirror)
            .required("grant.used", &json!({}), || panic!("effect ran"))
            .is_err());
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    }
}
