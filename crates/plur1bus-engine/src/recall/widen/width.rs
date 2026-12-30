//! `recall.adaptiveWidth`: more cards in an answer whose good ones do not end at its usual number (Ü45, Ü70).
//!
//! A reranker gives every card a score of its own. Mostly the scores drop behind the first few, and the usual number of
//! cards holds all that matter. Where many more are about as good, the question has many answers ("Which films did we
//! talk about?"), and the usual number cuts some of them off. Then the answer takes those too, and says to its reader
//! that they can belong to different things.
//!
//! This is no help for a question without a good hit: there more cards are more noise, so below `minAnchorScore` the
//! answer stays as it is. It also stays as it is without a reranker. The score of the vector search says how near a card
//! is, not how good, and near cards lie close together for every question.
//!
//! The reranker sees the usual number of candidates first. Only where the good ones go on past the usual answer does it
//! see the others, in a second call.

use super::places;
use crate::{
    contract::{Cancel, RerankHit},
    embedding::{model_selection::ModelSelection, RerankError, Reranker},
    recall::{candidate::RecallCandidate, finalise::FinaliseLimits},
};
use serde_json::{json, Value};
use std::time::Duration;

/// Which hit the others are held against. One card can be a lucky match, three are a direction.
const ANCHOR: usize = 2;
/// What a card behind the usual number needs at least: this score, and this share of the anchor's.
const LEAST: f64 = 0.35;
const SHARE: f64 = 0.55;
/// How many such cards there have to be for an answer to grow, and for a second call.
const ENOUGH: usize = 6;
const ENOUGH_TO_ASK_AGAIN: usize = 1;
/// Time for asking which cards may be among the added ones.
pub(crate) const LIMIT: Duration = Duration::from_millis(300);
/// Marks a card that is served only because the origin check does no more than count. It takes none of the added places.
const NOT_ADDED: &str = "_notAdded";

/// What such an answer says about itself, behind the usual notes.
pub(crate) const FOR_THE_READER: &str = concat!(
    "\nSCOPE CHECK: More records than usual fit this question. They can be of different people, times and conversations. ",
    "Before you put them together, check for each that it is about what was asked, and say so where you cannot tell.",
);

/// The setting, where it is `shadow` or `on`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Width {
    /// `false` for `shadow`: only say what would have been done.
    pub(crate) on: bool,
    /// The least score of the third hit.
    pub(crate) min_anchor: f64,
    /// Most cards of an answer.
    pub(crate) most: usize,
    /// Most characters of the memory block of such an answer.
    pub(crate) chars: usize,
}

/// What the scores say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Decision {
    /// The usual number of cards.
    pub(crate) from: usize,
    /// The number the scores speak for; the same where they do not speak for more.
    pub(crate) to: usize,
    /// One of a few fixed words.
    pub(crate) reason: &'static str,
}

/// One place of a ranked list.
#[derive(Clone, Copy, Debug)]
struct Place {
    /// `None` where the reranker said nothing.
    score: Option<f64>,
    /// Whether the card may be one of the added ones.
    free: bool,
}

impl Width {
    /// What a card behind the usual number needs, or why no card is good enough for one.
    fn floor(&self, scores: &[Place]) -> Result<f64, &'static str> {
        let at = ANCHOR.min(scores.len().saturating_sub(1));
        let anchor = scores
            .get(at)
            .and_then(|place| place.score)
            .ok_or("not-reranked")?;
        if anchor >= self.min_anchor {
            Ok(LEAST.max(anchor * SHARE))
        } else {
            Err("no-good-hits")
        }
    }

    fn decide(&self, list: &[Place], usual: usize, enough: usize) -> Decision {
        let stays = |reason| Decision {
            from: usual,
            to: usual,
            reason,
        };
        let floor = match self.floor(list) {
            Ok(floor) => floor,
            Err(reason) => return stays(reason),
        };
        let Some(rest) = list.get(usual..).filter(|rest| !rest.is_empty()) else {
            return stays("no-more-cards");
        };
        let good = rest.iter().filter(|place| place.fits(floor)).count();
        if good == 0 {
            stays("scores-drop")
        } else if good < enough {
            stays("few-more")
        } else {
            Decision {
                from: usual,
                to: self.most.min(usual + good).max(usual),
                reason: "many-as-good",
            }
        }
    }

    /// What an answer with room for `usual` cards is to hold. The added cards are taken out of `cards`, which has the
    /// usual ones first, and come back separately. In `shadow` there are none.
    pub(crate) fn split(&self, cards: &mut Vec<Value>, usual: usize) -> (Decision, Vec<Value>) {
        let list = cards
            .iter()
            .map(|card| Place {
                score: card["rerankScore"]
                    .as_f64()
                    .filter(|score| score.is_finite()),
                free: card[NOT_ADDED].is_null(),
            })
            .collect::<Vec<_>>();
        for card in cards.iter_mut() {
            if let Some(fields) = card.as_object_mut() {
                fields.remove(NOT_ADDED);
            }
        }
        let decision = self.decide(&list, usual, ENOUGH);
        let mut added = Vec::new();
        if let (true, Ok(floor)) = (self.on && decision.to > usual, self.floor(&list)) {
            // The others stay where they are: the usual answer is cut from the list as always.
            for (card, place) in cards.split_off(usual).into_iter().zip(&list[usual..]) {
                if added.len() < decision.to - usual && place.fits(floor) {
                    added.push(card);
                } else {
                    cards.push(card);
                }
            }
        }
        (decision, added)
    }

    /// Let this reranker see more candidates, but only if it has to. `None` where it sees all of them already.
    pub(crate) fn in_two_steps<'a>(
        self,
        reranker: &'a dyn Reranker,
        limits: &mut FinaliseLimits,
    ) -> Option<InTwoSteps<'a>> {
        let number = |value: f64| {
            if value.is_finite() {
                value.max(0.) as usize
            } else {
                0
            }
        };
        let (usual, cap) = (number(limits.top_n), number(limits.rerank_candidates));
        let first = usual.max(cap);
        if cap == 0 || first >= self.most {
            return None;
        }
        limits.rerank_candidates = self.most as f64;
        Some(InTwoSteps {
            reranker,
            width: self,
            usual,
            first,
        })
    }
}

