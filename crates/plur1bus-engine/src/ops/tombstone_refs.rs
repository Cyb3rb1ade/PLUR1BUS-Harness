//! Tombstones that do not name the message of their card get that made up for.
//!
//! Runs with the recovery pass: once after the start and then every hour. Each deletion is
//! looked for once, whatever comes of it; only one whose journal cannot be read waits for the
//! next run. The registry keeps every line it has: what was found is one more record of the
//! same deletion ([`crate::neo::forgotten_later`]).
//!
//! Then the diaries: an entry of a dream that goes with a deletion is taken out, if `forget`
//! could not do it, did not know of it yet, or a backup brought it back.
//!
//! And the copies of forgotten cards in the `KNOWLEDGE.md` of the workspace and of the persons, for the same
//! reasons ([`super::promoted_copy`]), and what is kept about their conflicts ([`super::conflict_evidence`]).
use super::{conflict_evidence::Files, promoted_copy, write::lineage};
use crate::{
    contract::{Cancel, EngineError, HostServices},
    jobs::dream_diary,
    neo::{
        forgotten_later::{card_id, unnamed, wants_message, Journals},
        forgotten_source::ForgottenSources,
    },
    recall::{lifecycle::is_recall_entry_live, namespaces::NamespaceStores},
    store::{
        tombstone::{registry_owners, TombstoneRegistry},
        Store,
    },
    text::json::TolerantJsonValue as Json,
};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant, SystemTime},
};

/// How many deletions are written at once, and how long the ones that are done wait for more.
const PART: usize = 50;
const PART_TIME: Duration = Duration::from_secs(10);

/// What one run did.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Run {
    /// Registries that were read, because they changed since nothing was missing in them.
    pub(crate) read: usize,
    pub(crate) parts: usize,
    pub(crate) written: usize,
    /// Deletions that are left for the next run.
    pub(crate) waiting: usize,
    /// The deletions that hide light dreams only because these are older: nobody knows when
    /// the message was said, nor which messages the dream used.
    pub(crate) guessed: usize,
}

pub(crate) struct MissingRefs {
    base: PathBuf,
    neo: ForgottenSources,
    stores: Arc<NamespaceStores>,
    /// The registries in which nothing is missing, as they were then.
    done: Mutex<HashMap<String, Option<(SystemTime, u64)>>>,
    /// Whose diaries and copies are looked after, and how they and the registry stood when that was done.
    host: Option<Arc<dyn HostServices>>,
    cleared: Mutex<HashMap<String, Cleared>>,
    copies: Mutex<HashMap<String, (Cleared, promoted_copy::Waits)>>,
    /// How the registries and the files about conflicts stood when nothing was left to take away.
    evidence: Mutex<Option<(Vec<Option<(SystemTime, u64)>>, Vec<PathBuf>)>>,
}
type Cleared = (Option<(SystemTime, u64)>, Vec<(PathBuf, SystemTime, u64)>);

impl MissingRefs {
    pub(crate) fn new(base: PathBuf, neo_root: PathBuf, stores: Arc<NamespaceStores>) -> Self {
        Self {
            base,
            neo: ForgottenSources::new(neo_root),
            stores,
            done: Mutex::default(),
            host: None,
            cleared: Mutex::default(),
            copies: Mutex::default(),
            evidence: Mutex::default(),
        }
    }

    pub(crate) fn with_diaries(mut self, host: Arc<dyn HostServices>) -> Self {
        self.host = Some(host);
        self
    }

    /// [`Self::make_up`] in the background, where only the log hears of what is left.
    pub(crate) fn run(&self, cancel: &Cancel) {
        let left = match self.make_up(cancel) {
            Ok(run) => {
                if run.guessed > 0 {
                    crate::rpc::diagnostics::degraded("neo", "dreams-hidden-by-their-time");
                }
                run.waiting > 0
            }
            Err(_) => !cancel.is_cancelled(),
        };
        if left {
            crate::rpc::diagnostics::degraded("neo", "forgotten-messages-not-all-named");
        }
        let (mut changed, mut left) = (0, false);
        let (mut changed_copies, mut left_copies) = (0, false);
        let mut agents = registry_owners(&self.base).unwrap_or_default();
        agents.sort();
        for agent in &agents {
            match self.clear_diaries(agent, cancel) {
                Ok(more) => changed += more,
                Err(_) => left |= !cancel.is_cancelled(),
            }
            match self.clear_copies(agent, cancel) {
                Ok((more, some_left)) => {
                    changed_copies += more;
                    left_copies |= some_left;
                }
                Err(_) => left_copies |= !cancel.is_cancelled(),
            }
        }
        if changed > 0 {
            crate::rpc::diagnostics::degraded("dream-diary", "changed-entries-kept");
        }
        if left {
            crate::rpc::diagnostics::degraded("dream-diary", "entries-not-taken-out");
        }
        if changed_copies > 0 {
            crate::rpc::diagnostics::degraded("knowledge", "changed-copies-kept");
        }
        if left_copies {
            crate::rpc::diagnostics::degraded("knowledge", "copies-not-taken-out");
        }
        let left = self.clear_evidence(&agents, cancel);
        if left.unwrap_or_else(|_| !cancel.is_cancelled()) {
            crate::rpc::diagnostics::degraded("conflicts", "evidence-not-taken-out");
        }
    }

