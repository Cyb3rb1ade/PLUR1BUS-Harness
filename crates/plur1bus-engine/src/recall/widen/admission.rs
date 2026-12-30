//! The checks a card passes that recall did not find itself. One function for every addition, so that none of them can
//! forget one.

use crate::{
    context::RequestContext,
    contract::{MemoryRow, StoreError},
    recall::{
        acl::{self, DenialSink},
        lifecycle::is_recall_entry_live,
        origin::OriginFilter,
        tombstone_mask::TombstoneMask,
    },
    store::Store,
};

/// Who asks, when, and which checks apply.
pub(crate) struct Admission<'a> {
    pub(crate) store: &'a Store,
    pub(crate) context: &'a RequestContext,
    pub(crate) denials: &'a dyn DenialSink,
    pub(crate) tombstones: Option<&'a TombstoneMask>,
    /// The check of the request. It counts what it is asked, so it is asked about added cards too.
    pub(crate) origin: Option<&'a OriginFilter>,
    /// [`OriginFilter::for_added`], where the one above only counts.
    pub(crate) strict: Option<&'a OriginFilter>,
    pub(crate) now_ms: i64,
    pub(crate) valid_at: Option<i64>,
}

impl Admission<'_> {
    /// Which of these rows may be served, in their order.
    ///
    /// # Errors
    ///
    /// A deletion registry or a table that cannot be read. Then none of them may.
    pub(crate) fn admits(&self, rows: &[&MemoryRow]) -> Result<Vec<bool>, StoreError> {
        let mut admitted = Vec::with_capacity(rows.len());
        for row in rows {
            admitted.push(self.readable(row)?);
        }
        for origin in [self.origin, self.strict].into_iter().flatten() {
            let asked = (0..rows.len())
                .filter(|&at| admitted[at])
                .collect::<Vec<_>>();
            let cards = asked.iter().map(|&at| rows[at]).collect::<Vec<_>>();
            for (at, verdict) in asked.into_iter().zip(origin.judge(self.store, &cards)?) {
                admitted[at] = verdict.keeps();
            }
        }
        Ok(admitted)
    }

    /// Alive, allowed and not forgotten. Only such a row is asked about its chat (R3).
    fn readable(&self, row: &MemoryRow) -> Result<bool, StoreError> {
        if !is_recall_entry_live(row, self.now_ms, self.valid_at) {
            return Ok(false);
        }
        if let Err(rule) = acl::allowed(row, self.context) {
            self.denials.denied(&row.id, rule.name(), self.context);
            return Ok(false);
        }
        self.tombstones
            .map_or(Ok(true), |mask| Ok(!mask.masks(row)?))
    }
}
