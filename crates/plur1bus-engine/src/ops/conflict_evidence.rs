//! What a conflict or a proposal is about, each in a private file of its own.
//!
//! The log beside the files says when, whose, which cards and how sure, and names the file with its
//! checksum. The words of the cards and of the model are in the file alone. So the log tells nothing of a
//! memory, and once one of its cards is forgotten the file goes too ([`Files::take_out`]). A file is as plugin
//! 7.29.5 writes it. A line from before holds the words itself: it is read as it is, and stays as it is.
//!
//! What other agents propose for a card that was shared with them quotes the card as well, so it goes in the
//! same way (`ops::proposal_store`).

use super::{
    conflict_file as file,
    promoted_copy::{entries, there},
};
use crate::{
    contract::{AgentId, Cancel, EngineError, HostServices, StoreError},
    store::directory::TrustedDirectory,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

const LOGS: &str = ".adaptive-learning";
const DIRECTORY: &str = "conflict-evidence";
/// Where the daily job keeps what it proposes, one directory for each person.
const PROPOSED: &str = "_consolidation";
/// Where it is kept what others propose for the shared copies of an agent, one directory for each agent.
const PROPOSALS: &str = "_proposals";
const MAX_BODY: usize = 1024 * 1024;
/// What a line says itself. None of it holds a word of a card or of the model.
const SAID: [&str; 23] = [
    "schemaVersion",
    "timestamp",
    "resolvedAt",
    "newMemoryId",
    "newAgentId",
    "existingMemoryId",
    "existingAgentId",
    "score",
    "mergeDecision",
    "operationId",
    "requestDigest",
    "sourceDigest",
    "decisionDigest",
    "scope",
    "agentId",
    "ownerUserId",
    "workspaceKey",
    "pending",
    "status",
    "resolution",
    "confidence",
    "recommendation",
    "dryRun",
];

/// The part of an entry that its line may say.
pub(crate) fn said(entry: &Value) -> Value {
    let fields = entry.as_object().into_iter().flatten();
    let fields = fields.filter_map(|(key, value)| match value {
        Value::Object(_) if key == "original" => Some((key.clone(), said(value))),
        Value::Object(_) | Value::Array(_) => None,
        _ => SAID
            .contains(&key.as_str())
            .then(|| (key.clone(), value.clone())),
    });
    Value::Object(fields.collect())
}

fn hash(body: &[u8]) -> String {
    format!("{:x}", Sha256::digest(body))
}

fn name(id: &str) -> String {
    format!("{id}.json")
}

/// One entry on its way: first its file, then the line that names it.
pub(crate) struct Evidence<'a> {
    directory: &'a TrustedDirectory,
    log: &'static str,
    id: String,
    body: Vec<u8>,
    line: Value,
    stored: bool,
}

impl<'a> Evidence<'a> {
    /// `line` is what the log may say of `entry`. What names the file is put to it.
    pub(crate) fn of(
        directory: &'a TrustedDirectory,
        log: &'static str,
        entry: &Value,
        mut line: Value,
    ) -> Result<Self, StoreError> {
        let body = serde_json::to_vec(entry).map_err(|_| StoreError::Corrupt)?;
        if body.len() > MAX_BODY {
            return Err(StoreError::InvalidInput);
        }
        let id = uuid::Uuid::new_v4().to_string();
        line["evidenceId"] = json!(id);
        line["evidenceHash"] = json!(hash(&body));
        Ok(Self {
            directory,
            log,
            id,
            body,
            line,
            stored: false,
        })
    }

    pub(crate) fn line(&self) -> &Value {
        &self.line
    }

    /// Put the file on the disk. The line comes after it, so that none is without its file.
    pub(crate) fn store(
        &mut self,
        cancel: &Cancel,
        check: &dyn Fn() -> Result<(), EngineError>,
    ) -> Result<(), EngineError> {
        let files = self.directory.create_child(DIRECTORY)?;
        self.stored = true;
        file::replace(&files, &name(&self.id), None, &self.body, cancel, check)
    }

    /// The line is in the log, so the file stays.
    pub(crate) fn named(mut self) {
        self.stored = false;
    }
}

