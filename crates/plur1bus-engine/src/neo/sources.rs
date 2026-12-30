//! The one way to the messages in the Neo journals, for everything that uses what they say:
//! dreams, jobs, the prelude, curation and the embedding drain.
//!
//! `forget` leaves the journals alone and names the message of a card in its tombstone
//! (`refs.neo`, [`super::forgotten_source`]). A reader gets no row of such a message, and none
//! that was derived from it. The rows stay where they are: without the tombstone they are
//! back.
//!
//! What a tombstone names is matched exactly: the turn, or for a turn that came later its run,
//! role and beginning. A tombstone without these references (an earlier version, the Node
//! plugin) hides the messages whose whole text is the forgotten one, and one whose search
//! failed (`open`) also those that begin like it. A person or a role that a tombstone names is
//! never exceeded; what it does not name excludes nobody. That wider rule is for the time
//! until the references are found later ([`super::forgotten_later`]), and for those of which
//! that search is not sure (`wide`).
//!
//! Writers that compare, cap or move rows need all of them. They read the files themselves;
//! `sources_tests.rs` lists each such place with its reason.
use super::{
    capture_journal::CaptureJournal,
    derived_fields::text,
    dream_sources::private,
    forgotten_source::message_key,
    journal_io,
    merged::RecordKind,
    merged_order::{field, string},
};
use crate::{
    capture::pipeline::strip_media_leading,
    context::RequestContext,
    contract::{AgentContext, Cancel, EngineError, Principal, StoreError},
    store::{
        directory::TrustedDirectory,
        tombstone::{
            self, content_fingerprint, tombstone_blocks_capture, unreadable, TombstoneContext,
            TombstoneRegistry,
        },
    },
    text::{js::JsString, json::TolerantJsonValue as Json},
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::SystemTime,
};

/// What the tombstones of one agent say about messages.
#[derive(Debug, Default)]
pub(super) struct Gone {
    /// The turns of forgotten messages.
    turns: HashSet<JsString>,
    /// Behavior cards that name no turn.
    derived: HashSet<JsString>,
    /// Run, role and beginning of a message, for a turn that came after the tombstone; with
    /// the persons.
    later: HashMap<(String, String, String), Vec<String>>,
    /// Role and beginning, where the search failed; with the persons.
    alike: HashMap<(String, String), Vec<String>>,
    /// The fingerprint of the whole text, where no message is named; with the person and the
    /// roles, as far as they are known.
    texts: HashMap<String, Vec<(String, Vec<String>)>>,
    /// The texts a capture refuses to store again as a private card.
    refused: HashSet<String>,
}

pub(super) fn name(row: &Json, key: &str) -> String {
    match field(row, key) {
        Some(Json::String(value)) => value.to_utf8_lossy(),
        _ => String::new(),
    }
}
pub(super) fn list<'a>(row: &'a Json, key: &str) -> &'a [Json] {
    match field(row, key) {
        Some(Json::Array(items)) => items,
        _ => &[],
    }
}
/// What is not known excludes nobody.
pub(super) fn may_be(one: &str, other: &str) -> bool {
    one.is_empty() || other.is_empty() || one == other
}
/// A binding of a row, which is at its root, in its visibility or in its origin.
fn bound(row: &Json, key: &str) -> String {
    let nested = ["visibility", "origin"]
        .iter()
        .filter_map(|name| field(row, name));
    std::iter::once(row)
        .chain(nested)
        .map(|node| name(node, key))
        .find(|value| !value.is_empty())
        .unwrap_or_default()
}

impl Gone {
    pub(super) fn of(rows: &[Json], agent: &str) -> Self {
        let private = TombstoneContext {
            agent_id: agent,
            scope: "agent-private",
            workspace_identity: "",
            owner_user_id: "",
        };
        let mut gone = Self::default();
        let mut seen = HashSet::new();
        for (attempt, row) in tombstone::blocking(rows) {
            let fingerprint = name(row, "contentFingerprint");
            if name(row, "status") == "committed" && tombstone_blocks_capture(row, private) {
                gone.refused.insert(fingerprint.clone());
            }
            // A later record of the same deletion replaces what the first one refers to.
            if seen.insert(attempt) {
                gone.add(row, fingerprint);
            }
        }
        gone
    }

