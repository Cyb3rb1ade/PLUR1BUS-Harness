//! The file with the proposals of the daily job for one person, and what leaves it again.
//!
//! A proposal can hold the text that it would make of two cards, and nobody needs that for longer than its
//! person has to decide. After a day only the fingerprints of its actions are left: they hold no text, and
//! the job does not propose the same again. What names a forgotten card goes at once and leaves nothing.
//!
//! The job can make everything in here anew from the cards. So a line that nobody can read goes as well, and
//! a full file gives up what is oldest in it instead of refusing what is new.
use super::{merge, selection, MAX_FILE, PROPOSALS};
use crate::{
    context::RequestContext,
    contract::{Cancel, EngineError, StoreError},
    jobs::ledger::io,
    recall::knowledge::private_key,
    store::{
        directory::TrustedDirectory,
        kernel_lease,
        tombstone::{registry_owners, TombstoneRegistry},
    },
};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs,
    path::Path,
    time::{Duration, Instant},
};

pub(super) const ROOT: &str = "_consolidation";
pub(super) const SINK: &str = ".adaptive-learning";
/// Whoever changes the file holds this, and the daily job as long as it works with the file.
pub(super) const LEASE: &str = "consolidation";
/// How long a person can decide on a proposal, in milliseconds.
const TIME: u64 = 24 * 60 * 60 * 1000;
/// A file that is too large all the same is still read, to make it fit.
const MAX_READ: usize = 4 * MAX_FILE;

/// The file, line by line.
pub(super) struct Journal(Vec<Line>);

struct Line {
    /// As it stands in the file, without its end.
    text: String,
    entry: Value,
}

impl Journal {
    pub(super) fn of(bytes: &[u8]) -> Self {
        let line = |line: &[u8]| {
            let text = String::from_utf8(line.to_vec()).ok()?;
            let entry = serde_json::from_str::<Value>(&text).ok()?;
            entry.is_object().then_some(Line { text, entry })
        };
        Self(
            bytes
                .split(|byte| *byte == b'\n')
                .filter_map(line)
                .collect(),
        )
    }

    pub(super) fn bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(self.0.iter().map(Line::len).sum());
        for line in &self.0 {
            bytes.extend_from_slice(line.text.as_bytes());
            bytes.push(b'\n');
        }
        bytes
    }

    /// The fingerprints of all that was proposed, whether it can still be decided on or not.
    pub(super) fn known(&self) -> HashSet<String> {
        self.0.iter().flat_map(Line::fingerprints).collect()
    }

    /// Put an entry behind the others. If the file is full, the text of the oldest goes first, and then the
    /// oldest themselves. Returns how many proposals lost their text for it.
    pub(super) fn push(&mut self, entry: Value) -> usize {
        self.0.push(Line::of(entry));
        self.fit()
    }

    fn fit(&mut self) -> usize {
        let mut size: usize = self.0.iter().map(Line::len).sum();
        let newest = self.0.len().saturating_sub(1);
        let mut closed = 0;
        for line in &mut self.0[..newest] {
            if size <= MAX_FILE {
                return closed;
            }
            size -= line.len();
            closed += line.close();
            size += line.len();
        }
        let mut gone = 0;
        while size > MAX_FILE && gone < newest {
            size -= self.0[gone].len();
            gone += 1;
        }
        self.0.drain(..gone);
        closed
    }

    /// Leave only the fingerprints of what nobody decided on in time. An entry that does not say when it was
    /// made, or says a time that is far from now, is not kept any longer than others.
    fn expire(&mut self, now: i64) -> usize {
        let old = |line: &&mut Line| {
            let proposed = line.entry["proposedAt"].as_i64();
            proposed.is_none_or(|at| now.abs_diff(at) >= TIME)
        };
        self.0.iter_mut().filter(old).map(Line::close).sum()
    }

    /// Take out what names one of these cards of `agent`.
    fn forget(&mut self, agent: &str, cards: &HashSet<String>) -> usize {
        let named = |action: &Value| {
            list(action, "expectedRows").any(|card| {
                // An import keeps the IDs, so two agents can have a card under the same one.
                let owner = card["aclBindings"]["agentId"].as_str();
                owner.is_none_or(|owner| owner == agent)
                    && card["id"].as_str().is_some_and(|id| cards.contains(id))
            })
        };
        let mut gone = 0;
        self.0.retain_mut(|line| {
            let actions = line.entry.get_mut("actions").and_then(Value::as_array_mut);
            let Some(actions) = actions else {
                return true;
            };
            let before = actions.len();
            actions.retain(|action| !named(action));
            let left = actions.len();
            if left < before {
                gone += before - left;
                line.text = line.entry.to_string();
            }
            left > 0 || left == before
        });
        gone
    }
}

