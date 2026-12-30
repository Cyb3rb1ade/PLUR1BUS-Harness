//! The record of what one agent forgot (`_tombstones/<agent>.jsonl`), as text: read it, and add to it what a backup
//! knows. No files and nothing else of this crate, so that the engine's tests compile it as well and check it against
//! the readers that count (`crates/plur1bus-engine/src/store/tombstone.rs`).
//!
//! A deletion is a group of lines with one `tombstoneId`: `attempted`, then `committed` or `failed`, then perhaps
//! `attempted` again with what was found out later (`refs`). For the engine a deletion hides something if one of its
//! lines is `committed` or its last one is `attempted`, and the last such line names what goes with it.
//!
//! What is there stays as it is, byte for byte and in its order; lines are only added. In doubt it stays forgotten:
//!
//! * A deletion that is not on record here is taken over whole.
//! * Of one that is, the lines that are missing are added. That it `failed` is not: only this home knows that about its
//!   own cards.
//! * An attempt that is over here and still open in the backup is open again. Its card is the one that comes back, and
//!   the engine looks at it when it starts.
//! * If both homes went on by themselves after they parted, the last line names what either of them found.
//!
//! Adding the same backup again adds nothing.
//!
//! `_tombstones/<agent>.withdrawn.log` has what was taken back while its text may be kept again: a shared copy, or an
//! import that was undone (`crates/plur1bus-engine/src/store/withdrawals.rs`). A withdrawal holds until the same one is
//! there as `returned`, whichever line comes first, so of two such files every line is kept.
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

/// The directory beside a store that holds these files.
pub const DIR: &str = "_tombstones";

/// What a file in that directory has on record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Forgotten,
    TakenBack,
}

/// The agent whose record a file of this name is, and what it has, if a writer can have made it.
pub fn record_of(name: &str) -> Option<(&str, What)> {
    let of = |end: &str, what: What| Some((name.strip_suffix(end)?, what));
    of(".jsonl", What::Forgotten)
        .or_else(|| of(".withdrawn.log", What::TakenBack))
        .filter(|(agent, _)| safe_agent(agent))
}

