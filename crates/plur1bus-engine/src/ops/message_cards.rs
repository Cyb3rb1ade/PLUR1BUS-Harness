//! What is still there of a message when one of its cards is forgotten (A1, Ü103).
//!
//! A long message is stored as a whole and in pieces, each a card of its own. Whoever forgets one of them
//! keeps the others, word for word, and a shared copy of an earlier version as well. The answer to
//! `forget` names them (`remains`): IDs and kinds, never a text, and only what the person who asks may
//! see. What the origin check holds back is counted. Nothing here decides what is deleted, but for one
//! thing somebody has to ask for:
//!
//! `message:<ID of a card>` in place of an ID means the whole message of that card.
//! [`MemoryWriter::forget`] then takes every card of it, and a list with it as its topic shows them. A
//! card that was merged from one of them holds more than this message, and a shared copy is somebody
//! else's to read. Both are named and stay.
use super::{
    context::error,
    ledgers::Provenance,
    memory::{reachable, record_card, tables, valid_id, MemoryReader, SourceKind},
    sharing::refuse_copy_out,
    workspace_switch::refuse_switched_off,
    write::{lineage, MemoryWriter},
};
use crate::{
    capture::{
        one_message::{has_source, one_message, same_person},
        speaker::media_ids,
    },
    context::RequestContext,
    contract::{
        AgentContext, EngineError, MemoryForgetRemains, MemoryForgetResult, MemoryListResult,
        MemoryOpErrorCode, MemoryRow, Principal, StoreError,
    },
    recall::{
        acl,
        lifecycle::is_recall_entry_live,
        origin::{OriginFilter, Surface},
    },
    store::{shared_row::MemoryRecord, tombstone::TombstoneRegistry, Store},
    text::js::JsString,
};
use serde_json::{json, Value};
use std::{collections::HashSet, path::Path};

/// Stands before the ID of a card to mean its whole message.
const MESSAGE: &str = "message:";
/// The most an answer names of each kind.
const MOST: usize = 100;
/// How many versions on from a card are looked for.
const STEPS: usize = 64;

fn storage(_: StoreError) -> EngineError {
    error(MemoryOpErrorCode::Storage)
}

/// The card whose whole message is meant.
pub(super) fn message_of(id: &str) -> Option<&str> {
    id.strip_prefix(MESSAGE).filter(|id| valid_id(id))
}

/// What a card is to the message.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
    Whole,
    Part,
    /// Made from a card of the message and others.
    Merged,
    /// What a shared copy was made from.
    Original,
}
impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Whole => "whole",
            Self::Part => "part",
            Self::Merged => "merged",
            Self::Original => "original",
        }
    }
}
struct Card {
    kind: Kind,
    row: MemoryRow,
}
fn merged_from(row: &MemoryRow) -> Vec<Value> {
    serde_json::from_str(&row.merged_from).unwrap_or_default()
}

