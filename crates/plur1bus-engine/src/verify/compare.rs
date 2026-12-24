//! Count comparison against an import receipt (`report.json`) and against the source tree.
//!
//! The receipt records physical rows per partition only, so active rows, which decide the
//! acceptance, are compared when the source tree is given as well.

use super::{inventory::StoreEntry, store::Rows, Failure};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::Path,
};

const MAX_REPORT_BYTES: u64 = 16 * 1024 * 1024;

/// The parts of `report.json` the comparison reads.
#[derive(Debug, Default)]
pub(super) struct Receipt {
    /// Per store id: the reported action and physical row count.
    stores: BTreeMap<String, (String, Option<u64>)>,
    /// Memory cards written into an agent's store after the copy.
    imported: BTreeMap<String, u64>,
}

pub(super) fn read_report(path: &Path) -> Result<Receipt, Failure> {
    if !path.is_file() {
        return Err(Failure::ReportMissing);
    }
    let mut text = String::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(MAX_REPORT_BYTES).read_to_string(&mut text))
        .map_err(|_| Failure::ReportUnreadable)?;
    let report: Value = serde_json::from_str(&text).map_err(|_| Failure::ReportUnreadable)?;
    match report["mode"].as_str() {
        Some("apply") => {}
        Some("dry-run") => return Err(Failure::ReportNotApplied),
        _ => return Err(Failure::ReportUnreadable),
    }
    let mut receipt = Receipt::default();
    for store in report["stores"]
        .as_array()
        .ok_or(Failure::ReportWithoutStores)?
    {
        let id = store["storeId"].as_str().ok_or(Failure::ReportUnreadable)?;
        let action = store["action"].as_str().unwrap_or_default();
        receipt
            .stores
            .insert(id.to_owned(), (action.to_owned(), store["rows"].as_u64()));
    }
    for agent in report["profilesOrAgents"].as_array().into_iter().flatten() {
        let (Some(id), Some(count)) = (
            agent["harnessAgentId"].as_str(),
            agent["memory"]["importedCount"].as_u64(),
        ) else {
            continue;
        };
        if count > 0 {
            *receipt.imported.entry(format!("agent:{id}")).or_default() += count;
        }
    }
    Ok(receipt)
}

#[derive(Clone, Copy, Debug, Serialize)]
pub(super) struct Pair {
    pub expected: u64,
    pub found: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Line {
    pub store_id: String,
    /// The action `report.json` records for the partition.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<&'static str>,
    /// `match`, `mismatch`, `missing`, `not-taken-over`, `not-in-report`, `not-in-source`,
    /// `source-unreadable` or `no-recorded-count`.
    pub result: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub physical: Option<Pair>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active: Option<Pair>,
    /// Memory cards the import wrote on top of the copy, included in `expected`.
    pub imported_cards: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Comparison {
    /// `report`, `source` or `report+source`.
    pub basis: &'static str,
    /// Only a source tree makes the active rows, and so the acceptance, comparable.
    pub active_rows_compared: bool,
    pub stores: Vec<Line>,
    /// Target partitions that neither basis names.
    pub extra: Vec<String>,
    /// Partitions whose source row count differs from the receipt's.
    pub source_changed_since_import: Vec<String>,
}

impl Comparison {
    pub(super) fn matches(&self) -> bool {
        self.stores.iter().all(|line| line.result == "match")
    }
}

fn action_name(action: &str) -> &'static str {
    match action {
        "taken-over" => "taken-over",
        "preview-ok" => "preview-ok",
        "matched-existing" => "matched-existing",
        "re-embedding-migration" => "re-embedding-migration",
        "skipped" => "skipped",
        _ => "other",
    }
}

fn by_id(stores: &[StoreEntry]) -> BTreeMap<&str, Option<Rows>> {
    stores
        .iter()
        .map(|store| (store.store_id.as_str(), store.facts.rows))
        .collect()
}

pub(super) fn compare(
    target: &[StoreEntry],
    receipt: Option<&Receipt>,
    source: Option<&[StoreEntry]>,
) -> Comparison {
    let target = by_id(target);
    let source = source.map(by_id);
    let mut ids: BTreeSet<&str> = BTreeSet::new();
    if let Some(receipt) = receipt {
        ids.extend(receipt.stores.keys().map(String::as_str));
        ids.extend(receipt.imported.keys().map(String::as_str));
    }
    if let Some(source) = &source {
        ids.extend(source.keys().copied());
    }
    let mut lines = Vec::new();
    let mut changed = Vec::new();
    for &id in &ids {
        let found = target.get(id).copied();
        let reported = receipt.and_then(|r| r.stores.get(id));
        let imported = receipt
            .and_then(|r| r.imported.get(id))
            .copied()
            .unwrap_or(0);
        // `Some(None)`: the source has the partition but it could not be read.
        let original = source.as_ref().and_then(|s| s.get(id).copied());
        let original_rows = original.flatten();
        let expected_physical = match reported {
            Some((_, rows)) => rows.map(|rows| rows + imported),
            None => Some(original_rows.map_or(0, |r| r.physical) + imported),
        };
        let expected_active = source
            .is_some()
            .then(|| original_rows.map_or(0, |r| r.active) + imported)
            .filter(|_| original_rows.is_some() || reported.is_none());
        if let (Some((_, Some(rows))), Some(original)) = (reported, original_rows) {
            if *rows != original.physical {
                changed.push(printable(id));
            }
        }
        let found_rows = found.flatten();
        let physical = expected_physical.map(|expected| Pair {
            expected,
            found: found_rows.map_or(0, |r| r.physical),
        });
        let active = expected_active.map(|expected| Pair {
            expected,
            found: found_rows.map_or(0, |r| r.active),
        });
        let differs = |pair: Option<Pair>| pair.is_some_and(|p| p.expected != p.found);
        let not_taken_over = reported.is_some_and(|(action, rows)| {
            !matches!(action.as_str(), "taken-over" | "matched-existing") && *rows != Some(0)
        });
        let result = if receipt.is_some()
            && reported.is_none()
            && original.is_some_and(|r| r.is_none_or(|r| r.physical > 0))
        {
            "not-in-report"
        } else if not_taken_over {
            "not-taken-over"
        } else if expected_physical.is_none() {
            "no-recorded-count"
        } else if original == Some(None) {
            "source-unreadable"
        } else if found.is_none() && expected_physical != Some(0) {
            "missing"
        } else if differs(physical) || differs(active) || found == Some(None) {
            "mismatch"
        } else if source.is_some() && original.is_none() && reported.is_some_and(|r| r.1 != Some(0))
        {
            "not-in-source"
        } else {
            "match"
        };
        lines.push(Line {
            store_id: printable(id),
            action: reported.map(|(action, _)| action_name(action)),
            result,
            physical,
            active,
            imported_cards: imported,
        });
    }
    Comparison {
        basis: match (receipt.is_some(), source.is_some()) {
            (true, true) => "report+source",
            (true, false) => "report",
            _ => "source",
        },
        active_rows_compared: source.is_some(),
        stores: lines,
        extra: target
            .keys()
            .filter(|id| !ids.contains(**id))
            .map(|id| printable(id))
            .collect(),
        source_changed_since_import: changed,
    }
}

/// A store id read from `report.json` or from directory names, echoed only when plain.
fn printable(id: &str) -> String {
    let plain = id.len() <= 256
        && id.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':' | b'@' | b'/')
        });
    if plain {
        id.to_owned()
    } else {
        "<unprintable>".to_owned()
    }
}
