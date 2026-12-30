//! Held archive/audit directories; exact collision checks and bounded atomic publications.
use super::*;
use crate::ops::merge_audit;
/// What a line of the audit names since Ü60.
const NAMED: [&str; 5] = ["replacementId", "scope", "actor", "actorType", "result"];
pub(super) struct Files {
    archive: TrustedDirectory,
    audit: TrustedDirectory,
    name: String,
    event: Value,
}
impl Files {
    pub(super) fn open(
        home: &TrustedDirectory,
        workspace: &TrustedDirectory,
        agent: &str,
        r: &MergeRequest,
        create: bool,
        cancel: &Cancel,
    ) -> Result<Self, EngineError> {
        cancel.check()?;
        let child =
            |parent: &TrustedDirectory, name: &str| -> Result<TrustedDirectory, EngineError> {
                Ok(if create {
                    parent.create_child(name)?
                } else {
                    parent.open_child(name)?
                })
            };
        let memory = child(home, "memory")?;
        let root = child(&memory, "_archive")?;
        let archive = child(&root, agent)?;
        archive.restrict_private()?;
        let audit = if create {
            workspace.create_child(".adaptive-learning")?
        } else {
            workspace.open_child(".adaptive-learning")?
        };
        audit.restrict_private()?;
        let timestamp = super::super::archive::iso(r.now_ms)?.replace([':', '.'], "-");
        let name = format!("{timestamp}-{}.json", r.source.row.id);
        let identity = protocol::identity(
            agent,
            &r.source.row.id,
            &JsString::from(effective_key(r)),
            cancel,
        )?;
        let source = &r.source.row;
        let actor = merge_audit::actor(source, agent);
        let event = json!({"event":"memory.deleted","source":"memory_store_merge","agentId":agent,"via":"merge","archivePath":archive.path().join(&name),"idempotencyKey":identity.idempotency_key,"timestamp":super::super::archive::iso(r.now_ms)?,"memoryId":source.id,"replacementId":r.replacement.id,"scope":source.scope,"actor":actor,"actorType":"system","result":"committed"});
        Ok(Self {
            archive,
            audit,
            name,
            event,
        })
    }
    /// Whether a line is the one of this merge. A merge that was begun before Ü60 may have written its line then.
    fn is_ours(&self, line: &Value) -> bool {
        let mut before = self.event.clone();
        if let Some(fields) = before.as_object_mut() {
            fields.retain(|name, _| !NAMED.contains(&name.as_str()));
        }
        *line == self.event || *line == before
    }
    pub(super) fn archive_path(&self) -> PathBuf {
        self.archive.path().join(&self.name)
    }
    pub(super) fn check(&self) -> Result<(), EngineError> {
        self.archive.assert_unchanged()?;
        self.audit.assert_unchanged()?;
        Ok(())
    }
    pub(super) fn validate(
        &self,
        row: &MemoryRow,
        stage: u8,
        cancel: &Cancel,
    ) -> Result<(), EngineError> {
        match io::read(&self.archive, &self.name, state::MAX_STATE, cancel)? {
            Some(bytes) => {
                let value: Value =
                    serde_json::from_slice(&bytes).map_err(|_| StoreError::Corrupt)?;
                if value != serde_json::to_value(row).map_err(|_| StoreError::Corrupt)? {
                    return Err(StoreError::Corrupt.into());
                }
            }
            None if stage == 0 => (),
            None => return Err(StoreError::Corrupt.into()),
        }
        let ours = |line: &Value| self.is_ours(line);
        merge_audit::check(&self.audit, &self.event, &ours, stage >= 5, cancel)
    }
    pub(super) fn archive(
        &self,
        row: &MemoryRow,
        cancel: &Cancel,
        check: &dyn Fn() -> Result<(), EngineError>,
    ) -> Result<(), EngineError> {
        let expected = serde_json::to_value(row).map_err(|_| StoreError::Corrupt)?;
        if let Some(bytes) = io::read(&self.archive, &self.name, state::MAX_STATE, cancel)? {
            let actual: Value = serde_json::from_slice(&bytes).map_err(|_| StoreError::Corrupt)?;
            if actual != expected {
                return Err(StoreError::Corrupt.into());
            }
            return Ok(());
        }
        let bytes = serde_json::to_vec_pretty(&expected).map_err(|_| StoreError::Corrupt)?;
        if bytes.len() > state::MAX_STATE {
            return Err(StoreError::InvalidInput.into());
        }
        io::replace(&self.archive, &self.name, None, &bytes, cancel, check)
    }
    pub(super) fn audit(
        &self,
        cancel: &Cancel,
        check: &dyn Fn() -> Result<(), EngineError>,
    ) -> Result<(), EngineError> {
        let ours = |line: &Value| self.is_ours(line);
        merge_audit::publish(&self.audit, &self.event, &ours, cancel, check)
    }
}
