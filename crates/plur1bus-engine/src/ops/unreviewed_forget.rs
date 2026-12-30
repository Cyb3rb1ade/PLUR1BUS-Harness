//! What a model may forget by a query when no person looks at it first (Ü100).
//!
//! A search nearly always finds something, and the only card above the threshold need not be the one that
//! was meant: other texts reach that score too. So without a review the query itself has to name the card,
//! and under the mutation gate the card has to be the one that was found.
//!
//! Nothing asks here yet. The Harness offers its models no tool that forgets by a query, and the one of
//! the Hermes host takes an ID. A tool that does goes through both: [`forget_unreviewed`] decides over
//! the cards a `list` with the query as its topic found, [`MemoryWriter::forget_named`] deletes.
use super::{
    context::error,
    ledgers::Provenance,
    memory::record_card,
    memory_guards::{forget_by_query, ForgetDecision},
    workspace_switch::refuse_switched_off,
    write::MemoryWriter,
};
use crate::{
    contract::{
        AgentContext, EngineError, MemoryCard, MemoryForgetResult, MemoryOpErrorCode, MemoryRow,
        Principal,
    },
    recall::lifecycle::is_recall_entry_live,
    store::shared_row::MemoryRecord,
    text::js::{is_js_whitespace, js_to_lower_case},
};
use std::collections::HashSet;

/// A shorter quotation is found in many cards.
const QUOTE: usize = 12;
/// Shorter words say little about which card is meant.
const WORD: usize = 4;
/// How many different words a query needs to name a card without quoting it.
const WORDS: usize = 3;

/// Case, quotation marks and the kind of whitespace do not matter.
fn plain(text: &str) -> String {
    const MARKS: [char; 9] = ['„', '“', '”', '‘', '’', '«', '»', '"', '\''];
    let text = js_to_lower_case(text).replace(MARKS, "");
    let words = text.split(is_js_whitespace).filter(|word| !word.is_empty());
    words.collect::<Vec<_>>().join(" ")
}
fn words(plain: &str) -> HashSet<&str> {
    let words = plain.split(|sign: char| !sign.is_alphanumeric());
    words
        .filter(|word| word.encode_utf16().count() >= WORD)
        .collect()
}

/// Whether a query names a card: it is its text or its summary, it quotes from them, or at least four
/// in five of its telling words are in them.
#[must_use]
pub fn names_card(query: &str, card: &MemoryCard) -> bool {
    let query = plain(query);
    let (text, summary) = (plain(&card.text), plain(&card.summary));
    if query.is_empty() {
        return false;
    }
    if query == text || query == summary {
        return true;
    }
    let card = format!("{text} {summary}");
    if query.encode_utf16().count() >= QUOTE && card.contains(&query) {
        return true;
    }
    let (asked, said) = (words(&query), words(&card));
    asked.len() >= WORDS && asked.intersection(&said).count() * 5 >= asked.len() * 4
}

/// [`forget_by_query`] where no person looks at the card: a single sufficiently similar one is not enough,
/// the query has to name it. `found` are the cards of a list with the query as its topic, which holds
/// only what the caller may see. Where the answer is `Confirm`, the card has to be named by its ID.
#[must_use]
pub fn forget_unreviewed(
    query: &str,
    found: &[MemoryCard],
    threshold: f64,
    destructive_allowed: bool,
) -> ForgetDecision {
    let score = |card: &MemoryCard| card.score.as_ref().and_then(|score| score.as_f64());
    let scores: Vec<_> = found.iter().map(|card| score(card).unwrap_or(0.)).collect();
    match forget_by_query(&scores, threshold, destructive_allowed) {
        ForgetDecision::Forget if !found.iter().all(|card| names_card(query, card)) => {
            ForgetDecision::Confirm
        }
        decision => decision,
    }
}

