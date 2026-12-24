//! RY-B4: `record-index.json` advanced from verified source offsets.
//!
//! The projection is a fold. Each bucket keeps its earlier keys in order and appends the
//! unseen keys of source rows; a queue status is the last one a row wrote for its ID.
//! Folding the rows after an offset onto the projection of the rows before it equals
//! folding all rows onto the file that projection started from, and equals folding all
//! rows again onto the projection itself, because every key and status of those rows is
//! already in it. The memo is therefore used only while the file on disk is exactly one of
//! those two documents and every source still starts with the bytes already folded.
//! Anything else, including any error on the way, computes the projection in full.
use super::super::memo_lru::{Lru, PARSED_PER_BYTE, PROJECTION_HELD};
use super::{append_id, content_key, project_full};
use crate::{
    contract::{Cancel, EngineError, StoreError},
    neo::{
        derived_fields::{object, text, validate_object},
        journal_io::{self, FILES, MAX_ROWS},
        journal_memo::{self, Mark},
        merged_order::{field, string, truthy},
    },
    store::directory::TrustedDirectory,
    text::{
        js::JsString,
        json::{parse_json, write_json, TolerantJsonValue as Json},
    },
};
use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex, OnceLock, PoisonError},
};

const NAME: &str = "record-index.json";
/// Bucket names in serialization order and the source each one folds, as in the full path.
const BUCKETS: [(&str, Option<usize>); 5] = [
    ("turns", Some(0)),
    ("candidates", None),
    ("candidateContent", Some(1)),
    ("reactions", Some(2)),
    ("behavior", Some(3)),
];
const QUEUE: usize = 4;

struct State {
    buckets: Vec<(Vec<JsString>, HashSet<JsString>)>,
    statuses: Vec<(JsString, Json)>,
    positions: HashMap<JsString, usize>,
}
struct Memo {
    /// The file the state started from (`None`: absent) and the state's own serialization.
    input: Option<Vec<u8>>,
    output: Vec<u8>,
    marks: Vec<Mark>,
    state: State,
}

fn memos() -> &'static Mutex<Lru<Memo>> {
    static MEMOS: OnceLock<Mutex<Lru<Memo>>> = OnceLock::new();
    MEMOS.get_or_init(|| Mutex::new(Lru::shared(PROJECTION_HELD)))
}

pub(super) fn project(dir: &TrustedDirectory, cancel: &Cancel) -> Result<Json, EngineError> {
    match advance(dir, cancel) {
        Ok(value) => {
            #[cfg(debug_assertions)]
            assert!(
                project_full(dir, &Cancel::never()).is_ok_and(|full| full == value),
                "RY-B4: the advanced record index differs from a full projection"
            );
            Ok(value)
        }
        // The full path decides every refusal, exactly as before.
        Err(_) => project_full(dir, cancel),
    }
}

