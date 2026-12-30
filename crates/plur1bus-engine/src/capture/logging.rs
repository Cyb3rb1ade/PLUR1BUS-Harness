//! Content-free capture diagnostics; exception text never enters the record.
//!
//! Controller CA-R2 permits this logging-only departure from the Node pin at
//! `capture-turn.js:622` and `runtime-scheduler.js:575`; results remain unchanged.

use serde::Serialize;
use std::{
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use crate::contract::{EngineError, HostError};

/// The bounded capture stage that emitted a diagnostic.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CaptureLogStage {
    /// The batch failed; the pipeline can try individual embeddings.
    BatchEmbedding,
    /// A worker rejected after the scheduler had reported its timeout.
    LateCaptureSettlement,
    /// A replay state file could not be read or atomically written.
    ReplayState,
    /// Persistent post-turn work could not be read, queued or drained.
    PostTurnQueue,
    /// A capture worker failed before its timeout.
    CaptureWorker,
    /// Neo failed before durable capture continued, as at the pinned boundary.
    NeoCapture,
    /// A capture pipeline item failed independently of other items.
    CapturePipeline,
}

/// Error families selected by typed variants, never provider-supplied names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CaptureErrorClass {
    /// Caller cancellation or deadline expiry.
    Cancelled,
    /// Persistence failure.
    Store,
    /// Embedding provider failure.
    Embedding,
    /// Host callback failure.
    Host,
    /// Memory-operation failure.
    MemoryOperation,
    /// A required capability is unavailable.
    Unavailable,
    /// Caller input failed validation.
    InvalidInput,
}

/// Fixed diagnostic codes; error messages and recovery identifiers are excluded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CaptureErrorCode {
    /// The operation was cancelled.
    Cancelled,
    /// A persistent-store operation failed.
    StoreFailure,
    /// Embedding failed.
    EmbeddingFailure,
    /// Host policy denied the operation.
    Denied,
    /// The host returned an invalid response.
    InvalidResponse,
    /// A host callback failed.
    HostFailure,
    /// A memory operation failed.
    MemoryOperationFailure,
    /// A required capability is absent.
    Unavailable,
    /// Caller input failed validation.
    InvalidInput,
}

impl CaptureLogStage {
    /// The serialized name, as a fixed category.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::BatchEmbedding => "batch-embedding",
            Self::LateCaptureSettlement => "late-capture-settlement",
            Self::ReplayState => "replay-state",
            Self::PostTurnQueue => "post-turn-queue",
            Self::CaptureWorker => "capture-worker",
            Self::NeoCapture => "neo-capture",
            Self::CapturePipeline => "capture-pipeline",
        }
    }
}

impl CaptureErrorCode {
    /// The serialized name, as a fixed category.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Cancelled => "cancelled",
            Self::StoreFailure => "store-failure",
            Self::EmbeddingFailure => "embedding-failure",
            Self::Denied => "denied",
            Self::InvalidResponse => "invalid-response",
            Self::HostFailure => "host-failure",
            Self::MemoryOperationFailure => "memory-operation-failure",
            Self::Unavailable => "unavailable",
            Self::InvalidInput => "invalid-input",
        }
    }
}

/// The complete allowed capture-log payload: no field can carry a free-text body.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SafeCaptureLog {
    /// The emitting capture stage.
    pub stage: CaptureLogStage,
    /// Typed error family.
    pub class: CaptureErrorClass,
    /// A fixed code selected from the typed error variant.
    pub code: CaptureErrorCode,
    /// Number of affected operations or items.
    pub count: u64,
}