fn safe_agent(agent: &str) -> bool {
    (1..=64).contains(&agent.len())
        && agent
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// One line and what it says.
struct Row {
    line: String,
    value: Value,
    deletion: String,
}

impl Row {
    fn text(&self, key: &str) -> &str {
        self.value[key].as_str().unwrap_or_default()
    }
    fn is(&self, status: &str) -> bool {
        self.text("status") == status
    }
}

/// A record that can be read. The engine knows the same three cases: whole, with a last line whose writing was
/// interrupted (it never counted and is set aside), and damaged.
pub struct Record {
    what: What,
    rows: Vec<Row>,
    /// How many bytes come before an interrupted last line.
    pub whole: usize,
}

impl Record {
    /// `Err` is the number of the first damaged line.
    pub fn read(bytes: &[u8], agent: &str, what: What) -> Result<Self, usize> {
        let mut record = Record {
            what,
            rows: Vec::new(),
            whole: bytes.len(),
        };
        let valid = match what {
            What::Forgotten => valid,
            What::TakenBack => valid_withdrawal,
        };
        let mut at = 0;
        for (index, line) in bytes.split_inclusive(|b| *b == b'\n').enumerate() {
            let text = String::from_utf8_lossy(line);
            let text = text.strip_suffix('\n').unwrap_or(&text);
            if !text.chars().all(is_space) {
                match serde_json::from_str::<Value>(text) {
                    Ok(value) if valid(&value, agent) => record.rows.push(Row {
                        line: text.to_owned(),
                        deletion: deletion(&value),
                        value,
                    }),
                    Err(_) if !line.ends_with(b"\n") => record.whole = at,
                    _ => return Err(index + 1),
                }
            }
            at += line.len();
        }
        Ok(record)
    }

    pub fn what(&self) -> What {
        self.what
    }

    /// Whether a deletion has begun and not ended.
    pub fn is_open(&self) -> bool {
        let done = self.rows.iter().filter(|row| row.is("committed"));
        let done: HashSet<_> = done.map(|row| row.text("memoryId")).collect();
        let deletions = self.deletions();
        let mut hiding = deletions.values().filter_map(|rows| hiding(rows));
        hiding.any(|row| !done.contains(row.text("memoryId")))
    }

    fn deletions(&self) -> HashMap<&str, Vec<&Row>> {
        let mut deletions: HashMap<&str, Vec<&Row>> = HashMap::new();
        for row in &self.rows {
            deletions.entry(&row.deletion).or_default().push(row);
        }
        deletions
    }

    /// The lines that have to be added to this record so that it also holds what `backup` does.
    pub fn missing(&self, backup: &Record) -> Vec<String> {
        let (here, there) = (self.deletions(), backup.deletions());
        let known: HashSet<&str> = self.rows.iter().map(|row| row.line.as_str()).collect();
        if self.what == What::TakenBack {
            let lines = backup.rows.iter().map(|row| row.line.as_str());
            return lines
                .filter(|line| !known.contains(line))
                .map(str::to_owned)
                .collect();
        }
        let (mut lines, mut last) = (Vec::new(), HashMap::new());
        for row in &backup.rows {
            if here.contains_key(row.deletion.as_str()) {
                if row.is("failed") || known.contains(row.line.as_str()) {
                    continue;
                }
                last.insert(row.deletion.as_str(), row);
            }
            lines.push(row.line.clone());
        }
        let mut seen = HashSet::new();
        for row in &backup.rows {
            let deletion = row.deletion.as_str();
            let Some(ours) = here.get(deletion).filter(|_| seen.insert(deletion)) else {
                continue;
            };
            let theirs = &there[deletion];
            let (mine, other) = (hiding(ours), hiding(theirs));
            let Some(now) = last.get(deletion) else {
                if let (None, Some(open)) = (mine, other) {
                    lines.push(open.line.clone());
                }
                continue;
            };
            let parted = ours
                .iter()
                .any(|row| theirs.iter().all(|it| it.line != row.line));
            // An attempt that says nothing more is behind the other home, not beside it.
            let says = |row: &&Row| row.is("committed") || row.value["refs"]["neo"].is_object();
            let named = [mine, other].into_iter().flatten().filter(says);
            let named: Vec<_> = named.collect();
            if parted && !named.iter().all(|row| Refs::of(now).covers(&Refs::of(row))) {
                lines.push(together(now, &named));
            }
        }
        lines
    }
}

/// The line of a deletion that says what it hides; `None` if it hides nothing.
fn hiding<'a>(rows: &[&'a Row]) -> Option<&'a Row> {
    let last = rows.last().filter(|row| row.is("attempted"));
    last.or_else(|| rows.iter().rev().find(|row| row.is("committed")))
        .copied()
}

fn deletion(row: &Value) -> String {
    let text = |key: &str| row[key].as_str().unwrap_or_default();
    if let Some(withdrawal) = row["withdrawalId"].as_str() {
        return withdrawal.to_owned();
    }
    match &row["tombstoneId"] {
        Value::Null => format!("{}:{}", text("memoryId"), text("deletedAt")),
        id => id.to_string(),
    }
}

/// What goes with a deletion (`refs.neo`).
struct Refs<'a> {
    /// Its message was looked for with a result to rely on. Otherwise whatever reads like it is hidden too.
    found: bool,
    how: &'a str,
    lists: [&'a [Value]; 3],
    /// `None`: nobody looked yet. The engine does so after it started.
    dreams: Option<&'a [Value]>,
}
const LISTS: [&str; 3] = ["turns", "derived", "sources"];

impl<'a> Refs<'a> {
    fn of(row: &'a Row) -> Self {
        let neo = &row.value["refs"]["neo"];
        let list = |key: &str| neo[key].as_array().map(Vec::as_slice);
        let how = neo["match"].as_str().unwrap_or_default();
        Refs {
            found: matches!(how, "run" | "text" | "none"),
            how,
            lists: LISTS.map(|key| list(key).unwrap_or_default()),
            dreams: list("dreams"),
        }
    }
    fn covers(&self, other: &Refs) -> bool {
        let all = |ours: &[Value], theirs: &[Value]| theirs.iter().all(|it| ours.contains(it));
        let mut lists = self.lists.iter().zip(other.lists);
        (!self.found || other.found)
            && lists.all(|(ours, theirs)| all(ours, theirs))
            && match (self.dreams, other.dreams) {
                (Some(ours), Some(theirs)) => all(ours, theirs),
                (ours, _) => ours.is_none(),
            }
    }
}

