//! `knowledge-to-person`: copies of cards that were promoted into a workspace before the origin check go
//! to the file of their person (RS2-7g).
//!
//! `memory/KNOWLEDGE.md` of a workspace is open to the file tools of every chat. A copy leaves it if it
//! still is what the promotion wrote, its card certainly belongs to one person, and recall would not show
//! that card in every chat. Everything else stays: what somebody wrote by hand, copies somebody changed,
//! and those whose card is gone or names nobody.
//!
//! The old files are kept aside first, then the copy is added to the file of the person, and only then it
//! leaves the workspace. A workspace is found by the agents of the Harness home, because the key of a card
//! can name a directory from another computer. If the command is cut off in between, the copy lies in both files, and the next
//! run finds its marker and finishes. It takes the locks of a promotion, so the two never write at once.

use super::{
    conflict_file as io,
    promoted_copy::{
        copies, read, there, Copy, Locks, Rest, BACKUPS, DOCUMENT, KEPT_PERSON, KEPT_WORKSPACE,
        MARKER,
    },
};
use crate::{
    contract::{Cancel, EngineError, StoreError},
    recall::{
        knowledge::{private_key_of, CACHE_NAME, PRIVATE_MAX_BYTES, PRIVATE_ROOT},
        origin::forecast::{predict, Seen},
    },
    store::directory::TrustedDirectory,
    workspace_key::Workplaces,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
};

const HEADER: &str = "# Knowledge\n";

/// What a run did, or without `apply` would do.
#[derive(Default)]
struct Numbers {
    files: usize,
    changed_files: usize,
    copies: usize,
    moved: usize,
    already_there: usize,
    notes: usize,
    without_marker: usize,
    changed: usize,
    gone: usize,
    elsewhere: usize,
    nobody: usize,
    everywhere: usize,
    full: usize,
    locked: usize,
    without_workspace: usize,
    without_file: usize,
}

/// Where the command may be cut off, for tests.
pub(crate) type Step<'a> = &'a dyn Fn(&str) -> Result<(), EngineError>;

/// A workspace whose file is looked at.
pub(crate) struct Workspace {
    /// The agent that works there, unless only cards name the directory.
    pub agent: Option<String>,
    /// What its cards are filed under.
    pub key: String,
    pub directory: PathBuf,
}

/// Which workspaces to look at, given the agents that have cards and the keys on them.
pub(crate) type Find<'a> = &'a dyn Fn(
    &BTreeSet<&str>,
    &BTreeSet<&str>,
) -> Result<(Vec<Workspace>, Vec<String>), EngineError>;

/// Say how many copies would move out of the workspaces the cards of this store base name. Those can be
/// directories of another computer, so nothing is changed on their word.
///
/// # Errors
///
/// A table, a deletion registry or a file that is there and cannot be read.
pub fn knowledge_to_person_forecast(base: &Path, now: i64) -> Result<Value, EngineError> {
    let named = |_: &BTreeSet<&str>, keys: &BTreeSet<&str>| {
        let workspace = |key: &&str| {
            let directory = key.strip_prefix("workspace-dir:v1:")?;
            Some(Workspace {
                agent: None,
                key: (*key).to_owned(),
                directory: directory.into(),
            })
        };
        Ok((keys.iter().filter_map(workspace).collect(), Vec::new()))
    };
    move_copies(base, now, false, &|_| Ok(()), &named)
}

/// Move the promoted copies out of the workspaces of all agents of this Harness home, or say how many would
/// move. The answer is numbers, the agents without a workspace, and after a change the directory with the
/// old files.
///
/// # Errors
///
/// Why it stopped: a configuration or a key file that cannot be used, or a table, a deletion registry or a
/// file that is there and cannot be read, or cannot be written.
pub fn knowledge_to_person(home: &Path, now: i64, apply: bool) -> Result<Value, String> {
    let home = Workplaces::open(home).map_err(|failure| failure.message)?;
    if !home.base().is_dir() {
        return Err("this home has no memory store yet".to_owned());
    }
    let find = |with_cards: &BTreeSet<&str>, _: &BTreeSet<&str>| {
        let mut agents = home.agents();
        agents.extend(with_cards.iter().map(|agent| (*agent).to_owned()));
        let mut found = (Vec::new(), Vec::new());
        for agent in agents {
            match home.of(&agent)? {
                Some((key, directory)) => found.0.push(Workspace {
                    agent: Some(agent),
                    key,
                    directory,
                }),
                None => found.1.push(agent),
            }
        }
        Ok(found)
    };
    move_copies(home.base(), now, apply, &|_| Ok(()), &find).map_err(|error| error.to_string())
}

