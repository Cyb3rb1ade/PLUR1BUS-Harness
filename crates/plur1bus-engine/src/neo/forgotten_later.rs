//! The references that a tombstone lacks (`refs.neo`), found later.
//!
//! A tombstone of an earlier version or of the Node plugin does not name its message, and one
//! whose search failed says `open`. Until they do, a wider rule stands in for them
//! ([`super::sources`]). What is found here never hides less than that rule did, unless the
//! message is known for certain, by the run of its card. Otherwise the turns that were found
//! are named and the rule stays: `match` is `wide`.
//!
//! The dreams that told of the message ([`super::forgotten_dreams`]) are found here too, also
//! for a tombstone that names its message but was written before anybody looked for dreams.
use super::{
    acl,
    forgotten_dreams::{made_in, taken, Cause, Dreams},
    forgotten_source::{add, search, sources, ForgottenSources, Found, Turns},
    journal_io,
    merged::{optional, Layout, RecordKind},
    merged_order::field,
    sources::{list, may_be, name, Gone, Message},
};
use crate::{
    contract::{Cancel, EngineError, MemoryRow, StoreError},
    store::{directory::TrustedDirectory, tombstone::blocking, Store},
    text::{
        js::JsString,
        json::{parse_json, TolerantJsonValue as Json},
    },
};
use serde_json::{json, Value};
use std::{
    cell::OnceCell,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs,
    sync::Arc,
};

/// The rows that the wider rule can hide. Episodes name their turns, it does not reach them.
const KINDS: [RecordKind; 4] = [
    RecordKind::Turns,
    RecordKind::Candidates,
    RecordKind::Reactions,
    RecordKind::Behavior,
];

/// The deletions whose message or dreams were not looked for yet.
pub(crate) fn unnamed(rows: &[Json]) -> Vec<&Json> {
    let (mut committed, mut seen, mut latest) = (HashSet::new(), HashSet::new(), Vec::new());
    for (deletion, row) in blocking(rows) {
        if name(row, "status") == "committed" {
            committed.insert(deletion.clone());
        }
        if seen.insert(deletion.clone()) {
            latest.push((deletion, row));
        }
    }
    latest.retain(|(deletion, row)| {
        // An attempt alone is for S5, which completes it or gives it up.
        committed.contains(deletion)
            && (wants_message(row) || neo(row).is_none_or(|refs| field(refs, "dreams").is_none()))
    });
    latest.into_iter().map(|(_, row)| row).collect()
}

/// Whether the message of this deletion was not looked for yet.
pub(crate) fn wants_message(row: &Json) -> bool {
    neo(row).is_none_or(|refs| matches!(name(refs, "match").as_str(), "" | "open"))
}

/// The card that a deletion is about.
pub(crate) fn card_id(row: &Json) -> String {
    name(row, "memoryId")
}

fn neo(row: &Json) -> Option<&Json> {
    field(row, "refs").and_then(|refs| field(refs, "neo"))
}

fn set(fields: &mut Vec<(JsString, Json)>, key: &str, value: Json) {
    let key = JsString::from_utf8_str(key);
    fields.retain(|(name, _)| *name != key);
    fields.push((key, value));
}

/// The deletion once more, with these references. The status keeps every reader that counts
/// or looks up deletions at the `committed` row before it, the Node plugin among them; S5
/// leaves an attempt alone whose card has such a row.
fn with(row: &Json, refs: &Value) -> Result<Json, StoreError> {
    let Json::Object(fields) = row else {
        return Err(StoreError::Corrupt);
    };
    let mut fields = fields.clone();
    let mut all = match field(row, "refs") {
        Some(Json::Object(refs)) => refs.clone(),
        _ => Vec::new(),
    };
    let refs = parse_json(&refs.to_string()).map_err(|_| StoreError::Corrupt)?;
    set(&mut all, "neo", refs);
    set(&mut fields, "refs", Json::Object(all));
    set(&mut fields, "status", Json::String("attempted".into()));
    set(&mut fields, "purpose", Json::String("refs".into()));
    Ok(Json::Object(fields))
}

