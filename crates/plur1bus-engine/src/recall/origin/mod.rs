//! Chat origin of a memory card, relative to the chat that asks (RS2-1, shadow).
//!
//! Computes where a stored card comes from (`ChatKey` from a plugin `sessionKey`) and how that origin
//! relates to the requesting chat (`Relation`), following plugin 7.29.3 `lib/recall-context.js`
//! (`chatContextFromSessionKey`, `originRelation`) and the controller rulings R-RS2-a to R-RS2-s. Where
//! the plugin is milder than a ruling, the ruling wins.
//!
//! This is a library with no caller on a read, write or job path. It filters, weights and removes
//! nothing, so no result changes yet. It only restricts: the request ACL stays the one source of
//! visibility, and nothing here, not a session key, not an origin column, not a transport's text,
//! grants a right or proves an owner. It does not store origin for native rows (open question O3)
//! and does not call a model. Confidentiality levels live in `sensitivity` (RS2-2).

mod chat;
mod relation;
pub mod sensitivity;

pub use chat::{ChatKey, ChatKind, RequestChat};
pub use relation::{relation, OwnerDirect, Relation, RowOrigin};

#[cfg(test)]
#[expect(
    clippy::unwrap_used,
    reason = "vector tests stop when a recorded decision disagrees with the port"
)]
mod tests;
