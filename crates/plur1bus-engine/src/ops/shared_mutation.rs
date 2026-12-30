//! Shared-copy changes reuse private correction and sharing under one operation guard.
use super::{archive, catch_up, context::error, memory::valid_id, write::MemoryWriter};
use crate::{
    context::RequestContext,
    contract::{
        EngineError, ErrorId, MemoryForgetResult, MemoryOpError, MemoryOpErrorCode,
        MemoryShareTarget, ShareOptions,
    },
    recall::{acl, lifecycle::is_recall_entry_live, origin::OriginFilter},
    store::{
        shared_row::MemoryRecord,
        tombstone::TombstoneRegistry,
        withdrawals::{Place, Withdrawal, Withdrawals},
        RowPatch,
    },
};
use serde_json::json;

pub(super) struct Refreshed {
    pub source_id: String,
    pub shared_id: String,
}
fn storage() -> EngineError {
    error(MemoryOpErrorCode::Storage)
}
fn target(record: &MemoryRecord) -> Result<MemoryShareTarget, EngineError> {
    match record.row.scope.as_str() {
        "workspace" => Ok(MemoryShareTarget::Workspace),
        "user" => Ok(MemoryShareTarget::User),
        _ => Err(error(MemoryOpErrorCode::NotFound)),
    }
}
fn recovery(source: &str, shared: &str, stale: Option<&str>) -> EngineError {
    let mut failure = MemoryOpError::new(MemoryOpErrorCode::Storage);
    for (name, value) in [
        ("sourceId", Some(source)),
        ("sharedId", Some(shared)),
        ("staleSharedId", stale),
    ] {
        if let (Some(name), Some(value)) = (ErrorId::new(name), value.and_then(ErrorId::new)) {
            failure = failure.with_detail(name, value);
        }
    }
    failure.into()
}
impl MemoryWriter {
    pub(super) fn require_shared(
        &self,
        id: &str,
        ctx: &RequestContext,
        now: i64,
        origin: Option<&OriginFilter>,
    ) -> Result<MemoryRecord, EngineError> {
        let services = self
            .sharing
            .as_ref()
            .ok_or_else(|| error(MemoryOpErrorCode::NotFound))?;
        let found = services
            .reader
            .find_shared_record(id, ctx, now, false, origin);
        let record = match found {
            // As `show` answers where the check is applied.
            Err(failure) if origin.is_some() => return Err(failure),
            found => found.ok().flatten(),
        }
        .ok_or_else(|| error(MemoryOpErrorCode::NotFound))?;
        if record
            .sharing
            .as_ref()
            .is_none_or(|sharing| sharing.source_agent_id != ctx.agent_id.as_str())
        {
            return Err(error(MemoryOpErrorCode::Denied));
        }
        Ok(record)
    }
    pub(super) fn retract_locked(
        &self,
        card: &MemoryRecord,
        ctx: &RequestContext,
        now: i64,
        reason: &str,
    ) -> Result<MemoryForgetResult, EngineError> {
        self.retract(card, ctx, now, reason, None)
    }
    /// Take a copy back, or with `newer` replace it by that one. It is written down before, so that no older
    /// state of the pool brings the copy back ([`catch_up`]).
    fn retract(
        &self,
        card: &MemoryRecord,
        ctx: &RequestContext,
        now: i64,
        reason: &str,
        newer: Option<&str>,
    ) -> Result<MemoryForgetResult, EngineError> {
        let scope = target(card)?;
        let workspace = self.context.destructive_workspace(ctx)?;
        self.context.assert_open()?;
        archive::shared(
            card,
            ctx.agent_id.as_str(),
            self.context.host().state_dir(),
            now,
        )?;
        let services = self.sharing.as_ref().ok_or_else(storage)?;
        let store = services.stores.target(ctx, scope).map_err(|_| storage())?;
        let current = store
            .get_record(&card.row.id)
            .map_err(|_| storage())?
            .ok_or_else(|| error(MemoryOpErrorCode::NotFound))?;
        // A replacement/rebound row cannot inherit the authorization of an earlier snapshot.
        if current.origin() != card.origin() || acl::allowed(&current.row, ctx).is_err() {
            return Err(error(MemoryOpErrorCode::NotFound));
        }
        let already = current.row.status == "deleted";
        self.context.assert_open()?;
        let agent = ctx.agent_id.as_str();
        let withdrawals = Withdrawals::new(&self.base, agent).map_err(|_| storage())?;
        let (held, _) = withdrawals.held(true).map_err(|_| storage())?;
        let on_record = held.iter().any(|it| {
            it.place == Place::Shared
                && it.memory_id == card.row.id
                && (it.replaced_by.is_none() || newer.is_some())
        });
        // One that was taken back by an earlier version is written down as well.
        let mut note = Vec::new();
        if !on_record && !(already && newer.is_some()) {
            let at = archive::iso(now)?;
            let mut copy = Withdrawal::new(agent, &card.row.id, Place::Shared, reason, at);
            copy.replaced_by = newer.map(str::to_owned);
            note.push(copy);
            withdrawals.note(&note).map_err(|_| storage())?;
            catch_up::remember(&self.base, &self.context.host().config(), agent);
        }
        if !already {
            self.context.assert_open()?;
            let patched = store.patch(
                &card.row.id,
                &RowPatch {
                    status: Some("deleted".into()),
                    epistemic_status: Some("invalidated".into()),
                    ..Default::default()
                },
            );
            if patched.is_err() {
                // The copy is still there, and so is the note no more. If nobody can tell, the note holds, and
                // the next start closes the copy.
                if matches!(store.get(&card.row.id), Ok(Some(row)) if row.status != "deleted") {
                    let _ = withdrawals.give_back(&note, &archive::iso(now)?);
                }
                return Err(storage());
            }
            let source = card
                .sharing
                .as_ref()
                .map(|s| s.source_memory_id.as_str())
                .unwrap_or("");
            archive::audit(
                &workspace,
                &json!({"op":"share-retract","id":card.row.id,"scope":card.row.scope,"sourceMemoryId":source,
                "actor":if ctx.owner_user_id.is_empty(){format!("principal:{}",ctx.agent_id.as_str())}else{ctx.owner_user_id.clone()},
                "at":archive::iso(now)?,"reason":reason}),
            )?;
        }
        serde_json::from_value(
            json!({"id":card.row.id,"archived":true,"tombstoneId":null,"alreadyForgotten":already}),
        )
        .map_err(|_| storage())
    }
    pub(super) fn refresh_locked(
        &self,
        card: &MemoryRecord,
        text: &str,
        ctx: &RequestContext,
        now: i64,
        reason: &str,
    ) -> Result<Refreshed, EngineError> {
        let share = card
            .sharing
            .as_ref()
            .ok_or_else(|| error(MemoryOpErrorCode::Conflict))?;
        if share.source_agent_id != ctx.agent_id.as_str() {
            return Err(error(MemoryOpErrorCode::Denied));
        }
        if !valid_id(&share.source_memory_id) {
            return Err(error(MemoryOpErrorCode::Conflict));
        }
        let private = self.stores.existing_private(ctx).map_err(|_| storage())?;
        // The refresh corrects the private card first and copies it afterwards.
        if let Some(store) = &private {
            super::sharing::refuse_copy_out(store)?;
        }
        let original = private
            .as_ref()
            .map(|store| store.get(&share.source_memory_id))
            .transpose()
            .map_err(|_| storage())?
            .flatten();
        let original = original
            .filter(|row| {
                row.scope == "agent-private"
                    && acl::allowed(row, ctx).is_ok()
                    && is_recall_entry_live(row, now, None)
            })
            .ok_or_else(|| error(MemoryOpErrorCode::Conflict))?;
        if TombstoneRegistry::new(&self.base, ctx.agent_id.as_str())
            .map_err(|_| storage())?
            .hides(&original.id)
            .map_err(|_| storage())?
        {
            return Err(error(MemoryOpErrorCode::Conflict));
        }
        let corrected = self.correct_locked(&original.id, text, ctx, now, None)?;
        let options: ShareOptions =
            serde_json::from_value(json!({"allowSensitive":true})).map_err(|_| storage())?;
        let shared = self
            .share_locked(&corrected.id, target(card)?, ctx, &options, now, None)
            .map_err(|_| recovery(&corrected.id, &card.row.id, None))?;
        self.retract(card, ctx, now, reason, Some(&shared.shared_id))
            .map_err(|_| recovery(&corrected.id, &shared.shared_id, Some(&card.row.id)))?;
        Ok(Refreshed {
            source_id: corrected.id,
            shared_id: shared.shared_id,
        })
    }
}
