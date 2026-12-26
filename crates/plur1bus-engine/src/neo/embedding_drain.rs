//! Authorized, synchronous Neo embedding work with a frozen replay plan. No detached jobs.
//!
//! A drain has two limits. The first ends the embedding: no further text goes out, and what
//! is embedded by then is published, so a backlog that does not fit into one drain shrinks
//! with every one. The second ends the drain itself. The time between them is for the
//! publication. A cancellation by the caller ends both at once, and nothing more is published.
//!
//! A drain embeds and publishes part by part, and to publish it waits for the workspace as
//! long as it has time: beside a writer that does not let go it loses one part at most.
//!
//! The workspace lease is held while the entries are chosen and while the result is
//! published, not while the provider works: the next capture, a correction or a deletion goes
//! on beside a drain. What such a writer changed meanwhile is neither handed out nor
//! published. A lease of its own keeps every other drain of the workspace out throughout, so
//! no text is embedded twice. A capture's drain that finds another one at work ends at once;
//! the one at work looks once more for new entries before it ends. The job waits a moment for
//! the other one, and says so when it was left out.
use super::{
    capture_journal::Limits,
    embedding_plan::{self, Attempt, Beside},
    embedding_publication::{self, Session},
    episode_store::EpisodeStore,
};
use crate::{
    context::RequestContext,
    contract::{deadline_now, AgentContext, Cancel, EngineError, JobName, Principal, StoreError},
    embedding::{identity::try_identity_id, EmbeddingProvider},
    jobs::authority::JobAuthority,
};
use std::{
    collections::VecDeque,
    sync::Arc,
    time::{Duration, Instant},
};

/// Queue impact selection, using the Node low-impact default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Impact {
    /// Ordinary low-impact work.
    #[default]
    Low,
    /// Medium-impact work explicitly requested by the composition.
    Medium,
    /// High-impact work explicitly requested by the composition.
    High,
    /// Critical-impact work explicitly requested by the composition.
    Critical,
    /// All impacts, with the same caller authorization.
    All,
}
impl Impact {
    pub(crate) fn from_config(value: Option<&str>) -> Result<Self, StoreError> {
        match value
            .filter(|value| !value.is_empty())
            .unwrap_or("low")
            .to_ascii_lowercase()
            .as_str()
        {
            "low" => Ok(Self::Low),
            "medium" => Ok(Self::Medium),
            "high" => Ok(Self::High),
            "critical" => Ok(Self::Critical),
            "all" => Ok(Self::All),
            _ => Err(StoreError::InvalidInput),
        }
    }

    pub(super) fn accepts(self, value: &str) -> bool {
        self == Self::All
            || value
                == match self {
                    Self::Low => "low",
                    Self::Medium => "medium",
                    Self::High => "high",
                    Self::Critical => "critical",
                    Self::All => "all",
                }
    }
}
/// Bounded native work options; failed attempts consume the same budget as successes.
#[derive(Clone, Debug)]
pub struct DrainOptions {
    /// Maximum attempts, 1..=1000. Zero uses Node's default of 100.
    pub max_items: usize,
    /// Requested impact; defaults to low.
    pub impact: Impact,
}
impl DrainOptions {
    pub(super) fn limit(&self) -> usize {
        match self.max_items {
            0 => 100,
            items => items,
        }
    }
}
impl Default for DrainOptions {
    fn default() -> Self {
        Self {
            max_items: 100,
            impact: Impact::Low,
        }
    }
}
/// What is left of a drain's time for the publication, at most: the ten seconds the capture
/// hook keeps back as well. A shorter drain keeps back a quarter.
const PUBLICATION_TIME: Duration = Duration::from_secs(10);