impl Line {
    fn of(entry: Value) -> Self {
        Self {
            text: entry.to_string(),
            entry,
        }
    }

    /// What it takes in the file.
    fn len(&self) -> usize {
        self.text.len() + 1
    }

    fn fingerprints(&self) -> Vec<String> {
        let kept = list(&self.entry, "fingerprints").filter_map(Value::as_str);
        let open = list(&self.entry, "actions").map(fingerprint);
        kept.map(str::to_owned).chain(open).collect()
    }

    /// Keep nothing of its actions but their fingerprints. Returns how many it had.
    fn close(&mut self) -> usize {
        let actions = list(&self.entry, "actions").count();
        if actions > 0 {
            *self = Self::of(
                json!({"proposedAt":self.entry["proposedAt"],"status":"expired",
                "fingerprints":self.fingerprints()}),
            );
        }
        actions
    }
}

fn list<'a>(value: &'a Value, name: &'static str) -> impl Iterator<Item = &'a Value> {
    value[name].as_array().into_iter().flatten()
}

/// Tells an action by what it would do with which cards, as these were. What it would write is not part of it.
pub(super) fn fingerprint(action: &Value) -> String {
    selection::hash(&merge::fingerprint(action))
}

/// Let the proposals of this person expire, and say how many did. It needs no model and no switch.
///
/// # Errors
///
/// The file cannot be read or written, or the daily job has it. Then it is as it was.
pub(crate) fn expire(
    base: &Path,
    request: &RequestContext,
    now: i64,
    cancel: &Cancel,
    check: &dyn Fn() -> Result<(), EngineError>,
) -> Result<usize, EngineError> {
    let person = private_key(request).ok_or(StoreError::InvalidInput)?;
    let Some(persons) = there(TrustedDirectory::open(&base.join(ROOT)))? else {
        return Ok(0);
    };
    let Some(dir) = sink(&persons, &person)? else {
        return Ok(0);
    };
    change(&dir, cancel, check, &|journal| journal.expire(now))
}

/// Take what names one of these cards of `agent` out of the files of all persons, and say how much that was.
/// The key of a workspace can have changed since, so the card alone does not tell in which file it is.
///
/// # Errors
///
/// A file could not be read or written, or the daily job had it. The others do not wait for it.
pub(crate) fn take_out(
    base: &Path,
    agent: &str,
    cards: &HashSet<String>,
    cancel: &Cancel,
) -> Result<usize, EngineError> {
    each(base, cancel, &|dir| {
        change(dir, cancel, &|| Ok(()), &|journal| {
            journal.forget(agent, cards)
        })
    })
}

/// The recovery pass: take out what `forget` could not and what came back from a backup, let expire what no
/// job of its person looks after any more, and remove what an interrupted write left, which is a whole file.
///
/// # Errors
///
/// As [`take_out`]. The next pass tries again.
pub(crate) fn settle(base: &Path, now: i64, cancel: &Cancel) -> Result<(), EngineError> {
    let agents = registry_owners(base);
    let (mut gone, mut unread) = (Vec::new(), None);
    for agent in agents.iter().flatten() {
        match TombstoneRegistry::new(base, agent).and_then(|registry| registry.gone()) {
            Ok(cards) => gone.push((agent, cards)),
            Err(error) => unread = Some(error),
        }
    }
    each(base, cancel, &|dir| {
        dir.remove_stale_temporaries(now)?;
        change(dir, cancel, &|| Ok(()), &|journal| {
            let forgotten = gone
                .iter()
                .map(|(agent, cards)| journal.forget(agent, cards));
            forgotten.sum::<usize>() + journal.expire(now)
        })
    })?;
    // Without them only what is old went.
    unread
        .or(agents.err())
        .map_or(Ok(()), |error| Err(error.into()))
}

