//! Caller-bound A1 publication. The atomic source marker is the commit receipt, as in Node.
use super::{
    conflict_file as io,
    context::error,
    durable_merge::{
        check_promotion_cleanup, knowledge_queue_for_promotion, restrict_promotion_cleanup,
    },
    interference_state::Record,
    memory::{MemoryReader, ReadSource, SourceKind},
    promotion_plan::{self, PromotionInput},
};
use crate::jobs::authority::JobAuthority;
use crate::{
    context::RequestContext,
    contract::{
        AgentContext, Cancel, EngineError, MemoryOpErrorCode, MemoryPromotionReason,
        MemoryPromotionResult, MemoryPromotionResultItemsItem,
        MemoryPromotionResultItemsItemOutcome, Principal, StoreError,
    },
    neo::capture_journal::CaptureJournal,
    recall::acl::AclSubject,
    store::{directory::TrustedDirectory, lock::Lock, shared_row::MemoryRecord},
    text::json::parse_json,
};
use std::{path::PathBuf, sync::Arc, time::Duration};
#[path = "knowledge_promotion_budget.rs"]
mod budget;
#[path = "knowledge_promotion_pending.rs"]
mod pending;
pub(crate) use pending::waiting;
#[cfg(feature = "testkit")]
type Observer = Arc<dyn Fn(&str) -> Result<(), EngineError> + Send + Sync>;

/// What a promotion for a person could not read, or has no room for. Its ledger tells which, and nothing else.
pub(crate) const UNREAD_SOURCES: &str = "sources_unavailable";
pub(crate) const UNREAD_QUEUE: &str = "knowledge_queue_unreadable";
pub(crate) const UNREAD_FILE: &str = "knowledge_file_unreadable";
pub(crate) const FILE_FULL: &str = "knowledge_file_full";

