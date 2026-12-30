//! `recall.neighborExpansion`: the messages next to a hit, from the same chat (Ü48, Ü70).
//!
//! The search finds the sentence that is like the question. The answer often stands in the message before or after it,
//! in words the question does not have. Around each of the first hits this takes the nearest messages of the same chat
//! on both sides and puts them right below the hit.
//!
//! All hits are read about together, in two rounds at most: an hour around each hit, then three days around those that
//! still miss a neighbour. A read that is cut off holds arbitrary cards and not the nearest ones, so it is thrown away;
//! if that was the first one, the second looks at five minutes instead.
//!
//! A neighbour is the nearest card that may be served. One that may not is as good as absent, and the next one takes its
//! place. A neighbour that the search had already found further down moves up instead of being added.

use super::{admission::Admission, below, notes::Cause, Neighbors};
use crate::{
    contract::{MemoryRow, StoreError},
    recall::namespace_entry::project_entry,
    store::{
        lance::session_rows::{SessionRow, Stretch},
        time_limit,
    },
};
use serde_json::{json, Value};
use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    time::Duration,
};

/// How many reads there are at most.
const ROUNDS: usize = 2;
const FIRST_MS: i64 = 3_600_000;
const FAR_MS: i64 = 3 * 86_400_000;
/// The second round after a first one that was cut off.
const TIGHT_MS: i64 = 300_000;
/// How many cards one read takes for each hit.
const READ_PER_HIT: usize = 80;
/// What each message away from the hit takes from its score.
const STEP: f64 = 0.05;

/// The cards next to one hit, nearest first: what was said before it, and after it.
type Around = [Vec<MemoryRow>; 2];

/// What came of it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Outcome {
    /// Neighbours in the list now, added or moved up.
    pub(crate) placed: usize,
    /// Why there may be fewer than there could be.
    pub(crate) cause: Option<Cause>,
}

struct Anchor {
    /// Its place in the list.
    place: usize,
    id: String,
    session: String,
    created: i64,
}

/// Give the first hits of a finished list their neighbours. `memories` are the wrappers of one table, best first, and
/// `left` is the time the request still has.
pub(crate) fn add(
    settings: Neighbors,
    admission: &Admission<'_>,
    memories: &mut Vec<Value>,
    left: Option<Duration>,
) -> Outcome {
    let limit = left.map_or(settings.limit, |left| left.min(settings.limit));
    // What a round completed stays when the next one is not.
    let mut around: Vec<Around> = Vec::new();
    around.resize_with(settings.max_hits.min(memories.len()), Around::default);
    let mut cut_off = false;
    let found = time_limit::within(limit, || {
        find(settings, admission, memories, &mut around, &mut cut_off)
    });
    let cause = match found {
        Ok(Some(())) => cut_off.then_some(Cause::CutOff),
        Ok(None) => Some(Cause::TimeLimit),
        Err(_) => {
            return Outcome {
                placed: 0,
                cause: Some(Cause::Failed),
            }
        }
    };
    let mark = |row: &MemoryRow, added: &mut Value| {
        if let Some(origin) = admission.origin {
            origin.mark(admission.store, row, added);
        }
    };
    Outcome {
        placed: place(settings, &mark, &around, memories),
        cause,
    }
}