/// Go through the directories of all persons. One that cannot be used keeps no other back.
fn each(
    base: &Path,
    cancel: &Cancel,
    act: &dyn Fn(&TrustedDirectory) -> Result<usize, EngineError>,
) -> Result<usize, EngineError> {
    let Some(persons) = there(TrustedDirectory::open(&base.join(ROOT)))? else {
        return Ok(0);
    };
    let (mut done, mut failed) = (0, None);
    for entry in fs::read_dir(persons.path()).map_err(StoreError::from)? {
        let entry = entry.map_err(StoreError::from)?;
        let (Ok(person), true) = (entry.file_name().into_string(), entry.path().is_dir()) else {
            continue;
        };
        let dir = sink(&persons, &person).map_err(EngineError::from);
        match dir.and_then(|dir| dir.map_or(Ok(0), |dir| act(&dir))) {
            Ok(more) => done += more,
            Err(error) => failed = Some(error),
        }
        cancel.check()?;
    }
    failed.map_or(Ok(done), Err)
}

/// Where the file of this person is, if the daily job ever worked for them.
fn sink(persons: &TrustedDirectory, person: &str) -> Result<Option<TrustedDirectory>, StoreError> {
    let person = there(persons.open_child(person))?;
    person.map_or(Ok(None), |person| there(person.open_child(SINK)))
}

/// Change the file in this directory, if there is one and `edit` finds something in it.
fn change(
    dir: &TrustedDirectory,
    cancel: &Cancel,
    check: &dyn Fn() -> Result<(), EngineError>,
    edit: &dyn Fn(&mut Journal) -> usize,
) -> Result<usize, EngineError> {
    const WAIT: Duration = Duration::from_secs(5);
    let edited = || -> Result<_, EngineError> {
        let Some(old) = io::read(dir, PROPOSALS, MAX_READ, cancel)? else {
            return Ok(None);
        };
        let mut journal = Journal::of(&old);
        let done = edit(&mut journal);
        journal.fit();
        let new = journal.bytes();
        Ok((new != old).then_some((old, new, done)))
    };
    // The daily job has the file for as long as a model takes to answer. Nobody waits for that without need.
    if let Ok(None) = edited() {
        return Ok(0);
    }
    let wait = cancel.limited_to(Instant::now() + WAIT);
    let lease = kernel_lease::acquire(dir, LEASE, &wait, &mut || {})?;
    let Some((old, new, done)) = edited()? else {
        return Ok(0);
    };
    let held = || {
        lease.check(dir)?;
        check()
    };
    io::replace(dir, PROPOSALS, Some(&old), &new, MAX_READ, cancel, &held)?;
    Ok(done)
}

