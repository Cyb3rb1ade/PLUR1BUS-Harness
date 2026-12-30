//! The one check that applies origin and confidentiality to rows the request ACL let through (RS2-3).
//!
//! Recall, warm-up, comparison, `memory.list` and `memory.show` all ask one [`OriginFilter`] per
//! request. It never grants anything: a caller hands over a row only after lifecycle, ACL and deletion
//! mask, and a row those refuse is neither classified nor counted (R3).
//!
//! What it decides about a card, after plugin 7.29.3 `applyContextWeighting` and the rulings of the
//! controller, the stricter answer where they differ:
//!
//! - A card of the asking chat stays as it is (R4; the weight for unaddressed group messages is RS2-8).
//! - A card of another chat stays back unless a model or a person judged it banal and neither the
//!   current rules nor an imported verdict object (R5, R11).
//! - In a group or channel that judgment must be a current one of the Harness. A stored `llm` column is
//!   an earlier model's word and does not count there (R6, O6). An asking chat that is not known may be
//!   a group, so it is held to the same.
//! - What passes is ranked down by [`weight`] and at most [`MAX_FOREIGN`] such cards stay (R7).
//!
//! Two modes, per [`Surface`]. `shadow` (the default) changes no answer and logs what `active` would
//! have done to it. `active` applies the check as soon as one private or shared table of the request
//! carries origin columns. A plugin's columns put all tables under it: a card that no table can say
//! anything about has an unknown origin there and stays back. Where only the Harness's own columns are
//! there, the check applies to the cards written since they are, and an older card is served as before
//! ([`OriginFilter::applies_to_silent`], O1). Where no table has such columns nothing is applied. There is
//! no `off`.
//!
//! The read lock of R-Ü9-5 is not touched by either mode: it refuses a table with plugin columns before
//! anything here runs. One word opens it, for recall alone (RS2-11a): `recall` at `imported`. The lock asks
//! the check of the request ([`OriginFilter::open_imported`]) and hands the same check on to the reader,
//! so nothing is read from such a table without it. It opens for a person who writes in a proved direct
//! chat, and from then on this request is checked as in `active`, only stricter: no card of another chat
//! is released, whoever judged it. A request without a plugin's table is answered as in `shadow`.
//!
//! In `active` a withheld card is as good as absent. A search goes on past it ([`OriginFilter::fetch`]),
//! up to 2000 rows; behind more withheld cards than that, cards of this chat can be missing. Beside a
//! plugin's table, where only this chat is served, a search asks the table for the rows of this chat
//! alone ([`OriginFilter::written_here`]), so other chats neither take time nor hide a card. A card
//! gets the strictest answer over all rows with its id, live or not, in every table of the request that
//! has plugin columns, and over the judgments of its shared copies. An imported verdict holds for everything made from the card it names, along the
//! predecessors and originals of all these rows.
//!
//! A message that is stored as a whole leaves its chat only if each of its parts may ([`super::parts`]).
//!
//! The log line holds the surface, the mode and counts. No id, no text, no chat.

use super::sensitivity::{self, Card, ImportedVerdicts, Origins, SensitivityColumns};
use super::{
    accounts::ChatAccounts, parts::Message, relation, ChatKind, OwnerDirect, Relation, RequestChat,
    RowOrigin,
};
use crate::{
    capture::row_defaults::schema_defaults,
    context::RequestContext,
    contract::{MemoryRow, StoreError},
    recall::{acl, lifecycle::is_recall_entry_live, tombstone_mask::TombstoneMask},
    store::{
        directory::TrustedDirectory, filter::WrittenIn, lance::chat_evidence,
        plugin_columns::OriginColumns, Store,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError},
};

/// Most cards of other chats in one answer (R7, the plugin's `maxForeignPerBlock`).
pub(crate) const MAX_FOREIGN: usize = 5;
/// The verdict file is an id and a word per line; more than this is not one.
const MAX_VERDICT_BYTES: u64 = 64 * 1024 * 1024;
/// Private wrapper field that carries a verdict from the table pipeline to the merged ranking.
const MARK: &str = "_origin";

/// How much a released card of another chat counts (R7). `unknown` takes the strictest weight, not the
/// plugin's 0.5, so that a doubt about the origin never pays.
fn weight(relation: Relation) -> f64 {
    match relation {
        Relation::SameChat => 1.0,
        Relation::GroupInDirect => 0.85,
        Relation::OtherGroup => 0.5,
        Relation::ForeignDirect | Relation::Unknown => 0.35,
    }
}

/// A read path. Comparison counts as recall: it must select what recall selects.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Surface {
    Recall,
    Warm,
    List,
    Show,
    /// Forget, correct, share and the proposals (RS2-7f). Asked in `active` only.
    Change,
}

impl Surface {
    fn as_str(self) -> &'static str {
        match self {
            Self::Recall => "recall",
            Self::Warm => "warm",
            Self::List => "list",
            Self::Show => "show",
            Self::Change => "change",
        }
    }
}

/// Whether a decision is applied or only counted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Mode {
    Shadow,
    Active,
}

impl Mode {
    /// `recall.contextWeighting`: the surface's own word, else `mode`, else shadow. The configuration
    /// schema refuses other words; one that arrives anyway is read as the stricter mode. `imported` is
    /// `shadow` until [`OriginFilter::open_imported`].
    fn resolve(config: &Value, surface: Surface) -> Self {
        if asks_for_imported(config, surface) {
            return Self::Shadow;
        }
        let word = [surface.as_str(), "mode"]
            .into_iter()
            .map(|key| &config[key])
            .find(|value| !value.is_null());
        match word.map(Value::as_str) {
            None | Some(Some("shadow")) => Self::Shadow,
            Some(_) => Self::Active,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Shadow => "shadow",
            Self::Active => "active",
        }
    }
}

/// Whether tables that a plugin wrote are to be read here. A word of recall alone: neither `mode` nor
/// another surface has it.
fn asks_for_imported(config: &Value, surface: Surface) -> bool {
    surface == Surface::Recall && config[surface.as_str()] == "imported"
}

/// What the rules say about one card.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Outcome {
    /// Made in the asking chat.
    SameChat,
    /// Of another chat, judged banal: stays, ranked down, under the cap.
    Released,
    /// Of another chat and judged personal or confidential, or not readable.
    Private,
    /// Of another chat, and nobody has judged it.
    Unjudged,
    /// Of another chat, read where the judgments there are do not count: in a group, or in a table a
    /// plugin wrote.
    NotCurrent,
}