    fn add(&mut self, row: &Json, fingerprint: String) {
        // Whom the plugin names nobody can say here, and what is not known excludes nobody.
        let owner = match tombstone::adopted(row) {
            true => String::new(),
            false => name(row, "ownerUserId"),
        };
        let refs = field(row, "refs").and_then(|refs| field(refs, "neo"));
        let refs = refs.unwrap_or(&Json::Null);
        let found = matches!(name(refs, "match").as_str(), "run" | "text" | "none");
        // The whole message goes, whatever `extent` says. A tombstone that takes only a part
        // of its message would be told apart here, and nowhere else.
        let turns = list(refs, "turns").iter();
        self.turns
            .extend(turns.filter_map(|turn| field(turn, "id")).map(string));
        self.derived
            .extend(list(refs, "derived").iter().map(string));
        let mut roles = Vec::new();
        for source in list(refs, "sources") {
            let (role, key) = (name(source, "role"), name(source, "messageKey"));
            if !found {
                let alike = (role.clone(), key.clone());
                self.alike.entry(alike).or_default().push(owner.clone());
                roles.push(role.clone());
            }
            let later = (name(source, "runId"), role, key);
            self.later.entry(later).or_default().push(owner.clone());
        }
        if !found && !fingerprint.is_empty() {
            let texts = self.texts.entry(fingerprint).or_default();
            texts.push((owner, roles));
        }
    }

    pub(super) fn hides(&self, message: &Message<'_>) -> bool {
        if message.ids().any(|id| self.turns.contains(id)) {
            return true;
        }
        // An episode tells of its turns in other words.
        if matches!(message.kind, RecordKind::Episodes) {
            return false;
        }
        message.id().is_some_and(|id| self.derived.contains(id))
            || self.names_later(message)
            || self.reads_alike(message)
    }

    fn names_later(&self, message: &Message<'_>) -> bool {
        let run = message
            .context
            .map(|context| name(context, "runId"))
            .unwrap_or_default();
        !run.is_empty()
            && !self.later.is_empty()
            && self
                .later
                .get(&(run, message.role(), message.key()))
                .is_some_and(|owners| message.is_of(owners))
    }

    fn reads_alike(&self, message: &Message<'_>) -> bool {
        let role = message.role();
        if !self.alike.is_empty() {
            let key = message.key();
            let mut alike = self.alike.iter();
            if alike.any(|((of, begins), owners)| {
                *begins == key && may_be(of, &role) && message.is_of(owners)
            }) {
                return true;
            }
        }
        !self.texts.is_empty()
            && message.fingerprints().iter().any(|fingerprint| {
                self.texts.get(fingerprint).is_some_and(|cards| {
                    cards.iter().any(|(owner, roles)| {
                        may_be(owner, &message.owner)
                            && (roles.is_empty() || roles.iter().any(|of| may_be(of, &role)))
                    })
                })
            })
    }
}

/// A journal row that holds a message, or what was derived from one.
pub(super) struct Message<'a> {
    kind: RecordKind,
    row: &'a Json,
    context: Option<&'a Json>,
    owner: String,
}
impl<'a> Message<'a> {
    /// `None` for rows that hold no message. Dreams are made from messages and do not name
    /// them all; graph and patterns name cards, which recall checks itself.
    pub(super) fn of(kind: RecordKind, row: &'a Json) -> Option<Self> {
        match kind {
            RecordKind::Turns
            | RecordKind::Candidates
            | RecordKind::Reactions
            | RecordKind::Behavior
            | RecordKind::Episodes => Some(Self {
                kind,
                row,
                context: field(row, "captureContext"),
                owner: bound(row, "ownerUserId"),
            }),
            RecordKind::EmbeddingQueue
            | RecordKind::Dreams
            | RecordKind::Graph
            | RecordKind::Patterns => None,
        }
    }
    pub(super) fn agent(&self) -> String {
        bound(self.row, "agentId")
    }
    fn id(&self) -> Option<&'a JsString> {
        match field(self.row, "id") {
            Some(Json::String(id)) => Some(id),
            _ => None,
        }
    }
    /// The turn itself, or the turns it was derived from.
    fn ids(&self) -> impl Iterator<Item = &'a JsString> {
        let origin = field(self.row, "origin").unwrap_or(&Json::Null);
        let told = match self.kind {
            RecordKind::Episodes => list(self.row, "memoryIds"),
            _ => &[],
        };
        [field(self.row, "id"), field(self.row, "turnId")]
            .into_iter()
            .flatten()
            .chain(list(self.row, "sourceTurnIds"))
            .chain(list(origin, "sourceTurnIds"))
            .chain(told)
            .filter_map(|id| match id {
                Json::String(id) => Some(id),
                _ => None,
            })
    }
    fn role(&self) -> String {
        let nested = |key| field(self.row, key).map(|node| name(node, "role"));
        match self.kind {
            // Only what a person says is a reaction.
            RecordKind::Reactions | RecordKind::Behavior => "user".into(),
            RecordKind::Turns => name(self.row, "role"),
            _ => nested("captureContext")
                .filter(|role| !role.is_empty())
                .or_else(|| nested("origin"))
                .unwrap_or_default(),
        }
    }
    fn content(&self) -> String {
        statement(self.kind, self.row).to_utf8_lossy()
    }
    /// How the message begins. A derived row has it from its turn: its own text is shortened.
    pub(super) fn key(&self) -> String {
        self.context
            .map(|context| name(context, "messageKey"))
            .filter(|key| !key.is_empty())
            .unwrap_or_else(|| message_key(&self.content()))
    }
    /// The card of a message leaves out a media marker at its beginning, the turn does not.
    pub(super) fn fingerprints(&self) -> Vec<String> {
        let content = self.content();
        let marked = strip_media_leading(&content);
        let mut texts = vec![content.as_str()];
        if marked != content {
            texts.push(marked);
        }
        let texts = texts.into_iter().filter(|text| !text.is_empty());
        texts.map(content_fingerprint).collect()
    }
    fn is_of(&self, owners: &[String]) -> bool {
        owners.iter().any(|owner| may_be(owner, &self.owner))
    }
}

