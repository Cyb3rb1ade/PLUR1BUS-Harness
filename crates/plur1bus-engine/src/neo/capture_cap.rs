//! Emergency bounds under the same original-caller leases as the source append.
use super::*;

impl CaptureJournal {
    /// [`Self::cap`], left to a later turn while a prepared plan is open: rows it names must not
    /// go before it is finished.
    pub(super) fn cap_when_settled(
        &self,
        binding: &Binding,
        dir: &TrustedDirectory,
        cancel: &Cancel,
        check: &dyn Fn() -> Result<(), EngineError>,
    ) -> Result<(), EngineError> {
        match self.cap(binding, dir, cancel, check) {
            Err(EngineError::Store(StoreError::Busy)) => Ok(()),
            result => result,
        }
    }
    fn cap(
        &self,
        binding: &Binding,
        dir: &TrustedDirectory,
        cancel: &Cancel,
        check: &dyn Fn() -> Result<(), EngineError>,
    ) -> Result<(), EngineError> {
        let policy = super::super::store_policy::StorePolicy::from_config(&self.host.config())?;
        let mut over = Vec::new();
        for name in super::super::append_cap::FILES {
            // RY-B4: a file within the bound needs only its validated row count. The parse
            // memo returns it for the exact bytes read here and parses only the lines appended
            // since the last read, on this pass or an earlier capture. Only a file over the
            // bound is pinned with its identity and digest for the compaction.
            let Some(bytes) = journal_io::bytes(dir, name, cancel)? else {
                continue;
            };
            if journal_io::parse_rows_of(dir, name, &bytes, cancel)?.len() <= policy.max_records {
                continue;
            }
            let Some((source, bytes)) =
                super::super::append_source::SourceProof::read(dir, name, cancel)?
            else {
                continue;
            };
            let rows = journal_io::parse_rows_of(dir, name, &bytes, cancel)?;
            if rows.len() <= policy.max_records {
                continue;
            }
            // No principal may use append housekeeping to archive another owner's records.
            if rows.iter().any(|row| !journal_io::owned(row, &binding.ctx)) {
                return Err(StoreError::InvalidInput.into());
            }
            over.push((name, source));
        }
        if over.is_empty() {
            return Ok(());
        }
        transaction::guard_automatic_pending(dir, cancel)?;
        Self::guard_non_application_pending(dir, cancel)?;
        crate::ops::conflict_application_state::guard_pending(dir, cancel)?;
        let guarded = || {
            check()?;
            if super::super::store_policy::StorePolicy::from_config(&self.host.config())? != policy
            {
                return Err(StoreError::InvalidInput.into());
            }
            Ok(())
        };
        // RS1b: a cap removes source rows. Its evidence, archive and replacement keep their
        // full syncs, each durable before the next destructive step, even inside a capture.
        crate::store::durability::undeferred(|| {
            // R-CAP-7: the dedupe evidence is written here, where rows leave the journal.
            super::super::append_history::preserve(dir, cancel, &guarded)?;
            for (name, source) in over {
                super::super::append_cap::compact(
                    dir,
                    name,
                    &source,
                    policy.max_records,
                    cancel,
                    &guarded,
                )?;
            }
            Ok(())
        })
    }
}