    /// Take away what is kept about the conflicts of forgotten cards, if anything is new since the last time.
    /// Tells whether some is left.
    fn clear_evidence(&self, agents: &[String], cancel: &Cancel) -> Result<bool, EngineError> {
        let Some(host) = self.host.as_deref() else {
            return Ok(false);
        };
        cancel.check()?;
        let registry = |agent: &String| TombstoneRegistry::new(&self.base, agent);
        let stamp = |agent| registry(agent).and_then(|registry| registry.stamp());
        let stamps = agents.iter().map(|agent| stamp(agent).ok().flatten());
        let stamps = stamps.collect();
        let files = Files::of(host, &self.base, agents);
        let before = Some((stamps, files.stand()));
        let last = || self.evidence.lock().unwrap_or_else(PoisonError::into_inner);
        if *last() == before {
            return Ok(false);
        }
        let named = files.named(cancel)?;
        let (mut gone, mut unread) = (HashSet::new(), false);
        for agent in agents {
            // What cannot be read of one agent keeps nothing of the others back.
            let Ok(mut own) = registry(agent).and_then(|registry| registry.gone()) else {
                unread = true;
                continue;
            };
            let earlier = self.add_earlier_cards(host, agent, &named, &mut own, cancel);
            cancel.check()?;
            unread |= earlier.is_err();
            gone.extend(own);
        }
        let done = files.take_out(&gone, cancel)?;
        let left = done.left || unread;
        // What was taken away changes how it stands, so it is looked at once more. Nothing that came
        // meanwhile is missed.
        *last() = before.filter(|_| !left && done.removed == 0);
        Ok(left)
    }

    /// How many copies of this agent's forgotten cards somebody changed, if anything is new since the last
    /// time, and whether some are left.
    fn clear_copies(&self, agent: &str, cancel: &Cancel) -> Result<(usize, bool), EngineError> {
        let Some(host) = self.host.as_deref() else {
            return Ok((0, false));
        };
        cancel.check()?;
        let registry = TombstoneRegistry::new(&self.base, agent)?;
        let stamp = registry.stamp()?;
        let stand =
            || Ok::<Cleared, EngineError>((stamp, promoted_copy::stand(host, &self.base, agent)?));
        let before = stand()?;
        let copies = || self.copies.lock().unwrap_or_else(PoisonError::into_inner);
        let last = copies().get(agent).cloned();
        if let Some((_, waits)) = last.filter(|(stand, _)| *stand == before) {
            // What waits for somebody is not done, but it is not worth the whole search every hour either.
            if waits.for_nothing() || waits.still(&self.base, cancel) {
                return Ok((0, !waits.for_nothing()));
            }
        }
        let mut gone = registry.gone()?;
        let named = promoted_copy::named(host, &self.base, agent, cancel)?;
        self.add_earlier_cards(host, agent, &named, &mut gone, cancel)?;
        let reach = promoted_copy::Reach::Kept;
        let done = promoted_copy::take_out(host, &self.base, agent, &gone, reach, cancel)?;
        // A promotion that is written meanwhile changes the file, and it is looked at again.
        let after = if done.removed > 0 { stand()? } else { before };
        let left = done.unwritten || !done.waits.for_nothing();
        if done.unwritten {
            copies().remove(agent);
        } else {
            copies().insert(agent.to_owned(), (after, done.waits));
        }
        Ok((done.changed, left))
    }

    /// Add the cards that a forgotten one replaced or was merged from. They are looked for only where a file
    /// names a card that is neither forgotten nor alive.
    fn add_earlier_cards(
        &self,
        host: &dyn HostServices,
        agent: &str,
        named: &HashSet<String>,
        gone: &mut HashSet<String>,
        cancel: &Cancel,
    ) -> Result<(), EngineError> {
        let Some(store) = self.stores.existing_write_store(agent)? else {
            return Ok(());
        };
        let mut open = HashSet::new();
        let named: Vec<_> = named.difference(gone).map(String::as_str).collect();
        for (id, card) in store.get_many(&named)? {
            if !is_recall_entry_live(&card, host.now_ms(), None) {
                open.insert(id);
            }
        }
        let forgotten: Vec<_> = gone.iter().cloned().collect();
        for id in forgotten {
            if open.is_empty() {
                break;
            }
            cancel.check()?;
            if let Some(card) = store.get(&id)? {
                for earlier in lineage(&card, &store) {
                    if open.remove(&earlier.id) {
                        gone.insert(earlier.id);
                    }
                }
            }
        }
        Ok(())
    }

