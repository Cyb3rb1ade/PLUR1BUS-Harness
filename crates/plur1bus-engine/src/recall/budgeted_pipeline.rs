//! Budgeted production table pipeline with independent namespace clocks.

use std::{sync::Mutex, time::Instant};

use serde_json::{json, Value};

use super::{
    budget::RecallBudget,
    control::{RecallControl, Stop},
    filter::CandidateFilter,
    merge::NamespaceResult,
    namespace_pipeline::Pipeline,
    namespace_query::RequestQueries,
    namespaces::{CanonicalSource, NamespaceError, TableRecall},
    timing::Phase,
    widen::{notes::Note, width::Width, Widen},
};
use crate::store::Store;

struct Completed {
    namespace: Option<String>,
    phases: Vec<Phase>,
    stop: Option<Stop>,
    candidate_count: usize,
    notes: Vec<Note>,
    soft_reason: Option<&'static str>,
}

/// One request's table pipeline. All worker scopes settle before this object is read or dropped.
pub struct BudgetedPipeline<'a> {
    pipeline: Pipeline<'a>,
    filter: Option<&'a dyn CandidateFilter>,
    started: Instant,
    budget: RecallBudget,
    completed: Mutex<Vec<Completed>>,
    trace_policy: Option<std::sync::Arc<super::trace::TracePolicy>>,
    soft_fallback: bool,
    widen: Widen,
    own_work: Option<(Instant, f64)>,
}

impl<'a> BudgetedPipeline<'a> {
    /// Anchor every child at request entry, so queue time consumes the same hard budget.
    #[must_use]
    pub fn new(
        pipeline: Pipeline<'a>,
        filter: Option<&'a dyn CandidateFilter>,
        started: Instant,
        budget: RecallBudget,
    ) -> Self {
        Self {
            pipeline,
            filter,
            started,
            budget,
            completed: Mutex::new(Vec::new()),
            trace_policy: None,
            soft_fallback: true,
            widen: Widen::default(),
            own_work: None,
        }
    }

    /// What this recall may add to its own hits.
    #[must_use]
    pub(crate) fn with_widen(mut self, widen: Widen) -> Self {
        self.widen = widen;
        self
    }

    /// When the wait was over and what share of the soft budget is promised from then on.
    #[must_use]
    pub(crate) fn with_own_work(mut self, from: Instant, share: f64) -> Self {
        self.own_work = Some((from, share));
        self
    }

    /// Redact full source previews before any truncation; final serialization applies the caps.
    #[must_use]
    pub fn with_trace_policy(mut self, policy: std::sync::Arc<super::trace::TracePolicy>) -> Self {
        self.trace_policy = Some(policy);
        self
    }

    /// Honor the existing recall.softBudgetFallback switch without changing the hard deadline.
    #[must_use]
    pub fn with_soft_fallback(mut self, enabled: bool) -> Self {
        self.soft_fallback = enabled;
        self
    }

    fn control(&self) -> RecallControl {
        let mut control = RecallControl::new(self.started, self.budget, self.pipeline.cancel);
        control.trace_policy = self.trace_policy.clone();
        control.soft_fallback = self.soft_fallback;
        control.widen = self.widen;
        if let Some((from, share)) = self.own_work {
            control.timer.promise(from, share);
        }
        control
    }

    fn record(&self, namespace: Option<&str>, control: &RecallControl, candidate_count: usize) {
        self.completed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(Completed {
                namespace: namespace.map(str::to_owned),
                phases: control.timer.completed().to_vec(),
                stop: control.stopped(),
                candidate_count,
                notes: control.notes.clone(),
                soft_reason: control.soft_reason,
            });
    }

    /// What the additions of all tables could not do, and what the soft budget of one was lost to.
    pub(super) fn notes(&self) -> (Vec<Note>, Option<&'static str>) {
        let completed = self
            .completed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut ordered = completed.iter().collect::<Vec<_>>();
        ordered.sort_by(|left, right| left.namespace.cmp(&right.namespace));
        let notes = ordered.iter().flat_map(|child| child.notes.iter().copied());
        let reason = ordered.iter().find_map(|child| child.soft_reason);
        (notes.collect(), reason)
    }

