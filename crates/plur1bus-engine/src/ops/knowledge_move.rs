//! `knowledge-to-person`: copies of cards that were promoted into a workspace before the origin check go
//! to the file of their person (RS2-7g).
//!
//! `memory/KNOWLEDGE.md` of a workspace is open to the file tools of every chat. A copy leaves it if it
//! still is what the promotion wrote, its card certainly belongs to one person, and recall would not show
//! that card in every chat. Everything else stays: what somebody wrote by hand, copies somebody changed,
//! and those whose card is gone or names nobody.
//!
//! The old files are kept aside first, then the copy is added to the file of the person, and only then it
//! leaves the workspace. If the command is cut off in between, the copy lies in both files, and the next
//! run finds its marker and finishes. It takes the locks of a promotion, so the two never write at once.

use super::conflict_file as io;
use crate::{
    contract::{Cancel, EngineError, StoreError},
    recall::{
        knowledge::{
            card_of, heading_of, private_key_of, CACHE_NAME, PRIVATE_MAX_BYTES, PRIVATE_ROOT,
        },
        origin::forecast::{predict, Seen},
    },
    store::{
        directory::TrustedDirectory,
        lock::{Lock, LockGuard},
    },
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    time::Duration,
};

const BACKUPS: &str = "_knowledge-backup";
const DOCUMENT: &str = "KNOWLEDGE.md";
const HEADER: &str = "# Knowledge\n";
const MARKER: &str = "<!-- plur1bus-promotion:";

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
    nobody: usize,
    everywhere: usize,
    full: usize,
    locked: usize,
}

/// One promoted copy as it stands in a file.
struct Copy<'a> {
    /// From the marker to the end of the quote.
    text: &'a str,
    start: usize,
    digest: &'a str,
    date: &'a str,
    id: &'a str,
    /// The card text the quote holds.
    quoted: String,
    /// Somebody wrote something below it.
    note: bool,
}

/// Where the command may be cut off, for tests.
pub(crate) type Step<'a> = &'a dyn Fn(&str) -> Result<(), EngineError>;

/// Move the promoted copies of all workspaces of this store base, or say how many would move. The answer
/// is numbers, and after a change the directory with the old files.
///
/// # Errors
///
/// A table, a deletion registry or a file that is there and cannot be read, or cannot be written.
pub fn knowledge_to_person(base: &Path, now: i64, apply: bool) -> Result<Value, EngineError> {
    move_copies(base, now, apply, &|_| Ok(()))
}

