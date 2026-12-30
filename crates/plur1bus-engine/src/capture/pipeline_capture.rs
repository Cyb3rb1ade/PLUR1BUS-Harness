//! Primary capture work precedes optional Neo queue maintenance on every exit path.
use super::super::accept::RecoverySteps;
use super::super::admission::{
    expired, row_digest, scope_of, Admission, Assessment, Begin, Entry, Phase, Record,
};
use super::super::drain_lane;
use super::super::failure::{self, FailureClass, MAX_RECOVERY_ATTEMPTS};
use super::super::queue::QueueMeta;
use super::super::replay_guard::{acknowledge, turn_key_of};
use super::super::replayed;
use super::super::shared_scope::PolicyDecision;
use super::super::ROUND_PATIENCE;
use super::*;
use crate::contract::MemoryRow;
use crate::neo::turn_batch::MessageMetadata;
use crate::recall::origin::CardOrigin;
use crate::store::{origin_stamp::OriginStamp, tombstone::TombstoneRegistry};
use std::sync::atomic::Ordering::SeqCst;
use std::time::{Duration, Instant};

fn maintenance() -> EngineError {
    EngineError::NotAvailable {
        reason: "workspace-maintenance".into(),
    }
}
/// The operator has to act before the work can go on: maintenance, or a key file or the ID
/// of a root to repair.
fn waits_for_operator(error: &EngineError) -> bool {
    matches!(error, EngineError::NotAvailable { reason } if reason == "workspace-maintenance")
        || crate::context::workspace_keys::refusal(error).is_some()
        || crate::store::root_id::refusal(error).is_some()
}
impl CaptureWorker for CapturePipeline {
    fn inventory(&self, cancel: &Cancel) -> Result<(), EngineError> {
        // Directory entries only (RE-D162): which owner scopes retain a record, and what
        // nobody owns. No host is asked, no file is read, no lease is taken.
        let inventory = self.admissions.inventory(cancel)?;
        self.foreign
            .store(inventory.foreign, std::sync::atomic::Ordering::Release);
        if inventory.foreign > 0 {
            self.warn(
                &StoreError::Corrupt.into(),
                CaptureLogStage::CapturePipeline,
                inventory.foreign as u64,
            );
        }
        self.retained.replace(inventory.scopes);
        self.remove_stale(cancel);
        match &self.neo {
            Some(neo) => neo.inventory(cancel),
            None => Ok(()),
        }
    }

    fn has_retained(&self) -> bool {
        self.retained.waiting() || self.neo.as_ref().is_some_and(|neo| neo.has_retained())
    }

    fn recover_retained(self: Arc<Self>, steps: &RecoverySteps) {
        // Prepared plans first: a record may wait for one. What still does after its attempt is
        // held up and gets another one ([`Self::retry_held_up`]).
        if let Some(neo) = &self.neo {
            neo.recover_retained(&steps.bounds());
        }
        self.pass(steps, Reach::All);
        self.take_up_entries(steps, Instant::now());
        self.sweep_set_aside(&steps.shutdown);
    }

    fn retry_held_up(self: Arc<Self>, steps: &RecoverySteps) -> Option<Instant> {
        let round = Instant::now();
        let plans = self.neo.as_ref().map(|neo| {
            // A plan that was finished may have added entries that no drain stands for.
            let retried = neo.retry_retained(&steps.bounds(), round);
            self.entries_open.fetch_or(retried.finished, SeqCst);
            retried.next
        });
        self.retry_scopes(steps, round);
        self.take_up_entries(steps, round);
        self.retry_drains(round);
        let next = [
            plans.flatten(),
            self.looks.next(),
            self.owed_waits.next(),
            self.unfinished.next(round),
        ];
        let next = next.into_iter().flatten().min();
        if next.is_none() {
            self.told.over();
        }
        next
    }

    fn on_left_behind(&self, wake: Arc<dyn Fn() + Send + Sync>) {
        self.retained.on_mark(wake.clone());
        self.unfinished.on_left(wake.clone());
        if let Some(neo) = &self.neo {
            neo.on_left_behind(wake);
        }
    }

    fn expire_retained(self: Arc<Self>, steps: &RecoverySteps) {
        self.pass(steps, Reach::Expired);
        self.remove_stale(&steps.shutdown);
        self.sweep_set_aside(&steps.shutdown);
        if let Some(neo) = &self.neo {
            neo.expire_retained(&steps.bounds());
        }
    }

    fn recover_owner(
        self: Arc<Self>,
        steps: &RecoverySteps,
        turn: &TurnRecord,
        context: &RequestContext,
        cancel: &Cancel,
    ) {
        if let Some(neo) = &self.neo {
            neo.recover_owner(turn, context, cancel, &steps.bounds());
        }
        // This caller's own scope, and in any other only this very turn: join the attempt in
        // flight or start the one attempt, and wait for it at most as long as the scope's own
        // budget and the turn's own cancellation allow. Whatever comes of it, the turn goes on.
        if let Ok(scope) = scope_of(context.agent_id.as_str(), &context.owner_user_id) {
            for other in self.retained.concerned() {
                let wait = cancel.limited_to(Instant::now() + self.scope_budget());
                if other == scope {
                    // A sweep in flight resumes nothing: after it the turn starts the one
                    // attempt that does (RE-D163).
                    self.retained.recover_own(
                        &scope,
                        "capture-recovery",
                        &wait,
                        &steps.shutdown,
                        || {
                            let (this, steps, key) = (self.clone(), steps.clone(), scope.clone());
                            move || this.recover_scope(&steps, &key, Reach::All)
                        },
                    );
                } else if matches!(
                    self.admissions.retained_turn(&other, turn, cancel),
                    Ok(Some(_))
                ) {
                    // The same turn may wait in another person's scope: `memory add` delivers
                    // it as the local owner's, the Core's journal replays it as the CLI
                    // caller's. Identical turns wait for each other anyway (the turn lease),
                    // so this one first has that record, and only that one, recovered for its
                    // owner.
                    self.recover_turn_of(steps, &other, turn, &wait);
                }
            }
            // What this attempt found still held up gets its next look from the pass.
            if !lock(&self.held_up).is_empty() {
                self.retained.wake();
            }
        }
    }

    fn delivered_again(self: Arc<Self>, steps: &RecoverySteps, turn: &TurnRecord, cancel: &Cancel) {
        let scopes = match self.admissions.aside_of(turn) {
            Ok(scopes) => scopes,
            Err(error) => return self.warn(&error, CaptureLogStage::CapturePipeline, 1),
        };
        for scope in scopes {
            let wait = cancel.limited_to(Instant::now() + self.scope_budget());
            let (this, key, again, asked) =
                (self.clone(), scope.clone(), turn.clone(), wait.clone());
            let taken_up = steps.bounds().host_call(
                turn.agent_id.as_str(),
                "capture-recovery",
                &wait,
                self.scope_budget(),
                move || this.admissions.take_up_aside(&key, &again, &asked),
            );
            match taken_up {
                Some(Ok(true)) => {
                    self.mark_pending(&scope);
                    self.recover_turn_of(steps, &scope, turn, &wait);
                }
                Some(Err(error)) => self.warn(&error, CaptureLogStage::CapturePipeline, 1),
                // It stays aside: the turn can be delivered once more.
                Some(Ok(false)) | None => {}
            }
        }
    }

    fn owes_sync(&self, agent: &str) -> bool {
        self.unsynced.owed(agent)
    }

    fn pay_sync(&self, context: &RequestContext, wal: &std::path::Path) -> Result<(), EngineError> {
        let agent = context.agent_id.as_str();
        self.unsynced.pay(agent, &context.workspace_key, |owing| {
            let durability = crate::store::durability::Capture::begin();
            crate::store::durability::sync_existing(wal).map_err(StoreError::from)?;
            if let Some(neo) = &self.neo {
                for workspace in owing {
                    neo.sync_sources(workspace)?;
                }
            }
            durability.finish().map_err(StoreError::from)?;
            Ok(())
        })
    }

    fn end_retained(&self) {
        // Captures still in flight hand over their drains; the lane closes after them.
        self.retained.close();
        if let Some(neo) = &self.neo {
            let _ = neo.close_retained(Duration::ZERO);
        }
    }