    /// Deterministic delivery, independent of worker completion order.
    #[must_use]
    pub fn namespace_phases(&self) -> Vec<Value> {
        let completed = self
            .completed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut ordered = completed.iter().collect::<Vec<_>>();
        ordered.sort_by(|left, right| left.namespace.cmp(&right.namespace));
        ordered
            .into_iter()
            .flat_map(|child| {
                child.phases.iter().map(|phase| {
            json!({"namespace":child.namespace,"phase":phase.name,"ms":phase.milliseconds})
        })
            })
            .collect()
    }

    pub(super) fn candidate_count(&self) -> usize {
        self.completed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .map(|child| child.candidate_count)
            .sum()
    }

    /// Whether an actual table callback ran (missing read-only tables do not write ledgers).
    #[must_use]
    pub fn has_children(&self) -> bool {
        !self
            .completed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
    }

    /// Final stop classification. An explicit caller cancel supersedes all child results.
    #[must_use]
    pub fn stopped(&self) -> Option<Stop> {
        let mut control = self.control();
        if !control.checkpoint(false) {
            return control.stopped();
        }
        let completed = self
            .completed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        completed
            .iter()
            .filter_map(|child| child.stop)
            .max_by_key(|stop| match stop {
                Stop::SoftBudget => 0,
                Stop::Timeout => 1,
                Stop::Aborted => 2,
            })
    }
}

impl TableRecall for BudgetedPipeline<'_> {
    fn has_reranker(&self) -> bool {
        self.pipeline.has_reranker()
    }

    fn origin_filter(&self) -> Option<&super::origin::OriginFilter> {
        self.pipeline.origin_filter()
    }

    fn reserves_places(&self) -> bool {
        self.widen.scope_arm.is_some()
    }

    fn width(&self) -> Option<Width> {
        self.widen.width
    }

    fn recall(
        &self,
        namespace: Option<&str>,
        store: &Store,
        canonical: CanonicalSource,
        queries: &RequestQueries,
    ) -> Result<NamespaceResult, NamespaceError> {
        let mut control = self.control();
        let result = self.pipeline.recall_controlled(
            namespace,
            store,
            canonical,
            queries,
            Some(&mut control),
            self.filter,
        );
        control.checkpoint(false);
        self.record(
            namespace,
            &control,
            result.as_ref().map_or(0, |rows| rows.candidate_count),
        );
        result
    }

    fn rerank_merged(
        &self,
        result: &mut NamespaceResult,
        queries: &RequestQueries,
    ) -> Result<(), NamespaceError> {
        let mut control = self.control();
        if !control.checkpoint(true) {
            self.record(None, &control, 0);
            return Ok(());
        }
        let Some(reranker) = self.pipeline.reranker else {
            return Ok(());
        };
        let bounded = super::control::BoundReranker {
            provider: reranker,
            cancel: &control.cancel,
        };
        control.timer.start("global_rerank");
        let outcome = super::namespace_rerank::apply(
            result,
            queries.query(),
            &bounded,
            &control.cancel,
            self.pipeline.finalise_limits.reranker_fallback_on_error,
        );
        control.timer.end("global_rerank");
        let cancelled = !control.checkpoint(false);
        self.record(None, &control, 0);
        if cancelled {
            Ok(())
        } else {
            outcome
        }
    }
}

/// Contract degradation is content-free and soft-budget fallback is not a capability failure.
#[must_use]
pub fn degradation(stop: Option<Stop>) -> Option<Value> {
    match stop {
        Some(Stop::Timeout) => Some(json!({"reason":"timeout","capability":"recall"})),
        Some(Stop::Aborted) => Some(json!({"reason":"aborted","capability":"recall"})),
        _ => None,
    }
}