struct File {
    kind: RecordKind,
    /// Its place in [`Journals::turns`].
    workspace: usize,
    rows: Arc<Vec<Json>>,
}
/// Where a text and where a beginning stands: file and row.
#[derive(Default)]
struct Index {
    texts: HashMap<String, Vec<(usize, usize)>>,
    begins: HashMap<String, Vec<(usize, usize)>>,
}

/// The journals of all workspaces, read once for many tombstones.
pub(crate) struct Journals {
    turns: Vec<(String, Turns)>,
    files: Vec<File>,
    /// Beside `turns`; `None` where the journal of the dreams cannot be read.
    dreams: Vec<Option<Dreams>>,
    /// The directories that could not be read.
    unread: Vec<String>,
    /// Every journal could be read, apart from the dreams.
    complete: bool,
    index: OnceCell<Index>,
}

impl ForgottenSources {
    /// `None` while there is no message at all: journals can still be moved here.
    pub(crate) fn journals(&self, cancel: &Cancel) -> Result<Option<Journals>, EngineError> {
        let Some(root) = optional(TrustedDirectory::open(&self.root))? else {
            return Ok(None);
        };
        let Some(workspaces) = optional(root.open_child("workspaces"))? else {
            return Ok(None);
        };
        let mut journals = Journals {
            turns: Vec::new(),
            files: Vec::new(),
            dreams: Vec::new(),
            unread: Vec::new(),
            complete: true,
            index: OnceCell::new(),
        };
        let mut names = Vec::new();
        for entry in fs::read_dir(workspaces.path()).map_err(StoreError::from)? {
            let entry = entry.map_err(StoreError::from)?;
            match (entry.file_name().into_string(), entry.file_type()) {
                (Ok(name), Ok(kind)) if kind.is_dir() => names.push(name),
                (_, Ok(kind)) if kind.is_file() => {}
                _ => journals.complete = false,
            }
        }
        names.sort();
        for name in names {
            cancel.check()?;
            let read = workspaces
                .open_child(&name)
                .map_err(EngineError::from)
                .and_then(|dir| journals.read(name.clone(), dir, cancel));
            cancel.check()?;
            if read.is_err() {
                journals.complete = false;
                journals.unread.push(name);
            }
        }
        root.assert_unchanged()?;
        let none = journals.complete
            && journals.turns.iter().all(|(_, it)| it.rows.is_empty())
            && journals
                .dreams
                .iter()
                .all(|it| it.as_ref().is_some_and(Dreams::is_empty));
        Ok((!none).then_some(journals))
    }
}

impl Journals {
    fn read(
        &mut self,
        name: String,
        dir: TrustedDirectory,
        cancel: &Cancel,
    ) -> Result<(), EngineError> {
        let mut files = Vec::new();
        for kind in KINDS {
            files.push(File {
                kind,
                workspace: self.turns.len(),
                rows: journal_io::shared_rows(&dir, kind.file_name(), cancel)?,
            });
        }
        let turns = Turns::read(dir, cancel)?;
        self.dreams.push(Dreams::read(&turns, cancel).ok());
        self.turns.push((name, turns));
        self.files.append(&mut files);
        Ok(())
    }