    fn close_retained(&self, budget: Duration) -> bool {
        let started = Instant::now();
        self.retained.close();
        let neo = self
            .neo
            .as_ref()
            .is_none_or(|neo| neo.close_retained(budget));
        let retained = self
            .retained
            .drained(budget.saturating_sub(started.elapsed()));
        // The drains handed over run within what is left. With nothing left they stop now.
        let drains = self.drains.close(budget.saturating_sub(started.elapsed()));
        retained && neo && drains
    }

    fn capture(
        &self,
        turn: &TurnRecord,
        context: &RequestContext,
        options: &CaptureOptions,
        replay: ReplayRows,
        cancel: &Cancel,
    ) -> Result<CaptureResult, EngineError> {
        self.capture_host_turn(turn, context, options, None, replay, cancel)
    }

    fn capture_host_turn(
        &self,
        turn: &TurnRecord,
        context: &RequestContext,
        options: &CaptureOptions,
        metadata: Option<&[MessageMetadata]>,
        replay: ReplayRows,
        cancel: &Cancel,
    ) -> Result<CaptureResult, EngineError> {
        #[cfg(test)]
        crate::capture::isolation_probe::event(
            &self.base_db,
            "capture worker entered",
            crate::capture::isolation_probe::budget(turn.cancel.remaining()),
        );
        let result =
            self.capture_attempt((turn, metadata), context, options, &replay, cancel, false);
        #[cfg(test)]
        crate::capture::isolation_probe::event(
            &self.base_db,
            "capture worker returned",
            format_args!("{result:?}"),
        );
        result
    }
}

/// How long the pass waits beyond a scope's budget for its attempt to return. An attempt
/// that is still not back (a host call that ignores cancellation) keeps its own key busy;
/// the pass goes on to the next owner.
const ATTEMPT_GRACE: Duration = Duration::from_secs(1);
/// Terminal reasons that say that this turn does not belong into Neo.
const NOT_FOR_NEO: [&str; 2] = ["neo-owner-not-applicable", "workspace-policy-disabled"];

/// Which of a scope's records an attempt is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reach {
    All,
    /// Those that have had no attempt of their own, or whose last one was held up by something
    /// else: that may be over.
    HeldUp,
    /// Those past the age bound; nothing is resumed.
    Expired,
}

impl CapturePipeline {
    fn mark_pending(&self, scope: &str) {
        // Something new waits there: it does not wait as long as what is there already.
        self.looks.over(scope);
        self.retained.mark(scope);
    }

    /// Remove whole records that interrupted writes left under a temporary name more than
    /// an hour ago (RE-D163); what was removed is logged with its count.
    fn remove_stale(&self, cancel: &Cancel) {
        match self.admissions.remove_stale_temporaries(cancel) {
            Ok(0) | Err(EngineError::Cancelled(_)) => {}
            Ok(removed) => log::info!("capture: {removed} stale temporary record files removed"),
            Err(error) => self.warn(&error, CaptureLogStage::CapturePipeline, 1),
        }
    }

    /// One owner scope's recovery budget: a turn's capture budget.
    fn scope_budget(&self) -> Duration {
        Duration::from_millis(
            super::super::queue::RuntimeConfig::from_value(&self.config["runtime"])
                .capture_timeout_ms,
        )
    }

    /// One pass over the waiting scopes, one after the other. The pass itself only waits:
    /// each scope's attempt runs on its own thread, under its own budget.
    fn pass(self: &Arc<Self>, steps: &RecoverySteps, reach: Reach) {
        for scope in self.retained.keys() {
            if steps.shutdown.is_cancelled() {
                return;
            }
            if self.start_scope(steps, &scope, reach) {
                let patience = Instant::now() + self.scope_budget() + ATTEMPT_GRACE;
                let patience = steps.shutdown.limited_to(patience);
                self.retained.join(&scope, &patience, &steps.shutdown);
            }
        }
    }

    /// Once more over the scopes that are due. One whose attempt hangs, or that stays held up for
    /// good, keeps no other waiting.
    fn retry_scopes(self: &Arc<Self>, steps: &RecoverySteps, round: Instant) {
        self.looks.keep(|scope| self.retained.concerns(scope));
        let mut due = self.retained.keys();
        due.retain(|scope| self.looks.due(scope, round));
        self.retained.side_by_side(
            &due,
            |scope| self.start_scope(steps, scope, Reach::HeldUp),
            self.scope_budget().min(ROUND_PATIENCE),
            &steps.shutdown,
        );
        let waiting = self.retained.keys();
        for scope in &due {
            let out = self.retained.concerns(scope) && !waiting.contains(scope);
            if out || lock(&self.held_up).contains(scope) {
                self.looks.later(scope, round);
            } else {
                self.looks.over(scope);
            }
        }
        self.looks.settle(round);
    }

    /// Have the record that `scope` retains for this turn recovered for its owner, and wait.
    fn recover_turn_of(
        self: &Arc<Self>,
        steps: &RecoverySteps,
        scope: &str,
        turn: &TurnRecord,
        wait: &Cancel,
    ) {
        self.retained.recover_as(
            scope,
            "capture-recovery",
            true,
            wait,
            &steps.shutdown,
            || {
                let (this, steps) = (self.clone(), steps.clone());
                let (key, turn) = (scope.to_owned(), turn.clone());
                move || this.recover_turn(&steps, &key, &turn)
            },
        );
    }

    /// Start the one attempt for a waiting scope; true when one is in flight afterwards.
    fn start_scope(self: &Arc<Self>, steps: &RecoverySteps, scope: &str, reach: Reach) -> bool {
        let (this, steps, key) = (self.clone(), steps.clone(), scope.to_owned());
        let started =
            self.retained
                .start_as(scope, "capture-recovery", reach != Reach::All, move || {
                    this.recover_scope(&steps, &key, reach)
                });
        started != super::super::retained::Started::None
    }

    /// Recover one owner scope's records under that scope's own budget; true when nothing
    /// of the scope is left. Running out of the budget, a transient failure or shutdown
    /// leave the scope waiting for the next attempt; every attempt made was counted.
    fn recover_scope(self: &Arc<Self>, steps: &RecoverySteps, scope: &str, reach: Reach) -> bool {
        let budget = steps
            .shutdown
            .limited_to(Instant::now() + self.scope_budget());
        let (entries, more) = match self.admissions.entries(scope, &budget) {
            Ok(entries) => entries,
            Err(error) => {
                self.deferred(steps, &error);
                return false;
            }
        };
        if reach != Reach::Expired {
            lock(&self.held_up).remove(scope);
        }
        // Records beyond the per-scope bound wait for a later attempt.
        let mut clean = !more;
        // RE-D162: retained input older than seven days is discarded, never resumed.
        let now = self.host.now_ms();
        let mut entries = entries.into_iter();
        while let Some(entry) = entries.next() {
            match entry {
                Entry::Record(record) => {
                    let outcome = if expired(record.at_ms, now) {
                        self.close_terminally(steps, &record, "recovery-expired", &budget)
                    } else if reach == Reach::Expired
                        || (reach == Reach::HeldUp
                            && record.recovery_attempts > 0
                            && !lock(&self.waits).contains(&waiting_name(&record)))
                    {
                        Ok(false)
                    } else if reach == Reach::HeldUp && !self.goes_on(steps, &record, &budget) {
                        lock(&self.held_up).insert(scope.to_owned());
                        Ok(false)
                    } else {
                        self.recover_one(steps, &record, &budget, true)
                    };
                    match outcome {
                        Ok(done) => clean &= done,
                        Err(error) => {
                            self.deferred(steps, &error);
                            // The scope's time is over. The records behind this one had none.
                            if reach != Reach::Expired {
                                self.wait_on(entries.filter_map(|entry| match entry {
                                    Entry::Record(record) => Some(record),
                                    Entry::Unreadable { .. } => None,
                                }));
                            }
                            return false;
                        }
                    }
                }
                Entry::Unreadable { name, modified_ms } => {
                    let removed = modified_ms.is_some_and(|at| expired(at, now))
                        && match self.admissions.remove_unreadable(scope, &name, &budget) {
                            Ok(()) => true,
                            Err(error @ EngineError::Cancelled(_)) => {
                                self.deferred(steps, &error);
                                return false;
                            }
                            Err(_) => false,
                        };
                    if !removed {
                        // This owner's own scope stays deferred and reported (m5); nobody
                        // else is affected.
                        if reach == Reach::All {
                            self.warn(
                                &StoreError::Corrupt.into(),
                                CaptureLogStage::CapturePipeline,
                                1,
                            );
                        }
                        clean = false;
                    }
                }
            }
        }
        clean
    }

