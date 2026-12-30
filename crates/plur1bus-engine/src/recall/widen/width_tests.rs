//! When an answer grows, and what the reranker is asked for it.
#![allow(clippy::unwrap_used, reason = "a broken fixture stops the test")]
use super::*;
use std::sync::Mutex;

const WIDTH: Width = Width {
    on: true,
    min_anchor: 0.5,
    most: 50,
    chars: 32_000,
};

fn cards(scores: &[f64]) -> Vec<Value> {
    let card = |(at, score): (usize, &f64)| json!({"entry":{"id":at},"rerankScore":score});
    scores.iter().enumerate().map(card).collect()
}

/// The decision about an answer with room for twelve, and how many cards came on top.
fn split(width: Width, scores: &[f64]) -> (usize, &'static str, usize) {
    let mut cards = cards(scores);
    let (decision, added) = width.split(&mut cards, 12);
    assert_eq!(decision.from, 12);
    (decision.to, decision.reason, added.len())
}

/// Twelve cards with this score and behind them the others.
fn behind(first: f64, rest: &[f64]) -> Vec<f64> {
    [&[first; 12][..], rest].concat()
}

#[test]
fn an_answer_grows_only_where_many_more_are_as_good() {
    assert_eq!(
        split(WIDTH, &behind(0.9, &[0.8; 9])),
        (21, "many-as-good", 9)
    );
    assert_eq!(
        split(WIDTH, &behind(0.9, &[0.8; 60])),
        (50, "many-as-good", 38)
    );
    assert_eq!(split(WIDTH, &behind(0.9, &[0.8; 5])), (12, "few-more", 0));
    // Under 0.55 of the third hit, and under 0.35.
    assert_eq!(
        split(WIDTH, &behind(0.9, &[0.49; 20])),
        (12, "scores-drop", 0)
    );
    assert_eq!(
        split(WIDTH, &behind(0.6, &[0.34; 20])),
        (12, "scores-drop", 0)
    );
    assert_eq!(split(WIDTH, &behind(0.9, &[])), (12, "no-more-cards", 0));
    assert_eq!(split(WIDTH, &[]), (12, "not-reranked", 0));
}

#[test]
fn without_good_hits_an_answer_stays() {
    // One lucky match is no direction.
    let scores = [&[0.95, 0.9][..], &[0.49; 30]].concat();
    assert_eq!(split(WIDTH, &scores), (12, "no-good-hits", 0));
    let lower = Width {
        min_anchor: 0.45,
        ..WIDTH
    };
    assert_eq!(split(lower, &scores).1, "many-as-good");
}

#[test]
fn shadow_only_says_it() {
    let shadow = Width { on: false, ..WIDTH };
    assert_eq!(
        split(shadow, &behind(0.9, &[0.8; 9])),
        (21, "many-as-good", 0)
    );
}

#[test]
fn scores_of_the_vector_search_say_nothing() {
    let mut cards = (0..40)
        .map(|at| json!({"entry":{"id":at},"score":0.9}))
        .collect();
    let (decision, added) = WIDTH.split(&mut cards, 12);
    assert_eq!(
        (decision.reason, added.len(), cards.len()),
        ("not-reranked", 0, 40)
    );
}

#[test]
fn a_card_that_only_the_counting_check_lets_through_is_not_added() {
    let mut cards = cards(&behind(0.9, &[0.8; 9]));
    // One of them among the usual ones: there it stays, as it was served before.
    for at in [3, 13, 15] {
        not_added(&mut cards[at]);
    }
    let (decision, added) = WIDTH.split(&mut cards, 12);
    let ids = added
        .iter()
        .map(|card| card["entry"]["id"].as_u64().unwrap());
    assert_eq!(
        (decision.to, ids.collect::<Vec<_>>()),
        (19, vec![12, 14, 16, 17, 18, 19, 20])
    );
    assert_eq!(
        cards.len(),
        14,
        "the usual ones and what is cut behind them"
    );
    assert!(cards
        .iter()
        .chain(&added)
        .all(|card| card[NOT_ADDED].is_null()));
}

/// Knows the score of each document and remembers how many it was asked about.
struct Known {
    scores: Vec<f64>,
    asked: Mutex<Vec<usize>>,
    fails_from: usize,
}

impl Known {
    fn new(scores: Vec<f64>) -> Self {
        Self {
            scores,
            asked: Mutex::default(),
            fails_from: usize::MAX,
        }
    }
}

impl Reranker for Known {
    fn rerank(
        &self,
        _: &str,
        docs: &[String],
        top_n: usize,
        _: &Cancel,
    ) -> Result<Vec<RerankHit>, RerankError> {
        let mut asked = self.asked.lock().unwrap();
        asked.push(docs.len());
        if asked.len() > self.fails_from {
            return Err(RerankError::Unavailable);
        }
        let score = |doc: &String| self.scores[doc.parse::<usize>().unwrap()];
        let mut hits = docs.iter().map(score).enumerate().collect::<Vec<_>>();
        hits.sort_by(|left, right| right.1.total_cmp(&left.1));
        let hit = |(at, score): (usize, f64)| RerankHit {
            index: (at as u64).into(),
            score: serde_json::Number::from_f64(score).unwrap(),
        };
        Ok(hits.into_iter().take(top_n).map(hit).collect())
    }

    fn empty_result_is_valid(&self) -> bool {
        true
    }
}

fn limits(rerank_candidates: f64) -> FinaliseLimits {
    FinaliseLimits {
        top_n: 12.,
        budget: 12.,
        rerank_candidates,
        defer_final_cap: true,
        dedup_enabled: false,
        dedup_jaccard: 0.78,
        candidate_hard_limit: 100.,
        summary_max_words: 150.,
        reranker_fallback_on_error: true,
        canonical_count: 0.,
    }
}

/// The best documents of fifty, and the size of every call.
fn asked(known: Known) -> (Vec<u64>, Vec<usize>) {
    let mut limits = limits(40.);
    let docs = (0..50).map(|at| at.to_string()).collect::<Vec<_>>();
    let ranked = {
        let steps = WIDTH.in_two_steps(&known, &mut limits).unwrap();
        steps.rerank("q", &docs, 100, &Cancel::never()).unwrap()
    };
    assert_eq!(limits.rerank_candidates, 50.);
    let best = ranked.iter().map(|hit| hit.index.as_u64().unwrap());
    (best.collect(), known.asked.into_inner().unwrap())
}

#[test]
fn the_others_are_asked_about_only_where_the_answer_may_grow() {
    let steep = [vec![0.9; 12], vec![0.1; 28], vec![0.99; 10]].concat();
    let (best, calls) = asked(Known::new(steep));
    assert_eq!((best.len(), calls), (40, vec![40]));
    let flat = [vec![0.9; 40], vec![0.1; 9], vec![0.95]].concat();
    let (best, calls) = asked(Known::new(flat.clone()));
    assert_eq!((best[0], best.len(), calls), (49, 50, vec![40, 10]));
    // A second call that fails takes nothing away.
    let broken = Known {
        fails_from: 1,
        ..Known::new(flat)
    };
    let (best, calls) = asked(broken);
    assert_eq!((best.len(), calls), (40, vec![40, 10]));
}

#[test]
fn a_reranker_that_sees_everything_is_left_alone() {
    let known = Known::new(Vec::new());
    for candidates in [0., 50., 80., f64::NAN] {
        let mut limits = limits(candidates);
        assert!(
            WIDTH.in_two_steps(&known, &mut limits).is_none(),
            "{candidates}"
        );
        assert!(limits.rerank_candidates.is_nan() || limits.rerank_candidates == candidates);
    }
}
