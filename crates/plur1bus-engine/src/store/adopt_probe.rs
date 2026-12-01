//! Inspect copied tables through the normal read-only store opener, before sampling vectors.
use super::{backend_error, OpenMode, Store};
use crate::{
    contract::{Cancel, StoreError},
    store::row,
    text::js::js_trim,
};
use futures::TryStreamExt;
use lancedb::query::{ExecutableQuery, QueryBase, Select};
use std::path::Path;

/// A raw persisted vector and its nonempty trimmed passage.
#[derive(Clone, Debug)]
pub struct ProbeRow {
    /// Stored passage, with Node's whitespace trimming.
    pub text: String,
    /// Persisted components widened for the Node cosine calculation.
    pub vector: Vec<f64>,
}
/// Nonempty finite components with positive squared norm, as in the Node probe.
pub fn valid_vector(vector: &[f64]) -> bool {
    !vector.is_empty()
        && vector.iter().all(|v| v.is_finite())
        && vector.iter().map(|v| v * v).sum::<f64>() > 0.
}
/// Read at most sixteen valid active rows in batches of two hundred.
/// The held directory is checked before and after the read; no create/open-for-write API is used.
pub fn read(path: &Path, cancel: &Cancel) -> Result<Vec<ProbeRow>, StoreError> {
    cancel.check().map_err(|_| StoreError::Unavailable)?;
    let store = Store::open(path, OpenMode::ReadOnly, None)?;
    let table = store.table.clone();
    let cancel = cancel.clone();
    let rows = store.executor.run(async move {
        let mut rows = Vec::new();
        let mut offset = 0;
        while rows.len() < 16 {
            if cancel.is_cancelled() {
                return Err(StoreError::Unavailable);
            }
            let batches = table
                .query()
                .select(Select::columns(&["text", "vector"]))
                .limit(200)
                .offset(offset)
                .only_if("status IS NULL OR status = 'active' OR status = ''")
                .execute()
                .await
                .map_err(backend_error)?
                .try_collect::<Vec<_>>()
                .await
                .map_err(backend_error)?;
            let mut count = 0;
            for batch in batches {
                count += batch.num_rows();
                for row in row::json_rows(&batch)? {
                    let text = js_trim(row["text"].as_str().unwrap_or(""));
                    let Some(vector) = row["vector"]
                        .as_array()
                        .and_then(|v| v.iter().map(|v| v.as_f64()).collect::<Option<Vec<_>>>())
                    else {
                        continue;
                    };
                    if !text.is_empty() && valid_vector(&vector) {
                        rows.push(ProbeRow {
                            text: text.to_owned(),
                            vector,
                        });
                        if rows.len() == 16 {
                            break;
                        }
                    }
                }
                if rows.len() == 16 {
                    break;
                }
            }
            if count < 200 {
                break;
            }
            offset += count;
        }
        Ok(rows)
    })?;
    store.trusted()?;
    Ok(rows)
}
