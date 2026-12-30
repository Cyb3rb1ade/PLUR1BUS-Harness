//! What a store would still show, and where, once the origin check is applied (RS2-7g).
//!
//! Read-only, and numbers only. Whether a card is kept is asked of [`OriginFilter`], for the chats the
//! card names and for a direct chat and a group in which no card was made. There are no rules of its own.
//!
//! A card is judged as a request of its own agent, person and workspace would be: over the agent's tables
//! below the root, in every namespace and generation, and the pools shared with that person and
//! workspace. A shared copy is judged in its pool alone, as an agent without the original sees it.

use super::{
    accounts::{self, ChatAccounts},
    filter::{Version, Versions},
    ChatKey, ChatKind, OriginFilter, RequestChat, RowOrigin,
};
use crate::{
    capture::row_defaults::schema_defaults,
    context::{user_pool_key, workspace_pool_key, WorkspaceAliases},
    contract::{EngineError, MemoryRow, StoreError},
    recall::{
        acl::{check_access, AclMemory, AclSubject},
        knowledge,
        lifecycle::is_recall_entry_live,
        tombstone_mask::TombstoneMask,
    },
    store::{plugin_columns::OriginColumns, OpenMode, Store},
    verify::inventory::{agent_tables, shared_tables},
};
use serde_json::{json, Value};
use std::{
    collections::{hash_map::Entry, BTreeMap, BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

/// Where a card says it was made.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Made {
    In(ChatKind),
    /// It is newer than the origin columns and names no chat, or none that is certain.
    Unknown,
    /// It is older than the origin columns, or its table has none.
    Before,
}

/// Where a card can be read.
#[derive(Debug)]
pub(crate) struct Seen {
    pub id: String,
    pub made: Made,
    /// It names a person.
    pub person: bool,
    /// It names a direct chat under a name for the account of its bot.
    pub account_name: bool,
    /// The direct chat it is from, where a name for its bot could be assigned (RS2-12c): recall would
    /// show it there beside a plugin's table.
    pub own_direct: Option<ChatKey>,
    pub whose: Whose,
    /// The chats it names in which it is kept.
    pub chats: Vec<ChatKey>,
    /// It is kept in every direct chat.
    pub direct: bool,
    /// It is kept in every group and channel.
    pub group: bool,
}

/// Whose card it is.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Whose {
    /// The agent whose table it lies in.
    pub agent: String,
    pub person: String,
    pub workspace: String,
    /// It is this agent's private card in this workspace, and every row with its ID says the same.
    pub alone: bool,
}

impl Seen {
    pub(crate) fn everywhere(&self) -> bool {
        self.direct && self.group
    }

    #[cfg(test)]
    pub(crate) fn seen_in(&self, chat: &RequestChat) -> bool {
        let elsewhere = if chat.kind() == ChatKind::Direct {
            self.direct
        } else {
            self.group
        };
        elsewhere || self.chats.contains(chat.chat())
    }
}

/// The cards of a table with their places in it, by the person and the workspace they name.
type ByOwner = BTreeMap<(String, String), Vec<(usize, MemoryRow)>>;

struct Table {
    store: Store,
    place: Arc<Path>,
    /// The name of its directory: the agent, or the key of the pool.
    name: String,
    columns: OriginColumns,
    rows: Vec<Arc<Value>>,
    by_id: HashMap<String, Vec<usize>>,
}

impl Table {
    fn read(path: &Path) -> Result<Self, StoreError> {
        let store = Store::open(path, OpenMode::ReadOnly, None)?;
        let rows = store.all_versions()?.into_iter().map(Arc::new);
        let rows = rows.collect::<Vec<_>>();
        // Asked after the rows were read, as the filter does.
        let columns = store.origin_columns_now()?;
        let mut by_id = HashMap::<String, Vec<usize>>::new();
        for (at, row) in rows.iter().enumerate() {
            let id = row["id"].as_str().ok_or(StoreError::Corrupt)?;
            by_id.entry(id.to_owned()).or_default().push(at);
        }
        Ok(Self {
            place: Arc::from(store.location()),
            name: path
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or(StoreError::InvalidInput)?
                .to_owned(),
            store,
            columns,
            rows,
            by_id,
        })
    }

    fn version(&self, at: usize) -> Version {
        Version::new(self.place.clone(), self.columns, self.rows[at].clone())
    }

