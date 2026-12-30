//! Human foreground mutations. Archive and deletion registry precede success.
use super::{
    actor, archive, conflict_evidence,
    context::{error, OperationContext},
    memory::valid_id,
    promoted_copy,
    proposal_store::ProposalStore,
};
use crate::{
    context::RequestContext,
    contract::{
        AgentContext, Cancel, EngineError, MemoryForgetResult, MemoryOpErrorCode, MemoryRow,
        Principal, StoreError,
    },
    neo::forgotten_source::ForgottenSources,
    recall::{
        acl,
        lifecycle::is_recall_entry_live,
        origin::{OriginFilter, Surface},
    },
    store::{
        shared_row::MemoryRecord,
        tombstone::{content_fingerprint, TombstoneRegistry},
        RowPatch, Store,
    },
    text::json::parse_json,
};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use uuid::Uuid;

/// How long a forget looks after what else quotes the card.
const TIME: Duration = Duration::from_secs(1);

/// Existing writable store lookup. Forget must not create an absent table.
pub trait MutationStores: Send + Sync {
    /// Lease the active private store only after caller validation.
    fn existing_private(&self, context: &RequestContext) -> Result<Option<Arc<Store>>, StoreError>;
    /// R-Ü9-8: whether a store this caller's jobs read carries plugin columns
    /// from 7.21.2 on (R-RS2-0). The default checks the private store; nothing is created.
    fn origin_unverified(&self, context: &RequestContext) -> Result<bool, StoreError> {
        match self.existing_private(context)? {
            Some(store) => store.origin_unverified_now(),
            None => Ok(false),
        }
    }
}
/// Foreground write primitives; the full MemoryOps facade is composed separately.
pub struct MemoryWriter {
    pub(super) context: Arc<OperationContext>,
    pub(super) stores: Arc<dyn MutationStores>,
    pub(super) base: PathBuf,
    pub(super) corrections: Option<super::correction::CorrectionServices>,
    pub(super) sharing: Option<super::sharing::ShareServices>,
    neo: Option<ForgottenSources>,
    tombstone_id: Box<dyn Fn() -> Uuid + Send + Sync>,
}
impl MemoryWriter {
    /// Compose existing store lookup, common mutation/lifecycle gate and stable registry root.
    pub fn new(
        context: Arc<OperationContext>,
        stores: Arc<dyn MutationStores>,
        base: PathBuf,
    ) -> Self {
        Self {
            context,
            stores,
            base,
            corrections: None,
            sharing: None,
            neo: None,
            tombstone_id: Box::new(Uuid::new_v4),
        }
    }
    /// Name the message of a forgotten card in its tombstone, from the Neo journals below
    /// `root`. Nothing is created there, and Neo need not be enabled any more.
    #[must_use]
    pub fn with_neo_root(mut self, root: PathBuf) -> Self {
        self.neo = Some(ForgottenSources::new(root));
        self
    }
    /// `refs` of a tombstone for this card.
    fn refs(&self, row: &MemoryRow, store: &Store, ctx: &RequestContext) -> Value {
        let Some(neo) = &self.neo else {
            return json!({});
        };
        json!({"neo":neo.refs(&lineage(row, store), ctx.agent_id.as_str(), &ctx.workspace_key, store)})
    }
    /// Take the entries of the dreams that go with this deletion out of the diary. The deletion
    /// stands whatever comes of it: what is left is done by the recovery pass
    /// ([`super::tombstone_refs`]).
    fn clear_diaries(&self, tombstone: &Value) {
        const TIME: Duration = Duration::from_secs(1);
        let Some(neo) = &self.neo else {
            return;
        };
        let dreams = tombstone["refs"]["neo"]["dreams"].as_array();
        let mut cards: HashSet<_> = dreams
            .into_iter()
            .flatten()
            .filter_map(|id| Some(id.as_str()?.to_owned()))
            .collect();
        if tombstone["memoryClass"] == "dream" {
            cards.extend(tombstone["memoryId"].as_str().map(str::to_owned));
        }
        let cancel = Cancel::with_deadline(Instant::now() + TIME);
        let done = neo.clear_diaries(self.context.host(), &cards, &cancel);
        if done.is_ok_and(|done| done.changed > 0) {
            crate::rpc::diagnostics::degraded("dream-diary", "changed-entries-kept");
        }
    }
    /// Take the copies of a forgotten card, and of those it replaced or was merged from, out of every
    /// `KNOWLEDGE.md`, and take away what is kept about its conflicts. As with the diaries, the deletion
    /// stands whatever comes of it, and the recovery pass does what is left. The dreams that go with it are
    /// in `tombstone`.
    fn clear_copies(&self, agent: &str, forgotten: &[MemoryRow], tombstone: &Value) {
        let dreams = tombstone["refs"]["neo"]["dreams"].as_array();
        let dreams = dreams.into_iter().flatten().filter_map(Value::as_str);
        let cards = forgotten.iter().map(|card| card.id.as_str()).chain(dreams);
        let cards = cards.map(str::to_owned).collect::<HashSet<_>>();
        let cancel = Cancel::with_deadline(Instant::now() + TIME);
        let (host, reach) = (self.context.host(), promoted_copy::Reach::Read);
        let done = promoted_copy::take_out(host, &self.base, agent, &cards, reach, &cancel);
        if done.is_ok_and(|done| done.changed > 0) {
            crate::rpc::diagnostics::degraded("knowledge", "changed-copies-kept");
        }
        let files = conflict_evidence::Files::of(host, &self.base, &[agent.to_owned()]);
        let _ = files.take_out(&cards, &cancel);
    }
    /// What others proposed for a shared copy, or for one it replaced, quotes it. No tombstone names a copy
    /// that was taken back, so nobody would look for it later: it goes first, and if it cannot go, the copy
    /// is not forgotten.
    fn clear_proposals(
        &self,
        copy: &MemoryRecord,
        ctx: &RequestContext,
        private: Option<&Store>,
    ) -> Result<(), EngineError> {
        let source = copy.sharing.as_ref().map(|own| &*own.source_memory_id);
        let source = private.zip(source).and_then(|(store, id)| {
            let card = store.get(id).ok().flatten()?;
            Some(lineage(&card, store))
        });
        let earlier = source.into_iter().flatten().skip(1).map(|card| card.id);
        ProposalStore::new(&self.base)?.take_out(ctx, &copy.row, &earlier.collect())?;
        let (host, agent) = (self.context.host(), ctx.agent_id.to_string());
        let files = conflict_evidence::Files::of(host, &self.base, &[agent]);
        let cancel = Cancel::with_deadline(Instant::now() + TIME);
        let _ = files.take_out(&HashSet::from([copy.row.id.clone()]), &cancel);
        Ok(())
    }
    /// Process parity substitutes only the source of newly allocated receipt IDs.
    pub(crate) fn set_tombstone_id_source(
        &mut self,
        source: impl Fn() -> Uuid + Send + Sync + 'static,
    ) {
        self.tombstone_id = Box::new(source);
    }
    /// The origin check of a change, where it is applied (RS2-7f). A card it holds back is answered like
    /// one that is not there, before anything is written. `None` changes nothing and reads nothing.
    pub(super) fn change_check(
        &self,
        ctx: &RequestContext,
    ) -> Result<Option<OriginFilter>, EngineError> {
        let config = serde_json::to_value(self.context.host().config())
            .map_err(|_| error(MemoryOpErrorCode::Storage))?;
        let origin = OriginFilter::new(ctx, Surface::Change, &config, &self.base);
        if !origin.is_active() {
            return Ok(None);
        }
        // Asked for before any card, so that a report about them does not tell whether there is one.
        origin.read_verdicts_first();
        if let Some(sharing) = &self.sharing {
            sharing.reader.name_tables(&origin, ctx);
        }
        Ok(Some(origin))
    }
    /// Forget an owned private-pool card with the host clock.
    pub fn forget(
        &self,
        id: &str,
        principal: &Principal,
        agent: &AgentContext,
    ) -> Result<MemoryForgetResult, EngineError> {
        self.forget_at(id, principal, agent, self.context.host().now_ms())
    }
    /// Archive and tombstone at a captured operation time, or repair an interrupted prior forget.
    pub fn forget_at(
        &self,
        id: &str,
        principal: &Principal,
        agent: &AgentContext,
        now: i64,
    ) -> Result<MemoryForgetResult, EngineError> {
        let operation = self.context.enter(principal, agent)?;
        let ctx = &operation.context;
        let workspace = self.context.destructive_workspace(ctx)?;
        if !valid_id(id) {
            return Err(error(MemoryOpErrorCode::InvalidInput));
        }
        let _mutation = self.context.mutation()?;
        let origin = self.change_check(ctx)?;
        let store = self
            .stores
            .existing_private(ctx)
            .map_err(|_| error(MemoryOpErrorCode::Storage))?;
        let row = store
            .as_ref()
            .map(|store| store.get(id))
            .transpose()
            .map_err(|_| error(MemoryOpErrorCode::Storage))?
            .flatten()
            .filter(|row| {
                acl::allowed(row, ctx).is_ok()
                    && (row.status == "deleted" || is_recall_entry_live(row, now, None))
            });
        let row = readable(origin.as_ref(), store.as_deref(), id, row, |row| row)?;
        let Some(row) = row else {
            let card = self.require_shared(id, ctx, now, origin.as_ref())?;
            self.clear_proposals(&card, ctx, store.as_deref())?;
            return self.retract_locked(&card, ctx, now, "MemoryOps.forget");
        };
        let store = store.ok_or_else(|| error(MemoryOpErrorCode::NotFound))?;
        let registry = TombstoneRegistry::new(&self.base, ctx.agent_id.as_str())
            .map_err(|_| error(MemoryOpErrorCode::Storage))?;
        let deleted = row.status == "deleted";
        let mut already_committed = false;
        let archive_path;
        let mut tombstone;
        if deleted {
            archive_path = String::new();
            if let Some(existing) = registry
                .find_by_origin(id, true)
                .map_err(|_| error(MemoryOpErrorCode::Storage))?
            {
                tombstone =
                    super::json_fields::project(&existing, &["tombstoneId", "canonicalOriginId"]);
                already_committed = true;
            } else {
                tombstone = build_tombstone(&row, ctx, "", now, (self.tombstone_id)())?;
                tombstone["refs"] = self.refs(&row, &store, ctx);
                append(&registry, &tombstone)?;
            }
        } else {
            archive_path = archive::archive(
                &row,
                ctx.agent_id.as_str(),
                self.context.host().state_dir(),
                now,
            )?
            .to_string_lossy()
            .into_owned();
            tombstone = build_tombstone(&row, ctx, &archive_path, now, (self.tombstone_id)())?;
            tombstone["refs"] = self.refs(&row, &store, ctx);
            tombstone["status"] = json!("attempted");
            append(&registry, &tombstone)?;
            if store
                .patch(
                    id,
                    &RowPatch {
                        status: Some("deleted".into()),
                        epistemic_status: Some("invalidated".into()),
                        ..RowPatch::default()
                    },
                )
                .is_err()
            {
                tombstone["status"] = json!("failed");
                append(&registry, &tombstone)?;
                archive::audit(
                    &workspace,
                    &actor::sign(
                        json!({"event":"memory.deleted","source":"telegram_forget","agentId":ctx.agent_id,"memoryId":id,"via":"id","archivePath":archive_path,"tombstoneId":tombstone["tombstoneId"],"result":"failed","errorClass":"Error","timestamp":archive::iso(now)?}),
                        ctx,
                    ),
                )?;
                return Err(error(MemoryOpErrorCode::Storage));
            }
            tombstone["status"] = json!("committed");
            append(&registry, &tombstone)?;
            self.clear_diaries(&tombstone);
            self.clear_copies(ctx.agent_id.as_str(), &lineage(&row, &store), &tombstone);
        }
        archive::audit(
            &workspace,
            &actor::sign(
                json!({"event":"memory.deleted","source":"telegram_forget","agentId":ctx.agent_id,"memoryId":id,"canonicalOriginId":tombstone["canonicalOriginId"],"via":"id","archivePath":archive_path,"tombstoneId":tombstone["tombstoneId"],"result":if already_committed { "already_tombstoned" } else { "committed" },"timestamp":archive::iso(now)?}),
                ctx,
            ),
        )?;
        serde_json::from_value(json!({"id":id,"archived":!deleted,"tombstoneId":tombstone["tombstoneId"],"alreadyForgotten":deleted})).map_err(|_|error(MemoryOpErrorCode::Storage))
    }
}
/// `found`, unless the origin check of a change holds it back.
pub(super) fn readable<T>(
    origin: Option<&OriginFilter>,
    store: Option<&Store>,
    id: &str,
    found: Option<T>,
    row: impl Fn(&T) -> &MemoryRow,
) -> Result<Option<T>, EngineError> {
    let (Some(origin), Some(store)) = (origin, store) else {
        return Ok(found);
    };
    let Some(card) = &found else {
        origin.ask_in_vain(store, id);
        return Ok(None);
    };
    let keeps = origin.keeps(store, row(card));
    if !keeps.map_err(|_| error(MemoryOpErrorCode::Storage))? {
        return Ok(None);
    }
    Ok(found)
}
/// The card and the cards of this caller it replaced or was merged from, as far as they are
/// still in its table.
pub(super) fn lineage(row: &MemoryRow, store: &Store) -> Vec<MemoryRow> {
    const MOST: usize = 64;
    let mut cards = vec![row.clone()];
    let mut at = 0;
    while at < cards.len() && cards.len() < MOST {
        let merged = serde_json::from_str::<Vec<Value>>(&cards[at].merged_from).unwrap_or_default();
        let earlier: Vec<_> = merged
            .iter()
            .filter_map(Value::as_str)
            .chain([cards[at].previous_version.as_str()])
            .filter(|id| valid_id(id) && cards.iter().all(|card| card.id != *id))
            .map(str::to_owned)
            .collect();
        for id in earlier {
            if let Ok(Some(card)) = store.get(&id) {
                if card.owner_user_id == row.owner_user_id && card.agent_id == row.agent_id {
                    cards.push(card);
                }
            }
        }
        at += 1;
    }
    cards.truncate(MOST);
    cards
}
fn append(registry: &TombstoneRegistry, value: &Value) -> Result<(), EngineError> {
    let value = parse_json(&value.to_string()).map_err(|_| error(MemoryOpErrorCode::Storage))?;
    registry
        .append(&value)
        .map_err(|_| error(MemoryOpErrorCode::Storage))?;
    Ok(())
}
fn build_tombstone(
    row: &MemoryRow,
    ctx: &RequestContext,
    archive: &str,
    now: i64,
    tombstone_id: Uuid,
) -> Result<Value, EngineError> {
    // Node's human adapter projects out sourceTurnId/evidenceQuote/previousVersion;
    // retain that exact record shape, rather than manufacturing extra provenance.
    let mut tombstone = actor::sign(
        json!({"schemaVersion":1,"tombstoneId":tombstone_id,"memoryId":row.id,"canonicalOriginId":row.id,"agentId":ctx.agent_id,"scope":row.scope,"workspaceId":if row.workspace_id.is_empty() { &row.workspace_key } else { &row.workspace_id },"workspaceKey":row.workspace_key,"ownerUserId":row.owner_user_id,"storedBy":row.stored_by,"deletedAt":archive::iso(now)?,"actor":"","actorType":actor::kind(ctx),"reason":"MemoryOps.forget","sourceOp":"forget","archiveRef":archive,"previousVersion":"","contentFingerprint":content_fingerprint(if row.text.is_empty(){ &row.summary }else{ &row.text }),"sourceFingerprint":"","refs":{},"status":"committed"}),
        ctx,
    );
    if row.origin == "dream" && row.memory_class == "dream" {
        tombstone["origin"] = "dream".into();
        tombstone["memoryClass"] = "dream".into();
    }
    Ok(tombstone)
}
