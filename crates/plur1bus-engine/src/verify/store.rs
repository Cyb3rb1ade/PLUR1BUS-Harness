//! One physical table: the engine's own verdict (`Store::open`, read only) and, independently
//! of it, counts, columns and embedding identity, so a refused table can still be described.

use crate::{
    contract::{StoreError, VectorSpaceIdentity},
    store::{
        grown_columns,
        identity::canonical_identity,
        plugin_columns::{self, OriginColumns},
        row::arrow_schema,
        shared_row,
    },
    store::{OpenMode, Store},
};
use arrow_array::{Array, LargeStringArray, RecordBatch, StringArray};
use arrow_schema::{DataType, Schema};
use futures::TryStreamExt;
use lancedb::query::ExecutableQuery;
use serde::Serialize;
use serde_json::Value;
use std::{collections::HashMap, path::Path};

/// Row counts of one table. `physical` is what `report.json` records; `active` is what counts
/// for acceptance (`status` active, empty or absent).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub(super) struct Rows {
    pub physical: u64,
    pub active: u64,
    pub archived: u64,
    pub superseded: u64,
    pub deleted: u64,
    /// Any other status value. The value itself is never reported.
    pub other: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Identity {
    /// `recorded`, `missing` or `invalid`.
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dimension: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identity_id: Option<String>,
}

