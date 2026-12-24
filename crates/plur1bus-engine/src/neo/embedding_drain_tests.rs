//! A backlog that does not fit into one drain shrinks with every drain; what is out of date,
//! revoked or stopped is not published. Time is the test clock's, moved by the provider.
#![allow(clippy::unwrap_used, reason = "fixture assertions")]
use super::*;
use crate::{
    capture::{emotion_pool::EmotionalPool, pipeline::NeoCaptureHook, shared_scope::CapturePolicy},
    context::harness_user_principal,
    contract::{test_clock, testing::FakeHost, EmbedError, EmbedKind, TurnRecord},
    contract::{HostServices, VectorSpaceIdentity},
    neo::capture_hook::NativeNeoCaptureHook,
};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering::SeqCst},
        Mutex,
    },
};

/// Allows until it is switched off, and knows the texts on record as deleted.
struct Policy(AtomicBool, Mutex<Vec<String>>);
impl CapturePolicy for Policy {
    fn allowed(&self, _context: &RequestContext) -> Result<bool, EngineError> {
        Ok(self.0.load(SeqCst))
    }
    fn forgotten(&self, _context: &RequestContext, text: &str) -> Result<bool, EngineError> {
        Ok(self.1.lock().unwrap().iter().any(|gone| gone == text))
    }
}

/// How a call ends; it gets the number of the call and the token it was handed.
type Act = Box<dyn Fn(usize, &Cancel) -> Result<(), EmbedError> + Send + Sync>;
struct Provider {
    identity: VectorSpaceIdentity,
    texts: Mutex<Vec<String>>,
    act: Act,
}
impl EmbeddingProvider for Provider {
    fn identity(&self) -> &VectorSpaceIdentity {
        &self.identity
    }
    fn embed(
        &self,
        texts: &[String],
        _kind: EmbedKind,
        cancel: &Cancel,
    ) -> Result<Vec<Vec<f32>>, EmbedError> {
        let call = {
            let mut seen = self.texts.lock().unwrap();
            seen.extend_from_slice(texts);
            seen.len()
        };
        (self.act)(call, cancel)?;
        Ok(vec![vec![0.5, -0.25, 1.125]; texts.len()])
    }
}

struct Fixture {
    root: tempfile::TempDir,
    host: Arc<FakeHost>,
    policy: Arc<Policy>,
    turn: TurnRecord,
}

const MESSAGES: usize = 6;

fn fixture() -> Fixture {
    let root = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let config = json!({"neo":{"enabled":true,"embeddingDrain":{"enabled":true,"impact":"all"}}});
    let host = Arc::new(FakeHost::new(
        root.path().join("state"),
        serde_json::from_value(config).unwrap(),
    ));
    host.set_workspace(&"agent".parse().unwrap(), root.path().to_path_buf());
    let messages: Vec<_> = (0..MESSAGES)
        .map(|n| {
            json!({"role":if n % 2 == 0 {"user"} else {"assistant"},
                "content":format!("The backlog project number {n} has {n} painted doors.")})
        })
        .collect();
    let turn = serde_json::from_value(json!({
        "agentId":"agent","runId":"run","sessionKey":"session","incognito":false,
        "agent":{"origin":"user","background":false},"messages":messages,
        "principal":{"agentId":"agent","trust":"proved","channel":"telegram",
            "workspace":format!("workspace-dir:v1:{}", root.path().display()),
            "user":harness_user_principal("owner"),"accountId":"fixture",
            "chat":{"id":"fixture","kind":"direct"}}
    }))
    .unwrap();
    let policy = Arc::new(Policy(AtomicBool::new(true), Mutex::default()));
    let f = Fixture {
        root,
        host,
        policy,
        turn,
    };
    let context = RequestContext::build(&f.turn.principal, &f.turn.agent, f.host.as_ref()).unwrap();
    f.episodes()
        .record(&f.turn, &context, &Cancel::never())
        .unwrap();
    assert!(f.statuses().len() > MESSAGES, "{:?}", f.statuses());
    assert_eq!(f.count("pending"), f.statuses().len());
    f
}