    /// The deletion with the dreams that go with it, and whether some were taken only because
    /// nobody knows when the message was said. `None` if that has to wait for a journal.
    /// `row` names its message, as far as that is known. `store` is the table of its agent.
    pub(crate) fn name_dreams(
        &self,
        row: &Json,
        cards: &[MemoryRow],
        store: Option<&Store>,
        cancel: &Cancel,
    ) -> Result<Option<(Json, bool)>, EngineError> {
        let agent = name(row, "agentId");
        let keys: Vec<_> = if cards.is_empty() {
            vec![name(row, "workspaceKey")]
        } else {
            cards
                .iter()
                .map(|card| card.workspace_key.clone())
                .collect()
        };
        let layouts: Vec<_> = keys.iter().map(|key| Layout::for_key(key)).collect();
        // A deletion that does not name its workspace can be of any.
        let anywhere = keys.iter().any(String::is_empty);
        let here = |name: &String| {
            let mut layouts = layouts.iter();
            anywhere || layouts.any(|it| *name == it.canonical || Some(name) == it.legacy.as_ref())
        };
        if (anywhere && !self.complete) || self.unread.iter().any(here) {
            return Ok(None);
        }
        let (mut turns, mut dreams) = (Vec::new(), Vec::new());
        for ((name, of), its) in self.turns.iter().zip(&self.dreams) {
            if here(name) {
                let Some(its) = its else {
                    return Ok(None);
                };
                turns.push(of);
                dreams.push(its);
            }
        }
        let said = self.said(row, &agent, cancel)?;
        let cause = if cards.is_empty() {
            Cause::of_tombstone(row, &agent, &said, &turns)
        } else {
            Cause::of_cards(cards, &agent, &said, &turns)
        };
        let found = taken(&dreams, &cause, cancel, &made_in(store))?;
        let refs = neo(row).ok_or(StoreError::Corrupt)?;
        let mut refs: Value = serde_json::from_str(&crate::text::json::write_json(refs))
            .map_err(|_| StoreError::Corrupt)?;
        refs["dreams"] = json!(found.cards);
        Ok(Some((with(row, &refs)?, found.guessed)))
    }

    /// The messages that this deletion hides: those it names, and those of the wider rule.
    fn said(
        &self,
        row: &Json,
        agent: &str,
        cancel: &Cancel,
    ) -> Result<BTreeSet<String>, EngineError> {
        let turns = neo(row).map_or(&[][..], |refs| list(refs, "turns"));
        let mut said: BTreeSet<_> = turns.iter().map(|turn| name(turn, "id")).collect();
        let gone = Gone::of(std::slice::from_ref(row), agent);
        for (file, at) in self.like(row, cancel)? {
            let file = &self.files[*file];
            let turn = &file.rows[*at];
            let hidden = matches!(file.kind, RecordKind::Turns)
                && Message::of(file.kind, turn)
                    .is_some_and(|message| may_be(agent, &message.agent()) && gone.hides(&message));
            if hidden {
                said.insert(name(turn, "id"));
            }
        }
        Ok(said)
    }