    /// The live cards somebody can read, by the person and the workspace they name.
    fn cards(
        &self,
        agent: Option<&str>,
        mask: &TombstoneMask,
        now: i64,
    ) -> Result<ByOwner, StoreError> {
        let mut cards = ByOwner::new();
        for (at, value) in self.rows.iter().enumerate() {
            let row = card(value);
            let subject = AclSubject {
                agent_id: agent.unwrap_or(&row.agent_id).to_owned(),
                workspace_identity: row.workspace_key.clone(),
                user_principal: row.owner_user_id.clone(),
                former_principals: Vec::new(),
                aliases: Some(WorkspaceAliases::default()),
            };
            if is_recall_entry_live(&row, now, None)
                && check_access(Some(&subject), AclMemory::from_row(&row).as_ref()).is_ok()
                && !mask.masks(&row)?
            {
                let whose = (row.owner_user_id.clone(), row.workspace_key.clone());
                cards.entry(whose).or_default().push((at, row));
            }
        }
        Ok(cards)
    }
}

/// What the check, the lifecycle and the ACL read of a card. A column the table lacks has its default.
fn card(value: &Value) -> MemoryRow {
    let text = |name: &str| value[name].as_str().unwrap_or_default().to_owned();
    let mut row = schema_defaults(Vec::new());
    row.id = text("id");
    row.text = text("text");
    row.summary = text("summary");
    row.previous_version = text("previousVersion");
    row.status = text("status");
    row.epistemic_status = text("epistemicStatus");
    row.expires_at = value["expiresAt"]
        .as_number()
        .cloned()
        .unwrap_or_else(|| 0.into());
    row.agent_id = text("agentId");
    row.stored_by = text("storedBy");
    row.owner_user_id = text("ownerUserId");
    row.workspace_id = text("workspaceId");
    row.workspace_key = text("workspaceKey");
    row.scope = text("scope");
    row.origin = text("origin");
    row.memory_class = text("memoryClass");
    row
}

/// Every row in `tables` with the id of one of these cards or of an original of theirs.
fn versions<'a>(tables: &[&Table], ids: impl Iterator<Item = &'a str>) -> Versions {
    let mut found = Versions::new();
    let mut add = |id: &str| {
        let mut originals = Vec::new();
        if !found.contains_key(id) {
            let mut rows = Vec::new();
            for table in tables {
                let there = table.by_id.get(id).into_iter().flatten();
                rows.extend(there.map(|&at| table.version(at)));
            }
            let named = rows
                .iter()
                .filter_map(|version| version.row["sourceMemoryId"].as_str());
            originals.extend(named.filter(|id| !id.is_empty()).map(str::to_owned));
            if !rows.is_empty() {
                found.insert(id.to_owned(), rows);
            }
        }
        originals
    };
    let originals = ids.flat_map(&mut add).collect::<Vec<_>>();
    for id in &originals {
        add(id);
    }
    found
}

/// Ask the filter about cards of `own` in the request that reads `tables`.
fn judge(
    base: &Path,
    tables: &[&Table],
    own: &Table,
    cards: &[(usize, MemoryRow)],
) -> Result<Vec<Seen>, StoreError> {
    let versions = versions(tables, cards.iter().map(|(_, row)| row.id.as_str()));
    let columns = tables
        .iter()
        .map(|table| (&table.store, table.columns))
        .collect::<Vec<_>>();
    let ask = |chat: RequestChat, rows: &[&MemoryRow]| {
        OriginFilter::in_active(chat, base).decide_over(
            &own.store,
            own.columns,
            &columns,
            &versions,
            rows,
        )
    };
    let rows = cards.iter().map(|(_, row)| row).collect::<Vec<_>>();
    let direct = ask(RequestChat::elsewhere(ChatKind::Direct), &rows)?;
    let group = ask(RequestChat::elsewhere(ChatKind::Group), &rows)?;
    let mut seen = Vec::with_capacity(cards.len());
    let mut named = BTreeMap::<ChatKey, Vec<usize>>::new();
    for (place, (at, row)) in cards.iter().enumerate() {
        let origin = own.version(*at).origin();
        let account_name = origin
            .as_ref()
            .and_then(RowOrigin::certain_chat)
            .is_some_and(ChatKey::under_account_name);
        let made = origin.map_or(Made::Before, |origin| {
            origin
                .certain_chat()
                .map_or(Made::Unknown, |chat| Made::In(chat.kind()))
        });
        let copies = versions.get(&row.id).into_iter().flatten();
        let chats = copies
            .filter_map(Version::origin)
            .filter_map(|origin| origin.certain_chat().cloned())
            .collect::<BTreeSet<_>>();
        for chat in chats {
            named.entry(chat).or_default().push(place);
        }
        seen.push(Seen {
            id: row.id.clone(),
            made,
            person: !row.owner_user_id.is_empty(),
            account_name,
            own_direct: None,
            whose: Whose {
                agent: own.name.clone(),
                person: row.owner_user_id.clone(),
                workspace: row.workspace_key.clone(),
                alone: row.scope == "agent-private"
                    && row.agent_id == own.name
                    && row.stored_by == own.name
                    && row.workspace_id == row.workspace_key,
            },
            chats: Vec::new(),
            direct: direct[place].keeps(),
            group: group[place].keeps(),
        });
    }
    for (chat, places) in named {
        let rows = places.iter().map(|&place| rows[place]).collect::<Vec<_>>();
        let verdicts = ask(RequestChat::of(chat.clone()), &rows)?;
        for (&place, verdict) in places.iter().zip(verdicts) {
            if verdict.keeps() {
                seen[place].chats.push(chat.clone());
            }
        }
        if chat.assignable_account().is_some() {
            let verdicts = OriginFilter::in_imported(RequestChat::of(chat.clone()), base)
                .decide_over(&own.store, own.columns, &columns, &versions, &rows)?;
            for (place, verdict) in places.into_iter().zip(verdicts) {
                if verdict.keeps() {
                    seen[place].own_direct = Some(chat.clone());
                }
            }
        }
    }
    Ok(seen)
}

