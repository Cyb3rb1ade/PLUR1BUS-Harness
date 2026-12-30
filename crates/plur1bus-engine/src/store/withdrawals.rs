//! What was taken back although its text may be kept again: a shared copy that was withdrawn, an import that
//! was undone. No tombstone is written for these, because it would block the text. But an older state of the
//! store does not know of them, so they are noted beside the registry, where no restore replaces them
//! (`ops/catch_up.rs`).
//!
//! `<parent(base)>/_tombstones/<agent>.withdrawn.log` has one JSON record per line and only grows. A record
//! `withdrawn` is written before the card is closed. It holds until the same record is there as `returned`: the
//! card could not be closed, or the same note was imported again. So two such files can be joined in any order.
//! No record has a word of the card. The name does not end in `.jsonl`, because earlier versions take every
//! such file for a registry.
use super::{
    filter::uuid,
    tombstone::{owners, TombstoneRegistry},
};
use crate::{
    contract::StoreError,
    text::json::{parse_json, write_json, TolerantJsonValue},
};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, path::Path};

/// What follows the agent in the name of its file.
const SUFFIX: &str = ".withdrawn.log";
const VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Withdrawn,
    Returned,
}

/// Where the card is that was taken back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Place {
    /// The agent's own table.
    Private,
    /// A shared pool; the card is a copy that this agent put there.
    Shared,
}

/// One card that was taken back.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Withdrawal {
    schema_version: u32,
    /// Names this withdrawal, however often it is on record.
    withdrawal_id: String,
    agent_id: String,
    status: Status,
    pub(crate) memory_id: String,
    pub(crate) place: Place,
    /// When it was taken back or returned (ISO 8601).
    at: String,
    /// What took it back, for whoever reads the file.
    source: String,
    /// The cards this one replaced or was merged from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) previous_versions: Vec<String>,
    /// The copy that took its place, where a shared text was corrected. An older state that does not have
    /// the new copy keeps the old one, unless the new one was taken back as well.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) replaced_by: Option<String>,
    /// The import that was undone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) import_run_id: Option<String>,
}

impl Withdrawal {
    pub(crate) fn new(
        agent: &str,
        memory_id: &str,
        place: Place,
        source: &str,
        at: String,
    ) -> Self {
        Self {
            schema_version: VERSION,
            withdrawal_id: ::uuid::Uuid::new_v4().to_string(),
            agent_id: agent.to_owned(),
            status: Status::Withdrawn,
            memory_id: memory_id.to_owned(),
            place,
            at,
            source: source.to_owned(),
            previous_versions: Vec::new(),
            replaced_by: None,
            import_run_id: None,
        }
    }

    /// The same card taken back once more. This is another withdrawal than the one that was returned.
    pub(crate) fn again(&self, at: String) -> Self {
        Self {
            withdrawal_id: ::uuid::Uuid::new_v4().to_string(),
            status: Status::Withdrawn,
            at,
            ..self.clone()
        }
    }

    /// When it was taken back, in milliseconds. `None` where the time cannot be read.
    pub(crate) fn at_ms(&self) -> Option<i64> {
        let at = chrono::DateTime::parse_from_rfc3339(&self.at).ok()?;
        Some(at.timestamp_millis())
    }
}

fn decode(row: &TolerantJsonValue) -> Option<Withdrawal> {
    serde_json::from_str(&write_json(row)).ok()
}

fn valid(row: &TolerantJsonValue, agent: Option<&str>) -> bool {
    decode(row).is_some_and(|row| {
        let mut ids = [&row.withdrawal_id, &row.memory_id]
            .into_iter()
            .chain(&row.previous_versions)
            .chain(&row.replaced_by);
        row.schema_version == VERSION
            && agent.is_none_or(|agent| agent == row.agent_id)
            && ids.all(|id| uuid(id))
    })
}

/// The agents with such a file beside this store base.
pub(crate) fn withdrawal_owners(base: &Path) -> Result<Vec<String>, StoreError> {
    owners(base, SUFFIX)
}