/// The decision about one card in one request.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Verdict {
    outcome: Outcome,
    weight: f64,
    /// Applied, not only counted.
    enforced: bool,
}

impl Verdict {
    /// Whether the read path may keep the card.
    pub(crate) fn keeps(self) -> bool {
        !self.enforced || matches!(self.outcome, Outcome::SameChat | Outcome::Released)
    }

    /// The stricter of two answers about one card.
    fn stricter(self, other: Self) -> Self {
        let rank = |verdict: &Self| match verdict.outcome {
            Outcome::SameChat => 0,
            Outcome::Released => 1,
            Outcome::NotCurrent | Outcome::Unjudged => 2,
            Outcome::Private => 3,
        };
        if (rank(&other), -other.weight) > (rank(&self), -self.weight) {
            other
        } else {
            self
        }
    }

    /// Whether the card takes one of the places for other chats.
    pub(crate) fn foreign(self) -> bool {
        self.enforced && self.outcome != Outcome::SameChat
    }
}

/// One ranked card with the score it was found with, if it was found by score.
pub(crate) struct Ranked<T> {
    pub item: T,
    pub score: Option<f64>,
    pub verdict: Verdict,
}

/// What an answer lost, or would have lost.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct Counts {
    same: usize,
    released: usize,
    downweighted: usize,
    private: usize,
    unjudged: usize,
    not_current: usize,
    capped: usize,
}

impl Counts {
    fn note(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::SameChat => self.same += 1,
            Outcome::Released => {}
            Outcome::Private => self.private += 1,
            Outcome::Unjudged => self.unjudged += 1,
            Outcome::NotCurrent => self.not_current += 1,
        }
    }
}

/// Which card in which table, with a digest of the content that was judged.
type Key = (PathBuf, String, [u8; 32]);

fn key(store: &Store, row: &MemoryRow) -> Key {
    let mut digest = Sha256::new();
    digest.update((row.text.len() as u64).to_le_bytes());
    digest.update(row.text.as_bytes());
    digest.update(row.summary.as_bytes());
    (
        store.location().to_owned(),
        row.id.clone(),
        digest.finalize().into(),
    )
}

/// Rows a caller refuses for reasons of its own. The check never judges or counts them (R3).
#[derive(Default)]
pub(crate) struct Refused<'a> {
    pub context: Option<&'a RequestContext>,
    pub mask: Option<&'a TombstoneMask>,
    /// The request clock and valid time, where a dead row is to count as refused.
    pub live_at: Option<(i64, Option<i64>)>,
    /// Take refused rows out as well, instead of leaving them to the caller.
    pub drop: bool,
}

impl Refused<'_> {
    fn refuses(&self, row: &MemoryRow) -> Result<bool, StoreError> {
        if self
            .live_at
            .is_some_and(|(now, valid_at)| !is_recall_entry_live(row, now, valid_at))
            || self
                .context
                .is_some_and(|context| acl::allowed(row, context).is_err())
        {
            return Ok(true);
        }
        self.mask.map_or(Ok(false), |mask| mask.masks(row))
    }
}

/// What one round of a search brought.
pub(crate) struct Batch<T> {
    /// The hits in their order.
    pub items: Vec<T>,
    /// The table holds no further hits.
    pub exhausted: bool,
    /// Whatever follows is worse than the caller takes.
    pub beyond: bool,
}

/// How far a search goes on past withheld cards, whatever number the caller wants. It starts with at
/// least the first number of rows, takes four times as much each round and ends with the second.
const FETCH_START: usize = 40;
const FETCH_ROWS: usize = 2_000;
/// How many earlier versions and originals of one card are looked at for a verdict.
const LINEAGE: usize = 64;

/// The latest time a card of a table was stored at that both this store and the one it was taken from have.
/// A card that is not newer was there before the Harness had the table. By the place of the table.
pub(crate) type TakenOver = BTreeMap<PathBuf, f64>;

/// Asks the host for the proof that this chat is that of the agent's owner.
type AskOwner = Box<dyn Fn(&RequestChat) -> Option<OwnerDirect> + Send + Sync>;

/// The private and shared tables of one request, in which one card may lie more than once. `None` when
/// one is there and cannot be opened: it could hold a stricter copy, so `active` then serves nothing.
pub(crate) type RequestTables = Option<Vec<Arc<Store>>>;

/// A row with the id of a judged card or of its original.
pub(super) struct Version {
    /// The table it lies in.
    table: Arc<Path>,
    /// Its table says where cards come from, and the row is not older than these columns.
    speaks: bool,
    pub(super) row: Arc<Value>,
}
impl Version {
    pub(super) fn new(table: Arc<Path>, columns: OriginColumns, row: Arc<Value>) -> Self {
        let speaks = match columns {
            OriginColumns::Absent => false,
            OriginColumns::Own => !chat_evidence::before_origin(&row),
            OriginColumns::Plugin => true,
        };
        Self { table, speaks, row }
    }

    /// What it says about its chat, if it says anything.
    pub(super) fn origin(&self) -> Option<RowOrigin> {
        self.speaks.then(|| RowOrigin::from_json_row(&self.row))
    }
}
/// All rows with an id, in every table of a request.
pub(super) type Versions = HashMap<String, Vec<Version>>;

fn read_versions(
    versions: &mut Versions,
    tables: &[(&Store, OriginColumns)],
    ids: &[&str],
) -> Result<(), StoreError> {
    for &(table, columns) in tables {
        let place = Arc::<Path>::from(table.location());
        for row in table.versions(ids)? {
            let id = row["id"].as_str().ok_or(StoreError::Corrupt)?.to_owned();
            let version = Version::new(place.clone(), columns, Arc::new(row));
            versions.entry(id).or_default().push(version);
        }
    }
    Ok(())
}

/// The way back from one released card over what it was made from.
struct Chain {
    /// The place of the card among the judged ones.
    card: usize,
    seen: HashSet<String>,
    next: Vec<String>,
}

impl Chain {
    fn new<'a>(card: usize, id: &str, next: impl Iterator<Item = &'a str>) -> Self {
        Self {
            card,
            seen: HashSet::from([id.to_owned()]),
            next: distinct(next),
        }
    }
}