/// Counts include only this caller's visible queue. Recovered work is not counted twice.
/// All zero when another drain works on the workspace and this one left it alone.
#[derive(Default, Debug, PartialEq, Eq)]
pub struct DrainResult {
    /// Newly embedded targets.
    pub processed: usize,
    /// Visible entries whose current status remains pending.
    pub pending: usize,
    /// Missing, unavailable or unsupported targets skipped in this attempt.
    pub skipped: usize,
    /// Attempts deferred because the provider was unavailable or returned invalid output.
    pub deferred: usize,
}
/// Composition-owned provider and durable source store. Construction replays prepared work only.
pub struct EmbeddingDrain {
    episodes: Arc<EpisodeStore>,
    provider: Option<Arc<dyn EmbeddingProvider>>,
    space: Option<String>,
}
impl EmbeddingDrain {
    /// Validate provider identity and finish already-prepared Neo publications before admission.
    /// Recovery uses saved vectors; it never calls the provider.
    pub fn new(
        episodes: Arc<EpisodeStore>,
        provider: Option<Arc<dyn EmbeddingProvider>>,
    ) -> Result<Self, EngineError> {
        let drain = Self::bind(episodes, provider)?;
        drain.episodes.recover_pending(&Cancel::never())?;
        Ok(drain)
    }
    /// Validate provider identity only. For a composition that recovers prepared plans on
    /// its own, per owner binding and outside its construction (RE-D162).
    pub fn bind(
        episodes: Arc<EpisodeStore>,
        provider: Option<Arc<dyn EmbeddingProvider>>,
    ) -> Result<Self, EngineError> {
        let space = provider
            .as_ref()
            .map(|p| try_identity_id(p.identity()))
            .transpose()?;
        Ok(Self {
            episodes,
            provider,
            space,
        })
    }
    /// Drain synchronously; whatever is read for the choice or written holds both the native
    /// and the interoperable Node workspace writer leases.
    /// Embedding ends early enough before `cancel`'s deadline to publish what is done.
    pub fn drain(
        &self,
        principal: &Principal,
        agent: &AgentContext,
        options: &DrainOptions,
        cancel: &Cancel,
    ) -> Result<DrainResult, EngineError> {
        self.drain_inner(principal, agent, None, options, None, cancel)
            .map(Option::unwrap_or_default)
    }

    /// [`Self::drain`] with the caller's own limit for the embedding. `None` when another drain
    /// works on the workspace: that one may be somebody else's and leave these entries alone.
    pub(super) fn drain_within(
        &self,
        principal: &Principal,
        agent: &AgentContext,
        options: &DrainOptions,
        embedding: Instant,
        cancel: &Cancel,
    ) -> Result<Option<DrainResult>, EngineError> {
        self.drain_inner(principal, agent, None, options, Some(embedding), cancel)
    }

    /// Drain only the live workspace binding covered by the native job authority. `None` when
    /// another drain works on it and does not end while this one waits for it.
    pub(crate) fn drain_for_job(
        &self,
        authority: &JobAuthority,
        options: &DrainOptions,
        cancel: &Cancel,
    ) -> Result<Option<DrainResult>, EngineError> {
        if !matches!(
            authority.job(),
            JobName::EmbeddingDrain | JobName::PostTurnRefine
        ) {
            return Err(crate::jobs::authority::unbound());
        }
        let (principal, agent) = authority.caller();
        self.drain_inner(
            principal,
            agent,
            Some(authority.request()),
            options,
            None,
            cancel,
        )
    }

    fn drain_inner(
        &self,
        principal: &Principal,
        agent: &AgentContext,
        expected: Option<&RequestContext>,
        options: &DrainOptions,
        embedding: Option<Instant>,
        cancel: &Cancel,
    ) -> Result<Option<DrainResult>, EngineError> {
        if options.max_items > 1000 {
            return Err(StoreError::InvalidInput.into());
        }
        let cancel = cancel.limited_to(Instant::now() + Duration::from_secs(300));
        let embedding = cancel.limited_to(embedding.unwrap_or_else(|| {
            let left = cancel.remaining().unwrap_or_default();
            deadline_now() + left.saturating_sub(PUBLICATION_TIME.min(left / 4))
        }));
        // Only the job waits for another drain. A capture's drain leaves at once.
        let patient = expected.is_some();
        let result = self.episodes.as_only_drain(
            principal,
            agent,
            expected,
            patient,
            &cancel,
            |beside| {
                let drain = Bound {
                    of: self,
                    principal,
                    agent,
                    beside,
                    embedding: &embedding,
                    cancel: &cancel,
                };
                let mut result = DrainResult::default();
                let chosen = drain.look(options, false, &mut result)?;
                let left = options.limit() - chosen;
                // Whoever handed entries over meanwhile found this drain at work. One more
                // look finds them; what comes after that waits for the next drain.
                if chosen > 0 && left > 0 && !embedding.is_cancelled() {
                    let options = DrainOptions {
                        max_items: left,
                        ..options.clone()
                    };
                    drain.look(&options, true, &mut result)?;
                }
                Ok(result)
            },
        )?;
        let Some(result) = result else {
            crate::capture::drain_lane::left_out(1, "another drain works on the workspace");
            return Ok(None);
        };
        if embedding.is_cancelled() && result.pending > 0 {
            log::info!(
                "neo: an embedding drain ran out of time; {} entries embedded, {} stay pending",
                result.processed,
                result.pending
            );
        }
        Ok(Some(result))
    }
}

