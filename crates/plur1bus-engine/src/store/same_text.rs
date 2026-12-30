//! The cards with one text (Ü96).
use super::{backend_error, Store};
use crate::{
    capture::merge_policy::line_feeds,
    contract::StoreError,
    store::{
        filter::{sql_string, CAPTURE_DUPLICATE_FILTER},
        row, RowFilter,
    },
};
use futures::TryStreamExt;
use lancedb::query::{ExecutableQuery, QueryBase, Select};
use serde_json::Value;

/// What says where a card comes from and how private it is.
const COLUMNS: [&str; 5] = [
    "id",
    "origin",
    "sessionKey",
    "sensitivity",
    "sensitivitySource",
];

impl Store {
    /// The active cards with this text, however its lines end, at most `limit`, reduced to [`COLUMNS`] as
    /// far as the table has them. No vector is compared and none is read.
    pub(crate) fn with_text(&self, text: &str, limit: usize) -> Result<Vec<Value>, StoreError> {
        let filter = format!("{CAPTURE_DUPLICATE_FILTER} AND {}", text_is(text));
        self.origins_where(filter, Some(limit))
    }

    /// The same of every row a filter lets through.
    pub(crate) fn origins(&self, filter: &RowFilter) -> Result<Vec<Value>, StoreError> {
        self.origins_where(filter.to_sql()?, None)
    }

    fn origins_where(
        &self,
        filter: String,
        limit: Option<usize>,
    ) -> Result<Vec<Value>, StoreError> {
        self.trusted()?;
        let table = self.table.clone();
        self.executor.run(async move {
            let schema = table.schema().await.map_err(backend_error)?;
            let has = |name: &&str| schema.index_of(name).is_ok();
            let columns = COLUMNS.into_iter().filter(has).map(str::to_owned);
            let columns = Select::columns(&columns.collect::<Vec<_>>());
            let mut query = table.query().select(columns).only_if(filter);
            if let Some(limit) = limit {
                query = query.limit(limit);
            }
            let batches = query
                .execute()
                .await
                .map_err(backend_error)?
                .try_collect::<Vec<_>>()
                .await
                .map_err(backend_error)?;
            let mut rows = Vec::new();
            for batch in &batches {
                rows.extend(row::json_rows(batch)?);
            }
            Ok(rows)
        })
    }
}

/// Only a text of several lines can be there with other line ends.
fn text_is(text: &str) -> String {
    let text = line_feeds(text);
    let column = if text.contains('\n') {
        "replace(replace(text, '\r\n', '\n'), '\r', '\n')"
    } else {
        "text"
    };
    format!("{column} = {}", sql_string(&text))
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "a broken fixture stops the test")]
mod tests {
    use super::*;
    use crate::{
        contract::MemoryRow, embedding::EmbeddingProvider, recall::hash_embed::HashEmbedder,
    };

    fn store(path: &std::path::Path) -> Store {
        let mut space = HashEmbedder::new().identity().clone();
        space.dimension = 4.into();
        Store::create_own(path, &space, 4).unwrap()
    }

    fn card(id: u128, text: &str) -> MemoryRow {
        let mut row = crate::capture::row_defaults::schema_defaults(vec![1., 0., 0., 0.]);
        row.id = uuid::Uuid::from_u128(id).to_string();
        row.text = text.into();
        row.epistemic_status = "observed".into();
        row
    }

    fn found(store: &Store, text: &str) -> Vec<u128> {
        let rows = store.with_text(text, 100).unwrap();
        let id = |row: &Value| row["id"].as_str().unwrap().parse::<uuid::Uuid>().unwrap();
        let mut ids = rows.iter().map(|row| id(row).as_u128()).collect::<Vec<_>>();
        ids.sort_unstable();
        ids
    }

    #[test]
    fn a_text_is_found_whatever_ends_its_lines_and_no_other_is() {
        let scratch = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let store = store(&scratch.path().join("agent"));
        let texts = [
            "One line's text",
            "First\nsecond\nthird",
            "First\r\nsecond\r\nthird",
            "First\rsecond\nthird",
            "First second third",
            "First\n\nsecond\nthird",
            "one line's text",
            r"C:\new\table 'a' -- \r\n",
            "Grüße 😀 % _",
        ];
        let rows = (1..).zip(texts).map(|(id, text)| card(id, text));
        store.upsert(&rows.collect::<Vec<_>>()).unwrap();
        let mut gone = card(90, texts[0]);
        gone.status = "archived".into();
        let mut wrong = card(91, texts[0]);
        wrong.epistemic_status = "invalidated".into();
        store.upsert(&[gone, wrong]).unwrap();
        for (text, expected) in [
            (texts[0], vec![1]),
            (texts[1], vec![2, 3, 4]),
            (texts[2], vec![2, 3, 4]),
            (texts[3], vec![2, 3, 4]),
            (texts[4], vec![5]),
            (texts[5], vec![6]),
            (texts[7], vec![8]),
            (texts[8], vec![9]),
            ("One line's", vec![]),
            ("One line's text ", vec![]),
            ("", vec![]),
        ] {
            assert_eq!(found(&store, text), expected, "{text:?}");
        }
        assert_eq!(store.with_text(texts[1], 2).unwrap().len(), 2);
        assert_eq!(store.origins(&RowFilter::default()).unwrap().len(), 11);
    }
}