/// Several copies of one version name one predecessor.
fn distinct<'a>(ids: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut ids = ids.map(str::to_owned).collect::<Vec<_>>();
    ids.sort();
    ids.dedup();
    ids
}

/// The check of one request. Decisions are kept for its lifetime, so every stage of a recall sees one
/// answer per card and asks the tables once.
pub struct OriginFilter {
    request: RequestChat,
    surface: Surface,
    mode: Mode,
    /// Whether this request may ask for the table of a plugin, by its setting and by who asks where.
    may_open_imported: bool,
    /// Serve the cards of the asking chat and no other. Set with the table of a plugin open.
    own_chat_only: bool,
    base: PathBuf,
    /// `None` inside: the file is there and cannot be read.
    imported: OnceLock<Option<ImportedVerdicts>>,
    known: Mutex<HashMap<Key, Verdict>>,
    sources: OnceLock<RequestTables>,
    /// Who added the origin columns of each table, asked once per request.
    tables: Mutex<HashMap<PathBuf, OriginColumns>>,
    /// [`Self::written_here`] of each table, asked once per request.
    written: Mutex<HashMap<PathBuf, Option<Arc<WrittenIn>>>>,
    /// Which tables of a plugin have cards that are known to be from before the takeover.
    taken_over: TakenOver,
    ask_owner: Option<AskOwner>,
    /// What was asked, once and only when a card needs it.
    owner: OnceLock<Option<OwnerDirect>>,
}

impl OriginFilter {
    /// For one request. `config` is the engine configuration as JSON, `base` the store base.
    pub(crate) fn new(
        context: &RequestContext,
        surface: Surface,
        config: &Value,
        base: &Path,
    ) -> Self {
        let config = &config["recall"]["contextWeighting"];
        let request = RequestChat::from_request(context);
        // The kind of a chat is known only if it is proved.
        let person_writes = request.kind() == ChatKind::Direct
            && context.origin_wire() == "user"
            && !context.background();
        let mut filter = Self::asked_by(request, surface, Mode::resolve(config, surface), base);
        filter.may_open_imported = person_writes && asks_for_imported(config, surface);
        filter
    }

    /// Ask to read tables that a plugin wrote. After a yes the check is applied to this request, and
    /// only the cards of the asking chat pass. After a no nothing has changed.
    pub(crate) fn open_imported(&mut self) -> bool {
        if self.may_open_imported {
            self.mode = Mode::Active;
            self.own_chat_only = true;
            // Here and nowhere else: only beside a plugin's table does a name stand for a bot.
            match ChatAccounts::read(&self.base) {
                Ok(Some(accounts)) => self.request.also_under(&accounts),
                Ok(None) => {}
                Err(_) => crate::rpc::diagnostics::degraded("recall", "chat-accounts-unusable"),
            }
        }
        self.may_open_imported
    }

    /// Whether [`Self::open_imported`] would say yes.
    pub(crate) fn may_open_imported(&self) -> bool {
        self.may_open_imported
    }

    /// Whether only what certainly is from the asking chat may be served. A text that names no card,
    /// or holds more than one, is not.
    pub(crate) fn own_chat_only(&self) -> bool {
        self.own_chat_only
    }

    /// For [`super::forecast`]: how a chat would be answered where the check is applied.
    pub(super) fn in_active(request: RequestChat, base: &Path) -> Self {
        Self::asked_by(request, Surface::List, Mode::Active, base)
    }

    /// For [`super::forecast`]: how recall answers a direct chat beside a plugin's table.
    pub(super) fn in_imported(request: RequestChat, base: &Path) -> Self {
        let mut filter = Self::asked_by(request, Surface::Recall, Mode::Active, base);
        filter.own_chat_only = true;
        filter
    }

    fn asked_by(request: RequestChat, surface: Surface, mode: Mode, base: &Path) -> Self {
        Self {
            request,
            surface,
            mode,
            may_open_imported: false,
            own_chat_only: false,
            base: base.to_owned(),
            imported: OnceLock::new(),
            known: Mutex::default(),
            sources: OnceLock::new(),
            tables: Mutex::default(),
            written: Mutex::default(),
            taken_over: TakenOver::new(),
            ask_owner: None,
            owner: OnceLock::new(),
        }
    }

    /// Which cards are known to be from before the takeover of their table, and how to prove whose chat this
    /// is. Without either, a card that names no chat is of an unknown one.
    pub(crate) fn owner_from(
        &mut self,
        taken_over: TakenOver,
        context: &RequestContext,
        owner: impl Fn() -> Option<String> + Send + Sync + 'static,
    ) {
        let context = context.clone();
        self.taken_over = taken_over;
        self.ask_owner = Some(Box::new(move |chat| {
            OwnerDirect::ask(&context, chat, &owner)
        }));
    }

    fn owner(&self) -> Option<&OwnerDirect> {
        let ask = || self.ask_owner.as_ref()?(&self.request);
        self.owner.get_or_init(ask).as_ref()
    }

    /// The same check, but it only counts.
    pub(crate) fn counting(mut self) -> Self {
        self.mode = Mode::Shadow;
        self
    }

    fn known(&self) -> MutexGuard<'_, HashMap<Key, Verdict>> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the check is applied to this surface, not only counted.
    pub(crate) fn is_active(&self) -> bool {
        self.mode == Mode::Active
    }

    pub(crate) fn surface(&self) -> Surface {
        self.surface
    }

    /// Whether a card was held back from this request so far.
    pub(crate) fn withholds(&self) -> bool {
        self.known().values().any(|verdict| !verdict.keeps())
    }

    /// Whether a text was certainly said in the asking chat, by the rule the cards follow.
    pub(crate) fn same_chat(&self, row: &RowOrigin) -> bool {
        relation(row, &self.request, None) == Relation::SameChat
    }

    /// Read the imported verdicts now, where the check is applied. They are read when a card needs them,
    /// and a file that cannot be read is logged; an entry that must not tell whether there was a card
    /// asks for them first.
    pub(crate) fn read_verdicts_first(&self) {
        if self.is_active() {
            let _ = self.imported();
        }
    }

    /// Name the tables of this request. Until this call a table answers for itself alone.
    pub(crate) fn attach(&self, sources: RequestTables) {
        // The first call wins; an entry leases its tables once.
        let _ = self.sources.set(sources);
    }

    fn columns_of(&self, store: &Store) -> Result<OriginColumns, StoreError> {
        let mut tables = self.tables.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = tables.get(store.location()) {
            return Ok(*known);
        }
        let columns = store.origin_columns_now()?;
        tables.insert(store.location().to_owned(), columns);
        Ok(columns)
    }