/// The file of one agent.
pub(crate) struct Withdrawals(TombstoneRegistry);

impl Withdrawals {
    /// Nothing is created.
    pub(crate) fn new(base: &Path, agent: &str) -> Result<Self, StoreError> {
        TombstoneRegistry::beside(base, agent, SUFFIX, valid).map(Self)
    }

    /// Write withdrawals down. They are on the disk when this returns, and only then may a card be closed.
    pub(crate) fn note(&self, withdrawals: &[Withdrawal]) -> Result<(), StoreError> {
        if withdrawals.is_empty() {
            return Ok(());
        }
        let lines = withdrawals.iter().map(|withdrawal| {
            let line = serde_json::to_string(withdrawal).map_err(|_| StoreError::InvalidInput)?;
            parse_json(&line)
                .ok()
                .filter(|line| valid(line, Some(self.0.agent())))
                .ok_or(StoreError::InvalidInput)
        });
        self.0
            .append_durable(&lines.collect::<Result<Vec<_>, _>>()?)
    }

    /// These cards are there again since `at`: they could not be closed, or somebody wants them back.
    pub(crate) fn give_back(&self, withdrawals: &[Withdrawal], at: &str) -> Result<(), StoreError> {
        let returned = withdrawals.iter().map(|withdrawal| Withdrawal {
            status: Status::Returned,
            at: at.to_owned(),
            ..withdrawal.clone()
        });
        self.note(&returned.collect::<Vec<_>>())
    }