    /// Whether what held this record up is over. Only asks: a round that finds nothing new writes
    /// nothing, so a host that stays away costs the record no write at all.
    fn goes_on(self: &Arc<Self>, steps: &RecoverySteps, record: &Record, cancel: &Cancel) -> bool {
        let asked = self.asked(steps, record, cancel, |this, record, cancel| {
            this.admissions.assess(record, cancel)
        });
        match asked {
            Ok(Assessment::Maintenance | Assessment::KeyUndecided) => false,
            Err(error) if failure::held_up(&error) || waits_for_operator(&error) => {
                if !waits_for_operator(&error) {
                    self.warn(&error, CaptureLogStage::CapturePipeline, 1);
                }
                false
            }
            // Everything else is the attempt's to find out, which counts it.
            Ok(_) | Err(_) => true,
        }
    }

    /// Recover the one record of `scope` that another person's delivery repeats; true when
    /// the scope retains nothing any more. What this delivery runs into is not the owner's
    /// doing: a transient failure gives the counted attempt back.
    fn recover_turn(
        self: &Arc<Self>,
        steps: &RecoverySteps,
        scope: &str,
        turn: &TurnRecord,
    ) -> bool {
        let budget = steps
            .shutdown
            .limited_to(Instant::now() + self.scope_budget());
        let outcome = match self.admissions.retained_turn(scope, turn, &budget) {
            Ok(Some(record)) if expired(record.at_ms, self.host.now_ms()) => {
                self.close_terminally(steps, &record, "recovery-expired", &budget)
            }
            Ok(Some(record)) => self.recover_one(steps, &record, &budget, false),
            Ok(None) => Ok(true),
            Err(error) => Err(error),
        };
        if let Err(error) = outcome {
            self.deferred(steps, &error);
        }
        self.admissions.is_empty(scope).unwrap_or(false)
    }

    /// A scope stays waiting after its budget, a cancellation or an inventory error.
    fn deferred(&self, steps: &RecoverySteps, error: &EngineError) {
        if !steps.shutdown.is_cancelled() {
            self.warn(error, CaptureLogStage::CapturePipeline, 1);
        }
    }

