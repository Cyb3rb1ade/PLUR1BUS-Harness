//! What was taken away stays away, in whatever state the store is.
//!
//! An older state of the store comes back from a backup, or because the embedding goes back to an earlier
//! generation. It still has the cards that were forgotten or taken back since then. It also has what went with
//! them: the versions they replaced, the cards they were merged from, other cards with the same words that
//! were already put aside, and shared copies. The records of all that lie beside the store, in the registry
//! and in the file with the withdrawals ([`crate::store::withdrawals`]). Here they are applied once more to
//! every table of a state, the agents' own in all namespaces and the shared ones.
//!
//! The process does it when it opens the store, before anybody reads. Mostly there is nothing to do, which
//! `control/deletions.json` says ([`crate::store::applied_deletions`]). It also finishes what a process did not
//! get to after it had written the record. Doing it twice changes nothing.
//!
//! Where a record is damaged or missing, nobody can say what is to stay away. Then the store stays closed
//! ([`UNVERIFIED`]).
use super::import_ledger::ImportLedger;
use crate::{
    contract::{Cancel, EngineConfig, EngineError, MemoryRow, StoreError},
    recall::namespace_routes::layout_root,
    store::{
        applied_deletions::{Applied, Count, Counts},
        tombstone::{
            content_fingerprint,
            deletion::{fingerprints, Deletion},
            registry_owners, TombstoneContext, TombstoneRegistry,
        },
        withdrawals::{withdrawal_owners, Place, Withdrawal, Withdrawals},
        Closable, OpenMode, Store,
    },
    text::{js::JsString, json::TolerantJsonValue as Json},
    verify::inventory::{self, State},
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
};

/// Why a store is not opened whose records of deletions are damaged or not all there.
pub(crate) const UNVERIFIED: &str = "deletion-records-unverified";

fn unverified() -> EngineError {
    EngineError::NotAvailable {
        reason: UNVERIFIED.into(),
    }
}

/// The refusal of a store whose deletions nobody can vouch for, if `error` is one.
pub(crate) fn is_refusal(error: &EngineError) -> bool {
    matches!(error, EngineError::NotAvailable { reason } if reason == UNVERIFIED)
}

/// A file of records that cannot be read. One that is only locked can be read later.
fn unreadable(error: StoreError) -> EngineError {
    match error {
        StoreError::Busy => EngineError::NotAvailable {
            reason: "startup-recovery-incomplete".into(),
        },
        _ => unverified(),
    }
}

/// What one agent took away.
struct Taken {
    deletions: Vec<Deletion>,
    withdrawals: Vec<Withdrawal>,
}

/// The records of every agent.
struct Records {
    agents: BTreeMap<String, Taken>,
    counts: Counts,
}

impl Records {
    fn read(base: &Path) -> Result<Self, StoreError> {
        let owners = registry_owners(base)?.into_iter();
        let owners: BTreeSet<_> = owners.chain(withdrawal_owners(base)?).collect();
        let mut records = Self {
            agents: BTreeMap::new(),
            counts: Counts::new(),
        };
        for agent in owners {
            let registry = TombstoneRegistry::new(base, &agent)?.read(true)?;
            if registry.corrupt_lines != 0 {
                return Err(StoreError::Corrupt);
            }
            let (withdrawals, lines) = Withdrawals::new(base, &agent)?.held(true)?;
            let count = Count {
                deletions: registry.tombstones.len(),
                withdrawals: lines,
            };
            records.counts.insert(agent.clone(), count);
            let taken = Taken {
                deletions: Deletion::all(&registry.tombstones),
                withdrawals,
            };
            records.agents.insert(agent, taken);
        }
        Ok(records)
    }
}

/// The root of the store and the state in use: a generation, or the root itself.
pub(crate) fn in_use(base: &Path, config: &EngineConfig) -> Result<(PathBuf, PathBuf), StoreError> {
    let root = layout_root(base, config)?;
    let place = match &config.reembedding {
        Some(selected) => root.join("generations").join(&selected.active_generation),
        None => root.clone(),
    };
    Ok((root, place))
}

