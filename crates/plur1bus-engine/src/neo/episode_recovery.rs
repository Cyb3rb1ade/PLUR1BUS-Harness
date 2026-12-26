//! Engine-owned recovery of prepared Neo work before accepting new turns.
use super::*;
use crate::capture::retained::Bounds;
use crate::contract::{
    AgentContext, AgentId, EgressGate, EngineConfig, HostError, JournalBacklog,
    PlatformCapabilities, Principal, SecretPort,
};
use crate::neo::{
    capture_journal::REVISION, derived_fields::set, merged_order::field, session_store::Checkpoint,
};
use crate::text::json::TolerantJsonValue as Json;

/// A host whose workspace answer for one agent was taken before any lease (RE-D163). The
/// replay of that agent's binding asks it nothing that could fail to return: under the
/// workspace lease and the Neo write lock only the file system is used.
struct ResolvedHost {
    host: Arc<dyn HostServices>,
    agent: AgentId,
    workspace: Option<std::path::PathBuf>,
}
impl HostServices for ResolvedHost {
    fn state_dir(&self) -> &Path {
        self.host.state_dir()
    }
    fn config(&self) -> EngineConfig {
        self.host.config()
    }
    fn store_base(&self) -> Option<std::path::PathBuf> {
        self.host.store_base()
    }
    fn workspace_dir(&self, agent: &AgentId) -> Result<Option<std::path::PathBuf>, HostError> {
        if agent == &self.agent {
            Ok(self.workspace.clone())
        } else {
            // Nobody else's workspace is part of this binding.
            Err(HostError::Unavailable)
        }
    }
    fn llm(&self) -> Option<&dyn LlmPort> {
        self.host.llm()
    }
    fn secrets(&self) -> Option<&dyn SecretPort> {
        self.host.secrets()
    }
    fn egress(&self) -> &dyn EgressGate {
        self.host.egress()
    }
    fn emit(&self, event: &str, payload: serde_json::Value) {
        self.host.emit(event, payload);
    }
    fn now_ms(&self) -> i64 {
        self.host.now_ms()
    }
    fn platform(&self) -> &PlatformCapabilities {
        self.host.platform()
    }
    fn journal_backlog(&self) -> Option<JournalBacklog> {
        None
    }
}

