//! The private cards that name no person: who looks after them, and what that is.
//!
//! The Node engine and the plugin name the agent alone, so whose these cards are is not in them. The
//! run of the agent's owner looks after them, as the Node engine did for the whole table: they fade, they
//! go once they have expired, and the collector may archive them. Nothing in a card says so afterwards,
//! nobody gets to see more of it, and it goes into no dream, no skill and no knowledge.
use super::{authority::JobAuthority, lance_scope::LanceScope};
use crate::{
    contract::{Cancel, EngineError, StoreError},
    recall::{
        acl::{check_access, AclSubject},
        tombstone_mask::TombstoneMask,
    },
    store::{filter::Ownerless, RowFilter},
};
use std::{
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

/// The cards without a person that this run looks after, `None` where that is not its task.
pub(super) fn filter(authority: &JobAuthority) -> Option<RowFilter> {
    let request = authority.request();
    authority.agent_owner().then(|| RowFilter {
        memory_kind: Some("memory".into()),
        ownerless: Some(Ownerless {
            agent_id: request.agent_id.to_string(),
            workspace_key: request.workspace_key.clone(),
        }),
        ..RowFilter::default()
    })
}

/// Delete what has expired and write down how far the rest has faded.
pub(super) fn run(
    scope: &LanceScope,
    authority: &JobAuthority,
    base: &Path,
    now: i64,
    cancel: &Cancel,
    check: &dyn Fn() -> Result<(), EngineError>,
) -> Result<Option<Upkeep>, EngineError> {
    let Some(filter) = filter(authority) else {
        return Ok(None);
    };
    let mut done = Upkeep::default();
    let Some(store) = scope.stores.existing_private(authority.request())? else {
        return Ok(Some(done));
    };
    let subject = AclSubject::from_context(authority.request());
    let deadline = Instant::now() + BUDGET;
    let mut refused = 0;
    while Instant::now() < deadline {
        cancel.check()?;
        let _mutation = scope.operations.mutation()?;
        check()?;
        let read = store.ownerless_cards(&filter, now)?;
        let (doubled, single): (Vec<_>, Vec<_>) = read
            .cards
            .iter()
            .filter(|card| check_access(Some(&subject), Some(&card.access)).is_ok())
            .partition(|card| card.doubled);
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
            // Longest untouched first: a night that does not get through all of them leaves others over
            // than the one before.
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
    Ok(Some(done))
}
