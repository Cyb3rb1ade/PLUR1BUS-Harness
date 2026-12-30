//! `import-deletions` (`plur1bus import deletions`): what a plugin store keeps beside its tables goes with
//! them, after an import that took over the tables alone.
//!
//! * The records of what was forgotten (`_tombstones`). Without them a forgotten card can be read again
//!   wherever only the record hides it, and the same words can become a card again.
//! * The notes of what else was removed, beside those records ([`removals`]).
//! * The verdicts about how private a card is (`_sensitivity/verdicts.jsonl`).
//!
//! The source is only read. What the store has stays, what the plugin knows is added, and a second run
//! adds nothing. In doubt something stays forgotten or private: a deletion that was cut off in the plugin
//! counts as done, and a verdict that would release a card is left behind.
//!
//! Last of all comes the proof ([`imported_deletions::Record`]) by which the engine knows that the
//! deletions of a table are here. `docs/engine-stores.md`, "Taken over deletions", describes it for whoever
//! reads it. It lies in the store, which an import replaces as a whole, so no proof outlives its import. The
//! records lie beside the store; the proof counts them, so it proves nothing where they are missing.

use crate::{
    contract::StoreError,
    store::{
        directory::TrustedDirectory,
        imported_deletions::{self, Deletions, Record, NAME as NOTE},
        paths::secure_dir,
        state_file::store_serialized,
        tombstone::{
            adopted, content_fingerprint, is_valid_tombstone, without_speaker, TombstoneRegistry,
            ADOPTED,
        },
        OpenMode, Store,
    },
    text::{
        js::JsString,
        json::{parse_json, TolerantJsonValue as Json},
    },
    verify::inventory,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fmt::Write as _,
    fs,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
};

#[path = "import_removals.rs"]
mod removals;
use removals::Removals;

/// Schema id of the `--json` document.
pub const SCHEMA: &str = "import.deletions/1";
const REGISTRIES: &str = "_tombstones";
const SENSITIVITY: &str = "_sensitivity";
const VERDICTS: &str = "verdicts.jsonl";
/// Bound of one file that is read; recall reads verdicts up to the same size.
const MAX_BYTES: u64 = 64 * 1024 * 1024;
/// What the row says that stands for the taking over itself.
const RECEIPT: &str = "import-receipt";

/// What to take over.
pub struct Request {
    /// The store of the Harness.
    pub root: PathBuf,
    /// The store the import read from, with the tables in it.
    pub from: PathBuf,
    /// Write; otherwise only say what would be written.
    pub apply: bool,
    /// Go on although lines of the source cannot be read, or files beside its records are unknown.
    pub skip_unreadable: bool,
    /// The host's clock.
    pub now_ms: i64,
}
/// Why nothing, or not everything, was taken over.
#[derive(Debug)]
pub struct Failure {
    /// Contract error code.
    pub error: &'static str,
    /// Stable reason.
    pub reason: &'static str,
    /// For the user.
    pub message: String,
}
/// What was, or would be, written.
pub struct Outcome {
    /// The `--json` document.
    pub value: Value,
    /// The readable form.
    pub human: String,
}

fn failure(error: &'static str, reason: &'static str, message: impl Into<String>) -> Failure {
    Failure {
        error,
        reason,
        message: message.into(),
    }
}
fn target(what: &str) -> impl Fn(StoreError) -> Failure + '_ {
    move |error| {
        let reason = match error {
            StoreError::Corrupt => "target-damaged",
            StoreError::Busy => "target-busy",
            StoreError::UntrustedPath => "target-untrusted",
            _ => "io",
        };
        failure(
            "E_STORAGE",
            reason,
            format!("{what} of the Harness store cannot be read or written; run the same command again when it can"),
        )
    }
}
fn unreadable_source(what: &str, error: &StoreError) -> Failure {
    match error {
        StoreError::UntrustedPath => failure(
            "E_INVALID_PARAMS",
            "source-untrusted",
            format!("{what} of the source is a link or no ordinary file; nothing was changed"),
        ),
        StoreError::Corrupt => failure(
            "E_STORAGE",
            "source-too-large",
            format!("{what} of the source is larger than 64 MiB; nothing was changed"),
        ),
        _ => failure(
            "E_STORAGE",
            "source-unreadable",
            format!("{what} of the source cannot be read; nothing was changed"),
        ),
    }
}

