//! Who the persons of the Harness were to a plugin or to the Node engine
//! (`control/linked-persons.json`, Z4).
//!
//! Those two name a person by the hash of channel, account and user id (`user:v1:`), the Harness by the
//! hash of its own id (`user:v2:`). Neither follows from the other. Until somebody knows whose a
//! `user:v1:` is, what was shared with that person is shared with nobody here, and a reminder waits for
//! nobody. `plur1bus memory person` proves what can be proved, asks for the rest, and writes the answer:
//!
//! ```json
//! {"schemaVersion":1,"persons":[
//!   {"former":"user:v1:…","person":"user:v2:…","proof":"identity","recordedAt":1796083200000}]}
//! ```
//!
//! No row is changed. The proved request of a person brings along who that person was
//! ([`super::RequestContext::former_persons`]), and what is told by its person asks for them as well.
//! A person of the Harness may have been several; one of those is one person of the Harness, never two.
//!
//! Without the file, or with one that cannot be used, nobody was anybody, and the cards stay back.

use super::is_user_principal;
use crate::{
    contract::{HostServices, StoreError},
    store::{control_file, state_file::StateFile},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io::ErrorKind, path::Path};

const NAME: &str = "linked-persons.json";
const MAX_BYTES: u64 = 1024 * 1024;
const FORMER: &str = "user:v1:";
const PERSON: &str = "user:v2:";

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Document {
    schema_version: u32,
    persons: Vec<Entry>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Entry {
    former: String,
    person: String,
    proof: Proof,
    recorded_at: u64,
}

/// How it is known whose a former person is.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Proof {
    /// An identity linked to the person has this channel, account and user.
    Identity,
    /// An identity linked to the person has this user under another name for the account, on a channel
    /// that gives a user one id for all accounts.
    SameUser,
    /// The terminal of this computer, which is the owner of the installation.
    Terminal,
    /// Nothing proves it. Who runs the installation said so.
    Stated,
}

impl Proof {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Identity => "identity",
            Self::SameUser => "same-user",
            Self::Terminal => "terminal",
            Self::Stated => "stated",
        }
    }
}

/// Whose a former person is.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Link {
    pub person: String,
    pub proof: Proof,
    pub recorded_at: u64,
}

/// The file, by former person.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct LinkedPersons(BTreeMap<String, Link>);

/// Whether `text` is a person as a plugin and the Node engine name one.
pub(crate) fn is_former(text: &str) -> bool {
    text.starts_with(FORMER) && is_user_principal(text)
}

/// Whether `text` is a person of the Harness.
pub(crate) fn is_person(text: &str) -> bool {
    text.starts_with(PERSON) && is_user_principal(text)
}

impl LinkedPersons {
    /// `None` without a file. One that is damaged, of another version, names a former person twice or
    /// could have been written by somebody else is an error as a whole.
    pub(crate) fn read(base: &Path) -> Result<Option<Self>, StoreError> {
        // Asked for with every request, and in most homes there is none.
        let there = std::fs::symlink_metadata(base.join("control").join(NAME));
        if there.is_err_and(|error| error.kind() == ErrorKind::NotFound) {
            return Ok(None);
        }
        let Some(content) = control_file::read(base, NAME, MAX_BYTES)? else {
            return Ok(None);
        };
        let document: Document = serde_json::from_str(&content).map_err(|_| StoreError::Corrupt)?;
        if document.schema_version != 1 {
            return Err(StoreError::Corrupt);
        }
        let mut persons = Self::default();
        for entry in document.persons {
            let usable = is_former(&entry.former) && is_person(&entry.person);
            let link = Link {
                person: entry.person,
                proof: entry.proof,
                recorded_at: entry.recorded_at,
            };
            if !usable || persons.0.insert(entry.former, link).is_some() {
                return Err(StoreError::Corrupt);
            }
        }
        Ok(Some(persons))
    }

    /// Replace the file as a whole. Without an entry it goes, whatever it held.
    pub(crate) fn write(&self, base: &Path) -> Result<(), StoreError> {
        let path = base.join("control").join(NAME);
        if self.0.is_empty() {
            return match std::fs::remove_file(path) {
                Err(error) if error.kind() != ErrorKind::NotFound => Err(error.into()),
                _ => Ok(()),
            };
        }
        let entry = |(former, link): (&String, &Link)| Entry {
            former: former.clone(),
            person: link.person.clone(),
            proof: link.proof,
            recorded_at: link.recorded_at,
        };
        let document = Document {
            schema_version: 1,
            persons: self.0.iter().map(entry).collect(),
        };
        StateFile::store(&path, &document)
    }

    pub(crate) fn get(&self, former: &str) -> Option<&Link> {
        self.0.get(former)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &Link)> {
        self.0.iter().map(|(former, link)| (former.as_str(), link))
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    /// Say whose `former` is, instead of what was said before.
    pub(crate) fn set(&mut self, former: &str, link: Link) {
        self.0.insert(former.to_owned(), link);
    }

    pub(crate) fn clear(&mut self, former: &str) {
        self.0.remove(former);
    }

    /// Who `person` was.
    fn formerly(&self, person: &str) -> Vec<String> {
        let links = self.0.iter().filter(|(_, link)| link.person == person);
        links.map(|(former, _)| former.clone()).collect()
    }
}

/// Who the person of a proved request was. Nobody for a request that names no person of the Harness.
pub(super) fn formerly(host: &dyn HostServices, person: &str) -> Vec<String> {
    if !is_person(person) {
        return Vec::new();
    }
    match host.store_base().map(|base| LinkedPersons::read(&base)) {
        Some(Ok(Some(persons))) => persons.formerly(person),
        Some(Err(_)) => {
            unusable();
            Vec::new()
        }
        _ => Vec::new(),
    }
}

/// Say that the file is there and nobody can be told by it.
pub(crate) fn unusable() {
    crate::rpc::diagnostics::degraded("memory", "linked-persons-unusable");
}