pub(crate) fn move_copies(
    base: &Path,
    now: i64,
    apply: bool,
    step: Step<'_>,
) -> Result<Value, EngineError> {
    let base = &base.canonicalize().map_err(StoreError::from)?;
    let cards = predict(base, now)?.cards;
    let mut workspaces = BTreeMap::<&str, HashMap<&str, Vec<&Seen>>>::new();
    for card in &cards {
        if let Some(path) = card.whose.workspace.strip_prefix("workspace-dir:v1:") {
            let known = workspaces.entry(path).or_default();
            known.entry(&card.id).or_default().push(card);
        }
    }
    let run = Run {
        base: TrustedDirectory::open(base)?,
        backup: format!("{now}-{}", uuid::Uuid::new_v4().simple()),
        step,
    };
    let mut numbers = Numbers::default();
    for (at, (path, cards)) in workspaces.iter().enumerate() {
        run.workspace(at, Path::new(path), cards, apply, &mut numbers)?;
    }
    let backup = (apply && numbers.changed_files > 0).then(|| format!("{BACKUPS}/{}", run.backup));
    Ok(json!({
        "applied": apply,
        "files": numbers.files,
        "changedFiles": numbers.changed_files,
        "copies": numbers.copies,
        "moved": numbers.moved,
        "alreadyInPersonFile": numbers.already_there,
        "notesKept": numbers.notes,
        "stay": {
            "readInEveryChat": numbers.everywhere,
            "withoutProvedPerson": numbers.nobody,
            "cardGone": numbers.gone,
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

struct Run<'a> {
    base: TrustedDirectory,
    backup: String,
    step: Step<'a>,
}

impl Run<'_> {
    fn workspace(
        &self,
        at: usize,
        path: &Path,
        cards: &HashMap<&str, Vec<&Seen>>,
        apply: bool,
        numbers: &mut Numbers,
    ) -> Result<(), EngineError> {
        let memory =
            TrustedDirectory::open(path).and_then(|root| Ok((root.open_child("memory")?, root)));
        let Some((memory, root)) = there(memory)? else {
            return Ok(());
        };
        let Some(text) = read(&memory, DOCUMENT)? else {
            return Ok(());
        };
        let mut found = Numbers::default();
        let mut plan = self.plan(&text, cards, &mut found)?;
        numbers.files += 1;
        if apply && plan.is_some() {
            let adaptive = root.create_child(".adaptive-learning")?;
            let Some(locks) = Locks::take(&adaptive)? else {
                numbers.locked += 1;
                return Ok(());
            };
            // Asked again, now that nobody else writes.
            let text = read(&memory, DOCUMENT)?.unwrap_or_default();
            found = Numbers::default();
            plan = self.plan(&text, cards, &mut found)?;
            if let Some(plan) = &plan {
                self.write(at, &memory, &text, plan, &locks)?;
                // It holds the text of every section. Recall makes it anew.
                match adaptive.remove_file(CACHE_NAME) {
                    Ok(()) => {}
                    Err(error) if missing(&error) => {}
                    Err(error) => return Err(error.into()),
                }
            }
        }
        numbers.changed_files += usize::from(plan.is_some());
        numbers.add(&found);
        Ok(())
    }

    /// What moves out of `text`. `None` where nothing does.
    fn plan(
        &self,
        text: &str,
        cards: &HashMap<&str, Vec<&Seen>>,
        numbers: &mut Numbers,
    ) -> Result<Option<Plan>, EngineError> {
        let (copies, without_marker) = copies(text);
        numbers.copies = copies.len() + without_marker;
        numbers.without_marker = without_marker;
        let mut persons = BTreeMap::<String, (Option<String>, String)>::new();
        let mut rest = String::with_capacity(text.len());
        let mut done = 0;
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
            rest.push_str(&text[done..copy.start]);
            done = copy.start + copy.text.len();
            if copy.note {
                numbers.notes += 1;
                rest.push_str(&format!("## {}\n", copy.date));
            } else if rest.ends_with("\n\n") {
                // The empty line the promotion put in front.
                rest.pop();
            }
        }
        if done == 0 {
            return Ok(None);
        }
        rest.push_str(&text[done..]);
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
            Some(place) => read(&place, DOCUMENT),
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
        put(&backup, "workspace.md", None, old)?;
        for (key, (old, _)) in &plan.persons {
            if let Some(old) = old {
                put(&backup, &format!("person-{key}.md"), None, old)?;
            }
        }
        let place = memory.path().join(DOCUMENT);
        let place = json!({"workspace.md":place.to_string_lossy()});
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
fn owner<'a>(
    copy: &Copy<'_>,
    cards: &HashMap<&str, Vec<&'a Seen>>,
    numbers: &mut Numbers,
) -> Option<&'a Seen> {
    let Some(known) = cards.get(copy.id) else {
        numbers.gone += 1;
        return None;
    };
    let written_for = |card: &&&Seen| {
        let mut hash = Sha256::new();
        for part in [card.whose.agent.as_str(), copy.id] {
            hash.update(part.as_bytes());
            hash.update([0]);
        }
        hash.update(copy.quoted.as_bytes());
        format!("{:x}", hash.finalize()) == copy.digest
    };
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

/// The promoted copies in a file, and how many sections name a card but are not as a promotion writes them.
fn copies(text: &str) -> (Vec<Copy<'_>>, usize) {
    let mut lines = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        lines.push((at, line.strip_suffix('\n').unwrap_or(line)));
        at += line.len();
    }
    let line = |index: usize| lines.get(index).map(|(_, line)| *line);
    let mut copies = Vec::new();
    let mut without_marker = 0;
    let mut index = 0;
    while let Some(first) = line(index) {
        let head = digest_of(first).zip(line(index + 1).and_then(date_and_id));
        let Some((digest, (date, id))) = head.filter(|_| line(index + 2) == Some("")) else {
            let names_a_card = heading_of(first).is_some_and(|heading| card_of(&heading).is_some());
            without_marker += usize::from(names_a_card);
            index += 1;
            continue;
        };
        let start = lines[index].0;
        index += 3;
        let mut quote = Vec::new();
        while let Some(quoted) = line(index).and_then(|line| line.strip_prefix('>')) {
            quote.push(quoted.strip_prefix(' ').unwrap_or(quoted));
            index += 1;
        }
        let end = lines.get(index).map_or(text.len(), |(at, _)| *at);
        let quoted = quote.join("\n").replace("&lt;", "<").replace("&gt;", ">");
        let below = lines[index.min(lines.len())..]
            .iter()
            .map(|(_, line)| *line);
        let note = below
            .take_while(|line| heading_of(line).is_none() && digest_of(line).is_none())
            .any(|line| !line.trim().is_empty());
        copies.push(Copy {
            text: &text[start..end],
            start,
            digest,
            date,
            id,
            quoted: quoted.replace("&amp;", "&"),
            note,
        });
    }
    (copies, without_marker)
}

/// What the marker line of a copy holds.
fn digest_of(line: &str) -> Option<&str> {
    let digest = line.strip_prefix(MARKER)?.strip_suffix(" -->")?;
    let hex = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    (digest.len() == 64 && digest.bytes().all(hex)).then_some(digest)
}

/// `## <date> · <id>`, exactly as a promotion writes it.
fn date_and_id(line: &str) -> Option<(&str, &str)> {
    let (date, id) = line.strip_prefix("## ")?.split_once(" · ")?;
    let dated = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok();
    (dated && uuid::Uuid::parse_str(id).is_ok()).then_some((date, id))
}

/// The locks of a promotion into this workspace.
struct Locks {
    directory: TrustedDirectory,
    update: LockGuard,
    pending: LockGuard,
}

impl Locks {
    fn take(adaptive: &TrustedDirectory) -> Result<Option<Self>, StoreError> {
        let take = |name: &str, stale: u64| {
            let path = adaptive.path().join(name);
            Lock::try_acquire(&path, Duration::from_secs(stale), None)
        };
        let Some(update) = take("knowledge-update.lock", 300)? else {
            return Ok(None);
        };
        let Some(pending) = take("knowledge-pending.lock", 60)? else {
            return Ok(None);
        };
        Ok(Some(Self {
            directory: TrustedDirectory::open(adaptive.path())?,
            update,
            pending,
        }))
    }

    fn held(&self) -> Result<(), EngineError> {
        self.directory.assert_unchanged()?;
        if self.update.is_owned() && self.pending.is_owned() {
            Ok(())
        } else {
            Err(StoreError::Busy.into())
        }
    }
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
        self.nobody += other.nobody;
        self.everywhere += other.everywhere;
        self.full += other.full;
    }
}

fn read(directory: &TrustedDirectory, name: &str) -> Result<Option<String>, EngineError> {
    let bytes = io::read(directory, name, io::MAX_BYTES, &Cancel::never())?;
    let text = bytes.map(String::from_utf8).transpose();
    text.map_err(|_| StoreError::Corrupt.into())
}

fn missing(error: &StoreError) -> bool {
    matches!(
        error,
        StoreError::Io {
            kind: std::io::ErrorKind::NotFound
        }
    )
}

fn there<T>(found: Result<T, StoreError>) -> Result<Option<T>, StoreError> {
    match found {
        Ok(found) => Ok(Some(found)),
        Err(error) if missing(&error) => Ok(None),
        Err(error) => Err(error),
    }
}
