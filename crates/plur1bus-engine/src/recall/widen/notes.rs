//! What an addition could not do, in fixed words: which one, and why. No card, no text and no chat.
//!
//! A note is in the timing of the answer it belongs to (`phases.additions`). The process also writes it to its log,
//! where a repeated one is counted instead of written again.

use serde_json::{json, Value};

/// A switch that adds cards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Addition {
    Neighbors,
    ScopeArm,
    German,
    Width,
}

impl Addition {
    /// Its phase in the timing.
    pub(crate) const fn phase(self) -> &'static str {
        match self {
            Self::Neighbors => "neighbor_expansion",
            Self::ScopeArm => "scope_arm",
            Self::German => "german_variants",
            Self::Width => "adaptive_width",
        }
    }
}

/// Why it brought less than it could have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cause {
    /// Its time was over.
    TimeLimit,
    /// A read was cut off and thrown away.
    CutOff,
    /// A store or a check could not answer.
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Note {
    pub(crate) addition: Addition,
    pub(crate) cause: Cause,
}

impl Note {
    /// The note as the timing of an answer shows it.
    pub(crate) fn value(self) -> Value {
        let cause = match self.cause {
            Cause::TimeLimit => "time-limit",
            Cause::CutOff => "cut-off",
            Cause::Failed => "failed",
        };
        json!({"phase":self.addition.phase(),"cause":cause})
    }

    /// The word for the process log, one for each pair.
    pub(crate) const fn reason(self) -> &'static str {
        match (self.addition, self.cause) {
            (Addition::Neighbors, Cause::TimeLimit) => "neighbor-expansion-time-limit",
            (Addition::Neighbors, Cause::CutOff) => "neighbor-expansion-cut-off",
            (Addition::Neighbors, Cause::Failed) => "neighbor-expansion-failed",
            (Addition::ScopeArm, Cause::TimeLimit) => "scope-arm-time-limit",
            (Addition::ScopeArm, Cause::CutOff) => "scope-arm-cut-off",
            (Addition::ScopeArm, Cause::Failed) => "scope-arm-failed",
            (Addition::German, Cause::TimeLimit) => "german-variants-time-limit",
            (Addition::German, Cause::CutOff) => "german-variants-cut-off",
            (Addition::German, Cause::Failed) => "german-variants-failed",
            (Addition::Width, Cause::TimeLimit) => "adaptive-width-time-limit",
            (Addition::Width, Cause::CutOff) => "adaptive-width-cut-off",
            (Addition::Width, Cause::Failed) => "adaptive-width-failed",
        }
    }
}
