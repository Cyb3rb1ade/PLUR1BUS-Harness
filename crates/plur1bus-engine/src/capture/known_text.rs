//! Whether a stored card makes a new text superfluous (RS2-7d, Ü96).
//!
//! What such a card has to say is asked in `merge_policy`. With `exact` it is found by its text and was
//! certainly made in this chat. A chat nobody knows is not this one, so an old card costs one more card for
//! a text that is said again. Only a table that cannot say of any card where it comes from is not asked: the
//! new card could not say it either.
//!
//! With `semantic` a near vector finds it, and it does not count if it was certainly made in another chat
//! ([`elsewhere`]): each chat keeps what was said in it. A card nobody knows the chat of still counts there.
//!
//! Where the origin check is applied (`active`) a card also counts only if this request could read it.
//! Otherwise a text could be dropped for the sake of a card its speaker never gets to see, and nothing
//! would find what was just said; `skipped` would also tell that there is such a card. If the check
//! cannot answer, the text is stored: one card too many is better than one that is lost.

use super::{dedupe, merge_policy::MergePolicy};
use crate::{
    context::RequestContext,
    contract::{EngineError, HostServices, MemoryRow},
    ops::memory::ReadStores,
    recall::{
        acl,
        lifecycle::is_recall_entry_live,
        origin::{
            elsewhere, relation, sensitivity::SensitivityColumns, OriginFilter, Relation,
            RequestChat, RowOrigin, Surface,
        },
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

    /// Whether `card`, which says the same, counts for this request. `session_key` is `None` where the table
    /// cannot tell.
    pub(crate) fn counts(
        &self,
        store: &Store,
        card: &MemoryRow,
        session_key: Option<&str>,
        policy: MergePolicy,
    ) -> bool {
        let from = RowOrigin::new(session_key.unwrap_or_default(), &card.origin);
        let counts = match policy {
            MergePolicy::Exact => session_key.is_none() || self.here(&from),
            MergePolicy::Semantic => !self.elsewhere(&from),
        };
        counts && self.readable(store, card)
    }

    /// Whether a card was certainly made in this chat. The check may know it by more names.
    fn here(&self, card: &RowOrigin) -> bool {
        relation(card, &self.chat, None) == Relation::SameChat
            || self.check().is_some_and(|filter| filter.same_chat(card))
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

    /// Whether a card is stored already that says all `new` says, the card this request would store.
    pub(crate) fn is_stored(
        &self,
        store: &Store,
        new: &MemoryRow,
        vector: &[f32],
        threshold: f64,
        policy: MergePolicy,
    ) -> Result<bool, EngineError> {
        // Above one nothing is near enough, not even the same text. That is how the question is switched off.
        if !dedupe::score_is_duplicate(1.0, threshold) {
            return Ok(false);
        }
        let found = match policy {
            MergePolicy::Exact => store.with_text(&new.text, NEAREST)?,
            MergePolicy::Semantic => {
                store.chats_within(vector, dedupe::too_far(threshold), NEAREST)?
            }
        };
        let schema = store.arrow_schema();
        let tells = |column: &str| schema.index_of(column).is_ok();
        let counts = |card: &&serde_json::Value| {
            let from = RowOrigin::from_json_row(card);
            let private = SensitivityColumns::from_json_row(card).as_private_as(&new.text);
            (private || !tells("sensitivity"))
                && match policy {
                    MergePolicy::Exact => !tells("sessionKey") || self.here(&from),
                    MergePolicy::Semantic => {
                        let score = dedupe::distance_to_score(card["_distance"].as_f64());
                        dedupe::score_is_duplicate(score, threshold) && !self.elsewhere(&from)
                    }
                }
        };
        let ids = found.iter().filter(counts);
        let ids = ids
            .filter_map(|card| card["id"].as_str())
            .collect::<Vec<_>>();
        for ids in ids.chunks(CARDS) {
            // Cards that cannot be read back do not count.
            for card in store.get_many(ids).unwrap_or_default().values() {
                if policy.stands_for(card, new)? && self.readable(store, card) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}
