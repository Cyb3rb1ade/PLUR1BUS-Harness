//! What one tree holds: its tables and the companion data beside them. Names and sizes only;
//! no companion file is opened except to count records, and no symlink is followed.

pub(crate) use super::store::safe_name;
use super::store::{self, Facts};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
};

/// The end of the file with the notes about removed cards, behind the agent (`ops/import_removals.rs`).
const REMOVALS: &str = ".removals.log";
/// Bound on the files walked for one kind of companion data.
const MAX_FILES: u64 = 200_000;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct StoreEntry {
    /// The importer's id for the partition, as `report.json` names it.
    pub store_id: String,
    /// `agent`, `shared-workspace` or `shared-user`.
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    /// `flat`, `namespace` or `generation`. The import copies only `flat` partitions.
    pub layout: &'static str,
    #[serde(flatten)]
    pub facts: Facts,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Tombstones {
    pub agent_id: String,
    /// Deletion records.
    pub records: u64,
    /// Notes about cards that were removed without a ban on their words, where there is a file of them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub removals: Option<u64>,
    pub unreadable_lines: u64,
}

/// One kind of companion data that `plur1bus import` does not take over.
#[derive(Clone, Debug, Serialize)]
pub(super) struct Companion {
    pub kind: &'static str,
    /// `false`: not looked at (no `--workspace` given).
    pub inspected: bool,
    pub files: u64,
    pub bytes: u64,
    /// Entries inside the files, where they are line records.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub records: Option<u64>,
    /// Why it stays there on purpose, or what to know about it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<&'static str>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Deletions {
    /// `none-needed`, `yes`, `no` or `incomplete`.
    pub state: &'static str,
    /// Plugin tables nothing is said about.
    pub tables: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Inventory {
    pub root: String,
    pub stores: Vec<StoreEntry>,
    pub tombstones: Vec<Tombstones>,
    pub not_carried_by_import: Vec<Companion>,
    /// Whether `plur1bus import deletions` took over the deletion records and the verdicts that
    /// belong to the plugin tables here. Not asked of a source.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deletions_taken_over: Option<Deletions>,
    /// Entries at the top of the tree that this command does not know.
    pub unrecognised: Vec<String>,
    /// `_schema.json` of the tree names a schema this version does not know.
    pub newer_marker: bool,
}

/// The real subdirectories of `directory`, sorted. A missing directory has none.
fn directories(directory: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut out: Vec<_> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry.path())))
        .collect();
    out.sort();
    out
}

fn holds_table(directory: &Path) -> bool {
    // A symlinked table directory is listed, and the store open then refuses it.
    fs::symlink_metadata(directory.join("memories.lance")).is_ok()
}

