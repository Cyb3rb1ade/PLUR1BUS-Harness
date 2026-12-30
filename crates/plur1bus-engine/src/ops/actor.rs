//! Who the logs name for a change.
//!
//! A person is named for what was asked for in a chat. What comes over the command line, from a client of the
//! Core or from a schedule is the operator's, the word the audit chain and the switch of a workspace already
//! have for it. The principal such a request came with stands beside it as `sessionPrincipal`, as in plugin
//! 7.29.5. This is the name in a log alone: nobody may do more or less for it.
use crate::context::RequestContext;
use serde_json::{json, Value};

const OPERATOR: &str = "operator";

/// Every client of the Core asks over this channel. What was said in a chat carries that of the chat.
const CLIENTS: &str = "cli";

pub(super) fn is_operator(ctx: &RequestContext) -> bool {
    ctx.channel() == CLIENTS || ctx.background() || ctx.origin_wire() != "user"
}

/// The `actorType` that goes with [`sign`].
pub(super) fn kind(ctx: &RequestContext) -> &'static str {
    if is_operator(ctx) {
        OPERATOR
    } else {
        "human"
    }
}

/// `entry` with the name of whoever decided.
pub(super) fn sign(mut entry: Value, ctx: &RequestContext) -> Value {
    let principal = if ctx.owner_user_id.is_empty() {
        format!("principal:{}", ctx.agent_id.as_str())
    } else {
        ctx.owner_user_id.clone()
    };
    if is_operator(ctx) {
        entry["actor"] = json!(OPERATOR);
        entry["sessionPrincipal"] = json!(principal);
    } else {
        entry["actor"] = json!(principal);
    }
    entry
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "synthetic callers")]
mod tests {
    use super::*;
    use crate::{
        context::{harness_user_principal, RouteVocabulary},
        contract::testing::FakeHost,
    };

    #[test]
    fn a_person_is_named_for_what_was_said_in_a_chat_only() {
        let root = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let config = serde_json::from_value(json!({})).unwrap();
        let host = FakeHost::new(root.path().join("state"), config);
        let person = harness_user_principal("somebody");
        // The Core registers it at its start.
        let vocabulary = RouteVocabulary::seeded();
        vocabulary.register(CLIENTS).unwrap();
        for (channel, origin, background, by_person) in [
            ("telegram", "user", false, true),
            ("cli", "user", false, false),
            ("telegram", "cron", true, false),
            ("telegram", "user", true, false),
            ("telegram", "system", false, false),
        ] {
            let principal = json!({"agentId":"agent","workspace":"workspace:v1:fixture","user":person,
                "channel":channel,"accountId":"fixture","chat":{"id":"fixture","kind":"direct"},
                "trust":"proved"});
            let ctx = RequestContext::build_with(
                &serde_json::from_value(principal).unwrap(),
                &serde_json::from_value(json!({"origin":origin,"background":background})).unwrap(),
                &host,
                &vocabulary,
            )
            .unwrap();
            let wanted = if by_person {
                json!({"op":"one","actor":person})
            } else {
                json!({"op":"one","actor":"operator","sessionPrincipal":person})
            };
            let case = format!("{channel} {origin} {background}");
            assert_eq!(sign(json!({"op":"one"}), &ctx), wanted, "{case}");
            assert_eq!(kind(&ctx) == "human", by_person, "{case}");
        }
    }
}