/// How a table is changed. A process that serves requests takes its mutation gate for it.
pub(crate) type Close<'a> = &'a dyn Fn(&Store, &[String]) -> Result<(), StoreError>;

/// The cards that were closed, by agent.
pub(crate) type Closed = BTreeSet<(String, String)>;

/// Bring the state that `config` selects up to date before anybody reads it: with every record since it was
/// in use last. `restored` says that the store came from a backup. Whoever changes the state of a store
/// without a new start calls this for the new one first, and leaves the old one in use if it fails.
pub(crate) fn on_opening(
    base: &Path,
    config: &EngineConfig,
    restored: bool,
    cancel: &Cancel,
) -> Result<Closed, EngineError> {
    let (root, place) = in_use(base, config)?;
    let close = |store: &Store, ids: &[String]| store.close(ids);
    let work = Work::begin(base, &root, &close, cancel)?;
    let state = inventory::state(&root, &place).map_err(StoreError::from)?;
    let last = work.before.as_ref().map(Applied::last);
    let last = last.filter(|last| *last != state.name);
    let counts = &work.records.counts;
    let agents: Vec<&str> = if restored {
        counts.keys().map(String::as_str).collect()
    } else {
        Applied::behind(work.before.as_ref(), &state.name, counts)
    };
    let mut closed = Closed::new();
    if agents.is_empty() && (last.is_none() || counts.is_empty()) {
        return Ok(closed);
    }
    let twins = match last {
        _ if restored => Twins::Only(HashSet::new()),
        Some(last) if !agents.is_empty() => work.live_in(last)?,
        _ => Twins::Stayed,
    };
    let left = work.apply(&state, &agents, &twins, &mut closed)?;
    work.finish(&[(state.name, left)], Some(place))?;
    Ok(closed)
}

/// Bring every state of the store up to date with every record, whatever the store says was done: after a
/// restore. A state that is not in use may be unfinished or out of order. That is only reported, because it is
/// brought up to date before it is used.
pub(crate) fn everywhere(
    base: &Path,
    config: &EngineConfig,
    close: Close<'_>,
    cancel: &Cancel,
) -> Result<Closed, EngineError> {
    let (root, place) = in_use(base, config)?;
    let work = Work::begin(base, &root, close, cancel)?;
    let agents: Vec<_> = work.records.counts.keys().map(String::as_str).collect();
    let mut closed = Closed::new();
    if agents.is_empty() {
        return Ok(closed);
    }
    let mut done = Vec::new();
    let twins = Twins::Only(HashSet::new());
    for it in inventory::places(&root) {
        let state = inventory::state(&root, &it).map_err(StoreError::from);
        let left = state.map_err(EngineError::from).and_then(|state| {
            let left = work.apply(&state, &agents, &twins, &mut closed)?;
            Ok((state.name, left))
        });
        match left {
            Ok(left) => done.push(left),
            Err(error) if it == place => return Err(error),
            Err(_) => {
                cancel.check()?;
                crate::rpc::diagnostics::degraded("store", "deletions-wait-in-other-generation");
            }
        }
    }
    work.finish(&done, None)?;
    Ok(closed)
}

/// The live cards of this table with the words of `row`, which is forgotten now. They stay, and the tombstone
/// says so, because an older state of the table can have others that were already put aside. `None` if they
/// cannot be read.
pub(super) fn same_words(row: &MemoryRow, store: &Store) -> Option<Vec<String>> {
    let text = [&row.text, &row.summary].map(String::as_str);
    let text = text.into_iter().find(|text| !text.is_empty())?;
    let words = content_fingerprint(text);
    let cards = store.closable().ok()?.into_iter();
    let same = cards.filter(|card| {
        card.id != row.id && card.is_live() && content_fingerprint(&card.text) == words
    });
    Some(same.map(|card| card.id).collect())
}

