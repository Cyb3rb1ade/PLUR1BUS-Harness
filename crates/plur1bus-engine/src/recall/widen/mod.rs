//! Switches that let recall find more fitting cards than its own search (D142-2). All of them are off until the owner
//! turns one on; with all of them off an answer is the same, byte for byte, as without this module.
//!
//! What is added passes the same checks as a hit, in the same order and before anything ranks or cuts it: alive, allowed
//! by the ACL, not forgotten, kept by the origin check ([`admission`]). One thing is stricter: a card of another chat is
//! added only where the origin check would release it in `active`, also while it is in `shadow`
//! ([`super::origin::OriginFilter::for_added`]). In `shadow` the search itself still serves such a card; a switch does
//! not make one more of it.
//!
//! An addition has a time limit of its own. When it is reached, or the addition fails, the addition is left out and the
//! rest of the recall stays (Ü69). Both are reported ([`notes`]).

use serde_json::Value;
use std::time::Duration;
use width::Width;

pub(crate) mod admission;
pub(crate) mod german;
pub(crate) mod neighbors;
pub(crate) mod notes;
pub(crate) mod period;
pub(crate) mod places;
pub(crate) mod width;

/// `recall.neighborExpansion`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Neighbors {
    /// Messages on each side of a hit.
    pub(crate) window: usize,
    /// How many of the first hits get neighbours.
    pub(crate) max_hits: usize,
    /// Most neighbours of one table.
    pub(crate) max_added: usize,
    pub(crate) limit: Duration,
}

/// `recall.scopeArm`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ScopeArm {
    /// Most chats that are searched.
    pub(crate) max_chats: usize,
    /// Most cards the arm adds to the candidates.
    pub(crate) max_added: usize,
    pub(crate) limit: Duration,
}

/// The switches of one recall. What is off is absent.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Widen {
    pub(crate) neighbors: Option<Neighbors>,
    pub(crate) scope_arm: Option<ScopeArm>,
    /// `recall.lexicalArm.germanVariants`.
    pub(crate) german: bool,
    /// `recall.temporalSoftBoost`, 0 for off.
    pub(crate) soft_boost: f64,
    /// `recall.adaptiveWidth`, where its mode is `shadow` or `on`.
    pub(crate) width: Option<Width>,
}

/// The most `recall.temporalSoftBoost` may add.
const MAX_SOFT_BOOST: f64 = 0.08;

impl Widen {
    /// Read the `recall` block. The configuration schema refuses a value outside of its range; one that arrives anyway
    /// is brought into it, and a switch that is not exactly `true` is off.
    pub(crate) fn from_config(recall: &Value) -> Self {
        let on = |block: &Value| block["enabled"] == true;
        let (near, scope) = (&recall["neighborExpansion"], &recall["scopeArm"]);
        let width = &recall["adaptiveWidth"];
        Self {
            neighbors: on(near).then(|| Neighbors {
                window: whole(&near["window"], 1, 1, 2),
                max_hits: whole(&near["maxAnchorRecords"], 8, 1, 20),
                max_added: whole(&near["maxAddedRecords"], 12, 1, 30),
                limit: milliseconds(&near["timeoutMs"], 400),
            }),
            scope_arm: on(scope).then(|| ScopeArm {
                max_chats: whole(&scope["maxScopes"], 2, 1, 4),
                max_added: whole(&scope["maxCandidates"], 15, 1, 40),
                limit: milliseconds(&scope["timeoutMs"], 300),
            }),
            german: recall["lexicalArm"]["germanVariants"] == true,
            soft_boost: recall["temporalSoftBoost"]
                .as_f64()
                .filter(|boost| boost.is_finite())
                .unwrap_or(0.)
                .clamp(0., MAX_SOFT_BOOST),
            width: ["shadow", "on"]
                .iter()
                .find(|mode| width["mode"] == **mode)
                .map(|mode| Width {
                    on: *mode == "on",
                    min_anchor: width["minAnchorScore"]
                        .as_f64()
                        .filter(|score| score.is_finite())
                        .unwrap_or(0.5)
                        .clamp(0., 0.99),
                    most: whole(&width["maxExpandedMemories"], 50, 1, 100),
                    chars: whole(&width["maxExpandedChars"], 32_000, 4_000, 100_000),
                }),
        }
    }
}