fn property<'a>(row: &'a Json, key: &str) -> Option<&'a Json> {
    let Json::Object(fields) = row else {
        return None;
    };
    let key = JsString::from_utf8_str(key);
    let mut fields = fields.iter().rev();
    fields.find(|(name, _)| *name == key).map(|(_, v)| v)
}
fn string(row: &Json, key: &str) -> String {
    match property(row, key) {
        Some(Json::String(text)) => text.to_utf8_lossy(),
        _ => String::new(),
    }
}
fn with(row: &Json, changes: &[(&str, Json)]) -> Json {
    let Json::Object(fields) = row else {
        return row.clone();
    };
    let mut fields = fields.clone();
    for (key, value) in changes {
        let key = JsString::from_utf8_str(key);
        fields.retain(|(name, _)| *name != key);
        fields.push((key, value.clone()));
    }
    Json::Object(fields)
}
fn text(value: &str) -> Json {
    Json::String(value.into())
}
/// An id that is the same whenever it is made from the same parts.
fn derived(parts: &[&str]) -> String {
    let hash = Sha256::digest(parts.join("\n").as_bytes());
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&hash[..16]);
    uuid::Builder::from_random_bytes(bytes)
        .into_uuid()
        .to_string()
}

/// What the source holds.
#[derive(Default)]
struct Source {
    /// By agent and deletion, in the order of the files.
    deletions: BTreeMap<String, Vec<Json>>,
    /// Attempts whose end is not on record.
    open: usize,
    /// Deletions that failed in the plugin: the card is still there, on purpose.
    failed: usize,
    /// Fragments the plugin set aside.
    set_aside: usize,
    /// By agent: what was removed without a ban on its words.
    removed: BTreeMap<String, Removals>,
    /// Files beside the records that nothing here needs.
    left_behind: BTreeSet<String>,
    /// Files beside the records that nobody here knows.
    unknown: BTreeSet<String>,
    verdicts: HashMap<String, (Level, Value)>,
    releasing: usize,
    /// By file: the lines nobody can read.
    unreadable: BTreeMap<String, usize>,
}
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Level {
    Banal,
    Personal,
    Confidential,
}
impl Level {
    fn name(self) -> &'static str {
        match self {
            Self::Banal => "banal",
            Self::Personal => "personal",
            Self::Confidential => "confidential",
        }
    }
}

/// What a file in the directory of the records is.
enum File<'a> {
    Deletions(&'a str),
    Removals(&'a str),
    SetAside,
    LeftBehind,
    /// A lock, what a writer that was cut off left, or what a file manager did.
    Nothing,
    Unknown,
}
impl<'a> File<'a> {
    fn of(name: &'a str) -> Self {
        let locked = [".jsonl.lock", ".log.lock"]
            .iter()
            .any(|it| name.contains(it));
        // macOS puts `._<name>` beside a file on a disk that is not its own.
        let system = matches!(name, ".DS_Store" | "Thumbs.db" | "desktop.ini");
        if locked || system || name.starts_with("._") || name.ends_with(".tmp") {
            Self::Nothing
        } else if let Some(agent) = name.strip_suffix(".jsonl") {
            Self::Deletions(agent)
        } else if let Some(agent) = name.strip_suffix(removals::SUFFIX) {
            Self::Removals(agent)
        } else if name.ends_with(".corrupt.log") {
            Self::SetAside
        } else if name.ends_with(".mirrors.log") || name.ends_with(".mirrors.log.damaged") {
            // Cards whose file in the Obsidian vault the plugin still meant to put away.
            Self::LeftBehind
        } else {
            Self::Unknown
        }
    }
}

fn missing(error: &StoreError) -> bool {
    matches!(error, StoreError::Io { kind } if *kind == ErrorKind::NotFound)
}
/// One ordinary file of a directory, without following a link.
fn read(directory: &TrustedDirectory, name: &str) -> Result<String, StoreError> {
    let mut bytes = Vec::new();
    let file = directory.open_file(name)?;
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(StoreError::Corrupt);
    }
    directory.assert_unchanged()?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}
