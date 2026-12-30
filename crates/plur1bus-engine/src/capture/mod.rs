//! Capture admission, scheduling and durable replay protection (RE-05).
//!
//! Provider and store work is composed through the capture worker; public engine
//! contracts remain owned by `contract`, and recall counters remain owned by recall.

/// Non-blocking receipt and capture-pipeline composition.
pub mod accept;
/// What capture keeps beside the tables of a base: turns waiting for their write, the turns written, and,
/// followed by a digest, the locks of both.
pub(crate) const ADMISSIONS: &str = "_capture-admissions";
pub(crate) const TURNS: &str = "_capture-turns";
pub(crate) const LEASES: &str = ".capture-leases-";

mod admission;
pub(crate) use admission::{admission_fault, retained_work};
/// Batch-embedding failure boundary with content-free diagnostics.
pub mod batch;
mod cancel_link;
/// RS1c: the capture's Neo embedding drain after the answer, and the readers' wait for it.
pub(crate) mod drain_lane;
/// New-write trust decisions and legacy injected-context filters.
pub mod epistemic;
/// Restore-safe epistemic upgrade markers and legacy-window boundaries.
pub mod epistemic_cutoff;
/// Transient versus terminal failures of retained capture work (RE-D155, RE-D156).
pub mod failure;
#[cfg(test)]
pub(crate) mod isolation_probe;
/// Reuse of Node-compatible Neo journal records; capture replay uses its own WAL.
pub mod journal;
/// Content-free capture diagnostics (controller CA-R2, 2026-11-01).
pub mod logging;
/// Durable light-dream/episode post-turn work.
pub mod post_turn;
/// Per-agent admission, priorities, pressure and worker settlement.
pub mod queue;
/// Per-agent turn keys, completed turns and pending row plans.
pub mod replay_guard;
mod replayed;
/// Node-order result projection without changes to generated contract types.
pub mod result;
/// Retained work by key and the one recovery attempt in flight per key (RE-D162).
pub(crate) mod retained;
mod unsynced;
/// Fail-closed, acknowledged capture WAL for productive row writers.
pub mod wal;

/// Shared row categorization.
pub mod categorize;
/// Deterministic memory dynamics.
pub mod dynamics;
/// Fact-quality rules shared with import.
pub mod fact_quality;
/// Native schema defaults.
pub mod row_defaults;

/// Pure chunk-decider request/response projection.
pub mod chunk_decider;
/// Node-compatible sentence plans and capture expansion.
pub mod chunking;
/// Native Lance distance duplicate rule.
pub mod dedupe;
pub(crate) mod known_text;
/// Exact persisted capture-row projection.
pub mod row_builder;

/// Acceptance-to-Lance capture worker with acknowledged replay boundaries.
pub mod pipeline;
/// Capture adapter for the canonical workspace policy.
pub mod shared_scope;

mod output_unicode;

/// Ordered lexical blend and transition rules.
pub mod emotion_blends;
#[cfg(test)]
mod emotion_deadline_tests;
/// Stateful per-owner emotion tier routing.
pub mod emotion_engine;
mod emotion_json;
/// Ordered legacy emotion columns and compact Lance string projection.
pub mod emotion_legacy;
/// Validated lexical/LLM emotional score with Node-order persistence.
pub mod emotion_score;
/// Curated English/German lexical emotional classification.
pub mod tier1;
/// Deterministic keyword-density second tier; no model is loaded.
pub mod tier2;
/// Caller-owned emotion LLM route and exact messages.
pub mod tier3;

/// Per-owner mood state, decay, restart projection and display.
pub mod emotion_state;
/// Host-bound mood persistence with exact ownership and atomic state replacement.
pub mod emotion_store;
/// Host-only joint importance/emotion encoding and deterministic refinement patches.
pub mod encoding;
/// What a message asks for: a reminder to set, one to ask about, or none.
pub mod reminder_request;
#[cfg(test)]
mod reminder_request_tests;
/// Caller-bound reminder capture into the actual agent Lance store.
pub mod reminder_store;
mod reminder_time;
mod reminder_words;
/// Injected reminders, taken out of a message before it is read.
pub mod reminders;
/// Canonical diarization segments and contextual speaker-name proposals.
pub mod speaker;
/// Authenticated contextual speaker proposals over the existing SQLite mapping table.
pub mod speaker_store;

/// Shared continuity taste gate for capture/recall composition.
pub mod continuity;

/// Ordered lexical guards for explicit duplicate and merge decisions.
pub mod merge_safety;

/// Production classification and reminder effects for the actual capture worker.
pub mod classify;
/// Authenticated per-agent temperament and caller-owned mood pool.
pub mod emotion_pool;

/// Critical type classification and source eligibility, without push delivery.
pub mod critical;

/// Deferred reply-outcome reinforcement with per-agent FIFO lanes.
pub mod deferred_dynamics;

/// Ordered model checks for authorized meaning overlays and factual memory texts.
pub mod contradiction;

/// Bounded, immutable plans for ordinary retroactive memory weakening.
pub mod interference;

/// Non-authoritative conflict proposal shapes, selectors and confirmation shape checks.
pub mod conflict_resolution;

/// Pure normal-store durable merge identity, lineage and epistemic provenance.
pub mod durable_merge;

/// Bounded host-route merge decision and exact pinned JSON parsing.
pub mod merge_decision;

/// Canonical private normal-store assessment and prepared merge rows.
pub mod normal_store;

/// Normal-store duplicate and merge selection over authorized nearest rows.
pub mod normal_candidates;

/// Pure bounded knowledge-pending reference transitions; publication and source authority are separate.
pub mod knowledge_pending;