impl Place {
    fn fits(&self, floor: f64) -> bool {
        self.free && self.score.is_some_and(|score| score >= floor)
    }
}

/// Mark a card that only a counting origin check lets through.
pub(crate) fn not_added(card: &mut Value) {
    card[NOT_ADDED] = json!(true);
}

/// A reranker that is asked about the usual candidates, and about the rest only where the answer may grow.
pub(crate) struct InTwoSteps<'a> {
    reranker: &'a dyn Reranker,
    width: Width,
    usual: usize,
    /// How many candidates it sees without this setting.
    first: usize,
}

impl InTwoSteps<'_> {
    /// The candidates with those of the first call in front, in the order they would have without this setting.
    pub(crate) fn first_in_front(&self, candidates: Vec<RecallCandidate>) -> Vec<RecallCandidate> {
        let of_the_arm = |at: usize| candidates[at].source == places::SCOPE_ARM;
        let first = places::kept(candidates.len(), self.first, of_the_arm);
        let rest = (0..candidates.len()).filter(|at| !first.contains(at));
        let order = first.iter().copied().chain(rest).collect::<Vec<_>>();
        order.into_iter().map(|at| candidates[at].clone()).collect()
    }
}

impl Reranker for InTwoSteps<'_> {
    fn model_selections(&self) -> Vec<ModelSelection> {
        self.reranker.model_selections()
    }

    fn rerank(
        &self,
        query: &str,
        docs: &[String],
        top_n: usize,
        cancel: &Cancel,
    ) -> Result<Vec<RerankHit>, RerankError> {
        let (first, rest) = docs.split_at(self.first.min(docs.len()));
        let mut ranked = self.reranker.rerank(query, first, top_n, cancel)?;
        if rest.is_empty() {
            return Ok(ranked);
        }
        let list = ranked
            .iter()
            .map(|hit| Place {
                score: hit.score.as_f64(),
                free: true,
            })
            .collect::<Vec<_>>();
        let decision = self.width.decide(&list, self.usual, ENOUGH_TO_ASK_AGAIN);
        if decision.to == self.usual {
            return Ok(ranked);
        }
        // What the first call said stands without the second one.
        let Ok(more) = self.reranker.rerank(query, rest, top_n, cancel) else {
            return Ok(ranked);
        };
        for hit in more {
            let Some(at) = hit.index.as_u64().filter(|at| *at < rest.len() as u64) else {
                continue;
            };
            ranked.push(RerankHit {
                index: (first.len() as u64 + at).into(),
                score: hit.score,
            });
        }
        let score = |hit: &RerankHit| hit.score.as_f64().unwrap_or(f64::NEG_INFINITY);
        ranked.sort_by(|left, right| score(right).total_cmp(&score(left)));
        ranked.truncate(top_n);
        Ok(ranked)
    }

    fn empty_result_is_valid(&self) -> bool {
        self.reranker.empty_result_is_valid()
    }

    fn invalidate_egress(&self) {
        self.reranker.invalidate_egress();
    }
}

#[cfg(test)]
#[path = "width_tests.rs"]
mod tests;