fn child(directory: &Path, name: &str) -> Result<Option<TrustedDirectory>, StoreError> {
    match TrustedDirectory::open(directory).and_then(|parent| parent.open_child(name)) {
        Ok(child) => Ok(Some(child)),
        Err(error) if missing(&error) => Ok(None),
        Err(error) => Err(error),
    }
}
fn full_lines(content: &str) -> impl Iterator<Item = &str> {
    let content = content.trim_start_matches('\u{feff}');
    content.split('\n').filter(|line| !line.trim().is_empty())
}

impl Source {
    fn read(from: &Path) -> Result<Self, Failure> {
        let mut source = Self::default();
        // Beside the tables; and inside, from when one of its directories was the store itself.
        for place in from.parent().into_iter().chain([from]) {
            let what = "the records of what was forgotten";
            let registries =
                child(place, REGISTRIES).map_err(|error| unreadable_source(what, &error))?;
            if let Some(registries) = registries {
                source
                    .registries(&registries)
                    .map_err(|error| unreadable_source(what, &error))?;
            }
        }
        let what = "the file with the verdicts";
        let verdicts = child(from, SENSITIVITY).and_then(|directory| match directory {
            None => Ok(None),
            Some(directory) => match read(&directory, VERDICTS) {
                Ok(content) => Ok(Some(content)),
                Err(error) if missing(&error) => Ok(None),
                Err(error) => Err(error),
            },
        });
        if let Some(content) = verdicts.map_err(|error| unreadable_source(what, &error))? {
            source.verdicts(&content);
        }
        Ok(source)
    }

    fn registries(&mut self, directory: &TrustedDirectory) -> Result<(), StoreError> {
        let mut names = Vec::new();
        for entry in fs::read_dir(directory.path())? {
            names.push(entry?.file_name().to_string_lossy().into_owned());
        }
        names.sort();
        for name in names {
            let agent = match File::of(&name) {
                File::Deletions(agent) => agent,
                File::Removals(agent) => {
                    let (found, unreadable) = Removals::read(&read(directory, &name)?, agent);
                    if unreadable > 0 {
                        *self.unreadable.entry(name.clone()).or_default() += unreadable;
                    }
                    let removed = self.removed.entry(agent.to_owned()).or_default();
                    removed.add(found);
                    continue;
                }
                File::SetAside => {
                    self.set_aside += full_lines(&read(directory, &name)?).count();
                    continue;
                }
                File::LeftBehind => {
                    self.left_behind.insert(inventory::safe_name(&name));
                    continue;
                }
                File::Nothing => continue,
                File::Unknown => {
                    self.unknown.insert(inventory::safe_name(&name));
                    continue;
                }
            };
            let content = read(directory, &name)?;
            let mut unreadable = 0;
            let mut order = Vec::new();
            let mut by_deletion: HashMap<String, Vec<Json>> = HashMap::new();
            for line in full_lines(&content) {
                let row = parse_json(line).ok();
                let Some(row) = row.filter(|row| is_valid_tombstone(row, Some(agent))) else {
                    unreadable += 1;
                    continue;
                };
                let rows = by_deletion.entry(deletion_of(&row)).or_default();
                if rows.is_empty() {
                    order.push(deletion_of(&row));
                }
                rows.push(row);
            }
            if unreadable > 0 {
                *self.unreadable.entry(name.clone()).or_default() += unreadable;
            }
            for deletion in order {
                let rows = &by_deletion[&deletion];
                let status = |row: &&Json, is: &str| string(row, "status") == is;
                let committed = rows.iter().rev().find(|row| status(row, "committed"));
                let last = rows.last().filter(|row| status(row, "attempted"));
                self.open += usize::from(committed.is_none() && last.is_some());
                let Some(row) = committed.or(last) else {
                    self.failed += 1;
                    continue;
                };
                let row = with(
                    row,
                    &[
                        ("tombstoneId", text(&deletion)),
                        ("status", text("committed")),
                        (ADOPTED, Json::Number("1".into())),
                    ],
                );
                self.deletions
                    .entry(agent.to_owned())
                    .or_default()
                    .push(row);
            }
        }
        Ok(())
    }