    /// Beside a plugin's table: which rows of this table a search is to look at. All others stay back
    /// whatever else is known about their cards, because a card gets the strictest answer over its rows
    /// and each row that says something has to say this chat. It lets nothing out: every card a search
    /// brings is judged as before.
    ///
    /// Which texts say this chat, [`Self::relation_of`] decides, the same that judges a card. It is asked
    /// about every text that occurs in the table, so there is no second set of rules for the ways a chat
    /// is written.
    ///
    /// `None` leaves a search as it is: where cards of other chats can be served, and in a table without
    /// the columns, which cannot tell its rows apart. In a table of the Harness a row from before the
    /// columns says nothing, and a copy of its card elsewhere may still say this chat, so such rows are
    /// looked at.
    pub(crate) fn written_here(&self, store: &Store) -> Result<Option<Arc<WrittenIn>>, StoreError> {
        if !self.own_chat_only {
            return Ok(None);
        }
        let columns = self.columns_of(store)?;
        let mut written = self.written.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = written.get(store.location()) {
            return Ok(known.clone());
        }
        let texts = match columns {
            OriginColumns::Absent => None,
            OriginColumns::Own | OriginColumns::Plugin => store.chats_written()?,
        };
        let here = texts.map(|texts| {
            let (mut keys, mut origins) = (BTreeSet::new(), BTreeSet::new());
            let mut here = WrittenIn {
                unstamped: columns == OriginColumns::Own,
                ..WrittenIn::default()
            };
            // Which of the cards without a key are old enough is told by each of them.
            let legacy = self.taken_over.contains_key(store.location());
            for (key, origin) in texts {
                let said = RowOrigin::from_json_row(&json!({"sessionKey":key,"origin":origin}));
                if self.relation_of(&said) == Relation::SameChat
                    || (legacy && said.says_direct_only() && self.owner().is_some())
                {
                    here.without_origin |= origin.is_none();
                    here.unstamped |= key.is_none();
                    keys.extend(key);
                    origins.extend(origin);
                }
            }
            here.session_keys = keys.into_iter().collect();
            here.origins = origins.into_iter().collect();
            Arc::new(here)
        });
        written.insert(store.location().to_owned(), here.clone());
        Ok(here)
    }

    /// The other tables of the request, each with who added its origin columns.
    fn others(&self, store: &Store) -> Result<Vec<(&Store, OriginColumns)>, StoreError> {
        let sources = match self.sources.get() {
            Some(Some(sources)) => sources.as_slice(),
            Some(None) => return Err(StoreError::Unavailable),
            None => &[],
        };
        let mut others: Vec<(&Store, OriginColumns)> = Vec::new();
        for other in sources {
            if other.location() != store.location()
                && !others
                    .iter()
                    .any(|(known, _)| known.location() == other.location())
            {
                others.push((other, self.columns_of(other)?));
            }
        }
        Ok(others)
    }

    /// Whether a card of this table can be withheld in this request: one table with origin columns puts
    /// all of them under the check.
    fn applies_to(&self, store: &Store) -> Result<bool, StoreError> {
        let there = |columns: OriginColumns| columns != OriginColumns::Absent;
        Ok(self.mode == Mode::Active
            && (there(self.columns_of(store)?)
                || self
                    .others(store)?
                    .iter()
                    .any(|(_, columns)| there(*columns))))
    }

    /// Whether the check applies to a card no table says anything about: one from before the origin
    /// columns. The one place that decides it (O1, until the owner has): beside a plugin table it stays
    /// back as unknown, among the Harness's own tables it is served as before.
    fn applies_to_silent(&self, beside_plugin: bool) -> bool {
        self.mode == Mode::Active && beside_plugin
    }

    /// Search until `want` hits are left without the withheld ones, or the table, the caller's floor or
    /// the bounds end it. What comes back is what a table without the withheld cards would have given:
    /// they are gone before anything counts, traces or ranks them. Where nothing is withheld this is one
    /// read of `want`.
    pub(crate) fn fetch<T>(
        &self,
        store: &Store,
        want: usize,
        refused: &Refused<'_>,
        mut read: impl FnMut(usize) -> Result<Batch<T>, StoreError>,
        row: impl Fn(&T) -> Option<&MemoryRow>,
    ) -> Result<Vec<T>, StoreError> {
        if !self.applies_to(store)? {
            return Ok(read(want)?.items);
        }
        let mut limit = want.max(FETCH_START);
        loop {
            let batch = read(limit)?;
            let mut kept = self.without_withheld(store, refused, batch.items, &row)?;
            if kept.len() >= want || batch.exhausted || batch.beyond || limit >= FETCH_ROWS {
                kept.truncate(want);
                return Ok(kept);
            }
            limit = limit.saturating_mul(4).min(FETCH_ROWS);
        }
    }

    fn without_withheld<T>(
        &self,
        store: &Store,
        refused: &Refused<'_>,
        items: Vec<T>,
        row: impl Fn(&T) -> Option<&MemoryRow>,
    ) -> Result<Vec<T>, StoreError> {
        let mut judged = Vec::new();
        let mut stays = vec![true; items.len()];
        for (at, item) in items.iter().enumerate() {
            let Some(row) = row(item) else { continue };
            if refused.refuses(row)? {
                stays[at] = !refused.drop;
            } else {
                judged.push((at, row));
            }
        }
        let rows = judged.iter().map(|&(_, row)| row).collect::<Vec<_>>();
        for ((at, _), verdict) in judged.iter().zip(self.judge(store, &rows)?) {
            stays[*at] = verdict.keeps();
        }
        Ok(items
            .into_iter()
            .zip(stays)
            .filter_map(|(item, stays)| stays.then_some(item))
            .collect())
    }

    /// The ids among `rows` this chat may not know about. Empty where nothing is withheld.
    pub(crate) fn withheld(
        &self,
        store: &Store,
        rows: Vec<&MemoryRow>,
        refused: &Refused<'_>,
    ) -> Result<HashSet<String>, StoreError> {
        if !self.applies_to(store)? {
            return Ok(HashSet::new());
        }
        let mut asked = Vec::new();
        for row in rows {
            if !refused.refuses(row)? {
                asked.push(row);
            }
        }
        let verdicts = self.judge(store, &asked)?;
        Ok(asked
            .iter()
            .zip(verdicts)
            .filter(|(_, verdict)| !verdict.keeps())
            .map(|(row, _)| row.id.clone())
            .collect())
    }

