//! What the daily job proposes about two cards stands in its logs without a word of them or of the model.
//! The words are in a private file, and that goes with the card.
use super::*;
use crate::{
    context::harness_user_principal,
    ops::{tombstone_refs::MissingRefs, write::MutationStores},
    recall::knowledge::private_key,
    rpc::{diagnostics::reported, methods},
};
use sha2::{Digest, Sha256};
use std::path::PathBuf;

const LOGS: [&str; 2] = ["conflict-resolved.jsonl", "merge-proposals.jsonl"];
/// From the cards and from the model.
const WORDS: [&str; 5] = ["opens", "Inspection", "central", "hours", "same event"];

struct Proposed {
    root: tempfile::TempDir,
    host: Arc<FakeHost>,
    completion: Arc<crate::jobs::llm::CompleteFor>,
    owner: String,
    workspace: String,
}

fn card(n: u8) -> String {
    uuid::Uuid::from_u128(u128::from(n)).to_string()
}

impl Proposed {
    /// Two cards that contradict each other, as the plugin noted it, and two that say the same.
    fn new() -> Self {
        let root = scratch();
        let base = root.path().join("db");
        let config = json!({"baseDbPath":base,"neo":{"enabled":true},"schicht15":{"enabled":false},
            "merging":{"enabled":true},"dailyConsolidation":{"enabled":true}});
        let config = serde_json::from_value(config).unwrap();
        let host = Arc::new(FakeHost::new(root.path().join("state"), config));
        host.set_now_ms(NOW);
        host.set_workspace(&alpha(), root.path().to_owned());
        let completion: Arc<crate::jobs::llm::CompleteFor> = Arc::new(|_, params, _| {
            let text = if params.messages.len() == 1 {
                r#"{"merge":true,"reason":"same event","mergedText":"Inspection at noon in the central shop of the harbour."}"#
            } else {
                r#"{"resolution":"keep_b","confidence":0.8,"reason":"the hours changed"}"#
            };
            Ok(LlmResult {
                text: text.into(),
                model: None,
                usage: None,
            })
        });
        let proposed = Self {
            host,
            completion,
            owner: harness_user_principal("consolidation-owner"),
            workspace: format!("workspace-dir:v1:{}", root.path().display()),
            root,
        };
        let engine = proposed.engine();
        let _opened = engine.open(&alpha()).unwrap();
        let grant = proposed.grant();
        let store = engine.live_stores.existing_private(grant.request());
        let earlier = NOW - 8 * 86_400_000;
        let row = |n, text: &str| {
            let at = earlier + i64::from(n);
            daily_row(&proposed.workspace, n, text, &proposed.owner, at)
        };
        let mut rows = [
            row(1, "The shop opens at ten"),
            row(2, "The shop opens at nine"),
            row(5, "Inspection at noon"),
            row(6, "Inspection at noon in the central shop"),
        ];
        rows[3].vector = rows[2].vector.clone();
        store.unwrap().unwrap().upsert(&rows).unwrap();
        proposed.observe(&rows[0], &rows[1], earlier);
        proposed
    }

    /// As plugin 7.29.5 writes it: the line does not even say whose the conflict is.
    fn observe(&self, old: &MemoryRow, new: &MemoryRow, at: i64) {
        let at = chrono::DateTime::from_timestamp_millis(at).unwrap();
        let mut line = json!({"timestamp":at.to_rfc3339(),"newMemoryId":new.id,"existingMemoryId":old.id,
            "newAgentId":"alpha","existingAgentId":"alpha","score":0.9});
        let mut whole = line.clone();
        for (key, value) in [
            ("newText", json!(new.text)),
            ("existingText", json!(old.text)),
            ("scope", json!("agent_private")),
            ("agentId", json!("alpha")),
            ("ownerUserId", json!(self.owner)),
            ("workspaceKey", json!(self.workspace)),
        ] {
            whole[key] = value;
        }
        let body = whole.to_string();
        let id = uuid::Uuid::new_v4().to_string();
        line["pending"] = json!(0);
        line["evidenceId"] = json!(id);
        line["evidenceHash"] = json!(format!("{:x}", Sha256::digest(&body)));
        let logs = self.root.path().join(".adaptive-learning");
        let files = logs.join("conflict-evidence");
        fs::create_dir_all(&files).unwrap();
        fs::write(files.join(format!("{id}.json")), body).unwrap();
        fs::write(logs.join("conflict-log.jsonl"), format!("{line}\n")).unwrap();
    }

    fn engine(&self) -> ProcessEngine {
        let seam = Some(Seam::FlatEmbedder);
        ProcessEngine::with_job_completion(self.host.clone(), seam, &self.completion).unwrap()
    }