    /// The rows with the text of the card, or that begin like its message.
    fn like<'a>(
        &'a self,
        row: &Json,
        cancel: &Cancel,
    ) -> Result<impl Iterator<Item = &'a (usize, usize)> + use<'a>, EngineError> {
        let index = self.index(cancel)?;
        let sources = neo(row).map_or(&[][..], |refs| list(refs, "sources"));
        let begins: Vec<_> = sources
            .iter()
            .filter_map(|source| index.begins.get(&name(source, "messageKey")))
            .collect();
        let texts = index.texts.get(&name(row, "contentFingerprint"));
        Ok(texts.into_iter().chain(begins).flatten())
    }

    /// The deletion with its references, or `None` if that has to wait for a journal that
    /// cannot be read now. `cards` are those of the deletion, as far as they are still there.
    pub(crate) fn name_message(
        &self,
        row: &Json,
        cards: &[MemoryRow],
        cancel: &Cancel,
    ) -> Result<Option<Json>, EngineError> {
        let agent = name(row, "agentId");
        let (found, certain) = if cards.is_empty() {
            if !self.complete {
                return Ok(None);
            }
            (self.by_text(row, &agent, cancel)?, false)
        } else {
            self.by_card(cards, &agent, cancel)?
        };
        let named = with(row, &found.refs(found.how(), &sources(cards)))?;
        if certain {
            return Ok(Some(named));
        }
        if !self.complete {
            return Ok(None);
        }
        if !found.turns.is_empty() && !self.shows_more(&agent, row, &named, cancel)? {
            return Ok(Some(named));
        }
        // What the rule goes by stays as it was.
        let sources = match neo(row).and_then(|refs| field(refs, "sources")) {
            Some(sources) => serde_json::from_str(&crate::text::json::write_json(sources))
                .map_err(|_| StoreError::Corrupt)?,
            None => json!([]),
        };
        Ok(Some(with(row, &found.refs("wide", &sources))?))
    }

    /// Certain if the run of each card led to its message.
    fn by_card(
        &self,
        cards: &[MemoryRow],
        agent: &str,
        cancel: &Cancel,
    ) -> Result<(Found, bool), EngineError> {
        let (mut all, mut certain) = (Found::default(), true);
        for card in cards {
            let mut found = Found::default();
            let layout = Layout::for_key(&card.workspace_key);
            for (name, turns) in &self.turns {
                // A card that does not name its workspace can be of any.
                if card.workspace_key.is_empty()
                    || *name == layout.canonical
                    || Some(name) == layout.legacy.as_ref()
                {
                    let card = std::slice::from_ref(card);
                    search(turns, card, agent, &mut found, cancel)?;
                }
            }
            certain &= found.by_run;
            all.by_run |= found.by_run;
            all.turns.append(&mut found.turns);
            all.derived.append(&mut found.derived);
        }
        Ok((all, certain))
    }

    /// Without the card there is only the fingerprint of its text. All messages with that text
    /// are meant, if they are of one person; between two nobody can tell.
    fn by_text(&self, row: &Json, agent: &str, cancel: &Cancel) -> Result<Found, EngineError> {
        let owner = name(row, "ownerUserId");
        let mut persons = BTreeSet::new();
        let mut here: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
        let texts = &self.index(cancel)?.texts;
        for (file, at) in texts
            .get(&name(row, "contentFingerprint"))
            .into_iter()
            .flatten()
        {
            let file = &self.files[*file];
            let turn = &file.rows[*at];
            let Ok((by, of)) = acl::owner(turn) else {
                continue;
            };
            if matches!(file.kind, RecordKind::Turns)
                && by == agent
                && (owner.is_empty() || of == owner)
            {
                persons.insert(of);
                here.entry(file.workspace)
                    .or_default()
                    .insert(name(turn, "id"));
            }
        }
        let mut found = Found::default();
        if persons.len() == 1 {
            for (workspace, here) in here {
                add(&self.turns[workspace].1.dir, here, &mut found, cancel)?;
            }
        }
        Ok(found)
    }

    /// Whether a row that is hidden now would not be with the references.
    fn shows_more(
        &self,
        agent: &str,
        before: &Json,
        after: &Json,
        cancel: &Cancel,
    ) -> Result<bool, EngineError> {
        let of = |row| Gone::of(std::slice::from_ref(row), agent);
        let (before_gone, after_gone) = (of(before), of(after));
        for (file, at) in self.like(before, cancel)? {
            let file = &self.files[*file];
            let Some(message) = Message::of(file.kind, &file.rows[*at]) else {
                continue;
            };
            if may_be(agent, &message.agent())
                && before_gone.hides(&message)
                && !after_gone.hides(&message)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn index(&self, cancel: &Cancel) -> Result<&Index, EngineError> {
        if let Some(index) = self.index.get() {
            return Ok(index);
        }
        let mut index = Index::default();
        for (number, file) in self.files.iter().enumerate() {
            for (at, row) in file.rows.iter().enumerate() {
                cancel.check()?;
                let Some(message) = Message::of(file.kind, row) else {
                    continue;
                };
                for text in message.fingerprints() {
                    index.texts.entry(text).or_default().push((number, at));
                }
                let begins = index.begins.entry(message.key()).or_default();
                begins.push((number, at));
            }
        }
        Ok(self.index.get_or_init(|| index))
    }
}
