//! The queue nominates IDs. Actual sources and the entry point grant publication authority.
use super::*;
use std::collections::HashSet;

/// So many cards of the queue go into the file at once. All of them are read again before and after every
/// step, so a long queue as a whole would take longer than a job may. A test has a shorter queue.
const AT_ONCE: usize = if cfg!(test) { 4 } else { 20 };

/// How many cards of this agent wait to be promoted. The queue does not say whose they are, nor what
/// they wait for.
pub(crate) fn waiting(
    host: &dyn crate::contract::HostServices,
    agent: &crate::contract::AgentId,
    cancel: &Cancel,
) -> Result<usize, EngineError> {
    let Some(workspace) = host.workspace_dir(agent)? else {
        return Ok(0);
    };
    let adaptive = match TrustedDirectory::open(&workspace)?.open_child(".adaptive-learning") {
        Ok(adaptive) => adaptive,
        Err(StoreError::Io {
            kind: std::io::ErrorKind::NotFound,
        }) => return Ok(0),
        Err(error) => return Err(error.into()),
    };
    let queue = io::read(&adaptive, "knowledge-pending.json", 2 * 1024 * 1024, cancel)?;
    let Some(queue) = queue else {
        return Ok(0);
    };
    let queue: serde_json::Value =
        serde_json::from_slice(&queue).map_err(|_| StoreError::Corrupt)?;
    let entries = queue["pending"].as_array().into_iter().flatten();
    Ok(entries
        .filter(|entry| entry["sourceAgent"] == agent.as_str())
        .count())
}

impl NativePromotion {
    /// Select visible private pending sources for an authenticated foreground host caller.
    /// This additive native operation does not change MemoryPromoteRequest, which requires IDs.
    pub fn run_pending(
        &self,
        principal: &Principal,
        agent: &AgentContext,
        cancel: &Cancel,
    ) -> Result<MemoryPromotionResult, EngineError> {
        self.pending(principal, agent, cancel, None)
    }

    /// Publish the next few cards of the queue. `tried` holds those that were looked at before, and gets
    /// these too. Once the result names no card, none is left.
    pub(crate) fn run_for_job(
        &self,
        authority: &JobAuthority,
        tried: &mut HashSet<String>,
        cancel: &Cancel,
    ) -> Result<MemoryPromotionResult, EngineError> {
        let (principal, agent) = authority.caller();
        self.pending(principal, agent, cancel, Some((authority, tried)))
    }

    fn pending(
        &self,
        principal: &Principal,
        agent: &AgentContext,
        cancel: &Cancel,
        scheduled: Option<(&JobAuthority, &mut HashSet<String>)>,
    ) -> Result<MemoryPromotionResult, EngineError> {
        cancel.check()?;
        let (scheduled, mut tried) = scheduled.unzip();
        let operation = self.reader.context.enter(principal, agent)?;
        let ctx = &operation.context;
        check_authority(ctx, scheduled)?;
        let raw = serde_json::to_value(self.reader.context.host().config())
            .map_err(|_| StoreError::Corrupt)?;
        let config = crate::config::effective_config(&raw).map_err(|_| StoreError::InvalidInput)?;
        let path = self
            .reader
            .context
            .host()
            .workspace_dir(&ctx.agent_id)?
            .ok_or_else(|| error(MemoryOpErrorCode::InvalidInput))?;
        let workspace = TrustedDirectory::open(&path)?;
        let adaptive = match workspace.open_child(".adaptive-learning") {
            Ok(dir) => Some(dir),
            Err(StoreError::Io {
                kind: std::io::ErrorKind::NotFound,
            }) => None,
            Err(e) => return Err(e.into()),
        };
        let before = adaptive
            .as_ref()
            .map(|dir| io::read(dir, "knowledge-pending.json", 2 * 1024 * 1024, cancel))
            .transpose();
        let before = named(scheduled, UNREAD_QUEUE, before)?.flatten();
        let text = before
            .as_deref()
            .map(std::str::from_utf8)
            .transpose()
            .map_err(|_| StoreError::Corrupt.into());
        let text = named(scheduled, UNREAD_QUEUE, text)?;
        let pending = named(
            scheduled,
            UNREAD_QUEUE,
            knowledge_queue_for_promotion(text, cancel),
        )?;
        let subject = AclSubject::from_context(ctx);
        // Reuse the frozen normalization, dedupe, order and validation before touching a source.
        let candidates = promotion_plan::plan(
            &PromotionInput {
                context: &subject,
                config: &config,
                ids: None,
                pending: &pending,
                content: None,
                now: self.reader.context.host().now_ms(),
                lock_busy: true,
            },
            cancel,
            |_| Err(StoreError::Corrupt.into()),
            || Ok(()),
        )?;
        let sources = if candidates.result.items.is_empty() {
            Vec::new()
        } else {
            named(scheduled, UNREAD_SOURCES, self.sources(ctx))?
        };
        let source_bindings = named(scheduled, UNREAD_SOURCES, bindings(&sources))?;
        let mut selected = Vec::new();
        let mut bytes = 0usize;
        for item in candidates.result.items {
            cancel.check()?;
            if let Some(tried) = &mut tried {
                if selected.len() == AT_ONCE {
                    break;
                }
                if !tried.insert(item.id.clone()) {
                    continue;
                }
            }
            let snapshot = self.snapshot(&sources, &item.id, ctx);
            let snapshot = named(scheduled, UNREAD_SOURCES, snapshot)?;
            if snapshot.visible
                && snapshot
                    .raw
                    .as_ref()
                    .is_some_and(|(_, record)| publishable(&record.row, ctx, scheduled.is_some()))
            {
                let row = &snapshot.raw.as_ref().ok_or(StoreError::Corrupt)?.1.row;
                bytes = bytes
                    .checked_add(
                        serde_json::to_vec(row)
                            .map_err(|_| StoreError::Corrupt)?
                            .len(),
                    )
                    .ok_or(StoreError::Unavailable)?;
                if bytes > io::MAX_BYTES {
                    return Err(StoreError::Unavailable.into());
                }
                selected.push(snapshot);
            }
        }
        let check = || {
            cancel.check()?;
            self.reader.context.assert_open()?;
            workspace.assert_unchanged()?;
            if let Some(dir) = &adaptive {
                dir.assert_unchanged()?;
            }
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
                return Err(StoreError::Unavailable.into());
            }
            if !selected.is_empty() {
                let current = self.sources(ctx)?;
                if bindings(&current)? != source_bindings {
                    return Err(StoreError::UntrustedPath.into());
                }
                for snapshot in &selected {
                    cancel.check()?;
                    if !snapshot.same(&self.snapshot(&current, &snapshot.id, ctx)?)? {
                        return Err(StoreError::Unavailable.into());
                    }
                }
            }
            Ok(())
        };
        self.observe("promotion-pending-selected")?;
        check()?;
        if selected.is_empty() {
            return serde_json::from_value(serde_json::json!({"agentId":ctx.agent_id,"items":[]}))
                .map_err(|_| StoreError::Corrupt.into());
        }
        let ids = selected
            .iter()
            .map(|snapshot| snapshot.id.clone())
            .collect::<Vec<_>>();
        self.run_checked(
            &ids,
            (principal, agent),
            cancel,
            &check,
            Some(before.as_deref()),
            scheduled,
        )
    }
}
