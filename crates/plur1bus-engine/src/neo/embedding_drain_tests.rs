//! A backlog that does not fit into one drain shrinks with every drain; what is out of date,
//! revoked or stopped is not published. Time is the test clock's, moved by the provider.
#![allow(clippy::unwrap_used, reason = "fixture assertions")]
use super::*;
use crate::{
    capture::{emotion_pool::EmotionalPool, pipeline::NeoCaptureHook, shared_scope::CapturePolicy},
    context::harness_user_principal,
    contract::{test_clock, testing::FakeHost, EmbedError, EmbedKind, TurnRecord},
    contract::{HostServices, VectorSpaceIdentity},
    neo::{capture_hook::NativeNeoCaptureHook, sources::Forgotten},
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
    fn forgotten(&self, context: &RequestContext) -> Result<Forgotten, EngineError> {
        let texts = self.1.lock().unwrap();
        Ok(Forgotten::of_texts(context.agent_id.as_str(), &texts))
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
    fixture_with(&json!({}))
}

/// [`fixture`] with more of the `neo` configuration.
fn fixture_with(neo: &Value) -> Fixture {
    let root = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let mut config =
        json!({"neo":{"enabled":true,"embeddingDrain":{"enabled":true,"impact":"all"}}});
    for (key, value) in neo.as_object().unwrap() {
        config["neo"][key] = value.clone();
    }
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
        self.episodes_on(self.host.clone())
    }
    fn episodes_on(&self, host: Arc<dyn HostServices>) -> Arc<EpisodeStore> {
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
    /// One drain that has worked off its maximum after its first look.
    fn one_look(&self, provider: &Arc<Provider>) -> DrainResult {
        let options = DrainOptions {
            max_items: self.statuses().len(),
            impact: Impact::All,
        };
        EmbeddingDrain::bind(self.episodes(), Some(provider.clone()))
            .unwrap()
            .drain(
                &self.turn.principal,
                &self.turn.agent,
                &options,
                &Cancel::never(),
            )
            .unwrap()
    }
    fn drain_with(
        &self,
        provider: &Arc<Provider>,
        cancel: &Cancel,
    ) -> Result<DrainResult, EngineError> {
        self.drain_on(self.host.clone(), provider, cancel)
    }
    fn drain_on(
        &self,
        host: Arc<dyn HostServices>,
        provider: &Arc<Provider>,
        cancel: &Cancel,
    ) -> Result<DrainResult, EngineError> {
        let options = DrainOptions {
            max_items: 1000,
            impact: Impact::All,
        };
        EmbeddingDrain::bind(self.episodes_on(host), Some(provider.clone()))
            .unwrap()
            .drain(&self.turn.principal, &self.turn.agent, &options, cancel)
    }
    /// Another turn of the same person with this many messages, recorded by a store of its own.
    fn record_more(&self, run: &str, messages: usize) {
        let mut turn = serde_json::to_value(&self.turn).unwrap();
        turn["runId"] = json!(run);
        turn["sessionKey"] = json!(format!("session-{run}"));
        turn["messages"] = (0..messages)
            .map(|n| {
                json!({"role":if n % 2 == 0 {"user"} else {"assistant"},
                    "content":format!("The {run} project number {n} has {n} painted windows.")})
            })
            .collect();
        let turn: TurnRecord = serde_json::from_value(turn).unwrap();
        let context =
            RequestContext::build(&turn.principal, &turn.agent, self.host.as_ref()).unwrap();
        self.episodes()
            .record(&turn, &context, &Cancel::never())
            .unwrap();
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
        let result = f.one_look(&provider);
        let out = provider.texts.lock().unwrap().clone();
        let handed = out.iter().filter(|text| **text == gone).count();
        assert_eq!(handed, usize::from(deleted < at) * same.min(at), "{case}");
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

/// The queue entries in their order: ID, and the journal and ID of the target.
fn entries(f: &Fixture) -> Vec<(String, &'static str, String)> {
    let mut found: Vec<(String, &str, String)> = Vec::new();
    for line in std::fs::read_to_string(f.file("embedding-queue.jsonl"))
        .unwrap()
        .lines()
    {
        let row: Value = serde_json::from_str(line).unwrap();
        let id = row["id"].as_str().unwrap().to_owned();
        if found.iter().all(|(known, ..)| *known != id) {
            let file = match row["targetType"].as_str().unwrap() {
                "memory" => "memory-candidates.jsonl",
                "behavior" => "behavior-cards.jsonl",
                _ => "turn-journal.jsonl",
            };
            found.push((id, file, row["targetId"].as_str().unwrap().to_owned()));
        }
    }
    found
}

/// Another writer: append a later revision of the row with this ID.
fn revise(path: &std::path::Path, id: &str, change: &[(&str, Value)]) {
    let text = std::fs::read_to_string(path).unwrap();
    let mut row: Value = text
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .rfind(|row| row["id"] == id)
        .unwrap();
    for (key, value) in change {
        row[*key] = value.clone();
    }
    std::fs::write(path, format!("{text}{row}\n")).unwrap();
}
const LATER: &str = "2099-01-01T00:00:00.000Z";

fn lease_is_free(partition: &std::path::Path, name: &str) -> bool {
    let leases = partition.join(".native-capture-leases");
    let leases = crate::store::directory::TrustedDirectory::open(&leases).unwrap();
    crate::store::kernel_lease::try_acquire(&leases, name)
        .unwrap()
        .is_some()
}

/// Whoever wants to write to the workspace need not wait for the provider; whoever wants to
/// embed in it does.
#[test]
fn the_workspace_is_free_for_writers_while_a_text_is_embedded() {
    let f = fixture();
    let partition = f.file("");
    let provider = Fixture::provider(move |_, _| {
        assert!(lease_is_free(&partition, "workspace"));
        assert!(!partition.join(".neo-write.lock").exists());
        assert!(!lease_is_free(&partition, "embedding-drain"));
        Ok(())
    });
    let result = f.drain(&provider, 60).unwrap();
    assert_eq!(result.processed, f.statuses().len());
    assert!(lease_is_free(&f.file(""), "embedding-drain"));
}

/// While the first text is embedded, others delete its card and a later one, correct a third
/// and settle the entry of a fourth. None of the four is published as it was, and only the
/// first one had gone out. The next drain works on what is there then.
#[test]
fn what_others_change_beside_a_drain_is_neither_handed_out_nor_published() {
    let f = fixture();
    let all = entries(&f);
    let turns: Vec<_> = all
        .iter()
        .enumerate()
        .filter(|(_, (_, file, _))| *file == "turn-journal.jsonl")
        .map(|(at, _)| at)
        .collect();
    assert!(turns.len() > 3, "{all:?}");
    let first = 0;
    let (deleted, corrected, settled) = (turns[1], turns[2], turns[3]);
    let (partition, changes) = (f.file(""), all.clone());
    let provider = Fixture::provider(move |call, _| {
        if call == 1 {
            for at in [first, deleted] {
                let (_, file, id) = &changes[at];
                let gone = [("status", json!("tombstoned")), ("updatedAt", json!(LATER))];
                revise(&partition.join(file), id, &gone);
            }
            let (_, file, id) = &changes[corrected];
            let text = "The corrected project has no doors.";
            let new = [
                ("content", json!(text)),
                ("statement", json!(text)),
                ("updatedAt", json!(LATER)),
            ];
            revise(&partition.join(file), id, &new);
            let done = [("status", json!("done")), ("reason", json!("elsewhere"))];
            let queue = partition.join("embedding-queue.jsonl");
            revise(&queue, &changes[settled].0, &done);
        }
        Ok(())
    });
    let result = f.one_look(&provider);
    assert_eq!(result.processed, all.len() - 4);
    assert_eq!(result.pending, 3);
    assert_eq!(provider.texts.lock().unwrap().len(), all.len() - 3);
    let statuses = f.statuses();
    for at in [first, deleted, corrected] {
        assert_eq!(statuses[&all[at].0], ["pending"], "{at}");
    }
    assert_eq!(statuses[&all[settled].0], ["pending", "done"]);
    let index = || -> Value {
        serde_json::from_slice(&std::fs::read(f.file("vector-index.json")).unwrap()).unwrap()
    };
    for at in [first, deleted, corrected, settled] {
        assert!(index()["entries"][&all[at].2].is_null(), "{at}");
    }
    let result = f.drain(&provider, 60).unwrap();
    assert_eq!(
        (result.processed, result.skipped, result.pending),
        (1, 2, 0)
    );
    let last = provider.texts.lock().unwrap().last().cloned();
    assert_eq!(last.as_deref(), Some("The corrected project has no doors."));
    assert!(!index()["entries"][&all[corrected].2].is_null());
}

/// Every text has gone out and the workspace is free when one of them is deleted. The question
/// under the lease, before the plan is written, is the only one left to notice.
#[test]
fn a_text_deleted_between_its_embedding_and_the_publication_gets_no_vector() {
    let f = fixture();
    let all = entries(&f);
    let (partition, policy) = (f.file(""), f.policy.clone());
    let first = Arc::new(Mutex::new(String::new()));
    let (seen, last) = (first.clone(), all.len());
    let provider = Arc::new(Provider {
        identity: Fixture::provider(|_, _| Ok(())).identity.clone(),
        texts: Mutex::default(),
        act: Box::new(move |call, _| {
            if call == last {
                assert!(lease_is_free(&partition, "workspace"));
                let gone = seen.lock().unwrap().clone();
                policy.1.lock().unwrap().push(gone);
            }
            Ok(())
        }),
    });
    // The first entry's text, as the drain will hand it out.
    let (_, file, id) = &all[0];
    let row = std::fs::read_to_string(f.file(file))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .rfind(|row| row["id"] == **id)
        .unwrap();
    let text = row["statement"].as_str().or(row["content"].as_str());
    *first.lock().unwrap() = text.unwrap().to_owned();
    let result = f.one_look(&provider);
    let out = provider.texts.lock().unwrap().clone();
    assert_eq!(out.len(), all.len());
    let same = out.iter().filter(|text| **text == *first.lock().unwrap());
    let same = same.count();
    assert!(same > 0);
    assert_eq!((result.processed, result.pending), (all.len() - same, same));
    assert_eq!(f.statuses()[&all[0].0], ["pending"]);
    let index: Value =
        serde_json::from_slice(&std::fs::read(f.file("vector-index.json")).unwrap()).unwrap();
    assert!(index["entries"][id].is_null());
}

/// A row of somebody else under the ID of a chosen card is no change of that card but a
/// corrupt journal: the drain stops and publishes nothing.
#[test]
fn a_foreign_row_under_the_id_of_a_card_stops_the_drain() {
    for at in [1, usize::MAX] {
        let f = fixture();
        let all = entries(&f);
        let at = at.min(all.len());
        let (_, file, id) = all[0].clone();
        let path = f.file(file);
        let provider = Fixture::provider(move |call, _| {
            if call == at {
                let foreign = [
                    (
                        "ownerUserId",
                        json!(harness_user_principal("somebody else")),
                    ),
                    ("updatedAt", json!(LATER)),
                ];
                revise(&path, &id, &foreign);
            }
            Ok(())
        });
        f.drain(&provider, 60).unwrap_err();
        assert_eq!(f.count("pending"), all.len());
        assert!(!f.file("vector-index.json").exists());
    }
}

/// Another writer (the Node plugin does not know the drain's lease) settles an entry whose
/// text has already come back embedded. Its word stands, and the rest is published.
#[test]
fn an_entry_settled_elsewhere_after_its_embedding_is_not_settled_twice() {
    let f = fixture();
    let all = entries(&f);
    let (queue, id, last) = (f.file("embedding-queue.jsonl"), all[0].0.clone(), all.len());
    let provider = Fixture::provider(move |call, _| {
        if call == last {
            let done = [("status", json!("done")), ("reason", json!("elsewhere"))];
            revise(&queue, &id, &done);
        }
        Ok(())
    });
    let result = f.drain(&provider, 60).unwrap();
    assert_eq!((result.processed, result.pending), (all.len() - 1, 0));
    for (id, statuses) in f.statuses() {
        assert_eq!(statuses, ["pending", "done"], "{id}");
    }
    let index: Value =
        serde_json::from_slice(&std::fs::read(f.file("vector-index.json")).unwrap()).unwrap();
    assert!(index["entries"][&all[0].2].is_null());
}

/// A card that is gone when the drain chooses is there again before it publishes: its entry is
/// not settled as missing, and the next drain embeds it.
#[test]
fn a_card_that_comes_back_beside_a_drain_keeps_its_entry() {
    let f = fixture();
    let all = entries(&f);
    let (_, file, id) = all[0].clone();
    let path = f.file(file);
    let gone = [("status", json!("tombstoned")), ("updatedAt", json!(LATER))];
    revise(&path, &id, &gone);
    let back = move |call: usize, _: &Cancel| {
        if call == 1 {
            let again = [
                ("status", json!("active")),
                ("updatedAt", json!("2099-01-02T00:00:00.000Z")),
            ];
            revise(&path, &id, &again);
        }
        Ok(())
    };
    let provider = Fixture::provider(back);
    let result = f.one_look(&provider);
    let counts = (result.processed, result.skipped, result.pending);
    assert_eq!(counts, (all.len() - 1, 0, 1));
    assert_eq!(f.statuses()[&all[0].0], ["pending"]);
    let result = f.drain(&provider, 60).unwrap();
    assert_eq!((result.processed, result.pending), (1, 0));
}

/// Two drains of one workspace at the same time, each with a store of its own as the capture
/// hook and the drain job have: the second one leaves at once, and every text goes out once.
#[test]
fn a_second_drain_leaves_the_workspace_to_the_first() {
    let f = Arc::new(fixture());
    let all = f.statuses().len();
    let idle = Fixture::provider(|_, _| Ok(()));
    let (other, unused) = (f.clone(), idle.clone());
    let provider = Fixture::provider(move |call, _| {
        if call == 1 {
            let (other, unused) = (other.clone(), unused.clone());
            let started = Instant::now();
            let second =
                std::thread::spawn(move || other.drain_with(&unused, &Cancel::never()).unwrap());
            // It is back while the first one still works, and has not waited for the Neo budget.
            assert_eq!(second.join().unwrap(), DrainResult::default());
            assert!(started.elapsed() < Duration::from_secs(10));
        }
        Ok(())
    });
    let first = f.drain_with(&provider, &Cancel::never()).unwrap();
    assert_eq!(first.processed, all);
    assert!(idle.texts.lock().unwrap().is_empty());
    assert_eq!(provider.texts.lock().unwrap().len(), all);
    for (id, statuses) in f.statuses() {
        assert_eq!(statuses, ["pending", "done"], "{id}");
    }
}

/// A host that replaces the workspace's directory on one of its answers after the provider
/// has come back.
#[cfg(unix)]
struct Moving {
    inner: Arc<FakeHost>,
    directory: PathBuf,
    /// Answers left until then; none are counted before the provider's last call.
    left: Mutex<Option<usize>>,
}
#[cfg(unix)]
impl HostServices for Moving {
    fn workspace_dir(
        &self,
        agent: &crate::contract::AgentId,
    ) -> Result<Option<PathBuf>, crate::contract::HostError> {
        let mut left = self.left.lock().unwrap();
        *left = match *left {
            Some(0) => {
                let away = self.directory.with_extension("away");
                std::fs::rename(&self.directory, away).unwrap();
                std::fs::create_dir(&self.directory).unwrap();
                None
            }
            Some(more) => Some(more - 1),
            None => None,
        };
        self.inner.workspace_dir(agent)
    }
    fn state_dir(&self) -> &std::path::Path {
        self.inner.state_dir()
    }
    fn config(&self) -> crate::contract::EngineConfig {
        self.inner.config()
    }
    fn llm(&self) -> Option<&dyn crate::contract::LlmPort> {
        self.inner.llm()
    }
    fn secrets(&self) -> Option<&dyn crate::contract::SecretPort> {
        self.inner.secrets()
    }
    fn egress(&self) -> &dyn crate::contract::EgressGate {
        self.inner.egress()
    }
    fn emit(&self, event: &str, payload: Value) {
        self.inner.emit(event, payload);
    }
    fn now_ms(&self) -> i64 {
        self.inner.now_ms()
    }
    fn platform(&self) -> &crate::contract::PlatformCapabilities {
        self.inner.platform()
    }
    fn journal_backlog(&self) -> Option<crate::contract::JournalBacklog> {
        self.inner.journal_backlog()
    }
}

/// The workspace's directory is replaced by another one of the same name at any moment
/// between the last embedding and the publication. What was embedded for the old one is not
/// published for the new one. (Unix: the drain holds the directory open, which does not keep
/// it from being renamed there.)
#[cfg(unix)]
#[test]
fn a_workspace_replaced_beside_a_drain_gets_none_of_its_vectors() {
    // The prepared plans in the partition name the directory too, also once they are settled.
    // Without them nothing but the drain's own proof is left to tell the two apart.
    for (after, settled_plans) in (0..12).flat_map(|n| [(n, true), (n, false)]) {
        let f = fixture();
        let all = f.statuses().len();
        // The Neo root lies beside the workspace directory here.
        let directory = f.root.path().join("workspace");
        std::fs::create_dir(&directory).unwrap();
        f.host
            .set_workspace(&"agent".parse().unwrap(), directory.clone());
        let mut turn = serde_json::to_value(&f.turn).unwrap();
        turn["principal"]["workspace"] = json!(format!("workspace-dir:v1:{}", directory.display()));
        let turn: TurnRecord = serde_json::from_value(turn).unwrap();
        let context = RequestContext::build(&turn.principal, &turn.agent, f.host.as_ref()).unwrap();
        let episodes = f.episodes();
        let known = f.file("");
        episodes.record(&turn, &context, &Cancel::never()).unwrap();
        let partition = std::fs::read_dir(f.root.path().join("workspaces"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| !known.starts_with(path))
            .unwrap();
        if !settled_plans {
            for entry in std::fs::read_dir(&partition).unwrap() {
                let path = entry.unwrap().path();
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                if name.starts_with("native-") && name.contains("-pending-") {
                    std::fs::remove_file(path).unwrap();
                }
            }
        }
        let host = Arc::new(Moving {
            inner: f.host.clone(),
            directory,
            left: Mutex::new(None),
        });
        let moving = host.clone();
        let provider = Fixture::provider(move |call, _| {
            if call == all {
                *moving.left.lock().unwrap() = Some(after);
            }
            Ok(())
        });
        let options = DrainOptions {
            max_items: 1000,
            impact: Impact::All,
        };
        let drained = EmbeddingDrain::bind(f.episodes_on(host.clone()), Some(provider.clone()))
            .unwrap()
            .drain(&turn.principal, &turn.agent, &options, &Cancel::never());
        assert_eq!(provider.texts.lock().unwrap().len(), all);
        assert!(host.left.lock().unwrap().is_none(), "{after}");
        let queue = std::fs::read_to_string(partition.join("embedding-queue.jsonl")).unwrap();
        assert!(drained.is_err(), "{after}: {drained:?}");
        // Once the plan is prepared for the old directory it stays that one's.
        if !partition.join("vector-index.json").exists() {
            assert_eq!(queue.lines().count(), all, "{after}");
        }
    }
}

/// Another writer that has the workspace to itself: both leases every writer takes.
struct Holder(
    #[allow(dead_code, reason = "held")] crate::store::kernel_lease::KernelLease,
    #[allow(dead_code, reason = "held")] crate::store::lock::LockGuard,
);
fn hold(partition: &std::path::Path) -> Holder {
    let leases = partition.join(".native-capture-leases");
    let leases = crate::store::directory::TrustedDirectory::open(&leases).unwrap();
    let kernel =
        crate::store::kernel_lease::acquire(&leases, "workspace", &Cancel::never(), &mut || {})
            .unwrap();
    let neo = crate::store::lock::Lock::try_acquire_neo(
        &partition.join(".neo-write.lock"),
        Duration::from_secs(300),
    )
    .unwrap();
    Holder(kernel, neo.unwrap())
}

/// A writer takes the workspace after the last embedding and keeps it for longer than a
/// capture's Neo step would wait. The drain has more time than that and publishes after it.
#[test]
fn a_drain_waits_with_its_own_time_for_a_long_writer() {
    let f = fixture_with(&json!({"agentEndBudgetMs":1000}));
    let all = f.statuses().len();
    let partition = f.file("");
    let writer = Arc::new(Mutex::new(None));
    let handle = writer.clone();
    let provider = Fixture::provider(move |call, _| {
        if call == all {
            let held = hold(&partition);
            *handle.lock().unwrap() = Some(std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(2000));
                drop(held);
            }));
        }
        Ok(())
    });
    let cancel = Cancel::with_deadline(Instant::now() + Duration::from_secs(60));
    let result = f.drain_with(&provider, &cancel);
    writer.lock().unwrap().take().unwrap().join().unwrap();
    assert_eq!(result.unwrap().processed, all);
    assert_eq!(f.count("done"), all);
    assert_eq!(provider.texts.lock().unwrap().len(), all);
}

/// A large backlog is published part by part. A writer that takes the workspace after the first
/// part and keeps it to the end of the drain costs what came after that part, no more.
#[test]
fn a_writer_that_does_not_let_go_costs_a_drain_one_part_at_most() {
    let f = fixture();
    let part = embedding_plan::PART_ITEMS;
    for n in 0.. {
        if f.statuses().len() > part + 10 {
            break;
        }
        f.record_more(&format!("backlog {n}"), 12);
    }
    let all = f.statuses().len();
    let (partition, queue) = (f.file(""), f.file("embedding-queue.jsonl"));
    let writer = Arc::new(Mutex::new(None));
    let taken = writer.clone();
    let cancel = Cancel::never();
    let end = cancel.clone();
    let provider = Fixture::provider(move |call, _| {
        if call == part + 1 {
            let rows = std::fs::read_to_string(&queue).unwrap();
            assert_eq!(rows.matches("\"status\":\"done\"").count(), part);
            *taken.lock().unwrap() = Some(hold(&partition));
        }
        if call == all {
            // The drain's time ends while it waits for the workspace.
            let end = end.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(300));
                end.cancel();
            });
        }
        Ok(())
    });
    let stopped = f.drain_with(&provider, &cancel).unwrap_err();
    assert!(matches!(stopped, EngineError::Cancelled(_)), "{stopped:?}");
    assert_eq!((f.count("done"), f.count("pending")), (part, all - part));
    drop(writer.lock().unwrap().take());
    let rest = Fixture::provider(|_, _| Ok(()));
    assert_eq!(f.drain(&rest, 60).unwrap().processed, all - part);
    assert_eq!(rest.texts.lock().unwrap().len(), all - part);
}