fn agent_id(name: &str) -> bool {
    name.len() <= 64
        && name
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn reserved(name: &str) -> bool {
    matches!(name, "control" | "generations" | "embedding-cache-v2")
        || name.starts_with('_')
        || name.starts_with('.')
}

fn shared_key(name: &str) -> bool {
    name.len() == 64
        && (name.starts_with("w-") || name.starts_with("u-"))
        && name[2..]
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

struct Found {
    store_id: String,
    kind: &'static str,
    agent_id: Option<String>,
    layout: &'static str,
    path: PathBuf,
}

fn agent(name: String, suffix: &str, layout: &'static str, path: PathBuf) -> Found {
    Found {
        store_id: format!("agent:{name}{suffix}"),
        kind: "agent",
        agent_id: Some(name),
        layout,
        path,
    }
}

fn shared(base: &Path, layout: &'static str, suffix: &str, out: &mut Vec<Found>) {
    for (folder, kind) in [("workspaces", "shared-workspace"), ("users", "shared-user")] {
        for (key, path) in directories(&base.join(".plur1bus-shared").join(folder)) {
            if shared_key(&key) && holds_table(&path) {
                out.push(Found {
                    store_id: format!("shared:{folder}:{key}{suffix}"),
                    kind,
                    agent_id: None,
                    layout,
                    path,
                });
            }
        }
    }
}

/// Agent partitions of `base`: directly (`flat`) or one namespace directory below.
fn agents(base: &Path, suffix: &str, layout: &'static str, out: &mut Vec<Found>) {
    for (name, path) in directories(base) {
        if reserved(&name) || !agent_id(&name) {
            continue;
        }
        if holds_table(&path) {
            out.push(agent(name, suffix, layout, path));
            continue;
        }
        for (inner, path) in directories(&path) {
            if !reserved(&inner) && agent_id(&inner) && holds_table(&path) {
                let layout = if layout == "flat" {
                    "namespace"
                } else {
                    layout
                };
                out.push(agent(inner, &format!("{suffix}@{name}"), layout, path));
            }
        }
    }
}

/// The tables of `root` that hold cards of an agent (its id) or a workspace (`None`), in every
/// namespace and generation.
pub(crate) fn tables(root: &Path) -> Vec<(PathBuf, Option<String>)> {
    partitions(root)
        .into_iter()
        .filter(|found| found.kind != "shared-user")
        .map(|found| (found.path, found.agent_id))
        .collect()
}

/// The tables of `root` that can hold rows of `agent`: its own, in every namespace and
/// generation, and the shared workspace pools (`true`), with the name of their directory.
pub(crate) fn tables_of(root: &Path, agent: &str) -> Vec<(PathBuf, bool)> {
    tables(root)
        .into_iter()
        .filter_map(|(path, owner)| match owner {
            Some(owner) => (owner == agent).then_some((path, false)),
            None => Some((path, true)),
        })
        .collect()
}

fn partitions(root: &Path) -> Vec<Found> {
    let mut out = Vec::new();
    agents(root, "", "flat", &mut out);
    if root.join(".plur1bus-shared").is_dir() {
        shared(root, "flat", "", &mut out);
    } else if let Some(parent) = root.parent() {
        // A named-namespace plugin layout keeps the shared pools beside the namespace.
        shared(parent, "namespace", "", &mut out);
    }
    for (generation, path) in directories(&root.join("generations")) {
        let suffix = format!("@generations/{}", safe_name(&generation));
        agents(&path, &suffix, "generation", &mut out);
        shared(&path, "generation", &suffix, &mut out);
    }
    out.sort_by(|a, b| a.store_id.cmp(&b.store_id));
    out
}

/// The directory of every agent's table below `root`, in every layout and generation.
pub(crate) fn agent_tables(root: &Path) -> Vec<PathBuf> {
    let found = partitions(root).into_iter();
    found
        .filter(|table| table.kind == "agent")
        .map(|table| table.path)
        .collect()
}

/// The directory of every table shared with a workspace or a person below `root`.
pub(crate) fn shared_tables(root: &Path) -> Vec<PathBuf> {
    let found = partitions(root).into_iter();
    found
        .filter(|table| table.kind != "agent")
        .map(|table| table.path)
        .collect()
}

#[derive(Default)]
struct Size {
    files: u64,
    bytes: u64,
}

fn walk(directory: &Path, wanted: &dyn Fn(&str) -> bool, size: &mut Size) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        if size.files >= MAX_FILES {
            return;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            walk(&entry.path(), wanted, size);
        } else if kind.is_file() && entry.file_name().to_str().is_some_and(wanted) {
            size.files += 1;
            size.bytes += entry.metadata().map_or(0, |m| m.len());
        }
    }
}

fn measure(
    kind: &'static str,
    directories: &[PathBuf],
    wanted: &dyn Fn(&str) -> bool,
) -> Companion {
    let mut size = Size::default();
    for directory in directories {
        if fs::symlink_metadata(directory).is_ok_and(|m| m.is_dir()) {
            walk(directory, wanted, &mut size);
        }
    }
    Companion {
        kind,
        inspected: true,
        files: size.files,
        bytes: size.bytes,
        records: None,
        note: None,
    }
}

/// `(records, unreadable lines)` of one regular JSON-lines file.
fn lines(path: &Path) -> (u64, u64) {
    let mut counts = (0, 0);
    if !fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) {
        return counts;
    }
    let Ok(file) = fs::File::open(path) else {
        return (0, 1);
    };
    for line in BufReader::new(file).split(b'\n') {
        let Ok(line) = line else {
            counts.1 += 1;
            break;
        };
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        if serde_json::from_slice::<Value>(&line).is_ok_and(|v| v.is_object()) {
            counts.0 += 1;
        } else {
            counts.1 += 1;
        }
    }
    counts
}

