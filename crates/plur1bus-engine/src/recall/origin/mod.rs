//! Chat origin of a memory card, relative to the chat that asks (RS2-1), and the one check of the read
//! paths that uses it (RS2-3, [`OriginFilter`]).
//!
//! Computes where a stored card comes from (`ChatKey` from a plugin `sessionKey`) and how that origin
//! relates to the requesting chat (`Relation`), following plugin 7.29.3 `lib/recall-context.js`
//! (`chatContextFromSessionKey`, `originRelation`) and the controller rulings R-RS2-a to R-RS2-s. Where
//! the plugin is milder than a ruling, the ruling wins.
//!
//! No write or job path calls it. It only restricts: the request ACL stays the one source of
//! visibility, and nothing here, not a session key, not an origin column, not a transport's text,
//! grants a right or proves an owner. It does not store origin for native rows (open question O3)
//! and does not call a model. Confidentiality levels live in `sensitivity` (RS2-2).

mod chat;
mod filter;
mod relation;
pub mod sensitivity;

pub use chat::{ChatKey, ChatKind, RequestChat};
#[cfg(test)]
pub(crate) use filter::reports;
pub use filter::OriginFilter;
pub(crate) use filter::{places, Batch, Ranked, Refused, RequestTables, Surface};
pub use relation::{relation, OwnerDirect, Relation, RowOrigin};

#[cfg(test)]
#[expect(
    clippy::unwrap_used,
    reason = "vector tests stop when a recorded decision disagrees with the port"
)]
mod tests;