/// What a row says.
pub(super) fn statement(kind: RecordKind, row: &Json) -> JsString {
    let keys: &[&str] = match kind {
        RecordKind::Reactions => &["evidence"],
        _ => &["statement", "content"],
    };
    keys.iter()
        .filter_map(|key| field(row, key))
        .find(|value| super::merged_order::truthy(value))
        .map(string)
        .unwrap_or_default()
}

/// The deletions on record, of every agent: the plugin's journals let the agents of a
/// workspace read each other's messages. A snapshot; `refreshed` takes the next one.
#[derive(Clone, Debug)]
pub struct Forgotten {
    from: Option<(PathBuf, String)>,
    /// By agent; `None` for a record that cannot be read, which hides that agent's rows.
    agents: Vec<(String, Option<Arc<Gone>>)>,
}

impl Forgotten {
    /// Where no deletions are recorded.
    #[must_use]
    pub const fn none() -> Self {
        Self {
            from: None,
            agents: Vec::new(),
        }
    }

    /// The record beside this store base, for a reader that works for `agent`.
    ///
    /// # Errors
    ///
    /// The agent's own record or the list of all records cannot be read.
    pub fn read(base: &Path, agent: &str) -> Result<Self, StoreError> {
        let own = gone(base, agent).map_err(|error| unreadable(&error))?;
        let mut agents = vec![(agent.to_owned(), Some(own))];
        for other in tombstone::registry_owners(base)? {
            if other != agent {
                let read = gone(base, &other).ok();
                agents.push((other, read));
            }
        }
        Ok(Self {
            from: Some((base.to_owned(), agent.to_owned())),
            agents,
        })
    }

    /// The record as it is now.
    pub(crate) fn refreshed(&self) -> Result<Self, StoreError> {
        match &self.from {
            Some((base, agent)) => Self::read(base, agent),
            None => Ok(self.clone()),
        }
    }

    /// Whether this row holds a forgotten message or was derived from one.
    pub(crate) fn hides(&self, kind: RecordKind, row: &Json) -> bool {
        let Some(message) = Message::of(kind, row) else {
            return false;
        };
        let agent = bound(row, "agentId");
        self.agents
            .iter()
            .filter(|(of, _)| may_be(of, &agent))
            .any(|(_, gone)| gone.as_ref().is_none_or(|gone| gone.hides(&message)))
    }

    /// Whether a capture of `agent` refuses to store what this row says, as a private card.
    pub(crate) fn refuses(&self, agent: &str, kind: RecordKind, row: &Json) -> bool {
        let gone = self.agents.iter().find(|(of, _)| of == agent);
        let Some((_, Some(gone))) = gone else {
            return false;
        };
        !gone.refused.is_empty()
            && Message::of(kind, row).is_some_and(|message| {
                let texts = message.fingerprints();
                texts.iter().any(|text| gone.refused.contains(text))
            })
    }

    /// A record that holds these texts of `agent`.
    #[cfg(test)]
    pub(crate) fn of_texts(agent: &str, texts: &[String]) -> Self {
        let refused = texts.iter().map(|text| content_fingerprint(text)).collect();
        let gone = Gone {
            refused,
            ..Gone::default()
        };
        Self {
            from: None,
            agents: vec![(agent.to_owned(), Some(Arc::new(gone)))],
        }
    }
}

struct Held {
    file: PathBuf,
    stamp: Option<(SystemTime, u64)>,
    gone: Arc<Gone>,
}
/// As many registries as the registry's own cache holds.
const HELD: usize = 50;

