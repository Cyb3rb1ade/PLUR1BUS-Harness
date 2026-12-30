//! `recall.scopeArm`: a second vector search, in the chats the best hits are from (Ü48, Ü70).
//!
//! In a large table the nearest cards come from everywhere, and those of the conversation a question is about can stand
//! behind cards of others that happen to sound alike. The first hits say which conversation that is. This searches once
//! more with only their chats in front of the search. What it brings stands behind every hit of the search itself, and
//! up to three of its cards have a reserved place where the list is cut (`widen::places`).

use super::*;
use crate::recall::widen::{
    below,
    places::{self, SCOPE_ARM},
    ScopeArm,
};
use std::{cmp::Reverse, collections::HashSet};

/// How many of the first hits say which chats are searched.
const SEEDS: usize = 3;
/// How many cards are looked at for each one the arm may add, and the least and most of all.
const LOOK: usize = 6;
const LOOK_LEAST: usize = 60;
const LOOK_MOST: usize = 200;
/// The score of its cards, as a share of that of the last hit.
const SHARE: f64 = 0.95;

/// The cards of these chats that the search did not bring, those with most words of the question first.
///
/// # Errors
///
/// A table, deletion registry or origin check that cannot be read. Then the arm brings nothing.
pub(super) fn search(
    input: &StageInput<'_>,
    arm: ScopeArm,
    strict: Option<&OriginFilter>,
    hits: &[Hit],
    vector: &[f32],
    sink: &dyn DenialSink,
) -> Result<(Vec<Hit>, Vec<Rejection>), StageError> {
    let mut rejections = Vec::new();
    let chats = chats(input, arm, hits).map_err(StageError::Store)?;
    let Some(weakest) = hits.last().filter(|_| !chats.is_empty()) else {
        return Ok((Vec::new(), rejections));
    };
    let scale = input.limits.score_scale;
    let minimum = scale.threshold(input.limits.recall_min_score);
    let filter = RowFilter {
        valid_at: input.clocks.valid_at,
        sessions: Some(chats),
        ..readable(input).map_err(StageError::Store)?
    };
    let read = |limit: usize| {
        let found = input.store.search(vector, limit, &filter)?;
        Ok(Batch {
            exhausted: found.len() < limit,
            beyond: found
                .last()
                .is_some_and(|last| scale.distance_score(f64::from(last.distance)) < minimum),
            items: found,
        })
    };
    let look = (arm.max_added * LOOK).clamp(LOOK_LEAST, LOOK_MOST);
    let found = match strict.or(input.origin) {
        Some(origin) => origin.fetch(input.store, look, &refused(input), read, |scored| {
            Some(&scored.row)
        }),
        None => read(look).map(|batch| batch.items),
    }
    .map_err(StageError::Store)?;
    let known = hits
        .iter()
        .map(|hit| hit.id.as_str())
        .collect::<HashSet<_>>();
    let mut added = found
        .into_iter()
        .filter(|scored| {
            let score = scale.distance_score(f64::from(scored.distance));
            score >= minimum
                && (scale == ScoreScale::Legacy
                    || (score.is_finite() && scale.accepts_vector(&scored.row.vector)))
                && !known.contains(scored.row.id.as_str())
        })
        .map(|scored| Hit {
            depth: None,
            id: scored.row.id.clone(),
            row: Some(scored.row),
            score: below(weakest.score, SHARE),
            source: SCOPE_ARM,
        })
        .collect::<Vec<_>>();
    reject_inactive(input, &mut added, &mut rejections);
    added.retain(|hit| acl_allows(input, hit, "scope-arm-acl", sink, &mut rejections));
    let mut added = retain_unmasked(input, added, &mut rejections)?;
    let words = words(input.query);
    // The order of the search decides between equals.
    added.sort_by_cached_key(|hit| Reverse(shared(&words, hit)));
    added.truncate(arm.max_added);
    Ok((added, rejections))
}

/// The hits of the search and behind them the cards of the arm, as many as a recall works with.
pub(super) fn joined(input: &StageInput<'_>, mut hits: Vec<Hit>, added: Vec<Hit>) -> Vec<Hit> {
    hits.extend(added);
    let most = input.limits.candidate_hard_limit.clamp(1, 100);
    let kept = places::kept(hits.len(), most, |at| hits[at].source == SCOPE_ARM)
        .into_iter()
        .collect::<HashSet<_>>();
    let mut place = 0..;
    hits.retain(|_| place.next().is_some_and(|at| kept.contains(&at)));
    hits
}

/// The stored chats of the first hits, the one with most of them first.
fn chats(input: &StageInput<'_>, arm: ScopeArm, hits: &[Hit]) -> Result<Vec<String>, StoreError> {
    let seeds = hits
        .iter()
        .take(SEEDS)
        .map(|hit| hit.id.as_str())
        .collect::<Vec<_>>();
    let sessions = input.store.sessions_of(&seeds)?;
    let mut chats: Vec<(&String, usize)> = Vec::new();
    for session in seeds.iter().filter_map(|id| sessions.get(*id)) {
        match chats.iter_mut().find(|(known, _)| *known == session) {
            Some((_, times)) => *times += 1,
            None => chats.push((session, 1)),
        }
    }
    chats.sort_by_key(|(_, times)| Reverse(*times));
    let chats = chats.into_iter().take(arm.max_chats);
    Ok(chats.map(|(session, _)| session.clone()).collect())
}

fn words(text: &str) -> HashSet<String> {
    text.to_lowercase()
        .split(|letter: char| !letter.is_alphanumeric())
        .filter(|word| word.chars().count() >= 3)
        .map(str::to_owned)
        .collect()
}

fn shared(asked: &HashSet<String>, hit: &Hit) -> usize {
    let text = hit.row.as_ref().map(|row| {
        let text = if row.text.is_empty() {
            &row.summary
        } else {
            &row.text
        };
        words(text)
    });
    text.map_or(0, |words| asked.intersection(&words).count())
}