/// The copies of cards in the `KNOWLEDGE.md` of workspaces, which every chat can open with its tools.
#[derive(Debug, Default, Eq, PartialEq)]
pub(crate) struct Promoted {
    pub files: usize,
    pub copies: usize,
    /// Recall will not show them in every chat, but the file still holds them.
    pub not_everywhere: usize,
}

#[derive(Debug, Default)]
pub(crate) struct Prediction {
    pub cards: Vec<Seen>,
    pub copies: Vec<Seen>,
    pub promoted: Promoted,
}

/// The cards of a store base as of `now`, each with where it can be read.
pub(crate) fn predict(base: &Path, now: i64) -> Result<Prediction, StoreError> {
    let read = |paths: Vec<PathBuf>| {
        let tables = paths.iter().map(|path| Table::read(path));
        tables.collect::<Result<Vec<_>, _>>()
    };
    let (private, shared) = (read(agent_tables(base))?, read(shared_tables(base))?);
    let mask = TombstoneMask::new(base);
    let mut prediction = Prediction::default();
    let mut workspaces = BTreeSet::new();
    let mut counted = HashMap::new();
    for own in &private {
        let theirs = private.iter().filter(|table| table.name == own.name);
        let theirs = theirs.collect::<Vec<_>>();
        for ((person, workspace), cards) in own.cards(Some(&own.name), &mask, now)? {
            let pools = [
                (!person.is_empty()).then(|| user_pool_key(&person)),
                (!workspace.is_empty()).then(|| workspace_pool_key(&workspace)),
            ];
            let mut tables = theirs.clone();
            tables.extend(
                shared
                    .iter()
                    .filter(|table| pools.iter().flatten().any(|pool| *pool == table.name)),
            );
            for seen in judge(base, &tables, own, &cards)? {
                // A card can lie in two namespaces, and in a generation beside them.
                match counted.entry((own.name.clone(), seen.id.clone())) {
                    Entry::Vacant(place) => {
                        place.insert(prediction.cards.len());
                        prediction.cards.push(seen);
                    }
                    Entry::Occupied(place) => {
                        let first = &mut prediction.cards[*place.get()].whose;
                        first.alone &= *first == seen.whose;
                    }
                }
            }
            workspaces.insert(workspace);
        }
    }
    let mut counted = HashSet::new();
    for pool in &shared {
        for cards in pool.cards(None, &mask, now)?.into_values() {
            for seen in judge(base, &[pool], pool, &cards)? {
                if counted.insert((pool.name.clone(), seen.id.clone())) {
                    prediction.copies.push(seen);
                }
            }
        }
    }
    let checked = |table: &Table| table.columns != OriginColumns::Absent;
    let applied = private.iter().chain(&shared).any(checked);
    prediction.promoted = promoted(&workspaces, &prediction.cards, applied)?;
    Ok(prediction)
}

fn promoted(
    workspaces: &BTreeSet<String>,
    cards: &[Seen],
    applied: bool,
) -> Result<Promoted, StoreError> {
    let mut everywhere = HashMap::<&str, bool>::new();
    for card in cards {
        *everywhere.entry(&card.id).or_default() |= card.everywhere();
    }
    let mut promoted = Promoted::default();
    for workspace in workspaces {
        let Some(copies) = knowledge::promoted_cards(workspace)? else {
            continue;
        };
        promoted.files += 1;
        promoted.copies += copies.len();
        // Recall leaves out the copy of a card that is gone as soon as it applies the check.
        let kept = |id: &String| everywhere.get(id.as_str()).copied().unwrap_or(!applied);
        promoted.not_everywhere += copies.iter().filter(|id| !kept(id)).count();
    }
    Ok(promoted)
}

