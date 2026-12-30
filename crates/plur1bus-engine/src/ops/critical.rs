//! What a person is asked about their critical cards, and what they answer. The rule is that of
//! [`crate::capture::critical_review`]. No surface calls this yet (RE-13).
use super::{
    context::error,
    memory::valid_id,
    write::{readable, MemoryWriter},
};
use crate::{
    capture::critical_review::{content, whole_messages, Reviews},
    context::RequestContext,
    contract::{
        AgentContext, Cancel, EngineError, MemoryOpErrorCode, MemoryRow, MemoryScope, Principal,
        StoreError,
    },
    recall::{
        acl,
        origin::{OriginFilter, Surface},
        tombstone_mask::TombstoneMask,
    },
    store::{lance::critical_cards::Answer, RowFilter, Store},
};

/// A card that waits for its person's answer. The parts of a message go with the message.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CriticalReview {
    /// The card.
    pub id: String,
    /// Its type, one of [`crate::capture::critical::TYPES`].
    pub kind: String,
    /// What it says. `None` for access data, which is never shown, and for the types that
    /// `criticalPush.hideTypes` names.
    pub text: Option<String>,
    /// When it was made.
    pub created_at: i64,
    /// Until when an answer counts. After that the card is a plain note.
    pub answer_by: i64,
}

impl MemoryWriter {
    /// The cards of this person that wait for an answer, the newest first.
    ///
    /// # Errors
    ///
    /// `Denied` for anybody but a person in their own proved chat, and what reading a table can give.
    pub fn critical_reviews(
        &self,
        principal: &Principal,
        agent: &AgentContext,
    ) -> Result<Vec<CriticalReview>, EngineError> {
        let operation = self.context.enter_reading(principal, agent)?;
        let ctx = &operation.context;
        let scope = of_the_person(ctx)?;
        let Some(store) = self.stores.existing_private(ctx).map_err(storage)? else {
            return Ok(Vec::new());
        };
        let config = serde_json::to_value(self.context.host().config())
            .map_err(|_| error(MemoryOpErrorCode::Storage))?;
        let hidden = &config["criticalPush"]["hideTypes"];
        let hides = |kind: &str| {
            kind == "zugang_passwort"
                || hidden
                    .as_array()
                    .is_some_and(|kinds| kinds.iter().any(|hidden| hidden == kind))
        };
        let origin = OriginFilter::new(ctx, Surface::List, &config, &self.base);
        if let Some(sharing) = &self.sharing {
            sharing.reader.name_tables(&origin, ctx);
        }
        let reviews = Reviews::new(&self.base);
        let now = self.context.host().now_ms();
        let open = self.waiting(&store, ctx, &scope, &reviews, now)?;
        let whole_of = whole_messages(&open, &Cancel::never())?;
        let mut asked = Vec::new();
        for row in &open {
            if whole_of.contains_key(row.id.as_str())
                || !origin.keeps(&store, row).map_err(storage)?
            {
                continue;
            }
            asked.push(CriticalReview {
                id: row.id.clone(),
                kind: row.type_.clone(),
                text: (!hides(&row.type_)).then(|| content(row).to_owned()),
                created_at: row.created_at.as_f64().unwrap_or_default() as i64,
                answer_by: reviews.answer_by(row),
            });
        }
        Ok(asked)
    }

    /// Write down the person's answer about a card that waits. With a yes it keeps its type and is
    /// recalled, with a no it becomes a plain note. Nothing is deleted.
    ///
    /// # Errors
    ///
    /// `Denied` as for [`Self::critical_reviews`]. `NotFound` for a card that does not wait: it is not
    /// there or not this person's, somebody has decided, or its time has passed, whether a job has written
    /// that down or not.
    pub fn decide_critical(
        &self,
        id: &str,
        accept: bool,
        principal: &Principal,
        agent: &AgentContext,
    ) -> Result<(), EngineError> {
        let operation = self.context.enter(principal, agent)?;
        let ctx = &operation.context;
        let scope = of_the_person(ctx)?;
        if !valid_id(id) {
            return Err(error(MemoryOpErrorCode::InvalidInput));
        }
        let _mutation = self.context.mutation()?;
        let origin = self.change_check(ctx)?;
        let store = self
            .stores
            .existing_private(ctx)
            .map_err(storage)?
            .ok_or_else(|| error(MemoryOpErrorCode::NotFound))?;
        let now = self.context.host().now_ms();
        let open = self.waiting(&store, ctx, &scope, &Reviews::new(&self.base), now)?;
        let card = open.iter().find(|row| row.id == id);
        let card = readable(origin.as_ref(), Some(&store), id, card, |row| *row)?
            .ok_or_else(|| error(MemoryOpErrorCode::NotFound))?;
        let whole_of = whole_messages(&open, &Cancel::never())?;
        let mut group = vec![card];
        group.extend(
            open.iter()
                .filter(|part| whole_of.get(part.id.as_str()) == Some(&card.id.as_str())),
        );
        let answer = if accept {
            Answer::Accepted
        } else {
            Answer::Note
        };
        self.context.assert_open()?;
        let written = store.settle_cards(&scope, now, &group, answer);
        if written.map_err(storage)? == 0 {
            return Err(error(MemoryOpErrorCode::NotFound));
        }
        Ok(())
    }

    fn waiting(
        &self,
        store: &Store,
        ctx: &RequestContext,
        scope: &RowFilter,
        reviews: &Reviews,
        now: i64,
    ) -> Result<Vec<MemoryRow>, EngineError> {
        let forgotten = TombstoneMask::new(&self.base);
        let mut waiting = Vec::new();
        for row in store.undecided_cards(scope, now).map_err(storage)? {
            if reviews.is_waiting(&row, now)
                && acl::allowed(&row, ctx).is_ok()
                && !forgotten.masks(&row).map_err(storage)?
            {
                waiting.push(row);
            }
        }
        Ok(waiting)
    }
}

/// The private cards of the person who asks. Only they answer, and only where nobody else reads along.
fn of_the_person(ctx: &RequestContext) -> Result<RowFilter, EngineError> {
    if ctx.background()
        || ctx.origin_wire() != "user"
        || ctx.chat_kind() != "private"
        || ctx.trust() != "proved"
        || ctx.owner_user_id.is_empty()
    {
        return Err(error(MemoryOpErrorCode::Denied));
    }
    Ok(RowFilter {
        agent_id: Some(ctx.agent_id.to_string()),
        scope: Some(MemoryScope::AgentPrivate),
        workspace_id: Some(ctx.workspace_key.clone()),
        owner_user_id: Some(ctx.owner_user_id.clone()),
        ..RowFilter::default()
    })
}

fn storage(_: StoreError) -> EngineError {
    error(MemoryOpErrorCode::Storage)
}