/// A drain at work: the only one in its workspace.
struct Bound<'a> {
    of: &'a EmbeddingDrain,
    principal: &'a Principal,
    agent: &'a AgentContext,
    beside: &'a Beside<'a>,
    embedding: &'a Cancel,
    cancel: &'a Cancel,
}
impl Bound<'_> {
    /// Choose entries, then embed and publish them part by part, and count that in `result`.
    /// Returns how many were chosen.
    fn look(
        &self,
        options: &DrainOptions,
        again: bool,
        result: &mut DrainResult,
    ) -> Result<usize, EngineError> {
        let (provider, space) = (self.of.provider.as_deref(), self.of.space.as_deref());
        let choice = self.leased(self.embedding, |session| {
            embedding_plan::choose(session, provider, space, options, again, self.cancel)
        });
        let (chosen, pending) = match choice {
            // The workspace did not get free in time. What is published stays published.
            Err(EngineError::Cancelled(_))
                if again && self.embedding.is_cancelled() && !self.cancel.is_cancelled() =>
            {
                return Ok(0);
            }
            choice => choice?,
        };
        result.pending = pending;
        let count = chosen.len();
        let mut rest = VecDeque::from(chosen);
        while !rest.is_empty() {
            let attempts = embedding_plan::embed(
                &mut rest,
                self.beside,
                provider,
                self.embedding,
                self.cancel,
            )?;
            if !attempts.is_empty() {
                // Nobody waits for this drain, and what it holds is lost if it gives up: it
                // waits for the workspace as long as it has time.
                let part = self.leased(self.cancel, |session| self.publish(session, attempts))?;
                result.processed += part.processed;
                result.skipped += part.skipped;
                result.deferred += part.deferred;
                result.pending = part.pending;
            }
        }
        Ok(count)
    }

    /// Under the workspace lease: what of these attempts still holds.
    fn publish(
        &self,
        session: &Session<'_>,
        attempts: Vec<Attempt>,
    ) -> Result<DrainResult, EngineError> {
        let (provider, space) = (self.of.provider.as_deref(), self.of.space.as_deref());
        let (plan, planned) =
            embedding_plan::plan(session, attempts, provider, space, self.cancel)?;
        if let Some(plan) = plan {
            (session.check)()?;
            super::episode_io::write(session.dir, &session.name, session.proof, plan)?;
            embedding_publication::resume(session, self.cancel)?;
        }
        Ok(planned)
    }

    /// Run `step` under the workspace lease, once prepared plans are published. Waits for
    /// the lease until `wait` ends.
    fn leased<T>(
        &self,
        wait: &Cancel,
        step: impl FnOnce(&Session<'_>) -> Result<T, EngineError>,
    ) -> Result<T, EngineError> {
        let (beside, cancel) = (self.beside, self.cancel);
        let limits = Limits {
            cancel,
            wait: Some(wait),
        };
        self.of.episodes.embedding_transaction(
            self.principal,
            self.agent,
            Some(beside.ctx),
            limits,
            |session| {
                if session.proof != beside.proof {
                    return Err(StoreError::InvalidInput.into());
                }
                super::revision_io::guard_pending(session.dir, cancel)?;
                embedding_publication::resume(&session, cancel)?;
                embedding_publication::guard_other_pending(session.dir, &session.name, cancel)?;
                step(&session)
            },
        )
    }
}

#[cfg(test)]
#[path = "embedding_drain_tests.rs"]
mod tests;
