//! 7.21.11 storage fixtures generated independently through Rust Arrow/Lance.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "independent fixture setup"
)]

use super::arrow_schema;
use arrow_array::{
    ArrayRef, BooleanArray, FixedSizeListArray, Float32Array, Float64Array, RecordBatch,
    RecordBatchIterator, StringArray,
};
use arrow_schema::{DataType, Field, Schema};
use lancedb::{
    index::{scalar::FtsIndexBuilder, Index, IndexType},
    query::{ExecutableQuery, QueryBase, Select},
    table::NewColumnTransform,
};
use sha2::{Digest, Sha256};
use std::{fs, path::Path, sync::Arc};

pub(super) const ID: &str = "00000000-0000-4000-8000-000000000001";
const BASE_FIELDS: [&str; 4] = [
    "sessionKey",
    "embeddingTextMode",
    "sensitivity",
    "sensitivitySource",
];
const SPEAKERS: [&str; 6] = [
    "speakerName",
    "speakerId",
    "speakerKind",
    "groupTitle",
    "threadId",
    "replyToId",
];
const SHARING: [(&str, &str); 4] = [
    ("sourceMemoryId", "00000000-0000-4000-8000-000000000003"),
    ("sourceAgentId", "alpha"),
    ("shareIdempotencyKey", "share-key"),
    ("shareProvenance", "{}"),
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Form {
    Legacy,
    Fresh,
    Migrated,
    MigratedThenShared,
    Unknown,
    Corrupt,
    BadPluginType,
    BadPluginNullability,
    BadPluginOrder,
}

fn synthetic_row(schema: &Arc<Schema>, shared: bool) -> RecordBatch {
    let columns = schema
        .fields()
        .iter()
        .map(|field| -> ArrayRef {
            match field.data_type() {
                DataType::Utf8 => {
                    let name = field.name().as_str();
                    let value = match name {
                        "id" => Some(ID),
                        "agentId" | "storedBy" => Some("alpha"),
                        "scope" if shared => Some("workspace"),
                        "scope" => Some("agent-private"),
                        "status" => Some("active"),
                        "text" => Some("D139 synthetic index fixture"),
                        "speakerId" => None,
                        "embeddingTextMode" => Some("clean-v2-group"),
                        _ => Some(name),
                    };
                    Arc::new(StringArray::from(vec![value]))
                }
                DataType::Boolean => Arc::new(BooleanArray::from(vec![false])),
                DataType::Float64 => Arc::new(Float64Array::from(vec![0.0])),
                DataType::FixedSizeList(child, dim) => Arc::new(
                    FixedSizeListArray::try_new(
                        child.clone(),
                        *dim,
                        Arc::new(Float32Array::from(
                            std::iter::once(1.0)
                                .chain(std::iter::repeat_n(0.0, *dim as usize - 1))
                                .collect::<Vec<_>>(),
                        )),
                        None,
                    )
                    .unwrap(),
                ),
                other => panic!("unexpected field: {other:?}"),
            }
        })
        .collect();
    RecordBatch::try_new(schema.clone(), columns).unwrap()
}

pub(super) async fn make_fixture(path: &Path, form: Form, shared: bool) {
    fs::create_dir_all(path).unwrap();
    let mut fields = arrow_schema(4).unwrap().fields().to_vec();
    if matches!(
        form,
        Form::Fresh | Form::BadPluginType | Form::BadPluginNullability | Form::BadPluginOrder
    ) {
        let marker = fields
            .iter()
            .position(|f| f.name() == "validUntil")
            .unwrap();
        fields.splice(
            marker..marker,
            SPEAKERS.map(|name| Arc::new(Field::new(name, DataType::Utf8, true))),
        );
        fields.extend(BASE_FIELDS.map(|name| {
            let ty = if form == Form::BadPluginType && name == "sessionKey" {
                DataType::Boolean
            } else {
                DataType::Utf8
            };
            let nullable = form != Form::BadPluginNullability || name != "sessionKey";
            Arc::new(Field::new(name, ty, nullable))
        }));
        if form == Form::BadPluginOrder {
            fields.swap(marker, marker + 1);
        }
    }
    if form == Form::Unknown {
        fields.push(Arc::new(Field::new("futureMetadata", DataType::Utf8, true)));
    }
    if form == Form::Corrupt {
        fields.swap(0, 1);
    }
    let schema = Arc::new(Schema::new(fields));
    let batch = synthetic_row(&schema, shared);
    let db = lancedb::connect(path.to_str().unwrap())
        .execute()
        .await
        .unwrap();
    let table = db
        .create_table("memories", RecordBatchIterator::new([Ok(batch)], schema))
        .execute()
        .await
        .unwrap();
    let add_sharing = || async {
        table
            .add_columns(
                NewColumnTransform::SqlExpressions(
                    SHARING
                        .map(|(name, value)| (name.to_owned(), format!("'{value}'")))
                        .into(),
                ),
                None,
            )
            .await
            .unwrap();
    };
    if shared && form != Form::MigratedThenShared {
        add_sharing().await;
    }
    if matches!(form, Form::Migrated | Form::MigratedThenShared) {
        for name in BASE_FIELDS.into_iter().chain(SPEAKERS) {
            table
                .add_columns(
                    NewColumnTransform::SqlExpressions(vec![(
                        name.to_owned(),
                        format!("'{name}'"),
                    )]),
                    None,
                )
                .await
                .unwrap();
        }
    }
    if shared && form == Form::MigratedThenShared {
        add_sharing().await;
    }
    if matches!(
        form,
        Form::Fresh | Form::Migrated | Form::MigratedThenShared
    ) {
        table
            .create_index(&["text"], Index::FTS(FtsIndexBuilder::default()))
            .execute()
            .await
            .unwrap();
    }
}

pub(super) fn copy_and_hash(source: &Path, target: Option<&Path>) -> String {
    fn walk(source: &Path, target: Option<&Path>, sha: &mut Sha256) {
        if let Some(target) = target {
            fs::create_dir_all(target).unwrap();
        }
        let mut entries = fs::read_dir(source)
            .unwrap()
            .map(Result::unwrap)
            .collect::<Vec<_>>();
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            sha.update(entry.file_name().to_string_lossy().as_bytes());
            let destination = target.map(|dir| dir.join(entry.file_name()));
            if entry.file_type().unwrap().is_dir() {
                walk(&entry.path(), destination.as_deref(), sha);
            } else {
                let bytes = fs::read(entry.path()).unwrap();
                sha.update(&bytes);
                if let Some(destination) = destination {
                    fs::write(destination, bytes).unwrap();
                }
            }
        }
    }
    let mut sha = Sha256::new();
    walk(source, target, &mut sha);
    format!("{:x}", sha.finalize())
}

