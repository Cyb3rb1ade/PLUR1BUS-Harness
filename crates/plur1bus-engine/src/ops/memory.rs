//! ACL-filtered list and show over required private and optional shared sources.
use super::context::{error, OperationContext};
use super::ledgers::Provenance;
use super::message_cards::{count, message_of};
use super::workspace_switch::refuse_switched_off;
use crate::{
    context::RequestContext,
    contract::{
        AgentContext, Cancel, EngineError, MemoryCard, MemoryListQuery, MemoryListResult,
        MemoryOpErrorCode, MemoryRow, Principal, StoreError,
    },
    embedding::{EmbedKind, EmbeddingProvider},
    recall::{
        acl,
        lifecycle::is_recall_entry_live,
        origin::{self, OriginFilter, Ranked, Surface},
    },
    store::{shared_row::MemoryRecord, tombstone::TombstoneRegistry, Store},
};
use serde_json::{json, Value};
use std::{collections::HashSet, path::PathBuf, sync::Arc};

/// Stable physical-source preference, matching the Node access-pool merge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SourceKind {
    /// The requesting agent's own namespace(s).
    Private,
    /// Proved workspace scope.
    Workspace,
    /// Proved user scope, shared only by that user's agents.
    User,
}
/// One already leased physical source. A source does not confer row-level access.
pub struct ReadSource {
    /// Store lease retained for the complete operation.
    pub store: Arc<Store>,
    /// Source preference for canonical-origin deduplication.
    pub kind: SourceKind,
    /// Optional shared-source failure is isolated; required private failure aborts.
    pub optional: bool,
}
/// Host composition supplies only pools reachable through the authenticated request.
pub trait ReadStores: Send + Sync {
    /// Lease sources in stable namespace order, after request validation.
    fn sources(&self, context: &RequestContext) -> Result<Vec<ReadSource>, StoreError>;
}
/// Foreground read implementation; no engine or RPC capability is advertised here.
pub struct MemoryReader {
    pub(super) context: Arc<OperationContext>,
    pub(super) stores: Arc<dyn ReadStores>,
    embedder: Arc<dyn EmbeddingProvider>,
    pub(super) base: PathBuf,
}
impl MemoryReader {
    pub(super) fn embedding_provider(&self) -> &dyn EmbeddingProvider {
        self.embedder.as_ref()
    }
    pub(super) fn embedding_identity(&self) -> &crate::embedding::VectorSpaceIdentity {
        self.embedder.identity()
    }

