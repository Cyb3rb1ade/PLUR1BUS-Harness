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

/// How many cards that say the same are looked at. This is a limit and not a guess at the number of
/// chats: if none of so many cards with one text counts, one more does not matter, and the text is
/// stored. Only the ids and chats of these cards are read.
const NEAREST: usize = 640;
/// How many whole cards are read at once where the check needs them.
const CARDS: usize = 40;

/// Whether a plugin wrote one of these tables, or it cannot be told.
fn from_plugin(tables: Option<&[Arc<Store>]>) -> bool {
    tables.is_none_or(|tables| {
        tables
            .iter()
            .any(|table| !matches!(table.origin_unverified_now(), Ok(false)))
    })
}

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
                let mut filter =
                    OriginFilter::new(self.request, Surface::Recall, &config, self.base);
                let tables = || {
                    let tables = self.sources?.sources(self.request).ok()?;
                    let store = |table: crate::ops::memory::ReadSource| table.store;
                    Some(tables.into_iter().map(store).collect::<Vec<Arc<Store>>>())
                };
                if filter.is_active() {
                    if self.sources.is_some() {
                        filter.attach(tables());
                    }
                    return Some(filter);
                }
                // A chat that reads a plugin's table finds only what it said itself (RS2-11a), so only
                // that makes a text superfluous. The deletion records are not asked about: a text that
                // is stored twice does no harm.
                if self.sources.is_none() || !filter.may_open_imported() {
                    return None;
                }
                let tables = tables();
                if !from_plugin(tables.as_deref()) || !filter.open_imported() {
                    return None;
                }
                filter.attach(tables);
                Some(filter)
            })
            .as_ref()
    }

    /// Whether `card`, which says the same, counts for this request.
    pub(crate) fn counts(&self, store: &Store, card: &MemoryRow, session_key: &str) -> bool {
        !self.elsewhere(&RowOrigin::new(session_key, &card.origin)) && self.readable(store, card)
    }

    /// Whether a card was certainly made in another chat. The check may know this one by more names.
    fn elsewhere(&self, card: &RowOrigin) -> bool {
        elsewhere(card, &self.chat) && self.check().is_none_or(|filter| !filter.same_chat(card))
    }

    /// Whether this request could read `card`; always where the check is not applied.
    fn readable(&self, store: &Store, card: &MemoryRow) -> bool {
        self.check().is_none_or(|filter| {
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
        let near = store.chats_within(vector, dedupe::too_far(threshold), NEAREST)?;
        let same = near.iter().filter(|card| {
            let score = dedupe::distance_to_score(card["_distance"].as_f64());
            dedupe::score_is_duplicate(score, threshold)
                && !self.elsewhere(&RowOrigin::from_json_row(card))
        });
        let ids = same
            .filter_map(|card| card["id"].as_str())
            .collect::<Vec<_>>();
        if self.check().is_none() {
            return Ok(!ids.is_empty());
        }
        for ids in ids.chunks(CARDS) {
            // Cards that cannot be read back do not count either.
            let cards = store.get_many(ids).unwrap_or_default();
            if cards.values().any(|card| self.readable(store, card)) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}
