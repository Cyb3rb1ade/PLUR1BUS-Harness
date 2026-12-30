//! What the logs say about who changed a card. The rights of a caller do not depend on it.
use super::*;

/// Over the command line and by the clients of the Core it is the operator, in a chat the person.
#[test]
fn the_operator_is_named_for_what_was_not_asked_for_in_a_chat() {
    // As the Core does at its start: without it a `cli` caller proves nobody.
    crate::context::RouteVocabulary::shared()
        .register("cli")
        .unwrap();
    let person = harness_user_principal("synthetic-owner");
    for (channel, name, kind, word) in [
        ("cli", "operator", "operator", "Operator"),
        ("telegram", person.as_str(), "human", "User"),
    ] {
        let f = Fixture::new(json!({}));
        f.private()
            .upsert(&[f.card(LIVE, "agent", "The gate is red")])
            .unwrap();
        let mut request = with(
            f.user("agent"),
            json!({"id":LIVE,"newText":"The gate is blue"}),
        );
        request["p"]["channel"] = json!(channel);
        let corrected = f.call("engine.memory.correct", &request).unwrap();
        let corrected = corrected["id"].as_str().unwrap().to_owned();
        let card = f.reopen().get(&corrected).unwrap().unwrap();
        let wanted = format!("{word} corrected \"The gate is red\" to \"The gate is blue\"");
        assert_eq!(card.update_evidence, wanted, "{channel}");
        assert_eq!(card.update_source, "user_correction");
        request["id"] = json!(corrected);
        f.call("engine.memory.forget", &request).unwrap();

        let lines = |path: &std::path::Path| {
            let text = std::fs::read_to_string(path).unwrap();
            let lines = text.lines().map(|line| serde_json::from_str(line).unwrap());
            lines.collect::<Vec<Value>>()
        };
        let audit = lines(&f.workspace.join(".adaptive-learning/destructive-ops.jsonl"));
        let events = audit.iter().map(|line| line["event"].clone());
        let events = events.collect::<Vec<_>>();
        assert_eq!(events, ["memory.updated", "memory.deleted"]);
        let registry = lines(&f.base.parent().unwrap().join("_tombstones/agent.jsonl"));
        assert_eq!(registry.len(), 2);
        // Who it was in that session is known all the same.
        let session = if name == "operator" {
            json!(person)
        } else {
            Value::Null
        };
        for line in audit.iter().chain(&registry) {
            assert_eq!(line["actor"], name, "{line}");
            assert_eq!(line["sessionPrincipal"], session, "{line}");
        }
        assert!(registry.iter().all(|row| row["actorType"] == kind));
        // Neither quotes what was corrected or forgotten.
        for line in audit.iter().chain(&registry) {
            assert!(!line.to_string().contains("gate"), "{line}");
        }
    }
}