/// The cards in this table that hold something of the messages `cards` came from, `cards` themselves
/// among them, each once and in whatever state it is.
fn family(store: &Store, cards: Vec<MemoryRow>) -> Result<Vec<Card>, StoreError> {
    let mut family = Vec::<Card>::new();
    for card in cards {
        if family.iter().any(|known| known.row.id == card.id) {
            continue;
        }
        let mut rows = match has_source(&card) {
            true => one_message(&card, store.rows_of_run(&card)?),
            false => Vec::new(),
        };
        if rows.iter().all(|row| row.id != card.id) {
            rows.push(card);
        }
        for row in rows {
            add(&mut family, row);
        }
    }
    // A newer version and a merged card do not always say which message they are from.
    let mut done = 0;
    for _ in 0..STEPS {
        let from: Vec<_> = family[done..].iter().map(|c| c.row.id.clone()).collect();
        done = family.len();
        let made = store.made_of(&from)?;
        let made: Vec<_> = made.iter().map(String::as_str).collect();
        let mut rows: Vec<_> = store.get_many(&made)?.into_values().collect();
        rows.retain(|row| same_person(row, &family[0].row));
        rows.sort_by(|a, b| a.id.cmp(&b.id));
        for row in rows {
            add(&mut family, row);
        }
        if family.len() == done {
            break;
        }
    }
    Ok(family)
}
fn add(family: &mut Vec<Card>, row: MemoryRow) {
    if family.iter().any(|known| known.row.id == row.id) {
        return;
    }
    let before = family.iter().find(|c| c.row.id == row.previous_version);
    let kind = if !merged_from(&row).is_empty() {
        Kind::Merged
    } else if !row.chunk_group_id.is_empty() {
        Kind::Part
    } else {
        before.map_or(Kind::Whole, |before| before.kind)
    };
    family.push(Card { kind, row });
}
/// The earlier versions of a card as far as they were that card alone.
fn versions(card: MemoryRow, store: &Store) -> Result<Vec<MemoryRow>, StoreError> {
    let mut versions = vec![card];
    while versions.len() < STEPS {
        let last = &versions[versions.len() - 1];
        let before = &last.previous_version;
        if !merged_from(last).is_empty() || versions.iter().any(|v| v.id == *before) {
            break;
        }
        match store.get(before)? {
            Some(row) if same_person(&row, last) => versions.push(row),
            _ => break,
        }
    }
    Ok(versions)
}

/// Who asks, when, and with which origin check.
struct View<'a> {
    ctx: &'a RequestContext,
    now: i64,
    base: &'a Path,
    origin: Option<&'a OriginFilter>,
}
impl View<'_> {
    /// Those of `items` whose card is there for whoever asks, and how many the origin check holds back.
    fn unheld<T>(
        &self,
        store: &Store,
        items: Vec<T>,
        row: impl Fn(&T) -> &MemoryRow,
    ) -> Result<(Vec<T>, usize), EngineError> {
        let Some(origin) = self.origin else {
            return Ok((items, 0));
        };
        let verdicts = origin.judge(store, &items.iter().map(row).collect::<Vec<_>>());
        let all = items.len();
        let items = items.into_iter().zip(verdicts.map_err(storage)?);
        let seen = items.filter_map(|(item, verdict)| verdict.keeps().then_some(item));
        let seen: Vec<_> = seen.collect();
        let held = all - seen.len();
        Ok((seen, held))
    }
    /// The same for cards of the own table, of which only the live ones are there at all.
    fn cards(&self, store: &Store, cards: Vec<Card>) -> Result<(Vec<Card>, usize), EngineError> {
        let registry = TombstoneRegistry::new(self.base, self.ctx.agent_id.as_str());
        let registry = registry.map_err(storage)?;
        let mut live = Vec::new();
        for card in cards {
            if is_recall_entry_live(&card.row, self.now, None)
                && acl::allowed(&card.row, self.ctx).is_ok()
                && !registry.hides(&card.row.id).map_err(storage)?
            {
                live.push(card);
            }
        }
        self.unheld(store, live, |card| &card.row)
    }
}