    /// Decide about rows the ACL and the deletion mask let through, in their order.
    ///
    /// # Errors
    ///
    /// In `active`, a table that cannot be read. In `shadow` that is no error: nothing is applied, and
    /// the rows count as private.
    pub(crate) fn judge(
        &self,
        store: &Store,
        rows: &[&MemoryRow],
    ) -> Result<Vec<Verdict>, StoreError> {
        let keys = rows.iter().map(|row| key(store, row)).collect::<Vec<_>>();
        let open = {
            let known = self.known();
            (0..rows.len())
                .filter(|&at| !known.contains_key(&keys[at]))
                .collect::<Vec<_>>()
        };
        if !open.is_empty() {
            let asked = open.iter().map(|&at| rows[at]).collect::<Vec<_>>();
            // What cannot be read is an error in `active` and never turns into "not applied".
            let fresh = match (self.decide_all(store, &asked), self.mode) {
                (Ok(fresh), _) => fresh,
                (Err(error), Mode::Active) => return Err(error),
                (Err(_), Mode::Shadow) => asked
                    .iter()
                    .map(|row| self.decide(row, &Value::Null, false))
                    .collect(),
            };
            let mut known = self.known();
            for (&at, verdict) in open.iter().zip(fresh) {
                known.insert(keys[at].clone(), verdict);
            }
        }
        let known = self.known();
        // Every key was inserted above or found before; nothing removes one.
        keys.iter()
            .map(|key| known.get(key).copied().ok_or(StoreError::Corrupt))
            .collect()
    }

    /// The strictest answer over every row with the id of the card, in every table of the request, over
    /// its original and over all versions it was made from. A shared copy with an id of its own adds its
    /// judgment of the same text, not its chat: one from before RS2-7c has none, and sharing a card must
    /// not take it out of its chat.
    fn decide_all(&self, store: &Store, rows: &[&MemoryRow]) -> Result<Vec<Verdict>, StoreError> {
        // Asked after the rows were read: columns that came with them are never overlooked.
        let own_columns = store.origin_columns_now()?;
        let mut tables = self.others(store)?;
        tables.push((store, own_columns));
        let mut versions = Versions::new();
        if self.reads_columns(&tables) {
            let ids = rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>();
            read_versions(&mut versions, &tables, &ids)?;
            let originals = versions
                .values()
                .flatten()
                .filter_map(|version| version.row["sourceMemoryId"].as_str())
                .filter(|id| !id.is_empty() && !versions.contains_key(*id))
                .map(str::to_owned)
                .collect::<HashSet<_>>();
            let originals = originals.iter().map(String::as_str).collect::<Vec<_>>();
            read_versions(&mut versions, &tables, &originals)?;
        }
        self.decide_over(store, own_columns, &tables, &versions, rows)
    }

    /// Whether what the tables say about the origin of a card is read at all. Counting in shadow is not
    /// worth reading the engine's own tables once more for (R-RS27-7).
    fn reads_columns(&self, tables: &[(&Store, OriginColumns)]) -> bool {
        tables.iter().any(|(_, columns)| match columns {
            OriginColumns::Absent => false,
            OriginColumns::Own => self.mode == Mode::Active,
            OriginColumns::Plugin => true,
        })
    }

    /// The rules themselves, over what was read: `versions` holds at least every row with the id of a
    /// card or of its original in `tables`, one of which is `store`, the table the cards were read from.
    pub(super) fn decide_over(
        &self,
        store: &Store,
        own_columns: OriginColumns,
        tables: &[(&Store, OriginColumns)],
        versions: &Versions,
        rows: &[&MemoryRow],
    ) -> Result<Vec<Verdict>, StoreError> {
        let enforced = self.mode == Mode::Active;
        let plugin = |(_, columns): &(&Store, OriginColumns)| *columns == OriginColumns::Plugin;
        let silent = self.applies_to_silent(tables.iter().any(plugin));
        // What the `origin` of a card from before the columns says is not evidence: group cards were
        // stored as `dm` (F2).
        let unknown = |row: &MemoryRow| self.decide(row, &Value::Null, silent);
        if !self.reads_columns(tables) {
            return Ok(rows.iter().map(|row| unknown(row)).collect());
        }

        let mut verdicts = Vec::with_capacity(rows.len());
        let mut chains = Vec::new();
        for (at, row) in rows.iter().enumerate() {
            let copies = versions.get(&row.id).map_or(&[][..], Vec::as_slice);
            let originals = copies
                .iter()
                .filter_map(|copy| versions.get(copy.row["sourceMemoryId"].as_str()?))
                .flatten();
            let mut verdict: Option<Verdict> = None;
            let mut hear = |said: &RowOrigin, columns: &Value| {
                let heard = self.decide_about(row, said, columns, enforced);
                verdict = Some(verdict.map_or(heard, |known| known.stricter(heard)));
            };
            // The row the caller holds is gone or has another content by now: its columns are not known.
            if own_columns != OriginColumns::Absent
                && !copies.iter().any(|copy| {
                    *copy.table == *store.location() && chat_evidence::same_content(&copy.row, row)
                })
            {
                hear(&RowOrigin::from_json_row(&Value::Null), &Value::Null);
            }
            for copy in copies.iter().chain(originals).filter(|copy| copy.speaks) {
                if chat_evidence::same_content(&copy.row, row) {
                    hear(&self.said_by(copy), &copy.row);
                } else {
                    // The chat is that of the card. The judgment is about another text.
                    let mut columns = Value::clone(&copy.row);
                    columns["sensitivity"] = "".into();
                    columns["sensitivitySource"] = "".into();
                    hear(&self.said_by(copy), &columns);
                }
            }
            // No table says anything about the card.
            let verdict = verdict.unwrap_or_else(|| unknown(row));
            if verdict.outcome == Outcome::Released {
                let next = copies
                    .iter()
                    .flat_map(|copy| chat_evidence::made_from(&copy.row));
                chains.push(Chain::new(at, &row.id, next));
            }
            verdicts.push(verdict);
        }
        for (at, outcome) in self.held_back_in_part(tables, versions, rows, &chains)? {
            let part = Verdict {
                outcome,
                ..verdicts[at]
            };
            verdicts[at] = verdicts[at].stricter(part);
        }
        chains.retain(|chain| verdicts[chain.card].outcome == Outcome::Released);
        let family = |chain: &Chain| {
            let mut family = chain.next.clone();
            family.push(rows[chain.card].id.clone());
            family
        };
        let originals = chains.iter().flat_map(family).collect::<HashSet<_>>();
        let originals = originals.iter().map(String::as_str).collect::<Vec<_>>();
        let mut shared = Vec::new();
        let speaking = |(_, columns): &&(&Store, OriginColumns)| *columns != OriginColumns::Absent;
        for (table, _) in tables.iter().filter(speaking) {
            shared.extend(table.copies_of(&originals)?);
        }
        if !shared.is_empty() {
            chains.retain(|chain| {
                let (row, family) = (rows[chain.card], family(chain));
                let strict = shared.iter().any(|copy| {
                    family.iter().any(|id| copy["sourceMemoryId"] == **id)
                        && chat_evidence::same_content(copy, row)
                        && self.release(row, copy) == Outcome::Private
                });
                if strict {
                    verdicts[chain.card].outcome = Outcome::Private;
                }
                !strict
            });
        }
        let tables = tables.iter().map(|(table, _)| *table).collect::<Vec<_>>();
        for at in self.objected(&tables, chains)? {
            verdicts[at].outcome = Outcome::Private;
        }
        Ok(verdicts)
    }