/// `row` once more, with everything that the others name. The status is that of the engine's own later lines: the
/// deletion itself is counted once.
fn together(row: &Row, others: &[&Row]) -> String {
    let refs: Vec<_> = others
        .iter()
        .chain([&row])
        .map(|row| Refs::of(row))
        .collect();
    let join = |lists: &mut dyn Iterator<Item = &[Value]>| {
        let mut all: Vec<Value> = Vec::new();
        for item in lists.flatten() {
            if !all.contains(item) {
                all.push(item.clone());
            }
        }
        all
    };
    let mut neo = json!({"v": 1});
    for (at, key) in LISTS.iter().enumerate() {
        neo[key] = join(&mut refs.iter().map(|refs| refs.lists[at])).into();
    }
    neo["match"] = if refs.iter().any(|refs| !refs.found) {
        "wide".into()
    } else {
        let how = |how: &str| refs.iter().any(|refs| refs.how == how);
        ["text", "run"]
            .into_iter()
            .find(|it| how(it))
            .unwrap_or("none")
            .into()
    };
    if refs.iter().all(|refs| refs.dreams.is_some()) {
        neo["dreams"] = join(&mut refs.iter().filter_map(|refs| refs.dreams)).into();
    }
    let mut value = row.value.clone();
    if !value["refs"].is_object() {
        value["refs"] = json!({});
    }
    value["refs"]["neo"] = neo;
    value["status"] = "attempted".into();
    value["purpose"] = "refs".into();
    value.to_string()
}

/// White space as JavaScript has it.
fn is_space(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

/// Whether the engine takes this line of a `.withdrawn.log`; `tests/fixtures/tombstones/withdrawn.jsonl` there holds
/// both to it.
fn valid_withdrawal(row: &Value, agent: &str) -> bool {
    let id = |value: &Value| {
        let parts: Vec<_> = value.as_str().unwrap_or_default().split('-').collect();
        let hex = |part: &&str| part.bytes().all(|b| b.is_ascii_hexdigit());
        parts.iter().map(|part| part.len()).eq([8, 4, 4, 4, 12]) && parts.iter().all(hex)
    };
    let is =
        |key: &str, one_of: [&str; 2]| row[key].as_str().is_some_and(|it| one_of.contains(&it));
    let earlier = &row["previousVersions"];
    row["schemaVersion"].as_u64() == Some(1)
        && row["agentId"] == agent
        && id(&row["withdrawalId"])
        && id(&row["memoryId"])
        && is("status", ["withdrawn", "returned"])
        && is("place", ["private", "shared"])
        && row["at"].is_string()
        && row["source"].is_string()
        && (row.get("previousVersions").is_none()
            || earlier.as_array().is_some_and(|ids| ids.iter().all(id)))
        && (row["replacedBy"].is_null() || id(&row["replacedBy"]))
        && (row["importRunId"].is_null() || row["importRunId"].is_string())
}

/// The same check as the engine's `is_valid_tombstone`; `tests/fixtures/tombstones/lines.jsonl` there holds both to it.
fn valid(row: &Value, agent: &str) -> bool {
    let text = |key: &str| row[key].as_str().unwrap_or_default();
    let said = |key: &str| !text(key).chars().all(is_space);
    let hex = |text: &str| text.bytes().all(|b| b.is_ascii_hexdigit());
    let id: Vec<_> = text("memoryId").split('-').collect();
    let print = text("contentFingerprint");
    row["schemaVersion"].as_f64() == Some(1.0)
        && id.iter().map(|part| part.len()).eq([8, 4, 4, 4, 12])
        && id.iter().all(|part| hex(part))
        && text("agentId") == agent
        && match text("scope") {
            "agent-private" => true,
            "workspace" => said("workspaceId") || said("workspaceKey"),
            "user" => said("ownerUserId"),
            _ => false,
        }
        && matches!(text("status"), "attempted" | "committed" | "failed")
        && print.len() == 64
        && hex(print)
}