    /// Every withdrawal on record that was not returned, oldest first, and how many records there are. A
    /// damaged file is an error.
    pub(crate) fn held(
        &self,
        repair_torn_tail: bool,
    ) -> Result<(Vec<Withdrawal>, usize), StoreError> {
        let rows = self.0.read(repair_torn_tail)?;
        if rows.corrupt_lines != 0 {
            return Err(StoreError::Corrupt);
        }
        let records: Vec<_> = rows.tombstones.iter().filter_map(decode).collect();
        let returned: HashSet<_> = records
            .iter()
            .filter(|record| record.status == Status::Returned)
            .map(|record| record.withdrawal_id.clone())
            .collect();
        let count = records.len();
        let mut seen = HashSet::new();
        let held = records.into_iter().filter(|record| {
            !returned.contains(&record.withdrawal_id) && seen.insert(record.withdrawal_id.clone())
        });
        Ok((held.collect(), count))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "isolated fixture errors are fatal")]
    use super::*;
    use std::fs;

    const CARD: &str = "11111111-1111-4111-8111-111111111111";
    const OTHER: &str = "22222222-2222-4222-8222-222222222222";
    const AT: &str = "2026-12-30T07:00:00.000Z";

    fn home() -> (tempfile::TempDir, std::path::PathBuf) {
        let temp = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let base = temp.path().join("db");
        (temp, base)
    }
    fn withdrawn(card: &str) -> Withdrawal {
        Withdrawal::new("agent", card, Place::Shared, "forget", AT.into())
    }
    fn cards(held: &(Vec<Withdrawal>, usize)) -> Vec<&str> {
        held.0.iter().map(|held| held.memory_id.as_str()).collect()
    }

    #[test]
    fn a_withdrawal_holds_until_it_is_returned() {
        let (_temp, base) = home();
        let file = Withdrawals::new(&base, "agent").unwrap();
        assert_eq!(file.held(false).unwrap(), (vec![], 0));
        assert!(withdrawal_owners(&base).unwrap().is_empty());
        let (first, second) = (withdrawn(CARD), withdrawn(OTHER));
        file.note(&[first.clone(), second]).unwrap();
        assert_eq!(cards(&file.held(false).unwrap()), [CARD, OTHER]);
        file.give_back(std::slice::from_ref(&first), AT).unwrap();
        assert_eq!(cards(&file.held(false).unwrap()), [OTHER]);
        // Taken back once more, it is another withdrawal.
        file.note(&[first.again(AT.into())]).unwrap();
        assert_eq!(cards(&file.held(false).unwrap()), [OTHER, CARD]);
        assert_eq!(withdrawal_owners(&base).unwrap(), ["agent"]);
    }

    /// A restore joins the file of the home with the one of the archive, whichever comes first.
    #[test]
    fn two_files_can_be_joined_in_any_order() {
        let (_temp, base) = home();
        let file = Withdrawals::new(&base, "agent").unwrap();
        let first = withdrawn(CARD);
        file.note(&[first.clone(), withdrawn(OTHER)]).unwrap();
        file.give_back(&[first], AT).unwrap();
        let path = base
            .with_file_name("_tombstones")
            .join("agent.withdrawn.log");
        let text = fs::read_to_string(&path).unwrap();
        let lines: Vec<_> = text.lines().collect();
        for order in [[2, 1, 0], [1, 2, 0], [0, 1, 2]] {
            let joined = order.map(|line| lines[line]).join("\n");
            fs::write(&path, format!("{joined}\n{text}")).unwrap();
            assert_eq!(cards(&file.held(false).unwrap()), [OTHER], "{order:?}");
        }
    }

    #[test]
    fn a_torn_last_line_is_repaired_and_damage_is_an_error() {
        let (_temp, base) = home();
        let file = Withdrawals::new(&base, "agent").unwrap();
        file.note(&[withdrawn(CARD)]).unwrap();
        let path = base
            .with_file_name("_tombstones")
            .join("agent.withdrawn.log");
        let whole = fs::read_to_string(&path).unwrap();
        fs::write(&path, format!("{whole}{}", &whole[..40])).unwrap();
        assert_eq!(file.held(false), Err(StoreError::Corrupt));
        assert_eq!(cards(&file.held(true).unwrap()), [CARD]);
        assert_eq!(fs::read_to_string(&path).unwrap(), whole);
        // The registry of the same agent does not see any of it.
        assert!(!path.with_file_name("agent.jsonl").exists());
        assert!(!path.with_file_name("agent.corrupt.log").exists());

        for damaged in [
            whole.replace("withdrawn\"", "forgiven\""),
            whole.replace("\"agent\"", "\"peer\""),
            whole.replace(CARD, "not-an-id"),
            format!("{{\n{whole}"),
        ] {
            fs::write(&path, damaged).unwrap();
            assert_eq!(file.held(true), Err(StoreError::Corrupt));
        }
    }

    /// The CLI reads the same file before a backup and before a restore, and its own test reads the same lines
    /// (`crates/plur1bus/src/backup/tombstones_tests.rs`).
    #[test]
    fn a_line_is_read_or_refused_as_the_cli_expects_it() {
        let (_temp, base) = home();
        let directory = base.with_file_name("_tombstones");
        fs::create_dir(&directory).unwrap();
        let cases = include_str!("../../tests/fixtures/tombstones/withdrawn.jsonl");
        for case in cases.lines() {
            let case: serde_json::Value = serde_json::from_str(case).unwrap();
            let text = case["text"].as_str().unwrap();
            fs::write(directory.join("agent.withdrawn.log"), text).unwrap();
            let file = Withdrawals::new(&base, "agent").unwrap();
            let is = match (file.held(false), file.held(true)) {
                (Ok(_), Ok(_)) => "whole",
                (Err(StoreError::Corrupt), Ok(_)) => "interrupted",
                (Err(StoreError::Corrupt), Err(StoreError::Corrupt)) => "damaged",
                other => unreachable!("{other:?}"),
            };
            assert_eq!(is, case["is"], "{}", case["why"]);
        }
        assert!(cases.lines().count() > 20);
    }

    #[test]
    fn what_no_reader_would_take_is_not_written() {
        let (_temp, base) = home();
        let file = Withdrawals::new(&base, "agent").unwrap();
        assert!(file.note(&[withdrawn("not-an-id")]).is_err());
        let of_another = Withdrawal::new("peer", CARD, Place::Private, "unimport", AT.into());
        assert!(file.note(&[of_another]).is_err());
        assert_eq!(file.held(false).unwrap(), (vec![], 0));
    }
}
