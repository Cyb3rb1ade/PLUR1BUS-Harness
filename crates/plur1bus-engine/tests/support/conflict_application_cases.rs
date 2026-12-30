//! Review plans bind exact caller, proposal, model and sources without granting a write.
use super::*;
use plur1bus_engine::{
    ops::conflicts::{ApplicationRequest, ResolutionRequest},
    text::json::parse_json,
};
fn owned_fixture() -> Fixture {
    own(setup())
}
fn own(mut f: Fixture) -> Fixture {
    let mut row = f.request.existing.row.clone();
    row.scope = "agent-private".into();
    row.agent_id = "alpha".into();
    row.stored_by = "alpha".into();
    f.store.upsert(&[row.clone()]).unwrap();
    f.request.existing = f.store.get_record(&row.id).unwrap().unwrap();
    f
}
fn propose(f: &Fixture) -> Value {
    propose_text(f, "Combined synthetic decision")
}
fn propose_text(f: &Fixture, text: &str) -> Value {
    let cancel = Cancel::never();
    f.ledger
        .record(&f.request, &f.principal, &f.agent, &cancel)
        .unwrap();
    let decision = json!({"resolution":"merge","confidence":0.95,"reason":"explicit synthetic evidence","mergedText":text});
    let decision = parse_json(&decision.to_string()).unwrap();
    f.ledger
        .propose_resolution(
            &ResolutionRequest {
                operation_id: uuid::Uuid::new_v4(),
                conflict: &f.request,
                decision: &decision,
            },
            &f.principal,
            &f.agent,
            &cancel,
        )
        .unwrap()
}
fn request<'a>(f: &'a Fixture, proposal: &'a Value) -> ApplicationRequest<'a> {
    ApplicationRequest {
        operation_id: uuid::Uuid::new_v4(),
        memory_id: &f.request.new.row.id,
        expected_proposal: proposal,
        vector: vec![1., 0., 0., 0.],
        identity: f.store.identity().unwrap(),
    }
}
#[test]
fn review_plan_freezes_actual_successor_and_preserves_both_memories() {
    let f = owned_fixture();
    let proposal = propose(&f);
    let plan = f
        .ledger
        .prepare_application(
            &request(&f, &proposal),
            &f.principal,
            &f.agent,
            &Cancel::never(),
        )
        .unwrap();
    let review = plan.review();
    assert_eq!(review["command"], "conflict-apply");
    assert_eq!(review["targetId"], f.request.existing.row.id);
    assert_eq!(review["newText"], "Combined synthetic decision");
    assert_ne!(review["successorId"], review["targetId"]);
    assert_eq!(review["proposalId"], proposal["operationId"]);
    assert_eq!(review["semanticDrift"], 0.);
    assert!(plan.fingerprint().starts_with("sha256:"));
    f.ledger
        .validate_application(&plan, &f.principal, &f.agent, &Cancel::never())
        .unwrap();
    for row in [&f.request.new.row, &f.request.existing.row] {
        assert_eq!(
            serde_json::to_value(f.store.get(&row.id).unwrap().unwrap()).unwrap(),
            serde_json::to_value(row).unwrap()
        );
    }
    assert!(f
        .store
        .get(review["successorId"].as_str().unwrap())
        .unwrap()
        .is_none());
}
/// Ü57: what a model says about its decision is in no file and in no card.
#[test]
fn the_reason_of_a_model_stays_out_of_the_proposal_and_the_card() {
    let f = owned_fixture();
    let proposal = propose(&f);
    assert_eq!(proposal["reason"], "model");
    let (principal, agent) = (&f.principal, &f.agent);
    let plan =
        f.ledger
            .prepare_application(&request(&f, &proposal), principal, agent, &Cancel::never());
    assert_eq!(plan.unwrap().review()["reason"], "conflict apply");
    let log = "workspace/.adaptive-learning/conflict-resolved.jsonl";
    let resolved = fs::read_to_string(f.root.path().join(log)).unwrap();
    assert!(!resolved.contains("explicit synthetic evidence"));
}
/// Two cards of one person that say different things.
fn told(texts: [&str; 2], kinds: [&str; 2]) -> Fixture {
    let mut f = owned_fixture();
    let mut cards = [f.request.existing.row.clone(), f.request.new.row.clone()];
    for ((card, text), kind) in cards.iter_mut().zip(texts).zip(kinds) {
        card.text = text.into();
        card.type_ = kind.into();
    }
    f.store.upsert(&cards).unwrap();
    let [existing, new] = cards.map(|card| f.store.get_record(&card.id).unwrap().unwrap());
    f.request.existing = existing;
    f.request.new = new;
    f
}
/// Ü97: a text that a person confirms for two cards has every number, unit, sign and path of both and no other, and cards of two
/// critical types stay two.
#[test]
fn a_confirmed_text_keeps_what_is_exact_in_both_cards() {
    let iron = ["Karl takes 5 mg of iron", "Karl takes 10 mg of iron"];
    let eisen = ["Karl nimmt 5 mg Eisen", "Karl nimmt 10 mg Eisen"];
    let log = ["The log is in /var/log/a", "The log is in /srv/log/b"];
    let town = ["Karl lives in Bonn", "Karl lives in Berlin"];
    let moved = "Karl lived in Bonn and now lives in Berlin";
    let plain = ["", ""];
    for (texts, text, kinds, kept) in [
        (
            iron,
            "Karl took 5 mg of iron and now takes 10 mg",
            plain,
            true,
        ),
        (iron, "Karl takes 10 mg of iron", plain, false),
        (
            iron,
            "Karl took 5 mg of iron for 3 days and now takes 10 mg",
            plain,
            false,
        ),
        (
            eisen,
            "Karl nahm 5 mg Eisen und nimmt jetzt 10 mg",
            plain,
            true,
        ),
        (
            eisen,
            "Karl nahm 5 g Eisen und nimmt jetzt 10 mg",
            plain,
            false,
        ),
        (log, "The log is in /srv/log/b", plain, false),
        (town, moved, plain, true),
        (town, moved, ["person", "person"], true),
        (town, moved, ["person", ""], true),
        (town, moved, ["person", "beziehung"], false),
    ] {
        let f = told(texts, kinds);
        let proposal = propose_text(&f, text);
        let plan = f.ledger.prepare_application(
            &request(&f, &proposal),
            &f.principal,
            &f.agent,
            &Cancel::never(),
        );
        assert_eq!(plan.is_ok(), kept, "{text} {kinds:?}");
    }
}
#[test]
fn readable_shared_origin_never_becomes_a_writable_application_target() {
    let f = setup();
    let proposal = propose(&f);
    assert!(f
        .ledger
        .prepare_application(
            &request(&f, &proposal),
            &f.principal,
            &f.agent,
            &Cancel::never()
        )
        .is_err());
}
#[test]
fn application_refuses_changed_proposal_model_invalid_vector_and_semantic_drift() {
    let f = owned_fixture();
    let proposal = propose(&f);
    for mode in ["proposal", "model", "dimension", "nan", "drift", "nil"] {
        let mut changed = proposal.clone();
        if mode == "proposal" {
            changed["mergedText"] = json!("unapproved replacement");
        }
        let mut identity = f.store.identity().unwrap().clone();
        identity.model.push_str("-other");
        let mut req = request(&f, &changed);
        if mode == "model" {
            req.identity = &identity;
        }
        if mode == "dimension" {
            req.vector = vec![1.];
        }
        if mode == "nan" {
            req.vector[0] = f32::NAN;
        }
        if mode == "drift" {
            req.vector = vec![0., 1., 0., 0.];
        }
        if mode == "nil" {
            req.operation_id = uuid::Uuid::nil();
        }
        assert!(
            f.ledger
                .prepare_application(&req, &f.principal, &f.agent, &Cancel::never())
                .is_err(),
            "{mode}"
        );
    }
}
#[test]
fn revalidation_binds_exact_chat_and_agent_context_not_only_read_acl() {
    let f = owned_fixture();
    let proposal = propose(&f);
    let plan = f
        .ledger
        .prepare_application(
            &request(&f, &proposal),
            &f.principal,
            &f.agent,
            &Cancel::never(),
        )
        .unwrap();
    for mode in ["chat", "account", "background"] {
        let mut principal = serde_json::to_value(&f.principal).unwrap();
        let mut agent = serde_json::to_value(&f.agent).unwrap();
        if mode == "chat" {
            principal["chat"]["id"] = json!("another-chat");
        }
        if mode == "account" {
            principal["accountId"] = json!("another-account");
        }
        if mode == "background" {
            agent["background"] = json!(true);
        }
        assert!(
            f.ledger
                .validate_application(
                    &plan,
                    &serde_json::from_value(principal).unwrap(),
                    &serde_json::from_value(agent).unwrap(),
                    &Cancel::never()
                )
                .is_err(),
            "{mode}"
        );
    }
}
#[test]
fn revalidation_refuses_changed_source_withdrawn_proposal_and_current_policy() {
    for mode in ["source", "proposal", "policy", "successor"] {
        let f = owned_fixture();
        let proposal = propose(&f);
        let plan = f
            .ledger
            .prepare_application(
                &request(&f, &proposal),
                &f.principal,
                &f.agent,
                &Cancel::never(),
            )
            .unwrap();
        if mode == "source" {
            f.store
                .patch(
                    &f.request.existing.row.id,
                    &RowPatch {
                        text: Some("changed".into()),
                        ..Default::default()
                    },
                )
                .unwrap();
        }
        if mode == "proposal" {
            fs::write(
                f.root
                    .path()
                    .join("workspace/.adaptive-learning/conflict-resolved.jsonl"),
                "",
            )
            .unwrap();
        }
        if mode == "policy" {
            f.policy.allowed.store(false, Ordering::SeqCst);
        }
        if mode == "successor" {
            let mut unrelated = f.request.new.row.clone();
            unrelated.id = plan.review()["successorId"].as_str().unwrap().into();
            f.store.upsert(&[unrelated]).unwrap();
        }
        assert!(
            f.ledger
                .validate_application(&plan, &f.principal, &f.agent, &Cancel::never())
                .is_err(),
            "{mode}"
        );
    }
}