/// A slow provider fills no part in a long time: what it has done is published all the same.
#[test]
fn a_part_ends_with_its_time_too() {
    let f = fixture();
    let all = f.statuses().len();
    let queue = f.file("embedding-queue.jsonl");
    let done = Arc::new(Mutex::new(Vec::new()));
    let seen = done.clone();
    let provider = Fixture::provider(move |_, _| {
        let rows = std::fs::read_to_string(&queue).unwrap();
        let count = rows.matches("\"status\":\"done\"").count();
        seen.lock().unwrap().push(count);
        takes(4);
        Ok(())
    });
    assert_eq!(f.drain(&provider, 200).unwrap().processed, all);
    // Three calls of four seconds go past the ten of a part.
    let before: Vec<_> = (0..all).map(|call| call / 3 * 3).collect();
    assert_eq!(*done.lock().unwrap(), before);
}

/// The second look is part of the same drain: its entries count against the same maximum.
#[test]
fn both_looks_of_a_drain_share_its_maximum() {
    let f = Arc::new(fixture());
    let first = f.statuses().len();
    let other = f.clone();
    let provider = Fixture::provider(move |call, _| {
        if call == 1 {
            other.record_more("side", 4);
        }
        Ok(())
    });
    for max_items in [first + 1, 3] {
        let options = DrainOptions {
            max_items,
            impact: Impact::All,
        };
        let result = EmbeddingDrain::bind(f.episodes(), Some(provider.clone()))
            .unwrap()
            .drain(&f.turn.principal, &f.turn.agent, &options, &Cancel::never())
            .unwrap();
        assert_eq!(result.processed, max_items);
        assert_eq!(result.pending, f.count("pending"));
        assert!(result.pending > 0);
    }
}