fn whole(value: &Value, default: usize, least: usize, most: usize) -> usize {
    super::namespace_budget::normalize_bounded_recall_integer(
        value.as_f64().unwrap_or(default as f64),
        default as f64,
        least as f64,
        most as f64,
    ) as usize
}

fn milliseconds(value: &Value, default: usize) -> Duration {
    Duration::from_millis(whole(value, default, 50, 3_000) as u64)
}

/// A score brought `share` of its distance closer to nothing: `0.95` of a positive one. A negative score (cosine, some
/// rerankers) goes away from zero, because a smaller part of it would be a better one.
pub(crate) fn below(score: f64, share: f64) -> f64 {
    if score < 0. {
        score * (2. - share)
    } else {
        score * share
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn nothing_is_on_unless_somebody_turns_it_on() {
        for recall in [
            json!({}),
            json!(null),
            json!({"neighborExpansion":{},"scopeArm":{"maxScopes":2},"lexicalArm":{},"temporalSoftBoost":0}),
            json!({"neighborExpansion":{"enabled":"true"},"scopeArm":{"enabled":1},"lexicalArm":{"germanVariants":"on"},
                "adaptiveWidth":{"mode":true}}),
            json!({"adaptiveWidth":{"mode":"off","minAnchorScore":0.1}}),
        ] {
            assert_eq!(Widen::from_config(&recall), Widen::default(), "{recall}");
        }
    }

    #[test]
    fn defaults_and_limits() {
        let on = Widen::from_config(
            &json!({"neighborExpansion":{"enabled":true},"scopeArm":{"enabled":true},
            "lexicalArm":{"germanVariants":true},"temporalSoftBoost":0.05}),
        );
        let near = Neighbors {
            window: 1,
            max_hits: 8,
            max_added: 12,
            limit: Duration::from_millis(400),
        };
        let scope = ScopeArm {
            max_chats: 2,
            max_added: 15,
            limit: Duration::from_millis(300),
        };
        assert_eq!((on.neighbors, on.scope_arm), (Some(near), Some(scope)));
        assert_eq!((on.german, on.soft_boost), (true, 0.05));
        let width = |mode| Widen::from_config(&json!({"adaptiveWidth":{"mode":mode}})).width;
        let expected = Width {
            on: true,
            min_anchor: 0.5,
            most: 50,
            chars: 32_000,
        };
        assert_eq!(width("on"), Some(expected));
        assert_eq!(
            width("shadow"),
            Some(Width {
                on: false,
                ..expected
            })
        );
        let far = Widen::from_config(
            &json!({"neighborExpansion":{"enabled":true,"window":9,"maxAnchorRecords":0,
            "maxAddedRecords":99,"timeoutMs":1},"scopeArm":{"enabled":true,"maxScopes":9,"maxCandidates":999,
            "timeoutMs":60000},"temporalSoftBoost":1}),
        );
        let near = Neighbors {
            window: 2,
            max_hits: 1,
            max_added: 30,
            limit: Duration::from_millis(50),
        };
        let scope = ScopeArm {
            max_chats: 4,
            max_added: 40,
            limit: Duration::from_secs(3),
        };
        assert_eq!((far.neighbors, far.scope_arm), (Some(near), Some(scope)));
        assert_eq!(far.soft_boost, MAX_SOFT_BOOST);
    }

    #[test]
    fn a_step_down_is_a_step_down_on_every_scale() {
        assert!(below(0.8, 0.95) < 0.8);
        assert!(below(-0.8, 0.95) < -0.8);
        assert_eq!(below(0., 0.95), 0.);
    }
}