impl Drop for Evidence<'_> {
    /// Nobody finds a file that no line names, so it goes. After an error the line can be there all the same.
    fn drop(&mut self) {
        if !self.stored {
            return;
        }
        let log = file::read(self.directory, self.log, file::MAX_BYTES, &Cancel::never());
        let id = self.id.as_bytes();
        let named = |log: Vec<u8>| log.windows(id.len()).any(|part| part == id);
        if log.is_ok_and(|log| !log.is_some_and(named)) {
            let files = self.directory.open_child(DIRECTORY);
            let _ = files.and_then(|files| files.remove_file(&name(&self.id)));
        }
    }
}

/// The cards a line or an entry is about, as far as it names them.
fn cards(entry: &Value) -> impl Iterator<Item = (&'static str, &Value)> + '_ {
    let about = entry.get("original").filter(|value| value.is_object());
    let about = about.unwrap_or(entry);
    ["newMemoryId", "existingMemoryId", "id", "targetId"]
        .into_iter()
        .filter_map(move |key| Some((key, about.get(key)?)))
}

/// The entry of a line: what its file holds, or the line itself if it is from before. `None` if the file is
/// gone, as after a card of it was forgotten, or is not the one the line was written for.
pub(crate) fn load(
    directory: &TrustedDirectory,
    line: &Value,
    cancel: &Cancel,
) -> Result<Option<Value>, EngineError> {
    let Some(id) = line.get("evidenceId") else {
        return Ok(Some(line.clone()));
    };
    let id = id.as_str().filter(|id| id.len() == 36);
    let Some(id) = id.filter(|id| uuid::Uuid::parse_str(id).is_ok()) else {
        return Ok(None);
    };
    let files = directory.open_child(DIRECTORY).map_err(EngineError::from);
    let body = files.and_then(|files| file::read(&files, &name(id), MAX_BODY, cancel));
    cancel.check()?;
    let Ok(Some(body)) = body else {
        return Ok(None);
    };
    if line["evidenceHash"] != hash(&body) {
        return Ok(None);
    }
    let entry = serde_json::from_slice::<Value>(&body).ok();
    Ok(entry.filter(|entry| {
        let same = |(key, card)| cards(entry).any(|(other, own)| other == key && own == card);
        cards(line).count() > 0 && cards(line).all(same)
    }))
}

/// Every ID in a file. They are looked for in its bytes, so one that was never finished is understood too.
fn ids(body: &[u8]) -> HashSet<String> {
    let id = |part: &[u8]| {
        let mut bytes = part.iter().enumerate();
        let is = bytes.all(|(at, byte)| match at {
            8 | 13 | 18 | 23 => *byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        });
        is.then(|| String::from_utf8_lossy(part).into_owned())
    };
    body.windows(36).filter_map(id).collect()
}

/// What [`Files::take_out`] did.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Done {
    pub(crate) removed: usize,
    /// Something could not be looked at or not be removed.
    pub(crate) left: bool,
}

fn below(root: Result<TrustedDirectory, StoreError>) -> Result<TrustedDirectory, StoreError> {
    root?.open_child(LOGS)?.open_child(DIRECTORY)
}

/// The files that can name cards of these agents: those in their workspaces, what was proposed for their
/// cards, and the files of every person in the store.
#[derive(Default)]
pub(crate) struct Files {
    files: Vec<(TrustedDirectory, Vec<String>)>,
    unread: bool,
}

impl Files {
    pub(crate) fn of(host: &dyn HostServices, base: &Path, agents: &[String]) -> Self {
        let mut found = Self::default();
        let proposals = base.parent().map(|parent| parent.join(PROPOSALS));
        for agent in agents
            .iter()
            .filter_map(|agent| agent.parse::<AgentId>().ok())
        {
            match host.workspace_dir(&agent) {
                Ok(Some(path)) => found.look(below(TrustedDirectory::open(&path))),
                Ok(None) => {}
                Err(_) => found.unread = true,
            }
            if let Some(proposals) = &proposals {
                let proposals = TrustedDirectory::open(proposals);
                found.look(proposals.and_then(|all| all.open_child(agent.as_str())));
            }
        }
        match there(TrustedDirectory::open(&base.join(PROPOSED))) {
            Ok(Some(persons)) => match entries(&persons, |kind| kind.is_dir()) {
                Ok(names) => names
                    .iter()
                    .for_each(|name| found.look(below(persons.open_child(name)))),
                Err(_) => found.unread = true,
            },
            Ok(None) => {}
            Err(_) => found.unread = true,
        }
        found
    }