/// A capture beside a drain hands over entries that nobody else drains: its own drain finds
/// this one at work. The drain looks once more after it has published and embeds them. What
/// failed the first time is not tried again.
#[test]
fn a_drain_looks_once_more_for_entries_that_came_beside_it() {
    let f = Arc::new(fixture());
    let first = f.statuses().len();
    let other = f.clone();
    let provider = Fixture::provider(move |call, _| {
        if call == 1 {
            other.record_more("side", 4);
            return Err(EmbedError::Unavailable);
        }
        // They come beside the second look: a third one would never end.
        if call == first + 1 {
            other.record_more("late", 4);
        }
        Ok(())
    });
    let result = f.drain(&provider, 60).unwrap();
    let late = f
        .statuses()
        .into_values()
        .filter(|all| *all == ["pending"])
        .count();
    let all = f.statuses().len();
    assert!(late > 0 && all - late > first, "{first} {late} {all}");
    assert_eq!(provider.texts.lock().unwrap().len(), all - late);
    assert_eq!(result.processed, all - late - 1);
    assert_eq!((result.deferred, result.pending), (1, late));
    assert_eq!((f.count("deferred"), f.count("pending")), (1, late));
}

/// A model with vectors of its own width.
struct Other(Arc<Provider>, usize);
impl EmbeddingProvider for Other {
    fn identity(&self) -> &VectorSpaceIdentity {
        self.0.identity()
    }
    fn embed(
        &self,
        texts: &[String],
        kind: EmbedKind,
        cancel: &Cancel,
    ) -> Result<Vec<Vec<f32>>, EmbedError> {
        let vectors = self.0.embed(texts, kind, cancel)?;
        Ok(vec![vec![0.25; self.1]; vectors.len()])
    }
}
fn model(name: &str, width: usize) -> Arc<Other> {
    let provider = Fixture::provider(|_, _| Ok(()));
    let mut provider = Arc::into_inner(provider).unwrap();
    provider.identity.model = name.into();
    provider.identity.dimension = width.into();
    Arc::new(Other(Arc::new(provider), width))
}
impl Fixture {
    fn drain_by(&self, model: &Arc<Other>, max_items: usize) -> DrainResult {
        let options = DrainOptions {
            max_items,
            impact: Impact::All,
        };
        EmbeddingDrain::bind(self.episodes(), Some(model.clone()))
            .unwrap()
            .drain(
                &self.turn.principal,
                &self.turn.agent,
                &options,
                &Cancel::never(),
            )
            .unwrap()
    }
    /// The records of the sidecar with the width of their vectors, and its file.
    fn sidecar(&self) -> (BTreeMap<String, u64>, String) {
        let index = std::fs::read(self.file("vector-index.json")).unwrap();
        let index: Value = serde_json::from_slice(&index).unwrap();
        let entries = index["entries"].as_object().unwrap();
        let widths = entries
            .iter()
            .map(|(id, entry)| (id.clone(), entry["dims"].as_u64().unwrap()));
        (widths.collect(), index["file"].as_str().unwrap().to_owned())
    }
    /// How many cards and behaviours have a vector for a reader of this model.
    fn read_by(&self, model: &Arc<Other>) -> usize {
        use crate::neo::merged::{MetadataReader, RecordKind};
        let (principal, agent) = (&self.turn.principal, &self.turn.agent);
        let context = RequestContext::build(principal, agent, self.host.as_ref()).unwrap();
        let forgotten = Forgotten::of_texts("agent", &[]);
        let reader = MetadataReader::open(self.root.path(), &context.workspace_key, forgotten)
            .unwrap()
            .of_space(try_identity_id(model.identity()).unwrap());
        [RecordKind::Candidates, RecordKind::Behavior]
            .iter()
            .flat_map(|kind| reader.read_records(*kind, 500, &context).unwrap())
            .filter(|record| record.embedding.is_some())
            .count()
    }
}