fn tombstones(root: &Path) -> Vec<Tombstones> {
    let Some(directory) = root.parent().map(|p| p.join("_tombstones")) else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut out: BTreeMap<String, Tombstones> = BTreeMap::new();
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name();
        let name = name.to_str().unwrap_or_default();
        let (agent, removals) = match name.strip_suffix(REMOVALS) {
            Some(agent) => (agent, true),
            None => match name.strip_suffix(".jsonl") {
                Some(agent) => (agent, false),
                None => continue,
            },
        };
        let (records, unreadable_lines) = lines(&entry.path());
        let agent_id = safe_name(agent);
        let of = out.entry(agent_id.clone()).or_insert(Tombstones {
            agent_id,
            records: 0,
            removals: None,
            unreadable_lines: 0,
        });
        of.unreadable_lines += unreadable_lines;
        if removals {
            *of.removals.get_or_insert(0) += records;
        } else {
            of.records += records;
        }
    }
    out.into_values().collect()
}

fn companions(root: &Path, workspaces: &[PathBuf], tombstones: &[Tombstones]) -> Vec<Companion> {
    let any = |_: &str| true;
    let beside = |name: &str| root.parent().map(|p| p.join(name)).into_iter().collect();
    let below = |name: &str| vec![root.join(name)];
    let inside = |name: &str| workspaces.iter().map(|w| w.join(name)).collect::<Vec<_>>();

    let tombstone_dirs: Vec<PathBuf> = beside("_tombstones");
    let mut out = vec![measure("tombstones", &tombstone_dirs, &|n| {
        n.ends_with(".jsonl") || n.ends_with(REMOVALS)
    })];
    let records = |t: &Tombstones| t.records + t.removals.unwrap_or_default();
    out[0].records = Some(tombstones.iter().map(records).sum());
    let mut verdicts = measure("sensitivity-verdicts", &below("_sensitivity"), &|n| {
        n == "verdicts.jsonl"
    });
    verdicts.records = Some(lines(&root.join("_sensitivity/verdicts.jsonl")).0);
    out.push(verdicts);
    let proposals: Vec<PathBuf> = beside("_proposals");
    out.push(measure("proposals", &proposals, &|n| n.ends_with(".json")));
    out.push(measure("neo", &below("_neo"), &any));
    out.push(measure("media", &below("_media"), &any));
    out.push(measure("semantic-lens", &below("_semantic-lens"), &any));

    let mut episodes = measure("episodes", &inside("memory/episodes"), &|n| {
        n.ends_with(".md")
    });
    let mut adaptive = measure("adaptive-learning", &inside(".adaptive-learning"), &any);
    adaptive.records = Some(
        inside(".adaptive-learning/merge-proposals.jsonl")
            .iter()
            .map(|path| lines(path).0)
            .sum(),
    );
    episodes.inspected = !workspaces.is_empty();
    adaptive.inspected = !workspaces.is_empty();
    out.push(episodes);
    out.push(adaptive);

    let turns = |n: &str| n.starts_with("turn-history-") && n.ends_with(".json");
    let mirrors = |n: &str| n.ends_with(".mirrors.log") || n.ends_with(".mirrors.log.damaged");
    let evidence = inside(".adaptive-learning/conflict-evidence");
    let left: [Left<'_>; 7] = [
        (
            "neo-turn-history",
            "neo",
            below("_neo/workspaces"),
            &turns,
            "not needed: the Harness keeps the turns of its own sessions",
        ),
        (
            "neo-retrieval-receipts",
            "neo",
            below("_neo/.retrieval-receipts"),
            &any,
            "not needed: a count that was cut off there is not made up for",
        ),
        (
            "conflict-evidence",
            "adaptive-learning",
            evidence,
            &any,
            "of use only with the log of the conflicts, which stays there as well",
        ),
        (
            "critical-review",
            "",
            below("_critical-review"),
            &any,
            "not needed: since when a critical card waits for an answer; the Harness counts that itself",
        ),
        (
            "vault-mirrors",
            "",
            tombstone_dirs,
            &mirrors,
            "files of the Obsidian vault the plugin still meant to put away; the Harness writes none",
        ),
        (
            "vault-records",
            "",
            below(".plur1bus-authority"),
            &any,
            "about files of the Obsidian vault; the Harness writes none",
        ),
        (
            "vault-originals",
            "vault-records",
            below(".plur1bus-authority/legacy-exports"),
            &any,
            "whole files from the Obsidian vault as plain text. They can tell of deleted cards, no deletion reaches them, and nothing copies them",
        ),
    ];
    for (kind, part_of, directories, wanted, note) in left {
        let mut item = measure(kind, &directories, wanted);
        item.note = Some(note);
        // Counted on its own, not once more with the rest.
        if let Some(rest) = out.iter_mut().find(|rest| rest.kind == part_of) {
            rest.files = rest.files.saturating_sub(item.files);
            rest.bytes = rest.bytes.saturating_sub(item.bytes);
        }
        out.push(item);
    }
    out.retain(|item| item.note.is_none() || item.files > 0);
    out
}