/// Close the shared copies that go with this card of `agent`, which was just forgotten, in the state in use.
/// The caller holds the mutation gate. Returns the copies.
pub(crate) fn close_copies(
    base: &Path,
    config: &EngineConfig,
    agent: &str,
    card: &str,
) -> Result<Vec<String>, EngineError> {
    let (root, place) = in_use(base, config)?;
    let rows = TombstoneRegistry::new(base, agent)?.read(false)?.tombstones;
    let mut deletions = Deletion::all(&rows);
    deletions.retain(|deletion| deletion.cards.contains(card));
    let taken = Taken {
        deletions,
        withdrawals: Vec::new(),
    };
    let taken = |of: &str| (of == agent).then_some(&taken);
    let mut closed = Closed::new();
    let state = inventory::state(&root, &place).map_err(StoreError::from)?;
    let close = |store: &Store, ids: &[String]| store.close(ids);
    for path in &state.shared {
        closed.extend(in_pool(path, &taken, &close)?);
    }
    Ok(closed.into_iter().map(|(_, copy)| copy).collect())
}

/// Keep in mind that this agent took something away, so that a loss of the records is noticed. The record
/// itself is written, whatever comes of this.
pub(crate) fn remember(base: &Path, config: &EngineConfig, agent: &str) {
    let done = || -> Result<(), StoreError> {
        let (root, place) = in_use(base, config)?;
        let count = Count {
            deletions: TombstoneRegistry::new(base, agent)?
                .read(false)?
                .tombstones
                .len(),
            withdrawals: Withdrawals::new(base, agent)?.held(false)?.1,
        };
        let state = inventory::state_name(&root, &place);
        Applied::remember(&root, &state, agent, count)
    };
    if done().is_err() {
        crate::rpc::diagnostics::degraded("store", "deletions-not-counted");
    }
}

/// Which cards with forgotten words stayed, for records that do not say it.
enum Twins {
    /// All of them: this is the state in which the others were forgotten.
    Stayed,
    /// These, as nobody can tell of others that an older state has.
    Only(HashSet<String>),
}
impl Twins {
    fn stayed(&self, id: &str) -> bool {
        match self {
            Self::Stayed => true,
            Self::Only(ids) => ids.contains(id),
        }
    }
}

/// One run over some states of a store.
struct Work<'a> {
    base: &'a Path,
    root: &'a Path,
    records: Records,
    before: Option<Applied>,
    close: Close<'a>,
    cancel: &'a Cancel,
}

impl<'a> Work<'a> {
    fn begin(
        base: &'a Path,
        root: &'a Path,
        close: Close<'a>,
        cancel: &'a Cancel,
    ) -> Result<Self, EngineError> {
        cancel.check()?;
        let records = Records::read(base).map_err(unreadable)?;
        let before = Applied::load(root).map_err(unreadable)?;
        if before
            .as_ref()
            .is_some_and(|before| !before.has_all(&records.counts))
        {
            crate::rpc::diagnostics::deletions_missing(&base.with_file_name("_tombstones"));
            return Err(unverified());
        }
        Ok(Self {
            base,
            root,
            records,
            before,
            close,
            cancel,
        })
    }

    /// The live cards of the state called `name`, which was in use until now. What cannot be read says
    /// nothing, so its cards count as unknown.
    fn live_in(&self, name: &str) -> Result<Twins, EngineError> {
        let mut places = inventory::places(self.root).into_iter();
        let place = places.find(|place| inventory::state_name(self.root, place) == name);
        let state = place.and_then(|place| inventory::state(self.root, &place).ok());
        let mut live = HashSet::new();
        for (_, path) in state.map(|state| state.agents).unwrap_or_default() {
            self.cancel.check()?;
            let cards = Store::open(&path, OpenMode::ReadOnly, None).and_then(|it| it.closable());
            let cards = cards.unwrap_or_default().into_iter();
            live.extend(cards.filter(Closable::is_live).map(|card| card.id));
        }
        Ok(Twins::Only(live))
    }