/// The accounts of the bots in the direct chats of a store, by name or by id.
#[derive(Debug, Default)]
pub(crate) struct Accounts {
    /// The cards and chats under each name.
    pub names: BTreeMap<String, (usize, BTreeSet<ChatKey>)>,
    /// The ids under which cards were made, by the Harness or by a plugin.
    pub bots: BTreeSet<String>,
}

impl Accounts {
    fn of(cards: &[Seen]) -> Self {
        let mut found = Self::default();
        for chat in cards.iter().filter_map(|card| card.own_direct.as_ref()) {
            let Some(account) = chat.assignable_account() else {
                continue;
            };
            if accounts::is_bot(account) {
                found.bots.insert(account.to_owned());
            } else {
                let (cards, chats) = found.names.entry(account.to_owned()).or_default();
                *cards += 1;
                chats.insert(chat.clone());
            }
        }
        found
    }

    /// The accounts of the live cards of a store base.
    pub(crate) fn read(base: &Path, now: i64) -> Result<Self, StoreError> {
        Ok(Self::of(&predict(base, now)?.cards))
    }

    /// What a mapping makes of them, in numbers.
    fn numbers(&self, assigned: &Result<Option<ChatAccounts>, StoreError>) -> Value {
        let known = assigned.as_ref().ok().and_then(Option::as_ref);
        let cards = |name: &&String| self.names[*name].0;
        let stands = |name: &&String| known.is_some_and(|known| known.bot(name).is_some());
        json!({
            "names": self.names.len(),
            "cards": self.names.keys().map(|name| cards(&name)).sum::<usize>(),
            "assignedNames": self.names.keys().filter(stands).count(),
            "assignedCards": self.names.keys().filter(stands).map(|name| cards(&name)).sum::<usize>(),
            "file": match assigned {
                Ok(None) => "none",
                Ok(Some(_)) => "ok",
                Err(_) => "unusable",
            },
        })
    }
}

/// Numbers for the operator before `recall.contextWeighting` is switched to `active`: how many cards
/// name which kind of chat, where they could be read then, and what needs looking after before.
///
/// # Errors
///
/// A table, a deletion registry or a file of the store that is there and cannot be read.
pub fn forecast(base: &Path, now: i64) -> Result<Value, EngineError> {
    let base = &base.canonicalize().map_err(StoreError::from)?;
    let prediction = predict(base, now)?;
    let (pending, resolved) = crate::ops::proposals_without_chat(base)?;
    let mut chats = BTreeSet::new();
    for card in &prediction.cards {
        chats.extend(&card.chats);
    }
    Ok(json!({
        "cards": numbers(&prediction.cards),
        "cardsWithoutPerson": prediction.cards.iter().filter(|card| !card.person).count(),
        "cardsUnderAccountName": prediction.cards.iter().filter(|card| card.account_name).count(),
        "accountNames": Accounts::of(&prediction.cards).numbers(&ChatAccounts::read(base)),
        "sharedCopies": numbers(&prediction.copies),
        "chats": chats.len(),
        "promotedInWorkspace": {
            "files": prediction.promoted.files,
            "copies": prediction.promoted.copies,
            "notInEveryChat": prediction.promoted.not_everywhere,
        },
        "proposalsWithoutChat": {"pending": pending, "resolved": resolved},
        "remindersWithoutPerson": crate::jobs::stranded_reminders(base)?,
    }))
}

fn numbers(cards: &[Seen]) -> Value {
    let made = |made: Made| cards.iter().filter(|card| card.made == made).count();
    let mut read = [0; 4];
    for card in cards {
        let place = match card {
            card if card.everywhere() => 0,
            card if card.direct => 1,
            card if !card.chats.is_empty() => 2,
            _ => 3,
        };
        read[place] += 1;
    }
    json!({
        "total": cards.len(),
        "madeIn": {
            "directChat": made(Made::In(ChatKind::Direct)),
            "group": made(Made::In(ChatKind::Group)),
            "channel": made(Made::In(ChatKind::Channel)),
            "unknownChat": made(Made::Unknown),
            "beforeOriginColumns": made(Made::Before),
        },
        "readIn": {
            "everyChat": read[0],
            "everyDirectChat": read[1],
            "ownChatOnly": read[2],
            "noChat": read[3],
        },
    })
}
