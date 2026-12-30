//! The vector of a question, and a recall that has to do without it (Ü114).
//!
//! All tables of a request search with one vector. If the model fails, or has not answered when a quarter
//! of the time is left, the cards are searched for the words of the question instead (`stages::words`). A
//! model that is only late may still answer meanwhile; then its vector counts after all. If it does not,
//! the answer says so in `degraded`.

use super::control::RecallControl;
use super::namespace_pipeline::{First, Pipeline, Table};
use super::stages::{StageError, StageSnapshot};
use crate::contract::{deadline_now, Cancel};
use crate::embedding::{EmbedError, EmbedKind, EmbeddingProvider, VectorSpaceIdentity};
use std::time::{Duration, Instant};

/// What is kept back for a search by words, at most.
const FOR_THE_WORDS: Duration = Duration::from_secs(3);

/// One attempt to get the vector. The tables of a request share its outcome, so they all go on with the
/// vector or all without.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Attempt {
    /// When the request stops waiting. The provider can go on and answer the next one.
    pub until: Instant,
    /// Whether an earlier attempt of this request was in vain.
    pub again: bool,
}

/// Both attempts, from now on. The first keeps back a quarter of the time that is left, the second one a
/// third of that for what follows a late vector. Without a deadline nothing has to be kept back.
fn attempts(cancel: &Cancel) -> Option<[Attempt; 2]> {
    let left = cancel.remaining()?;
    let rest = (left / 4).min(FOR_THE_WORDS);
    let attempt = |rest: Duration, again: bool| Attempt {
        until: deadline_now() + (left - rest),
        again,
    };
    Some([attempt(rest, false), attempt(rest / 3, true)])
}

impl Pipeline<'_> {
    /// The stages of one table, by the vector of the question or by its words. The words come with the
    /// error that made them necessary.
    pub(super) fn stages(
        &self,
        table: &Table<'_>,
        control: Option<&mut RecallControl>,
    ) -> Result<(StageSnapshot, Option<EmbedError>), StageError> {
        let Some(control) = control else {
            let found = self.snapshot(table, First::Vector(None), None);
            return found.map(|found| (found, None));
        };
        // Several vector spaces have their own way of doing without one of them.
        let attempts = if table.queries.is_multi_identity() {
            None
        } else {
            attempts(&control.cancel)
        };
        let first = First::Vector(attempts.map(|[first, _]| first));
        let (error, second) = match (self.snapshot(table, first, Some(&mut *control)), attempts) {
            (Err(StageError::Embed(error)), Some([_, second])) => (error, second),
            (found, _) => return found.map(|found| (found, None)),
        };
        // The soft budget saves work that takes long. Here the wait has used it up, and what follows takes
        // no time.
        let soft = std::mem::replace(&mut control.soft_fallback, false);
        let words = self.snapshot(table, First::Words, Some(&mut *control));
        control.soft_fallback = soft;
        let words = words?;
        if matches!(error, EmbedError::Cancelled(_)) && !control.cancel.is_cancelled() {
            match self.snapshot(table, First::Vector(Some(second)), Some(&mut *control)) {
                // The vector came too late for a search.
                Ok(found) if found.hydrated.is_empty() && control.cancel.is_cancelled() => {}
                Ok(found) => return Ok((found, None)),
                Err(StageError::Embed(_)) => {}
                Err(error) => return Err(error),
            }
        }
        Ok((words, Some(error)))
    }
}

/// The embedder of a recall that does not ask its model again.
pub(super) struct NoEmbedder<'a>(pub &'a dyn EmbeddingProvider);

impl EmbeddingProvider for NoEmbedder<'_> {
    fn identity(&self) -> &VectorSpaceIdentity {
        self.0.identity()
    }
    fn embed(&self, _: &[String], _: EmbedKind, _: &Cancel) -> Result<Vec<Vec<f32>>, EmbedError> {
        Err(EmbedError::Unavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::test_clock;

    #[test]
    fn a_quarter_of_the_time_is_kept_back_and_three_seconds_at_most() {
        let now = Instant::now();
        let ms = Duration::from_millis;
        test_clock::with(now, || {
            for (left, first, second) in [
                (600, 450, 550),
                (12_000, 9_000, 11_000),
                (45_000, 42_000, 44_000),
                (0, 0, 0),
            ] {
                let waits = attempts(&Cancel::with_deadline(now + ms(left)));
                let waits = waits.map(|waits| waits.map(|attempt| attempt.until - now));
                assert_eq!(waits, Some([ms(first), ms(second)]), "{left}");
            }
            assert_eq!(attempts(&Cancel::never()), None);
        });
    }
}
