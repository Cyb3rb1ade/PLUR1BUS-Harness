//! `control/workspace-keys-findings.json`: what the engine found while it wrote the keys down, for
//! `1staid check`. It says which agent, which category and when, and nothing else.
//!
//! No request reads it. One that is damaged or of another version counts as empty and is replaced,
//! and one that cannot be written is left. Whoever looks at an agent again replaces what was said
//! about it, so what has been put right disappears.

use std::{collections::BTreeSet, fs, path::Path};

use serde::{Deserialize, Serialize};

use crate::{
    contract::StoreError,
    store::{directory::TrustedDirectory, state_file::StateFile},
};

const DIRECTORY: &str = "control";
const FILE: &str = "workspace-keys-findings.json";
const SCHEMA_VERSION: u64 = 1;
const MAX_BYTES: u64 = 1024 * 1024;

/// The store holds something of the agent under another key, so none was written down.
pub(crate) const EARLIER_KEY: &str = "earlier-key-found";
/// The agent keeps a key of another directory, and something was filed under its own.
pub(crate) const UNDER_DIRECTORY: &str = "cards-under-the-directory";
/// The key could not be written.
pub(crate) const NOT_RECORDED: &str = "not-recorded";
/// The search for earlier keys did not end in time or could not read a table.
pub(crate) const SEARCH_INCOMPLETE: &str = "search-incomplete";
const CATEGORIES: [&str; 4] = [
    EARLIER_KEY,
    UNDER_DIRECTORY,
    NOT_RECORDED,
    SEARCH_INCOMPLETE,
];

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Finding {
    pub agent_id: String,
    pub category: String,
    /// When it was found last, in milliseconds.
    pub at: i64,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Document {
    schema_version: u64,
    findings: Vec<Finding>,
}

/// `None` if there is a file and it cannot be used.
fn read(base: &Path) -> Option<Vec<Finding>> {
    let path = base.join(DIRECTORY).join(FILE);
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Some(Vec::new()),
        Ok(kind) if kind.is_file() && kind.len() <= MAX_BYTES => {}
        _ => return None,
    }
    let document = StateFile::<Document>::load(&path).ok()??;
    (document.schema_version == SCHEMA_VERSION).then_some(document.findings)
}

/// What is on record, without anything this version does not know.
pub(crate) fn load(base: &Path) -> Vec<Finding> {
    let mut findings = read(base).unwrap_or_default();
    findings.retain(|found| CATEGORIES.contains(&found.category.as_str()));
    findings
}

/// Whether [`replace`] has something to do for an agent of which nothing is to be said.
pub(crate) fn speaks_of(base: &Path, agent: &str) -> bool {
    read(base).is_none_or(|findings| findings.iter().any(|found| found.agent_id == agent))
}

/// Forget what was said about `agents` and say `now`. The caller holds the lock of the key file.
pub(crate) fn replace(
    base: &Path,
    agents: &BTreeSet<String>,
    now: Option<Finding>,
) -> Result<(), StoreError> {
    let before = read(base);
    let mut findings = before.clone().unwrap_or_default();
    findings.retain(|found| !agents.contains(&found.agent_id));
    findings.extend(now);
    if before.as_ref() == Some(&findings) {
        return Ok(());
    }
    if findings.is_empty() {
        return TrustedDirectory::open(&base.join(DIRECTORY))?.remove_file(FILE);
    }
    let document = Document {
        schema_version: SCHEMA_VERSION,
        findings,
    };
    StateFile::store(&base.join(DIRECTORY).join(FILE), &document)
}