fn there(
    found: Result<TrustedDirectory, StoreError>,
) -> Result<Option<TrustedDirectory>, StoreError> {
    match found {
        Ok(found) => Ok(Some(found)),
        Err(StoreError::Io {
            kind: std::io::ErrorKind::NotFound,
        }) => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "fixture setup and assertions")]
    use super::*;

    const NOW: i64 = 1_768_305_600_000;
    const TEXT: &str = "The inspection takes place at noon.";

    fn action(id: &str) -> Value {
        json!({"type":"merge","id":id,"targetId":"other","mergedText":TEXT,"reason":format!("llm_merge: {TEXT}"),
            "expectedRows":[{"id":id,"textHash":"1","aclBindings":{"agentId":"alpha"}},
                {"id":"other","textHash":"2","aclBindings":{"agentId":"alpha"}}]})
    }

    fn entry(at: impl Into<Value>, ids: &[&str]) -> Value {
        let actions: Vec<_> = ids.iter().map(|id| action(id)).collect();
        json!({"proposedAt":at.into(),"actions":actions,"status":"pending"})
    }

    fn journal(entries: &[Value]) -> Journal {
        Journal::of(
            entries
                .iter()
                .map(|entry| format!("{entry}\n"))
                .collect::<String>()
                .as_bytes(),
        )
    }

    fn texts(journal: &Journal) -> Vec<bool> {
        let lines = journal.0.iter();
        lines.map(|line| line.text.contains(TEXT)).collect()
    }

    fn cards(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|id| (*id).to_owned()).collect()
    }

    /// A day is what a person has. An entry without a time, or with one that is far from now, has none left.
    #[test]
    fn after_a_day_only_the_fingerprint_of_a_proposal_is_left() {
        let day = TIME as i64;
        let entries = [
            entry(NOW - day + 1, &["a"]),
            entry(NOW - day, &["b", "c"]),
            entry(Value::Null, &["d"]),
            entry("yesterday", &["e"]),
            entry(NOW + day, &["f"]),
            entry(NOW + 1, &["g"]),
            json!({"unrelated":true}),
        ];
        let mut journal = journal(&entries);
        let known = journal.known();
        assert_eq!(known.len(), 7);
        assert_eq!(journal.expire(NOW), 5);
        let kept = [true, false, false, false, false, true, false];
        assert_eq!(texts(&journal), kept);
        for (line, entry) in journal.0.iter().zip(&entries) {
            let as_it_was = line.text == entry.to_string();
            assert_eq!(as_it_was, !entry["actions"].is_array() || texts_in(line));
        }
        // It is known as before, whatever a model would write this time, and it goes only once.
        let mut other = action("b");
        other["mergedText"] = json!("At noon there is an inspection.");
        assert!(journal.known().contains(&fingerprint(&other)));
        assert_eq!(journal.known(), known);
        assert_eq!(journal.expire(NOW), 0);
        assert_eq!(Journal::of(&journal.bytes()).known(), known);
    }

    fn texts_in(line: &Line) -> bool {
        line.text.contains(TEXT)
    }

    /// The new one is always written. The text of the oldest makes room for it, and only when that is not
    /// enough the oldest are not known any more.
    #[test]
    fn a_full_file_gives_up_what_is_oldest() {
        let large = |at: i64, ids: &[&str]| {
            let mut entry = entry(at, ids);
            entry["actions"][0]["mergedText"] =
                json!(format!("{TEXT}{}", "x".repeat(MAX_FILE / 4)));
            entry
        };
        let mut journal = journal(&[large(1, &["a", "b"]), large(2, &["c"]), large(3, &["d"])]);
        assert_eq!(journal.push(large(4, &["e"])), 2);
        assert_eq!(texts(&journal), [false, true, true, true]);
        assert_eq!(journal.push(entry(5, &["f"])), 0);
        assert!(journal.bytes().len() <= MAX_FILE);
        assert_eq!(journal.known().len(), 6);

        let closed = |n: usize| json!({"proposedAt":n,"status":"expired","fingerprints":[format!("{n:064}")]});
        let line = closed(1000).to_string().len() + 1;
        let lines = MAX_FILE / line + 1;
        let mut text = String::new();
        for n in 0..lines {
            text.push_str(&format!("{}\n", closed(1000 + n)));
        }
        let mut full = Journal::of(text.as_bytes());
        assert_eq!(full.0.len(), lines);
        assert_eq!(full.push(entry(9, &["z"])), 0);
        assert!(full.bytes().len() <= MAX_FILE);
        assert!(texts_in(full.0.last().unwrap()));
        let known = full.known();
        assert!(!known.contains(&format!("{:064}", 1000)));
        assert!(known.contains(&format!("{:064}", 1000 + lines - 1)));
    }

    #[test]
    fn a_proposal_goes_with_any_of_its_cards_and_only_of_this_agent() {
        let mut of_other = entry(1, &["a"]);
        for row in of_other["actions"][0]["expectedRows"]
            .as_array_mut()
            .unwrap()
        {
            row["aclBindings"]["agentId"] = json!("beta");
        }
        let entries = [
            entry(1, &["a", "b"]),
            entry(2, &["a"]),
            of_other.clone(),
            entry(3, &["c"]),
        ];
        let mut journal = journal(&entries);
        assert_eq!(journal.forget("alpha", &cards(&["a", "unknown"])), 2);
        let left = Journal::of(&journal.bytes());
        let left: Vec<_> = left.0.iter().map(|line| line.entry.clone()).collect();
        assert_eq!(left, [entry(1, &["b"]), of_other.clone(), entry(3, &["c"])]);
        // The other card of a pair is a card of it as well.
        assert_eq!(journal.forget("alpha", &cards(&["other"])), 2);
        assert_eq!(journal.0.len(), 1);
        assert_eq!(journal.0[0].entry, of_other);
    }

    /// Half a line can hold text, and nobody can read or decide on it.
    #[test]
    fn a_line_that_nobody_can_read_goes() {
        let whole = entry(1, &["a"]);
        let mut bytes =
            format!("{whole}\n{{\"actions\":[{{\"mergedText\":\"{TEXT}\n[]\n\n").into_bytes();
        bytes.extend_from_slice(b"\xff\n");
        bytes.extend_from_slice(whole.to_string().as_bytes());
        let journal = Journal::of(&bytes);
        assert_eq!(journal.bytes(), format!("{whole}\n{whole}\n").as_bytes());
    }

    struct Files {
        _temp: tempfile::TempDir,
        base: std::path::PathBuf,
    }
    impl Files {
        fn new() -> Self {
            let temp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
            let base = temp.path().join("db");
            Self { _temp: temp, base }
        }
        fn dir(&self, person: &str) -> std::path::PathBuf {
            let dir = self.base.join(ROOT).join(person).join(SINK);
            fs::create_dir_all(&dir).unwrap();
            dir
        }
        fn write(&self, person: &str, entries: &[Value]) -> std::path::PathBuf {
            let path = self.dir(person).join(PROPOSALS);
            fs::write(&path, journal(entries).bytes()).unwrap();
            path
        }
    }

    /// A file that cannot be used, or that the daily job has right now, keeps nobody else's text there.
    #[test]
    fn one_person_does_not_wait_for_another() {
        let files = Files::new();
        let never = Cancel::never();
        assert!(settle(&files.base, NOW, &never).is_ok());
        assert!(!files.base.exists(), "nothing is made where nothing is");
        fs::create_dir_all(files.dir("a").join(PROPOSALS)).unwrap();
        let old = [entry(1, &["a"])];
        let (busy, other) = (files.write("b", &old), files.write("c", &old));
        let held = TrustedDirectory::open(&files.dir("b")).unwrap();
        let held = kernel_lease::acquire(&held, LEASE, &never, &mut || {}).unwrap();
        let soon = Cancel::with_deadline(Instant::now() + Duration::from_millis(200));
        assert!(settle(&files.base, NOW, &soon).is_err());
        let told = |path| fs::read_to_string(path).unwrap().contains(TEXT);
        assert!(told(&busy));
        drop(held);
        fs::remove_dir(files.dir("a").join(PROPOSALS)).unwrap();
        settle(&files.base, NOW, &never).unwrap();
        assert!(!told(&busy) && !told(&other));
    }

    /// A process that was killed between writing and renaming leaves a whole file under another name.
    #[test]
    fn what_an_interrupted_write_left_goes_after_an_hour() {
        let files = Files::new();
        let dir = files.dir("a");
        let left = dir.join(format!(".job-{}.tmp", uuid::Uuid::from_u128(7)));
        let fresh = dir.join(format!(".job-{}.tmp", uuid::Uuid::from_u128(8)));
        let own = dir.join(".notes.tmp");
        for (path, minutes) in [(&left, 61), (&fresh, 59), (&own, 61)] {
            fs::write(path, TEXT).unwrap();
            let at = Duration::from_millis(NOW as u64) - Duration::from_secs(60 * minutes);
            let file = fs::File::options().write(true).open(path).unwrap();
            file.set_modified(std::time::UNIX_EPOCH + at).unwrap();
        }
        settle(&files.base, NOW, &Cancel::never()).unwrap();
        assert!(!left.exists());
        assert!(fresh.exists() && own.exists());
    }
}