    /// The cards that hold a whole message of which a part is held back, each with why. `released` are those
    /// that would leave their chat so far. A part is asked about like a card of its own.
    fn held_back_in_part(
        &self,
        tables: &[(&Store, OriginColumns)],
        versions: &Versions,
        rows: &[&MemoryRow],
        released: &[Chain],
    ) -> Result<Vec<(usize, Outcome)>, StoreError> {
        let mut wholes = Vec::new();
        for card in released.iter().map(|chain| chain.card) {
            let copies = versions.get(&rows[card].id).into_iter().flatten();
            let originals = copies
                .clone()
                .filter_map(|copy| versions.get(copy.row["sourceMemoryId"].as_str()?))
                .flatten();
            let messages = copies.chain(originals);
            wholes.extend(messages.filter_map(|copy| Some((card, Message::whole(&copy.row)?))));
        }
        if wholes.is_empty() {
            return Ok(Vec::new());
        }
        let messages = || wholes.iter().map(|(_, message)| message);
        let known = |id: &&str| !id.is_empty();
        let turns = distinct(messages().map(|message| &*message.turn).filter(known));
        let messages = distinct(messages().map(|message| &*message.id).filter(known));
        let mut held = Vec::new();
        for (table, _) in tables {
            for part in table.parts_of(&turns, &messages)? {
                let outcome = self.release(&super::forecast::card(&part), &part);
                if outcome != Outcome::Released {
                    let of = wholes.iter().filter(|(_, message)| message.has(&part));
                    held.extend(of.map(|(card, _)| (*card, outcome)));
                }
            }
        }
        Ok(held)
    }

    /// The chains in which an imported verdict about anything the card was made from keeps it back,
    /// however many versions ago. A version that is gone, a loop and a chain beyond [`LINEAGE`] could
    /// hide one, so they count as one. Without imported verdicts there is nothing to look for. All
    /// chains go back one step at a time together, so a step is one query per table.
    fn objected(&self, tables: &[&Store], mut open: Vec<Chain>) -> Result<Vec<usize>, StoreError> {
        if open.is_empty() {
            return Ok(Vec::new());
        }
        // `release` lets no card go without a readable file, so this never refuses anything today.
        let Some(imported) = self.imported() else {
            return Err(StoreError::Unavailable);
        };
        if imported.is_empty() {
            return Ok(Vec::new());
        }
        let mut objected = Vec::new();
        let mut known: HashMap<String, Vec<String>> = HashMap::new();
        while !open.is_empty() {
            open.retain_mut(|chain| {
                let stop = chain.next.iter().any(|id| imported.objects_to(id))
                    || !chain.next.iter().all(|id| chain.seen.insert(id.clone()))
                    || chain.seen.len() > LINEAGE;
                if stop {
                    objected.push(chain.card);
                }
                !stop && !chain.next.is_empty()
            });
            let ask = open
                .iter()
                .flat_map(|chain| &chain.next)
                .filter(|id| !known.contains_key(*id))
                .map(String::to_owned)
                .collect::<HashSet<_>>();
            let ask = ask.iter().map(String::as_str).collect::<Vec<_>>();
            for table in tables {
                for (id, from) in table.made_from(&ask)? {
                    known.entry(id).or_default().extend(from);
                }
            }
            open.retain_mut(|chain| {
                let Some(earlier) = chain
                    .next
                    .iter()
                    .map(|id| known.get(id))
                    .collect::<Option<Vec<_>>>()
                else {
                    objected.push(chain.card);
                    return false;
                };
                chain.next = distinct(earlier.into_iter().flatten().map(String::as_str));
                true
            });
        }
        Ok(objected)
    }

    /// Whether a single card may be read here (R14): the same rules without the cap.
    pub(crate) fn keeps(&self, store: &Store, row: &MemoryRow) -> Result<bool, StoreError> {
        Ok(self.judge(store, &[row])?.iter().all(|v| v.keeps()))
    }

    /// Ask the tables about an id without a card as about a card that is held back, so that the time an
    /// answer takes does not tell the two apart. The answer itself does not depend on it.
    pub(crate) fn ask_in_vain(&self, store: &Store, id: &str) {
        let mut nothing = schema_defaults(Vec::new());
        nothing.id = id.to_owned();
        let _ = self.judge(store, &[&nothing]);
    }