    /// Say in the store what was done. `used` is the place of the state that is in use from now on, if this
    /// decides it.
    fn finish(
        self,
        states: &[(String, BTreeSet<String>)],
        used: Option<PathBuf>,
    ) -> Result<(), EngineError> {
        let last = used.map(|place| inventory::state_name(self.root, &place));
        let counts = &self.records.counts;
        Ok(Applied::applied_to(
            self.root,
            self.before,
            states,
            last,
            counts,
        )?)
    }

    /// Apply the records of `agents` to every table of `state`. Returns the agents with a table that cannot be
    /// opened. Nobody can read it then either, and the next start tries again.
    fn apply(
        &self,
        state: &State,
        agents: &[&str],
        twins: &Twins,
        closed: &mut Closed,
    ) -> Result<BTreeSet<String>, EngineError> {
        let mut left = BTreeSet::new();
        let taken = |agent: &str| {
            let taken = self.records.agents.get(agent);
            taken.filter(|_| agents.contains(&agent))
        };
        for (agent, path) in &state.agents {
            self.cancel.check()?;
            if let Some(taken) = taken(agent) {
                let store = match Store::open(path, OpenMode::ReadWrite, None) {
                    Err(error) if opens_for_nobody(&error) => {
                        left.insert(agent.clone());
                        continue;
                    }
                    store => store?,
                };
                let ids = taken.of_table(agent, &store.closable()?, twins);
                (self.close)(&store, &ids)?;
                closed.extend(ids.into_iter().map(|id| (agent.clone(), id)));
            }
        }
        for path in &state.shared {
            self.cancel.check()?;
            match in_pool(path, &taken, self.close) {
                Err(error) if opens_for_nobody(&error) => {
                    left.extend(agents.iter().map(|agent| (*agent).to_owned()));
                }
                gone => closed.extend(gone?),
            }
        }
        if !left.is_empty() {
            crate::rpc::diagnostics::degraded("store", "deletions-wait-in-unreadable-table");
        }
        for agent in agents {
            self.cancel.check()?;
            if let Some(taken) = taken(agent) {
                taken.release_imports(self.base, agent)?;
            }
        }
        Ok(left)
    }
}

/// Whether a table that refuses to open like this does so for its readers as well, now and later.
fn opens_for_nobody(error: &StoreError) -> bool {
    matches!(
        error,
        StoreError::Corrupt | StoreError::NewerSchema | StoreError::UntrustedPath
    )
}

/// Close the copies in one shared pool that their agents took away.
fn in_pool<'a>(
    path: &Path,
    taken: &dyn Fn(&str) -> Option<&'a Taken>,
    close: Close<'_>,
) -> Result<Closed, StoreError> {
    let store = Store::open_shared_write(path)?;
    let cards = store.closable()?;
    let here: HashSet<_> = cards.iter().map(|card| card.id.as_str()).collect();
    let gone = cards.iter().filter_map(|card| {
        let (agent, source) = card.source.as_ref()?;
        let gone = taken(agent)?.takes_copy(card, source, &here);
        gone.then(|| (agent.clone(), card.id.clone()))
    });
    let gone: Closed = gone.collect();
    let ids: Vec<_> = gone.iter().map(|(_, id)| id.clone()).collect();
    close(&store, &ids)?;
    Ok(gone)
}

