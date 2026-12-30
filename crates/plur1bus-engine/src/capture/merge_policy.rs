//! When a memory goes without a question (Ü96).
//!
//! `merging.policy` is `exact` unless an operator says `semantic`. With `exact` a memory goes only for the
//! sake of another one that says all of it: the same text, up to the line ends, by the same person in the
//! same role, with the same source, evidence, validity and expiry, and at least as well protected. How near
//! two texts are never decides that. With `semantic` a near one stands for it as well, if it says the same
//! in the same words ([`merge_facts`]); who said it and for how long counts there too.
//!
//! Which chat a memory is from and how private it is are columns beside the row, so whoever holds them asks
//! about them: `known_text` at a capture, the nightly job for its proposals.

use super::{critical, merge_facts};
use crate::{
    contract::{EngineError, MemoryRow},
    text::{js::JsString, json::TolerantJsonValue as Json},
};
use serde_json::{Number, Value};
use std::borrow::Cow;

/// `merging.policy`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MergePolicy {
    /// Only the same text.
    Exact,
    /// Also the same words, and `merging.autoApply` counts.
    Semantic,
}

impl MergePolicy {
    /// Only the word itself opens the wider rule. Everything else is `exact`.
    pub(crate) fn of(config: &Value) -> Self {
        if config["merging"]["policy"] == "semantic" {
            Self::Semantic
        } else {
            Self::Exact
        }
    }

    /// Whether `kept` says everything `gone` does.
    pub(crate) fn stands_for(
        self,
        kept: &MemoryRow,
        gone: &MemoryRow,
    ) -> Result<bool, EngineError> {
        if !(self.same_person(kept, gone) && same_time(kept, gone) && keeps(kept, gone)) {
            return Ok(false);
        }
        match self {
            Self::Exact => Ok(same_text(&kept.text, &gone.text) && same_evidence(kept, gone)),
            Self::Semantic => merge_facts::duplicate(&kept.text, &gone.text),
        }
    }

    /// Whether the same person said both, in the same role. With `semantic` a card that does not say it
    /// counts as well, as one does whose chat nobody knows.
    fn same_person(self, kept: &MemoryRow, gone: &MemoryRow) -> bool {
        let mut both = said_by(kept).into_iter().zip(said_by(gone));
        both.all(|(stays, goes)| stays == goes || (self == Self::Semantic && stays.is_empty()))
    }
}

/// Who said it, in which role, and whose it is. A card without a proved person names its agent only as the
/// one that stored it.
fn said_by(row: &MemoryRow) -> [&str; 7] {
    let agent = match row.agent_id.as_str() {
        "" => &row.stored_by,
        _ => &row.agent_id,
    };
    [
        &row.source_message_role,
        &row.scope,
        &row.stored_by,
        agent,
        &row.owner_user_id,
        &row.workspace_id,
        &row.workspace_key,
    ]
    .map(String::as_str)
}

/// A text with every line end as one line feed.
pub(crate) fn line_feeds(text: &str) -> Cow<'_, str> {
    if text.contains('\r') {
        Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Cow::Borrowed(text)
    }
}

/// Whether two texts are the same up to their line ends.
pub(crate) fn same_text(one: &str, other: &str) -> bool {
    line_feeds(one) == line_feeds(other)
}

/// Whether both say the same about where the text is from and what it rests on.
pub(crate) fn same_evidence(one: &MemoryRow, other: &MemoryRow) -> bool {
    one.origin == other.origin
        && one.source_url == other.source_url
        && same_text(&one.evidence_quote, &other.evidence_quote)
}

/// Whether a memory may not be lost to an ordinary one.
pub(crate) fn protected(row: &MemoryRow) -> bool {
    row.memory_class == "core"
        || row.never_forget.as_f64() == Some(1.0)
        || row.importance.as_f64().is_some_and(|value| value >= 0.95)
}

/// Whether nothing of `gone` but its text is lost beside `kept`: how well it is protected and believed, and
/// what a person said about its critical type. A reminder and a dream are no memories and stand for none.
fn keeps(kept: &MemoryRow, gone: &MemoryRow) -> bool {
    let memory = |row: &MemoryRow| {
        matches!(row.memory_kind.as_str(), "" | "memory") && row.memory_class != "dream"
    };
    memory(kept)
        && memory(gone)
        && as_trusted(kept, gone)
        && (protected(kept) || !protected(gone))
        && keeps_type(kept, gone)
}

/// Whether both hold for the same time and last as long.
pub(crate) fn same_time(one: &MemoryRow, other: &MemoryRow) -> bool {
    let times = |row: &MemoryRow| {
        [&row.valid_from, &row.valid_until, &row.expires_at].map(|time| moment(time))
    };
    times(one) == times(other)
}

