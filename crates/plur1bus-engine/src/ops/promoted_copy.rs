//! The copies of cards that a promotion wrote into a `KNOWLEDGE.md`, and how one is taken out again.
//!
//! The marker of a copy is a hash over the agent, the ID and the text of its card, and the text stands
//! below it as a quote. So the file alone proves that a copy still is what the promotion wrote. Only
//! such a copy is ever touched: the file belongs to the user, and every other byte stays.
//!
//! Once a card is forgotten its copies go too ([`take_out`]). Recall leaves them out anyway, but the
//! workspace is open to the file tools of every chat. `forget` does it after its deletion is on record,
//! and the recovery pass makes up for what was not possible then ([`super::tombstone_refs`]).

use super::conflict_file as io;
use crate::{
    context::workspace_keys::edit::KeyFile,
    contract::{AgentId, Cancel, EngineError, HostServices, StoreError},
    jobs::dream_diary::TakenOut,
    recall::knowledge::{card_of, heading_of, CACHE_NAME, PRIVATE_ROOT},
    store::{
        directory::TrustedDirectory,
        lock::{Lock, LockGuard},
    },
};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

pub(super) const DOCUMENT: &str = "KNOWLEDGE.md";
pub(super) const MARKER: &str = "<!-- plur1bus-promotion:";

/// One promoted copy as it stands in a file.
pub(super) struct Copy<'a> {
    /// From the marker to the end of the quote.
    pub text: &'a str,
    pub start: usize,
    pub digest: &'a str,
    pub date: &'a str,
    pub id: &'a str,
    /// The card text the quote holds.
    quoted: String,
    /// Somebody wrote something below it.
    pub note: bool,
    /// How its lines end. An editor may have turned every line break into that of Windows.
    line_break: &'static str,
}

impl Copy<'_> {
    /// Whether it still is what a promotion wrote for a card of `agent`.
    pub(super) fn is_as_written_for(&self, agent: &str) -> bool {
        let mut hash = Sha256::new();
        for part in [agent, self.id] {
            hash.update(part.as_bytes());
            hash.update([0]);
        }
        hash.update(self.quoted.as_bytes());
        format!("{:x}", hash.finalize()) == self.digest
    }
}