fn find(
    settings: Neighbors,
    admission: &Admission<'_>,
    memories: &[Value],
    around: &mut [Around],
    cut_off: &mut bool,
) -> Result<(), StoreError> {
    let first = &memories[..around.len()];
    let ids = first
        .iter()
        .map(|hit| hit["entry"]["id"].as_str().unwrap_or_default())
        .collect::<Vec<_>>();
    let mut sessions = admission.store.sessions_of(&ids)?;
    let mut open = Vec::new();
    for (place, (hit, id)) in first.iter().zip(&ids).enumerate() {
        let created = hit["entry"]["createdAt"].as_f64().unwrap_or(0.) as i64;
        if let Some(session) = sessions.remove(*id).filter(|_| created > 0) {
            open.push(Anchor {
                place,
                id: (*id).to_owned(),
                session,
                created,
            });
        }
    }
    let mut asked = HashMap::new();
    let mut span = FIRST_MS;
    for _ in 0..ROUNDS {
        if open.is_empty() {
            break;
        }
        let most = open.len() * READ_PER_HIT;
        let mut cards = admission
            .store
            .cards_in(&stretches(&open, span), most + 1)?;
        if cards.len() > most {
            *cut_off = true;
            span = TIGHT_MS;
            continue;
        }
        cards.sort_by(in_order);
        let sides = open
            .iter()
            .map(|anchor| sides(&cards, anchor, span))
            .collect::<Vec<_>>();
        ask(settings.window, admission, &sides, &mut asked)?;
        for (anchor, sides) in open.iter().zip(sides) {
            around[anchor.place] = sides.map(|side| kept(settings.window, &side, &asked));
        }
        let missing = |side: &Vec<MemoryRow>| side.len() < settings.window;
        open.retain(|anchor| around[anchor.place].iter().any(missing));
        span = FAR_MS;
    }
    Ok(())
}

/// The time around these hits, one stretch where two of them meet.
fn stretches(anchors: &[Anchor], span: i64) -> Vec<Stretch> {
    let mut all = anchors
        .iter()
        .map(|anchor| Stretch {
            session: anchor.session.clone(),
            from: anchor.created.saturating_sub(span).max(0),
            until: anchor.created.saturating_add(span),
        })
        .collect::<Vec<_>>();
    all.sort_by(|a, b| (&a.session, a.from).cmp(&(&b.session, b.from)));
    let mut joined: Vec<Stretch> = Vec::new();
    for next in all {
        match joined.last_mut() {
            Some(last) if last.session == next.session && next.from <= last.until => {
                last.until = last.until.max(next.until);
            }
            _ => joined.push(next),
        }
    }
    joined
}

fn created(card: &SessionRow) -> f64 {
    card.row.created_at.as_f64().unwrap_or(0.)
}

/// The order of the conversation. Question and answer of one turn are stored with one time, so the role decides.
fn in_order(left: &SessionRow, right: &SessionRow) -> Ordering {
    let role = |card: &SessionRow| match card.row.source_message_role.as_str() {
        "user" => 0,
        "assistant" => 1,
        _ => 2,
    };
    left.session
        .cmp(&right.session)
        .then_with(|| created(left).total_cmp(&created(right)))
        .then_with(|| left.row.source_turn_id.cmp(&right.row.source_turn_id))
        .then_with(|| role(left).cmp(&role(right)))
        .then_with(|| left.row.id.cmp(&right.row.id))
}

/// The other messages before and after a hit, nearest first, one card for each.
fn sides<'a>(cards: &'a [SessionRow], anchor: &Anchor, span: i64) -> [Vec<&'a SessionRow>; 2] {
    // A hit that is not there itself was changed in the meantime.
    let Some(at) = cards.iter().position(|card| card.row.id == anchor.id) else {
        return Default::default();
    };
    let hit = &cards[at];
    let pick = |walk: &mut dyn Iterator<Item = &'a SessionRow>| {
        let mut messages = HashSet::new();
        walk.take_while(|card| {
            card.session == hit.session && (created(card) - created(hit)).abs() <= span as f64
        })
        .filter(|card| !same_message(&hit.row, &card.row))
        // A message that is stored whole stands for its parts.
        .filter(|card| !cards.iter().any(|whole| covers(&whole.row, &card.row)))
        .filter(|card| {
            messages.insert(if card.row.chunk_group_id.is_empty() {
                &card.row.id
            } else {
                &card.row.chunk_group_id
            })
        })
        .collect::<Vec<_>>()
    };
    [
        pick(&mut cards[..at].iter().rev()),
        pick(&mut cards[at + 1..].iter()),
    ]
}

fn same_message(left: &MemoryRow, right: &MemoryRow) -> bool {
    let one_group = !left.chunk_group_id.is_empty() && left.chunk_group_id == right.chunk_group_id;
    one_group || covers(left, right) || covers(right, left)
}

