//! Emergency bounds under the same original-caller leases as the source append.
use super::*;

/// How many rows a journal keeps free below its hard limit while more than one person writes it.
const ROOM: usize = 1000;
/// How many rows a person always keeps.
const LEAST: usize = 100;

/// How many rows a journal of `rows` rows in `bytes` bytes may keep: `most`, or fewer once it fills
/// three quarters of the bytes a journal can have. A turn's row takes about two kilobytes, so the bytes
/// can run out long before the rows do. It then goes down to half of them.
fn bound(rows: usize, bytes: usize, most: usize) -> usize {
    if bytes <= journal_io::MAX_BYTES / 4 * 3 {
        return most;
    }
    let half = rows as u128 * (journal_io::MAX_BYTES / 2) as u128 / bytes as u128;
    most.min(usize::try_from(half).unwrap_or(most))
}

/// How many of a person's `own` rows go from a journal of `total` rows that `persons` share. Alone in
/// it: all above `most`. With others: no more than bring it back to `most`, and not below an equal part
/// of it or, where the others leave less, below what is left up to the hard limit.
fn surplus(total: usize, own: usize, persons: usize, most: usize) -> usize {
    let above = total.saturating_sub(most);
    if own == total {
        return above;
    }
    let left = (journal_io::MAX_ROWS - ROOM).saturating_sub(total - own);
    let keeps = (most / persons.max(1)).min(left).max(LEAST);
    above.min(own.saturating_sub(keeps))
}

impl CaptureJournal {
    /// [`Self::cap`], left to a later turn while a prepared plan is open: rows it names must not
    /// go before it is finished. A cap that is not possible is told and costs no turn: the journal
    /// grows on up to its hard limit.
    pub(super) fn cap_when_settled(
        &self,
        binding: &Binding,
        dir: &TrustedDirectory,
        cancel: &Cancel,
        check: &dyn Fn() -> Result<(), EngineError>,
    ) -> Result<(), EngineError> {
        match self.cap(binding, dir, cancel, check) {
            Err(EngineError::Store(StoreError::Busy)) => Ok(()),
            Err(EngineError::Store(StoreError::Unavailable | StoreError::InvalidInput)) => {
                crate::rpc::diagnostics::degraded("neo", "journal-not-capped");
                Ok(())
            }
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
            let count = journal_io::parse_rows_of(dir, name, &bytes, cancel)?.len();
            if count <= bound(count, bytes.len(), policy.max_records) {
                continue;
            }
            let Some((source, bytes)) =
                super::super::append_source::SourceProof::read(dir, name, cancel)?
            else {
                continue;
            };
            let rows = journal_io::parse_rows_of(dir, name, &bytes, cancel)?;
            let most = bound(rows.len(), bytes.len(), policy.max_records);
            if rows.len() <= most {
                continue;
            }
            // No principal may use append housekeeping to archive another owner's records. Each
            // one caps the own ones.
            let own: Vec<_> = rows
                .iter()
                .map(|row| journal_io::owned(row, &binding.ctx))
                .collect();
            let count = own.iter().filter(|own| **own).count();
            let persons: std::collections::BTreeSet<_> = rows
                .iter()
                .map(|row| super::super::sources::name(row, "ownerUserId"))
                .collect();
            let mut going = surplus(rows.len(), count, persons.len(), most);
            if going == 0 {
                continue;
            }
            let goes: Vec<_> = own
                .into_iter()
                .map(|own| {
                    let goes = own && going > 0;
                    going -= usize::from(goes);
                    goes
                })
                .collect();
            over.push((name, source, goes, count == rows.len()));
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
            // R-CAP-7: the dedupe evidence is written here, where rows leave the journal. Of a
            // journal with rows of others only that of the rows that go.
            if over.iter().any(|(_, _, _, alone)| *alone) {
                super::super::append_history::preserve(dir, cancel, &guarded)?;
            }
            for (name, source, goes, alone) in over {
                let index = FILES.iter().position(|file| *file == name);
                if let (false, Some(index)) = (alone, index) {
                    let rows = journal_io::shared_rows(dir, name, cancel)?;
                    let gone = rows.iter().zip(&goes).filter(|(_, goes)| **goes);
                    let gone = gone.map(|(row, _)| row);
                    super::super::append_history::preserve_removed(
                        dir, index, gone, cancel, &guarded,
                    )?;
                }
                super::super::append_cap::archive(
                    dir,
                    name,
                    &source,
                    &|row, _| goes.get(row).copied().unwrap_or(false),
                    cancel,
                    &guarded,
                )?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_journal_is_capped_before_its_bytes_run_out() {
        let limit = journal_io::MAX_BYTES;
        assert_eq!(bound(30_000, limit / 4 * 3, 40_000), 40_000);
        // Two kilobytes a row: half of the bytes are half as many rows.
        let bytes = 28_000 * 2048;
        assert!(bytes > limit / 4 * 3 && bytes < limit);
        assert_eq!(bound(28_000, bytes, 40_000), limit / 2 / 2048);
        // A smaller bound of the owner stays.
        assert_eq!(bound(28_000, bytes, 5_000), 5_000);
    }

    #[test]
    fn a_person_gives_up_only_own_rows_and_keeps_a_part() {
        // Alone: down to the bound, as ever.
        assert_eq!(surplus(700, 700, 1, 500), 200);
        assert_eq!(surplus(500, 500, 1, 500), 0);
        // With others: what is above the bound, down to an equal part.
        assert_eq!(surplus(700, 699, 2, 500), 200);
        assert_eq!(surplus(700, 300, 2, 500), 50);
        assert_eq!(surplus(700, 250, 2, 500), 0);
        // The others alone are near the hard limit: what is left of it is kept free.
        assert_eq!(surplus(49_500, 9_500, 2, 40_000), 500);
        assert_eq!(surplus(50_000, 150, 2, 40_000), 50);
        assert_eq!(surplus(50_000, 90, 2, 40_000), 0);
    }
}
