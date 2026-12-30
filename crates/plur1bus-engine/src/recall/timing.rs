//! Content-free monotonic phase timing, independent for each namespace worker.

use serde_json::{json, Value};
use std::time::Instant;

const MAX_COMPLETED_PHASES: usize = 32;
/// See [`PhaseTimer::promise`].
const MOST_AFTER_STAGES_MS: f64 = 2_000.0;

/// One completed bounded phase, without request text or collaborator errors.
#[derive(Clone, Debug)]
pub struct Phase {
    /// Engine-owned phase name.
    pub name: &'static str,
    /// Non-negative monotonic duration.
    pub milliseconds: f64,
}

/// A request or child-table clock. Namespace workers never mutate a shared active phase.
pub struct PhaseTimer {
    started: Instant,
    active: Option<(&'static str, Instant)>,
    completed: Vec<Phase>,
    errors: Vec<(&'static str, String)>,
    soft_ms: f64,
    /// Time before the soft budget began to count.
    soft_from_ms: f64,
    hard_ms: f64,
    /// How long the recall waited before its own work began, as far as somebody said so.
    waited_ms: f64,
    /// Until when it has its share of the soft budget for that work, whatever the wait was (Ü71).
    promised_ms: Option<f64>,
}

impl PhaseTimer {
    /// Anchor at request entry, including earlier admission/queue time.
    #[must_use]
    pub fn new(started: Instant, soft_ms: f64, hard_ms: f64) -> Self {
        Self {
            started,
            active: None,
            completed: Vec::new(),
            errors: Vec::new(),
            soft_ms,
            soft_from_ms: 0.0,
            hard_ms,
            waited_ms: 0.0,
            promised_ms: None,
        }
    }

    /// However long the recall waited until `from`, it has `share` of its soft budget for its own work
    /// from then on. A part of the hard limit stays for what comes after the last stage: two seconds,
    /// but never more than a quarter. A share of nothing changes nothing.
    pub(crate) fn promise(&mut self, from: Instant, share: f64) {
        self.waited_ms = from.saturating_duration_since(self.started).as_secs_f64() * 1000.0;
        if share > 0.0 {
            let rest = MOST_AFTER_STAGES_MS.min(self.hard_ms / 4.0);
            let until = self.waited_ms + self.soft_ms * share.min(1.0);
            self.promised_ms = Some(until.min(self.hard_ms - rest));
        }
    }

    /// When the soft budget is over, in milliseconds from the start. Never earlier than without a promise.
    fn soft_end_ms(&self) -> f64 {
        let plain = self.soft_from_ms + self.soft_ms;
        self.promised_ms.map_or(plain, |until| until.max(plain))
    }

    /// What a recall that is out of its soft budget lost it to: to the wait in front of it (`queue`), or
    /// to its own work (`processing`), whichever took longer.
    pub(crate) fn soft_reason(&self) -> &'static str {
        if self.waited_ms > self.elapsed_ms() - self.waited_ms {
            "queue"
        } else {
            "processing"
        }
    }

    /// The soft budget begins `ms` later than it did: a wait that is not the recall's own
    /// work does not cost it a stage. The hard limit stays where it is.
    pub fn delay_soft_budget(&mut self, ms: f64) {
        self.soft_from_ms += ms.max(0.0);
    }

    /// The soft budget itself, in milliseconds.
    #[must_use]
    pub fn soft_budget_ms(&self) -> f64 {
        self.soft_ms
    }

    /// Begin an engine-owned phase, closing a different outstanding phase first.
    pub fn start(&mut self, name: &'static str) {
        if let Some((previous, at)) = self.active {
            if previous != name {
                self.record(previous, at.elapsed().as_secs_f64() * 1000.0);
            }
        }
        self.active = Some((name, Instant::now()));
    }

    /// Close only the matching phase; unmatched ends cannot corrupt another phase.
    pub fn end(&mut self, name: &'static str) {
        if let Some((active, at)) = self.active {
            if active == name {
                self.record(name, at.elapsed().as_secs_f64() * 1000.0);
                self.active = None;
            }
        }
    }

    /// Record a classified failure, never retaining a collaborator error payload.
    pub fn fail(&mut self, name: &'static str) {
        self.errors.push((
            name,
            chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        ));
        cap(&mut self.errors);
        if self.active.is_some_and(|(active, _)| active == name) {
            self.active = None;
        }
    }

    /// Add an independently measured phase without touching the current phase.
    pub fn record(&mut self, name: &'static str, milliseconds: f64) {
        self.completed.push(Phase {
            name,
            milliseconds: if milliseconds.is_finite() {
                milliseconds.max(0.0)
            } else {
                0.0
            },
        });
        cap(&mut self.completed);
    }

    /// Elapsed monotonic request time in milliseconds.
    #[must_use]
    pub fn elapsed_ms(&self) -> f64 {
        self.started.elapsed().as_secs_f64() * 1000.0
    }

    /// Node uses a strict comparison against the soft budget.
    #[must_use]
    pub fn soft_exceeded(&self) -> bool {
        self.elapsed_ms() > self.soft_end_ms()
    }

    /// Completed phases for bounded namespace timing delivery.
    #[must_use]
    pub fn completed(&self) -> &[Phase] {
        &self.completed
    }

    /// Node-shaped summary; failure strings and phase names are engine-owned.
    #[must_use]
    pub fn summary(&self) -> Value {
        json!({"elapsedMs":self.elapsed_ms(), "softBudgetMs":self.soft_ms, "hardTimeoutMs":self.hard_ms,
            "activePhase":self.active.map(|(name,_)|name),
            "completed":self.completed.iter().map(|phase|json!({"phase":phase.name,"ms":phase.milliseconds})).collect::<Vec<_>>(),
            "errors":self.errors.iter().map(|(name, at)|json!({"phase":name,"error":"phase failed","at":at})).collect::<Vec<_>>(),
            "exceededBudget":self.soft_exceeded()})
    }
}

fn cap<T>(values: &mut Vec<T>) {
    let excess = values.len().saturating_sub(MAX_COMPLETED_PHASES);
    values.drain(..excess);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// A clock whose recall waited and has worked since, both in milliseconds.
    fn clock(waited: u64, worked: u64, soft: f64, hard: f64, share: f64) -> PhaseTimer {
        let before = |ms: u64| Instant::now().checked_sub(Duration::from_millis(ms));
        let from = before(worked).unwrap_or_else(Instant::now);
        let started = from.checked_sub(Duration::from_millis(waited));
        let mut timer = PhaseTimer::new(started.unwrap_or(from), soft, hard);
        timer.promise(from, share);
        timer
    }

    #[test]
    fn a_wait_leaves_a_share_of_the_soft_budget() {
        let timer = clock(5_000, 100, 4_000.0, 20_000.0, 0.5);
        assert_eq!(timer.soft_end_ms(), 7_000.0);
        assert!(!timer.soft_exceeded());
        // Without the promise the same recall has no time at all.
        let timer = clock(5_000, 100, 4_000.0, 20_000.0, 0.0);
        assert_eq!(timer.soft_end_ms(), 4_000.0);
        assert!(timer.soft_exceeded());
        assert_eq!(timer.soft_reason(), "queue");
    }

    #[test]
    fn a_short_wait_changes_nothing() {
        let timer = clock(100, 3_950, 4_000.0, 20_000.0, 0.5);
        assert_eq!(timer.soft_end_ms(), 4_000.0);
        assert!(timer.soft_exceeded());
        assert_eq!(timer.soft_reason(), "processing");
    }

    #[test]
    fn the_hard_limit_keeps_a_rest() {
        // 0.5 of 400 ms after 390 ms would be 590 of 600 ms.
        let timer = clock(390, 0, 400.0, 600.0, 0.5);
        assert_eq!(timer.soft_end_ms(), 450.0);
        // The rest never takes from the soft budget itself.
        let timer = clock(390, 0, 590.0, 600.0, 1.0);
        assert_eq!(timer.soft_end_ms(), 590.0);
    }
}