impl Identity {
    fn without_values(state: &'static str) -> Self {
        Self {
            state,
            provider: None,
            model: None,
            revision: None,
            dimension: None,
            identity_id: None,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct Mismatch {
    pub column: String,
    /// `missing`, `type`, `nullability` or `order`.
    pub problem: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub found: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub(super) struct Columns {
    /// Columns this version knows.
    pub known: usize,
    /// Of those, the plugin columns (chat origin, confidentiality, speakers).
    pub plugin: Vec<String>,
    /// Of those, the origin columns the Harness gave its own table. Recall reads such a table.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub own: Vec<String>,
    /// Baseline columns that an older plugin version appended to a table it had created
    /// without them. The engine reads and writes this grown form.
    pub appended: Vec<String>,
    /// Of those, the ones that hold whole numbers although fractions are written elsewhere.
    #[serde(rename = "wholeNumbersOnly")]
    pub whole_numbers_only: Vec<String>,
    /// Columns this version does not know: the table is newer.
    pub unknown: Vec<String>,
    /// Known columns whose layout the engine does not accept.
    pub mismatched: Vec<Mismatch>,
}

/// What was found about one table.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Facts {
    /// `ok`, `newer-schema`, `schema-mismatch`, `corrupt`, `untrusted-path` or `unreadable`.
    pub status: &'static str,
    /// Absent when the table could not be read through.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rows: Option<Rows>,
    /// IDs that more than one row has and that are not deleted in all of them. Absent when none is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duplicate_ids: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vector_dimension: Option<u64>,
    pub embedding_identity: Identity,
    pub columns: Columns,
    /// What makes a refused table readable, where something does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remedy: Option<&'static str>,
}

impl Facts {
    pub(super) fn failed(status: &'static str) -> Self {
        Self {
            status,
            rows: None,
            duplicate_ids: None,
            vector_dimension: None,
            embedding_identity: Identity::without_values("missing"),
            columns: Columns::default(),
            remedy: None,
        }
    }
}

/// Inspect the store directory holding `memories.lance`. A panic of the storage library on a
/// damaged file ends this one inspection, not the command.
pub(super) fn inspect(directory: &Path) -> Facts {
    let directory = directory.to_path_buf();
    std::thread::spawn(move || inspect_here(&directory))
        .join()
        .unwrap_or_else(|_| Facts::failed("corrupt"))
}

fn inspect_here(directory: &Path) -> Facts {
    let verdict = Store::open(directory, OpenMode::ReadOnly, None).map(drop);
    if matches!(verdict, Err(StoreError::UntrustedPath)) {
        return Facts::failed("untrusted-path");
    }
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return Facts::failed("unreadable");
    };
    let mut facts = runtime
        .block_on(read(directory))
        .unwrap_or_else(|()| Facts::failed("corrupt"));
    facts.status = match verdict {
        _ if !facts.columns.unknown.is_empty() => "newer-schema",
        Ok(()) => facts.status,
        Err(StoreError::NewerSchema) => "newer-schema",
        Err(StoreError::Corrupt) if !facts.columns.mismatched.is_empty() => "schema-mismatch",
        Err(StoreError::Corrupt) => "corrupt",
        Err(_) => "unreadable",
    };
    // Only where nothing but columns the plugin would append is missing.
    let columns = &facts.columns;
    if facts.status == "schema-mismatch"
        && columns.mismatched.iter().all(|mismatch| {
            mismatch.problem == "missing" && grown_columns::appendable(&mismatch.column)
        })
    {
        facts.remedy = Some("open-once-with-current-plugin");
    }
    facts
}

/// Column names come from the file, so only plain identifiers are echoed.
pub(super) fn safe_name(name: &str) -> String {
    let plain = !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'));
    if plain {
        name.to_owned()
    } else {
        "<unprintable>".to_owned()
    }
}

fn layout_name(kind: &DataType, nullable: bool) -> String {
    let null = if nullable { "nullable" } else { "required" };
    match kind {
        DataType::FixedSizeList(..) => format!("Vector {null}"),
        other => format!("{other} {null}"),
    }
}

fn columns(schema: &Schema, dimension: u64) -> Columns {
    let mut out = Columns::default();
    let Some(baseline) = usize::try_from(dimension)
        .ok()
        .and_then(|dim| arrow_schema(dim).ok())
    else {
        return out;
    };
    let origin = plugin_columns::origin_columns(schema);
    let mut found = Vec::new();
    for field in schema.fields() {
        let name = field.name().as_str();
        if let Ok(expected) = baseline.field_with_name(name) {
            out.known += 1;
            if grown_columns::appended(field) {
                out.appended.push(name.to_owned());
                if name == "halfLifeDays" && field.data_type() == &DataType::Int64 {
                    out.whole_numbers_only.push(name.to_owned());
                }
                // Appended columns have no place in the order of the seed row.
                continue;
            }
            found.push(name);
            let same_type = field.data_type() == expected.data_type()
                || (expected.data_type() == &DataType::Utf8
                    && field.data_type() == &DataType::LargeUtf8);
            if !same_type || field.is_nullable() != expected.is_nullable() {
                out.mismatched.push(Mismatch {
                    column: name.to_owned(),
                    problem: if same_type { "nullability" } else { "type" },
                    expected: Some(layout_name(expected.data_type(), expected.is_nullable())),
                    found: Some(layout_name(field.data_type(), field.is_nullable())),
                });
            }
        } else if plugin_columns::contains(name) {
            out.known += 1;
            match origin {
                OriginColumns::Own => out.own.push(name.to_owned()),
                _ => out.plugin.push(name.to_owned()),
            }
        } else if shared_row::COLUMNS.contains(&name) {
            out.known += 1;
        } else {
            out.unknown.push(safe_name(name));
        }
    }
    let mut present = Vec::new();
    for field in baseline.fields() {
        if found.contains(&field.name().as_str()) {
            present.push(field.name().as_str());
        } else if !out.appended.contains(field.name()) {
            out.mismatched.push(Mismatch {
                column: field.name().clone(),
                problem: "missing",
                expected: Some(layout_name(field.data_type(), field.is_nullable())),
                found: None,
            });
        }
    }
    if let Some((first, _)) = found.iter().zip(&present).find(|(a, b)| a != b) {
        out.mismatched.push(Mismatch {
            column: (*first).to_owned(),
            problem: "order",
            expected: None,
            found: None,
        });
    }
    out
}

fn text_at<'a>(batch: &'a RecordBatch, column: &str, row: usize) -> Result<Option<&'a str>, ()> {
    let Some(array) = batch.column_by_name(column) else {
        return Ok(None);
    };
    if array.is_null(row) {
        return Ok(None);
    }
    if let Some(values) = array.as_any().downcast_ref::<StringArray>() {
        return Ok(Some(values.value(row)));
    }
    array
        .as_any()
        .downcast_ref::<LargeStringArray>()
        .map(|values| Some(values.value(row)))
        .ok_or(())
}