impl SafeCaptureLog {
    /// Classify a failure without reading or formatting caller-controlled fields.
    #[must_use]
    pub fn from_error(stage: CaptureLogStage, error: &EngineError, count: u64) -> Self {
        let (class, code) = match error {
            EngineError::Cancelled(_) => {
                (CaptureErrorClass::Cancelled, CaptureErrorCode::Cancelled)
            }
            EngineError::Store(_) => (CaptureErrorClass::Store, CaptureErrorCode::StoreFailure),
            EngineError::Embedding(_) => (
                CaptureErrorClass::Embedding,
                CaptureErrorCode::EmbeddingFailure,
            ),
            EngineError::Host(HostError::Denied) => {
                (CaptureErrorClass::Host, CaptureErrorCode::Denied)
            }
            EngineError::Host(HostError::InvalidResponse) => {
                (CaptureErrorClass::Host, CaptureErrorCode::InvalidResponse)
            }
            EngineError::Host(_) => (CaptureErrorClass::Host, CaptureErrorCode::HostFailure),
            EngineError::MemoryOp(_) => (
                CaptureErrorClass::MemoryOperation,
                CaptureErrorCode::MemoryOperationFailure,
            ),
            EngineError::NotAvailable { .. } => (
                CaptureErrorClass::Unavailable,
                CaptureErrorCode::Unavailable,
            ),
            EngineError::Invalid { .. } => (
                CaptureErrorClass::InvalidInput,
                CaptureErrorCode::InvalidInput,
            ),
        };
        Self {
            stage,
            class,
            code,
            count,
        }
    }
}

/// How long what holds work up is told only once.
const TOLD: Duration = Duration::from_secs(60 * 60);

/// What holds work up is a state. It is told when it begins and then once an hour, not with every
/// attempt that runs into it.
#[derive(Default)]
pub(super) struct HeldUp {
    told: Mutex<Vec<(CaptureLogStage, CaptureErrorCode, Instant)>>,
    /// Test support: how often somebody ran into it, and how often that was told.
    #[cfg(test)]
    counts: Mutex<(usize, usize)>,
}
impl HeldUp {
    /// Whether this failure is to be told now.
    pub(super) fn tells(&self, stage: CaptureLogStage, error: &EngineError) -> bool {
        if !super::failure::held_up(error) {
            return true;
        }
        let code = SafeCaptureLog::from_error(stage, error, 1).code;
        let now = Instant::now();
        let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
        told.retain(|(_, _, at)| now.saturating_duration_since(*at) < TOLD);
        let new = !told
            .iter()
            .any(|(of, what, _)| (*of, *what) == (stage, code));
        if new {
            told.push((stage, code, now));
        }
        #[cfg(test)]
        {
            let mut counts = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
            counts.0 += 1;
            counts.1 += usize::from(new);
        }
        new
    }
    /// Nothing is held up any more: the next time is a new state.
    pub(super) fn over(&self) {
        self.told
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }
    #[cfg(test)]
    pub(super) fn counts(&self) -> (usize, usize) {
        *self.counts.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// An engine-local sink for typed capture records, also injectable in failure-path tests.
pub trait CaptureLogSink: Send + Sync {
    /// Deliver exactly the typed record; implementations receive no exception text.
    fn record(&self, entry: SafeCaptureLog);
}

/// Production sink: the engine's content-free process diagnostics.
#[derive(Default)]
pub struct StandardCaptureLog;

impl CaptureLogSink for StandardCaptureLog {
    fn record(&self, entry: SafeCaptureLog) {
        // Only closed enum names leave (controller CA-R2). The event has no field for the
        // class, which the code determines, nor for the count; repeats are counted there.
        crate::rpc::diagnostics::capture_failed(entry.stage.as_str(), entry.code.as_str());
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a broken fixture stops the test")]
    use super::*;

    #[test]
    fn the_fixed_names_are_the_serialized_ones() {
        use CaptureErrorCode as C;
        use CaptureLogStage as S;
        for stage in [
            S::BatchEmbedding,
            S::LateCaptureSettlement,
            S::ReplayState,
            S::PostTurnQueue,
            S::CaptureWorker,
            S::NeoCapture,
            S::CapturePipeline,
        ] {
            assert_eq!(serde_json::to_value(stage).unwrap(), stage.as_str());
        }
        for code in [
            C::Cancelled,
            C::StoreFailure,
            C::EmbeddingFailure,
            C::Denied,
            C::InvalidResponse,
            C::HostFailure,
            C::MemoryOperationFailure,
            C::Unavailable,
            C::InvalidInput,
        ] {
            assert_eq!(serde_json::to_value(code).unwrap(), code.as_str());
        }
    }
}
