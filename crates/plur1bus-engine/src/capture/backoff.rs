//! When what is held up gets its next look. Every key waits for itself: one that stays held up
//! for good keeps no other waiting.
use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

/// How long after work was left behind the recovery comes back for it. Every time that does not
/// help doubles the wait, up to the longest.
pub(crate) const RETRY_FIRST: Duration = Duration::from_secs(1);
const RETRY_LONGEST: Duration = Duration::from_secs(60 * 60);
/// What is due this soon goes with the round that runs.
const TOGETHER: Duration = Duration::from_millis(250);
/// How long a round waits for the attempts it started. A slower one goes on by itself.
pub(crate) const ROUND_PATIENCE: Duration = Duration::from_secs(5);

/// The next look of each key, and how long it waits for that.
#[derive(Default)]
pub(crate) struct Waits(Mutex<HashMap<String, (Instant, Duration)>>);

impl Waits {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, (Instant, Duration)>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether this key gets a look in the round that began at `round`. One without a look so
    /// far does.
    pub(crate) fn due(&self, key: &str, round: Instant) -> bool {
        let waits = self.lock();
        waits.get(key).is_none_or(|(at, _)| *at <= round + TOGETHER)
    }

    /// The look of this round did not help.
    pub(crate) fn later(&self, key: &str, round: Instant) {
        let mut waits = self.lock();
        let before = waits.get(key).map_or(RETRY_FIRST, |(_, wait)| *wait);
        waits.insert(key.to_owned(), next(before, round));
    }

    /// Nothing holds this key up any more, or something new does.
    pub(crate) fn over(&self, key: &str) {
        self.lock().remove(key);
    }

    /// Leave only the keys that still wait; whether others went.
    pub(crate) fn keep(&self, waits_still: impl Fn(&str) -> bool) -> bool {
        let mut waits = self.lock();
        let before = waits.len();
        waits.retain(|key, _| waits_still(key));
        waits.len() < before
    }

    /// The round is over. What was due and has not ended yet waits on.
    pub(crate) fn settle(&self, round: Instant) {
        for wait in self.lock().values_mut() {
            if wait.0 <= round + TOGETHER {
                *wait = next(wait.1, round);
            }
        }
    }

    /// When the next look is due; `None` when nothing waits.
    pub(crate) fn next(&self) -> Option<Instant> {
        self.lock().values().map(|(at, _)| *at).min()
    }
}

fn next(before: Duration, round: Instant) -> (Instant, Duration) {
    let wait = (before * 2).min(RETRY_LONGEST);
    (round + wait, wait)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// After the first second: 2, 4, 8 ... seconds, up to an hour, each key for itself.
    #[test]
    fn a_key_that_stays_held_up_keeps_no_other_waiting() {
        let (waits, start) = (Waits::default(), Instant::now());
        let mut round = start;
        let mut pauses = Vec::new();
        for _ in 0..14 {
            assert!(waits.due("stuck", round));
            waits.later("stuck", round);
            let at = waits.next().unwrap_or(start);
            pauses.push((at - round).as_secs());
            assert!(!waits.due("stuck", round));
            round = at;
        }
        assert_eq!(pauses[..4], [2, 4, 8, 16]);
        assert_eq!(pauses[11..], [3600, 3600, 3600]);
        assert!(waits.due("new", start));
        waits.later("new", start);
        assert_eq!(waits.next(), Some(start + Duration::from_secs(2)));
        waits.over("new");
        assert_eq!(waits.next(), Some(round));
        // A look that has not ended when its round has waits on, and never comes at once again.
        waits.settle(round);
        assert_eq!(waits.next(), Some(round + Duration::from_secs(3600)));
        assert!(waits.keep(|key| key != "stuck"));
        assert_eq!(waits.next(), None);
    }
}