impl Fixture {
    fn mood(&self) -> Arc<EmotionalPool> {
        Arc::new(EmotionalPool::new(self.host.clone(), json!({})))
    }
    fn episodes(&self) -> Arc<EpisodeStore> {
        let host: Arc<dyn HostServices> = self.host.clone();
        Arc::new(
            EpisodeStore::open(self.root.path(), host, self.policy.clone(), self.mood()).unwrap(),
        )
    }
    fn provider(
        act: impl Fn(usize, &Cancel) -> Result<(), EmbedError> + Send + Sync + 'static,
    ) -> Arc<Provider> {
        Arc::new(Provider {
            identity: serde_json::from_value(json!({
                "provider":"fixture","model":"drain-time","revision":"1","dimension":3,
                "normalization":"none","prefixScheme":"fixture","instruction":"","dtype":"f32",
                "tokenCap":null,"pooling":"mean","artifacts":[]
            }))
            .unwrap(),
            texts: Mutex::default(),
            act: Box::new(act),
        })
    }
    /// One drain with this many seconds on the test clock.
    fn drain(&self, provider: &Arc<Provider>, seconds: u64) -> Result<DrainResult, EngineError> {
        let now = Instant::now();
        test_clock::with(now, || {
            let cancel = Cancel::with_deadline(now + Duration::from_secs(seconds));
            self.drain_with(provider, &cancel)
        })
    }
    fn drain_with(
        &self,
        provider: &Arc<Provider>,
        cancel: &Cancel,
    ) -> Result<DrainResult, EngineError> {
        let options = DrainOptions {
            max_items: 1000,
            impact: Impact::All,
        };
        EmbeddingDrain::bind(self.episodes(), Some(provider.clone()))
            .unwrap()
            .drain(&self.turn.principal, &self.turn.agent, &options, cancel)
    }
    fn file(&self, name: &str) -> PathBuf {
        let workspaces = self.root.path().join("workspaces");
        let mut found: Vec<_> = std::fs::read_dir(workspaces).unwrap().collect();
        assert_eq!(found.len(), 1);
        found.remove(0).unwrap().path().join(name)
    }
    /// Every status a queue entry has had, in order.
    fn statuses(&self) -> BTreeMap<String, Vec<String>> {
        let mut statuses: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for line in std::fs::read_to_string(self.file("embedding-queue.jsonl"))
            .unwrap()
            .lines()
        {
            let row: Value = serde_json::from_str(line).unwrap();
            statuses
                .entry(row["id"].as_str().unwrap().to_owned())
                .or_default()
                .push(row["status"].as_str().unwrap().to_owned());
        }
        statuses
    }
    fn count(&self, status: &str) -> usize {
        self.statuses()
            .values()
            .filter(|all| all.last().is_some_and(|last| last == status))
            .count()
    }
}

fn takes(seconds: u64) {
    test_clock::advance(Duration::from_secs(seconds));
}

/// Each drain has time for three texts and a bit. Every one of them embeds three more, and in
/// the end each entry is embedded and published once.
#[test]
fn a_backlog_larger_than_one_drain_shrinks_with_every_drain() {
    let f = fixture();
    let all = f.statuses().len();
    let provider = Fixture::provider(|_, _| {
        takes(4);
        Ok(())
    });
    let mut drains = 0;
    while f.count("pending") > 0 {
        let before = f.count("done");
        // Twenty seconds, of which a quarter is kept back: the fourth call ends past it.
        let result = f.drain(&provider, 20).unwrap();
        drains += 1;
        assert_eq!(result.processed, (all - before).min(4));
        assert_eq!(result.pending, f.count("pending"));
        assert_eq!(f.count("done"), before + result.processed);
    }
    assert_eq!(drains, all.div_ceil(4));
    // Nothing was handed over twice, and nothing was published twice.
    let mut texts = provider.texts.lock().unwrap().clone();
    assert_eq!(texts.len(), all);
    texts.sort();
    for (id, statuses) in f.statuses() {
        assert_eq!(statuses, ["pending", "done"], "{id}");
    }
    assert_eq!(f.drain(&provider, 20).unwrap(), DrainResult::default());
}

/// The time limit cuts a call off. Whatever the provider answers then, the entry has not
/// failed: it stays pending, and what was done before is published.
#[test]
fn a_call_that_the_time_limit_cuts_off_leaves_its_entry_pending() {
    for answer in ["cancelled", "failed", "invalid"] {
        let f = fixture();
        let all = f.statuses().len();
        let provider = Fixture::provider(move |call, cancel| {
            if call < 3 {
                return Ok(());
            }
            assert!(!cancel.is_cancelled());
            takes(16);
            // The provider hears the limit, not only the drain between two calls.
            let cut = cancel.check().unwrap_err();
            Err(match answer {
                "cancelled" => EmbedError::Cancelled(cut),
                "failed" => EmbedError::Unavailable,
                _ => EmbedError::InvalidVector,
            })
        });
        let result = f.drain(&provider, 20).unwrap();
        assert_eq!((result.processed, result.deferred), (2, 0), "{answer}");
        assert_eq!(result.pending, all - 2, "{answer}");
        assert_eq!(f.count("done"), 2, "{answer}");
        assert_eq!(f.count("pending"), all - 2, "{answer}");
        assert_eq!(provider.texts.lock().unwrap().len(), 3);
    }
}

/// A failure while there is time left is the entry's own, as before.
#[test]
fn a_failure_within_the_time_limit_still_defers_its_entry() {
    let f = fixture();
    let provider = Fixture::provider(|call, _| {
        if call == 1 {
            return Err(EmbedError::Unavailable);
        }
        Ok(())
    });
    let result = f.drain(&provider, 20).unwrap();
    assert_eq!((result.deferred, result.pending), (1, 0));
    assert_eq!(f.count("deferred"), 1);
}