/// Name what failed where a person's file is written. A foreground caller keeps the error as it is.
pub(crate) fn named<T>(
    person: Option<&JobAuthority>,
    reason: &str,
    result: Result<T, EngineError>,
) -> Result<T, EngineError> {
    match result {
        Err(EngineError::Store(_)) if person.is_some() => Err(EngineError::NotAvailable {
            reason: reason.into(),
        }),
        result => result,
    }
}
/// Deterministic publisher sharing the actual foreground/capture writer fence.
pub struct NativePromotion {
    reader: Arc<MemoryReader>,
    journal: Arc<CaptureJournal>,
    #[cfg(feature = "testkit")]
    observer: Option<Observer>,
}
impl NativePromotion {
    /// Retain native ownership/lifecycle and policy-bound writer services; no I/O at construction.
    pub fn new(reader: Arc<MemoryReader>, journal: Arc<CaptureJournal>) -> Self {
        Self {
            reader,
            journal,
            #[cfg(feature = "testkit")]
            observer: None,
        }
    }
    /// Test-only observation boundary; never a production approval or bypass.
    #[cfg(feature = "testkit")]
    #[must_use]
    pub fn with_observer(mut self, observer: Observer) -> Self {
        self.observer = Some(observer);
        self
    }
    fn observe(&self, phase: &str) -> Result<(), EngineError> {
        #[cfg(feature = "testkit")]
        if let Some(observer) = &self.observer {
            observer(phase)?;
        }
        let _ = phase;
        Ok(())
    }
    /// Publish explicit IDs from a foreground human/system caller. No provider is consulted.
    /// Retries consult committed source markers; queue cleanup never duplicates the Markdown.
    pub fn run(
        &self,
        ids: &[String],
        principal: &Principal,
        agent: &AgentContext,
        cancel: &Cancel,
    ) -> Result<MemoryPromotionResult, EngineError> {
        self.run_checked(ids, (principal, agent), cancel, &|| Ok(()), None, None)
    }
    /// Publish the cards the system chose into the file of the person the host proved, where the
    /// scheduled run writes too: same file, same markers, same locks and same daily budget (RS2-7g). A card
    /// that is not certainly this person's stays out and is reported.
    pub(crate) fn run_for_person(
        &self,
        ids: &[String],
        person: &JobAuthority,
        cancel: &Cancel,
    ) -> Result<MemoryPromotionResult, EngineError> {
        let check = || person.check(cancel);
        self.run_checked(ids, person.caller(), cancel, &check, None, Some(person))
    }
    fn run_checked(
        &self,
        ids: &[String],
        caller: (&Principal, &AgentContext),
        cancel: &Cancel,
        selection_check: &dyn Fn() -> Result<(), EngineError>,
        expected_queue: Option<Option<&[u8]>>,
        scheduled: Option<&JobAuthority>,
    ) -> Result<MemoryPromotionResult, EngineError> {
        cancel.check()?;
        selection_check()?;
        let (principal, agent) = caller;
        // A foreground promotion writes card text into KNOWLEDGE.md (R-Ü9-8); a
        // scheduled run is gated by its job before it gets here.
        let operation = if scheduled.is_some() {
            self.reader.context.enter(principal, agent)?
        } else {
            // It writes the file of a person, whose place carries the key.
            self.reader.context.before_write(&principal.agent_id);
            self.reader.context.enter_reading(principal, agent)?
        };
        let ctx = &operation.context;
        check_authority(ctx, scheduled)?;
        let raw = serde_json::to_value(self.reader.context.host().config())
            .map_err(|_| StoreError::Corrupt)?;
        let config = crate::config::effective_config(&raw).map_err(|_| StoreError::InvalidInput)?;
        let now = self.reader.context.host().now_ms();
        let subject = AclSubject::from_context(ctx);
        let empty = parse_json("{}").map_err(|_| StoreError::Corrupt)?;
        // Preflight the exact A1 bounds without opening or leasing a source or creating publication files.
        let preflight = promotion_plan::plan(
            &PromotionInput {
                context: &subject,
                config: &config,
                ids: Some(ids),
                pending: &empty,
                content: None,
                now,
                lock_busy: true,
            },
            cancel,
            |_| Err(StoreError::Corrupt.into()),
            || Ok(()),
        )?;
        if scheduled.is_none() && for_a_person(ctx.origin_wire(), &raw) {
            // Nobody proved whose cards these are.
            let mut result = preflight.result;
            for item in &mut result.items {
                if item.reason != MemoryPromotionReason::Disabled {
                    unproved(item);
                }
            }
            return Ok(result);
        }
        let path = self
            .reader
            .context
            .host()
            .workspace_dir(&ctx.agent_id)?
            .ok_or_else(|| error(MemoryOpErrorCode::InvalidInput))?;
        let workspace = TrustedDirectory::open(&path)?;
        let base = TrustedDirectory::open(&self.reader.base)?;
        let _gate = self.reader.context.mutation()?;
        let extra = || {
            cancel.check()?;
            selection_check()?;
            self.reader.context.assert_open()?;
            workspace.assert_unchanged()?;
            base.assert_unchanged()?;
            if RequestContext::build(principal, agent, self.reader.context.host())? != *ctx
                || self
                    .reader
                    .context
                    .host()
                    .workspace_dir(&ctx.agent_id)?
                    .as_deref()
                    != Some(workspace.path())
                || serde_json::to_value(self.reader.context.host().config())
                    .map_err(|_| StoreError::Corrupt)?
                    != raw
            {
                return Err(StoreError::InvalidInput.into());
            }
            Ok(())
        };
        self.journal.with_operation_writer(
            principal,
            agent,
            ctx,
            cancel,
            &extra,
            |dir, _, _, check| {
                CaptureJournal::guard_non_merge_pending(dir, cancel)?;
                check()?;
                if config["schicht15"]["enabled"] == false {
                    return Ok(preflight.result);
                }
                let adaptive = workspace.create_child(".adaptive-learning")?;
                let Some(update_lock) = Lock::try_acquire(
                    &adaptive.path().join("knowledge-update.lock"),
                    Duration::from_secs(300),
                    None,
                )?
                else {
                    return Ok(preflight.result);
                };
                let pending_lock = Lock::try_acquire(
                    &adaptive.path().join("knowledge-pending.lock"),
                    Duration::from_secs(60),
                    None,
                )?
                .ok_or(StoreError::Busy)?;
                let guarded = || {
                    check()?;
                    adaptive.assert_unchanged()?;
                    if !update_lock.is_owned() || !pending_lock.is_owned() {
                        return Err(StoreError::Busy.into());
                    }
                    Ok(())
                };
                guarded()?;
                let queue_before = named(
                    scheduled,
                    UNREAD_QUEUE,
                    io::read(&adaptive, "knowledge-pending.json", 2 * 1024 * 1024, cancel),
                )?;
                if expected_queue.is_some_and(|expected| expected != queue_before.as_deref()) {
                    return Err(StoreError::Unavailable.into());
                }
                let queue_text = queue_before
                    .as_deref()
                    .map(std::str::from_utf8)
                    .transpose()
                    .map_err(|_| StoreError::Corrupt.into());
                let queue_text = named(scheduled, UNREAD_QUEUE, queue_text)?;
                let pending = named(
                    scheduled,
                    UNREAD_QUEUE,
                    knowledge_queue_for_promotion(queue_text, cancel),
                )?;
                let private_key = scheduled
                    .map(|_| {
                        crate::recall::knowledge::private_key(ctx).ok_or(StoreError::InvalidInput)
                    })
                    .transpose()?;
                let (memory, document) = if let Some(key) = private_key.as_deref() {
                    let root = base
                        .create_child(crate::recall::knowledge::PRIVATE_ROOT)?
                        .create_child(key)?;
                    (root, "KNOWLEDGE.md")
                } else {
                    (workspace.create_child("memory")?, "KNOWLEDGE.md")
                };
                let before = named(
                    scheduled,
                    UNREAD_FILE,
                    io::read(&memory, document, io::MAX_BYTES, cancel),
                )?;
                let text = before
                    .as_deref()
                    .map(std::str::from_utf8)
                    .transpose()
                    .map_err(|_| StoreError::Corrupt.into());
                let text = named(scheduled, UNREAD_FILE, text)?;
                let sources = named(scheduled, UNREAD_SOURCES, self.sources(ctx))?;
                let source_bindings = named(scheduled, UNREAD_SOURCES, bindings(&sources))?;
                let mut snapshots = Vec::new();
                let limit = config["schicht15"]["maxPromotionsPerRun"]
                    .as_f64()
                    .filter(|&limit| limit > 0.)
                    .map(|limit| limit as usize);
                let mut budget = private_key
                    .as_deref()
                    .zip(limit)
                    .map(|(key, limit)| {
                        budget::Budget::open(&workspace, &adaptive, limit, now, cancel)
                            .map(|budget| (key, budget))
                    })
                    .transpose()?;
                let mut planned = promotion_plan::plan_with_budget(
                    &PromotionInput {
                        context: &subject,
                        config: &config,
                        ids: Some(ids),
                        pending: &pending,
                        content: text,
                        now,
                        lock_busy: false,
                    },
                    cancel,
                    |id| {
                        let snapshot = self.snapshot(&sources, id, ctx);
                        let snapshot = named(scheduled, UNREAD_SOURCES, snapshot)?;
                        let row = snapshot
                            .raw
                            .as_ref()
                            .filter(|(_, record)| {
                                snapshot.visible
                                    && (scheduled.is_none() || exact_private(&record.row, ctx))
                            })
                            .map(|(_, r)| r.row.clone());
                        snapshots.push(snapshot);
                        Ok(row)
                    },
                    &guarded,
                    &mut |digest| {
                        budget
                            .as_mut()
                            .is_none_or(|(key, budget)| budget.allow(key, digest))
                    },
                )?;
                if scheduled.is_some() {
                    for (item, snapshot) in planned.result.items.iter_mut().zip(&snapshots) {
                        let theirs = |record: &Record| exact_private(&record.row, ctx);
                        if snapshot.visible
                            && !snapshot.raw.as_ref().is_some_and(|(_, r)| theirs(r))
                        {
                            unproved(item);
                        }
                    }
                }
                if let Some(queue) = &planned.queue {
                    check_promotion_cleanup(queue_text, queue, ctx.agent_id.as_str(), ids, cancel)?;
                    // A not-found result hides ACL denials as well as absent sources. Neither
                    // proves authority to delete a derived pending entry owned by someone else.
                    let authorized: Vec<_> = snapshots
                        .iter()
                        .filter(|snapshot| {
                            snapshot.visible
                                && snapshot.raw.as_ref().is_some_and(|(_, record)| {
                                    publishable(&record.row, ctx, scheduled.is_some())
                                })
                        })
                        .map(|snapshot| snapshot.id.clone())
                        .collect();
                    planned.queue = restrict_promotion_cleanup(
                        queue_text,
                        queue,
                        ctx.agent_id.as_str(),
                        &authorized,
                        now,
                        cancel,
                    )?;
                }
                let outcomes =
                    serde_json::to_value(&planned.result).map_err(|_| StoreError::Corrupt)?;
                let promoted = outcomes["items"]
                    .as_array()
                    .ok_or(StoreError::Corrupt)?
                    .iter()
                    .filter(|item| item["outcome"] == "promoted")
                    .filter_map(|item| item["id"].as_str())
                    .collect::<std::collections::HashSet<_>>();
                let current = || {
                    guarded()?;
                    memory.assert_unchanged()?;
                    let sources = self.sources(ctx)?;
                    if bindings(&sources)? != source_bindings {
                        return Err(StoreError::UntrustedPath.into());
                    }
                    for old in &snapshots {
                        let new = self.snapshot(&sources, &old.id, ctx)?;
                        if promoted.contains(old.id.as_str())
                            && new.raw.as_ref().is_none_or(|(_, r)| {
                                !crate::recall::lifecycle::is_recall_entry_live(
                                    &r.row,
                                    self.reader.context.host().now_ms(),
                                    None,
                                )
                            })
                        {
                            return Err(StoreError::Unavailable.into());
                        }
                        if !old.same(&new)? {
                            return Err(StoreError::Corrupt.into());
                        }
                    }
                    Ok(())
                };
                current()?;
                if let Some(markdown) = planned.markdown.as_ref() {
                    if scheduled.is_some()
                        && markdown.len() > crate::recall::knowledge::PRIVATE_MAX_BYTES
                    {
                        crate::rpc::diagnostics::degraded("knowledge", "file-full");
                        return Err(EngineError::NotAvailable {
                            reason: FILE_FULL.into(),
                        });
                    }
                    self.observe("promotion-before-document")?;
                    if let Some((_, budget)) = budget {
                        current()?;
                        budget.reserve(cancel)?;
                    }
                    io::replace(
                        &memory,
                        document,
                        before.as_deref(),
                        markdown.as_bytes(),
                        cancel,
                        &current,
                    )?;
                    self.observe("promotion-document-committed")?;
                    current()?;
                    if io::read(&memory, document, io::MAX_BYTES, cancel)?.as_deref()
                        != Some(markdown.as_bytes())
                    {
                        return Err(StoreError::Corrupt.into());
                    }
                }
                if let Some(queue) = planned.queue.as_ref() {
                    self.observe("promotion-before-queue")?;
                    current()?;
                    // A removed/edited marker is never an acknowledgement authorizing queue cleanup.
                    let expected = planned
                        .markdown
                        .as_ref()
                        .map(String::as_bytes)
                        .or(before.as_deref());
                    if io::read(&memory, document, io::MAX_BYTES, cancel)?.as_deref() != expected {
                        return Err(StoreError::Corrupt.into());
                    }
                    io::replace(
                        &adaptive,
                        "knowledge-pending.json",
                        queue_before.as_deref(),
                        queue.as_bytes(),
                        cancel,
                        &current,
                    )?;
                    self.observe("promotion-queue-committed")?;
                    if io::read(&adaptive, "knowledge-pending.json", 2 * 1024 * 1024, cancel)?
                        .as_deref()
                        != Some(queue.as_bytes())
                        || io::read(&memory, document, io::MAX_BYTES, cancel)?.as_deref()
                            != expected
                    {
                        return Err(StoreError::Corrupt.into());
                    }
                }
                current()?;
                Ok(planned.result)
            },
        )
    }
    fn sources(&self, ctx: &RequestContext) -> Result<Vec<ReadSource>, EngineError> {
        let sources = self
            .reader
            .stores
            .sources(ctx)?
            .into_iter()
            .filter(|s| s.kind == SourceKind::Private)
            .collect::<Vec<_>>();
        if sources.is_empty() || sources.len() > 64 || sources.iter().any(|s| s.optional) {
            return Err(StoreError::Unavailable.into());
        }
        // R-RS2-0a: every lease is looked at before its first read, also a later
        // one of the same run and a read-only route.
        self.reader.context.admit_sources(&sources)?;
        Ok(sources)
    }
    fn snapshot(
        &self,
        sources: &[ReadSource],
        id: &str,
        ctx: &RequestContext,
    ) -> Result<Snapshot, EngineError> {
        for (index, source) in sources.iter().enumerate() {
            if let Some(record) = source.store.get_record(id)? {
                if record.row.id != id
                    || record.sharing.is_some() && record.row.scope == "agent-private"
                {
                    return Err(StoreError::Corrupt.into());
                }
                let visible = self.reader.source_visible(&record, ctx)?;
                return Ok(Snapshot {
                    id: id.to_owned(),
                    raw: Some((index, record.into())),
                    visible,
                });
            }
        }
        Ok(Snapshot {
            id: id.to_owned(),
            raw: None,
            visible: false,
        })
    }
}