    fn verdicts(&mut self, content: &str) {
        for line in full_lines(content) {
            let Some((id, level, at)) = verdict(line) else {
                *self.unreadable.entry(VERDICTS.into()).or_default() += 1;
                continue;
            };
            match level {
                None => {}
                Some(Level::Banal) => self.releasing += 1,
                Some(level) => {
                    let kept = self.verdicts.entry(id).or_insert((level, at.clone()));
                    if level > kept.0 {
                        *kept = (level, at);
                    }
                }
            }
        }
    }
}
/// The deletion a row belongs to. An id in place of a missing one does not depend on the run.
fn deletion_of(row: &Json) -> String {
    let id = string(row, "tombstoneId");
    if id.is_empty() {
        derived(&[
            "deletion",
            &string(row, "memoryId"),
            &string(row, "deletedAt"),
        ])
    } else {
        id
    }
}
/// Card, level and time of a line. A level that cannot be read is the strictest; none is none.
fn verdict(line: &str) -> Option<(String, Option<Level>, Value)> {
    let row: Value = serde_json::from_str(line).ok()?;
    let id = match row.get("id")? {
        Value::String(id) if !id.is_empty() => id.clone(),
        Value::Number(id) if id.as_f64() != Some(0.) => id.to_string(),
        _ => return None,
    };
    let level = match &row["sensitivity"] {
        Value::Null => None,
        Value::String(word) => Some(match word.trim().to_lowercase().as_str() {
            "banal" => Level::Banal,
            "personal" => Level::Personal,
            _ => Level::Confidential,
        }),
        _ => Some(Level::Confidential),
    };
    Some((id, level, row["at"].clone()))
}