/// The owner switches capture off during the last call that fits: nothing of the drain is
/// published, whichever way it ends.
#[test]
fn a_revocation_before_the_time_limit_still_publishes_nothing() {
    for seconds in [1, 16] {
        let f = fixture();
        let policy = f.policy.clone();
        let provider = Fixture::provider(move |call, _| {
            if call == 3 {
                policy.0.store(false, SeqCst);
                takes(seconds);
            }
            Ok(())
        });
        f.drain(&provider, 20).unwrap_err();
        assert_eq!(provider.texts.lock().unwrap().len(), 3);
        assert_eq!(f.count("pending"), f.statuses().len());
        assert!(!f.file("vector-index.json").exists());
    }
}

/// A caller that stops the drain, or a drain that is past its whole time, publishes nothing.
#[test]
fn a_stopped_drain_publishes_nothing() {
    for stopped in [true, false] {
        let f = fixture();
        let now = Instant::now();
        test_clock::with(now, || {
            let cancel = Cancel::with_deadline(now + Duration::from_secs(20));
            let stop = cancel.clone();
            let provider = Fixture::provider(move |call, _| {
                match (call, stopped) {
                    (3, true) => stop.cancel(),
                    (3, false) => takes(21),
                    _ => {}
                }
                Ok(())
            });
            f.drain_with(&provider, &cancel).unwrap_err();
        });
        assert_eq!(f.count("pending"), f.statuses().len());
        assert!(!f.file("vector-index.json").exists());
    }
}

/// The capture hook keeps ten of its seconds back. They are for the publication now.
#[test]
fn the_capture_hook_publishes_what_its_time_allowed() {
    let f = fixture();
    let all = f.statuses().len();
    let provider = Fixture::provider(|_, _| {
        takes(3);
        Ok(())
    });
    let host: Arc<dyn HostServices> = f.host.clone();
    let hook = NativeNeoCaptureHook::open_deferred(f.root.path(), host, f.policy.clone(), f.mood())
        .unwrap()
        .with_embedder(provider.clone())
        .unwrap();
    let context = RequestContext::build(&f.turn.principal, &f.turn.agent, f.host.as_ref()).unwrap();
    let now = Instant::now();
    test_clock::with(now, || {
        let cancel = Cancel::with_deadline(now + Duration::from_secs(16));
        hook.after_capture(&f.turn, &context, &cancel).unwrap();
    });
    // Six seconds of sixteen: two calls.
    assert_eq!(provider.texts.lock().unwrap().len(), 2);
    assert_eq!((f.count("done"), f.count("pending")), (2, all - 2));
}

/// Every text is deleted once, some before the drain and some in the middle of it. What was
/// on record is not handed out; what was deleted after it had gone out gets neither a vector
/// nor a word in the queue. The next drain settles that without handing it out again.
#[test]
fn a_deleted_text_is_neither_handed_out_nor_published() {
    let texts = {
        let f = fixture();
        let provider = Fixture::provider(|_, _| Ok(()));
        f.drain(&provider, 60).unwrap();
        let texts = provider.texts.lock().unwrap().clone();
        texts
    };
    // The last call deletes the first text, which is embedded but not published yet.
    let last = texts.len() - 1;
    for (deleted, at) in [(1, 0), (0, 1), (last, 1), (0, texts.len())] {
        let f = fixture();
        let all = f.statuses().len();
        let gone = texts[deleted].clone();
        let same = texts.iter().filter(|text| **text == gone).count();
        let (policy, text) = (f.policy.clone(), gone.clone());
        if at == 0 {
            policy.1.lock().unwrap().push(text.clone());
        }
        let provider = Fixture::provider(move |call, _| {
            if call == at {
                policy.1.lock().unwrap().push(text.clone());
            }
            Ok(())
        });
        let case = format!("text {deleted} at call {at}");
        let result = f.drain(&provider, 60).unwrap();
        let out = provider.texts.lock().unwrap().clone();
        let handed = out.iter().filter(|text| **text == gone).count();
        assert_eq!(
            handed,
            usize::from(deleted + 1 <= at) * same.min(at),
            "{case}"
        );
        assert_eq!(result.processed, all - same, "{case}");
        assert_eq!(result.pending, handed, "{case}");
        assert_eq!(result.skipped, same - handed, "{case}");
        assert_eq!(f.count("pending"), handed, "{case}");
        let index: Value =
            serde_json::from_slice(&std::fs::read(f.file("vector-index.json")).unwrap()).unwrap();
        let vectors = index["entries"].as_object().unwrap().len();
        assert_eq!(vectors, all - same, "{case}");
        // Its journal rows are as they were: the drain says nothing about them.
        let result = f.drain(&provider, 60).unwrap();
        assert_eq!((result.processed, result.skipped), (0, handed), "{case}");
        assert_eq!(f.count("pending"), 0, "{case}");
        assert_eq!(provider.texts.lock().unwrap().len(), out.len(), "{case}");
    }
}
