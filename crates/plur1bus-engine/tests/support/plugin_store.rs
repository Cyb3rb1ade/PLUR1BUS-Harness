//! 7.21.11 and 7.29.2 storage fixtures built independently through Rust Arrow/Lance.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "independent fixture setup"
)]

use super::arrow_schema;
use arrow_array::{
    Array, ArrayRef, BooleanArray, FixedSizeListArray, Float32Array, Float64Array, RecordBatch,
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
pub(super) const NEW_FIELDS: [&str; 6] = [
    "sourceMessageId",
    "reminderDeliveryChannel",
    "reminderQuestionText",
    "addressedToAgent",
    "embeddingContextHeader",
    "embeddingContextVersion",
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
    Current,
    CurrentNull,
    UpgradedBase,
    UpgradedPrevious,
    BadMessageOrder,
    BadContextType,
    BadAddressNullability,
    BadMixed,
    BadReminderType,
    BadAppendedVersionType,
    BadContextOrder,
    BadReminderPair,
}

fn synthetic_row(schema: &Arc<Schema>, shared: bool, form: Form) -> RecordBatch {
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
                        "sourceMessageId" | "embeddingContextHeader"
                            if form == Form::CurrentNull =>
                        {
                            None
                        }
                        "embeddingTextMode" => Some("clean-v2-group"),
                        _ => Some(name),
                    };
                    Arc::new(StringArray::from(vec![value]))
                }
                DataType::Int64 => Arc::new(arrow_array::Int64Array::from(vec![7])),
                DataType::Boolean => Arc::new(BooleanArray::from(vec![false])),
                DataType::Float64 if field.name() == "embeddingContextVersion" => {
                    Arc::new(Float64Array::from(vec![
                        (form != Form::CurrentNull).then_some(0.41733280085163044)
                    ]))
                }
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
        Form::Fresh
            | Form::BadPluginType
            | Form::BadPluginNullability
            | Form::BadPluginOrder
            | Form::Current
            | Form::CurrentNull
            | Form::UpgradedPrevious
            | Form::BadMessageOrder
            | Form::BadContextType
            | Form::BadAddressNullability
            | Form::BadMixed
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
    if matches!(
        form,
        Form::Current
            | Form::CurrentNull
            | Form::BadMessageOrder
            | Form::BadContextType
            | Form::BadAddressNullability
            | Form::BadMixed
    ) {
        for (name, before) in [
            (
                "sourceMessageId",
                if form == Form::BadMessageOrder {
                    "sourceTurnId"
                } else {
                    "sourceMessageRole"
                },
            ),
            ("reminderDeliveryChannel", "remindAt"),
            ("reminderQuestionText", "dispatchCount"),
            ("addressedToAgent", "validUntil"),
            ("embeddingContextHeader", "sensitivity"),
            ("embeddingContextVersion", "sensitivity"),
        ] {
            let at = fields.iter().position(|f| f.name() == before).unwrap();
            let kind = if name == "embeddingContextVersion" && form != Form::BadContextType {
                DataType::Float64
            } else {
                DataType::Utf8
            };
            let nullable = name != "addressedToAgent" || form != Form::BadAddressNullability;
            fields.insert(at, Arc::new(Field::new(name, kind, nullable)));
        }
    }
    if form == Form::BadMixed {
        for f in &mut fields {
            if matches!(
                f.name().as_str(),
                "embeddingContextHeader" | "embeddingContextVersion"
            ) {
                let ty = if f.name() == "embeddingContextVersion" {
                    DataType::Int64
                } else {
                    DataType::Utf8
                };
                *f = Arc::new(Field::new(f.name(), ty, false));
            }
        }
    }
    if form == Form::Unknown {
        fields.push(Arc::new(Field::new("futureMetadata", DataType::Utf8, true)));
    }
    if form == Form::BadReminderType {
        fields.push(Arc::new(Field::new(
            "reminderDeliveryChannel",
            DataType::Boolean,
            false,
        )));
    }
    if form == Form::BadAppendedVersionType {
        fields.push(Arc::new(Field::new(
            "embeddingContextVersion",
            DataType::Float64,
            false,
        )));
    }
    if form == Form::BadContextOrder {
        fields.push(Arc::new(Field::new(
            "embeddingContextVersion",
            DataType::Int64,
            false,
        )));
        fields.push(Arc::new(Field::new(
            "embeddingContextHeader",
            DataType::Utf8,
            false,
        )));
    }
    if form == Form::BadReminderPair {
        let at = fields.iter().position(|f| f.name() == "remindAt").unwrap();
        fields.insert(
            at,
            Arc::new(Field::new("reminderDeliveryChannel", DataType::Utf8, true)),
        );
        fields.push(Arc::new(Field::new(
            "reminderQuestionText",
            DataType::Utf8,
            false,
        )));
    }
    if form == Form::Corrupt {
        fields.swap(0, 1);
    }
    let schema = Arc::new(Schema::new(fields));
    let batch = synthetic_row(&schema, shared, form);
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
    if matches!(form, Form::UpgradedBase | Form::UpgradedPrevious) {
        // 7.29.2 appends only missing names, in migration order. SQL integer
        // literals create Int64 even though a fresh seed infers Float64.
        let mut names = vec![
            "sourceMessageId",
            "reminderDeliveryChannel",
            "reminderQuestionText",
        ];
        if form == Form::UpgradedBase {
            names.extend(["sessionKey", "embeddingTextMode"]);
        }
        names.extend(["embeddingContextHeader", "embeddingContextVersion"]);
        if form == Form::UpgradedBase {
            names.extend(["sensitivity", "sensitivitySource"]);
            names.extend(SPEAKERS);
        }
        names.push("addressedToAgent");
        for name in names {
            let value = if name == "embeddingContextVersion" {
                "9007199254740993".to_owned()
            } else {
                format!("'{name}'")
            };
            table
                .add_columns(
                    NewColumnTransform::SqlExpressions(vec![(name.to_owned(), value)]),
                    None,
                )
                .await
                .unwrap();
        }
    }
    if matches!(
        form,
        Form::Fresh
            | Form::Migrated
            | Form::MigratedThenShared
            | Form::Current
            | Form::CurrentNull
            | Form::UpgradedBase
            | Form::UpgradedPrevious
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

/// Positions of `embeddingContextHeader` and `embeddingContextVersion` in
/// `physical_row` on a table with all sixteen plugin columns.
pub(super) const CONTEXT_SLOTS: [usize; 2] = [14, 15];

/// R-Ü9-7: an empty header or a zero version, never NULL.
pub(super) fn cleared_context(column: &ArrayRef) -> bool {
    match column.data_type() {
        DataType::Utf8 => column
            .as_any()
            .downcast_ref::<StringArray>()
            .is_some_and(|a| !a.is_null(0) && a.value(0).is_empty()),
        DataType::Float64 => column
            .as_any()
            .downcast_ref::<Float64Array>()
            .is_some_and(|a| !a.is_null(0) && a.value(0) == 0.),
        DataType::Int64 => column
            .as_any()
            .downcast_ref::<arrow_array::Int64Array>()
            .is_some_and(|a| !a.is_null(0) && a.value(0) == 0),
        _ => false,
    }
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
        .chain(NEW_FIELDS)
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