impl Taken {
    /// Which cards of the agent's own table are to be closed.
    fn of_table(&self, agent: &str, cards: &[Closable], twins: &Twins) -> Vec<String> {
        let private = self.withdrawals.iter();
        let private: Vec<_> = private.filter(|it| it.place == Place::Private).collect();
        let deleted = self.deletions.iter().flat_map(|deletion| &deletion.cards);
        let named: HashSet<&str> = deleted
            .chain(private.iter().map(|it| &it.memory_id))
            .map(String::as_str)
            .collect();
        let earlier = self.deletions.iter().flat_map(|deletion| &deletion.earlier);
        let mut earlier: HashSet<&str> = earlier
            .chain(private.iter().flat_map(|it| &it.previous_versions))
            .map(String::as_str)
            .collect();
        // Records of older versions do not name what the card replaced. It stands in the card, if this state
        // has it.
        let by_id: HashMap<_, _> = cards.iter().map(|card| (card.id.as_str(), card)).collect();
        let mut open: Vec<_> = named.iter().filter_map(|id| by_id.get(id)).collect();
        let mut seen: HashSet<&str> = HashSet::new();
        while let Some(card) = open.pop() {
            for id in &card.earlier {
                let before = by_id.get(id.as_str());
                if let Some(before) = before.filter(|before| before.owner == card.owner) {
                    if seen.insert(id) {
                        earlier.insert(id);
                        open.push(before);
                    }
                }
            }
        }
        let mut words: HashMap<String, Vec<&Deletion>> = HashMap::new();
        for deletion in &self.deletions {
            if let Some(print) = deletion.words() {
                words.entry(print).or_default().push(deletion);
            }
        }
        let is_twin = |card: &Closable| {
            let context = TombstoneContext {
                agent_id: agent,
                scope: &card.scope,
                workspace_identity: &card.workspace,
                owner_user_id: &card.owner,
            };
            !words.is_empty()
                && fingerprints(&card.text)
                    .iter()
                    .filter_map(|print| words.get(print))
                    .flatten()
                    .any(|it| {
                        it.takes_twin(&card.id, card.written_at, context, twins.stayed(&card.id))
                    })
        };
        let gone = cards.iter().filter(|card| {
            let id = card.id.as_str();
            if named.contains(id) {
                return !card.is_deleted();
            }
            card.is_live() && (earlier.contains(id) || is_twin(card))
        });
        gone.map(|card| card.id.clone()).collect()
    }

    /// Whether a copy that this agent made of its card `source` is to be closed. `here` are the cards of
    /// the pool. A record that was taken over from a plugin can name the copy itself.
    fn takes_copy(&self, card: &Closable, source: &str, here: &HashSet<&str>) -> bool {
        let withdrawn = |id: &str| {
            let mut copies = self.withdrawals.iter();
            copies.find(|it| it.place == Place::Shared && it.memory_id == id)
        };
        let mut next = withdrawn(&card.id);
        // A copy that was replaced stays as long as the pool has none in its place.
        let mut steps = 0;
        while let Some(copy) = next {
            match &copy.replaced_by {
                None => return !card.is_deleted(),
                Some(by) if here.contains(by.as_str()) => return !card.is_deleted(),
                Some(by) if steps < self.withdrawals.len() => next = withdrawn(by),
                Some(_) => break,
            }
            steps += 1;
        }
        card.is_live()
            && self.deletions.iter().any(|deletion| {
                deletion.cards.contains(&card.id)
                    || deletion.takes_copy(source, &card.scope, &card.owner)
            })
    }

    /// An import that was undone is undone in the list of imports too, or the note could never be imported
    /// again.
    fn release_imports(&self, base: &Path, agent: &str) -> Result<(), StoreError> {
        let undone = self.withdrawals.iter();
        let undone = undone.filter_map(|it| Some((it, it.import_run_id.as_ref()?)));
        let undone: Vec<_> = undone.collect();
        if undone.is_empty() {
            return Ok(());
        }
        let ledger = ImportLedger::new(base);
        let imported = ledger.load(agent)?.by_card_id;
        for (withdrawal, run) in undone {
            let card = JsString::from(withdrawal.memory_id.as_str());
            if let Some(receipt) = imported.get(&card) {
                let at = withdrawal.at_ms().unwrap_or_default();
                let line = Json::Object(vec![
                    ("kind".into(), Json::String("unimported".into())),
                    ("idempotencyKey".into(), Json::String(receipt.key.clone())),
                    ("cardId".into(), Json::String(card)),
                    ("importRunId".into(), Json::String(run.as_str().into())),
                    ("at".into(), Json::Number(at.to_string())),
                ]);
                ledger.append(agent, &line)?;
            }
        }
        Ok(())
    }
}