/// Whether a promotion asked for by `origin` goes to the file of a person instead of the workspace.
///
/// The one in the workspace can be opened with the file tools in every chat, past the check of recall. Of
/// the switches of the origin check the one of recall counts: recall is what reads the promoted copy.
pub(crate) fn for_a_person(origin: &str, config: &serde_json::Value) -> bool {
    origin == "system" && crate::recall::origin::recall_is_active(config)
}

/// Leave a card out of which it is not proved that it is the person's, and say so.
fn unproved(item: &mut MemoryPromotionResultItemsItem) {
    item.outcome = MemoryPromotionResultItemsItemOutcome::Skipped;
    item.reason = MemoryPromotionReason::ScopeNotPublishable;
    crate::rpc::diagnostics::degraded("knowledge", "card-without-proved-person");
}

fn check_authority(
    ctx: &RequestContext,
    scheduled: Option<&JobAuthority>,
) -> Result<(), EngineError> {
    if let Some(authority) = scheduled {
        if !matches!(
            authority.job(),
            crate::contract::JobName::KnowledgeUpdate | crate::contract::JobName::ConsolidateDaily
        ) || authority.request() != ctx
        {
            return Err(crate::jobs::authority::unbound());
        }
    } else if ctx.background() || !matches!(ctx.origin_wire(), "user" | "system") {
        return Err(error(MemoryOpErrorCode::Denied));
    }
    Ok(())
}