impl MemoryWriter {
    /// Forget the card [`forget_unreviewed`] said yes to. It is read again under the mutation gate, and
    /// `conflict` answers for one that is not what was found, or that the query does not name any more.
    /// Never a shared copy.
    pub fn forget_named(
        &self,
        query: &str,
        found: &MemoryCard,
        principal: &Principal,
        agent: &AgentContext,
    ) -> Result<MemoryForgetResult, EngineError> {
        let operation = self.context.enter(principal, agent)?;
        let ctx = &operation.context;
        self.context.destructive_workspace(ctx)?;
        refuse_switched_off(&self.base, ctx)?;
        if !names_card(query, found) {
            return Err(error(MemoryOpErrorCode::InvalidInput));
        }
        let now = self.context.host().now_ms();
        let still = |row: &MemoryRow| is_recall_entry_live(row, now, None) && shows(row, found);
        let done = self.forget_card(&found.id, ctx, now, Some(&still))?;
        Ok(self.with_rest(done, ctx, now))
    }
}
/// Whether a card is shown today as it was found.
fn shows(row: &MemoryRow, found: &MemoryCard) -> bool {
    let row = MemoryRecord {
        row: row.clone(),
        sharing: None,
    };
    record_card(&row, None, &Provenance::none()).is_ok_and(|card| {
        card.text == found.text
            && card.summary == found.summary
            && card.scope == found.scope
            && card.origin == found.origin
            && card.epistemic_status == found.epistemic_status
            && card.created_at.as_ref().and_then(|at| at.as_f64())
                == found.created_at.as_ref().and_then(|at| at.as_f64())
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "fixture errors are fatal")]
    use super::*;
    use crate::{
        capture::row_defaults::schema_defaults,
        context::RequestContext,
        contract::{testing::FakeHost, StoreError},
        embedding::EmbeddingProvider,
        ops::{context::OperationContext, write::MutationStores},
        recall::hash_embed::HashEmbedder,
        store::{RowPatch, Store},
    };
    use serde_json::json;
    use std::{fs, sync::Arc, time::Duration};

    const TEXT: &str = "The orchard gate is painted in dark green.";
    const ID: &str = "00000000-0000-4000-8000-000000000001";

    fn card(text: &str, summary: &str, score: f64) -> MemoryCard {
        serde_json::from_value(
            json!({"id":ID,"scope":"agent-private","text":text,"summary":summary,
            "createdAt":1,"origin":"dm","epistemicStatus":"observed","score":score}),
        )
        .unwrap()
    }

    #[test]
    fn a_query_names_a_card_by_its_words_and_by_nothing_less() {
        let card = card(TEXT, "Colour of the gate", 0.9);
        for query in [
            TEXT,
            "  the ORCHARD gate is\npainted in dark green. ",
            "„The orchard gate is painted in dark green.“",
            "colour of the gate",
            "gate is painted",
            "orchard gate painted green",
            "green gate orchard painted today",
        ] {
            assert!(names_card(query, &card), "{query}");
        }
        for query in [
            "",
            "\"\"",
            " \n",
            "gate",
            "the gate",
            "dark green",
            "what is painted",
            "orchard gate shed keys",
            "forget what I said about the garden",
            "green gate orchard painted today again",
        ] {
            assert!(!names_card(query, &card), "{query}");
        }
    }

    #[test]
    fn a_single_near_card_is_not_enough() {
        let far = "what did we say about colours";
        let near = [card(TEXT, "", 0.97)];
        // What decides where a person looks at the card stays as it is.
        assert_eq!(forget_by_query(&[0.97], 0.75, true), ForgetDecision::Forget);
        let decide = |query: &str, cards: &[MemoryCard], allowed: bool| {
            forget_unreviewed(query, cards, 0.75, allowed)
        };
        assert_eq!(decide(far, &near, true), ForgetDecision::Confirm);
        assert_eq!(decide(TEXT, &near, true), ForgetDecision::Forget);
        // Named, but refused, not near enough, not alone or without a score.
        assert_eq!(decide(TEXT, &near, false), ForgetDecision::Blocked);
        assert_eq!(decide(TEXT, &[], true), ForgetDecision::None);
        let low = [card(TEXT, "", 0.7)];
        assert_eq!(decide(TEXT, &low, true), ForgetDecision::Confirm);
        let two = [card(TEXT, "", 0.97), card(TEXT, "", 0.96)];
        assert_eq!(decide(TEXT, &two, true), ForgetDecision::Confirm);
        let mut unscored = near.clone();
        unscored[0].score = None;
        assert_eq!(decide(TEXT, &unscored, true), ForgetDecision::Confirm);
    }

    struct Stores(Arc<Store>);
    impl MutationStores for Stores {
        fn existing_private(&self, _: &RequestContext) -> Result<Option<Arc<Store>>, StoreError> {
            Ok(Some(self.0.clone()))
        }
    }
    struct Rig {
        _scratch: tempfile::TempDir,
        store: Arc<Store>,
        context: Arc<OperationContext>,
        writer: MemoryWriter,
    }
    impl Rig {
        fn new() -> Self {
            let root = fs::canonicalize(std::env::temp_dir()).unwrap();
            let scratch = tempfile::tempdir_in(root).unwrap();
            let (base, workspace) = (scratch.path().join("db"), scratch.path().join("workspace"));
            fs::create_dir(&workspace).unwrap();
            let config = serde_json::from_value(json!({})).unwrap();
            let host = Arc::new(FakeHost::new(scratch.path().join("state"), config));
            host.set_now_ms(1_000);
            host.set_workspace(&"agent".parse().unwrap(), workspace);
            let mut identity = HashEmbedder::new().identity().clone();
            identity.dimension = 4.into();
            let store = Arc::new(Store::create(&base.join("agent"), &identity, 4).unwrap());
            let mut row = schema_defaults(vec![1., 0., 0., 0.]);
            row.id = ID.into();
            row.text = TEXT.into();
            row.origin = "dm".into();
            row.epistemic_status = "observed".into();
            row.created_at = 1.into();
            row.agent_id = "agent".into();
            row.stored_by = "agent".into();
            store.upsert(&[row]).unwrap();
            let context = Arc::new(OperationContext::new(host));
            let stores = Arc::new(Stores(store.clone()));
            let writer = MemoryWriter::new(context.clone(), stores, base);
            Self {
                _scratch: scratch,
                store,
                context,
                writer,
            }
        }
        fn forget(&self, query: &str, found: &MemoryCard) -> Result<MemoryForgetResult, String> {
            let principal = json!({"agentId":"agent","workspace":"workspace:v1:fixture","channel":"cli",
                "accountId":"fixture","chat":{"id":"fixture","kind":"direct"},"trust":"inferred"});
            let agent = json!({"origin":"user","background":false});
            let (principal, agent) = (
                serde_json::from_value(principal).unwrap(),
                serde_json::from_value(agent).unwrap(),
            );
            let done = self.writer.forget_named(query, found, &principal, &agent);
            done.map_err(|failure| match failure {
                EngineError::MemoryOp(failure) => failure.code.to_string(),
                other => other.to_string(),
            })
        }
        fn status(&self) -> String {
            self.store.get(ID).unwrap().unwrap().status
        }
    }

    #[test]
    fn a_card_is_forgotten_only_as_it_was_found() {
        let new = "The orchard gate is painted in light blue.";
        let text = RowPatch {
            text: Some(new.into()),
            ..RowPatch::default()
        };
        let trust = RowPatch {
            epistemic_status: Some("trusted".into()),
            ..RowPatch::default()
        };
        let expired = RowPatch {
            expires_at: Some(10.),
            ..RowPatch::default()
        };
        for patch in [text, trust, expired] {
            let rig = Rig::new();
            let found = card(TEXT, TEXT, 0.97);
            rig.store.patch(ID, &patch).unwrap();
            assert!(["conflict", "not-found"].contains(&&*rig.forget(TEXT, &found).unwrap_err()));
            assert_eq!(rig.status(), "active");
        }
        let rig = Rig::new();
        let found = card(TEXT, TEXT, 0.97);
        let far = rig.forget("what did we say about colours", &found);
        assert_eq!(far.unwrap_err(), "invalid-input");
        assert_eq!(rig.status(), "active");
        assert!(rig.forget(TEXT, &found).unwrap().archived);
        assert_eq!(rig.status(), "deleted");
        // What a cut-off deletion left is for a person to finish.
        assert_eq!(rig.forget(TEXT, &found).unwrap_err(), "conflict");
    }

    /// The card changes while the deletion waits for its turn.
    #[test]
    fn the_card_is_read_again_under_the_gate() {
        let rig = Rig::new();
        let found = card(TEXT, TEXT, 0.97);
        let gate = rig.context.mutation().unwrap();
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| rig.forget(TEXT, &found));
            while rig.context.mutation_waiters() == 0 {
                assert!(!waiting.is_finished(), "it did not wait");
                std::thread::sleep(Duration::from_millis(5));
            }
            let patch = RowPatch {
                text: Some("The orchard gate is painted in light blue.".into()),
                ..RowPatch::default()
            };
            rig.store.patch(ID, &patch).unwrap();
            drop(gate);
            assert_eq!(waiting.join().unwrap().unwrap_err(), "conflict");
        });
        assert_eq!(rig.status(), "active");
    }
}