    /// Whether a text made from these cards may be read here: only if every one of them may
    /// (RS2-7e). A card that no table of the request has, or that the ACL refuses, says nothing about
    /// its chat, so it counts as withheld, and so does a text that names no card.
    pub(crate) fn keeps_all(
        &self,
        ids: &[&str],
        context: &RequestContext,
    ) -> Result<bool, StoreError> {
        if !self.is_active() {
            return Ok(true);
        }
        let tables = match self.sources.get() {
            Some(Some(tables)) => tables.as_slice(),
            Some(None) => return Err(StoreError::Unavailable),
            None => &[],
        };
        let Some(first) = tables.first() else {
            return Ok(false);
        };
        if !self.applies_to(first)? {
            return Ok(true);
        }
        // What this request judged already needs no second look: a verdict is the strictest over all its
        // tables, and only a card the ACL let through has one.
        let mut found = HashSet::new();
        for ((_, id, _), verdict) in self.known().iter() {
            if ids.contains(&id.as_str()) {
                if !verdict.keeps() {
                    return Ok(false);
                }
                found.insert(id.clone());
            }
        }
        let open = ids.iter().filter(|id| !found.contains(**id));
        let open = open.copied().collect::<Vec<_>>();
        for table in tables {
            let rows = table.get_many(&open)?;
            let rows = rows
                .values()
                .filter(|row| acl::allowed(row, context).is_ok())
                .collect::<Vec<_>>();
            if self.judge(table, &rows)?.iter().any(|v| !v.keeps()) {
                return Ok(false);
            }
            found.extend(rows.into_iter().map(|row| row.id.clone()));
        }
        Ok(!ids.is_empty() && ids.iter().all(|id| found.contains(*id)))
    }

    /// What a row says about its chat, and whether it is from before the takeover of its table.
    fn said_by(&self, version: &Version) -> RowOrigin {
        let said = RowOrigin::from_json_row(&version.row);
        let person = match &version.row["ownerUserId"] {
            Value::Null => Some(""),
            person => person.as_str(),
        };
        let until = self.taken_over.get(&*version.table);
        let stored = version.row["createdAt"].as_f64();
        match (until, stored, person) {
            (Some(until), Some(stored), Some(person)) if stored > 0. && stored <= *until => {
                said.before_takeover(person)
            }
            _ => said,
        }
    }

    /// How what a row says about its chat relates to the one that asks.
    fn relation_of(&self, said: &RowOrigin) -> Relation {
        let owner = said.asks_whose_chat().then(|| self.owner()).flatten();
        relation(said, &self.request, owner)
    }

    fn decide(&self, row: &MemoryRow, columns: &Value, enforced: bool) -> Verdict {
        self.decide_about(row, &RowOrigin::from_json_row(columns), columns, enforced)
    }

    /// `said` is what is known about the chat, `columns` holds the judgment.
    fn decide_about(
        &self,
        row: &MemoryRow,
        said: &RowOrigin,
        columns: &Value,
        enforced: bool,
    ) -> Verdict {
        let relation = self.relation_of(said);
        Verdict {
            outcome: if relation == Relation::SameChat {
                Outcome::SameChat
            } else if self.own_chat_only {
                // The one place that decides it (RS2-11a): beside a plugin's table no judgment lets a
                // card out of its chat, so none is asked for.
                Outcome::NotCurrent
            } else {
                self.release(row, columns)
            },
            weight: weight(relation),
            enforced,
        }
    }

    /// Whether a card may leave its chat for this one.
    fn release(&self, row: &MemoryRow, columns: &Value) -> Outcome {
        let card = Card {
            id: &row.id,
            text: &row.text,
            summary: (!row.summary.is_empty()).then_some(row.summary.as_str()),
        };
        let stored = SensitivityColumns::from_json_row(columns);
        // Rules and imported verdicts only tighten, so they are not asked about a card that stays anyway.
        let judged = sensitivity::judged(stored, &card, None);
        if !judged.may_leave_chat() {
            return if judged.origins() == Origins::default() {
                Outcome::Unjudged
            } else {
                Outcome::Private
            };
        }
        let current = judged.origins().model || judged.origins().manual;
        if self.request.kind() != ChatKind::Direct && !current {
            return Outcome::NotCurrent;
        }
        let Some(imported) = self.imported() else {
            return Outcome::Private;
        };
        // A shared copy and a corrected card have ids of their own; a verdict about what they were made
        // from holds for them too. `objected` goes on from here.
        let made_from = [
            columns["sourceMemoryId"].as_str().unwrap_or_default(),
            row.previous_version.as_str(),
        ];
        if !sensitivity::effective(stored, &card, None, Some(imported)).may_leave_chat()
            || made_from.iter().any(|id| imported.objects_to(id))
        {
            return Outcome::Private;
        }
        Outcome::Released
    }

    /// The plugin's sidecar verdicts (R-RS2-l), read once and only when a card would otherwise leave.
    fn imported(&self) -> Option<&ImportedVerdicts> {
        self.imported
            .get_or_init(|| {
                let read = read_verdicts(&self.base, MAX_VERDICT_BYTES);
                if read.is_err() {
                    crate::rpc::diagnostics::degraded("recall", "imported-verdicts-unreadable");
                }
                read.ok()
            })
            .as_ref()
    }

    /// The verdict of a judged row as a wrapper field. A row this filter never saw has none, and
    /// [`Self::settle_wrappers`] treats that as the strictest case.
    pub(crate) fn mark(&self, store: &Store, row: &MemoryRow, wrapper: &mut Value) {
        if let Some(verdict) = self.known().get(&key(store, row)) {
            wrapper[MARK] = json!(verdict);
        }
    }

    /// Whether anything is applied in this request so far.
    pub(crate) fn enforces(&self) -> bool {
        self.mode == Mode::Active && self.known().values().any(|verdict| verdict.enforced)
    }

    /// The last step of an answer: weights, order and cap where the check is applied, then the log line.
    pub(crate) fn settle<T>(&self, items: Vec<Ranked<T>>) -> Vec<Ranked<T>> {
        let (kept, mut counts) = match self.mode {
            Mode::Active => rank(items, |verdict| verdict.enforced),
            Mode::Shadow => {
                let shadow = items
                    .iter()
                    .map(|item| Ranked {
                        item: (),
                        score: item.score,
                        verdict: item.verdict,
                    })
                    .collect();
                (items, rank(shadow, |_| true).1)
            }
        };
        if self.mode == Mode::Active {
            // Every withheld card once, wherever it was dropped.
            (counts.private, counts.unjudged, counts.not_current) = (0, 0, 0);
            for verdict in self.known().values().filter(|v| !v.keeps()) {
                counts.note(verdict.outcome);
            }
        }
        self.report(counts);
        kept
    }

    /// The log line of a path that has no ranking of its own.
    pub(crate) fn settle_judged(&self) {
        let mut counts = Counts::default();
        for verdict in self.known().values() {
            if self.mode == Mode::Shadow || verdict.enforced {
                counts.note(verdict.outcome);
                counts.released += usize::from(verdict.outcome == Outcome::Released);
            }
        }
        self.report(counts);
    }