/// One agent's record, read anew when the file changed.
fn gone(base: &Path, agent: &str) -> Result<Arc<Gone>, StoreError> {
    static CACHE: Mutex<Vec<Held>> = Mutex::new(Vec::new());
    let registry = TombstoneRegistry::new(base, agent)?;
    // Before the read: a record that is written in between is read again next time.
    let stamp = registry.stamp()?;
    let cache = || CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    {
        let mut cache = cache();
        if let Some(at) = cache.iter().position(|held| held.file == registry.path()) {
            let held = cache.remove(at);
            if held.stamp == stamp {
                let gone = held.gone.clone();
                cache.push(held);
                return Ok(gone);
            }
        }
    }
    let rows = registry.read(false)?;
    if rows.corrupt_lines != 0 {
        return Err(StoreError::Corrupt);
    }
    let gone = Arc::new(Gone::of(&rows.tombstones, agent));
    let mut cache = cache();
    cache.retain(|held| held.file != registry.path());
    if cache.len() >= HELD {
        cache.remove(0);
    }
    cache.push(Held {
        file: registry.path().to_owned(),
        stamp,
        gone: gone.clone(),
    });
    Ok(gone)
}

/// Why a job needs the workspace directory itself.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Raw {
    /// What the job published before and publishes now: dreams and patterns by their key.
    Publication,
}

/// The latest revision of a row decides for all of them: an earlier one is never left in its
/// place.
fn without_forgotten(
    forgotten: &Forgotten,
    kind: RecordKind,
    rows: &mut Vec<Json>,
) -> Result<(), StoreError> {
    let mut hidden: HashSet<JsString> = HashSet::new();
    for (id, row) in journal_io::latest_refs(rows)? {
        if forgotten.hides(kind, row) {
            hidden.insert(id);
        }
    }
    if !hidden.is_empty() {
        rows.retain(|row| journal_io::id(row).is_ok_and(|id| !hidden.contains(&id)));
    }
    Ok(())
}

/// The messages of one person in one workspace, without the forgotten ones.
pub(crate) struct Sources<'a> {
    dir: &'a TrustedDirectory,
    ctx: &'a RequestContext,
    cancel: &'a Cancel,
    forgotten: Forgotten,
}
impl<'a> Sources<'a> {
    /// The person's private rows of a journal, every revision in file order.
    pub(crate) fn rows(&self, kind: RecordKind) -> Result<Vec<Json>, EngineError> {
        let mut rows = self.with_forgotten(kind)?;
        without_forgotten(&self.forgotten, kind, &mut rows)?;
        Ok(rows)
    }
    fn with_forgotten(&self, kind: RecordKind) -> Result<Vec<Json>, EngineError> {
        let mut rows = journal_io::rows(self.dir, kind.file_name(), self.cancel)?;
        rows.retain(|row| private(row, self.ctx));
        self.cancel.check()?;
        Ok(rows)
    }
    /// Whether one of these messages of the person is forgotten. [`Self::rows`] does not have it
    /// then, but neither does it have one that was cut from the journal. Of that one only a
    /// deletion that names it knows.
    pub(super) fn forgot(&self, ids: &HashSet<JsString>) -> Result<bool, EngineError> {
        let rows = self.with_forgotten(RecordKind::Turns)?;
        let there = journal_io::latest_refs(&rows)?;
        let hides = |row: &Json| self.forgotten.hides(RecordKind::Turns, row);
        Ok(ids.iter().any(|id| match there.get(id) {
            Some(row) => hides(row),
            None => hides(&super::derived_fields::object(vec![
                ("id", Json::String(id.clone())),
                ("agentId", text(self.ctx.agent_id.as_str())),
                ("ownerUserId", text(&self.ctx.owner_user_id)),
            ])),
        }))
    }
    pub(crate) fn raw(&self, _why: Raw) -> &'a TrustedDirectory {
        self.dir
    }
}

impl CaptureJournal {
    /// [`Self::with_operation_reader`] for work that uses what the messages say.
    pub(crate) fn with_sources<T>(
        &self,
        principal: &Principal,
        agent: &AgentContext,
        expected: &RequestContext,
        cancel: &Cancel,
        extra: &dyn Fn() -> Result<(), EngineError>,
        action: impl FnOnce(
            &Sources<'_>,
            &dyn Fn() -> Result<(), EngineError>,
        ) -> Result<T, EngineError>,
    ) -> Result<T, EngineError> {
        self.with_operation_reader(principal, agent, expected, cancel, extra, |dir, check| {
            let sources = Sources {
                dir,
                ctx: expected,
                cancel,
                forgotten: self.forgotten(expected)?,
            };
            action(&sources, check)
        })
    }
}

/// What a row derived from this turn keeps of it, to be recognized when its turn is not named
/// ([`Gone::later`]). It never leaves the journals.
pub(super) fn trace(turn: &Json, run: &str) -> Json {
    let content = statement(RecordKind::Turns, turn).to_utf8_lossy();
    super::derived_fields::object(vec![
        ("runId", text(run)),
        ("role", text(&name(turn, "role"))),
        ("messageKey", text(&message_key(&content))),
    ])
}

#[cfg(test)]
#[path = "sources_tests.rs"]
mod tests;