    /// Compose the host lifecycle, physical routes, provider and registry root.
    pub fn new(
        context: Arc<OperationContext>,
        stores: Arc<dyn ReadStores>,
        embedder: Arc<dyn EmbeddingProvider>,
        base: PathBuf,
    ) -> Self {
        Self {
            context,
            stores,
            embedder,
            base,
        }
    }
    /// List visible cards using the host clock.
    pub fn list(
        &self,
        query: &MemoryListQuery,
        principal: &Principal,
        agent: &AgentContext,
    ) -> Result<MemoryListResult, EngineError> {
        self.list_at(query, principal, agent, self.context.host().now_ms())
    }
    /// List at one captured operation time, preserving Node's per-source acquisition bound.
    pub fn list_at(
        &self,
        query: &MemoryListQuery,
        principal: &Principal,
        agent: &AgentContext,
        now: i64,
    ) -> Result<MemoryListResult, EngineError> {
        let operation = self.context.enter_reading(principal, agent)?;
        let ctx = &operation.context;
        refuse_switched_off(&self.base, ctx)?;
        let since = query.since.as_ref().and_then(serde_json::Number::as_f64);
        let until = query.until.as_ref().and_then(serde_json::Number::as_f64);
        if query.topic.is_some() == since.is_some()
            || query.topic.as_ref().is_some_and(|t| {
                crate::text::js::js_trim(t).is_empty() || t.encode_utf16().count() > 2000
            })
            || (query.topic.is_some() && until.is_some())
            || since.zip(until).is_some_and(|(s, u)| u < s)
        {
            return Err(error(MemoryOpErrorCode::InvalidInput));
        }
        let limit = query
            .limit
            .as_ref()
            .and_then(serde_json::Number::as_f64)
            .unwrap_or(20.)
            .floor()
            .clamp(1., 100.) as usize;
        if let Some(card) = query.topic.as_deref().and_then(message_of) {
            return self.list_message(card, limit, ctx, now);
        }
        let vector = query
            .topic
            .as_ref()
            .map(|topic| {
                let mut vectors = self
                    .embedder
                    .embed(
                        std::slice::from_ref(topic),
                        EmbedKind::Query,
                        &Cancel::never(),
                    )
                    .map_err(|_| error(MemoryOpErrorCode::Storage))?;
                if vectors.len() != 1 {
                    return Err(error(MemoryOpErrorCode::Storage));
                }
                Ok(vectors.remove(0))
            })
            .transpose()?;
        let mut sources = self
            .stores
            .sources(ctx)
            .map_err(|_| error(MemoryOpErrorCode::Storage))?;
        // R-Ü9-5d: exactly the sources read below, looked at before the first read.
        self.context.admit_sources(&sources)?;
        sources.sort_by_key(|source| source.kind);
        let filter = self.origin_filter(ctx, Surface::List)?;
        filter.attach(Some(tables(&sources)));
        let mut candidates = Vec::new();
        let mut seen = HashSet::new();
        for source in sources {
            if !reachable(source.kind, ctx) {
                continue;
            }
            // F4: a hidden prefix must not make pagination claim exhaustion.
            // Increase acquisition until enough authorized candidates survive or
            // this source is exhausted. The ACL itself stays in visible().
            let mut acquisition = limit + 1;
            let rows = loop {
                let rows = source.store.memory_records(
                    vector.as_deref(),
                    since.map(|s| (s, until.unwrap_or(now as f64))),
                    acquisition,
                    now,
                );
                let rows = match rows {
                    Ok(rows) => rows,
                    Err(_) if source.optional => break Vec::new(),
                    Err(_) => return Err(error(MemoryOpErrorCode::Storage)),
                };
                let exhausted = rows.len() < acquisition;
                let mut allowed = Vec::new();
                for (row, score) in rows {
                    if self.visible(&row, ctx, now)? {
                        allowed.push((row, score));
                    }
                }
                // RS2-3: the same check as recall, after the ACL.
                let verdicts = filter
                    .judge(
                        &source.store,
                        &allowed.iter().map(|(row, _)| &row.row).collect::<Vec<_>>(),
                    )
                    .map_err(|_| error(MemoryOpErrorCode::Storage))?;
                let mut visible = Vec::new();
                let mut origins = seen.clone();
                for ((row, score), verdict) in allowed.into_iter().zip(verdicts) {
                    if row.origin().is_none_or(|origin| origins.insert(origin)) {
                        visible.push(Ranked {
                            item: row,
                            score,
                            verdict,
                        });
                    }
                }
                // Cards of other chats are dropped, or ranked down and capped, so they do not fill a page.
                let own = visible
                    .iter()
                    .filter(|card| !card.verdict.foreign())
                    .count();
                if exhausted || own > limit {
                    let mut places = origin::places(&visible);
                    places.truncate(limit + 1);
                    let mut at = 0;
                    visible.retain(|_| {
                        at += 1;
                        places.contains(&(at - 1))
                    });
                    break visible;
                }
                acquisition = acquisition
                    .checked_mul(2)
                    .ok_or_else(|| error(MemoryOpErrorCode::Storage))?;
            };
            for card in rows {
                if let Some(key) = card.item.origin() {
                    if !seen.insert(key) {
                        continue;
                    }
                }
                candidates.push(card);
            }
        }
        candidates.sort_by(|a, b| {
            if vector.is_some() {
                b.score
                    .unwrap_or(f64::NEG_INFINITY)
                    .total_cmp(&a.score.unwrap_or(f64::NEG_INFINITY))
            } else {
                let created =
                    |card: &Ranked<MemoryRecord>| card.item.row.created_at.as_f64().unwrap_or(0.);
                created(b).total_cmp(&created(a))
            }
        });
        let candidates = filter.settle(candidates);
        // Cards that are held back must not be missing from the list of an operator without a word
        // (RS2-7f). The Core refuses to export a truncated list and hands on that one is.
        let incomplete = operator_list(ctx).filter(|_| filter.withholds());
        if let Some(reason) = incomplete {
            crate::rpc::diagnostics::degraded("memory", reason);
        }
        let truncated = candidates.len() > limit || incomplete.is_some();
        let provenance = Provenance::load(&self.base, ctx.agent_id.as_str());
        let items = candidates
            .into_iter()
            .take(limit)
            .map(|card| record_card(&card.item, card.score, &provenance))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(MemoryListResult {
            agent_id: ctx.agent_id.clone(),
            items,
            truncated,
            withheld: count(filter.held_back()),
        })
    }
    /// Look up a visible card using the host clock.
    pub fn show(
        &self,
        id: &str,
        principal: &Principal,
        agent: &AgentContext,
    ) -> Result<MemoryCard, EngineError> {
        self.show_at(id, principal, agent, self.context.host().now_ms())
    }
    /// Look up at a captured operation time. Hidden, deleted and missing all return not-found.
    pub fn show_at(
        &self,
        id: &str,
        principal: &Principal,
        agent: &AgentContext,
        now: i64,
    ) -> Result<MemoryCard, EngineError> {
        let operation = self.context.enter_reading(principal, agent)?;
        refuse_switched_off(&self.base, &operation.context)?;
        if !valid_id(id) {
            return Err(error(MemoryOpErrorCode::InvalidInput));
        }
        let sources = self
            .stores
            .sources(&operation.context)
            .map_err(|_| error(MemoryOpErrorCode::Storage))?;
        // R-Ü9-5d: exactly the sources searched below, looked at before the first read.
        self.context.admit_sources(&sources)?;
        let filter = self.origin_filter(&operation.context, Surface::Show)?;
        let row = self.find_visible_in(sources, id, &operation.context, now, Some(&filter));
        filter.settle_judged();
        let row = row?;
        record_card(
            &row,
            None,
            &Provenance::load(&self.base, operation.context.agent_id.as_str()),
        )
    }
    pub(super) fn find_visible(
        &self,
        id: &str,
        ctx: &RequestContext,
        now: i64,
    ) -> Result<MemoryRow, EngineError> {
        self.find_visible_record(id, ctx, now)
            .map(|record| record.row)
    }
    pub(super) fn find_visible_record(
        &self,
        id: &str,
        ctx: &RequestContext,
        now: i64,
    ) -> Result<MemoryRecord, EngineError> {
        self.find_readable_record(id, ctx, now, None)
    }
    /// [`Self::find_visible_record`] for an entry that tells the caller about the card.
    pub(super) fn find_readable_record(
        &self,
        id: &str,
        ctx: &RequestContext,
        now: i64,
        origin: Option<&OriginFilter>,
    ) -> Result<MemoryRecord, EngineError> {
        let sources = self
            .stores
            .sources(ctx)
            .map_err(|_| error(MemoryOpErrorCode::Storage))?;
        self.find_visible_in(sources, id, ctx, now, origin)
    }
    /// The origin and confidentiality check of one request, with the configuration as it is now.
    ///
    /// Listing, showing and counting for the system see every card its agent may read (RS2-7g). It asks
    /// from no chat, and what it asks for goes into none: dreams choose cards by ID, an import looks for
    /// what is there already. Only the Core sets `system`, a client cannot name it. A test over the
    /// sources of the Core fails when another place there starts to. All other entries keep their rules.
    pub(super) fn origin_filter(
        &self,
        ctx: &RequestContext,
        surface: Surface,
    ) -> Result<OriginFilter, EngineError> {
        let config = serde_json::to_value(self.context.host().config())
            .map_err(|_| error(MemoryOpErrorCode::Storage))?;
        let filter = OriginFilter::new(ctx, surface, &config, &self.base);
        Ok(if ctx.origin_wire() == "system" {
            filter.counting()
        } else {
            filter
        })
    }
    /// Name the tables of this request to a check that is asked before any of them is searched.
    pub(super) fn name_tables(&self, filter: &OriginFilter, ctx: &RequestContext) {
        filter.attach(
            self.stores
                .sources(ctx)
                .ok()
                .map(|sources| tables(&sources)),
        );
    }
    /// The newest-preference lookup over already leased sources. `origin` is the check of an entry that
    /// answers with the card; a card it holds back is not found, like one the ACL refuses.
    fn find_visible_in(
        &self,
        mut sources: Vec<ReadSource>,
        id: &str,
        ctx: &RequestContext,
        now: i64,
        origin: Option<&OriginFilter>,
    ) -> Result<MemoryRecord, EngineError> {
        sources.sort_by_key(|source| source.kind);
        if let Some(filter) = origin {
            filter.attach(Some(tables(&sources)));
        }
        for source in sources {
            if !reachable(source.kind, ctx) {
                continue;
            }
            match source.store.get_record(id) {
                Ok(Some(row)) if self.visible(&row, ctx, now)? => {
                    let read = origin.map_or(Ok(true), |filter| {
                        filter
                            .keeps(&source.store, &row.row)
                            .map_err(|_| error(MemoryOpErrorCode::Storage))
                    })?;
                    if read {
                        return Ok(row);
                    }
                }
                Ok(_) => {}
                Err(_) if source.optional => {}
                Err(_) => return Err(error(MemoryOpErrorCode::Storage)),
            }
        }
        Err(error(MemoryOpErrorCode::NotFound))
    }
    /// Shared mutation lookup can require a definite absence instead of swallowing optional I/O. `origin`
    /// is the check of an entry whose answer tells the caller about the card, with its tables named.
    pub(super) fn find_shared_record(
        &self,
        id: &str,
        ctx: &RequestContext,
        now: i64,
        strict: bool,
        origin: Option<&OriginFilter>,
    ) -> Result<Option<MemoryRecord>, EngineError> {
        let mut sources = self
            .stores
            .sources(ctx)
            .map_err(|_| error(MemoryOpErrorCode::Storage))?;
        sources.sort_by_key(|source| source.kind);
        for source in sources {
            if source.kind == SourceKind::Private || !reachable(source.kind, ctx) {
                continue;
            }
            match source.store.get_record(id) {
                Ok(Some(row)) if self.visible(&row, ctx, now)? => {
                    let read = origin.map_or(Ok(true), |filter| {
                        match filter.keeps(&source.store, &row.row) {
                            // `show` says so too: "not found" would tell that the card is gone.
                            Err(_) if filter.surface() == Surface::Change => {
                                Err(error(MemoryOpErrorCode::Storage))
                            }
                            // A card that cannot be judged is as good as held back.
                            read => Ok(read.unwrap_or(false)),
                        }
                    })?;
                    if read {
                        return Ok(Some(row));
                    }
                }
                Ok(_) => {
                    if let Some(filter) =
                        origin.filter(|filter| filter.surface() == Surface::Change)
                    {
                        filter.ask_in_vain(&source.store, id);
                    }
                }
                Err(_) if !strict => {}
                Err(_) => return Err(error(MemoryOpErrorCode::Storage)),
            }
        }
        Ok(None)
    }
    pub(super) fn visible(
        &self,
        record: &MemoryRecord,
        context: &RequestContext,
        now: i64,
    ) -> Result<bool, EngineError> {
        let row = &record.row;
        if !is_recall_entry_live(row, now, None) {
            return Ok(false);
        }
        self.source_visible(record, context)
    }
    /// Ownership and deletion checks shared with authorized historical version reads.
    pub(super) fn source_visible(
        &self,
        record: &MemoryRecord,
        context: &RequestContext,
    ) -> Result<bool, EngineError> {
        let row = &record.row;
        if acl::allowed(row, context).is_err() {
            return Ok(false);
        }
        let owner = if row.agent_id.is_empty() {
            &row.stored_by
        } else {
            &row.agent_id
        };
        let registry = TombstoneRegistry::new(&self.base, owner)
            .map_err(|_| error(MemoryOpErrorCode::Storage))?;
        if registry
            .hides(&row.id)
            .map_err(|_| error(MemoryOpErrorCode::Storage))?
        {
            return Ok(false);
        }
        if let Some((source_agent, source_id)) = record
            .origin()
            .filter(|(agent, id)| agent != owner || id != &row.id)
        {
            let registry = TombstoneRegistry::new(&self.base, &source_agent)
                .map_err(|_| error(MemoryOpErrorCode::Storage))?;
            if registry
                .hides(&source_id)
                .map_err(|_| error(MemoryOpErrorCode::Storage))?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }
}
/// What to report when cards are held back from a list the Core asks for as an operator and not as a
/// chat: the export of an agent and the reading of another person's cards by break-glass. These are names
/// a client could use as well, so they grant nothing: the answer is the same and only says that it is not
/// all.
fn operator_list(ctx: &RequestContext) -> Option<&'static str> {
    match (ctx.channel(), ctx.account_id()) {
        ("cli", "admin-export") => Some("export-incomplete"),
        ("cli", "breakglass") => Some("break-glass-incomplete"),
        _ => None,
    }
}
/// The private and shared tables, in which one card may lie more than once.
pub(super) fn tables(sources: &[ReadSource]) -> Vec<Arc<Store>> {
    sources.iter().map(|source| source.store.clone()).collect()
}
pub(super) fn reachable(kind: SourceKind, ctx: &RequestContext) -> bool {
    match kind {
        SourceKind::Private => true,
        SourceKind::Workspace => !ctx.workspace_key.is_empty(),
        SourceKind::User => !ctx.owner_user_id.is_empty(),
    }
}
pub(super) fn valid_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}
fn card(
    row: &MemoryRow,
    score: Option<f64>,
    provenance: &Provenance,
) -> Result<MemoryCard, EngineError> {
    let null_if_empty = |text: &str| {
        if text.is_empty() {
            Value::Null
        } else {
            json!(text)
        }
    };
    let mut value = json!({"id": row.id, "scope": row.scope, "text": row.text, "summary": if row.summary.is_empty() { &row.text } else { &row.summary }, "createdAt": row.created_at, "origin": null_if_empty(&row.origin), "epistemicStatus": null_if_empty(&row.epistemic_status)});
    if let Some(score) = score {
        value["score"] = json!(score);
    }
    provenance.apply(&mut value);
    serde_json::from_value(value).map_err(|_| error(MemoryOpErrorCode::Storage))
}

pub(super) fn record_card(
    record: &MemoryRecord,
    score: Option<f64>,
    provenance: &Provenance,
) -> Result<MemoryCard, EngineError> {
    let mut card = card(&record.row, score, provenance)?;
    if record.row.scope != "agent-private" {
        if let Some(shared) = record
            .sharing
            .as_ref()
            .filter(|s| !s.source_agent_id.is_empty())
        {
            card.shared_by = Some(
                shared
                    .source_agent_id
                    .parse()
                    .map_err(|_| error(MemoryOpErrorCode::Storage))?,
            );
            card.source_id =
                (!shared.source_memory_id.is_empty()).then(|| shared.source_memory_id.clone());
        }
    }
    Ok(card)
}