fn publishable(row: &crate::contract::MemoryRow, ctx: &RequestContext, scheduled: bool) -> bool {
    if scheduled {
        return exact_private(row, ctx);
    }
    (row.scope.is_empty() || row.scope == "agent-private")
        && (row.agent_id.is_empty() || row.agent_id == ctx.agent_id.as_str())
}

fn exact_private(row: &crate::contract::MemoryRow, ctx: &RequestContext) -> bool {
    row.scope == "agent-private"
        && row.agent_id == ctx.agent_id.as_str()
        && row.stored_by == ctx.agent_id.as_str()
        && row.owner_user_id == ctx.owner_user_id
        && row.workspace_key == ctx.workspace_key
        && row.workspace_id == ctx.workspace_key
}

type Binding = (PathBuf, (u64, u64));
fn bindings(sources: &[ReadSource]) -> Result<Vec<Binding>, EngineError> {
    sources
        .iter()
        .map(|s| s.store.physical_binding().map_err(Into::into))
        .collect()
}
struct Snapshot {
    id: String,
    raw: Option<(usize, Record)>,
    visible: bool,
}
impl Snapshot {
    fn same(&self, other: &Self) -> Result<bool, EngineError> {
        if self.visible != other.visible {
            return Ok(false);
        }
        match (&self.raw, &other.raw) {
            (None, None) => Ok(true),
            (Some((i, a)), Some((j, b))) => Ok(i == j
                && a.same(&MemoryRecord {
                    row: b.row.clone(),
                    sharing: b.sharing.clone(),
                })?),
            _ => Ok(false),
        }
    }
}