    /// How many entries of this agent somebody changed, if anything is new since the last time.
    fn clear_diaries(&self, agent: &str, cancel: &Cancel) -> Result<usize, EngineError> {
        let Some(host) = &self.host else {
            return Ok(0);
        };
        cancel.check()?;
        let registry = TombstoneRegistry::new(&self.base, agent)?;
        let stamp = registry.stamp()?;
        let stands = |diaries| Some((stamp, diaries));
        let before = stands(dream_diary::stand(host.as_ref(), agent)?);
        let cleared = || self.cleared.lock().unwrap_or_else(PoisonError::into_inner);
        if cleared().get(agent) == before.as_ref() {
            return Ok(0);
        }
        let done = self
            .neo
            .clear_diaries(host.as_ref(), &registry.gone()?, cancel)?;
        // A dream that is written meanwhile changes the file, and it is looked at again.
        let after = if done.removed > 0 {
            stands(dream_diary::stand(host.as_ref(), agent)?)
        } else {
            before
        };
        cleared().extend(after.map(|after| (agent.to_owned(), after)));
        Ok(done.changed)
    }

    pub(crate) fn make_up(&self, cancel: &Cancel) -> Result<Run, EngineError> {
        let mut run = Run::default();
        let mut journals = None;
        for agent in registry_owners(&self.base)? {
            if self.agent(&agent, &mut journals, &mut run, cancel).is_err() {
                cancel.check()?;
                // The other agents do not wait for this one.
                run.waiting += 1;
            }
        }
        Ok(run)
    }

    fn agent(
        &self,
        agent: &str,
        journals: &mut Option<Journals>,
        run: &mut Run,
        cancel: &Cancel,
    ) -> Result<(), EngineError> {
        cancel.check()?;
        let registry = TombstoneRegistry::new(&self.base, agent)?;
        // Before the read: a record that is written in between is read next time.
        let stamp = registry.stamp()?;
        if self.done().get(agent) == Some(&stamp) {
            return Ok(());
        }
        run.read += 1;
        let rows = registry.read(false)?;
        if rows.corrupt_lines != 0 {
            // It stops the writes of its agent and is reported there.
            return Ok(());
        }
        let missing = unnamed(&rows.tombstones);
        if missing.is_empty() {
            self.done().insert(agent.to_owned(), stamp);
            return Ok(());
        }
        if journals.is_none() {
            *journals = self.neo.journals(cancel)?;
        }
        let Some(journals) = journals else {
            return Ok(());
        };
        let search = Search {
            registry,
            store: self.stores.existing_write_store(agent)?,
            journals,
            cancel,
        };
        search.make_up(&missing, run)
    }

    fn done(&self) -> std::sync::MutexGuard<'_, HashMap<String, Option<(SystemTime, u64)>>> {
        self.done.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A deletion once more, with what was found.
#[derive(Default)]
struct Named {
    row: Option<Json>,
    /// Nothing has to be looked for again.
    whole: bool,
    /// Dreams were taken by their time alone.
    guessed: bool,
}

/// The deletions of one agent.
struct Search<'a> {
    registry: TombstoneRegistry,
    store: Option<Arc<Store>>,
    journals: &'a Journals,
    cancel: &'a Cancel,
}
impl Search<'_> {
    fn make_up(&self, missing: &[&Json], run: &mut Run) -> Result<(), EngineError> {
        let (mut part, mut since) = (Vec::new(), Instant::now());
        for row in missing {
            self.cancel.check()?;
            let named = self.named(row)?;
            run.waiting += usize::from(!named.whole);
            run.guessed += usize::from(named.guessed);
            part.extend(named.row);
            if part.len() >= PART || since.elapsed() >= PART_TIME {
                self.write(&mut part, run)?;
                since = Instant::now();
            }
        }
        self.write(&mut part, run)
    }

    fn named(&self, row: &Json) -> Result<Named, EngineError> {
        let card = match self.store.as_ref().map(|store| store.get(&card_id(row))) {
            Some(Ok(card)) => card,
            // It may be there, and it knows more than its tombstone.
            Some(Err(_)) => return Ok(Named::default()),
            None => None,
        };
        let cards = match (&card, &self.store) {
            (Some(card), Some(store)) => lineage(card, store),
            _ => Vec::new(),
        };
        let mut named = Named::default();
        if wants_message(row) {
            named.row = self.journals.name_message(row, &cards, self.cancel)?;
            if named.row.is_none() {
                return Ok(named);
            }
        }
        let base = named.row.as_ref().unwrap_or(row);
        let store = self.store.as_deref();
        if let Some((row, guessed)) = self
            .journals
            .name_dreams(base, &cards, store, self.cancel)?
        {
            named = Named {
                row: Some(row),
                whole: true,
                guessed,
            };
        }
        Ok(named)
    }

    fn write(&self, part: &mut Vec<Json>, run: &mut Run) -> Result<(), EngineError> {
        if part.is_empty() {
            return Ok(());
        }
        self.registry.append_all(part)?;
        run.parts += 1;
        run.written += part.len();
        part.clear();
        Ok(())
    }
}
