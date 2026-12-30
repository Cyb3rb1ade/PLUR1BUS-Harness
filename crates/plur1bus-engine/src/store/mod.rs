//! Node-compatible persisted memory stores.
pub(crate) mod applied_deletions;
pub mod atomic_write;
pub mod checkpoint;
pub(crate) mod control_file;
pub mod directory;
pub(crate) mod dream_ledger;
/// RS1b: one full sync per capture instead of one per step (R-CAP-1).
pub(crate) mod durability;
#[cfg(test)]
pub(crate) mod durability_probe;
pub mod filter;
/// Bounded LanceDB fragment compaction after capture (RE-D161).
pub mod fragment_compactor;
pub(crate) mod grown_columns;
pub mod identity;
pub(crate) mod imported_deletions;
pub(crate) mod kernel_lease;
pub mod lance;
pub mod ledger;
pub mod ledger_types;
pub mod lock;
pub mod neo_files;
mod neo_lock;
/// The chat columns of a new card, outside the MemoryRow contract.
pub mod origin_stamp;
pub mod paths;
pub(crate) mod plugin_columns;
pub mod pool;
/// Private A1 recall counters and query digests; callers own ACL and render admission.
pub mod recall_stats;
pub(crate) mod root_id;
pub mod routes;
pub mod row;
pub mod schema_version;
#[cfg(all(test, unix))]
pub(crate) mod second_writer;
mod shared_policy;
/// Authenticated workspace/user physical pool routing.
pub mod shared_pool;
/// Node shared-copy columns outside the frozen MemoryRow contract.
pub mod shared_row;
pub mod sqlite;
pub mod state_file;
pub mod tombstone;
pub(crate) mod withdrawals;
pub use filter::RowFilter;
pub(crate) use lance::FiledRow;
pub use lance::{IdentityStatus, OpenMode, Store};
pub use schema_version::StoreSchemaVersion;

pub(crate) use lance::Closable;
pub use row::{RowPatch, Scored};

pub use pool::StorePool;
pub use routes::{StoreIdentityResolver, StoreRoute, StoreRoutes};

impl From<std::io::Error> for crate::contract::StoreError {
    fn from(error: std::io::Error) -> Self {
        Self::Io { kind: error.kind() }
    }
}