/// Ü78: after a change of the model every vector is made again, from the latest revision of its
/// record and in as many drains as it takes. Until then a reader finds no vector of the other model,
/// not even one of the same width.
#[test]
fn another_model_gets_its_vectors_from_the_latest_revision_of_every_record() {
    let f = fixture();
    let old = model("synthetic-old", 3);
    f.drain_by(&old, 1000);
    let (before, file) = f.sidecar();
    let cards = f.read_by(&old);
    assert!(before.len() > 3 && cards > 0, "{before:?}");
    assert_eq!(f.count("done"), f.statuses().len());
    // A record that was corrected since; its text is another one, and its entry is done.
    let (_, target, id) = entries(&f)
        .into_iter()
        .find(|(_, file, _)| *file == "memory-candidates.jsonl")
        .unwrap();
    let corrected = "The corrected project has a green door.";
    let mut change: Vec<_> = ["content", "text", "statement"]
        .map(|key| (key, json!(corrected)))
        .into();
    change.extend(["createdAt", "updatedAt"].map(|key| (key, json!(LATER))));
    revise(&f.file(target), &id, &change);

    let new = model("synthetic-new", 3);
    assert_eq!(f.read_by(&new), 0);
    let (mut drains, mut waiting) = (0, before.len());
    while waiting > 0 {
        let result = f.drain_by(&new, 3);
        drains += 1;
        assert!(result.processed <= 3, "{result:?}");
        assert!(result.pending < waiting, "{result:?}");
        waiting = result.pending;
        let (now, begun) = f.sidecar();
        assert_ne!(begun, file);
        assert_eq!(now.len() + waiting, before.len());
    }
    assert!(drains > 1);
    let (after, _) = f.sidecar();
    assert!(after.keys().eq(before.keys()), "{after:?} {before:?}");
    // Each record once. An episode and the card made of it have the same words.
    let asked = new.0.texts.lock().unwrap().clone();
    assert_eq!(asked.len(), before.len(), "{asked:?}");
    assert!(asked.contains(&corrected.to_owned()), "{asked:?}");
    assert_eq!(f.count("done"), f.statuses().len());
    assert_eq!((f.read_by(&new), f.read_by(&old)), (cards, 0));
    // Nothing is left to do, and nothing is asked for again.
    assert_eq!(f.drain_by(&new, 1000), DrainResult::default());
    assert_eq!(new.0.texts.lock().unwrap().len(), asked.len());
}

