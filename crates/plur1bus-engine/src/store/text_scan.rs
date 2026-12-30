//! What the cards of a table say, read without their vectors (Ü114).
use super::{chat_evidence::texts, Store, StoreError};
use crate::store::RowFilter;
use arrow_array::{cast::AsArray, types::Float64Type};
use arrow_schema::DataType;

impl Store {
    /// Hand every card the filter lets through to `read`: its id, when it was made, and its text and
    /// summary. The scan ends when `read` answers `false`.
    pub(crate) fn each_text(
        &self,
        filter: &RowFilter,
        mut read: impl FnMut(&str, f64, [&str; 2]) -> bool,
    ) -> Result<(), StoreError> {
        const NAMES: [&str; 4] = ["id", "text", "summary", "createdAt"];
        let mut goes_on = true;
        self.each_batch(&NAMES, filter.to_sql()?, |batch| {
            let at = batch
                .column_by_name("createdAt")
                .ok_or(StoreError::Corrupt)?;
            let at = arrow_cast::cast(at, &DataType::Float64).map_err(|_| StoreError::Corrupt)?;
            let at = at.as_primitive::<Float64Type>().iter();
            let said = texts(batch, "text")?.zip(texts(batch, "summary")?);
            for ((id, at), (text, summary)) in texts(batch, "id")?.zip(at).zip(said) {
                if !goes_on {
                    break;
                }
                let id = id.ok_or(StoreError::Corrupt)?;
                let said = [text.unwrap_or_default(), summary.unwrap_or_default()];
                goes_on = read(id, at.unwrap_or_default(), said);
            }
            Ok(())
        })
    }
}