/// Counts of work actually resumed during this startup pass, without caller or content disclosure.
#[derive(Default, Debug)]
pub struct RecoveryReport {
    /// Distinct owner/agent/workspace bindings with prepared work in the read-only inventory.
    pub bindings: usize,
    /// Missing source/derived/queue rows appended from existing frozen capture plans.
    pub capture_records: usize,
    /// Missing episode revisions appended; checkpoint-only completion can legitimately write zero.
    pub episode_revisions: usize,
    /// Missing target/queue revisions resumed from prepared embedding plans, without inference.
    pub embedding_revisions: usize,
    /// Bindings whose plans were closed (revoked, changed, exhausted or refused): their
    /// prepared turn content is removed, journals already written stay.
    pub closed: usize,
    /// Owner bindings (`agent`, `owner`) whose plans stay for a later attempt.
    pub deferred: std::collections::BTreeSet<(String, String)>,
    /// Plan files that could not be read or attributed: kept, reported, never blocking.
    pub unreadable: usize,
}
/// The key of a binding: its workspace directory under the Neo root and its binding digest.
fn binding_key(plans: &crate::neo::capture_journal::PendingPlans) -> String {
    format!("{}/{}", plans.canonical, plans.digest)
}
/// How one binding's recovery ended.
enum PlanOutcome {
    Recovered,
    Deferred,
    Closed(&'static str),
}
impl EpisodeStore {
    /// Resume existing private plans without synthesizing messages or borrowing a current user.
    /// Each owner binding is recovered on its own with its own budget (RE-D159): a revoked
    /// policy, a changed workspace or binding, five failed attempts or a terminal refusal
    /// close that binding's plans; maintenance and transient failures defer them. Nothing of
    /// one binding fails another's or the whole recovery; only `cancel` (shutdown) ends it.
    /// This does not replay the independent Lance capture WAL or invent episodes.
    pub fn recover_pending(&self, cancel: &Cancel) -> Result<RecoveryReport, EngineError> {
        let bounds = Bounds::new(cancel.clone());
        // A refusal is reported, and the plans wait.
        let _ = self.journal.adopt_files();
        let inventory = self.journal.recovery_plans(cancel)?;
        let mut report = RecoveryReport {
            bindings: inventory.plans.len(),
            unreadable: inventory.unreadable,
            ..RecoveryReport::default()
        };
        for plans in &inventory.plans {
            cancel.check()?;
            let budget = cancel.limited_to(Instant::now() + self.plan_budget());
            if !self.recover_plans(plans, &budget, &bounds, &mut report) {
                // Only the outer cancellation (shutdown) ends the whole recovery.
                cancel.check()?;
                self.defer(&mut report, plans, &bounds);
            }
        }
        Ok(report)
    }
    /// One binding's recovery budget (RE-D162): what a turn's own Neo step gets at the pin,
    /// `min(captureTimeoutMs, max(1000, neo.agentEndBudgetMs || 20000))`
    /// (`engine/create-engine.js` `neoAgentEndBudgetMs`, applied in
    /// `engine/capture/capture-turn.js` through `deriveBudgetedSignal`). A resumed binding
    /// is that same step, so it gets no more.
    pub(in crate::neo) fn plan_budget(&self) -> Duration {
        crate::neo::capture_journal::neo_budget(self.host.as_ref())
    }
    /// This store over the host's answer for one agent's workspace, asked now: on a thread
    /// of its own, within the binding's budget and the agent's places for outstanding host
    /// lookups (RE-D163). No answer in time is a transient host failure.
    fn resolved(
        &self,
        agent: &AgentId,
        cancel: &Cancel,
        bounds: &Bounds,
    ) -> Result<EpisodeStore, EngineError> {
        let (host, asked) = (self.host.clone(), agent.clone());
        let workspace = bounds
            .host_call(
                agent.as_str(),
                "neo-recovery",
                cancel,
                self.plan_budget(),
                move || -> Result<_, EngineError> {
                    let workspace = host.workspace_dir(&asked)?;
                    // The view below answers for this agent only (Z1).
                    if let Some(directory) = &workspace {
                        RequestContext::settle_workspace_key(host.as_ref(), &asked, directory)?;
                    }
                    Ok(workspace)
                },
            )
            .ok_or(HostError::Unavailable)??;
        cancel.check()?;
        let host: Arc<dyn HostServices> = Arc::new(ResolvedHost {
            host: self.host.clone(),
            agent: agent.clone(),
            workspace,
        });
        Ok(EpisodeStore {
            journal: self.journal.over(host.clone())?,
            sessions: self.sessions.over(host.clone())?,
            host,
            mood: self.mood.clone(),
            narrative: self.narrative.clone(),
        })
    }
    /// See [`CaptureJournal::settle_root`].
    pub(in crate::neo) fn settle_root(&self) -> Result<(), EngineError> {
        self.journal.settle_root()
    }
    /// The bindings with prepared plans (`<workspace directory>/<binding digest>`) and the
    /// number of plan files that cannot be read or attributed. Directory entries and plan
    /// files only: no host is asked, nothing is leased (RE-D162).
    /// The third number counts bindings whose plan files are all settled (no rows, no
    /// caller): they hold nothing to recover and are not listed.
    pub(in crate::neo) fn plan_keys(
        &self,
        cancel: &Cancel,
    ) -> Result<(Vec<String>, usize, usize), EngineError> {
        let inventory = self.journal.recovery_plans(cancel)?;
        let mut keys: Vec<_> = inventory.plans.iter().map(binding_key).collect();
        let revisions = self.journal.unfinished_revisions(cancel)?;
        keys.extend(revisions.iter().map(|name| format!("{name}/{REVISION}")));
        Ok((keys, inventory.unreadable, inventory.settled))
    }
    /// See [`crate::neo::capture_journal::waiting_callers`].
    pub(in crate::neo) fn waiting_callers(
        &self,
        impact: crate::neo::embedding_drain::Impact,
        cancel: &Cancel,
    ) -> Result<Vec<(Principal, AgentContext)>, EngineError> {
        crate::neo::capture_journal::waiting_callers(self.journal.root_path(), impact, cancel)
    }
    /// The bindings with prepared plans in the directory of this workspace key, as they are now.
    /// No host is asked, nothing is leased.
    pub(in crate::neo) fn keys_beside(
        &self,
        workspace: &str,
        cancel: &Cancel,
    ) -> Result<Vec<String>, EngineError> {
        let canonical = crate::neo::merged::Layout::for_key(workspace).canonical;
        let inventory = self.journal.recovery_plans_of(&canonical, cancel)?;
        Ok(inventory.plans.iter().map(binding_key).collect())
    }
    /// The bindings whose prepared plans are past the age bound, read from the directories
    /// as they are now: no host is asked, nothing is leased.
    pub(in crate::neo) fn expired_keys(&self, cancel: &Cancel) -> Result<Vec<String>, EngineError> {
        let inventory = self.journal.recovery_plans(cancel)?;
        Ok(inventory
            .plans
            .iter()
            .filter(|plans| self.expired(plans))
            .map(binding_key)
            .collect())
    }
    /// Whether a binding's prepared plans are older than seven days by the host's clock
    /// (RE-D163): the bound of every retained input, inclusive like the pin's pending TTL.
    fn expired(&self, plans: &crate::neo::capture_journal::PendingPlans) -> bool {
        plans
            .written_ms
            .is_some_and(|at| crate::neo::capture_journal::past_age_bound(at, self.host.now_ms()))
    }
    /// Remove whole plans that interrupted writes left under a temporary name more than an
    /// hour ago; the number removed.
    pub(in crate::neo) fn remove_stale_temporaries(
        &self,
        cancel: &Cancel,
    ) -> Result<usize, EngineError> {
        self.journal.remove_stale_temporaries(cancel)
    }
    /// One attempt for one binding within `budget`; true when none of its plans is left.
    pub(in crate::neo) fn recover_key(&self, key: &str, budget: &Cancel, bounds: &Bounds) -> bool {
        let Some((canonical, digest)) = key.split_once('/') else {
            return true;
        };
        if digest == REVISION {
            return self.finish_revision(canonical, budget, bounds).is_ok();
        }
        match self.journal.binding_plans(canonical, digest, budget) {
            Ok(Some(plans)) => {
                self.recover_plans(&plans, budget, bounds, &mut RecoveryReport::default())
            }
            Ok(None) => true,
            Err(_) => false,
        }
    }
    /// See [`CaptureJournal::finish_revision`]; the host is asked as for a binding's plans.
    fn finish_revision(
        &self,
        canonical: &str,
        budget: &Cancel,
        bounds: &Bounds,
    ) -> Result<bool, EngineError> {
        // Without a caller who can be read no host is asked.
        let Ok(Some(caller)) = self.journal.revision_caller(canonical, budget) else {
            return self.journal.finish_revision(canonical, budget);
        };
        self.resolved(&caller.principal.agent_id, budget, bounds)?
            .journal
            .finish_revision(canonical, budget)
    }
    /// See [`CaptureJournal::finish_revision_of`].
    pub(in crate::neo) fn finish_revision_of(
        &self,
        workspace: &str,
        cancel: &Cancel,
    ) -> Result<bool, EngineError> {
        self.journal.finish_revision_of(workspace, cancel)
    }
    /// Whether a binding still has a prepared plan.
    pub(in crate::neo) fn has_plans(&self, key: &str, cancel: &Cancel) -> bool {
        key.split_once('/').is_some_and(|(canonical, digest)| {
            !matches!(
                self.journal.binding_plans(canonical, digest, cancel),
                Ok(None)
            )
        })
    }
    /// The key of the binding a caller's own journal writes use; this asks the host.
    pub(in crate::neo) fn binding_key(
        &self,
        principal: &crate::contract::Principal,
        agent: &crate::contract::AgentContext,
    ) -> Result<Option<String>, EngineError> {
        self.journal.binding_key(principal, agent)
    }
    /// Recover or close one binding's plans within its budget; false when they stay for a
    /// later attempt. Closing waits for the workspace leases under the same budget (I3):
    /// a lease held elsewhere defers the binding, it never stops anyone.
    fn recover_plans(
        &self,
        plans: &crate::neo::capture_journal::PendingPlans,
        budget: &Cancel,
        bounds: &Bounds,
        report: &mut RecoveryReport,
    ) -> bool {
        // RE-D163: prepared plans older than seven days are discarded and never resumed,
        // whatever their attempt count is; no attempt is counted for that. The inventory's
        // age only says that something may be due: under the leases every plan file is
        // judged by its own age, so a plan written since then is not discarded with it.
        if self.expired(plans) {
            return match self.journal.discard_expired_plans(plans, budget) {
                Ok((removed, left)) => {
                    if removed > 0 {
                        crate::rpc::diagnostics::degraded("neo-plans", "recovery-expired");
                    }
                    if left {
                        // What is left is not past the bound; it waits for its own recovery.
                        return false;
                    }
                    let _ = self.journal.note_plan_attempt(plans, 0);
                    report.closed += 1;
                    true
                }
                // The binding waits; the next pass or sweep applies the bound again.
                Err(_) => false,
            };
        }
        match self.recover_binding(plans, budget, bounds, report) {
            Ok(PlanOutcome::Recovered) => true,
            Ok(PlanOutcome::Deferred) | Err(_) => false,
            Ok(PlanOutcome::Closed(reason)) => {
                crate::rpc::diagnostics::degraded("neo-plans", reason);
                match self.journal.discard_plans(plans, budget) {
                    Ok(()) => {
                        let _ = self.journal.note_plan_attempt(plans, 0);
                        report.closed += 1;
                        true
                    }
                    // The attempt was counted; the next one closes the plans again.
                    Err(_) => false,
                }
            }
        }
    }
    /// Remember a binding whose plans stay, keyed by agent and owner for the status.
    fn defer(
        &self,
        report: &mut RecoveryReport,
        plans: &crate::neo::capture_journal::PendingPlans,
        bounds: &Bounds,
    ) {
        let key = plans.caller.as_ref().map_or_else(
            || (String::new(), plans.digest.clone()),
            |(caller, _)| {
                // The owner's name for the report needs the host; without an answer the
                // binding digest stands for it.
                let (host, principal, agent) = (
                    self.host.clone(),
                    caller.principal.clone(),
                    caller.agent.clone(),
                );
                bounds
                    .host_call(
                        caller.principal.agent_id.as_str(),
                        "neo-recovery",
                        &bounds.shutdown,
                        self.plan_budget(),
                        move || RequestContext::build(&principal, &agent, host.as_ref()),
                    )
                    .and_then(Result::ok)
                    .map_or_else(
                        || (caller.principal.agent_id.to_string(), plans.digest.clone()),
                        |ctx| (ctx.agent_id.to_string(), ctx.owner_user_id),
                    )
            },
        );
        report.deferred.insert(key);
    }
    /// Recover one owner binding: count first, then ask the host, then assess and replay
    /// its plans. The host is asked once, before any lease, with a budget (RE-D163); what
    /// follows runs on that answer.
    fn recover_binding(
        &self,
        plans: &crate::neo::capture_journal::PendingPlans,
        cancel: &Cancel,
        bounds: &Bounds,
        report: &mut RecoveryReport,
    ) -> Result<PlanOutcome, EngineError> {
        use crate::capture::failure::{classify, held_up, FailureClass, MAX_RECOVERY_ATTEMPTS};
        use crate::neo::capture_journal::PlanAssessment;
        let made = match self.journal.note_plan_attempt(plans, 1) {
            Ok(made) => made,
            Err(_) => return Ok(PlanOutcome::Deferred),
        };
        #[cfg(test)]
        crate::capture::retained::counted::point(self.host.state_dir(), &bounds.shutdown);
        if made >= MAX_RECOVERY_ATTEMPTS {
            return Ok(PlanOutcome::Closed("recovery-exhausted"));
        }
        let outcome = (|| -> Result<PlanOutcome, EngineError> {
            let Some((caller, ownership)) = &plans.caller else {
                return Ok(PlanOutcome::Closed("workspace-identity-changed"));
            };
            let view = self.resolved(&caller.principal.agent_id, cancel, bounds)?;
            if crate::neo::ownership::undecided(view.host.as_ref(), &caller.principal, ownership)? {
                // The plans wait until the key is settled, and that is no attempt.
                let _ = self.journal.note_plan_attempt(plans, -1);
                return Ok(PlanOutcome::Deferred);
            }
            match view.journal.assess_plans(plans, cancel)? {
                PlanAssessment::Ready => {}
                PlanAssessment::Revoked => {
                    return Ok(PlanOutcome::Closed("workspace-policy-disabled"))
                }
                PlanAssessment::Changed => {
                    return Ok(PlanOutcome::Closed("workspace-identity-changed"))
                }
                PlanAssessment::Maintenance => {
                    // Maintenance is no attempt: give the counted one back.
                    let _ = self.journal.note_plan_attempt(plans, -1);
                    return Ok(PlanOutcome::Deferred);
                }
            }
            let capture = view
                .journal
                .recover(&caller.principal, &caller.agent, cancel)?;
            let context =
                RequestContext::build(&caller.principal, &caller.agent, view.host.as_ref())?;
            let episode = view.journal.with_writer(
                &caller.principal,
                &caller.agent,
                &context,
                cancel,
                &|| Ok(()),
                |dir, proof, name, check| view.resume_episode(dir, proof, name, check, cancel),
            )?;
            let embedding = view.embedding_transaction(
                &caller.principal,
                &caller.agent,
                Some(&context),
                cancel,
                |session| crate::neo::embedding_publication::resume(&session, cancel),
            )?;
            report.capture_records += capture;
            report.episode_revisions += episode;
            report.embedding_revisions += embedding;
            Ok(PlanOutcome::Recovered)
        })();
        match outcome {
            Ok(PlanOutcome::Recovered) => {
                let _ = self.journal.note_plan_attempt(plans, 0);
                Ok(PlanOutcome::Recovered)
            }
            Ok(other) => Ok(other),
            // Like maintenance: the plans wait for the operator, and that is no attempt.
            Err(error)
                if crate::context::workspace_keys::refusal(&error).is_some()
                    || crate::store::root_id::refusal(&error).is_some() =>
            {
                let _ = self.journal.note_plan_attempt(plans, -1);
                Ok(PlanOutcome::Deferred)
            }
            Err(error) => match classify(&error) {
                FailureClass::Transient => {
                    if bounds.shutdown.is_cancelled() || held_up(&error) {
                        let _ = self.journal.note_plan_attempt(plans, -1);
                    }
                    Err(error)
                }
                FailureClass::Terminal(reason) => Ok(PlanOutcome::Closed(reason)),
            },
        }
    }
    /// Publish the prepared episode plan, and after it every earlier one that waits.
    pub(super) fn resume_episode(
        &self,
        dir: &crate::store::directory::TrustedDirectory,
        proof: &crate::neo::ownership::Ownership,
        name: &str,
        check: &dyn Fn() -> Result<(), EngineError>,
        cancel: &Cancel,
    ) -> Result<usize, EngineError> {
        let mut done = self.resume_one(dir, proof, name, check, cancel)?;
        while self.next_episode(dir, proof, name, check, cancel)? {
            done += self.resume_one(dir, proof, name, check, cancel)?;
        }
        Ok(done)
    }
    /// Put the next waiting episode plan in the place of the settled one
    /// ([`crate::neo::root_adoption`]). It was made for another checkpoint than the one there is
    /// now; what it adds to it, it adds to this one. One whose messages an episode tells by now
    /// has nothing to add.
    fn next_episode(
        &self,
        dir: &crate::store::directory::TrustedDirectory,
        proof: &crate::neo::ownership::Ownership,
        name: &str,
        check: &dyn Fn() -> Result<(), EngineError>,
        cancel: &Cancel,
    ) -> Result<bool, EngineError> {
        use crate::neo::{journal_io, root_adoption};
        let own = name
            .strip_prefix(root_adoption::EPISODE)
            .and_then(|name| name.strip_suffix(".json"))
            .ok_or(StoreError::Corrupt)?;
        let ending = root_adoption::WAITING_EPISODE;
        let Some((waiting, file)) = root_adoption::next_waiting(dir, own, ending)? else {
            return Ok(false);
        };
        let settled = || -> Result<bool, EngineError> {
            check()?;
            waiting.remove_file(&file)?;
            Ok(true)
        };
        let Some(mut plan) = episode_io::read(&waiting, &file, proof, cancel)? else {
            return settled();
        };
        let caller =
            crate::neo::caller::decode(field(&plan, "caller").ok_or(StoreError::Corrupt)?)?;
        let context = self.journal.authorize_caller(&caller, proof, cancel)?;
        let mut told = Vec::new();
        for episode in episode_plan::array(&plan, "episodes")? {
            told.extend(episode_plan::strings(episode_plan::array(
                episode,
                "memoryIds",
            )?)?);
        }
        let existing = journal_io::rows(dir, "episodes.jsonl", cancel)?;
        if episode_plan::in_episodes(&existing, &told, &context).len() == told.len() {
            return settled();
        }
        let session = str_field(&plan, "session")?.clone();
        let fits = self.sessions.transaction(
            &caller.principal,
            &caller.agent,
            &session,
            cancel,
            check,
            |checkpoint| {
                let state = checkpoint.state().clone();
                let next = field(&plan, "next").ok_or(StoreError::Corrupt)?;
                let next = root_adoption::furthest(&[&state, next])?;
                checkpoint.validate(&next)?;
                let adds = next != state;
                set(&mut plan, "previous", state)?;
                set(&mut plan, "next", next)?;
                Ok(adds)
            },
        )?;
        match episode_io::preflight(dir, &plan, &context, cancel) {
            Ok(_) if fits => episode_io::write(dir, name, proof, plan)?,
            // Another episode went on from the same one: this plan cannot any more.
            Ok(_) | Err(EngineError::Store(StoreError::Corrupt | StoreError::InvalidInput)) => {
                crate::rpc::diagnostics::degraded("neo-root", "earlier-plan-superseded");
            }
            Err(error) => return Err(error),
        }
        settled()
    }
    fn resume_one(
        &self,
        dir: &crate::store::directory::TrustedDirectory,
        proof: &crate::neo::ownership::Ownership,
        name: &str,
        check: &dyn Fn() -> Result<(), EngineError>,
        cancel: &Cancel,
    ) -> Result<usize, EngineError> {
        let Some(plan) = episode_io::read(dir, name, proof, cancel)? else {
            return Ok(0);
        };
        let session = str_field(&plan, "session")?;
        let caller =
            crate::neo::caller::decode(field(&plan, "caller").ok_or(StoreError::Corrupt)?)?;
        let context = self.journal.authorize_caller(&caller, proof, cancel)?;
        let original_check = || -> Result<(), EngineError> {
            check()?;
            if self.journal.authorize_caller(&caller, proof, cancel)? != context {
                return Err(StoreError::InvalidInput.into());
            }
            Ok(())
        };
        let forgotten = self.journal.forgotten_of_plan(&context)?;
        let void = episode_plan::tells_forgotten(&plan, dir, &forgotten, cancel)?;
        let publication = Publication {
            dir,
            proof,
            name,
            ctx: &context,
            check: &original_check,
        };
        self.sessions.transaction(
            &caller.principal,
            &caller.agent,
            session,
            cancel,
            &original_check,
            |checkpoint| {
                if !void {
                    return episode_io::replay(&publication, &plan, checkpoint, cancel);
                }
                let anew = self.told_anew(&publication, &plan, &caller, checkpoint, cancel)?;
                original_check()?;
                let Some(anew) = anew else {
                    let settled = crate::text::json::TolerantJsonValue::Null;
                    episode_io::write(dir, name, proof, settled)?;
                    return Ok(0);
                };
                episode_io::write(dir, name, proof, anew.clone())?;
                episode_io::replay(&publication, &anew, checkpoint, cancel)
            },
        )
    }
    /// The plan again for what is left of its messages, without the forgotten ones and without a
    /// provider. `None` when an episode tells all of them by now, or when the plan does not fit
    /// the files any more: then it is given up, and the checkpoint stays before its turns.
    fn told_anew(
        &self,
        publication: &Publication<'_>,
        plan: &Json,
        caller: &crate::neo::caller::Caller,
        checkpoint: &Checkpoint<'_>,
        cancel: &Cancel,
    ) -> Result<Option<Json>, EngineError> {
        let Publication {
            dir,
            proof,
            ctx,
            check,
            ..
        } = *publication;
        let state = checkpoint.state();
        if Some(state) == field(plan, "next") {
            return Ok(None);
        }
        let told = || -> Result<Option<Json>, EngineError> {
            if Some(state) != field(plan, "previous") {
                return Err(StoreError::Corrupt.into());
            }
            let now = self.now()?;
            let mood =
                self.mood
                    .read(&caller.principal, &caller.agent, cancel, |state, time| {
                        state.describe(time)
                    })?;
            let input = Build {
                messages: Messages::Plan(plan),
                ctx,
                dir,
                session: str_field(plan, "session")?,
                now: &now,
                mood: &mood,
                names: &|| names(proof, ctx, check, cancel),
                narrative: None,
                check,
                forgotten: &|| self.journal.forgotten_of_plan(ctx),
            };
            let Some(mut anew) = episode_plan::build(&input, state, cancel)? else {
                return Ok(None);
            };
            let caller = field(plan, "caller").ok_or(StoreError::Corrupt)?;
            set(&mut anew, "caller", caller.clone())?;
            checkpoint.validate(field(&anew, "next").ok_or(StoreError::Corrupt)?)?;
            episode_io::preflight(dir, &anew, ctx, cancel)?;
            Ok(Some(anew))
        };
        match told() {
            Err(EngineError::Store(StoreError::Corrupt | StoreError::InvalidInput)) => {
                crate::rpc::diagnostics::degraded("neo", "episode-plan-given-up");
                Ok(None)
            }
            told => told,
        }
    }
}