/// The mark of the space and the manifest are two files. A process that ends between them leaves a
/// sidecar without vectors, for either model.
#[test]
fn a_sidecar_cut_off_between_its_manifest_and_its_mark_is_begun_once_more() {
    for back in [false, true] {
        let f = fixture();
        let (old, new) = (model("synthetic-old", 3), model("synthetic-new", 5));
        f.drain_by(&old, 1000);
        let (whole, _) = f.sidecar();
        let empty = json!({"version":1,"endian":"LE","file":"vectors.1.f32","entries":{}});
        std::fs::write(f.file("vector-index.json"), empty.to_string()).unwrap();
        let (selected, width) = if back { (&old, 3) } else { (&new, 5) };
        assert_eq!(f.read_by(selected), 0);
        let result = f.drain_by(selected, 1000);
        assert_eq!(result.processed, whole.len(), "{result:?}");
        let (after, file) = f.sidecar();
        assert!(after.keys().eq(whole.keys()), "{after:?} {whole:?}");
        assert!(after.values().all(|dims| *dims == width), "{after:?}");
        let expected = if back {
            "vectors.1.f32"
        } else {
            "vectors.2.f32"
        };
        assert_eq!(file, expected);
        if !back {
            // The file that a reader may still be at stays, and an older one goes with the change.
            f.drain_by(&old, 1000);
            assert_eq!(f.sidecar().1, "vectors.3.f32");
            assert!(!f.file("vectors.0.f32").exists());
            assert!(f.file("vectors.2.f32").exists());
        }
    }
}
