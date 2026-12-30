//! Durable private episodes coupled to their session checkpoint, with exact pending replay.
use super::{
    capture_journal::{CaptureJournal, JournalResult},
    derived_fields::str_field,
    episode_io::{self, Publication},
    episode_plan::{self, Build, Messages},
    session_store::SessionStore,
    turn_batch::MessageMetadata,
};
use crate::{
    capture::{emotion_pool::EmotionalPool, shared_scope::CapturePolicy},
    context::RequestContext,
    contract::{Cancel, EngineError, HostServices, LlmPort, StoreError, TurnRecord},
    text::js::JsString,
};
use chrono::{SecondsFormat, TimeZone, Utc};
use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

#[path = "episode_embedding.rs"]
mod embedding;
#[path = "episode_rebuild.rs"]
mod rebuild;
#[path = "episode_recovery.rs"]
mod recovery;
pub use recovery::RecoveryReport;

/// Composition-owned root, actual host/policy and the shared capture/recall mood pool.
pub struct EpisodeStore {
    journal: CaptureJournal,
    sessions: SessionStore,
    host: Arc<dyn HostServices>,
    mood: Arc<EmotionalPool>,
    narrative: Option<Arc<dyn LlmPort>>,
}
/// What a test does on this thread right before an episode plan is prepared or published.
#[cfg(test)]
pub(super) type Publishing = Box<dyn Fn(&str)>;
#[cfg(test)]
thread_local! {
    pub(super) static PUBLISHING: std::cell::RefCell<Option<Publishing>> =
        const { std::cell::RefCell::new(None) };
}
#[cfg(test)]
fn publishing(step: &str) {
    PUBLISHING.with(|hook| {
        if let Some(hook) = hook.borrow().as_ref() {
            hook(step);
        }
    });
}
impl EpisodeStore {
    /// Opening holds physical roots but creates no state, episode, lease or provider work.
    pub fn open(
        root: &Path,
        host: Arc<dyn HostServices>,
        policy: Arc<dyn CapturePolicy>,
        mood: Arc<EmotionalPool>,
    ) -> Result<Self, StoreError> {
        Ok(Self {
            journal: CaptureJournal::open(root, host.clone(), policy)?,
            sessions: SessionStore::open(root, host.clone())?,
            host,
            mood,
            narrative: None,
        })
    }
    /// See [`CaptureJournal::sync_sources`].
    pub(super) fn sync_sources(&self, workspace: &str) -> Result<(), StoreError> {
        self.journal.sync_sources(workspace)
    }
    /// Use a composition-authorized provider for synchronous narrative enrichment.
    /// Routing and credentials must already be bound by the host; this builder grants none.
    /// Prepared recovery never calls the provider. The default remains deterministic-only.
    pub fn with_narrative(mut self, port: Arc<dyn LlmPort>) -> Self {
        self.narrative = Some(port);
        self
    }
    /// Pre-store capture writes the authenticated source journals idempotently.
    pub fn record(
        &self,
        turn: &TurnRecord,
        context: &RequestContext,
        cancel: &Cancel,
    ) -> Result<JournalResult, EngineError> {
        self.journal.record(turn, context, cancel)
    }
    /// [`Self::record`] with the time a new plan's rows carry: the turn's own time when a
    /// retained record is resumed (RE-D163), the host's clock otherwise.
    pub(super) fn record_with_metadata(
        &self,
        turn: &TurnRecord,
        context: &RequestContext,
        at_ms: Option<i64>,
        metadata: Option<&[MessageMetadata]>,
        cancel: &Cancel,
    ) -> Result<JournalResult, EngineError> {
        self.journal
            .record_with_metadata(turn, context, at_ms, metadata, cancel)
    }
    /// Complete ordinary episodes, optionally enriched through the bound provider. No background job or vault publication.
    /// A pending publication is recovered before newer work can advance any session checkpoint.
    pub fn process(
        &self,
        turn: &TurnRecord,
        context: &RequestContext,
        cancel: &Cancel,
    ) -> Result<usize, EngineError> {
        self.finish(turn, context, cancel, true)
    }

    /// Publish Neo turns and episodes using metadata from an authenticated host.
    /// The journal and episode selector derive IDs from the same raw messages.
    pub fn process_host_messages(
        &self,
        turn: &TurnRecord,
        context: &RequestContext,
        metadata: &[MessageMetadata],
        cancel: &Cancel,
    ) -> Result<usize, EngineError> {
        self.finish_inner(turn, context, cancel, true, Some(metadata), true)
    }

