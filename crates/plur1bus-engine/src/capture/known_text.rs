//! Whether a stored card makes a new text superfluous (RS2-7d).
//!
//! Never if the card was certainly made in another chat ([`elsewhere`]): each chat keeps what was said in
//! it. A card nobody knows the chat of still counts, so an old card does not make every text come twice.
//!
//! Where the origin check is applied (`active`) a card also counts only if this request could read it.
//! Otherwise a text could be dropped for the sake of a card its speaker never gets to see, and nothing
//! would find what was just said; `skipped` would also tell that there is such a card. If the check
//! cannot answer, the text is stored: one card too many is better than one that is lost.

use super::dedupe;
use crate::{
    context::RequestContext,
    contract::{HostServices, MemoryRow, StoreError},
    ops::memory::ReadStores,
    recall::{
        acl,
        lifecycle::is_recall_entry_live,
        origin::{elsewhere, OriginFilter, RequestChat, RowOrigin, Surface},
        tombstone_mask::TombstoneMask,
    },
    store::Store,
};
use std::{cell::OnceCell, path::Path, sync::Arc};

/// How many nearest cards are looked at, step by step. One is enough unless it says the same and is
/// from another chat, or not for this one to read. The last step is a limit and not a guess at the
/// number of chats: more than this many cards with one text, none of which counts, means that one more
/// does not matter, while each further step reads four times as many rows with their vectors.
const NEAREST: [usize; 5] = [1, 10, 40, 160, 640];

/// The cards one request may be told it has already.
pub(crate) struct KnownText<'a> {
    request: &'a RequestContext,
    chat: RequestChat,
    host: &'a dyn HostServices,
    base: &'a Path,
    sources: Option<&'a dyn ReadStores>,
    /// `None` inside where the check is not applied.
    check: OnceCell<Option<OriginFilter>>,
}

impl<'a> KnownText<'a> {
    /// `sources` are the tables of the request; without them a table answers for itself alone.
    pub(crate) fn new(
        request: &'a RequestContext,
        host: &'a dyn HostServices,
        base: &'a Path,
        sources: Option<&'a dyn ReadStores>,
    ) -> Self {
        Self {
            request,
            chat: RequestChat::from_request(request),
            host,
            base,
            sources,
            check: OnceCell::new(),
        }
    }

    /// The check of a recall by this request, where it is applied. Built when a text was found.
    fn check(&self) -> Option<&OriginFilter> {
        self.check
            .get_or_init(|| {
                let config = serde_json::to_value(self.host.config()).ok()?;
                let filter = OriginFilter::new(self.request, Surface::Recall, &config, self.base);
                if !filter.is_active() {
                    return None;
                }
                if let Some(sources) = self.sources {
                    let tables = sources.sources(self.request).ok();
                    filter.attach(tables.map(|tables| {
                        let store = |table: crate::ops::memory::ReadSource| table.store;
                        tables.into_iter().map(store).collect::<Vec<Arc<Store>>>()
                    }));
                }
                Some(filter)
            })
            .as_ref()
    }

    /// Whether the origin check is applied to what this request reads.
    pub(crate) fn is_checked(&self) -> bool {
        self.check().is_some()
    }

    /// Whether `card`, which says the same, counts for this request.
    pub(crate) fn counts(&self, store: &Store, card: &MemoryRow, session_key: &str) -> bool {
        !elsewhere(&RowOrigin::new(session_key, &card.origin), &self.chat)
            && self.check().is_none_or(|filter| {
                is_recall_entry_live(card, self.host.now_ms(), None)
                    && acl::allowed(card, self.request).is_ok()
                    && TombstoneMask::new(self.base)
                        .masks(card)
                        .is_ok_and(|gone| !gone)
                    && filter.keeps(store, card).unwrap_or(false)
            })
    }

    /// Whether a text with this vector is stored already.
    pub(crate) fn is_stored(
        &self,
        store: &Store,
        vector: &[f32],
        threshold: f64,
    ) -> Result<bool, StoreError> {
        let mut seen = 0;
        for limit in NEAREST {
            let nearest = store.search_capture_duplicates(vector, limit)?;
            let exhausted = nearest.len() < limit;
            // Nearest first; the ones of the step before did not count.
            for (card, session_key) in nearest.iter().skip(seen) {
                if !dedupe::is_duplicate(Some(card), threshold) {
                    return Ok(false);
                }
                if self.counts(store, &card.row, session_key) {
                    return Ok(true);
                }
            }
            if exhausted {
                break;
            }
            seen = limit;
        }
        Ok(false)
    }
}