    fn look(&mut self, files: Result<TrustedDirectory, StoreError>) {
        let files = match there(files) {
            // Two agents can have one workspace.
            Ok(Some(files)) if self.files.iter().all(|(own, _)| own.path() != files.path()) => {
                files
            }
            Ok(_) => return,
            Err(_) => {
                self.unread = true;
                return;
            }
        };
        match entries(&files, |kind| kind.is_file()) {
            Ok(names) => self.files.push((files, names)),
            Err(_) => self.unread = true,
        }
    }

    /// Which files there are: whoever compares sees that one came since, or came back from a backup.
    pub(crate) fn stand(&self) -> Vec<PathBuf> {
        let files = self.files.iter();
        files
            .flat_map(|(directory, names)| names.iter().map(|name| directory.path().join(name)))
            .collect()
    }

    /// Whether something could not be looked at or `found` could not do its work.
    fn each(
        &self,
        cancel: &Cancel,
        mut found: impl FnMut(&TrustedDirectory, &str, HashSet<String>) -> Result<(), StoreError>,
    ) -> Result<bool, EngineError> {
        let mut left = self.unread;
        for (directory, names) in &self.files {
            for name in names {
                let body = file::read(directory, name, MAX_BODY, cancel);
                cancel.check()?;
                left |= match body {
                    Ok(Some(body)) => found(directory, name, ids(&body)).is_err(),
                    Ok(None) => false,
                    Err(_) => true,
                };
            }
        }
        Ok(left)
    }

    /// Every card the files name, as far as they can be read.
    pub(crate) fn named(&self, cancel: &Cancel) -> Result<HashSet<String>, EngineError> {
        let mut named = HashSet::new();
        self.each(cancel, |_, _, ids| {
            named.extend(ids);
            Ok(())
        })?;
        Ok(named)
    }

    /// Take away every file that names one of these cards. The line that named the file stays: it says that
    /// there was a conflict, and nothing of what the cards said.
    ///
    /// # Errors
    ///
    /// It was cut off. What was not taken away can be by the next call.
    pub(crate) fn take_out(
        &self,
        cards: &HashSet<String>,
        cancel: &Cancel,
    ) -> Result<Done, EngineError> {
        let mut removed = 0;
        let left = self.each(cancel, |directory, name, ids| {
            if !ids.is_disjoint(cards) {
                removed += usize::from(there(directory.remove_file(name))?.is_some());
            }
            Ok(())
        })?;
        Ok(Done { removed, left })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "synthetic files")]
mod tests {
    use super::*;
    use crate::contract::testing::FakeHost;
    use std::fs;

    const NEW: &str = "11111111-1111-4111-8111-111111111111";
    const OLD: &str = "22222222-2222-4222-8222-222222222222";
    const LOG: &str = "conflict-log.jsonl";

    fn root() -> tempfile::TempDir {
        tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap()
    }

    fn entry() -> Value {
        json!({"newMemoryId":NEW,"existingMemoryId":OLD,"newText":"The gate is blue",
            "existingText":"The gate is red","score":0.9,"category":"fact","agentId":"alpha",
            "other":{"note":"gate"}})
    }

    fn free() -> Result<(), EngineError> {
        Ok(())
    }

    #[test]
    fn a_line_says_no_word_of_an_entry_and_finds_it_again() {
        let root = root();
        let logs = TrustedDirectory::open(root.path()).unwrap();
        let cancel = Cancel::never();
        let resolved = json!({"original":entry(),"resolution":"merge","confidence":0.8,
            "reason":"both speak of the gate","mergedText":"The gate was red and is blue"});
        for whole in [entry(), resolved] {
            let mut evidence = Evidence::of(&logs, LOG, &whole, said(&whole)).unwrap();
            evidence.store(&cancel, &free).unwrap();
            let line = evidence.line().clone();
            evidence.named();
            assert!(!line.to_string().contains("gate"), "{line}");
            assert_eq!(load(&logs, &line, &cancel).unwrap(), Some(whole.clone()));
            // What an earlier version wrote is in the line.
            assert_eq!(load(&logs, &whole, &cancel).unwrap(), Some(whole));
        }
    }