/// What stays there on purpose and is named only where it is: its kind, the kind it lies in, its
/// directories, its files and the reason.
type Left<'a> = (
    &'static str,
    &'static str,
    Vec<PathBuf>,
    &'a dyn Fn(&str) -> bool,
    &'static str,
);

fn unrecognised(root: &Path, stores: &[StoreEntry]) -> Vec<String> {
    use crate::capture::{ADMISSIONS, LEASES, TURNS};
    const KNOWN: [&str; 15] = [
        ADMISSIONS,
        TURNS,
        "_neo",
        "_sensitivity",
        "_workspace-keys",
        "_media",
        "_semantic-lens",
        "_critical-review",
        ".plur1bus-authority",
        "_schema.json",
        ".plur1bus-shared",
        "control",
        "generations",
        "embedding-cache-v2",
        ".DS_Store",
    ];
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let digest = |text: &str| text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit());
    let mut out: Vec<String> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| !KNOWN.contains(&name.as_str()))
        .filter(|name| !name.strip_prefix(LEASES).is_some_and(digest))
        .filter(|name| {
            // Partition and namespace directories are reported as stores.
            !stores.iter().any(|s| {
                s.store_id == format!("agent:{name}") || s.store_id.ends_with(&format!("@{name}"))
            })
        })
        .map(|name| safe_name(&name))
        .collect();
    out.sort();
    out
}

fn newer_marker(root: &Path) -> bool {
    let Ok(Some(text)) = crate::store::schema_version::read_marker_text(&root.join("_schema.json"))
    else {
        return false;
    };
    serde_json::from_str::<Value>(&text).is_ok_and(|marker| {
        marker["schemaVersion"]
            .as_str()
            .and_then(|v| v.parse::<u64>().ok())
            .is_some_and(|v| v > 1)
    })
}

/// Inspect the canonical directory `root`.
pub(super) fn take(root: &Path, workspaces: &[PathBuf]) -> Inventory {
    let newer_marker = newer_marker(root);
    let mut plugin_tables = Vec::new();
    let stores: Vec<StoreEntry> = partitions(root)
        .into_iter()
        .map(|found| {
            let mut facts = store::inspect(&found.path);
            if newer_marker {
                facts.status = "newer-schema";
            }
            if !facts.columns.plugin.is_empty() {
                plugin_tables.push(found.path);
            }
            StoreEntry {
                store_id: found.store_id,
                kind: found.kind,
                agent_id: found.agent_id,
                layout: found.layout,
                facts,
            }
        })
        .collect();
    let tombstones = tombstones(root);
    let (state, tables) = crate::ops::import_deletions::state(root, &plugin_tables);
    Inventory {
        deletions_taken_over: Some(Deletions { state, tables }),
        root: root.display().to_string(),
        not_carried_by_import: companions(root, workspaces, &tombstones),
        unrecognised: unrecognised(root, &stores),
        tombstones,
        stores,
        newer_marker,
    }
}
