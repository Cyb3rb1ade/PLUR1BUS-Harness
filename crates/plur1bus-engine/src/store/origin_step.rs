//! The step that gives a table of the engine its own origin columns (R-RS27-1).
//!
//! It is one commit that changes the schema and no data file, so a crash leaves the table with all three
//! columns or with none, and a large table costs no more than a small one. A table that carries any plugin
//! column is left alone, whoever added it: nothing marks a column that is there already. Reads and
//! read-only opens never take the step.
//!
//! The way back is to drop the three columns, again a change of the schema alone. The table then has the
//! form it had before; what the columns held is gone.
use super::{backend_error, row, Store};
use crate::{
    contract::StoreError,
    store::plugin_columns::{own_fields, OriginColumns},
};
use lancedb::table::NewColumnTransform;
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
};

/// How often the step is tried again after another writer's commit, as for a patch.
const ATTEMPTS: usize = 10;

/// How the step ended for a table.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Step {
    /// The table has its columns, or never gets any.
    Done,
    /// It could not be done now.
    Later,
}

impl Store {
    /// Give a table without any origin column the engine's own. Never fails the open: a table that
    /// cannot take the columns is used as it is, and its new cards have no origin.
    pub(crate) fn ensure_origin_columns(&mut self) -> Step {
        match self.add_origin_columns() {
            Ok(true) => Step::Done,
            Ok(false) => {
                self.keeps_its_form("its file format takes no columns");
                Step::Done
            }
            Err(_) => {
                self.keeps_its_form("the columns could not be added");
                Step::Later
            }
        }
    }

    /// False when the storage format cannot take the columns.
    fn add_origin_columns(&mut self) -> Result<bool, StoreError> {
        if self.origin_columns() != OriginColumns::Absent {
            return Ok(true);
        }
        self.trusted()?;
        #[cfg(test)]
        if refusal::holds(&self.path) {
            return Err(StoreError::Unavailable);
        }
        let table = self.table.clone();
        let added = self.executor.run(async move {
            for attempt in 0..ATTEMPTS {
                let schema = table.schema().await.map_err(backend_error)?;
                // Another writer, the engine or a plugin, may have added its columns meanwhile.
                if crate::store::plugin_columns::origin_columns(&schema) != OriginColumns::Absent {
                    return Ok(Some(schema));
                }
                if legacy_storage(&table).await? {
                    return Ok(None);
                }
                let columns = Arc::new(arrow_schema::Schema::new(own_fields()));
                #[cfg(test)]
                crash::point("before");
                let added = table
                    .add_columns(NewColumnTransform::AllNulls(columns), None)
                    .await;
                #[cfg(test)]
                crash::point("after");
                match added {
                    Ok(_) => return table.schema().await.map(Some).map_err(backend_error),
                    Err(error) if attempt + 1 == ATTEMPTS => return Err(backend_error(error)),
                    // Another commit came first: look at the table again.
                    Err(_) => {}
                }
            }
            Err(StoreError::Busy)
        })?;
        let Some(schema) = added else {
            return Ok(false);
        };
        row::validate_open_schema(&schema, true)?;
        self.schema = schema;
        Ok(true)
    }

    /// One line per table and process, without its path.
    fn keeps_its_form(&self, why: &str) {
        static TOLD: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);
        let mut told = TOLD.lock().unwrap_or_else(PoisonError::into_inner);
        if told
            .get_or_insert_with(HashSet::new)
            .insert(self.path.clone())
        {
            log::warn!("store: new cards of one table are stored without their chat: {why}");
            #[cfg(test)]
            warnings::push(&self.path);
        }
    }
}

/// Columns without data exist only since Lance's second file format.
async fn legacy_storage(table: &lancedb::Table) -> Result<bool, StoreError> {
    let dataset = table.dataset().ok_or(StoreError::Unavailable)?;
    let dataset = dataset.get().await.map_err(backend_error)?;
    Ok(dataset.manifest().should_use_legacy_format())
}

/// Take the engine's columns off a table a test is about to turn into a plugin's. Without the three of
/// them nothing happens.
#[cfg(test)]
#[allow(
    clippy::expect_used,
    reason = "a fixture that cannot be built stops the test"
)]
pub(crate) async fn without_own_columns(table: &lancedb::Table) {
    let schema = table.schema().await.expect("a readable table");
    if crate::store::plugin_columns::origin_columns(&schema) == OriginColumns::Own {
        let names = own_fields();
        let names = names.iter().map(|field| field.name().as_str());
        let dropped = table.drop_columns(&names.collect::<Vec<_>>()).await;
        dropped.expect("columns that can be dropped");
    }
}

/// Tests that end the process next to the commit.
#[cfg(test)]
pub(crate) mod crash {
    pub(super) fn point(at: &str) {
        if std::env::var("PLUR1BUS_RX_ORIGIN_STEP_CRASH").is_ok_and(|wanted| wanted == at) {
            std::process::abort();
        }
    }
}

/// Tables a test keeps from taking the columns for a while.
#[cfg(test)]
pub(crate) mod refusal {
    use std::{
        path::{Path, PathBuf},
        sync::{Mutex, PoisonError},
    };

    static TABLES: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

    fn real(table: &Path) -> PathBuf {
        table.canonicalize().unwrap_or_else(|_| table.to_owned())
    }
    pub(crate) fn begin(table: &Path) {
        let mut tables = TABLES.lock().unwrap_or_else(PoisonError::into_inner);
        tables.push(real(table));
    }
    pub(crate) fn end(table: &Path) {
        let mut tables = TABLES.lock().unwrap_or_else(PoisonError::into_inner);
        tables.retain(|held| *held != real(table));
    }
    pub(super) fn holds(table: &Path) -> bool {
        let tables = TABLES.lock().unwrap_or_else(PoisonError::into_inner);
        !tables.is_empty() && tables.contains(&real(table))
    }
}

/// Which tables were warned about, for tests.
#[cfg(test)]
pub(crate) mod warnings {
    use std::{
        path::{Path, PathBuf},
        sync::{Mutex, PoisonError},
    };

    static ABOUT: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

    pub(super) fn push(table: &Path) {
        let mut about = ABOUT.lock().unwrap_or_else(PoisonError::into_inner);
        about.push(table.to_owned());
    }

    pub(crate) fn about(table: &Path) -> usize {
        let about = ABOUT.lock().unwrap_or_else(PoisonError::into_inner);
        about.iter().filter(|path| *path == table).count()
    }
}