pub(crate) fn move_copies(
    base: &Path,
    now: i64,
    apply: bool,
    step: Step<'_>,
    find: Find<'_>,
) -> Result<Value, EngineError> {
    let base = &base.canonicalize().map_err(StoreError::from)?;
    let cards = predict(base, now)?.cards;
    let agents = cards.iter().map(|card| card.whose.agent.as_str()).collect();
    let mut by_key = BTreeMap::<&str, HashMap<&str, Vec<&Seen>>>::new();
    for card in &cards {
        let known = by_key.entry(&card.whose.workspace).or_default();
        known.entry(&card.id).or_default().push(card);
    }
    let (workspaces, mut nowhere) = find(&agents, &by_key.keys().copied().collect())?;
    let all: HashSet<&str> = cards.iter().map(|card| card.id.as_str()).collect();
    let none = HashMap::new();
    let run = Run {
        base: TrustedDirectory::open(base)?,
        backup: format!("{now}-{}", uuid::Uuid::new_v4().simple()),
        step,
    };
    let mut numbers = Numbers::default();
    for (at, workspace) in workspaces.iter().enumerate() {
        let cards = Cards {
            here: by_key.get(workspace.key.as_str()).unwrap_or(&none),
            all: &all,
        };
        if !run.workspace(at, &workspace.directory, &cards, apply, &mut numbers)? {
            numbers.without_workspace += 1;
            nowhere.extend(workspace.agent.clone());
        }
    }
    nowhere.sort();
    let backup = (apply && numbers.changed_files > 0).then(|| format!("{BACKUPS}/{}", run.backup));
    Ok(json!({
        "applied": apply,
        "files": numbers.files,
        "workspacesWithoutFile": numbers.without_file,
        "workspacesNotFound": numbers.without_workspace,
        "agentsWithoutWorkspace": nowhere,
        "changedFiles": numbers.changed_files,
        "copies": numbers.copies,
        "moved": numbers.moved,
        "alreadyInPersonFile": numbers.already_there,
        "notesKept": numbers.notes,
        "stay": {
            "readInEveryChat": numbers.everywhere,
            "withoutProvedPerson": numbers.nobody,
            "cardGone": numbers.gone,
            "cardOfAnotherWorkspace": numbers.elsewhere,
            "changedByHand": numbers.changed,
            "withoutMarker": numbers.without_marker,
            "personFileFull": numbers.full,
        },
        "busyFiles": numbers.locked,
        "backup": backup,
    }))
}

/// The new texts of one workspace: of its own file, and of the persons' files by their key, each with the
/// text it had.
struct Plan {
    workspace: String,
    persons: BTreeMap<String, (Option<String>, String)>,
}

/// The live cards by their id.
struct Cards<'a> {
    /// Those filed under the key of the workspace.
    here: &'a HashMap<&'a str, Vec<&'a Seen>>,
    all: &'a HashSet<&'a str>,
}

struct Run<'a> {
    base: TrustedDirectory,
    backup: String,
    step: Step<'a>,
}