pub(super) async fn physical_row(path: &Path, id: &str) -> (Arc<Schema>, Vec<ArrayRef>) {
    let db = lancedb::connect(path.to_str().unwrap())
        .execute()
        .await
        .unwrap();
    let table = db.open_table("memories").execute().await.unwrap();
    let schema = table.schema().await.unwrap();
    if schema.field_with_name("sessionKey").is_ok() {
        assert!(table
            .list_indices()
            .await
            .unwrap()
            .iter()
            .any(|index| index.index_type == IndexType::FTS && index.columns == ["text"]));
    }
    let names = BASE_FIELDS
        .into_iter()
        .chain(SPEAKERS)
        .chain(SHARING.map(|(name, _)| name))
        .filter(|name| schema.field_with_name(name).is_ok())
        .collect::<Vec<_>>();
    if names.is_empty() {
        return (schema, vec![]);
    }
    use futures::TryStreamExt;
    let batches = table
        .query()
        .select(Select::columns(&names))
        .only_if(format!("id = '{id}'"))
        .execute()
        .await
        .unwrap()
        .try_collect::<Vec<_>>()
        .await
        .unwrap();
    assert_eq!(batches.iter().map(RecordBatch::num_rows).sum::<usize>(), 1);
    let row = batches.iter().find(|batch| batch.num_rows() == 1).unwrap();
    (schema, row.columns().to_vec())
}