/// Read every row of every column, so that a damaged data file surfaces here, and keep only
/// the lifecycle counts.
async fn read(directory: &Path) -> Result<Facts, ()> {
    let connection = lancedb::connect(directory.to_str().ok_or(())?)
        .execute()
        .await
        .map_err(drop)?;
    let table = connection
        .open_table("memories")
        .execute()
        .await
        .map_err(drop)?;
    let schema = table.schema().await.map_err(drop)?;
    let dimension = match schema.field_with_name("vector").map(|f| f.data_type()) {
        Ok(DataType::FixedSizeList(_, width)) => u64::try_from(*width).map_err(drop)?,
        _ => return Err(()),
    };
    let columns = columns(&schema, dimension);
    let mut rows = Rows::default();
    // How many rows an ID has, and whether one of them is not deleted.
    let mut ids = HashMap::<String, (usize, bool)>::new();
    let mut batches = table.query().execute().await.map_err(drop)?;
    while let Some(batch) = batches.try_next().await.map_err(drop)? {
        for row in 0..batch.num_rows() {
            rows.physical += 1;
            let id = text_at(&batch, "id", row)?;
            // The seed row of a table creation that never got to delete it.
            let seed = id == Some("__schema__");
            let status = text_at(&batch, "status", row)?;
            if let Some(id) = id {
                let (count, there) = ids.entry(id.to_owned()).or_default();
                *count += 1;
                *there |= status != Some("deleted");
            }
            match status {
                None | Some("" | "active") => rows.active += u64::from(!seed),
                Some("archived") => rows.archived += 1,
                Some("superseded") => rows.superseded += 1,
                Some("deleted") => rows.deleted += 1,
                Some(_) => rows.other += 1,
            }
        }
    }
    let names = connection.table_names().execute().await.map_err(drop)?;
    let embedding_identity = if names.iter().any(|name| name == "_embedding_identity") {
        identity(&connection)
            .await
            .unwrap_or_else(|()| Identity::without_values("invalid"))
    } else {
        Identity::without_values("missing")
    };
    let doubled = ids
        .into_values()
        .filter(|(count, there)| *count > 1 && *there);
    Ok(Facts {
        status: "ok",
        rows: Some(rows),
        duplicate_ids: Some(doubled.count()).filter(|count| *count > 0),
        vector_dimension: Some(dimension),
        embedding_identity,
        columns,
        remedy: None,
    })
}

async fn identity(connection: &lancedb::Connection) -> Result<Identity, ()> {
    let table = connection
        .open_table("_embedding_identity")
        .execute()
        .await
        .map_err(drop)?;
    let batches: Vec<RecordBatch> = table
        .query()
        .execute()
        .await
        .map_err(drop)?
        .try_collect()
        .await
        .map_err(drop)?;
    if batches.iter().map(RecordBatch::num_rows).sum::<usize>() != 1 {
        return Err(());
    }
    let batch = batches.iter().find(|b| b.num_rows() == 1).ok_or(())?;
    let stored: VectorSpaceIdentity =
        serde_json::from_str(text_at(batch, "identity", 0)?.ok_or(())?).map_err(drop)?;
    let (normalized, _, id) = canonical_identity(&stored).map_err(drop)?;
    Ok(Identity {
        state: "recorded",
        dimension: normalized.dimension.as_u64(),
        revision: serde_json::to_value(&normalized.revision).ok(),
        provider: Some(normalized.provider),
        model: Some(normalized.model),
        identity_id: Some(id),
    })
}