/// Zero, and what is no time, is "always".
fn moment(time: &Number) -> i64 {
    let whole = time.as_i64();
    whole
        .or_else(|| time.as_f64().map(|time| time as i64))
        .unwrap_or(0)
}

/// Whether `kept` is believed at least as much as `gone`.
fn as_trusted(kept: &MemoryRow, gone: &MemoryRow) -> bool {
    let rank = |row: &MemoryRow| match crate::recall::score::normalize_epistemic_status(
        &row.epistemic_status,
    ) {
        "invalidated" => 0,
        "disputed" => 1,
        "untrusted" => 2,
        "observed" => 3,
        _ => 4,
    };
    rank(kept) > 1 && rank(kept) >= rank(gone)
}

/// The critical type of a card, if it has one.
pub(crate) fn critical_type(row: &MemoryRow) -> Option<&str> {
    let critical = critical::TYPES.contains(&row.type_.as_str());
    critical.then_some(row.type_.as_str())
}

/// Whether the critical type of `gone` and a person's word about it stay.
fn keeps_type(kept: &MemoryRow, gone: &MemoryRow) -> bool {
    match (critical_type(kept), critical_type(gone)) {
        (_, None) => true,
        (Some(stays), Some(goes)) => stays == goes && (kept.confirmed || !gone.confirmed),
        (None, Some(_)) => false,
    }
}

/// Whether the critical types of two cards let one card say what both say.
pub(crate) fn one_type(one: &MemoryRow, other: &MemoryRow) -> bool {
    !matches!((critical_type(one), critical_type(other)), (Some(one), Some(other)) if one != other)
}

/// Whether two cards last equally long.
pub(crate) fn same_expiry(one: &MemoryRow, other: &MemoryRow) -> bool {
    moment(&one.expires_at) == moment(&other.expires_at)
}

/// Whether a model may make one card of two at all: both last equally long, none is protected, and they are
/// not of two critical types. What the new text has to hold, [`merge_facts::merged`] asks.
pub(crate) fn may_merge(one: &MemoryRow, other: &MemoryRow) -> bool {
    one_type(one, other) && same_expiry(one, other) && !protected(one) && !protected(other)
}

/// Give a merged card the critical type of its source, and a person's word about it.
pub(crate) fn keep_type(source: &MemoryRow, merged: &mut MemoryRow) {
    if critical_type(source).is_some() {
        merged.type_.clone_from(&source.type_);
        merged.confirmed = source.confirmed;
    }
}

/// What stands in a trace for the reason of a model. Its own words can repeat a card, and nobody has checked them.
pub(crate) const BY_MODEL: &str = "model";

/// A decision of a model without its own words: the fields that are `checked`, and [`BY_MODEL`] where it gives a reason.
pub(crate) fn without_words(mut decision: Json, checked: &[&str]) -> Json {
    if let Json::Object(fields) = &mut decision {
        let named = |field: &JsString, name: &str| *field == JsString::from(name);
        fields.retain(|(field, _)| {
            named(field, "reason") || checked.iter().any(|name| named(field, name))
        });
        for (field, value) in fields {
            if named(field, "reason") {
                *value = Json::String(JsString::from(BY_MODEL));
            }
        }
    }
    decision
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::json::{parse_json, write_json};
    use serde_json::json;

    #[test]
    fn only_the_word_itself_opens_the_wider_rule() {
        assert_eq!(MergePolicy::of(&json!({})), MergePolicy::Exact);
        let automatic = json!({"merging": {"autoApply": true}});
        assert_eq!(MergePolicy::of(&automatic), MergePolicy::Exact);
        for (policy, wide) in [
            (json!("semantic"), true),
            (json!("exact"), false),
            (json!("Semantic"), false),
            (json!(["semantic"]), false),
            (json!(true), false),
        ] {
            let of = MergePolicy::of(&json!({"merging": {"policy": policy}}));
            assert_eq!(of == MergePolicy::Semantic, wide, "{policy}");
        }
    }

    #[test]
    fn a_decision_loses_every_word_that_nobody_checks() {
        let said = r#"{"merge":true,"note":"Anna","reason":"Anna said so","mergedText":"One","confidence":"Anna"}"#;
        let left = without_words(parse_json(said).unwrap(), &["merge", "mergedText"]);
        let expected = r#"{"merge":true,"reason":"model","mergedText":"One"}"#;
        assert_eq!(write_json(&left), expected);
        let silent = r#"{"resolution":"uncertain"}"#;
        let left = without_words(parse_json(silent).unwrap(), &["resolution"]);
        assert_eq!(write_json(&left), silent);
    }
}