    /// Recover one retained record; true when it is finished or closed, false when it stays
    /// for a later attempt. The attempt is counted durably before anything else runs
    /// (RE-D159), so a crash counts. Given back is what was no attempt of the record: it was held
    /// up ([`failure::held_up`]), or any transient failure when the attempt was not the owner's
    /// (`own` false). Only cancellation (the scope's budget or shutdown) is an error.
    fn recover_one(
        self: &Arc<Self>,
        steps: &RecoverySteps,
        record: &Record,
        cancel: &Cancel,
        own: bool,
    ) -> Result<bool, EngineError> {
        lock(&self.waits).remove(&waiting_name(record));
        let made = match self.admissions.note_attempt(record, cancel) {
            Ok(None) => return Ok(true),
            Ok(Some(made)) => made,
            Err(error @ EngineError::Cancelled(_)) => return Err(error),
            Err(error) => {
                // Not even counted: a full disk or a lost right is nothing of this record.
                if failure::classify(&error) == FailureClass::Transient {
                    self.wait_on([record]);
                }
                self.warn(&error, CaptureLogStage::CapturePipeline, 1);
                return Ok(false);
            }
        };
        #[cfg(test)]
        crate::capture::retained::counted::point(self.host.state_dir(), &steps.shutdown);
        let used_up = made >= MAX_RECOVERY_ATTEMPTS;
        let outcome = (|| -> Result<Option<&'static str>, EngineError> {
            let assessment = self.asked(steps, record, cancel, |this, record, cancel| {
                this.admissions.assess(record, cancel)
            });
            let assessment = match assessment {
                // It is given up, but not kept if its text has to go.
                Ok(Assessment::Revoked) => Assessment::Revoked,
                Err(error) if used_up && !failure::held_up(&error) => {
                    return Ok(Some("recovery-exhausted"))
                }
                Ok(_) if used_up => return Ok(Some("recovery-exhausted")),
                assessment => assessment?,
            };
            match assessment {
                Assessment::Ready => {}
                Assessment::Maintenance | Assessment::KeyUndecided => return Err(maintenance()),
                Assessment::Revoked => return Ok(Some("workspace-policy-disabled")),
                Assessment::ConfigChanged => return Ok(Some("config-changed")),
                Assessment::WorkspaceChanged => return Ok(Some("workspace-identity-changed")),
                Assessment::CallerChanged => return Ok(Some("caller-changed")),
            }
            self.recover_record(steps, record, cancel)?;
            Ok(None)
        })();
        let reason = match outcome {
            Ok(None) => return Ok(true),
            Ok(Some(reason)) => reason,
            Err(error) => match failure::classify(&error) {
                FailureClass::Transient => {
                    if !own
                        || waits_for_operator(&error)
                        || failure::held_up(&error)
                        || steps.shutdown.is_cancelled()
                    {
                        // No attempt of the owner's: give the counted one back, also when
                        // this delivery's budget has just run out.
                        if !used_up {
                            let _ = self.admissions.revert_attempt(record, &acknowledge());
                        }
                        self.wait_on([record]);
                    }
                    if let EngineError::Cancelled(cancelled) = error {
                        return Err(EngineError::Cancelled(cancelled));
                    }
                    if !waits_for_operator(&error) {
                        self.warn(&error, CaptureLogStage::CapturePipeline, 1);
                    }
                    return Ok(false);
                }
                FailureClass::Terminal(reason) => reason,
            },
        };
        self.close_terminally(steps, record, reason, cancel)
    }

    /// Ask the host for a retained record on a thread of its own (RE-D163): within the
    /// scope's budget and the agent's places for outstanding host lookups. An answer that
    /// never comes ends this attempt with its budget; the attempt was counted and its
    /// scope waits again, so no key stays in flight behind a host.
    fn asked<T: Send + 'static>(
        self: &Arc<Self>,
        steps: &RecoverySteps,
        record: &Record,
        cancel: &Cancel,
        call: impl FnOnce(&Self, &Record, &Cancel) -> Result<T, EngineError> + Send + 'static,
    ) -> Result<T, EngineError> {
        let (this, owned, budget) = (self.clone(), record.clone(), cancel.clone());
        let answer = steps.bounds().host_call(
            record.turn.agent_id.as_str(),
            // The lookup is part of the attempt and carries its thread name.
            "capture-recovery",
            cancel,
            self.scope_budget(),
            move || call(&this, &owned, &budget),
        );
        match answer {
            Some(answer) => answer,
            None => {
                cancel.check()?;
                Err(crate::contract::HostError::Unavailable.into())
            }
        }
    }

    /// Discard a retained record with a fixed reason. Its unsettled rows are released first
    /// ([`Self::release_rows`]), so the turn does not hang on rows that only this record could
    /// account for. True when the record is gone; false when it stays for a later attempt
    /// because its rows could not be released (an expired one goes all the same) or not even
    /// the discard succeeded.
    fn close_terminally(
        self: &Arc<Self>,
        steps: &RecoverySteps,
        record: &Record,
        reason: &'static str,
        cancel: &Cancel,
    ) -> Result<bool, EngineError> {
        self.warn(
            &EngineError::NotAvailable {
                reason: reason.into(),
            },
            CaptureLogStage::CapturePipeline,
            1,
        );
        if reason == "workspace-policy-disabled" && record.phase == Phase::Primary {
            // Revocation also releases the replay entry of the unfinished turn (as the pin's
            // onRowsKept): no row is deleted, and only when every pending ID is this record's.
            let key = turn_key_of(&record.turn)?;
            let released =
                steps
                    .replay
                    .recover(record.turn.agent_id.as_str(), &key, cancel, |rows| {
                        let stale = rows.stale_row_ids();
                        if !stale.is_empty()
                            && !rows.primary_settled()?
                            && stale.iter().all(|id| record.rows.contains_key(id))
                        {
                            rows.on_rows_kept()?;
                        }
                        Ok(())
                    });
            match released {
                Ok(()) => {}
                Err(error @ EngineError::Cancelled(_)) => return Err(error),
                // The entry stays; it holds no content and expires after seven days.
                Err(error) => self.warn(&error, CaptureLogStage::CapturePipeline, 1),
            }
        }
        if reason != "workspace-policy-disabled" {
            let (this, held) = (self.clone(), record.clone());
            let released = self.in_agent_queue(steps, record, cancel, move |rows, cancel| {
                // An attempt may have changed the record since it was read.
                match this.admissions.current(&held, cancel)? {
                    Some(current) => this.release_rows(&current, rows),
                    None => Ok(()),
                }
            });
            match released {
                Ok(()) => {}
                // Past the age bound the text goes, whatever becomes of the rows (RE-D162).
                Err(error) if reason == "recovery-expired" => {
                    self.warn(&error, CaptureLogStage::CapturePipeline, 1);
                }
                Err(error @ EngineError::Cancelled(_)) => return Err(error),
                Err(error) => {
                    self.warn(&error, CaptureLogStage::CapturePipeline, 1);
                    return Ok(false);
                }
            }
        }
        // What Neo does not have, and what used up its attempts, is not discarded: it is set aside
        // and told. Past the age bound and after a revocation the text goes.
        let discarded = matches!(reason, "workspace-policy-disabled" | "recovery-expired");
        let kept = !discarded
            && (reason == "recovery-exhausted"
                || self
                    .admissions
                    .current(record, cancel)?
                    .is_some_and(|current| !self.neo_has(&current)));
        let closed = if kept {
            self.admissions.set_aside_record(record, reason, cancel)
        } else {
            self.admissions.abandon_record(record, cancel)
        };
        match closed {
            Ok(()) => Ok(true),
            Err(error @ EngineError::Cancelled(_)) => Err(error),
            Err(error) => {
                // Not even the discard succeeded: keep it for the next attempt.
                self.warn(&error, CaptureLogStage::CapturePipeline, 1);
                Ok(false)
            }
        }
    }

    /// Whether Neo has what of this record's turn goes there.
    fn neo_has(&self, record: &Record) -> bool {
        record.neo_journaled
            || record.turn.incognito
            || record.turn.messages.is_empty()
            || self.config["neo"]["enabled"] == false
    }

    /// Apply the age bound, the deletions and a revocation to what was set aside.
    fn sweep_set_aside(&self, cancel: &Cancel) {
        match self.admissions.sweep_set_aside(cancel) {
            Ok(swept) => {
                let (old, gone) = (swept.expired, swept.withdrawn);
                if old + gone > 0 {
                    log::info!("capture: of the records that were set aside {old} were too old and {gone} withdrawn");
                }
                if swept.unjudged > 0 {
                    crate::rpc::diagnostics::degraded("capture", "set-aside-not-swept");
                }
            }
            Err(EngineError::Cancelled(_)) => {}
            Err(error) => self.warn(&error, CaptureLogStage::CapturePipeline, 1),
        }
    }

    /// The row work of one retained record: one job in its agent's capture queue, exactly
    /// as a turn's (RE-D162). Until the job has its slot nothing of the agent is held; in
    /// the job the scope and turn leases are only tried, never waited for. Another owner's
    /// turn of the same agent therefore waits for this one record as it would for one
    /// running turn of this owner, which is the pin's order per agent.
    fn recover_record(
        self: &Arc<Self>,
        steps: &RecoverySteps,
        record: &Record,
        cancel: &Cancel,
    ) -> Result<(), EngineError> {
        let context = self.asked(steps, record, cancel, |this, record, _| {
            let turn = &record.turn;
            RequestContext::build(&turn.principal, &turn.agent, this.host.as_ref())
        })?;
        let (this, held) = (self.clone(), record.clone());
        self.in_agent_queue(steps, record, cancel, move |rows, effective| {
            if !this.admissions.pending(&held, effective)? {
                return Ok(());
            }
            let result = this.capture_attempt(
                (&held.turn, held.message_metadata.as_deref()),
                &context,
                &held.options,
                rows,
                effective,
                true,
            )?;
            if this.admissions.pending(&held, effective)? {
                return Err(StoreError::Unavailable.into());
            }
            if result.reason.is_none() {
                rows.on_rows_settled()?;
            }
            Ok(())
        })
    }

    /// Run row work of a retained record as one job of its agent's capture queue, holding
    /// the turn's replay lease.
    fn in_agent_queue(
        &self,
        steps: &RecoverySteps,
        record: &Record,
        cancel: &Cancel,
        work: impl FnOnce(&ReplayRows, &Cancel) -> Result<(), EngineError> + Send + 'static,
    ) -> Result<(), EngineError> {
        let key = turn_key_of(&record.turn)?;
        let replay = steps.replay.clone();
        let agent = record.turn.agent_id.to_string();
        let owner = agent.clone();
        let receipt = steps.queue.enqueue(
            &agent,
            QueueMeta {
                cancel: cancel.clone(),
                recovery: true,
                ..QueueMeta::default()
            },
            Box::new(move |effective| {
                replay.recover(&owner, &key, &effective, |rows| work(&rows, &effective))?;
                Ok(counts(0, 0, None))
            }),
        );
        loop {
            match receipt.recv_timeout(Duration::from_millis(20)) {
                Ok(outcome) if outcome.ok => return Ok(()),
                Ok(outcome) => {
                    return Err(match outcome.error {
                        Some(error) => error,
                        // The job's own budget ran out, or the scope's did before it ran.
                        None if outcome.timed_out || outcome.aborted => {
                            EngineError::Cancelled(crate::contract::Cancelled {
                                reason: crate::contract::CancelReason::Deadline,
                            })
                        }
                        // Refused by the queue (closing, full or under pressure): later.
                        None => StoreError::Busy.into(),
                    });
                }
                // Past the scope's budget while the job still waits for its slot: the job
                // then starts cancelled and does nothing.
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => cancel.check()?,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(StoreError::Unavailable.into())
                }
            }
        }
    }

    /// RS1b (R-CAP-1): the attempt's writes on this thread are ordered, not synced one by
    /// one; the source journals become durable with one full sync before the result is
    /// returned. A result whose sources could not be made durable is not reported as done.
    fn capture_attempt(
        &self,
        input: (&TurnRecord, Option<&[MessageMetadata]>),
        context: &RequestContext,
        options: &CaptureOptions,
        replay: &ReplayRows,
        cancel: &Cancel,
        recovery: bool,
    ) -> Result<CaptureResult, EngineError> {
        let durability = crate::store::durability::Capture::begin();
        let result = self.capture_steps(input, context, options, replay, cancel, recovery);
        let synced = durability.finish();
        if synced.is_err() {
            // The turn may be settled in the WAL all the same: nobody hears "duplicate"
            // before this sync has been made up for.
            self.unsynced
                .failed(context.agent_id.as_str(), &context.workspace_key);
        }
        match (synced, result) {
            (Ok(()), result) | (Err(_), result @ Err(_)) => result,
            (Err(error), Ok(_)) => Err(StoreError::from(error).into()),
        }
    }

    fn capture_steps(
        &self,
        (turn, metadata): (&TurnRecord, Option<&[MessageMetadata]>),
        context: &RequestContext,
        options: &CaptureOptions,
        replay: &ReplayRows,
        cancel: &Cancel,
        recovery: bool,
    ) -> Result<CaptureResult, EngineError> {
        let mut neo_started = false;
        match self.policy.decision(context) {
            Ok(PolicyDecision::Allowed) => {}
            // A recovery attempt reports why it could not run, so it is kept or closed.
            Ok(PolicyDecision::Maintenance) if recovery => return Err(maintenance()),
            Ok(PolicyDecision::Revoked) if recovery => {
                return Err(EngineError::NotAvailable {
                    reason: "workspace-policy-disabled".into(),
                })
            }
            // An unreadable policy is a failure, not a switch somebody turned off.
            Err(error) => return Err(error),
            // Temporary, not switched off: the caller keeps the turn.
            Ok(PolicyDecision::Maintenance) => {
                return Ok(counts(0, 1, Some("workspace-maintenance")))
            }
            _ => return Ok(counts(0, 1, Some("not_captured"))),
        }
        cancel.check()?;
        if !recovery && self.open_elsewhere(turn, context, cancel)? {
            // The caller keeps the turn and delivers it again.
            return Err(StoreError::Busy.into());
        }
        let mode = Begin {
            metadata,
            inherits_rows: !replay.stale_row_ids().is_empty(),
            recovery,
        };
        let mut admission = self
            .admissions
            .begin(turn, context, options, cancel, mode)?;
        let result = if admission.record.phase == Phase::PostStore {
            let finished = self.finish_post(turn, context, options, replay, &mut admission, cancel);
            // The attempt that wrote the queue entries may have ended before their drain.
            neo_started = admission.record.neo_done;
            finished
        } else if replay.primary_settled()? {
            Err(StoreError::Corrupt.into())
        } else {
            self.capture_inner(
                turn,
                context,
                replay,
                cancel,
                &mut neo_started,
                &mut admission,
            )
        };
        // A cleanup that fails never replaces the turn's own result (m8): the record then
        // stays and is closed by its owner's next recovery.
        let abandon = |admission: &Admission<'_>| {
            if let Err(error) = admission.abandon() {
                self.warn(&error, CaptureLogStage::CapturePipeline, 1);
            }
        };
        // Once an ordinary invocation observes abort/timeout, do not resurrect it on open.
        // A recovery attempt's own bounded deadline instead leaves the work for a retry.
        // Either way its rows are released while the record still accounts for them; if that
        // fails the record stays, its scope is marked below, and recovery finishes the turn.
        // So it does for a turn that Neo has and whose cards are not stored: Neo gets the turn
        // first, and what it has is not taken back. Without the record a redelivery under another
        // person key would say it there a second time ([`Self::recover_owner`] finds the record),
        // and nobody would come back for the vectors of the first.
        // A turn that is stored for its caller, but not in Neo yet, stays for recovery.
        let owes = |record: &Record| {
            let stored = record
                .result
                .as_ref()
                .is_some_and(|known| known.reason.is_none());
            stored && !self.neo_has(record)
        };
        let close = |admission: &Admission<'_>, in_neo: bool| match self
            .release_rows(&admission.record, replay)
            .and_then(|()| Ok(owes(&admission.record) || (in_neo && !replay.primary_settled()?)))
        {
            Ok(true) => {}
            Ok(false) => abandon(admission),
            Err(error) => self.warn(&error, CaptureLogStage::CapturePipeline, 1),
        };
        if !recovery && (cancel.is_cancelled() || turn.cancel.is_cancelled()) {
            close(&admission, admission.in_neo);
        }
        // Every row is stored and counted: an abort that hit the bookkeeping after them does
        // not make the turn `aborted`. A turn without an owner still hears `aborted`, because
        // it may not have been acknowledged ([`Self::release_rows`]). If it was, it is stored
        // all the same: its rows stay, and its redelivery is a duplicate.
        let result = match result {
            Err(error)
                if !recovery
                    && !context.owner_user_id.is_empty()
                    && failure::interrupted(
                        &error,
                        cancel.is_cancelled() || turn.cancel.is_cancelled(),
                    ) =>
            {
                let known = admission.record.result.clone();
                known.filter(|known| known.reason.is_none()).ok_or(error)
            }
            other => other,
        };
        // RE-D156: a terminal failure closes the record; only listed transient ones keep it.
        let result = match result {
            Ok(result) => Ok(result),
            Err(error) => match failure::classify(&error) {
                FailureClass::Transient => Err(error),
                FailureClass::Terminal(reason) => {
                    if reason == "workspace-policy-disabled" {
                        // Rows already written stay.
                        abandon(&admission);
                    } else {
                        close(&admission, false);
                    }
                    self.warn(&error, CaptureLogStage::CapturePipeline, 1);
                    if reason == "workspace-policy-disabled" {
                        // The owner switched capture off mid-turn: written rows stay and the
                        // unfinished turn's replay entry is released, as the pin's onRowsKept.
                        // The caller hears `not_captured` whatever the cleanup did.
                        let kept = replay
                            .primary_settled()
                            .map_err(EngineError::from)
                            .and_then(|settled| {
                                if settled {
                                    Ok(())
                                } else {
                                    replay.on_rows_kept()
                                }
                            });
                        if let Err(error) = kept {
                            self.warn(&error, CaptureLogStage::CapturePipeline, 1);
                        }
                        Ok(counts(0, 1, Some("not_captured")))
                    } else {
                        Err(error)
                    }
                }
            },
        };
        // A recovery attempt has its key in hand and returns it by itself.
        if !recovery && !admission.is_closed() {
            self.mark_pending(&scope_of(
                context.agent_id.as_str(),
                &context.owner_user_id,
            )?);
        }
        if let (true, Some(hook)) = (neo_started, &self.neo) {
            if cancel.is_cancelled() || turn.cancel.is_cancelled() {
                // Nobody waits for this drain any more, but its entries are in the queue.
                let again = Some((bare(turn), context.clone()));
                self.unfinished.ended(whose(turn, context), again, true);
            } else {
                self.drain_after_answer(hook.clone(), turn, context, true);
            }
        }
        if recovery && admission.held_up && !admission.is_closed() {
            // The attempt says what it waits for; the rows are stored either way.
            return result.and(Err(StoreError::Busy.into()));
        }
        result
    }

    /// Whether this very turn has an unfinished record of another person's delivery. That one is
    /// recovered first ([`Self::recover_owner`]); as long as it is not finished, Neo has the turn
    /// or will get it with it, and this delivery would say it there a second time.
    fn open_elsewhere(
        &self,
        turn: &TurnRecord,
        context: &RequestContext,
        cancel: &Cancel,
    ) -> Result<bool, EngineError> {
        let own = scope_of(context.agent_id.as_str(), &context.owner_user_id)?;
        Ok(self.retained.concerned().iter().any(|scope| {
            *scope != own
                && matches!(
                    self.admissions.retained_turn(scope, turn, cancel),
                    Ok(Some(_))
                )
        }))
    }

    /// RS1c (R-CAP-8): the Neo embedding drain no longer delays the answer. It counts as
    /// pending for readers from here on (R-CAP-9), starts once the attempt's sources are
    /// durable (never if they could not be made so) and runs on the pipeline's drain lane
    /// with a capture's time limit, counted from its own start. Its writes are ordered and
    /// made durable with one full sync at its end, as inside the capture before. A drain
    /// that fails is logged as before; it never changed the capture's result. Without a
    /// lane thread it runs in place. `anew`: it is no repetition of one that has to run again.
    fn drain_after_answer(
        &self,
        hook: Arc<dyn NeoCaptureHook>,
        turn: &TurnRecord,
        context: &RequestContext,
        anew: bool,
    ) {
        let owner = whose(turn, context);
        let ticket = drain_lane::Ticket::new(&self.base_db, &owner);
        let (lane, log) = (self.drains.clone(), self.log.clone());
        let (unfinished, whose) = (self.unfinished.clone(), owner.clone());
        let told = self.told.clone();
        let limit = self.scope_budget();
        let (mut turn, context) = (bare(turn), context.clone());
        let job: drain_lane::Job = Box::new(move |stop: &Cancel| {
            let again = drain_now(
                &hook,
                (&log, told.as_ref()),
                &mut turn,
                &context,
                limit,
                stop,
            );
            unfinished.ended(whose, again.then_some((turn, context)), anew);
        });
        crate::store::durability::after_finish(Box::new(move |synced| {
            if !synced {
                drain_lane::left_out(1, "the capture's full sync failed");
                return;
            }
            if let Err((ticket, job)) = lane.submit(owner, ticket, job) {
                job(&Cancel::never());
                drop(ticket);
            }
        }));
    }

    /// These records wait for something else than themselves: the pass comes back for them.
    fn wait_on(&self, records: impl IntoIterator<Item = impl std::borrow::Borrow<Record>>) {
        for record in records {
            let record = record.borrow();
            lock(&self.waits).insert(waiting_name(record));
            if let Ok(scope) = record.scope() {
                lock(&self.held_up).insert(scope);
            }
        }
    }

    /// Queue entries that an earlier process left without a drain: run that drain now. A process
    /// that ends between an answer and its drain leaves nothing else behind, and the person may
    /// never say anything again. A plan that is finished later can add more of them, so this
    /// looks again then.
    fn take_up_entries(self: &Arc<Self>, steps: &RecoverySteps, round: Instant) {
        let Some(neo) = &self.neo else { return };
        if self.entries_open.swap(false, SeqCst) {
            match neo.waiting_callers(&steps.shutdown) {
                Ok(callers) => *lock(&self.owed) = callers,
                Err(error) => {
                    self.entries_open.store(true, SeqCst);
                    self.deferred(steps, &error);
                }
            }
        }
        let owed = std::mem::take(&mut *lock(&self.owed));
        for (principal, agent) in owed {
            let whose = serde_json::to_string(&principal).unwrap_or_default();
            if !self.owed_waits.due(&whose, round) {
                lock(&self.owed).push((principal, agent));
                continue;
            }
            // A channel that is not registered again yet makes nobody else of this caller.
            let asked = if RequestContext::waits_for_channel(&principal) {
                None
            } else {
                let (host, principal, agent) =
                    (self.host.clone(), principal.clone(), agent.clone());
                steps.bounds().host_call(
                    principal.agent_id.clone().as_str(),
                    "capture-recovery",
                    &steps.shutdown,
                    self.scope_budget().min(ROUND_PATIENCE),
                    move || RequestContext::build(&principal, &agent, host.as_ref()),
                )
            };
            let context = asked.unwrap_or(Err(crate::contract::HostError::Unavailable.into()));
            match context.and_then(|context| Ok((drain_turn(&principal, &agent)?, context))) {
                // The same lane as after a capture: a turn of this person meanwhile does not find
                // another drain at work, and whoever waits for the drains waits for this one.
                Ok((turn, context)) => {
                    self.owed_waits.over(&whose);
                    self.drain_after_answer(neo.clone(), &turn, &context, true);
                }
                Err(error) if failure::held_up(&error) || waits_for_operator(&error) => {
                    self.owed_waits.later(&whose, round);
                    lock(&self.owed).push((principal, agent));
                }
                // Nobody the host still knows: the entries stay for a turn that proves them.
                Err(error) => {
                    self.owed_waits.over(&whose);
                    self.warn(&error, CaptureLogStage::NeoCapture, 1);
                }
            }
        }
        self.owed_waits.settle(round);
    }

    /// Run the drains that have to run again and are due, on the lane as after a capture.
    fn retry_drains(&self, round: Instant) {
        let Some(hook) = &self.neo else { return };
        for (turn, context) in self.unfinished.due(round) {
            self.drain_after_answer(hook.clone(), &turn, &context, false);
        }
    }

    /// Before an unfinished turn's record goes, leave no rows behind that only this record
    /// could account for. They name their owner, so they would refuse every redelivery under
    /// another person key until the replay entry expires, and no one could tell a row this
    /// turn wrote from one that somebody else changed since.
    ///
    /// - The turn is complete: acknowledge it, whatever its caller does (as in
    ///   [`ReplayRows::on_rows_settled`]).
    /// - Otherwise take back the rows that are exactly as this turn wrote them. A row that is
    ///   not (forgotten, archived, superseded, edited, read) is no longer this turn's to
    ///   remove and stays, with the other rows of its message ([`replayed::split`]). The turn
    ///   stays planned, so any redelivery captures it without the texts of the rows that
    ///   stayed (`capture_inner`).
    ///
    /// Ownerless rows stay as they are. Until `finish_post` has acknowledged the turn, any
    /// redelivery takes them back and captures it anew (`capture_inner`). From then on the
    /// turn is stored like any other, and there is nothing to release.
    /// No host is asked. An error leaves the turn planned; the record must then stay.
    fn release_rows(&self, record: &Record, replay: &ReplayRows) -> Result<(), EngineError> {
        // Settled, or answered as partly stored and released: the rows are not ours to touch.
        if replay.unsettled_row_ids()?.is_empty() {
            return Ok(());
        }
        let store = self.stores.get(record.turn.agent_id.as_str())?;
        let mut found = Vec::new();
        for (id, digest) in &record.rows {
            if let Some(row) = store.get(id)? {
                if row.owner_user_id.is_empty() {
                    return Ok(());
                }
                let as_captured = row_digest(&row)? == *digest;
                found.push((row, as_captured));
            }
        }
        let complete = match &record.result {
            Some(result) => result.reason.is_none(),
            // Cut off before its result: the last row was recorded, and every row is there. The
            // replay entry cannot tell, it still plans the replaced rows of earlier attempts.
            None => record.whole && found.len() == record.rows.len(),
        };
        if complete {
            return replay.on_rows_settled();
        }
        for row in &replayed::split(found).0 {
            take_back(&store, row, &record.stamp_of(&row.id))?;
            #[cfg(test)]
            take_back_point();
        }
        Ok(())
    }
    fn capture_inner(
        &self,
        turn: &TurnRecord,
        context: &RequestContext,
        replay: &ReplayRows,
        cancel: &Cancel,
        neo_started: &mut bool,
        admission: &mut Admission<'_>,
    ) -> Result<CaptureResult, EngineError> {
        // Revocation (terminal) and maintenance (transient) are typed for the caller.
        match self.policy.decision(context)? {
            PolicyDecision::Allowed => {}
            PolicyDecision::Revoked => {
                return Err(EngineError::NotAvailable {
                    reason: "workspace-policy-disabled".into(),
                })
            }
            PolicyDecision::Maintenance => {
                return Err(EngineError::NotAvailable {
                    reason: "workspace-maintenance".into(),
                })
            }
        }
        if cancel.is_cancelled() {
            return Ok(aborted(0, 0));
        }
        if self.config["neo"]["enabled"] != false {
            // A record that is being recovered carries the time of its turn (RE-D163).
            #[cfg(test)]
            crate::capture::isolation_probe::event(
                &self.base_db,
                "Neo capture entered",
                crate::capture::isolation_probe::budget(cancel.remaining()),
            );
            let resumed_at =
                (admission.record.recovery_attempts > 0).then_some(admission.record.at_ms);
            let result = self.neo.as_ref().map_or_else(
                || {
                    Err(EngineError::NotAvailable {
                        reason: "neo-capture-unavailable".into(),
                    })
                },
                |hook| {
                    hook.record_host_turn(
                        turn,
                        context,
                        resumed_at,
                        admission.record.message_metadata.as_deref(),
                        cancel,
                    )
                },
            );
            #[cfg(test)]
            crate::capture::isolation_probe::event(
                &self.base_db,
                "Neo capture returned",
                format_args!("{:?}", result.as_ref().err()),
            );
            // A step that was cut off may have left its plan, and that is written later.
            let cancelled = cancel.is_cancelled() || turn.cancel.is_cancelled();
            admission.in_neo = !turn.incognito
                && match &result {
                    Ok(()) => true,
                    Err(error) => failure::held_up(error) || failure::interrupted(error, cancelled),
                };
            *neo_started = result.is_ok();
            admission.record.neo_journaled |= result.is_ok();
            if let Err(error) = result {
                self.warn(&error, CaptureLogStage::NeoCapture, 1);
            }
        }
        if turn.messages.is_empty() {
            replay.on_rows_settled()?;
            admission.complete(cancel)?;
            return Ok(counts(0, 0, None));
        }
        // Where this turn's cards come from: its proved request, never the turn's own session key.
        let origin = CardOrigin::of(context);
        let mut early_store = None;
        // Planned rows of an earlier attempt that stay because they, or others of their
        // message, are no longer as it wrote them or not this caller's. The texts they stand
        // for are not written again.
        let mut kept = Vec::new();
        let mut stale = replay.stale_row_ids().to_vec();
        for id in admission.record.rows.keys() {
            if !stale.contains(id) {
                stale.push(id.clone());
            }
        }
        if !stale.is_empty() {
            let store = self.store(context)?;
            let deleted = TombstoneRegistry::new(&self.base_db, context.agent_id.as_str())?
                .recall_blocked_origins()?;
            let mut found = Vec::new();
            for id in &stale {
                cancel.check()?;
                let Some(row) = store.get(id)? else {
                    continue;
                };
                let as_captured = !deleted.contains(id)
                    && match admission.record.rows.get(id) {
                        Some(expected) => row_digest(&row)? == *expected,
                        None => replayed::looks_as_captured(&row, turn),
                    };
                found.push((row, as_captured));
            }
            let (replaced, stay) = replayed::split(found);
            kept = stay;
            for row in replaced {
                admission.check(cancel)?;
                // Without a record the row has to be what this same turn would write again.
                let stamp = match admission.record.rows.contains_key(&row.id) {
                    true => admission.record.stamp_of(&row.id),
                    false => origin.stamp(&store, &row.text),
                };
                if !take_back(&store, &row, &stamp)? {
                    kept.push(row);
                }
            }
            admission.record.rows.clear();
            admission.record.stamps.clear();
            admission.record.whole = false;
            admission.save(cancel)?;
            early_store = Some(store);
        }
        let items = prepare::select_items(turn)?;
        // A turn that makes no card is done here, unless Neo still has to get it.
        let bare = items.is_empty();
        if bare && self.neo_has(&admission.record) {
            replay.on_rows_settled()?;
            admission.complete(cancel)?;
            return Ok(counts(0, 0, None));
        }
        let now = admission.record.at_ms;
        let (preps, mut failed) = self.prepare(items, context, cancel);
        if cancel.is_cancelled() {
            return Ok(aborted(0, 0));
        }
        let expansion = chunking::expand_for_capture(
            &preps,
            self.expansion_mode(),
            |text| {
                self.decider
                    .as_ref()
                    .map_or(StorageDecision::Both, |decider| {
                        match decider.decide(text, context, cancel) {
                            Ok(storage) => storage,
                            Err(error) => {
                                self.warn(&error, CaptureLogStage::CapturePipeline, 1);
                                StorageDecision::Both
                            }
                        }
                    })
            },
            || uuid::Uuid::new_v4().to_string(),
        );
        if cancel.is_cancelled() {
            return Ok(aborted(0, 0));
        }
        let expanded = expansion.items.len();
        let items = replayed::without_kept(expansion.items, &kept);
        let left_out = expanded - items.len();
        let (prepared, embed_failed) = self.embed(items, context, cancel);
        if embed_failed > 0 && prepared.is_empty() && admission.record.recovery_attempts > 0 {
            // Nobody hears of a recovery that ends without a card, and nobody delivers the turn
            // again because of it. It waits for the provider as it waits for its host.
            cancel.check()?;
            return Err(StoreError::Busy.into());
        }
        failed += embed_failed;
        if cancel.is_cancelled() {
            return Ok(aborted(0, 0));
        }
        let mut store = match early_store.map(Ok).unwrap_or_else(|| self.store(context)) {
            Ok(store) => store,
            Err(error) => {
                self.warn(
                    &error,
                    CaptureLogStage::CapturePipeline,
                    prepared.len() as u64,
                );
                return Ok(counts(
                    0,
                    (prepared.len() as u64).max(1),
                    Some("capture-incomplete"),
                ));
            }
        };
        let mut selected = Vec::new();
        let prepared_count = prepared.len();
        let threshold = self.config["duplicateThreshold"].as_f64().unwrap_or(0.95);
        let sources = self.sources.as_deref();
        let known = KnownText::new(context, self.host.as_ref(), &self.base_db, sources);
        for (prep, vector) in prepared {
            cancel.check()?;
            match known.is_stored(&store, &vector, threshold) {
                Ok(false) => selected.push((prep, vector)),
                Ok(true) => {}
                Err(error) => {
                    failed += 1;
                    self.warn(&error.into(), CaptureLogStage::CapturePipeline, 1);
                }
            }
        }
        let mut skipped = (left_out + prepared_count - selected.len()) as u64;
        let planned = selected
            .iter()
            .map(|_| uuid::Uuid::new_v4().to_string())
            .collect::<Vec<_>>();
        let mut outstanding = planned.len();
        if !planned.is_empty() {
            replay.on_rows_planned(&planned)?;
        }
        let mut committed = Vec::new();
        // Rows of an unfinished turn are not stored for its caller: they are taken back, or
        // only recovery will finish them. A count would tell the CLI that the whole text is
        // kept.
        let cut_off = |skipped| Ok(aborted(0, skipped));
        for ((prep, vector), id) in selected.into_iter().zip(planned) {
            outstanding -= 1;
            if cancel.is_cancelled() {
                return cut_off(skipped);
            }
            let built = self.row(
                id,
                &prep,
                vector,
                row::RowContext {
                    turn,
                    context,
                    origin: origin.word(),
                    now,
                    cancel,
                },
            );
            let write = match built {
                Ok(row) => {
                    cancel.check()?;
                    admission
                        .record
                        .rows
                        .insert(row.id.clone(), row_digest(&row)?);
                    let stamp = origin.stamp(&store, &row.text);
                    if !stamp.is_empty() {
                        let stamps = &mut admission.record.stamps;
                        stamps.insert(row.id.clone(), stamp.clone());
                    }
                    admission.record.whole = failed == 0 && outstanding == 0;
                    admission.save(cancel)?;
                    let mut written = store.upsert_stamped(&row, &stamp);
                    if written == Err(StoreError::Busy) {
                        // The table may have got its origin columns since this turn leased it. The
                        // older handle then refuses every write, a new one does not.
                        let fresh = self.store(context)?;
                        if !Arc::ptr_eq(&fresh, &store) {
                            store = fresh;
                            let stamp = origin.stamp(&store, &row.text);
                            if !stamp.is_empty() {
                                let stamps = &mut admission.record.stamps;
                                stamps.insert(row.id.clone(), stamp.clone());
                            }
                            admission.save(cancel)?;
                            written = store.upsert_stamped(&row, &stamp);
                        }
                    }
                    written.map(|()| row).map_err(EngineError::from)
                }
                Err(error) => Err(error),
            };
            match write {
                Ok(row) => committed.push(row),
                Err(_) if cancel.is_cancelled() => return cut_off(skipped),
                Err(EngineError::Store(StoreError::TombstoneBlocked)) => skipped += 1,
                Err(error) => {
                    failed += 1;
                    self.warn(&error, CaptureLogStage::CapturePipeline, 1);
                }
            }
        }
        let stored = committed.len() as u64;
        let result = counts(
            stored,
            if failed > 0 && stored == 0 {
                skipped.max(1)
            } else {
                skipped
            },
            (failed > 0).then_some("capture-incomplete"),
        );
        admission.record.phase = Phase::PostStore;
        admission.record.post_at_ms = Some(self.host.now_ms());
        admission.record.result = Some(result);
        admission.record.whole = false;
        admission.record.row_order = committed.iter().map(|row| row.id.clone()).collect();
        admission.record.rows = committed
            .iter()
            .map(|row| Ok((row.id.clone(), row_digest(row)?)))
            .collect::<Result<_, StoreError>>()?;
        let Record { rows, stamps, .. } = &mut admission.record;
        stamps.retain(|id, _| rows.contains_key(id));
        // Without a card there is nothing to classify; only Neo is left to do.
        admission.record.classifier_started = bare;
        admission.record.classifier_done = bare;
        admission.save(cancel)?;
        // RE-D161: every stored row is a new fragment of the agent table. As at the pin
        // (`capture-turn.js:768-772`, after the store loop and its abort check, before the
        // post-store steps) the writes are only noted; a due compaction runs detached and
        // the turn never waits for it or hears of its failure.
        if stored > 0 {
            if let Some(compactor) = &self.compactor {
                compactor.note_writes(context.agent_id.as_str(), stored);
            }
        }
        let options = admission.record.options.clone();
        self.finish_post(turn, context, &options, replay, admission, cancel)
    }

    fn finish_post(
        &self,
        turn: &TurnRecord,
        context: &RequestContext,
        options: &CaptureOptions,
        replay: &ReplayRows,
        admission: &mut Admission<'_>,
        cancel: &Cancel,
    ) -> Result<CaptureResult, EngineError> {
        #[cfg(test)]
        post_point(self.host.state_dir(), PostPoint::Unacknowledged, cancel);
        let result = admission.record.result.clone().ok_or(StoreError::Corrupt)?;
        let store = self.store(context)?;
        let ids: Vec<_> = admission
            .record
            .row_order
            .iter()
            .map(String::as_str)
            .collect();
        admission.check(cancel)?;
        let mut persisted = store.get_many(&ids)?;
        let mut rows = Vec::with_capacity(ids.len());
        // While a turn waited, somebody may have edited, archived or forgotten one of its cards.
        // That is no failure of the turn: Neo still gets what was said, without what was forgotten.
        let waited = admission.record.recovery_attempts > 0;
        let deleted = match waited && persisted.len() < ids.len() {
            true => TombstoneRegistry::new(&self.base_db, context.agent_id.as_str())?
                .recall_blocked_origins()?,
            false => Default::default(),
        };
        let mut changed = false;
        for id in ids {
            let expected = admission.record.rows.get(id).ok_or(StoreError::Corrupt)?;
            admission.check(cancel)?;
            match persisted.remove(id) {
                Some(row) if row_digest(&row)? == *expected => rows.push(row),
                Some(_) if waited => changed = true,
                None if waited && deleted.contains(id) => changed = true,
                // A row that nobody took away is lost, and one that this turn has just written is
                // as it wrote it.
                _ => return Err(StoreError::Corrupt.into()),
            }
        }
        admission.check(cancel)?;
        if result.reason.is_none() {
            replay.on_rows_settled()?;
        } else {
            replay.on_rows_kept()?;
        }
        #[cfg(test)]
        post_point(self.host.state_dir(), PostPoint::Acknowledged, cancel);
        if changed && !admission.record.classifier_done {
            // The reminders go with the cards as this turn wrote them.
            admission.record.classifier_started = true;
            admission.record.classifier_done = true;
            admission
                .record
                .post_skipped
                .push("store-refused".to_owned());
            admission.save(cancel)?;
        }
        if !admission.record.classifier_done {
            let resuming = admission.record.classifier_started;
            admission.record.classifier_started = true;
            admission.save(cancel)?;
            match self
                .classifier
                .post_store_recoverable(turn, context, &rows, admission, resuming, cancel)
            {
                Ok(()) => {
                    admission.record.classifier_done = true;
                }
                Err(error) => {
                    admission.held_up |= failure::held_up(&error);
                    self.warn(&error, CaptureLogStage::CapturePipeline, 1);
                    // RE-D155/156: any failure not listed transient closes this step.
                    if let FailureClass::Terminal(reason) = failure::classify(&error) {
                        admission.record.classifier_done = true;
                        admission.record.post_skipped.push(reason.to_owned());
                    }
                }
            }
            // Otherwise the next save can publish both the classifier's outcome and the
            // Neo start marker, before any Neo effect. A crash before that save leaves
            // the same durable reminder plans for classifier recovery as before.
            if admission.record.classifier_done && admission.record.neo_done {
                admission.save(cancel)?;
            }
        }
        if !admission.record.neo_done {
            admission.check(cancel)?;
            let resuming = admission.record.neo_started;
            admission.record.neo_started = true;
            admission.save(cancel)?;
            let waited = admission.record.recovery_attempts > 0;
            let metadata = admission.record.message_metadata.as_deref();
            match self.neo.as_ref().map_or(Ok(()), |neo| {
                if waited {
                    neo.post_store_waited_turn(turn, context, options, resuming, metadata, cancel)
                } else {
                    neo.post_store_host_turn(turn, context, options, resuming, metadata, cancel)
                }
            }) {
                Ok(()) => {
                    admission.record.neo_done = true;
                    admission.record.neo_journaled = true;
                    admission.save(cancel)?;
                }
                Err(error) => {
                    admission.held_up |= failure::held_up(&error);
                    self.warn(&error, CaptureLogStage::NeoCapture, 1);
                    if let FailureClass::Terminal(reason) = failure::classify(&error) {
                        if !self.neo_has(&admission.record) && !NOT_FOR_NEO.contains(&reason) {
                            // Neo cannot take the turn now and does not have it: that is told,
                            // and later turns go on.
                            admission.set_aside(reason)?;
                            return Ok(result);
                        }
                        admission.record.neo_done = true;
                        admission.record.post_skipped.push(reason.to_owned());
                        admission.save(cancel)?;
                    }
                }
            }
        }
        if admission.record.classifier_done && admission.record.neo_done {
            admission.complete(cancel)?;
        }
        #[cfg(test)]
        post_point(self.host.state_dir(), PostPoint::Answering, cancel);
        Ok(result)
    }
}