use plur1bus_engine::ops::conflicts::{
    ApplicationAuthorization, ConfirmationCheck, ConfirmationVerifier,
};
struct Verifier {
    fingerprint: String,
    calls: std::sync::atomic::AtomicUsize,
    allowed: bool,
}
impl ConfirmationVerifier for Verifier {
    fn verify(&self, request: &ConfirmationCheck<'_>, cancel: &Cancel) -> Result<(), EngineError> {
        cancel.check()?;
        self.calls.fetch_add(1, Ordering::SeqCst);
        if !self.allowed
            || request.fingerprint != self.fingerprint
            || request.command != "conflict-apply"
        {
            return Err(StoreError::InvalidInput.into());
        }
        Ok(())
    }
}
#[test]
fn actual_application_requires_explicit_bound_confirmation_and_retries_without_reauthorizing() {
    let f = owned_fixture();
    let proposal = propose(&f);
    let plan = f
        .ledger
        .prepare_application(
            &request(&f, &proposal),
            &f.principal,
            &f.agent,
            &Cancel::never(),
        )
        .unwrap();
    assert!(f
        .ledger
        .apply_application(&plan, None, &f.principal, &f.agent, &Cancel::never())
        .is_err());
    let verifier = Verifier {
        fingerprint: plan.fingerprint().into(),
        calls: 0.into(),
        allowed: true,
    };
    let proof = uuid::Uuid::new_v4().to_string();
    let authorization = ApplicationAuthorization {
        verifier: &verifier,
        proof: &proof,
    };
    let first = f
        .ledger
        .apply_application(
            &plan,
            Some(&authorization),
            &f.principal,
            &f.agent,
            &Cancel::never(),
        )
        .unwrap();
    assert_eq!(first.old_id, f.request.existing.row.id);
    assert_eq!(first.new_id, plan.review()["successorId"]);
    assert!(!first.replayed);
    let old = f.store.get(&first.old_id).unwrap().unwrap();
    let next = f.store.get(&first.new_id).unwrap().unwrap();
    assert_eq!(old.status, "superseded");
    assert_eq!(old.superseded_by, first.new_id);
    assert_eq!(next.previous_version, first.old_id);
    assert_eq!(next.text, "Combined synthetic decision");
    assert_eq!(next.update_source, "conflict-resolver");
    assert_eq!(next.owner_user_id, f.request.existing.row.owner_user_id);
    assert_eq!(
        f.store.get(&f.request.new.row.id).unwrap().unwrap().text,
        f.request.new.row.text
    );
    let second = f
        .ledger
        .apply_application(&plan, None, &f.principal, &f.agent, &Cancel::never())
        .unwrap();
    assert!(second.replayed);
    assert_eq!(second.new_id, first.new_id);
    assert_eq!(verifier.calls.load(Ordering::SeqCst), 1);
    assert_audited(f.root.path(), &f.request, &first.new_id);
}
/// Ü60: the audit has one line that names who, where, the cards and how it ended, and no word of them.
fn assert_audited(root: &std::path::Path, request: &ConflictRequest, successor: &str) {
    let log = root.join("workspace/.adaptive-learning/destructive-ops.jsonl");
    let audit = fs::read_to_string(log).unwrap();
    assert_eq!(audit.lines().count(), 1);
    let line: Value = serde_json::from_str(&audit).unwrap();
    let old = &request.existing.row;
    for (name, value) in [
        ("event", "memory.superseded"),
        ("actor", old.owner_user_id.as_str()),
        ("actorType", "user"),
        ("agentId", "alpha"),
        ("scope", "agent-private"),
        ("resolution", "merge"),
        ("memoryId", old.id.as_str()),
        ("relatedId", request.new.row.id.as_str()),
        ("replacementId", successor),
        ("result", "committed"),
    ] {
        assert_eq!(line[name], value, "{name}");
    }
    for text in [&old.text, &request.new.row.text] {
        assert!(!audit.contains(text.as_str()));
    }
    assert!(!audit.to_lowercase().contains("synthetic"));
}
#[test]
fn denied_or_mismatched_confirmation_leaves_no_successor_or_replay_permission() {
    for mode in ["denied", "binding", "empty"] {
        let f = owned_fixture();
        let proposal = propose(&f);
        let plan = f
            .ledger
            .prepare_application(
                &request(&f, &proposal),
                &f.principal,
                &f.agent,
                &Cancel::never(),
            )
            .unwrap();
        let verifier = Verifier {
            fingerprint: if mode == "binding" {
                "different-plan".into()
            } else {
                plan.fingerprint().into()
            },
            calls: 0.into(),
            allowed: mode != "denied",
        };
        let proof = if mode == "empty" {
            String::new()
        } else {
            uuid::Uuid::new_v4().to_string()
        };
        let auth = ApplicationAuthorization {
            verifier: &verifier,
            proof: &proof,
        };
        assert!(f
            .ledger
            .apply_application(&plan, Some(&auth), &f.principal, &f.agent, &Cancel::never())
            .is_err());
        assert!(f
            .ledger
            .apply_application(&plan, None, &f.principal, &f.agent, &Cancel::never())
            .is_err());
        assert!(f
            .store
            .get(plan.review()["successorId"].as_str().unwrap())
            .unwrap()
            .is_none());
        assert_eq!(
            f.store
                .get(&f.request.existing.row.id)
                .unwrap()
                .unwrap()
                .status,
            "active"
        );
    }
}
#[cfg(feature = "testkit")]
#[test]
fn partial_application_reuses_the_frozen_successor_and_current_authority() {
    for stage in [
        "confirmed",
        "successor",
        "superseded",
        "audited",
        "complete",
    ] {
        let mut f = owned_fixture();
        let proposal = propose(&f);
        let plan = f
            .ledger
            .prepare_application(
                &request(&f, &proposal),
                &f.principal,
                &f.agent,
                &Cancel::never(),
            )
            .unwrap();
        let verifier = Verifier {
            fingerprint: plan.fingerprint().into(),
            calls: 0.into(),
            allowed: true,
        };
        let proof = uuid::Uuid::new_v4().to_string();
        let auth = ApplicationAuthorization {
            verifier: &verifier,
            proof: &proof,
        };
        f.ledger = f.ledger.with_application_observer(Arc::new(move |at| {
            if at == stage {
                Err(StoreError::Unavailable.into())
            } else {
                Ok(())
            }
        }));
        assert!(f
            .ledger
            .apply_application(&plan, Some(&auth), &f.principal, &f.agent, &Cancel::never())
            .is_err());
        f.ledger = f.ledger.with_application_observer(Arc::new(|_| Ok(())));
        f.policy.allowed.store(false, Ordering::SeqCst);
        assert!(f
            .ledger
            .apply_application(&plan, None, &f.principal, &f.agent, &Cancel::never())
            .is_err());
        f.policy.allowed.store(true, Ordering::SeqCst);
        let result = f
            .ledger
            .apply_application(&plan, None, &f.principal, &f.agent, &Cancel::never())
            .unwrap();
        assert!(result.replayed);
        assert_eq!(verifier.calls.load(Ordering::SeqCst), 1);
        assert_eq!(result.new_id, plan.review()["successorId"]);
        assert_eq!(
            f.store.get(&result.old_id).unwrap().unwrap().status,
            "superseded"
        );
        assert_audited(f.root.path(), &f.request, &result.new_id);
    }
}