    #[test]
    fn a_file_that_is_gone_changed_or_of_other_cards_is_none() {
        let root = root();
        let logs = TrustedDirectory::open(root.path()).unwrap();
        let cancel = Cancel::never();
        let mut evidence = Evidence::of(&logs, LOG, &entry(), said(&entry())).unwrap();
        evidence.store(&cancel, &free).unwrap();
        let line = evidence.line().clone();
        let path = root.path().join(DIRECTORY).join(name(&evidence.id));
        evidence.named();
        let found = |line: &Value| load(&logs, line, &cancel).unwrap();
        for (key, value) in [
            ("existingMemoryId", json!(NEW)),
            ("evidenceHash", json!("0".repeat(64))),
            ("evidenceId", json!("../conflict-log")),
            ("evidenceId", json!(NEW)),
        ] {
            let mut other = line.clone();
            other[key] = value;
            assert_eq!(found(&other), None, "{key}");
        }
        assert!(found(&line).is_some());
        fs::write(&path, entry().to_string().replace("blue", "gold")).unwrap();
        assert_eq!(found(&line), None);
        fs::remove_file(&path).unwrap();
        assert_eq!(found(&line), None);
    }

    /// The line comes last. If it does not come, the file goes; if it came in spite of an error, the file stays.
    #[test]
    fn a_file_stays_with_its_line_only() {
        let root = root();
        let logs = TrustedDirectory::open(root.path()).unwrap();
        let cancel = Cancel::never();
        let files = || fs::read_dir(root.path().join(DIRECTORY)).unwrap().count();
        for written in [false, true] {
            let mut evidence = Evidence::of(&logs, LOG, &entry(), said(&entry())).unwrap();
            evidence.store(&cancel, &free).unwrap();
            assert_eq!(files(), 1);
            if written {
                fs::write(root.path().join(LOG), format!("{}\n", evidence.line())).unwrap();
            }
            drop(evidence);
            assert_eq!(files(), usize::from(written));
        }
        let mut stopped = Evidence::of(&logs, LOG, &entry(), said(&entry())).unwrap();
        let calls = std::cell::Cell::new(0);
        // The last question comes after the file is written.
        let fail = || {
            calls.set(calls.get() + 1);
            if files() > 1 {
                return Err(StoreError::Unavailable.into());
            }
            Ok(())
        };
        assert!(stopped.store(&cancel, &fail).is_err());
        assert!(calls.get() > 1);
        drop(stopped);
        assert_eq!(files(), 1);
    }

    #[test]
    fn whatever_names_a_forgotten_card_goes_and_the_rest_stays() {
        let root = root();
        let (base, workspace) = (root.path().join("db"), root.path().join("workspace"));
        let config = serde_json::from_value(json!({})).unwrap();
        let host = FakeHost::new(root.path().join("state"), config);
        host.set_workspace(&"alpha".parse().unwrap(), workspace.clone());
        host.set_workspace(&"beta".parse().unwrap(), workspace.clone());
        let mine = workspace.join(LOGS).join(DIRECTORY);
        let persons = base.join(PROPOSED).join("one").join(LOGS).join(DIRECTORY);
        let proposals = root.path().join(PROPOSALS).join("alpha");
        let other = "33333333-3333-4333-8333-333333333333";
        for directory in [&mine, &persons, &proposals] {
            fs::create_dir_all(directory).unwrap();
            fs::write(directory.join("a.json"), entry().to_string()).unwrap();
            // A writer that was killed leaves this.
            let unfinished = format!("{{\"newMemoryId\":\"{NEW}\",\"newText\":\"The ga");
            fs::write(directory.join("b.json"), unfinished).unwrap();
            fs::write(directory.join("c.json"), json!({"id":other}).to_string()).unwrap();
        }
        let agents = ["alpha", "beta", "gamma"].map(str::to_owned);
        let files = Files::of(&host, &base, &agents);
        assert_eq!(files.stand().len(), 9);
        let cancel = Cancel::never();
        assert!(files.named(&cancel).unwrap().contains(other));
        let nobody = HashSet::from([uuid::Uuid::new_v4().to_string()]);
        assert_eq!(files.take_out(&nobody, &cancel).unwrap(), Done::default());
        let gone = HashSet::from([NEW.to_owned()]);
        let done = files.take_out(&gone, &cancel).unwrap();
        assert_eq!((done.removed, done.left), (6, false));
        // Once more: they are gone already.
        assert_eq!(files.take_out(&gone, &cancel).unwrap(), Done::default());
        let left = Files::of(&host, &base, &agents).stand();
        let directories = [&mine, &proposals, &persons];
        assert_eq!(left, directories.map(|own| own.join("c.json")));
    }
}