impl MemoryReader {
    /// The shared copies of these cards, live and there for whoever asks, and how many are held back. A
    /// copy goes on being read when its card has a newer version.
    fn copies(
        &self,
        originals: &[&str],
        view: &View<'_>,
    ) -> Result<(Vec<MemoryRecord>, usize), EngineError> {
        let (mut copies, mut held) = (Vec::new(), 0);
        for source in self.stores.sources(view.ctx).map_err(storage)? {
            if source.kind == SourceKind::Private || !reachable(source.kind, view.ctx) {
                continue;
            }
            refuse_copy_out(&source.store)?;
            let mut found = Vec::new();
            for copy in source.store.copies_of(originals).map_err(storage)? {
                let id = copy["id"].as_str().unwrap_or_default();
                let Some(copy) = source.store.get_record(id).map_err(storage)? else {
                    continue;
                };
                if is_shared_by(&copy, view.ctx) && self.visible(&copy, view.ctx, view.now)? {
                    found.push(copy);
                }
            }
            let (found, more) = view.unheld(&source.store, found, |copy| &copy.row)?;
            copies.extend(found);
            held += more;
        }
        Ok((copies, held))
    }
    /// The card this copy was made from, whether the copy is still there or was taken back.
    fn original_of(&self, copy: &str, ctx: &RequestContext) -> Result<Option<String>, EngineError> {
        for source in self.stores.sources(ctx).map_err(storage)? {
            if source.kind == SourceKind::Private || !reachable(source.kind, ctx) {
                continue;
            }
            let found = source.store.get_record(copy).map_err(storage)?;
            let own = found
                .filter(|copy| acl::allowed(&copy.row, ctx).is_ok() && is_shared_by(copy, ctx));
            if let Some(share) = own.and_then(|copy| copy.sharing) {
                return Ok(Some(share.source_memory_id));
            }
        }
        Ok(None)
    }
    /// The list with `message:<id>` as its topic: the cards of the message that are there for whoever
    /// asks, the whole of it first, and the shared copies of all its cards. A card that was merged from
    /// one of them comes with that one as its `sourceId`. The card asked for can be forgotten already.
    pub(super) fn list_message(
        &self,
        id: &str,
        limit: usize,
        ctx: &RequestContext,
        now: i64,
    ) -> Result<MemoryListResult, EngineError> {
        let mut sources = self.stores.sources(ctx).map_err(storage)?;
        self.context.admit_sources(&sources)?;
        sources.sort_by_key(|source| source.kind);
        let filter = self.origin_filter(ctx, Surface::List)?;
        filter.attach(Some(tables(&sources)));
        let view = View {
            ctx,
            now,
            base: &self.base,
            origin: Some(&filter),
        };
        let mut asked = None;
        for source in sources.iter().filter(|s| s.kind == SourceKind::Private) {
            let row = source.store.get(id).map_err(storage)?.filter(|row| {
                acl::allowed(row, ctx).is_ok()
                    && (row.status == "deleted" || is_recall_entry_live(row, now, None))
            });
            match row {
                Some(row) if filter.keeps(&source.store, &row).map_err(storage)? => {
                    asked = Some((source.store.clone(), row));
                    break;
                }
                Some(_) => {}
                None => filter.ask_in_vain(&source.store, id),
            }
        }
        let (store, row) = asked.ok_or_else(|| error(MemoryOpErrorCode::NotFound))?;
        let family = family(&store, lineage(&row, &store)).map_err(storage)?;
        let ids: Vec<_> = family.iter().map(|card| card.row.id.clone()).collect();
        let originals: Vec<_> = ids.iter().map(String::as_str).collect();
        let (mut cards, held) = view.cards(&store, family)?;
        cards.sort_by_key(|card| match card.kind {
            Kind::Whole | Kind::Original => 0,
            Kind::Part => 1,
            Kind::Merged => 2,
        });
        let (copies, more) = self.copies(&originals, &view)?;
        filter.settle_judged();
        let provenance = Provenance::load(&self.base, ctx.agent_id.as_str());
        let mut items = Vec::new();
        for card in cards {
            let from = merged_from(&card.row);
            let from = from.iter().filter_map(Value::as_str);
            let from = from.filter(|id| ids.iter().any(|known| known == id)).last();
            let from = from
                .filter(|_| card.kind == Kind::Merged)
                .map(str::to_owned);
            let card = MemoryRecord {
                row: card.row,
                sharing: None,
            };
            let mut card = record_card(&card, None, &provenance)?;
            card.source_id = from;
            items.push(card);
        }
        for copy in copies {
            items.push(record_card(&copy, None, &provenance)?);
        }
        let truncated = items.len() > limit;
        items.truncate(limit);
        Ok(MemoryListResult {
            agent_id: ctx.agent_id.clone(),
            items,
            truncated,
            withheld: count(held + more),
        })
    }
}
fn is_shared_by(copy: &MemoryRecord, ctx: &RequestContext) -> bool {
    let share = copy.sharing.as_ref();
    share.is_some_and(|share| share.source_agent_id == ctx.agent_id.as_str())
}
/// A number of cards for the wire, where it says anything.
pub(super) fn count(cards: usize) -> Option<serde_json::Number> {
    (cards > 0).then(|| cards.into())
}

