//! Keeps the `KNOWLEDGE.md` of the agent's owner: promotes what waits through the same source-marker and
//! queue writer as A1, then has condensed what has grown too large.
//!
//! A run that did not get through says why. The next one makes up for it, because a card leaves the queue
//! only once it is in the file.
use super::{
    knowledge_condense::Condensing,
    lance_scope::LanceScope,
    llm::CompleteFor,
    registry::{JobBody, JobContext, JobReport},
};
use crate::{
    contract::{Cancel, EngineError, JobName, JobOutcome, StoreError},
    jobs::authority::JobAuthority,
    neo::capture_journal::CaptureJournal,
    ops::{
        knowledge_promotion::{
            named, waiting, NativePromotion, FILE_FULL, UNREAD_FILE, UNREAD_QUEUE, UNREAD_SOURCES,
        },
        memory::MemoryReader,
    },
    rpc::diagnostics::degraded,
};
use serde_json::Value;
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

const ALL: Duration = Duration::from_secs(60);
/// After that nothing new is begun, and the next run goes on. The host waits for a job half a minute.
const BEGINNING: Duration = Duration::from_secs(15);
/// From so many cards on it is worth a word that they wait.
const MANY: usize = 3;
const BUSY: &str = "knowledge_busy";

pub(crate) struct KnowledgeUpdate {
    pub scope: Arc<LanceScope>,
    pub reader: Arc<MemoryReader>,
    pub root: PathBuf,
    pub base: PathBuf,
    pub completion: Option<Arc<CompleteFor>>,
}

impl JobBody for KnowledgeUpdate {
    fn name(&self) -> JobName {
        JobName::KnowledgeUpdate
    }

    fn run(&self, context: &JobContext, caller: &Cancel) -> Result<JobReport, EngineError> {
        let started = Instant::now();
        let cancel = caller.limited_to(started + ALL);
        let ended = self.update(context, started + BEGINNING, &cancel);
        caller.check()?;
        ended.or_else(told)
    }
}

impl KnowledgeUpdate {
    fn update(
        &self,
        context: &JobContext,
        until: Instant,
        cancel: &Cancel,
    ) -> Result<JobReport, EngineError> {
        let authority = context.authority()?;
        let person = Some(authority);
        let skip = self.scope.check_publishing(authority, cancel);
        if let Some(skip) = named(person, UNREAD_SOURCES, skip)? {
            return Ok(skip);
        }
        let host = self.scope.operations.host_handle();
        let configured = || -> Result<Value, EngineError> {
            let config = serde_json::to_value(host.config()).map_err(|_| StoreError::Corrupt)?;
            let config = crate::config::effective_config(&config);
            Ok(config.map_err(|_| StoreError::InvalidInput)?)
        };
        let config = configured()?;
        if config["schicht15"]["enabled"] == false {
            return Ok(report(JobOutcome::Skipped, "knowledge_disabled"));
        }
        match CaptureJournal::open(&self.root, host.clone(), self.scope.policy.clone()) {
            Ok(journal) => {
                let promotion = NativePromotion::new(self.reader.clone(), Arc::new(journal));
                let mut done = Promoted::default();
                let ended = promote(&promotion, authority, until, &mut done, cancel);
                context.note_count("promoted", done.promoted)?;
                context.note_count("skipped", done.skipped)?;
                ended?;
                if done.busy && done.promoted == 0 {
                    return Ok(report(JobOutcome::Skipped, BUSY));
                }
            }
            Err(StoreError::Io {
                kind: std::io::ErrorKind::NotFound,
            }) => {}
            Err(error) => return Err(error.into()),
        }
        let left = waiting(host.as_ref(), &authority.request().agent_id, cancel);
        let left = named(person, UNREAD_QUEUE, left)?;
        context.note_count("waiting", left)?;
        if left >= MANY {
            degraded("knowledge", "entries-waiting");
        }
        let (principal, agent) = authority.caller();
        let _operation = self.scope.operations.enter(principal, agent)?;
        let check = || -> Result<(), EngineError> {
            let skip = self.scope.check_publishing(authority, cancel)?;
            if skip.is_some() || configured()? != config {
                return Err(StoreError::Unavailable.into());
            }
            Ok(())
        };
        let condensing = Condensing {
            scope: &self.scope,
            base: &self.base,
            completion: self.completion.as_deref(),
            context,
            config: &config,
            until,
            check: &check,
        };
        let done = condensing.run(cancel)?;
        if done.requests > 0 {
            context.note_count("condensed", done.copies)?;
            context.note_count("condenseCalls", done.requests)?;
            context.note_count("condenseDiscarded", done.discarded)?;
        }
        Ok(JobReport {
            outcome: JobOutcome::Completed,
            reason: done.reason,
        })
    }
}

fn report(outcome: JobOutcome, reason: &str) -> JobReport {
    JobReport {
        outcome,
        reason: Some(reason.into()),
    }
}

/// What the ledger says of a run that did not get through. Any other error stays without a name.
fn told(error: EngineError) -> Result<JobReport, EngineError> {
    const NAMED: [&str; 4] = [UNREAD_SOURCES, UNREAD_QUEUE, UNREAD_FILE, FILE_FULL];
    let (outcome, reason) = match &error {
        EngineError::NotAvailable { reason } if NAMED.contains(&reason.as_str()) => {
            (JobOutcome::Failed, reason.as_str())
        }
        EngineError::Store(StoreError::Busy) => (JobOutcome::Skipped, BUSY),
        EngineError::Store(_) => (JobOutcome::Failed, "knowledge_not_written"),
        EngineError::Cancelled(_) => (JobOutcome::Failed, "knowledge_timeout"),
        _ => return Err(error),
    };
    Ok(report(outcome, reason))
}

/// How many cards went into the file, how many did not, and whether somebody else was writing to it.
#[derive(Debug, Default)]
pub(crate) struct Promoted {
    pub promoted: usize,
    pub skipped: usize,
    pub busy: bool,
}

/// Promote what waits, a few cards at a time. What is in the file stays there whatever becomes of the rest.
pub(crate) fn promote(
    promotion: &NativePromotion,
    authority: &JobAuthority,
    until: Instant,
    done: &mut Promoted,
    cancel: &Cancel,
) -> Result<(), EngineError> {
    let mut tried = HashSet::new();
    loop {
        let result = promotion.run_for_job(authority, &mut tried, cancel)?;
        let result = serde_json::to_value(result).map_err(|_| StoreError::Corrupt)?;
        let items = result["items"].as_array().ok_or(StoreError::Corrupt)?;
        let of = |key: &str, value: &str| items.iter().filter(|item| item[key] == value).count();
        let promoted = of("outcome", "promoted");
        done.promoted += promoted;
        done.skipped += items.len() - promoted;
        done.busy = of("reason", "lock-busy") > 0;
        if items.is_empty() || done.busy || Instant::now() >= until {
            return Ok(());
        }
    }
}