/// The promoted copies in a file, and the cards that are named by a section which is not as a promotion
/// writes it.
pub(super) fn copies(text: &str) -> (Vec<Copy<'_>>, Vec<String>) {
    let mut lines = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        lines.push((at, line.strip_suffix('\n').unwrap_or(line)));
        at += line.len();
    }
    let raw = |index: usize| lines.get(index).map(|(_, line)| *line);
    let mut copies = Vec::new();
    let mut without_marker = Vec::new();
    let mut index = 0;
    while let Some(first) = raw(index) {
        // Told by the marker: the text of a card can have line breaks of either kind.
        let (end_of_line, line_break) = if first.ends_with('\r') {
            ("\r", "\r\n")
        } else {
            ("", "\n")
        };
        let line = |index| raw(index).and_then(|line| line.strip_suffix(end_of_line));
        let head = line(index)
            .and_then(digest_of)
            .zip(line(index + 1).and_then(date_and_id));
        let Some((digest, (date, id))) = head.filter(|_| line(index + 2) == Some("")) else {
            let heading = heading_of(first);
            without_marker.extend(heading.as_deref().and_then(card_of).map(str::to_owned));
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
            .take_while(|line| heading_of(line).is_none() && digest_of(line.trim_end()).is_none())
            .any(|line| !line.trim().is_empty());
        copies.push(Copy {
            text: &text[start..end],
            start,
            digest,
            date,
            id,
            quoted: quoted.replace("&amp;", "&"),
            note,
            line_break,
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

/// A file without some of its copies, which are left out in their order.
pub(super) struct Rest<'a> {
    text: &'a str,
    rest: String,
    done: usize,
}

impl<'a> Rest<'a> {
    pub(super) fn of(text: &'a str) -> Self {
        Self {
            text,
            rest: String::with_capacity(text.len()),
            done: 0,
        }
    }

    /// What somebody wrote below the copy stays, under a heading with the date alone.
    pub(super) fn leave_out(&mut self, copy: &Copy<'_>) {
        self.rest.push_str(&self.text[self.done..copy.start]);
        self.done = copy.start + copy.text.len();
        let line_break = copy.line_break;
        if copy.note {
            self.rest.push_str(&format!("## {}{line_break}", copy.date));
        } else if self.rest.ends_with(&line_break.repeat(2)) {
            // The empty line the promotion put in front.
            self.rest.truncate(self.rest.len() - line_break.len());
        }
    }

    /// The text that is left; `None` if nothing was left out.
    pub(super) fn changed(mut self) -> Option<String> {
        self.rest.push_str(&self.text[self.done..]);
        (self.done > 0).then_some(self.rest)
    }
}

/// The locks of a promotion into this workspace.
pub(super) struct Locks {
    directory: TrustedDirectory,
    update: LockGuard,
    pending: LockGuard,
}

impl Locks {
    pub(super) fn take(adaptive: &TrustedDirectory) -> Result<Option<Self>, StoreError> {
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

    pub(super) fn held(&self) -> Result<(), EngineError> {
        self.directory.assert_unchanged()?;
        if self.update.is_owned() && self.pending.is_owned() {
            Ok(())
        } else {
            Err(StoreError::Busy.into())
        }
    }
}

pub(super) fn read(
    directory: &TrustedDirectory,
    name: &str,
    cancel: &Cancel,
) -> Result<Option<String>, EngineError> {
    let bytes = io::read(directory, name, io::MAX_BYTES, cancel)?;
    let text = bytes.map(String::from_utf8).transpose();
    text.map_err(|_| StoreError::Corrupt.into())
}

pub(super) fn there<T>(found: Result<T, StoreError>) -> Result<Option<T>, StoreError> {
    match found {
        Ok(found) => Ok(Some(found)),
        Err(StoreError::Io {
            kind: std::io::ErrorKind::NotFound,
        }) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Where the copies of an agent's cards can be.
struct Places {
    /// The directory it works in now. The key of a card can name another one, also of another computer.
    workspace: Option<TrustedDirectory>,
    memory: Option<TrustedDirectory>,
    /// The files of the persons, of every agent: a copy tells itself whose it is.
    persons: Vec<TrustedDirectory>,
}

impl Places {
    fn of(host: &dyn HostServices, base: &Path, agent: &str) -> Result<Self, EngineError> {
        let agent = agent.parse::<AgentId>().ok();
        let named = agent.map(|agent| host.workspace_dir(&agent)).transpose()?;
        let workspace = named
            .flatten()
            .map(|path| there(TrustedDirectory::open(&path)))
            .transpose()?
            .flatten();
        let memory = workspace
            .as_ref()
            .map(|workspace| there(workspace.open_child("memory")))
            .transpose()?
            .flatten();
        let private = there(TrustedDirectory::open(base))?
            .map(|base| there(base.open_child(PRIVATE_ROOT)))
            .transpose()?
            .flatten();
        let mut persons = Vec::new();
        if let Some(private) = private {
            for entry in fs::read_dir(private.path()).map_err(StoreError::from)? {
                let entry = entry.map_err(StoreError::from)?;
                // Not what a file manager leaves there.
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    if let Ok(name) = entry.file_name().into_string() {
                        persons.extend(there(private.open_child(&name))?);
                    }
                }
            }
        }
        Ok(Self {
            workspace,
            memory,
            persons,
        })
    }

    fn files(&self) -> impl Iterator<Item = &TrustedDirectory> {
        self.memory.iter().chain(&self.persons)
    }

    /// Recall keeps the text of every section there, and makes it anew.
    fn drop_cache(&self) -> Result<(), StoreError> {
        let adaptive = self
            .workspace
            .as_ref()
            .map(|workspace| there(workspace.open_child(".adaptive-learning")))
            .transpose()?
            .flatten();
        adaptive
            .map(|adaptive| there(adaptive.remove_file(CACHE_NAME)))
            .transpose()
            .map(|_| ())
    }
}

/// How the files stand in which copies of this agent's cards can be: whoever compares sees that one was
/// written since, or came back from a backup.
pub(crate) fn stand(
    host: &dyn HostServices,
    base: &Path,
    agent: &str,
) -> Result<Vec<(PathBuf, SystemTime, u64)>, EngineError> {
    let mut stand = Vec::new();
    for directory in Places::of(host, base, agent)?.files() {
        if let Some(file) = there(directory.open_file(DOCUMENT))? {
            let file = file.metadata().map_err(StoreError::from)?;
            let at = file.modified().map_err(StoreError::from)?;
            stand.push((directory.path().join(DOCUMENT), at, file.len()));
        }
    }
    stand.sort();
    Ok(stand)
}

/// The cards that are named in these files.
pub(crate) fn named(
    host: &dyn HostServices,
    base: &Path,
    agent: &str,
    cancel: &Cancel,
) -> Result<HashSet<String>, EngineError> {
    let mut named = HashSet::new();
    for directory in Places::of(host, base, agent)?.files() {
        if let Some(text) = read(directory, DOCUMENT, cancel)? {
            let (copies, without_marker) = copies(&text);
            named.extend(copies.iter().map(|copy| copy.id.to_owned()));
            named.extend(without_marker);
        }
    }
    Ok(named)
}

/// What is left of a file, and what was found in it.
fn without(text: &str, agent: &str, cards: &HashSet<String>) -> (Option<String>, TakenOut) {
    let (copies, without_marker) = copies(text);
    let mut found = TakenOut::default();
    let mut rest = Rest::of(text);
    for copy in copies.iter().filter(|copy| cards.contains(copy.id)) {
        if copy.is_as_written_for(agent) {
            rest.leave_out(copy);
            found.removed += 1;
        } else {
            found.changed += 1;
        }
    }
    let unproved = without_marker.iter().filter(|id| cards.contains(*id));
    found.changed += unproved.count();
    (rest.changed(), found)
}

/// Take the copies of these cards of `agent` out of the workspace and of the files of the persons. A copy
/// that is not as it was written stays and is counted.
///
/// # Errors
///
/// A file or the key file cannot be read or written, or a promotion is writing. What was not taken out can
/// be taken out by the next call.
pub(crate) fn take_out(
    host: &dyn HostServices,
    base: &Path,
    agent: &str,
    cards: &HashSet<String>,
    cancel: &Cancel,
) -> Result<TakenOut, EngineError> {
    let mut all = TakenOut::default();
    if cards.is_empty() {
        return Ok(all);
    }
    let places = Places::of(host, base, agent)?;
    let mut affected = Vec::new();
    for directory in places.files() {
        if let Some(text) = read(directory, DOCUMENT, cancel)? {
            let (rest, found) = without(&text, agent, cards);
            if rest.is_some() {
                affected.push(directory);
            } else {
                all.changed += found.changed;
            }
        }
    }
    if affected.is_empty() {
        return Ok(all);
    }
    // Nobody knows then which workspace is whose.
    KeyFile::load(base).map_err(|_| StoreError::Corrupt)?;
    let locks = match &places.workspace {
        Some(workspace) => {
            let adaptive = workspace.create_child(".adaptive-learning")?;
            Some(Locks::take(&adaptive)?.ok_or(StoreError::Busy)?)
        }
        // A promotion needs the directory of its agent.
        None => None,
    };
    let held = || locks.as_ref().map_or(Ok(()), Locks::held);
    // Before as well: cut off in between, nothing would look for it again.
    places.drop_cache()?;
    for directory in affected {
        cancel.check()?;
        // Once more, now that nobody else writes.
        let Some(old) = read(directory, DOCUMENT, cancel)? else {
            continue;
        };
        let (rest, found) = without(&old, agent, cards);
        if let Some(rest) = rest {
            let (old, rest) = (Some(old.as_bytes()), rest.as_bytes());
            io::replace(directory, DOCUMENT, old, rest, cancel, &held)?;
        }
        all.removed += found.removed;
        all.changed += found.changed;
    }
    places.drop_cache()?;
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "11111111-1111-4111-8111-111111111111";

    /// The section as a promotion writes it (`promotion_plan`).
    fn section(agent: &str, text: &str) -> String {
        let digest = Sha256::digest(format!("{agent}\0{ID}\0{text}"));
        let quote = text.replace('\n', "\n> ");
        format!("{MARKER}{digest:x} -->\n## 2026-01-13 · {ID}\n\n> {quote}\n")
    }

    /// The text of a card can have line breaks of Windows itself, and a file can have them from an editor.
    #[test]
    fn a_copy_is_known_with_either_kind_of_line_break() {
        let cards = HashSet::from([ID.to_owned()]);
        for text in ["One line.", "Two\nlines.", "Two\r\nlines.\r\n", "\n"] {
            for own in ["\n", "\r\n"] {
                let file = format!("# Knowledge\n\n{}\n## Mine\n", section("agent", text));
                let file = file.replace('\n', own);
                let (rest, found) = without(&file, "agent", &cards);
                assert_eq!((found.removed, found.changed), (1, 0), "{text:?} {own:?}");
                let wanted = "# Knowledge\n\n## Mine\n".replace('\n', own);
                assert_eq!(rest, Some(wanted), "{text:?} {own:?}");
            }
        }
    }

    /// The marker names the agent, so the card of another one with the same ID is not meant.
    #[test]
    fn a_copy_belongs_to_one_agent() {
        let cards = HashSet::from([ID.to_owned()]);
        let file = section("other", "One line.");
        let (rest, found) = without(&file, "agent", &cards);
        assert_eq!((rest, found.removed, found.changed), (None, 0, 1));
        assert_eq!(without(&file, "other", &cards).1.removed, 1);
    }
}