/// What an answer names as left.
#[derive(Default)]
struct Left {
    cards: Vec<Value>,
    copies: Vec<Value>,
    media: Vec<Value>,
    withheld: usize,
    unchecked: bool,
}
impl Left {
    fn into_answer(self) -> Option<MemoryForgetRemains> {
        let mut answer = json!({});
        for (name, mut found) in [
            ("cards", self.cards),
            ("copies", self.copies),
            ("media", self.media),
        ] {
            if found.len() > MOST {
                found.truncate(MOST);
                answer["truncated"] = true.into();
            }
            if !found.is_empty() {
                answer[name] = found.into();
            }
        }
        if self.withheld > 0 {
            answer["withheld"] = self.withheld.into();
        }
        if self.unchecked {
            answer["unchecked"] = true.into();
        }
        if answer == json!({}) {
            return None;
        }
        // A row whose fields are no contract values is no reason to say that nothing is left.
        let typed = serde_json::from_value(answer);
        typed
            .or_else(|_| serde_json::from_value(json!({"unchecked":true})))
            .ok()
    }
}

impl MemoryWriter {
    /// Archive and tombstone at a captured operation time, or repair an interrupted prior forget. The
    /// answer says what is still there of the message. `message:<id>` takes all of its cards, one after
    /// the other: after a failure the same call goes on with those that are left.
    pub fn forget_at(
        &self,
        id: &str,
        principal: &Principal,
        agent: &AgentContext,
        now: i64,
    ) -> Result<MemoryForgetResult, EngineError> {
        let operation = self.context.enter(principal, agent)?;
        let ctx = &operation.context;
        self.context.destructive_workspace(ctx)?;
        refuse_switched_off(&self.base, ctx)?;
        let Some(card) = message_of(id) else {
            let done = self.forget_card(id, ctx, now, None)?;
            return Ok(self.with_rest(done, ctx, now));
        };
        // A table whose cards may not be listed gives up no cards nobody has named.
        if let Some(store) = self.stores.existing_private(ctx).map_err(storage)? {
            refuse_copy_out(&store)?;
        }
        let mut done = self.forget_card(card, ctx, now, Some(&|_| true))?;
        let mut also = Vec::new();
        for id in self.others(card, ctx, now)? {
            match self.forget_card(&id, ctx, now, Some(&|_| true)) {
                Ok(_) => also.push(id),
                // It was changed meanwhile. What became of it is named as left.
                Err(EngineError::MemoryOp(gone)) if gone.code == MemoryOpErrorCode::NotFound => {}
                Err(failure) => return Err(failure),
            }
        }
        done.also_forgotten = Some(also);
        Ok(self.with_rest(done, ctx, now))
    }
    /// The live cards that hold this card's message or a piece of it and nothing else, without the card.
    fn others(&self, id: &str, ctx: &RequestContext, now: i64) -> Result<Vec<String>, EngineError> {
        let store = self.stores.existing_private(ctx).map_err(storage)?;
        let store = store.ok_or_else(|| error(MemoryOpErrorCode::NotFound))?;
        let card = store.get(id).map_err(storage)?;
        let card = card.ok_or_else(|| error(MemoryOpErrorCode::NotFound))?;
        if !merged_from(&card).is_empty() {
            return Ok(Vec::new());
        }
        let versions = versions(card, &store).map_err(storage)?;
        let mut family = family(&store, versions).map_err(storage)?;
        family.retain(|card| card.row.id != id && matches!(card.kind, Kind::Whole | Kind::Part));
        let origin = self.change_check(ctx)?;
        let view = View {
            ctx,
            now,
            base: &self.base,
            origin: origin.as_ref(),
        };
        let (cards, _) = view.cards(&store, family)?;
        Ok(cards.into_iter().map(|card| card.row.id).collect())
    }
    /// The media named in the messages of these cards, each once. A card leaves out a marker at its
    /// beginning, so Neo is asked for what it noted of them.
    fn media(&self, cards: &[MemoryRow], ctx: &RequestContext) -> Result<Vec<String>, EngineError> {
        let mut media = Vec::new();
        for card in cards {
            media.extend(media_ids(&JsString::from(card.text.as_str()))?);
        }
        if let Some(neo) = &self.neo {
            media.extend(neo.media(cards, ctx.agent_id.as_str(), &ctx.workspace_key)?);
        }
        let mut seen = HashSet::new();
        media.retain(|id| seen.insert(id.clone()));
        Ok(media)
    }
    /// The answer with what is left. The deletion is done by now: what cannot be found out is said, and
    /// is no failure of it.
    pub(super) fn with_rest(
        &self,
        mut done: MemoryForgetResult,
        ctx: &RequestContext,
        now: i64,
    ) -> MemoryForgetResult {
        let mut left = Left::default();
        if self.look_for_rest(&done.id, ctx, now, &mut left).is_err() {
            left.unchecked = true;
        }
        done.remains = left.into_answer();
        done
    }
    fn look_for_rest(
        &self,
        id: &str,
        ctx: &RequestContext,
        now: i64,
        left: &mut Left,
    ) -> Result<(), EngineError> {
        let origin = self.change_check(ctx)?;
        let view = View {
            ctx,
            now,
            base: &self.base,
            origin: origin.as_ref(),
        };
        let reader = self.sharing.as_ref().map(|sharing| &sharing.reader);
        let mut originals = Vec::new();
        if let Some(store) = self.stores.existing_private(ctx).map_err(storage)? {
            refuse_copy_out(&store)?;
            let own = |id: &str| {
                let card = store.get(id).map_err(storage)?;
                Ok::<_, EngineError>(card.filter(|card| acl::allowed(card, ctx).is_ok()))
            };
            let mut cards = Vec::new();
            if let Some(card) = own(id)? {
                let versions = lineage(&card, &store);
                match self.media(&versions, ctx) {
                    Ok(media) => left.media = media.into_iter().map(Value::from).collect(),
                    Err(_) => left.unchecked = true,
                }
                cards = family(&store, versions).map_err(storage)?;
            } else if let Some(original) = reader
                .map(|reader| reader.original_of(id, ctx))
                .transpose()?
                .flatten()
            {
                originals.push(original.clone());
                if let Some(card) = own(&original)? {
                    cards = family(&store, lineage(&card, &store)).map_err(storage)?;
                    only_versions_of(&original, &mut cards);
                }
            }
            originals.extend(cards.iter().map(|card| card.row.id.clone()));
            cards.retain(|card| card.row.id != id);
            let (cards, held) = view.cards(&store, cards)?;
            left.withheld += held;
            let named = |card: &Card| json!({"id":card.row.id,"kind":card.kind.as_str()});
            left.cards = cards.iter().map(named).collect();
        }
        if let Some(reader) = reader {
            let originals: Vec<_> = originals.iter().map(String::as_str).collect();
            let (copies, held) = reader.copies(&originals, &view)?;
            left.withheld += held;
            let named = |copy: &MemoryRecord| json!({"id":copy.row.id,"scope":copy.row.scope});
            left.copies = copies.iter().map(named).collect();
        }
        Ok(())
    }
}
/// Leave of a message the versions of one card, as what a shared copy was made from.
fn only_versions_of(card: &str, family: &mut Vec<Card>) {
    let mut versions = HashSet::from([card.to_owned()]);
    let mut before = 0;
    while versions.len() > before {
        before = versions.len();
        let newer = family.iter().map(|card| &card.row);
        let newer = newer.filter(|row| versions.contains(&row.previous_version));
        let newer: Vec<_> = newer.map(|row| row.id.clone()).collect();
        versions.extend(newer);
    }
    family.retain(|card| versions.contains(&card.row.id));
    for card in family {
        card.kind = Kind::Original;
    }
}
