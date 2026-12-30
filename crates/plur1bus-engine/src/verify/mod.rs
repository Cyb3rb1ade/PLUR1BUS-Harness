//! `verify-store` (`plur1bus import verify`): a read-only check of a memory store tree before
//! and after an import. It counts rows by lifecycle state, names schema deviations, lists the
//! companion data the import leaves behind and, with a receipt or the source tree, compares the
//! counts. It writes nothing, opens no network connection and reports no card content.

mod compare;
pub(crate) mod inventory;
mod render;
mod store;

use crate::ops::linked_persons::Open;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Schema id of the `--json` document.
pub const SCHEMA: &str = "import.verify/1";

/// What to check.
#[derive(Debug, Default)]
pub struct Request {
    /// The tree to check (the harness's `state/lancedb`, or a plugin `baseDbPath`).
    pub root: PathBuf,
    /// `report.json` of the applied import run.
    pub report: Option<PathBuf>,
    /// The tree the import read from.
    pub against: Option<PathBuf>,
    /// Agent workspaces whose episode and learning files belong to the inventory.
    pub workspaces: Vec<PathBuf>,
}

/// Why nothing could be checked. The messages are fixed and name no content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The tree to check is not a directory.
    RootMissing,
    /// The `--against` tree is not a directory.
    SourceMissing,
    /// A `--workspace` is not a directory.
    WorkspaceMissing,
    /// The report file does not exist.
    ReportMissing,
    /// The report is not an import report.
    ReportUnreadable,
    /// The report is of a dry run.
    ReportNotApplied,
    /// The report records no per-store counts.
    ReportWithoutStores,
}

impl Failure {
    /// Contract error code.
    #[must_use]
    pub fn error(self) -> &'static str {
        match self {
            Self::RootMissing
            | Self::SourceMissing
            | Self::WorkspaceMissing
            | Self::ReportMissing => "E_NOT_FOUND",
            Self::ReportUnreadable | Self::ReportNotApplied | Self::ReportWithoutStores => {
                "E_INVALID_PARAMS"
            }
        }
    }

    /// Stable reason.
    #[must_use]
    pub fn reason(self) -> &'static str {
        match self {
            Self::RootMissing => "store-root-missing",
            Self::SourceMissing => "source-root-missing",
            Self::WorkspaceMissing => "workspace-missing",
            Self::ReportMissing => "report-missing",
            Self::ReportUnreadable => "report-unreadable",
            Self::ReportNotApplied => "report-not-applied",
            Self::ReportWithoutStores => "report-without-stores",
        }
    }

    /// What to tell the user.
    #[must_use]
    pub fn message(self) -> &'static str {
        match self {
            Self::RootMissing => "the store directory to check does not exist",
            Self::SourceMissing => "the --against directory does not exist",
            Self::WorkspaceMissing => "a --workspace directory does not exist",
            Self::ReportMissing => "the report file does not exist",
            Self::ReportUnreadable => "the file is not a readable import report",
            Self::ReportNotApplied => {
                "the report is of a dry run; nothing was imported that could be compared"
            }
            Self::ReportWithoutStores => "the report records no per-store row counts",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Ok,
    /// Counts differ.
    Mismatch,
    /// A store cannot be read or used.
    Failed,
}

impl Verdict {
    fn name(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Mismatch => "mismatch",
            Self::Failed => "failed",
        }
    }
}

/// A finished check.
#[derive(Debug)]
pub struct Outcome {
    /// The `--json` document.
    pub value: Value,
    /// The readable form.
    pub human: String,
    /// 0 when every store is usable and every compared count matches, else 1.
    pub exit: u8,
}

/// Canonical, so that a link in the given path does not make every store untrusted. Links
/// inside the tree are not followed.
fn directory(path: &Path, missing: Failure) -> Result<PathBuf, Failure> {
    let path = path.canonicalize().map_err(|_| missing)?;
    path.is_dir().then_some(path).ok_or(missing)
}

/// Check one tree.
///
/// # Errors
/// [`Failure`] when a given path is unusable or the report cannot serve as a basis.
pub fn verify(request: &Request) -> Result<Outcome, Failure> {
    let root = directory(&request.root, Failure::RootMissing)?;
    let workspaces = request
        .workspaces
        .iter()
        .map(|path| directory(path, Failure::WorkspaceMissing))
        .collect::<Result<Vec<_>, _>>()?;
    let receipt = request
        .report
        .as_deref()
        .map(compare::read_report)
        .transpose()?;
    let source_root = request
        .against
        .as_deref()
        .map(|path| directory(path, Failure::SourceMissing))
        .transpose()?;

    // Workspaces hold the source's files, so they are inventoried with the source when given.
    let none = Vec::new();
    let mut target = inventory::take(
        &root,
        if source_root.is_some() {
            &none
        } else {
            &workspaces
        },
    );
    target.persons = Open::count(&root).ok();
    let source = source_root.map(|path| inventory::Inventory {
        deletions_taken_over: None,
        ..inventory::take(&path, &workspaces)
    });
    let compared = (receipt.is_some() || source.is_some()).then(|| {
        compare::compare(
            &target.stores,
            receipt.as_ref(),
            source.as_ref().map(|s| s.stores.as_slice()),
        )
    });

    let mut problems = Vec::new();
    for store in &target.stores {
        if store.facts.status != "ok" {
            problems.push(
                json!({"tree":"checked", "storeId":store.store_id, "status":store.facts.status}),
            );
        }
    }
    // The source is only read for its counts; a layout this engine refuses is not a problem there.
    for store in source.iter().flat_map(|s| &s.stores) {
        if store.facts.rows.is_none() {
            problems.push(
                json!({"tree":"source", "storeId":store.store_id, "status":store.facts.status}),
            );
        }
    }
    let verdict = if !problems.is_empty() || target.newer_marker {
        Verdict::Failed
    } else if compared.as_ref().is_some_and(|c| !c.matches()) {
        Verdict::Mismatch
    } else if compared.is_none() && target.stores.is_empty() {
        // Most likely a wrong path.
        problems.push(json!({"tree":"checked", "status":"no-store-found"}));
        Verdict::Failed
    } else {
        Verdict::Ok
    };
    let human = render::render(&target, source.as_ref(), compared.as_ref(), verdict);
    let mut value = json!({
        "verdict": verdict.name(),
        "problems": problems,
        "checked": target,
    });
    if let Some(source) = source {
        value["source"] = json!(source);
    }
    if let Some(compared) = compared {
        value["comparison"] = json!(compared);
    }
    Ok(Outcome {
        value,
        human,
        exit: u8::from(verdict != Verdict::Ok),
    })
}