/// The tables of the store that a plugin wrote: those the source has, and the others.
fn tables(root: &Path, from: &Path) -> Result<(BTreeSet<String>, BTreeSet<String>), Failure> {
    let (mut here, mut elsewhere) = (BTreeSet::new(), BTreeSet::new());
    let all = inventory::agent_tables(root)
        .into_iter()
        .chain(inventory::shared_tables(root));
    for path in all {
        let Some(name) = flat_name(root, &path) else {
            continue;
        };
        let store = Store::open(&path, OpenMode::ReadOnly, None).map_err(target("a table"))?;
        if !store.carries_unverified_origin() {
            continue;
        }
        let in_source = name
            .split('/')
            .fold(from.to_owned(), |at, part| at.join(part));
        let table = fs::symlink_metadata(in_source.join("memories.lance"));
        if table.is_ok_and(|table| table.is_dir()) {
            here.insert(name);
        } else {
            elsewhere.insert(name);
        }
    }
    Ok((here, elsewhere))
}
/// Where the table lies in the flat layout; a generation is the same table embedded anew.
fn flat_name(root: &Path, table: &Path) -> Option<String> {
    let parts = table.strip_prefix(root).ok()?.iter();
    let parts: Vec<_> = parts.map(|part| part.to_str()).collect::<Option<_>>()?;
    let parts = match parts.as_slice() {
        ["generations", _, rest @ ..] => rest,
        all => all,
    };
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// The rows of one agent that the store lacks. `removed` are records already.
fn rows_to_add(
    root: &Path,
    agent: &str,
    theirs: &[Json],
    removed: &[Json],
) -> Result<Vec<Json>, Failure> {
    let registry = TombstoneRegistry::new(root, agent)
        .and_then(|registry| registry.read(false))
        .map_err(target("a record of what was forgotten"))?;
    if registry.corrupt_lines > 0 && !(registry.torn_tail && registry.corrupt_lines == 1) {
        return Err(target("a record of what was forgotten")(
            StoreError::Corrupt,
        ));
    }
    let ours = registry.tombstones.iter().filter(|row| adopted(row));
    let mut known: BTreeSet<String> = ours.clone().map(|row| string(row, "tombstoneId")).collect();
    let mut add = Vec::new();
    // Says that the deletions of this agent were taken over, also if there were none. It hides
    // nothing and is no deletion.
    if !ours.clone().any(|row| string(row, "sourceOp") == RECEIPT) {
        let receipt = json!({"schemaVersion":1,"tombstoneId":uuid::Uuid::new_v4(),
            "memoryId":uuid::Uuid::new_v4(),"agentId":agent,"scope":"agent-private",
            "status":"failed","contentFingerprint":"0".repeat(64),"sourceOp":RECEIPT,ADOPTED:1});
        add.push(parse_json(&receipt.to_string()).unwrap_or(Json::Null));
    }
    let mut theirs: Vec<_> = theirs.to_vec();
    let texts = texts(root, agent, &theirs)?;
    // The plugin's versions differ in whether the fingerprint of a group message covers the line
    // that names its speaker. The card is still there, so both are recorded.
    let mut both = Vec::new();
    for row in &theirs {
        let Some(card) = texts.get(&string(row, "memoryId")) else {
            continue;
        };
        for words in std::iter::once(card.as_str()).chain(without_speaker(card)) {
            let print = content_fingerprint(words);
            if words.trim().is_empty() || print == string(row, "contentFingerprint") {
                continue;
            }
            let id = derived(&["fingerprint", &string(row, "tombstoneId"), &print]);
            both.push(with(
                row,
                &[
                    ("tombstoneId", text(&id)),
                    ("contentFingerprint", text(&print)),
                ],
            ));
        }
    }
    // The plugin closes the versions a card had before with it.
    let earlier = theirs.iter().flat_map(|row| removals::earlier(agent, row));
    both.extend(earlier);
    theirs.append(&mut both);
    theirs.extend_from_slice(removed);
    for row in theirs {
        if known.insert(string(&row, "tombstoneId")) {
            add.push(row);
        }
    }
    Ok(add)
}
/// The words of the forgotten cards, as far as they are still in a table.
fn texts(root: &Path, agent: &str, rows: &[Json]) -> Result<HashMap<String, String>, Failure> {
    let ids: Vec<String> = rows.iter().map(|row| string(row, "memoryId")).collect();
    let mut texts = HashMap::new();
    if ids.is_empty() {
        return Ok(texts);
    }
    let own = inventory::tables_of(root, agent).into_iter();
    let own = own.filter_map(|(path, shared)| (!shared).then_some(path));
    for path in own.chain(inventory::shared_tables(root)) {
        let store = Store::open(&path, OpenMode::ReadOnly, None).map_err(target("a table"))?;
        for part in ids.chunks(500) {
            let part: Vec<&str> = part.iter().map(String::as_str).collect();
            for (id, card) in store.get_many(&part).map_err(target("a table"))? {
                texts.entry(id).or_insert(card.text);
            }
        }
    }
    Ok(texts)
}

/// What a run writes.
struct Plan {
    rows: BTreeMap<String, Vec<Json>>,
    /// The whole new file with the verdicts, if it changes, and how many lines are new.
    verdicts: Option<(String, usize)>,
    note: Record,
    /// The proof is there already.
    proved: bool,
}
fn existing_verdicts(root: &Path) -> Result<String, Failure> {
    let content = child(root, SENSITIVITY).and_then(|directory| match directory {
        None => Ok(String::new()),
        Some(directory) => match read(&directory, VERDICTS) {
            Err(error) if missing(&error) => Ok(String::new()),
            content => content,
        },
    });
    content.map_err(target("the file with the verdicts"))
}
impl Plan {
    fn of(request: &Request, source: &Source, tables: &BTreeSet<String>) -> Result<Self, Failure> {
        let root = &request.root;
        let removed = source.removed.iter().filter(|(_, it)| !it.rows.is_empty());
        let known = source
            .deletions
            .keys()
            .chain(removed.map(|(agent, _)| agent));
        let mut agents: BTreeSet<&str> = known.map(String::as_str).collect();
        // Every agent with a table, so that there is always something the proof can count.
        agents.extend(tables.iter().filter_map(|table| {
            let name = table.rsplit('/').next()?;
            (!table.starts_with('.')).then_some(name)
        }));
        let mut rows = BTreeMap::new();
        for agent in agents {
            let theirs = source.deletions.get(agent).map_or(&[][..], Vec::as_slice);
            let removed = source.removed.get(agent).map_or(&[][..], |it| &it.rows);
            rows.insert(agent.to_owned(), rows_to_add(root, agent, theirs, removed)?);
        }
        let mut deletions = Vec::new();
        for (agent, add) in &rows {
            let before = counted(root, agent).map_err(target("a record of what was forgotten"))?;
            deletions.push(Deletions {
                agent_id: agent.clone(),
                rows: before + add.len(),
            });
        }
        rows.retain(|_, add| !add.is_empty());

        let mut verdicts = existing_verdicts(root)?;
        let mut known: HashMap<String, Level> = HashMap::new();
        for (id, level, _) in full_lines(&verdicts).filter_map(verdict) {
            let level = level.unwrap_or(Level::Banal);
            let kept = known.entry(id).or_insert(level);
            *kept = (*kept).max(level);
        }
        let mut add: Vec<_> = source.verdicts.iter().collect();
        add.retain(|(id, (level, _))| known.get(*id).is_none_or(|known| known < level));
        add.sort_by_key(|(id, _)| *id);
        let added = add.len();
        if added > 0 && !verdicts.is_empty() && !verdicts.ends_with('\n') {
            verdicts.push('\n');
        }
        for (id, (level, at)) in add {
            let line = json!({"id":id,"sensitivity":level.name(),"at":at});
            let _ = writeln!(verdicts, "{line}");
        }
        if verdicts.len() as u64 > MAX_BYTES {
            return Err(failure(
                "E_STORAGE",
                "verdicts-too-large",
                "the verdicts of both stores together are larger than 64 MiB; nothing was changed",
            ));
        }
        let note = Record {
            schema_version: 1,
            at: u64::try_from(request.now_ms).unwrap_or_default(),
            tables: tables.clone(),
            deletions,
            verdict_lines: full_lines(&verdicts).count(),
        };
        // One that cannot be used is written anew.
        let before = imported_deletions::record(root).ok().flatten();
        Ok(Self {
            rows,
            verdicts: (added > 0).then_some((verdicts, added)),
            proved: before.is_some_and(|before| {
                Record {
                    at: note.at,
                    ..before
                } == note
            }),
            note,
        })
    }
    fn changes(&self) -> bool {
        !self.rows.is_empty() || self.verdicts.is_some() || !self.proved
    }
    /// The records first, the proof last: cut off anywhere in between, the store has no proof, or the
    /// one of before, and the same command finishes it.
    fn write(&self, root: &Path, step: Step<'_>) -> Result<(), Failure> {
        let records = target("a record of what was forgotten");
        for (agent, rows) in &self.rows {
            let registry = TombstoneRegistry::new(root, agent).map_err(&records)?;
            registry.append_durable(rows).map_err(&records)?;
            step(agent)?;
        }
        if let Some((content, _)) = &self.verdicts {
            let path = root.join(SENSITIVITY).join(VERDICTS);
            store_serialized(&path, content.as_bytes())
                .map_err(target("the file with the verdicts"))?;
        }
        step(VERDICTS)?;
        if !self.proved {
            let control = root.join("control");
            let mut note = json!(self.note).to_string();
            note.push('\n');
            secure_dir(&control)
                .and_then(|()| store_serialized(&control.join(NOTE), note.as_bytes()))
                .map_err(target("the proof"))?;
        }
        step(NOTE)
    }
}
/// Where a run may be cut off, for tests.
pub(crate) type Step<'a> = &'a dyn Fn(&str) -> Result<(), Failure>;

/// How many deletions of this agent were taken over.
fn counted(root: &Path, agent: &str) -> Result<usize, StoreError> {
    TombstoneRegistry::new(root, agent)?.adopted()
}

/// Whether the deletions and verdicts of the plugin tables in this store are taken over, for
/// `import verify`: `none-needed`, `yes`, `no`, or `incomplete` where the proof is there and what it
/// counts is not; and the plugin tables it does not name.
pub(crate) fn state(root: &Path, plugin_tables: &[PathBuf]) -> (&'static str, Vec<String>) {
    let plugin: BTreeSet<_> = plugin_tables
        .iter()
        .filter_map(|path| flat_name(root, path))
        .collect();
    if plugin.is_empty() {
        return ("none-needed", Vec::new());
    }
    let (state, named) = match imported_deletions::said(root) {
        Ok(None) => ("no", BTreeSet::new()),
        Err(_) => ("incomplete", BTreeSet::new()),
        Ok(Some((named, true))) if plugin.is_subset(&named) => ("yes", named),
        Ok(Some((named, _))) => ("incomplete", named),
    };
    (state, plugin.difference(&named).cloned().collect())
}

/// Say what is taken over, and with `apply` do it.
///
/// # Errors
///
/// [`Failure`]: a path that cannot be used, a source that cannot be read whole, or a store that cannot be
/// written.
pub fn run(request: &Request) -> Result<Outcome, Failure> {
    run_with(request, &|_| Ok(()))
}
pub(crate) fn run_with(request: &Request, step: Step<'_>) -> Result<Outcome, Failure> {
    let directory = |path: &Path, reason, what: &str| {
        let path = path.canonicalize().ok().filter(|path| path.is_dir());
        path.ok_or_else(|| {
            failure(
                "E_NOT_FOUND",
                reason,
                format!("the directory with {what} does not exist"),
            )
        })
    };
    let root = directory(&request.root, "store-root-missing", "the Harness store")?;
    let from = directory(&request.from, "source-root-missing", "the old store")?;
    if root.starts_with(&from) || from.starts_with(&root) || root.parent() == from.parent() {
        return Err(failure(
            "E_INVALID_PARAMS",
            "source-is-target",
            "the old store and the Harness store share a directory; name the store the import read from",
        ));
    }
    let request = &Request {
        root,
        from,
        apply: request.apply,
        skip_unreadable: request.skip_unreadable,
        now_ms: request.now_ms,
    };
    let (tables, elsewhere) = tables(&request.root, &request.from)?;
    if tables.is_empty() && !elsewhere.is_empty() {
        return Err(failure(
            "E_INVALID_PARAMS",
            "source-has-no-such-table",
            "the old store has none of the tables that were imported; name the directory the import read from",
        ));
    }
    let source = Source::read(&request.from)?;
    let plan = Plan::of(request, &source, &tables)?;
    let unreadable: usize = source.unreadable.values().sum();
    let refused = unreadable > 0 && !request.skip_unreadable;
    if request.apply && refused {
        return Err(failure(
            "E_STORAGE",
            "source-damaged",
            format!(
                "{unreadable} lines of the old store cannot be read ({}). Each may name something that was forgotten or is private. Nothing was changed. Repair them there, or accept that they are left out with --skip-unreadable",
                files(&source.unreadable)
            ),
        ));
    }
    if request.apply && !request.skip_unreadable && !source.unknown.is_empty() {
        return Err(failure(
            "E_STORAGE",
            "source-unknown-file",
            format!(
                "beside its records of what was forgotten the old store has files that this version does not know ({}). Each may name something that was forgotten. Nothing was changed. Use a newer version, or accept that they are left out with --skip-unreadable",
                names(&source.unknown)
            ),
        ));
    }
    let changes = plan.changes() && !tables.is_empty();
    if request.apply && changes {
        plan.write(&request.root, step)?;
    }
    Ok(outcome(request, &source, &plan, &elsewhere, changes))
}
fn names(files: &BTreeSet<String>) -> String {
    files.iter().cloned().collect::<Vec<_>>().join(", ")
}
fn files(unreadable: &BTreeMap<String, usize>) -> String {
    let files = unreadable
        .iter()
        .map(|(file, lines)| format!("{file}: {lines}"));
    files.collect::<Vec<_>>().join(", ")
}

fn outcome(
    request: &Request,
    source: &Source,
    plan: &Plan,
    elsewhere: &BTreeSet<String>,
    changes: bool,
) -> Outcome {
    let forgotten: usize = source.deletions.values().map(Vec::len).sum();
    let agents: Vec<_> = plan
        .note
        .deletions
        .iter()
        .map(|taken| {
            let theirs = source.deletions.get(&taken.agent_id).map_or(0, Vec::len);
            let removed = source.removed.get(&taken.agent_id).map_or(0, |it| it.cards);
            let add = plan.rows.get(&taken.agent_id).map_or(0, Vec::len);
            json!({"agentId":taken.agent_id,"forgotten":theirs,"removed":removed,"linesAdded":add})
        })
        .collect();
    let removals =
        |count: fn(&Removals) -> usize| source.removed.values().map(count).sum::<usize>();
    let removed = removals(|it| it.cards);
    let (withdrawn, replaced) = (removals(|it| it.withdrawn), removals(|it| it.replaced));
    let verdicts_added = plan.verdicts.as_ref().map_or(0, |(_, added)| *added);
    let unreadable: usize = source.unreadable.values().sum();
    let applied = request.apply && changes;
    let value = json!({
        "applied": applied,
        "changes": changes,
        "tables": plan.note.tables,
        "tablesNotInSource": elsewhere,
        "agents": agents,
        "forgotten": forgotten,
        "openAttemptsCountedAsForgotten": source.open,
        "failedAttemptsLeftOut": source.failed,
        "setAsideByThePlugin": source.set_aside,
        "removed": {"cards": removed, "cameBack": withdrawn, "replacedByNewerCopy": replaced},
        "leftBehind": source.left_behind,
        "unknownFiles": source.unknown,
        "verdicts": {"inSource": source.verdicts.len(), "added": verdicts_added,
            "releasingLeftOut": source.releasing},
        "unreadableLines": source.unreadable,
    });
    let mut human = String::new();
    let _ = writeln!(
        human,
        "forgotten in the old store: {forgotten}{}",
        match source.open {
            0 => String::new(),
            open => format!(" (of these {open} that were cut off there; they count as forgotten)"),
        }
    );
    let _ = writeln!(
        human,
        "removed there, while the same words are allowed again: {removed}"
    );
    for agent in &agents {
        let _ = writeln!(
            human,
            "  {}: {} forgotten, {} removed, {} lines to add",
            agent["agentId"].as_str().unwrap_or("?"),
            agent["forgotten"],
            agent["removed"],
            agent["linesAdded"]
        );
    }
    if withdrawn + replaced > 0 {
        let _ = writeln!(
            human,
            "  {withdrawn} cards came back there and {replaced} copies have a newer one in their place; nothing is taken over about them"
        );
    }
    let _ = writeln!(
        human,
        "private or confidential there: {} cards, {verdicts_added} to add",
        source.verdicts.len()
    );
    if source.releasing > 0 {
        let _ = writeln!(
            human,
            "  {} verdicts that would release a card are left out",
            source.releasing
        );
    }
    if source.failed > 0 {
        let _ = writeln!(
            human,
            "  {} deletions failed there; those cards are still there",
            source.failed
        );
    }
    if source.set_aside > 0 {
        let _ = writeln!(
            human,
            "  {} broken-off lines that the plugin set aside are left out",
            source.set_aside
        );
    }
    if unreadable > 0 {
        let _ = writeln!(
            human,
            "{unreadable} lines cannot be read ({}){}",
            files(&source.unreadable),
            if request.skip_unreadable {
                ", they are left out"
            } else {
                ": --apply refuses until they are repaired, or with --skip-unreadable leaves them out"
            }
        );
    }
    if !source.unknown.is_empty() {
        let _ = writeln!(
            human,
            "this version does not know these files beside the records: {}{}",
            names(&source.unknown),
            if request.skip_unreadable {
                ", they are left out"
            } else {
                ": --apply refuses, or with --skip-unreadable leaves them out"
            }
        );
    }
    if !source.left_behind.is_empty() {
        let _ = writeln!(
            human,
            "stays there, it is about files of the Obsidian vault: {}",
            names(&source.left_behind)
        );
    }
    if !elsewhere.is_empty() {
        let _ = writeln!(
            human,
            "not in the old store, so nothing is said about them: {}",
            names(elsewhere)
        );
    }
    human.push_str(if applied {
        "taken over"
    } else if !changes && plan.note.tables.is_empty() {
        "this store has no table of a plugin; there is nothing to take over"
    } else if !changes {
        "everything is taken over already"
    } else {
        "nothing was changed; --apply does it"
    });
    Outcome { value, human }
}
