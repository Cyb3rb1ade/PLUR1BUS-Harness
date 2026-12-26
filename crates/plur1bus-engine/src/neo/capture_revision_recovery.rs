//! Read-only original-caller inventory for human revision startup, separate from capture policy.
use super::*;
use crate::capture::shared_scope::PolicyDecision;
use crate::neo::{
    caller,
    derived_fields::{bool_field, field, str_field},
    ownership::{marked, undecided},
    revision_io, revision_plan,
    revisions::RevisionStore,
};

/// What stands for the binding digest in the key of a workspace whose revision was cut off.
pub(in crate::neo) const REVISION: &str = "revision";

/// What becomes of a revision that was cut off. An error leaves it for later.
enum Resumed {
    Finished,
    /// It can never be finished; the caller's audit directory, if it can still be reached.
    Void(Option<TrustedDirectory>),
}

impl CaptureJournal {
    pub(in crate::neo) fn revision_callers(
        &self,
        cancel: &Cancel,
    ) -> Result<Vec<caller::Caller>, EngineError> {
        cancel.check()?;
        self.root.assert_unchanged()?;
        let Some(parent) = optional(self.root.open_child("workspaces"))? else {
            return Ok(vec![]);
        };
        let mut callers = Vec::new();
        let mut bytes = 0usize;
        for (index, entry) in std::fs::read_dir(parent.path())
            .map_err(StoreError::from)?
            .enumerate()
        {
            cancel.check()?;
            if index >= journal_io::MAX_ROWS {
                return Err(StoreError::Unavailable.into());
            }
            let entry = entry.map_err(StoreError::from)?;
            let kind = entry.file_type().map_err(StoreError::from)?;
            if kind.is_symlink() {
                return Err(StoreError::UntrustedPath.into());
            }
            if !kind.is_dir() {
                continue;
            }
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| StoreError::UntrustedPath)?;
            let dir = parent.open_child(&name)?;
            let Some((state, actual_bytes)) = revision_io::state_with_size(&dir, cancel)? else {
                continue;
            };
            bytes = bytes
                .checked_add(actual_bytes)
                .ok_or(StoreError::Unavailable)?;
            if bytes > journal_io::MAX_BYTES {
                return Err(StoreError::Unavailable.into());
            }
            if bool_field(&state, "complete")? {
                continue;
            }
            let mut state = state;
            if !marked(field(&state, "ownership")?) {
                // From before the root had an ID: it is taken over with the root, once.
                self.adopt_files()?;
                state = revision_io::state(&dir, cancel)?.ok_or(StoreError::Corrupt)?;
            }
            transaction::guard_automatic_pending(&dir, cancel)?;
            if callers.len() == 512 {
                return Err(StoreError::Unavailable.into());
            }
            let caller = caller::decode(field(&state, "caller")?)?;
            let binding = self.bind(&caller.principal, &caller.agent)?;
            if field(&state, "ownership")? != binding.proof.kept()
                || binding.layout.canonical != name
            {
                return Err(StoreError::Corrupt.into());
            }
            let actual = self
                .directory(&binding, false)?
                .ok_or(StoreError::Corrupt)?;
            if actual.identity_parts() != dir.identity_parts() {
                return Err(StoreError::UntrustedPath.into());
            }
            let _ = revision_plan::validate(&dir, &binding.proof, &binding.ctx, &state, cancel)?;
            let audit = binding.workspace.open_child(".adaptive-learning")?;
            revision_io::preflight(&dir, &audit, &state, cancel)?;
            self.check(&binding, &caller.principal, &caller.agent, cancel)?;
            dir.assert_unchanged()?;
            parent.assert_unchanged()?;
            callers.push(caller);
        }
        self.root.assert_unchanged()?;
        parent.assert_unchanged()?;
        cancel.check()?;
        Ok(callers)
    }
    /// The workspace directories with a revision that was cut off. Only looks; a state that
    /// cannot be read is left to the writers, which refuse it.
    pub(in crate::neo) fn unfinished_revisions(
        &self,
        cancel: &Cancel,
    ) -> Result<Vec<String>, EngineError> {
        let mut found = Vec::new();
        let Some(parent) = optional(self.root.open_child("workspaces"))? else {
            return Ok(found);
        };
        for entry in std::fs::read_dir(parent.path()).map_err(StoreError::from)? {
            cancel.check()?;
            let entry = entry.map_err(StoreError::from)?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let Ok(directory) = parent.open_child(&name) else {
                continue;
            };
            if matches!(revision_io::unfinished(&directory, cancel), Ok(Some(_))) {
                found.push(name);
            }
        }
        Ok(found)
    }
    fn unfinished_revision(
        &self,
        canonical: &str,
        cancel: &Cancel,
    ) -> Result<Option<Json>, EngineError> {
        let Some(parent) = optional(self.root.open_child("workspaces"))? else {
            return Ok(None);
        };
        match optional(parent.open_child(canonical))? {
            Some(directory) => revision_io::unfinished(&directory, cancel),
            None => Ok(None),
        }
    }
    /// Whose decision was cut off, for the host's answer about that agent.
    pub(in crate::neo) fn revision_caller(
        &self,
        canonical: &str,
        cancel: &Cancel,
    ) -> Result<Option<caller::Caller>, EngineError> {
        let state = self.unfinished_revision(canonical, cancel)?;
        Ok(state
            .map(|state| caller::decode(field(&state, "caller")?))
            .transpose()?)
    }
    /// Finish the revision that was cut off in this workspace directory; until then it keeps
    /// every Neo writer there waiting. The person, the decision, its time and its audit entry
    /// are those of the plan, whoever finds it. One that can never be finished is given up:
    /// nobody was told that it was done. True if there was one and it waits no longer.
    pub(in crate::neo) fn finish_revision(
        &self,
        canonical: &str,
        cancel: &Cancel,
    ) -> Result<bool, EngineError> {
        let Some(state) = self.unfinished_revision(canonical, cancel)? else {
            return Ok(false);
        };
        let Resumed::Void(audit) = self.resume_revision(canonical, &state, cancel)? else {
            return Ok(true);
        };
        let now = Utc
            .timestamp_millis_opt(self.host.now_ms())
            .single()
            .ok_or(StoreError::InvalidInput)?
            .to_rfc3339_opts(SecondsFormat::Millis, true);
        self.with_directory_leases(canonical, cancel, |directory| {
            // Somebody else may have finished it and begun the next one.
            if revision_io::unfinished(directory, cancel)?.as_ref() == Some(&state) {
                revision_io::withdraw(directory, audit.as_ref(), &state, &now, cancel)?;
                crate::rpc::diagnostics::degraded("neo-revision", "given-up");
            }
            Ok(true)
        })
    }
    fn resume_revision(
        &self,
        canonical: &str,
        state: &Json,
        cancel: &Cancel,
    ) -> Result<Resumed, EngineError> {
        let Ok(caller) = field(state, "caller")
            .map_err(EngineError::from)
            .and_then(|caller| Ok(caller::decode(caller)?))
        else {
            return Ok(Resumed::Void(None));
        };
        let agent = &caller.principal.agent_id;
        // A configuration that cannot be read is an error, not an answer, and below so is a key
        // file that cannot be used: the decision waits.
        let Some(workspace) = self.host.workspace_dir(agent)? else {
            return Ok(Resumed::Void(None));
        };
        if let Ok(ownership) = field(state, "ownership") {
            if undecided(self.host.as_ref(), &caller.principal, ownership)? {
                return Err(EngineError::NotAvailable {
                    reason: "workspace-maintenance".into(),
                });
            }
        }
        let ctx = RequestContext::build(&caller.principal, &caller.agent, self.host.as_ref())?;
        if Layout::for_key(&ctx.workspace_key).canonical != canonical {
            return Ok(Resumed::Void(None));
        }
        let audit = optional(TrustedDirectory::open(&workspace)?.open_child(".adaptive-learning"))?;
        match self.policy.decision(&ctx)? {
            PolicyDecision::Allowed => {}
            PolicyDecision::Revoked => return Ok(Resumed::Void(audit)),
            PolicyDecision::Maintenance => {
                return Err(EngineError::NotAvailable {
                    reason: "workspace-maintenance".into(),
                })
            }
        }
        let kind = if str_field(state, "store") == Ok(&JsString::from("behavior")) {
            RecordKind::Behavior
        } else {
            RecordKind::Candidates
        };
        let forgotten = self.forgotten_of_plan(&ctx)?;
        if field(state, "before").is_ok_and(|row| forgotten.hides(kind, row)) {
            return Ok(Resumed::Void(audit));
        }
        let journal = Arc::new(self.over(self.host.clone())?);
        let store = RevisionStore::new(journal, self.host.clone());
        match store.recover(&caller.principal, &caller.agent, cancel) {
            Ok(_) => Ok(Resumed::Finished),
            Err(error @ EngineError::Store(StoreError::Corrupt | StoreError::InvalidInput)) => {
                // The plan does not fit the journals any more, unless it is the caller who
                // cannot be bound just now.
                self.bind(&caller.principal, &caller.agent)
                    .map_err(|_| error)?;
                Ok(Resumed::Void(audit))
            }
            Err(error) => Err(error),
        }
    }
}
