//! The private cards that name no person: who looks after them, and what that is.
//!
//! The Node engine and the plugin name the agent alone, so whose these cards are is not in them. Where one
//! was made in a direct chat and it is known who that was (`control/linked-persons.json`), the run of that
//! person looks after it. All others are looked after in the run of the agent's owner, as the Node engine
//! did for the whole table. They fade, they go once they have expired, and the collector may archive them.
//! Nothing in a card says so afterwards, nobody gets to see more of it, and it goes into no dream, no
//! skill and no knowledge.
use super::{authority::JobAuthority, lance_scope::LanceScope};
use crate::{
    context::{
        linked_persons::{self, LinkedPersons},
        principal_key,
    },
    contract::{Cancel, EngineError, StoreError},
    recall::{
        acl::{check_access, AclSubject},
        origin::{accounts::CHANNEL, RowOrigin},
        tombstone_mask::TombstoneMask,
    },
    store::{
        filter::Ownerless,
        lance::{OwnerlessCard, OwnerlessCards},
        RowFilter, Store,
    },
};
use std::{
    collections::HashMap,
    path::Path,
    time::{Duration, Instant},
};

/// Cards in one commit. Whatever else writes for the agent waits for it.
const FADED_AT_ONCE: usize = 10_000;
const DELETED_AT_ONCE: usize = 1_000;
/// The rest waits for the next night.
const BUDGET: Duration = Duration::from_secs(60);
/// How often the cards are read again because another process wrote into the table.
const ATTEMPTS: usize = 10;

#[derive(Debug, Default)]
pub(super) struct Upkeep {
    pub expired: usize,
    pub faded: usize,
    /// Rows that share their ID with another one. They stay as they are.
    pub doubled: usize,
}

/// The cards without a person that one run looks after.
pub(super) struct Ward {
    /// All of the agent, also those that are somebody else's.
    pub filter: RowFilter,
    subject: AclSubject,
    /// The agent is his, and with it what is nobody's.
    owner: bool,
    links: LinkedPersons,
}

impl Ward {
    /// `None` where that is not the task of this run. If it cannot be told whose a card is, it is
    /// nobody's task: the consent of one person does not cover the cards of another.
    pub(super) fn of(authority: &JobAuthority, base: &Path) -> Option<Self> {
        let request = authority.request();
        let owner = authority.agent_owner();
        let Ok(links) = LinkedPersons::read(base) else {
            linked_persons::unusable();
            return None;
        };
        (owner || !request.former_persons().is_empty()).then(|| Self {
            filter: RowFilter {
                memory_kind: Some("memory".into()),
                ownerless: Some(Ownerless {
                    agent_id: request.agent_id.to_string(),
                    workspace_key: request.workspace_key.clone(),
                }),
                ..RowFilter::default()
            },
            subject: AclSubject::from_context(request),
            owner,
            links: links.unwrap_or_default(),
        })
    }

    /// Those of `read` that this run looks after.
    pub(super) fn cards<'a>(&self, read: &'a OwnerlessCards) -> Vec<&'a OwnerlessCard> {
        // Many cards are from few chats.
        let mut known = HashMap::new();
        let mut theirs = |card: &&'a OwnerlessCard| {
            *known.entry(&card.chat).or_insert_with(|| {
                let text = |text: &'a Option<String>| text.as_deref().unwrap_or_default();
                let made = RowOrigin::new(text(&card.chat.0), text(&card.chat.1));
                let person = made.direct_user().and_then(|(account, user)| {
                    self.links.get(&principal_key(CHANNEL, account, user))
                });
                person.map_or(self.owner, |link| {
                    link.person == self.subject.user_principal
                })
            })
        };
        let readable =
            |card: &&OwnerlessCard| check_access(Some(&self.subject), Some(&card.access)).is_ok();
        read.cards
            .iter()
            .filter(readable)
            .filter(&mut theirs)
            .collect()
    }

    /// Delete what has expired and write down how far the rest has faded.
    pub(super) fn keep(
        &self,
        scope: &LanceScope,
        store: &Store,
        base: &Path,
        now: i64,
        cancel: &Cancel,
        check: &dyn Fn() -> Result<(), EngineError>,
    ) -> Result<Upkeep, EngineError> {
        let mut done = Upkeep::default();
        let deadline = Instant::now() + BUDGET;
        let mut refused = 0;
        while Instant::now() < deadline {
            cancel.check()?;
            let _mutation = scope.operations.mutation()?;
            check()?;
            let read = store.ownerless_cards(&self.filter, now)?;
            let (doubled, single): (Vec<_>, Vec<_>) =
                self.cards(&read).into_iter().partition(|card| card.doubled);
            done.doubled = doubled.len();
            let expired: Vec<_> = single
                .iter()
                .filter(|card| card.expired)
                .map(|card| card.access.id.as_str())
                .take(DELETED_AT_ONCE)
                .collect();
            let changed = if expired.is_empty() {
                let mask = TombstoneMask::new(base);
                let mut faded = Vec::new();
                for card in single {
                    let Some(strength) = card.faded else { continue };
                    let access = &card.access;
                    if !mask.masks_id(&access.id, &access.agent_id, &access.stored_by)? {
                        faded.push((card.since, access.id.as_str(), strength));
                    }
                }
                // Longest untouched first: a night that does not get through all of them leaves others
                // over than the one before.
                faded.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(b.1)));
                faded.truncate(FADED_AT_ONCE);
                if faded.is_empty() {
                    break;
                }
                let faded: Vec<_> = faded.into_iter().map(|card| (card.1, card.2)).collect();
                let written = store.fade_ownerless(&read, &faded, now);
                written.inspect(|count| done.faded += count)
            } else {
                let deleted = store.delete_ownerless(&read, &expired);
                deleted.inspect(|count| done.expired += count)
            };
            match changed {
                Ok(0) => break,
                Ok(_) => refused = 0,
                Err(StoreError::Busy) if refused < ATTEMPTS => refused += 1,
                Err(StoreError::Busy) => break,
                Err(error) => return Err(error.into()),
            }
        }
        if done.expired + done.faded > 0 {
            store.settle_ownerless()?;
        }
        Ok(done)
    }
}