impl Run<'_> {
    /// `false` if there is no such directory.
    fn workspace(
        &self,
        at: usize,
        path: &Path,
        cards: &Cards<'_>,
        apply: bool,
        numbers: &mut Numbers,
    ) -> Result<bool, EngineError> {
        let Some(root) = there(TrustedDirectory::open(path))? else {
            return Ok(false);
        };
        let text = match there(root.open_child("memory"))? {
            Some(memory) => read(&memory, DOCUMENT, &Cancel::never())?.map(|text| (memory, text)),
            None => None,
        };
        let Some((memory, text)) = text else {
            numbers.without_file += 1;
            return Ok(true);
        };
        let mut found = Numbers::default();
        let mut plan = self.plan(&text, cards, &mut found)?;
        numbers.files += 1;
        if apply && plan.is_some() {
            let adaptive = root.create_child(".adaptive-learning")?;
            let Some(locks) = Locks::take(&adaptive)? else {
                numbers.locked += 1;
                return Ok(true);
            };
            // Asked again, now that nobody else writes.
            let text = read(&memory, DOCUMENT, &Cancel::never())?.unwrap_or_default();
            found = Numbers::default();
            plan = self.plan(&text, cards, &mut found)?;
            if let Some(plan) = &plan {
                self.write(at, &memory, &text, plan, &locks)?;
                // It holds the text of every section. Recall makes it anew.
                there(adaptive.remove_file(CACHE_NAME))?;
            }
        }
        numbers.changed_files += usize::from(plan.is_some());
        numbers.add(&found);
        Ok(true)
    }

    /// What moves out of `text`. `None` where nothing does.
    fn plan(
        &self,
        text: &str,
        cards: &Cards<'_>,
        numbers: &mut Numbers,
    ) -> Result<Option<Plan>, EngineError> {
        let (copies, without_marker) = copies(text);
        numbers.copies = copies.len() + without_marker.len();
        numbers.without_marker = without_marker.len();
        let mut persons = BTreeMap::<String, (Option<String>, String)>::new();
        let mut rest = Rest::of(text);
        for copy in &copies {
            let Some(card) = owner(copy, cards, numbers) else {
                continue;
            };
            let whose = &card.whose;
            let key = private_key_of(&whose.agent, &whose.person, &whose.workspace)
                .ok_or(StoreError::Corrupt)?;
            if !persons.contains_key(&key) {
                let old = self.person(&key)?;
                let new = old.clone().unwrap_or_else(|| HEADER.to_owned());
                persons.insert(key.clone(), (old, new));
            }
            let (_, file) = persons.get_mut(&key).ok_or(StoreError::Corrupt)?;
            if file.contains(&format!("{MARKER}{} -->", copy.digest)) {
                numbers.already_there += 1;
            } else {
                let end = if file.ends_with('\n') { "" } else { "\n" };
                let added = format!("{end}\n{}", copy.text);
                if file.len() + added.len() > PRIVATE_MAX_BYTES {
                    numbers.full += 1;
                    continue;
                }
                file.push_str(&added);
                numbers.moved += 1;
            }
            numbers.notes += usize::from(copy.note);
            rest.leave_out(copy);
        }
        let Some(rest) = rest.changed() else {
            return Ok(None);
        };
        persons.retain(|_, (old, new)| old.as_ref() != Some(new));
        Ok(Some(Plan {
            workspace: rest,
            persons,
        }))
    }

    /// The file of a person as it is.
    fn person(&self, key: &str) -> Result<Option<String>, EngineError> {
        let place = self.base.open_child(PRIVATE_ROOT);
        match there(place.and_then(|root| root.open_child(key)))? {
            Some(place) => read(&place, DOCUMENT, &Cancel::never()),
            None => Ok(None),
        }
    }

    fn write(
        &self,
        at: usize,
        memory: &TrustedDirectory,
        old: &str,
        plan: &Plan,
        locks: &Locks,
    ) -> Result<(), EngineError> {
        let cancel = Cancel::never();
        let held = || locks.held();
        let put = |directory: &TrustedDirectory, name: &str, old: Option<&str>, new: &str| {
            let old = old.map(str::as_bytes);
            io::replace(directory, name, old, new.as_bytes(), &cancel, &held)
        };
        let backup = self.base.create_child(BACKUPS)?;
        let backup = backup.create_child(&self.backup)?;
        let backup = backup.create_child(&at.to_string())?;
        put(&backup, KEPT_WORKSPACE, None, old)?;
        for (key, (old, _)) in &plan.persons {
            if let Some(old) = old {
                put(&backup, &format!("{KEPT_PERSON}{key}.md"), None, old)?;
            }
        }
        let place = memory.path().join(DOCUMENT);
        let place = json!({KEPT_WORKSPACE:place.to_string_lossy()});
        put(&backup, "place.json", None, &place.to_string())?;
        (self.step)("kept-aside")?;
        for (key, (old, new)) in &plan.persons {
            let place = self.base.create_child(PRIVATE_ROOT)?.create_child(key)?;
            put(&place, DOCUMENT, old.as_deref(), new)?;
        }
        (self.step)("in-person-file")?;
        put(memory, DOCUMENT, Some(old), &plan.workspace)
    }
}

/// The card this copy is of, if the copy may move. Otherwise the reason is counted.
fn owner<'a>(copy: &Copy<'_>, cards: &Cards<'a>, numbers: &mut Numbers) -> Option<&'a Seen> {
    let Some(known) = cards.here.get(copy.id) else {
        if cards.all.contains(copy.id) {
            numbers.elsewhere += 1;
        } else {
            numbers.gone += 1;
        }
        return None;
    };
    let written_for = |card: &&&Seen| copy.is_as_written_for(&card.whose.agent);
    let Some(card) = known.iter().find(written_for) else {
        numbers.changed += 1;
        return None;
    };
    if card.everywhere() {
        numbers.everywhere += 1;
        return None;
    }
    if !card.whose.alone || !card.whose.person.starts_with("user:v2:") {
        numbers.nobody += 1;
        return None;
    }
    Some(card)
}

impl Numbers {
    fn add(&mut self, other: &Self) {
        self.copies += other.copies;
        self.moved += other.moved;
        self.already_there += other.already_there;
        self.notes += other.notes;
        self.without_marker += other.without_marker;
        self.changed += other.changed;
        self.gone += other.gone;
        self.elsewhere += other.elsewhere;
        self.nobody += other.nobody;
        self.everywhere += other.everywhere;
        self.full += other.full;
    }
}
