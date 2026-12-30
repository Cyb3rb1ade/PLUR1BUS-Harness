//! Chat origin of a memory card, relative to the chat that asks (RS2-1), and the one check of the read
//! paths that uses it (RS2-3, [`OriginFilter`]).
//!
//! Computes where a stored card comes from (`ChatKey` from a plugin `sessionKey`) and how that origin
//! relates to the requesting chat (`Relation`), following plugin 7.29.3 `lib/recall-context.js`
//! (`originRelation`), plugin 7.29.7 `lib/chat-route.js` (`sessionChatRoute`) and the controller rulings
//! R-RS2-a to R-RS2-s. Where the plugin is milder than a ruling, the ruling wins.
//!
//! Capture and reminders ask it one thing, what a new card stores about its own chat ([`CardOrigin`],
//! RS2-7a); a table without the plugin columns gets none of them. Everything else only restricts: the
//! request ACL stays the one source of visibility, and nothing here, not a session key, not an origin
//! column, not a transport's text, grants a right or proves an owner. No model is called.
//! Confidentiality levels live in `sensitivity` (RS2-2).

pub(crate) mod accounts;
mod channels;
mod chat;
mod filter;
pub(crate) mod forecast;
mod owner;
mod parts;
mod relation;
pub mod sensitivity;
mod session_key;
mod stamp;

pub use chat::{ChatKey, ChatKind, RequestChat};
#[cfg(test)]
pub(crate) use filter::reports;
pub use filter::OriginFilter;
pub(crate) use filter::{
    is_foreign, places, recall_is_active, Batch, Ranked, Refused, RequestTables, Surface,
};
pub use forecast::forecast;
pub use owner::OwnerDirect;
pub(crate) use relation::elsewhere;
pub use relation::{relation, Relation, RowOrigin};
pub use stamp::CardOrigin;

#[cfg(test)]
#[expect(
    clippy::unwrap_used,
    reason = "vector tests stop when a recorded decision disagrees with the port"
)]
mod tests;

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "a broken fixture stops the test")]
mod stamp_tests;

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "a key of the wrong form stops the test")]
mod channel_tests;

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "a broken fixture stops the test")]
mod session_key_tests;

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "a broken fixture stops the test")]
mod owner_tests;
