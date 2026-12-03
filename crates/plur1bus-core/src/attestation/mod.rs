//! `packages/core/src/attestation/` (P4-K K2, plan P4-21): OS-backed attestation (issue #192, option C). One human
//! confirmation by the operating system lifts ONE approval from the unattested local level (T1) to T2. The core asks, the
//! core reads the answer; a confirmation is valid for exactly the approval it was asked for (nonce and action hash bound),
//! once, for at most 60 s. The helper itself is `crates/plur1bus-attest`; this module is the core's side of the protocol.
//!
//! The Unix bridge binds the installed helper, clock, nonce source and native audit port.
pub mod helper;
#[cfg(unix)]
pub(crate) mod port;
#[cfg(unix)]
mod process;
pub mod service;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod vectors;

pub use helper::{
    helper_from_env, helper_pinned, run_helper, FileProbe, FileStat, HelperHost, HelperOutcome,
    HelperPin, HelperSpec,
};
pub use service::{
    AttestAudit, AttestFailure, AttestInput, AttestProbe, AttestResult, AttestationService,
    MAX_ATTEST_TTL_MS,
};
