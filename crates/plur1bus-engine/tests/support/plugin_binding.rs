//! R-Ü9-6 fixtures: give a Rust-created table the sixteen plugin columns, as a
//! writable open of a newer plugin appends them, and set each row's chat binding.
#![allow(clippy::unwrap_used, reason = "fixture setup")]
use std::path::Path;

const OLDER: [&str; 10] = [
    "sessionKey",
    "embeddingTextMode",
    "sensitivity",
    "sensitivitySource",
    "speakerName",
    "speakerId",
    "speakerKind",
    "groupTitle",
    "threadId",
    "replyToId",
];
const NEWER: [&str; 6] = [
    "sourceMessageId",
    "reminderDeliveryChannel",
    "reminderQuestionText",
    "addressedToAgent",
    "embeddingContextHeader",
    "embeddingContextVersion",
];

/// The ten older columns only (7.21.2 to 7.21.20), with one row's session key.
#[allow(
    dead_code,
    reason = "not every test bundle that shares this file uses it"
)]
pub fn older_columns_with_session(table_dir: &Path, id: &str, session: &str) {
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let table = lancedb::connect(table_dir.to_str().unwrap())
            .execute()
            .await
            .unwrap()
            .open_table("memories")
            .execute()
            .await
            .unwrap();
        for name in OLDER {
            let value = if name == "embeddingTextMode" {
                "'raw'"
            } else {
                "''"
            };
            table
                .add_columns(
                    lancedb::table::NewColumnTransform::SqlExpressions(vec![(
                        name.to_owned(),
                        value.to_owned(),
                    )]),
                    None,
                )
                .await
                .unwrap();
        }
        table
            .update()
            .only_if(format!("id = '{id}'"))
            .column("sessionKey", format!("'{session}'"))
            .execute()
            .await
            .unwrap();
    });
}

/// `bindings`: (row id, sessionKey, addressedToAgent).
pub fn lock_with_bindings(table_dir: &Path, bindings: &[(&str, &str, &str)]) {
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let table = lancedb::connect(table_dir.to_str().unwrap())
            .execute()
            .await
            .unwrap()
            .open_table("memories")
            .execute()
            .await
            .unwrap();
        for name in OLDER.into_iter().chain(NEWER) {
            let value = match name {
                "embeddingContextVersion" => "0",
                "embeddingTextMode" => "'raw'",
                _ => "''",
            };
            table
                .add_columns(
                    lancedb::table::NewColumnTransform::SqlExpressions(vec![(
                        name.to_owned(),
                        value.to_owned(),
                    )]),
                    None,
                )
                .await
                .unwrap();
        }
        for (id, session, addressed) in bindings {
            table
                .update()
                .only_if(format!("id = '{id}'"))
                .column("sessionKey", format!("'{session}'"))
                .column("addressedToAgent", format!("'{addressed}'"))
                .execute()
                .await
                .unwrap();
        }
    });
}

/// The stored (sessionKey, addressedToAgent) of one row.
pub fn binding_of(table_dir: &Path, id: &str) -> (String, String) {
    use futures::TryStreamExt;
    use lancedb::query::{ExecutableQuery, QueryBase, Select};
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let table = lancedb::connect(table_dir.to_str().unwrap())
            .execute()
            .await
            .unwrap()
            .open_table("memories")
            .execute()
            .await
            .unwrap();
        let batches = table
            .query()
            .select(Select::columns(&["sessionKey", "addressedToAgent"]))
            .only_if(format!("id = '{id}'"))
            .execute()
            .await
            .unwrap()
            .try_collect::<Vec<_>>()
            .await
            .unwrap();
        let batch = batches.iter().find(|b| b.num_rows() == 1).unwrap();
        let text = |i: usize| {
            batch
                .column(i)
                .as_any()
                .downcast_ref::<arrow_array::StringArray>()
                .unwrap()
                .value(0)
                .to_owned()
        };
        (text(0), text(1))
    })
}

/// The columns the engine gives its own tables: a pool opens this one for writing. The cards that are
/// there already hold NULL in them.
#[allow(
    dead_code,
    reason = "not every test bundle that shares this file uses it"
)]
pub fn own_columns(table_dir: &Path) {
    use plur1bus_engine::store::{OpenMode, StorePool};
    let base = table_dir.parent().unwrap();
    let agent = table_dir.file_name().unwrap().to_str().unwrap();
    let pool = StorePool::open(base, OpenMode::ReadWrite, None, 1).unwrap();
    drop(pool.get(agent).unwrap());
}

/// Set text columns of one row past the engine.
#[allow(
    dead_code,
    reason = "not every test bundle that shares this file uses it"
)]
pub fn set_columns(table_dir: &Path, id: &str, columns: &[(&str, &str)]) {
    if columns.is_empty() {
        return;
    }
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let table = lancedb::connect(table_dir.to_str().unwrap())
            .execute()
            .await
            .unwrap()
            .open_table("memories")
            .execute()
            .await
            .unwrap();
        let mut update = table.update().only_if(format!("id = '{id}'"));
        for (name, value) in columns {
            update = update.column(*name, format!("'{value}'"));
        }
        update.execute().await.unwrap();
    });
}

/// The version of the table and everything in it: the same twice means that nothing was committed.
#[allow(
    dead_code,
    reason = "not every test bundle that shares this file uses it"
)]
pub fn contents(table_dir: &Path) -> (u64, String) {
    use futures::TryStreamExt;
    use lancedb::query::ExecutableQuery;
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let table = lancedb::connect(table_dir.to_str().unwrap())
            .execute()
            .await
            .unwrap()
            .open_table("memories")
            .execute()
            .await
            .unwrap();
        let batches = table.query().execute().await.unwrap();
        let batches = batches.try_collect::<Vec<_>>().await.unwrap();
        (table.version().await.unwrap(), format!("{batches:?}"))
    })
}

/// These columns of one row, as text; `None` for NULL.
#[allow(
    dead_code,
    reason = "not every test bundle that shares this file uses it"
)]
pub fn columns_of<const N: usize>(
    table_dir: &Path,
    id: &str,
    names: [&str; N],
) -> [Option<String>; N] {
    use arrow_array::{Array, StringArray};
    use futures::TryStreamExt;
    use lancedb::query::{ExecutableQuery, QueryBase, Select};
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let table = lancedb::connect(table_dir.to_str().unwrap())
            .execute()
            .await
            .unwrap()
            .open_table("memories")
            .execute()
            .await
            .unwrap();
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
        let batch = batches.iter().find(|b| b.num_rows() == 1).unwrap();
        names.map(|name| {
            let column = batch.column_by_name(name).unwrap();
            let column = column.as_any().downcast_ref::<StringArray>().unwrap();
            column.is_valid(0).then(|| column.value(0).to_owned())
        })
    })
}
