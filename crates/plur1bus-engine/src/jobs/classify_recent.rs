//! Classify recent private cards. Provider failures leave their type eligible for retry.
use super::{
    lance_scope::LanceScope,
    llm::{has_direct_transport, CompleteFor, JobCompletion},
    registry::{JobBody, JobContext, JobReport},
};
use crate::{
    capture::{
        critical,
        critical_review::{content, is_critical, whole_messages, Reviews, MAX_LOOKBACK_HOURS},
    },
    contract::{Cancel, EngineError, JobName, JobOutcome, StoreError},
    recall::{acl, tombstone_mask::TombstoneMask},
    text::json::parse_json,
};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

const LIMIT: Duration = Duration::from_secs(300);
/// No new question to the model after this, so that the last one can still be answered.
const LAST_CALL: Duration = Duration::from_secs(240);
const LOOKBACK_HOURS: i64 = 24;
const CARDS_PER_RUN: i64 = 100;
const MAX_CARDS_PER_RUN: i64 = 500;
pub(crate) struct ClassifyRecent {
    pub scope: Arc<LanceScope>,
    pub base: PathBuf,
    pub completion: Option<Arc<CompleteFor>>,
}

impl JobBody for ClassifyRecent {
    fn name(&self) -> JobName {
        JobName::ClassifyRecent
    }

    fn run(&self, context: &JobContext, cancel: &Cancel) -> Result<JobReport, EngineError> {
        let started = Instant::now();
        let cancel = cancel.limited_to(started + LIMIT);
        let authority = context.authority()?;
        let host = self.scope.operations.host();
        let config = serde_json::to_value(host.config()).map_err(|_| StoreError::Corrupt)?;
        let settings = &config["criticalPush"];
        if settings["enabled"] == false {
            return Ok(skip("criticalPush_disabled"));
        }
        let Some(completion) = JobCompletion::resolve(
            authority,
            self.completion.as_deref(),
            self.scope.operations.host_handle(),
            &config,
            "criticalPush",
            settings,
        ) else {
            return Ok(skip(if has_direct_transport(settings) {
                "direct-feature-route-unavailable"
            } else {
                "no_llm_config"
            }));
        };
        let (principal, agent) = authority.caller();
        let _operation = self.scope.operations.enter(principal, agent)?;
        if let Some(skip) = self.scope.check_publishing(authority, &cancel)? {
            return Ok(skip);
        }
        let request = authority.request();
        let Some(store) = self.scope.stores.existing_private(request)? else {
            return Ok(JobReport::completed());
        };
        let number = |key: &str, otherwise: i64, most: i64| {
            let value = settings[key]
                .as_f64()
                .map_or(otherwise, |value| value as i64);
            value.clamp(1, most)
        };
        let hours = number("lookbackHours", LOOKBACK_HOURS, MAX_LOOKBACK_HOURS);
        let most = number("maxCardsPerRun", CARDS_PER_RUN, MAX_CARDS_PER_RUN);
        let mut filter = LanceScope::filter(authority);
        filter.since = Some(context.now_ms.saturating_sub(hours * 3_600_000));
        let reviews = Reviews::new(&self.base);
        let tombstones = TombstoneMask::new(&self.base);
        let mut rows = Vec::new();
        for row in store.classifiable_cards(&filter, context.now_ms)? {
            cancel.check()?;
            if row.stored_by == context.agent.as_str()
                && row.workspace_key == request.workspace_key
                && acl::allowed(&row, request).is_ok()
                && !tombstones.masks(&row)?
            {
                rows.push(row);
            }
        }
        let whole_of = whole_messages(&rows, &cancel)?;
        let (mut calls, mut classified, mut chunks, mut errors, mut deferred) = (0, 0, 0, 0, 0);
        for row in rows
            .iter()
            .filter(|row| !whole_of.contains_key(row.id.as_str()))
        {
            // What is left comes with the next run, as long as it is not too old by then.
            if calls >= most || calls > 0 && started.elapsed() >= LAST_CALL {
                deferred += 1;
                continue;
            }
            if let Some(skip) = self.scope.check(authority, &cancel)? {
                return Ok(skip);
            }
            if tombstones.refreshed().masks(row)? {
                continue;
            }
            calls += 1;
            let kind = match critical::classify_with_limit(
                content(row),
                &completion,
                Some(crate::jobs::llm::Purpose::Encoding.max_tokens()),
                &cancel,
            ) {
                Ok(kind) => kind,
                Err(_) => {
                    cancel.check()?;
                    crate::rpc::diagnostics::degraded("jobs", "classify-completion-failed");
                    errors += 1;
                    continue;
                }
            };
            let provenance = parse_json(
                &serde_json::json!({
                    "sourceMessageRole":row.source_message_role, "origin":row.origin,
                    "neverForget":row.never_forget, "importance":row.importance,
                    "coreMemoryScore":row.core_memory_score,
                })
                .to_string(),
            )
            .map_err(|_| StoreError::Corrupt)?;
            let kind = if kind != "fakt" && !critical::eligible(&provenance) {
                "note"
            } else {
                kind
            };
            let _mutation = self.scope.operations.mutation()?;
            if let Some(skip) = self.scope.check(authority, &cancel)? {
                return Ok(skip);
            }
            let fresh = tombstones.refreshed();
            if fresh.masks(row)? {
                continue;
            }
            // The parts of a message say what the message says. With another type of their own they would
            // give away in recall what waits for an answer.
            let mut group = vec![row];
            for part in &rows {
                if whole_of.get(part.id.as_str()) == Some(&row.id.as_str()) && !fresh.masks(part)? {
                    group.push(part);
                }
            }
            let now = host.now_ms();
            if is_critical(kind) {
                reviews.begin(&group, kind, now, &cancel)?;
            }
            let written = store.classify_cards(&filter, now, &group, kind)?;
            classified += written.min(1);
            chunks += written.saturating_sub(1);
        }
        context.note_count("classified", classified)?;
        context.note_count("skippedChunks", chunks)?;
        context.note_count("errors", errors)?;
        context.note_count("deferred", deferred)?;
        if errors > 0 {
            return Ok(JobReport {
                outcome: JobOutcome::Incomplete,
                reason: Some("classification_transport_failed".into()),
            });
        }
        Ok(JobReport::completed())
    }
}

fn skip(reason: &str) -> JobReport {
    JobReport {
        outcome: JobOutcome::Skipped,
        reason: Some(reason.into()),
    }
}