    /// [`Self::settle`] over the `{entry, score, rerankScore}` wrappers of a merged recall. In `active`
    /// a wrapper without a verdict is dropped: a source of hits that went around the filter serves
    /// nothing.
    pub(crate) fn settle_wrappers(&self, wrappers: &mut Vec<Value>) {
        let mut items = Vec::with_capacity(wrappers.len());
        for mut item in std::mem::take(wrappers) {
            let mark = item.as_object_mut().and_then(|fields| fields.remove(MARK));
            let verdict = mark
                .and_then(|mark| serde_json::from_value(mark).ok())
                .unwrap_or(Verdict {
                    outcome: Outcome::Private,
                    weight: 0.0,
                    enforced: self.mode == Mode::Active,
                });
            let score = ["rerankScore", "score"]
                .iter()
                .find_map(|name| item[*name].as_f64().filter(|score| score.is_finite()));
            items.push(Ranked {
                item,
                score,
                verdict,
            });
        }
        *wrappers = self
            .settle(items)
            .into_iter()
            .map(|ranked| {
                let mut item = ranked.item;
                if ranked.verdict.foreign() {
                    // The budget and the renderer read these two; both must see the lowered score.
                    if let Some(score) = ranked.score {
                        if item["rerankScore"].is_number() {
                            item["rerankScore"] = json!(score);
                        }
                        item["score"] = json!(score);
                    }
                }
                item
            })
            .collect();
    }

    fn report(&self, counts: Counts) {
        if counts == Counts::default() {
            return;
        }
        let line = format!(
            "recall origin: surface={} mode={} chat={} same={} released={} downweighted={} private={} unjudged={} notCurrent={} capped={}",
            self.surface.as_str(),
            self.mode.as_str(),
            self.request.kind().as_str(),
            counts.same,
            counts.released,
            counts.downweighted,
            counts.private,
            counts.unjudged,
            counts.not_current,
            counts.capped,
        );
        log::info!("{line}");
        #[cfg(test)]
        reports::push(line);
    }
}

/// Whether recall applies the check with this configuration, for a source that holds no cards.
pub(crate) fn recall_is_active(config: &Value) -> bool {
    Mode::resolve(&config["recall"]["contextWeighting"], Surface::Recall) == Mode::Active
}

/// Whether a `{entry, score}` wrapper holds a card of another chat to which the check is applied.
pub(crate) fn is_foreign(wrapper: &Value) -> bool {
    Verdict::deserialize(&wrapper[MARK]).is_ok_and(Verdict::foreign)
}

/// Lower a score by a weight below one. A negative score (cosine, some rerankers) times a small weight
/// would rise, so its distance from zero grows instead.
fn lowered(score: f64, weight: f64) -> f64 {
    if score < 0.0 {
        score * (2.0 - weight)
    } else {
        score * weight
    }
}

/// Weight, order and cap of one source, for a caller that merges several and calls
/// [`OriginFilter::settle`] at the end. The input scores are the found ones, not lowered ones.
pub(crate) fn places<T>(items: &[Ranked<T>]) -> Vec<usize> {
    let numbered = items
        .iter()
        .enumerate()
        .map(|(at, item)| Ranked {
            item: at,
            score: item.score,
            verdict: item.verdict,
        })
        .collect();
    rank(numbered, |verdict| verdict.enforced)
        .0
        .into_iter()
        .map(|item| item.item)
        .collect()
}

/// Weight, order and cap (R7). `applies` says for which cards; the others keep score and place among
/// equals and take no place of the cap. This is where a withheld card leaves a list or a merged recall.
/// A list in which the check applies to no card comes back as it was.
fn rank<T>(items: Vec<Ranked<T>>, applies: impl Fn(Verdict) -> bool) -> (Vec<Ranked<T>>, Counts) {
    let mut counts = Counts::default();
    if !items.iter().any(|item| applies(item.verdict)) {
        return (items, counts);
    }
    let mut weighed = Vec::with_capacity(items.len());
    for mut item in items {
        if applies(item.verdict) {
            counts.note(item.verdict.outcome);
            match item.verdict.outcome {
                Outcome::SameChat => {}
                Outcome::Released => {
                    counts.downweighted += 1;
                    item.score = item.score.map(|score| lowered(score, item.verdict.weight));
                }
                _ => continue,
            }
        }
        weighed.push(item);
    }
    let score = |item: &Ranked<T>| item.score.unwrap_or(f64::NEG_INFINITY);
    // Stable: equal scores keep their order.
    weighed.sort_by(|a, b| score(b).partial_cmp(&score(a)).unwrap_or(Ordering::Equal));
    weighed.retain(|item| {
        if !applies(item.verdict) || item.verdict.outcome != Outcome::Released {
            return true;
        }
        if counts.released == MAX_FOREIGN {
            counts.capped += 1;
            return false;
        }
        counts.released += 1;
        true
    });
    (weighed, counts)
}

/// `{base}/_sensitivity/verdicts.jsonl`. No such file is no verdict; every other failure is an error.
fn read_verdicts(base: &Path, limit: u64) -> Result<ImportedVerdicts, StoreError> {
    let open = || {
        TrustedDirectory::open(base)?
            .open_child("_sensitivity")?
            .open_file("verdicts.jsonl")
    };
    let file = match open() {
        Ok(file) => file,
        Err(StoreError::Io {
            kind: std::io::ErrorKind::NotFound,
        }) => return Ok(ImportedVerdicts::default()),
        Err(error) => return Err(error),
    };
    let mut content = String::new();
    file.take(limit + 1).read_to_string(&mut content)?;
    if content.len() as u64 > limit {
        return Err(StoreError::Corrupt);
    }
    let read = ImportedVerdicts::from_jsonl(&content);
    if read.unreadable_lines() != 0 {
        log::info!(
            "recall origin: {} imported verdict lines name no card",
            read.unreadable_lines()
        );
    }
    Ok(read)
}

/// The log lines of this thread, for tests of what a request reports.
#[cfg(test)]
pub(crate) mod reports {
    use std::cell::RefCell;

    thread_local! {
        static LINES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) fn push(line: String) {
        LINES.with_borrow_mut(|lines| lines.push(line));
    }

    pub(crate) fn take() -> Vec<String> {
        LINES.take()
    }
}

#[cfg(test)]
#[path = "filter_tests.rs"]
mod tests;
