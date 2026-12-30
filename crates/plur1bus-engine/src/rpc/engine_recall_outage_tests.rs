//! A question that gets no vector is answered by its words (Ü114). The answer says that something is
//! missing, and it shows nothing that an ordinary recall holds back.

use super::*;
use crate::embedding::{EmbedError, EmbeddingProvider};
use std::{sync::mpsc, time::Duration};

/// A model that fails, at once or after the test has let it hang.
struct Down {
    space: VectorSpaceIdentity,
    hangs: Mutex<mpsc::Receiver<()>>,
    patience: Duration,
}

impl EmbeddingProvider for Down {
    fn identity(&self) -> &VectorSpaceIdentity {
        &self.space
    }
    fn embed(&self, _: &[String], _: EmbedKind, _: &Cancel) -> Result<Vec<Vec<f32>>, EmbedError> {
        let _ = self.hangs.lock().unwrap().recv_timeout(self.patience);
        Err(EmbedError::Unavailable)
    }
}

/// Take the model away. The sender keeps it hanging for at most `patience`.
fn take_model(engine: &mut ProcessEngine, patience: Duration) -> mpsc::Sender<()> {
    let identity = engine.embedding().identities().remove(0);
    let (keeps, hangs) = mpsc::channel();
    let down = Down {
        space: identity.space.clone().unwrap(),
        hangs: Mutex::new(hangs),
        patience,
    };
    let options = ServiceOptions::default();
    engine.embedding =
        Arc::new(Service::new(Box::new(down), None, identity, None, options).unwrap());
    keeps
}

fn card(row: &MemoryRow, number: u128, text: &str) -> MemoryRow {
    let mut card = row.clone();
    card.id = id(number);
    card.text = text.into();
    card
}

fn assert_says_so(result: &Value) {
    let degraded = &result["degraded"];
    assert_eq!(degraded["reason"], "embedding-unavailable", "{result}");
    assert_eq!(degraded["capability"], "recall");
    assert_eq!(
        degraded["detail"],
        "searched for the words of the question alone"
    );
    assert_eq!(degraded["identities"][0]["code"], "EMBEDDING_FAILED");
    assert!(!degraded["identities"][0]["identityId"]
        .as_str()
        .unwrap()
        .is_empty());
}

#[test]
fn without_a_model_the_words_answer_and_the_answer_says_so() {
    for hybrid in [false, true] {
        let scratch =
            tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let root = scratch.path();
        let host = host_with(root, &json!({"recall":{"hybridEnabled":hybrid}}));
        let mut engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
        let (store, row) = seeded(root, &engine);
        store
            .upsert(&[
                card(&row, 1, "The pump in the cellar was repaired in May."),
                card(&row, 2, "Nobody liked the garden."),
                // They share the commoner word only.
                card(&row, 3, "The cellar is dry."),
                card(&row, 4, "The cellar has a window."),
            ])
            .unwrap();
        drop(take_model(&mut engine, Duration::ZERO));
        let question = "Who repaired the pumps in the cellar?";
        let result = recall(&engine, &params(question, "user"));
        assert_says_so(&result);
        assert_eq!(rendered(&result), [1], "{hybrid}: {result}");
        assert!(!memories(&result).contains(&row.id), "{hybrid}: {result}");
        // The events of an ordinary degraded recall, and no card is counted as recalled.
        let events = host.events().into_iter().map(|(name, _)| name);
        let events = events.filter(|name| name.starts_with("recall."));
        assert_eq!(
            events.collect::<Vec<_>>(),
            ["recall.degraded", "recall.completed"]
        );
        assert!(stats(root).is_empty());
        // Looking for words writes no index.
        assert!(!root.join("db/current/agent/_lexical.lance").exists());
    }
}

#[test]
fn a_question_without_a_telling_word_finds_nothing_and_says_so() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let mut engine = ProcessEngine::new(host(root, false), Some(Seam::FlatEmbedder)).unwrap();
    let (_, row) = seeded(root, &engine);
    drop(take_model(&mut engine, Duration::ZERO));
    let result = recall(&engine, &params("Und was war das?", "user"));
    assert_says_so(&result);
    assert!(!result.to_string().contains(&row.id), "{result}");
}

#[test]
fn the_words_keep_to_the_days_a_question_names() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let mut engine = ProcessEngine::new(host(root, false), Some(Seam::FlatEmbedder)).unwrap();
    let (store, row) = seeded(root, &engine);
    // The clock stands at 13 January 2026, 12:00 UTC.
    let mut yesterday = card(&row, 1, "The pump was tested.");
    yesterday.created_at = 1_768_219_200_000_i64.into();
    let mut before = card(&row, 2, "The pump was ordered.");
    before.created_at = 1_767_960_000_000_i64.into();
    store.upsert(&[yesterday, before]).unwrap();
    drop(take_model(&mut engine, Duration::ZERO));
    let shown = memories(&recall(
        &engine,
        &params("What happened to the pump yesterday?", "user"),
    ));
    assert!(shown.contains(&id(1)) && !shown.contains(&id(2)), "{shown}");
}

/// The rules of the origin check, of the ACL, of the lifecycle and of the deletion records.
#[test]
fn the_words_show_nothing_that_is_held_back() {
    let mut fixture = plugin(&weighting("active"), &CASES);
    drop(take_model(&mut fixture.engine, Duration::ZERO));
    let mut request = fixture.direct();
    request["query"]["query"] = json!("Which note was it?");
    let result = without_read_lock(|| fixture.call("engine.recall", &request).unwrap());
    assert_says_so(&result);
    assert_eq!(set(&rendered(&result)), set(&READABLE), "{result}");

    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let host = legacy_host(root, &json!({}));
    let mut engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
    let (store, row) = seeded(root, &engine);
    let forgotten = card(&row, 1, "The pump that was forgotten.");
    let mut foreign = card(&row, 2, "The pump of another agent.");
    foreign.agent_id = "other".into();
    foreign.stored_by = "other".into();
    let mut replaced = card(&row, 3, "The pump before the correction.");
    replaced.status = "superseded".into();
    let mut expired = card(&row, 4, "The pump until last year.");
    expired.expires_at = 1.into();
    let kept = card(&row, 5, "The pump that everybody knows.");
    store
        .upsert(&[forgotten.clone(), foreign, replaced, expired])
        .unwrap();
    // The one forgotten here still stands in an older table, beside one that may be shown.
    legacy_copy(root, &engine, &[forgotten, kept]);
    forget(&engine, &id(1));
    drop(take_model(&mut engine, Duration::ZERO));
    let result = recall(&engine, &params("What about the pump?", "user"));
    assert_says_so(&result);
    assert_eq!(rendered(&result), [5], "{result}");
}

#[test]
fn a_model_that_hangs_leaves_time_for_the_words() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let mut engine = ProcessEngine::new(host(root, false), Some(Seam::FlatEmbedder)).unwrap();
    let (store, row) = seeded(root, &engine);
    store.upsert(&[card(&row, 1, "The pump leaks.")]).unwrap();
    // It gives up only after a quarter of the time was kept back.
    let keeps = take_model(&mut engine, Duration::from_millis(1_600));
    let mut asked = params("Does the pump leak?", "user");
    asked["query"]["budget"] = json!({"softMs":400,"hardMs":2_000});
    let result = recall(&engine, &asked);
    drop(keeps);
    assert!(memories(&result).contains(&id(1)), "{result}");
    assert!(!result["degraded"].is_null(), "{result}");
}