/// Whose entries the drain of this turn works off.
fn whose(turn: &TurnRecord, context: &RequestContext) -> drain_lane::Owner {
    drain_lane::Owner {
        agent: turn.agent_id.to_string(),
        person: context.owner_user_id.clone(),
        workspace: context.workspace_key.clone(),
    }
}
fn lock<T>(value: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
/// A record among those that wait: its owner's scope and its turn.
fn waiting_name(record: &Record) -> String {
    let scope = record.scope().unwrap_or_default();
    format!("{scope}/{}", turn_key_of(&record.turn).unwrap_or_default())
}
/// A turn without messages for a drain of this caller's entries.
fn drain_turn(principal: &Principal, agent: &AgentContext) -> Result<TurnRecord, EngineError> {
    serde_json::from_value(serde_json::json!({
        "agentId": principal.agent_id, "principal": principal, "agent": agent,
        "messages": [], "incognito": false,
    }))
    .map_err(|_| StoreError::InvalidInput.into())
}
/// The turn without its messages: a drain reads the queue, and one that waits must not hold the
/// turn's text.
fn bare(turn: &TurnRecord) -> TurnRecord {
    let mut turn = turn.clone();
    turn.messages = Vec::new();
    turn
}

/// One drain within `limit`, its writes made durable at its end. True when it failed for
/// something else than itself ([`failure::held_up`]) and has to run again.
fn drain_now(
    hook: &Arc<dyn NeoCaptureHook>,
    (log, told): (&Arc<dyn CaptureLogSink>, &super::super::logging::HeldUp),
    turn: &mut TurnRecord,
    context: &RequestContext,
    limit: Duration,
    stop: &Cancel,
) -> bool {
    let maintenance = stop.limited_to(Instant::now() + limit);
    // After the answer the caller's cancellation no longer reaches the drain; the lane's
    // stop signal and its own time limit do.
    turn.cancel = maintenance.clone();
    let durability = crate::store::durability::Capture::begin();
    let drained = hook.after_capture(turn, context, &maintenance);
    let synced = durability.finish();
    let failed = match (drained, synced) {
        (Err(error), _) => Some(error),
        (Ok(()), Err(error)) => Some(StoreError::from(error).into()),
        (Ok(()), Ok(())) => None,
    };
    let Some(error) = failed else { return false };
    let stage = CaptureLogStage::NeoCapture;
    // Waiting for another drain is how two of them share a workspace, not a failure.
    if !matches!(error, EngineError::Store(StoreError::Busy)) && told.tells(stage, &error) {
        log.record(SafeCaptureLog::from_error(stage, &error, 1));
    }
    failure::held_up(&error)
}

/// Where `finish_post` stands, for tests whose caller gives up exactly there.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PostPoint {
    /// Every row is stored, the turn is not acknowledged.
    Unacknowledged,
    /// The turn is acknowledged, the post-store steps are still to run.
    Acknowledged,
    /// Nothing is left that could be cut off.
    Answering,
}
#[cfg(test)]
type PostHook = Arc<dyn Fn(PostPoint, &Cancel) + Send + Sync>;
/// By state directory: tests that capture side by side share this process.
#[cfg(test)]
static POST_HOOKS: std::sync::Mutex<Vec<(PathBuf, PostHook)>> = std::sync::Mutex::new(Vec::new());
/// Run `hook` at every [`PostPoint`] of the host at `state`, with the attempt's own
/// cancellation.
#[cfg(test)]
pub(crate) fn at_post_points(
    state: PathBuf,
    hook: impl Fn(PostPoint, &Cancel) + Send + Sync + 'static,
) {
    let mut hooks = POST_HOOKS.lock().unwrap_or_else(|e| e.into_inner());
    hooks.push((state, Arc::new(hook)));
}
#[cfg(test)]
fn post_point(state: &std::path::Path, point: PostPoint, cancel: &Cancel) {
    let hook = POST_HOOKS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|(of, _)| of == state)
        .map(|(_, hook)| hook.clone());
    if let Some(hook) = hook {
        hook(point, cancel);
    }
}

#[cfg(test)]
static TAKE_BACKS_LEFT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// Crash tests: abort this process right after the `n`-th row taken back from now on.
#[cfg(test)]
pub(crate) fn abort_after_take_backs(n: usize) {
    TAKE_BACKS_LEFT.store(n, SeqCst);
}
#[cfg(test)]
fn take_back_point() {
    if TAKE_BACKS_LEFT.load(SeqCst) != 0 && TAKE_BACKS_LEFT.fetch_sub(1, SeqCst) == 1 {
        std::process::abort();
    }
}

/// Remove a row of an unfinished turn if it is still exactly as read. The commit compares
/// every column, also those `MemoryRow` does not show, against `stamp` and the defaults; false
/// when the row stays because one of them differs.
fn take_back(store: &Store, row: &MemoryRow, stamp: &OriginStamp) -> Result<bool, StoreError> {
    match store.delete_capture_admission_row(row, stamp) {
        Ok(()) => Ok(true),
        Err(StoreError::Corrupt) if store.get(&row.id)?.is_some() => Ok(false),
        Err(error) => Err(error),
    }
}