    pub(super) fn finish(
        &self,
        turn: &TurnRecord,
        context: &RequestContext,
        cancel: &Cancel,
        episodes: bool,
    ) -> Result<usize, EngineError> {
        // Whoever calls this kept the turn until now.
        self.finish_inner(turn, context, cancel, episodes, None, true)
    }

    /// `waited`: the turn is resumed, and its messages may have been forgotten since.
    pub(super) fn finish_inner(
        &self,
        turn: &TurnRecord,
        context: &RequestContext,
        cancel: &Cancel,
        episodes: bool,
        metadata: Option<&[MessageMetadata]>,
        waited: bool,
    ) -> Result<usize, EngineError> {
        if turn.incognito {
            return Ok(0);
        }
        let cancel = cancel.limited_to(Instant::now() + Duration::from_secs(300));
        if episodes && !self.journal.has(turn, context)? {
            self.journal
                .record_turn(turn, context, None, metadata, waited, &cancel)?;
        }
        let session = JsString::from(
            turn.session_key
                .as_deref()
                .filter(|s| !s.is_empty())
                .or(turn.run_id.as_deref())
                .unwrap_or(""),
        );
        self.journal
            .transaction(turn, context, &cancel, |dir, proof, name, check| {
                let publication = Publication {
                    dir,
                    proof,
                    name,
                    ctx: context,
                    check,
                };
                let recovered = self.resume_episode(dir, proof, name, check, &cancel)?;
                self.sessions.transaction(
                    &turn.principal,
                    &turn.agent,
                    &session,
                    &cancel,
                    check,
                    |checkpoint| {
                        let now = self.now()?;
                        let plan = if episodes {
                            let mood = self.mood.read(
                                &turn.principal,
                                &turn.agent,
                                &cancel,
                                |state, time| state.describe(time),
                            )?;
                            let names = || names(proof, context, check, &cancel);
                            let input = Build {
                                messages: Messages::Turn(turn, metadata),
                                ctx: context,
                                dir,
                                session: &session,
                                now: &now,
                                mood: &mood,
                                names: &names,
                                narrative: self.narrative.as_deref(),
                                check,
                                forgotten: &|| self.journal.forgotten(context),
                            };
                            episode_plan::build(&input, checkpoint.state(), &cancel)?
                        } else {
                            episode_plan::checkpoint_only(turn, checkpoint.state(), &session, &now)?
                        };
                        let Some(mut plan) = plan else {
                            return Ok(recovered);
                        };
                        // What a provider told about the owner's text is published only if
                        // capture is still allowed then: every check up to the end asks.
                        let _afresh = (episodes && self.narrative.is_some())
                            .then(super::capture_journal::DecideAfresh::begin);
                        super::derived_fields::set(
                            &mut plan,
                            "caller",
                            super::caller::encode(&turn.principal, &turn.agent)?,
                        )?;
                        let next =
                            super::merged_order::field(&plan, "next").ok_or(StoreError::Corrupt)?;
                        checkpoint.validate(next)?;
                        episode_io::preflight(dir, &plan, context, &cancel)?;
                        #[cfg(test)]
                        publishing("prepare");
                        check()?;
                        episode_io::write(dir, name, proof, plan.clone())?;
                        #[cfg(test)]
                        publishing("publish");
                        Ok(recovered
                            + episode_io::replay(&publication, &plan, checkpoint, &cancel)?)
                    },
                )
            })
    }
    /// The host's clock as the journals write it.
    fn now(&self) -> Result<JsString, StoreError> {
        let now = Utc
            .timestamp_millis_opt(self.host.now_ms())
            .single()
            .ok_or(StoreError::InvalidInput)?
            .to_rfc3339_opts(SecondsFormat::Millis, true);
        Ok(JsString::from(now.as_str()))
    }
}
/// What the workspace calls the person and the agent.
fn names(
    proof: &super::ownership::Ownership,
    context: &RequestContext,
    check: &dyn Fn() -> Result<(), EngineError>,
    cancel: &Cancel,
) -> Result<super::participant_names::ParticipantNames, EngineError> {
    check()?;
    let workspace = crate::store::directory::TrustedDirectory::open_in_step(Path::new(
        proof.workspace_directory(),
    ))?;
    let names = super::participant_names::resolve(&workspace, context.agent_id.as_str(), cancel)?;
    check()?;
    Ok(names)
}
