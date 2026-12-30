//! Reembedding migration components; the F7 coordinator owns maintenance authority.
pub(crate) mod activation;
pub mod backend;
pub mod confirmation;
pub mod coordinator;
pub mod coordinator_ports;
pub mod planner;
pub mod projection;
pub mod runtime;
pub mod state;
mod state_json;
/// The library's migration ID grammar, for audit envelopes outside the coordinator (RE-D166).
pub(crate) use state_json::id_valid;
pub mod validation;

/// Why a migration does not go on, in words for the operator. They reach the wire beside the pin's own
/// texts (`rpc/methods.rs`). None of them is final: what is copied stays, and the next call continues.
pub(crate) mod notice {
    /// Found by the plan, before anything is embedded.
    pub(crate) const DUPLICATE_IDS: &str =
        "several memories have the same id, and a copy would lose all but one of them; repair them first";
    /// The plan is refused: the other namespaces would be out of recall after the switch.
    pub(crate) const OTHER_NAMESPACES: &str =
        "recall reads more than one namespace, and re-embedding moves only the one that is written to";
    pub(crate) const DISK: &str = "insufficient disk space for reembedding target generation";
    /// The Core's driver tries a batch again when it reads `temporarily unavailable`.
    pub(crate) const PROVIDER: &str =
        "the embedding provider is temporarily unavailable; the copied memories are kept";
    pub(crate) const STORAGE: &str =
        "a file of the store could not be read or written; the copied memories are kept";
    pub(crate) const COPY_DIFFERS: &str =
        "the copy differs from its source; run the migration again to repair it";
    pub(crate) const SWITCH_AGAIN: &str = "the last changes are not carried over yet; switch again";
}

// Private host mechanics. The process coordinator reuses the selection and reverse-plan projections.
#[allow(
    dead_code,
    reason = "the direct config mutation and recovery require a privileged host implementation"
)]
mod switch;

#[allow(
    dead_code,
    reason = "post-activation probe is private until RX8 host composition"
)]
mod runtime_probe;