#[cfg(feature = "testkit")]
#[path = "conflict_application_recovery_cases.rs"]
mod recovery_cases;

const HERE: &str = "agent:alpha:telegram:bot:direct:here";
const THERE: &str = "agent:alpha:telegram:bot:direct:there";
const NEW_ID: &str = "00000000-0000-4000-8000-000000000001";
const EXISTING_ID: &str = "00000000-0000-4000-8000-000000000002";
/// R-Ü9-6 fixture: a table with the plugin columns and these chat bindings.
fn bound_fixture(new: (&str, &str), existing: (&str, &str)) -> Fixture {
    own(setup_with(Some(&[
        (NEW_ID, new.0, new.1),
        (EXISTING_ID, existing.0, existing.1),
    ])))
}
fn table(f: &Fixture) -> std::path::PathBuf {
    f.root.path().join("store/alpha")
}
fn assert_binding_refusal(result: Result<(), EngineError>) {
    match result {
        Err(EngineError::NotAvailable { reason }) => {
            assert_eq!(reason, "native-merge-chat-binding-mismatch");
        }
        other => panic!("expected the binding refusal, got {other:?}"),
    }
}
fn assert_unchanged(f: &Fixture, bindings: [(&str, &str); 2]) {
    for (row, binding) in [&f.request.new.row, &f.request.existing.row]
        .into_iter()
        .zip(bindings)
    {
        assert_eq!(
            serde_json::to_value(f.store.get(&row.id).unwrap().unwrap()).unwrap(),
            serde_json::to_value(row).unwrap()
        );
        assert_eq!(
            plugin_binding::binding_of(&table(f), &row.id),
            (binding.0.to_owned(), binding.1.to_owned())
        );
    }
    assert_eq!(
        f.store
            .scan(&plur1bus_engine::store::RowFilter::default(), 10)
            .unwrap()
            .len(),
        2,
        "no successor"
    );
}
fn authorize(plan: &plur1bus_engine::ops::conflicts::ApplicationPlan) -> Verifier {
    Verifier {
        fingerprint: plan.fingerprint().into(),
        calls: 0.into(),
        allowed: true,
    }
}
#[test]
fn ue9_successor_inherits_the_chat_binding_both_sources_share() {
    let f = bound_fixture((HERE, "alpha"), (HERE, "alpha"));
    let proposal = propose(&f);
    let plan = f
        .ledger
        .prepare_application(
            &request(&f, &proposal),
            &f.principal,
            &f.agent,
            &Cancel::never(),
        )
        .unwrap();
    let verifier = authorize(&plan);
    let proof = uuid::Uuid::new_v4().to_string();
    let applied = f
        .ledger
        .apply_application(
            &plan,
            Some(&ApplicationAuthorization {
                verifier: &verifier,
                proof: &proof,
            }),
            &f.principal,
            &f.agent,
            &Cancel::never(),
        )
        .unwrap();
    assert_eq!(
        plugin_binding::binding_of(&table(&f), &applied.new_id),
        (HERE.to_owned(), "alpha".to_owned())
    );
    assert_eq!(
        f.store.get(&applied.old_id).unwrap().unwrap().status,
        "superseded"
    );
}
#[test]
fn ue9_different_or_missing_chat_bindings_refuse_the_application() {
    for (new, existing) in [
        ((HERE, "alpha"), (THERE, "alpha")),
        ((HERE, "alpha"), (HERE, "beta")),
        ((HERE, "alpha"), ("", "")),
        (("", ""), (HERE, "")),
    ] {
        let f = bound_fixture(new, existing);
        let proposal = propose(&f);
        assert_binding_refusal(
            f.ledger
                .prepare_application(
                    &request(&f, &proposal),
                    &f.principal,
                    &f.agent,
                    &Cancel::never(),
                )
                .map(drop),
        );
        assert_unchanged(&f, [new, existing]);
    }
}
#[test]
fn ue9_a_binding_changed_after_review_refuses_before_any_write() {
    let f = bound_fixture((HERE, "alpha"), (HERE, "alpha"));
    let proposal = propose(&f);
    let plan = f
        .ledger
        .prepare_application(
            &request(&f, &proposal),
            &f.principal,
            &f.agent,
            &Cancel::never(),
        )
        .unwrap();
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        lancedb::connect(table(&f).to_str().unwrap())
            .execute()
            .await
            .unwrap()
            .open_table("memories")
            .execute()
            .await
            .unwrap()
            .update()
            .only_if(format!("id = '{EXISTING_ID}'"))
            .column("sessionKey", format!("'{THERE}'"))
            .execute()
            .await
            .unwrap();
    });
    let verifier = authorize(&plan);
    let proof = uuid::Uuid::new_v4().to_string();
    assert_binding_refusal(
        f.ledger
            .apply_application(
                &plan,
                Some(&ApplicationAuthorization {
                    verifier: &verifier,
                    proof: &proof,
                }),
                &f.principal,
                &f.agent,
                &Cancel::never(),
            )
            .map(drop),
    );
    assert_eq!(verifier.calls.load(Ordering::SeqCst), 0);
    assert_unchanged(&f, [(HERE, "alpha"), (THERE, "alpha")]);
}

#[path = "conflict_chat_cases.rs"]
mod chat_cases;