    fn grant(&self) -> crate::jobs::authority::JobAuthority {
        daily_grant(self.host.as_ref(), &self.workspace, &self.owner)
    }

    /// How many merges and how many decisions a day brings.
    fn day(&self) -> [u64; 2] {
        self.host.set_now_ms(self.host.now_ms() + 86_400_000);
        let engine = self.engine();
        let run = engine
            .run_authorized_job(self.grant(), options("harness"), &Cancel::never())
            .unwrap();
        assert_eq!(run.outcome, JobOutcome::Completed, "{run:?}");
        ["compactionProposals", "conflictProposals"].map(|name| run.counts[name].as_u64().unwrap())
    }

    fn call(&self, method: &str, more: &Value) -> Value {
        let mut request = json!({"p":{"agentId":"alpha","workspace":self.workspace,"user":self.owner,
            "channel":"telegram","accountId":"fixture","chat":{"id":"fixture","kind":"direct"},
            "trust":"proved"},"a":{"origin":"user","background":false}});
        for (key, value) in more.as_object().unwrap() {
            request[key] = value.clone();
        }
        methods::dispatch(&self.engine(), method, &request, &Cancel::never()).unwrap()
    }

    fn logs(&self) -> PathBuf {
        let person = private_key(self.grant().request()).unwrap();
        let persons = self.root.path().join("db/_consolidation");
        persons.join(person).join(".adaptive-learning")
    }

    /// The files about cards, that of the workspace first.
    fn files(&self) -> Vec<PathBuf> {
        let mut files = Vec::new();
        for logs in [self.root.path().join(".adaptive-learning"), self.logs()] {
            let found = fs::read_dir(logs.join("conflict-evidence")).unwrap();
            files.extend(found.map(|file| file.unwrap().path()));
        }
        files
    }

    fn log(&self) -> String {
        LOGS.map(|name| fs::read_to_string(self.logs().join(name)).unwrap())
            .concat()
    }
}

/// How many of these files speak of a card.
fn about(files: &[PathBuf], id: &str) -> usize {
    let bodies = files.iter().map(|file| fs::read_to_string(file).unwrap());
    bodies.filter(|body| body.contains(id)).count()
}

#[test]
fn proposals_say_no_word_and_what_they_are_about_goes_with_the_card() {
    let f = Proposed::new();
    assert_eq!(f.day(), [1, 1]);
    let log = f.log();
    for word in WORDS {
        assert!(!log.contains(word), "{word}: {log}");
    }
    let before = f.files();
    assert_eq!(before.len(), 3);
    let words = |file: &PathBuf| fs::read_to_string(file).unwrap();
    let words = before.iter().map(words).collect::<Vec<_>>();
    assert!(WORDS.iter().all(|word| words.concat().contains(word)));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        for file in &before[1..] {
            assert_eq!(mode(file), 0o600);
            assert_eq!(mode(file.parent().unwrap()), 0o700);
        }
    }
    // The lines are enough to know what was proposed.
    assert_eq!(f.day(), [0, 0]);

    // The first card is corrected, and it is the new one that is forgotten.
    let more = json!({"id":card(1),"newText":"The shop opens at eight"});
    let corrected = f.call("engine.memory.correct", &more);
    let corrected = corrected["id"].as_str().unwrap().to_owned();
    assert_ne!(corrected, card(1));
    assert_eq!(about(&f.files(), &card(1)), 2);
    f.call("engine.memory.forget", &json!({"id":corrected}));
    assert_eq!(about(&f.files(), &card(1)), 0);
    assert_eq!(f.files().len(), 1);
    f.call("engine.memory.forget", &json!({"id":card(5)}));
    assert_eq!(f.files(), Vec::<PathBuf>::new());
    assert_eq!(f.log(), log);
    let audit = f
        .root
        .path()
        .join(".adaptive-learning/destructive-ops.jsonl");
    let audit = fs::read_to_string(audit).unwrap();
    assert!(audit.contains(&corrected) && audit.contains(&card(5)));
    assert!(!WORDS.iter().any(|word| audit.contains(word)), "{audit}");
    assert_eq!(f.day(), [0, 0]);

    // A backup brings them back.
    let engine = f.engine();
    let stores = engine.live_stores.recall_pools().unwrap();
    let base = f.root.path().join("db");
    let missing = MissingRefs::new(base.clone(), base.join("_neo"), stores);
    let missing = missing.with_diaries(f.host.clone());
    for _ in 0..2 {
        for (file, words) in before.iter().zip(&words) {
            fs::write(file, words).unwrap();
        }
        reported::take();
        missing.run(&Cancel::never());
        assert_eq!(reported::take(), []);
        assert_eq!(f.files(), Vec::<PathBuf>::new());
    }
}