/// Whether `whole` is the message that `part` was cut from.
fn covers(whole: &MemoryRow, part: &MemoryRow) -> bool {
    let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    whole.chunk_group_id.is_empty()
        && !part.chunk_group_id.is_empty()
        && !part.source_turn_id.is_empty()
        && whole.source_turn_id == part.source_turn_id
        && whole.source_message_role == part.source_message_role
        && words(&whole.text).contains(&words(&part.text))
}

/// Ask about the nearest cards of every side until each has its number or runs out. All sides are asked about together,
/// so most of the time this is one question.
fn ask(
    window: usize,
    admission: &Admission<'_>,
    sides: &[[Vec<&SessionRow>; 2]],
    asked: &mut HashMap<String, bool>,
) -> Result<(), StoreError> {
    loop {
        let mut next: Vec<&MemoryRow> = Vec::new();
        for side in sides.iter().flatten() {
            let hopeful = side
                .iter()
                .filter(|card| asked.get(&card.row.id) != Some(&false))
                .take(window);
            for card in hopeful {
                let new = !asked.contains_key(&card.row.id)
                    && !next.iter().any(|known| known.id == card.row.id);
                if new {
                    next.push(&card.row);
                }
            }
        }
        if next.is_empty() {
            return Ok(());
        }
        let admitted = admission.admits(&next)?;
        asked.extend(next.iter().map(|row| row.id.clone()).zip(admitted));
    }
}

fn kept(window: usize, side: &[&SessionRow], asked: &HashMap<String, bool>) -> Vec<MemoryRow> {
    side.iter()
        .filter(|card| asked.get(&card.row.id) == Some(&true))
        .take(window)
        .map(|card| card.row.clone())
        .collect()
}

/// One of the hits the neighbours stand next to, as the search ranked it.
struct Hit {
    id: Value,
    score: f64,
    reranked: bool,
}

/// Put them into the list. Better hits come first, and of one hit the nearer message. `mark` writes down what the origin
/// check said about a card.
fn place(
    settings: Neighbors,
    mark: &dyn Fn(&MemoryRow, &mut Value),
    around: &[Around],
    memories: &mut Vec<Value>,
) -> usize {
    let number = |value: &Value| value.as_f64().filter(|score| score.is_finite());
    let score_of = |hit: &Value| number(&hit["rerankScore"]).or_else(|| number(&hit["score"]));
    // Read before anything moves: a hit that moves up as somebody's neighbour does not lift its own.
    let hits = memories[..around.len()]
        .iter()
        .map(|hit| Hit {
            id: hit["entry"]["id"].clone(),
            score: score_of(hit).unwrap_or(0.),
            reranked: number(&hit["rerankScore"]).is_some(),
        })
        .collect::<Vec<_>>();
    let listed = memories.len();
    let mut placed: HashSet<String> = HashSet::new();
    for (hit, around) in hits.iter().zip(around) {
        for step in 0..settings.window {
            let value = below(hit.score, 1. - STEP * (step + 1) as f64);
            for row in around.iter().filter_map(|side| side.get(step)) {
                if placed.len() == settings.max_added {
                    return placed.len();
                }
                let known = (0..listed).find(|&at| memories[at]["entry"]["id"] == *row.id);
                // The merge puts everything a reranker judged in front of what it did not.
                let better = |at: usize| match (number(&memories[at]["rerankScore"]), hit.reranked)
                {
                    (Some(old), true) => old >= value,
                    (None, true) => false,
                    (Some(_), false) => true,
                    (None, false) => score_of(&memories[at]).is_some_and(|old| old >= value),
                };
                if placed.contains(&row.id) || known.is_some_and(better) {
                    continue;
                }
                placed.insert(row.id.clone());
                let at = known.unwrap_or_else(|| {
                    let mut added = json!({"entry":project_entry(row)});
                    mark(row, &mut added);
                    memories.push(added);
                    memories.len() - 1
                });
                let neighbor = &mut memories[at];
                neighbor["score"] = json!(value);
                neighbor["source"] = json!("neighbor");
                neighbor["neighborOf"] = hit.id.clone();
                if hit.reranked {
                    neighbor["rerankScore"] = json!(value);
                }
            }
        }
    }
    placed.len()
}

#[cfg(test)]
#[path = "neighbors_tests.rs"]
mod tests;