fn advance(dir: &TrustedDirectory, cancel: &Cancel) -> Result<Json, EngineError> {
    if crate::neo::memo_lru::injected("record-index") {
        return Err(StoreError::Unavailable.into());
    }
    let slot = dir.path().to_path_buf();
    let taken = memos()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take(&slot);
    let document = journal_io::bytes(dir, NAME, cancel)?;
    let mut sources = Vec::with_capacity(FILES.len());
    for name in FILES {
        sources.push(journal_io::bytes(dir, name, cancel)?.unwrap_or_default());
    }
    let applies = taken.as_ref().is_some_and(|memo| {
        document.as_deref() == Some(memo.output.as_slice()) || document == memo.input
    });
    let mut folded = Vec::with_capacity(FILES.len());
    let mut marks = Vec::with_capacity(FILES.len());
    let mut resumed = applies;
    for (index, bytes) in sources.iter().enumerate() {
        let mark = taken
            .as_ref()
            .filter(|_| applies)
            .and_then(|memo| memo.marks.get(index));
        let (rows, start, next) =
            journal_memo::since(&dir.path().join(FILES[index]), bytes, mark, cancel)?;
        resumed &= start.is_some();
        folded.push((rows, start.unwrap_or(0)));
        marks.push(next);
    }
    let mut state = match taken {
        Some(memo) if resumed => memo.state,
        _ => {
            // A source no longer starts with the folded bytes: fold everything onto the file.
            folded.iter_mut().for_each(|(_, start)| *start = 0);
            // RS1b (R-CAP-3): a file that may reflect lost source rows is not a base.
            let trusted = crate::neo::derived_seal::base_trusted(dir, cancel)?;
            State::from(document.as_deref().filter(|_| trusted))?
        }
    };
    journal_memo::folded(folded.iter().map(|(rows, start)| rows.len() - start).sum());
    for (bucket, (name, source)) in BUCKETS.iter().enumerate() {
        let Some(source) = source else { continue };
        let (rows, start) = &folded[*source];
        let (values, seen) = &mut state.buckets[bucket];
        for row in &rows[*start..] {
            cancel.check()?;
            let key = if *name == "candidateContent" {
                content_key(row)
            } else {
                append_id(row)
            };
            if let Some(key) = key.filter(|key| !key.is_empty()) {
                if seen.insert(key.clone()) {
                    values.push(key);
                }
            }
        }
        if values.len() > MAX_ROWS {
            return Err(StoreError::Corrupt.into());
        }
    }
    let (rows, start) = &folded[QUEUE];
    for row in &rows[*start..] {
        let id = journal_io::id(row)?;
        let status = field(row, "status")
            .filter(|s| truthy(s))
            .cloned()
            .unwrap_or_else(|| text("pending"));
        if !matches!(status, Json::String(_)) {
            return Err(StoreError::Corrupt.into());
        }
        if let Some(&position) = state.positions.get(&id) {
            state.statuses[position].1 = status;
        } else {
            state.positions.insert(id.clone(), state.statuses.len());
            state.statuses.push((id, status));
        }
        if state.statuses.len() > MAX_ROWS {
            return Err(StoreError::Corrupt.into());
        }
    }
    let value = state.value();
    let mut output = write_json(&value);
    output.push('\n');
    let memo = Memo {
        input: document,
        output: output.into_bytes(),
        marks,
        state,
    };
    // Keys and statuses are held as UTF-16 strings, twice for the bucket sets.
    let weight =
        memo.input.as_ref().map_or(0, Vec::len) + memo.output.len() * (1 + 2 * PARSED_PER_BYTE);
    memos()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .put(slot, memo, weight);
    Ok(value)
}

impl State {
    /// The earlier keys and statuses of the file on disk, validated as the full path does.
    fn from(document: Option<&[u8]>) -> Result<Self, EngineError> {
        let old = match document {
            Some(bytes) => parse_json(std::str::from_utf8(bytes).map_err(|_| StoreError::Corrupt)?)
                .map_err(|_| StoreError::Corrupt)?,
            None => object(vec![]),
        };
        validate_object(&old)?;
        let old_ids = field(&old, "ids")
            .cloned()
            .unwrap_or_else(|| object(vec![]));
        validate_object(&old_ids)?;
        let mut buckets = Vec::new();
        for (bucket, _) in BUCKETS {
            let mut values = Vec::new();
            let mut seen = HashSet::new();
            if let Some(previous) = field(&old_ids, bucket) {
                let Json::Array(previous) = previous else {
                    return Err(StoreError::Corrupt.into());
                };
                for item in previous {
                    let s = string(item);
                    if !s.is_empty() && seen.insert(s.clone()) {
                        values.push(s);
                    }
                }
            }
            buckets.push((values, seen));
        }
        let queue = field(&old, "embeddingQueue")
            .cloned()
            .unwrap_or_else(|| object(vec![]));
        validate_object(&queue)?;
        let statuses = field(&queue, "statuses")
            .cloned()
            .unwrap_or_else(|| object(vec![]));
        validate_object(&statuses)?;
        let Json::Object(statuses) = statuses else {
            return Err(StoreError::Corrupt.into());
        };
        if statuses.len() > MAX_ROWS || statuses.iter().any(|(_, v)| !matches!(v, Json::String(_)))
        {
            return Err(StoreError::Corrupt.into());
        }
        // The serialized key order (and first match for a legacy duplicate key) stays intact.
        let mut positions = HashMap::with_capacity(statuses.len());
        for (index, (id, _)) in statuses.iter().enumerate() {
            positions.entry(id.clone()).or_insert(index);
        }
        Ok(Self {
            buckets,
            statuses,
            positions,
        })
    }
    fn value(&self) -> Json {
        let ids = Json::Object(
            BUCKETS
                .iter()
                .zip(&self.buckets)
                .map(|((name, _), (values, _))| {
                    (
                        JsString::from(*name),
                        Json::Array(values.iter().cloned().map(Json::String).collect()),
                    )
                })
                .collect(),
        );
        object(vec![
            ("version", Json::Number("1".into())),
            ("ids", ids),
            (
                "embeddingQueue",
                object(vec![("statuses", Json::Object(self.statuses.clone()))]),
            ),
        ])
    }
}

/// Forget the memos below `dir`, as a restarted process has none (tests).
#[cfg(test)]
pub(in crate::neo) fn forget_under(dir: &std::path::Path) {
    memos()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .forget_under(dir);
}
