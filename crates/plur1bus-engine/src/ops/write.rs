//! Human foreground mutations. Archive and deletion registry precede success.
use super::{
    archive, catch_up,
    context::{error, OperationContext},
    memory::valid_id,
    promoted_copy,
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
        tombstone::{content_fingerprint, deletion, TombstoneRegistry},
        RowPatch, Store,
    },
    text::json::parse_json,
};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use uuid::Uuid;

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
        let cards = lineage(row, store);
        let earlier: Vec<_> = cards[1..].iter().map(|card| card.id.as_str()).collect();
        let mut refs = deletion::refs(&earlier, same_words(row, store));
        refs["neo"] = json!(neo.refs(&cards, ctx.agent_id.as_str(), &ctx.workspace_key, store));
        refs
    }
    /// Close the shared copies that go with a card that is forgotten now. As with the diaries, the deletion
    /// stands whatever comes of it: nobody sees them any more, and the next start closes what is left.
    fn take_copies(&self, ctx: &RequestContext, id: &str, workspace: &Path, now: i64) {
        let (agent, config) = (ctx.agent_id.as_str(), self.context.host().config());
        catch_up::remember(&self.base, &config, agent);
        let done = catch_up::close_copies(&self.base, &config, agent, id).and_then(|closed| {
            closed.iter().try_for_each(|copy| {
                archive::audit(
                    workspace,
                    &json!({"op":"share-retract","id":copy,"sourceMemoryId":id,"actor":actor(ctx),
                        "at":archive::iso(now)?,"reason":"MemoryOps.forget"}),
                )
            })
        });
        if done.is_err() {
            crate::rpc::diagnostics::degraded("store", "shared-copies-not-closed");
        }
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
    /// `KNOWLEDGE.md`. As with the diaries, the deletion stands whatever comes of it, and the recovery pass
    /// does what is left. The dreams that go with it are in `tombstone`.
    fn clear_copies(&self, agent: &str, forgotten: &[MemoryRow], tombstone: &Value) {
        const TIME: Duration = Duration::from_secs(1);
        let dreams = tombstone["refs"]["neo"]["dreams"].as_array();
        let dreams = dreams.into_iter().flatten().filter_map(Value::as_str);
        let cards = forgotten.iter().map(|card| card.id.as_str()).chain(dreams);
        let cards = cards.map(str::to_owned).collect();
        let cancel = Cancel::with_deadline(Instant::now() + TIME);
        let (host, reach) = (self.context.host(), promoted_copy::Reach::Read);
        let done = promoted_copy::take_out(host, &self.base, agent, &cards, reach, &cancel);
        if done.is_ok_and(|done| done.changed > 0) {
            crate::rpc::diagnostics::degraded("knowledge", "changed-copies-kept");
        }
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
                    &json!({"event":"memory.deleted","source":"telegram_forget","agentId":ctx.agent_id,"memoryId":id,"via":"id","archivePath":archive_path,"tombstoneId":tombstone["tombstoneId"],"result":"failed","errorClass":"Error","timestamp":archive::iso(now)?}),
                )?;
                return Err(error(MemoryOpErrorCode::Storage));
            }
            tombstone["status"] = json!("committed");
            append(&registry, &tombstone)?;
            self.clear_diaries(&tombstone);
            self.clear_copies(ctx.agent_id.as_str(), &lineage(&row, &store), &tombstone);
        }
        self.take_copies(ctx, id, &workspace, now);
        archive::audit(
            &workspace,
            &json!({"event":"memory.deleted","source":"telegram_forget","agentId":ctx.agent_id,"memoryId":id,"canonicalOriginId":tombstone["canonicalOriginId"],"via":"id","archivePath":archive_path,"tombstoneId":tombstone["tombstoneId"],"result":if already_committed { "already_tombstoned" } else { "committed" },"timestamp":archive::iso(now)?}),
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
/// The live cards of this table with the same words. They stay, and the tombstone says so, because an older
/// state of the table can have others that were already put aside. `None` if they cannot be read.
fn same_words(row: &MemoryRow, store: &Store) -> Option<Vec<String>> {
    let words = |text: &str| (!text.is_empty()).then(|| content_fingerprint(text));
    let words = words(if row.text.is_empty() {
        &row.summary
    } else {
        &row.text
    });
    let cards = store.closable().ok()?.into_iter();
    let same = cards.filter(|card| {
        card.id != row.id && card.is_live() && words == Some(content_fingerprint(&card.text))
    });
    Some(same.map(|card| card.id).collect())
}
/// Who does it, as the registry and the audit name them.
fn actor(ctx: &RequestContext) -> String {
    if ctx.owner_user_id.is_empty() {
        format!("principal:{}", ctx.agent_id.as_str())
    } else {
        ctx.owner_user_id.clone()
    }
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
    let mut tombstone = json!({"schemaVersion":1,"tombstoneId":tombstone_id,"memoryId":row.id,"canonicalOriginId":row.id,"agentId":ctx.agent_id,"scope":row.scope,"workspaceId":if row.workspace_id.is_empty() { &row.workspace_key } else { &row.workspace_id },"workspaceKey":row.workspace_key,"ownerUserId":row.owner_user_id,"storedBy":row.stored_by,"deletedAt":archive::iso(now)?,"actor":actor(ctx),"actorType":"human","reason":"MemoryOps.forget","sourceOp":"forget","archiveRef":archive,"previousVersion":"","contentFingerprint":content_fingerprint(if row.text.is_empty(){ &row.summary }else{ &row.text }),"sourceFingerprint":"","refs":{},"status":"committed"});
    if row.origin == "dream" && row.memory_class == "dream" {
        tombstone["origin"] = "dream".into();
        tombstone["memoryClass"] = "dream".into();
    }
    Ok(tombstone)
}
