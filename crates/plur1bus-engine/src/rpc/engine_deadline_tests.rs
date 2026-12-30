//! What has run out goes, and nothing keeps anything else back: the nightly `auto-accept-stale` job, and the
//! daily one with the proposals that both look after.
use super::*;
use crate::{
    context::{harness_user_principal, RequestContext},
    jobs::{
        authority::JobAuthority, critical_expiry::CriticalExpiry, deadlines::Deadlines,
        lance_scope::LanceScope, registry::Registry,
    },
    neo::merged::Layout,
    ops::write::MutationStores,
    recall::knowledge::private_key,
    store::Store,
};
use std::{path::PathBuf, sync::atomic::AtomicUsize};

const HOUR: i64 = 3_600_000;
const MAX: usize = 8 * 1024 * 1024;
/// Two cards that say the same, the second one more of it, and what only the model says.
const NOON: [&str; 3] = [
    "Inspection at noon",
    "Inspection at noon in the central shop",
    "Inspection at noon in the central shop.",
];
const LAMP: [&str; 3] = [
    "The lamp is on the shelf",
    "The lamp is on the shelf in the hall",
    "The lamp is on the shelf in the hall.",
];

struct World {
    temp: tempfile::TempDir,
    host: Arc<FakeHost>,
    engine: ProcessEngine,
    calls: Arc<AtomicUsize>,
}

impl World {
    fn new() -> Self {
        let temp = scratch();
        let host = Arc::new(FakeHost::new(
            temp.path().join("state"),
            serde_json::from_value(
                json!({"baseDbPath":temp.path().join("db"),"neo":{"enabled":true},
                "merging":{"enabled":true},"schicht15":{"enabled":true},"dailyConsolidation":{"enabled":true}}),
            )
            .unwrap(),
        ));
        host.set_now_ms(NOW);
        host.set_workspace(&alpha(), temp.path().to_owned());
        let calls = Arc::new(AtomicUsize::new(0));
        let asked = calls.clone();
        let completion: Arc<crate::jobs::llm::CompleteFor> = Arc::new(move |_, params, _| {
            asked.fetch_add(1, Ordering::SeqCst);
            let about = |pair: &&[&str; 3]| params.messages[0].content.contains(pair[1]);
            let [_, _, merged] = [NOON, LAMP].iter().find(about).unwrap();
            Ok(LlmResult {
                text: json!({"merge":true,"reason":"same event","mergedText":merged}).to_string(),
                model: None,
                usage: None,
            })
        });
        let engine =
            ProcessEngine::with_job_completion(host.clone(), Some(Seam::FlatEmbedder), &completion)
                .unwrap();
        let world = Self {
            temp,
            host,
            engine,
            calls,
        };
        world.engine.open(&alpha()).unwrap();
        let neo = world.temp.path().join("db/_neo/workspaces");
        let neo = neo.join(Layout::for_key(&world.workspace()).canonical);
        crate::store::paths::secure_dir(&neo).unwrap();
        world
    }

    fn workspace(&self) -> String {
        format!("workspace-dir:v1:{}", self.temp.path().display())
    }

    fn grant(&self, job: JobName) -> JobAuthority {
        let principal = json!({"agentId":"alpha","workspace":self.workspace(),
            "user":harness_user_principal("owner"),"channel":"telegram","accountId":"fixture",
            "chat":{"id":"fixture","kind":"direct"},"trust":"proved"});
        job_grant(
            &self.host,
            &job,
            &serde_json::from_value(principal).unwrap(),
        )
    }

    fn run(&self, job: JobName) -> JobRun {
        self.engine
            .run_authorized_job(self.grant(job), options("harness"), &Cancel::never())
            .unwrap()
    }

    fn store(&self) -> Arc<Store> {
        let grant = self.grant(JobName::AutoAcceptStale);
        let stores = &self.engine.live_stores;
        stores.existing_private(grant.request()).unwrap().unwrap()
    }

    /// A card whose time is up, and a critical one that nobody answered.
    fn overdue(&self) -> [MemoryRow; 2] {
        let owner = harness_user_principal("owner");
        let card = |n| daily_row(&self.workspace(), n, "A note.", &owner, NOW - 72 * HOUR);
        let (mut over, mut critical) = (card(5), card(6));
        over.expires_at = (NOW - 1).into();
        critical.type_ = "person".into();
        let cards = [over, critical];
        self.store().upsert(&cards).unwrap();
        cards
    }

    /// Whether the first of [`Self::overdue`] is gone, and what the second one is now.
    fn left(&self, [over, critical]: &[MemoryRow; 2]) -> (bool, String) {
        let store = self.store();
        let critical = store.get(&critical.id).unwrap().unwrap();
        (store.get(&over.id).unwrap().is_none(), critical.type_)
    }

    /// Store both cards of a pair, as the person said them in one chat.
    fn pair(&self, n: u8, [text, more, _]: [&str; 3]) {
        let owner = harness_user_principal("owner");
        let row = |n: u8, text| {
            let at = NOW - 48 * HOUR + i64::from(n);
            let mut row = daily_row(&self.workspace(), n, text, &owner, at);
            row.source_message_role = "user".into();
            row
        };
        let short = row(n, text);
        let mut long = row(n + 1, more);
        long.vector.clone_from(&short.vector);
        let chat = json!({"sessionKey":"agent:alpha:telegram:fixture:direct:fixture"});
        let chat = serde_json::from_value(chat).unwrap();
        for row in [short, long] {
            self.store().upsert_stamped(&row, &chat).unwrap();
        }
    }

    fn switch(&self, on: bool) {
        let mut config = serde_json::to_value(self.host.config()).unwrap();
        config["dailyConsolidation"] = json!({ "enabled": on });
        self.host
            .set_config(serde_json::from_value(config).unwrap());
    }

    fn file(&self) -> PathBuf {
        let person = private_key(self.grant(JobName::ConsolidateDaily).request()).unwrap();
        let sink = self.temp.path().join("db/_consolidation").join(person);
        sink.join(".adaptive-learning/merge-proposals.jsonl")
    }

    fn text(&self) -> String {
        fs::read_to_string(self.file()).unwrap()
    }

    /// All that is written for the person, in whichever file.
    fn said(&self) -> String {
        let (mut said, mut dirs) = (String::new(), vec![self.file()]);
        dirs[0].pop();
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    dirs.push(path);
                } else {
                    said.push_str(&String::from_utf8_lossy(&fs::read(path).unwrap()));
                }
            }
        }
        said
    }
}

fn count(run: &JobRun, name: &str) -> Option<u64> {
    run.counts.get(name).and_then(serde_json::Number::as_u64)
}

/// The user does without the daily job in between: the text goes all the same, with the nightly one. What was
/// proposed stays known, so neither the job nor the model has the same to do again.
#[test]
fn a_proposal_loses_its_text_after_a_day_and_is_not_made_again() {
    let world = World::new();
    world.pair(1, NOON);
    let run = world.run(JobName::ConsolidateDaily);
    assert_eq!(run.outcome, JobOutcome::Completed, "{run:?}");
    assert_eq!(count(&run, "compactionProposals"), Some(1));
    assert_eq!(count(&run, "proposalsExpired"), Some(0));
    let open = world.text();
    assert!(world.said().contains(NOON[2]));

    world.switch(false);
    for (hours, expired) in [(23, 0), (24, 1), (25, 0)] {
        world.host.set_now_ms(NOW + hours * HOUR);
        let run = world.run(JobName::AutoAcceptStale);
        assert_eq!(run.outcome, JobOutcome::Completed, "{run:?}");
        assert_eq!(count(&run, "proposalsExpired"), Some(expired), "{hours}");
        assert_eq!(world.text() == open, hours == 23);
    }
    let (closed, left) = (world.text(), world.said());
    for said in [NOON[2], "same event", "nspection"] {
        assert!(!left.contains(said), "{left}");
    }

    world.switch(true);
    world.pair(3, LAMP);
    let run = world.run(JobName::ConsolidateDaily);
    assert_eq!(count(&run, "compactionProposals"), Some(1), "{run:?}");
    assert_eq!(world.calls.load(Ordering::SeqCst), 2);
    let text = world.text();
    let new = text.strip_prefix(&closed).unwrap();
    assert!(new.lines().count() == 1 && world.said().contains(LAMP[2]));
}

/// The daily job looks after them itself as well.
#[test]
fn the_daily_job_lets_its_own_proposals_expire() {
    let world = World::new();
    world.pair(1, NOON);
    world.run(JobName::ConsolidateDaily);
    assert!(world.said().contains(NOON[2]));
    world.host.set_now_ms(NOW + 24 * HOUR);
    let run = world.run(JobName::ConsolidateDaily);
    assert_eq!(count(&run, "proposalsExpired"), Some(1), "{run:?}");
    assert_eq!(count(&run, "compactionProposals"), Some(0));
    assert!(!world.said().contains(NOON[2]));
}

/// The file takes no more: it gives up its oldest text for the new proposal, and the day goes on.
#[test]
fn a_full_file_is_made_shorter_and_the_day_goes_on() {
    let world = World::new();
    world.pair(1, NOON);
    let old = |n: usize| {
        json!({"proposedAt":NOW - HOUR,"status":"pending","actions":[{"type":"merge","id":n.to_string(),
            "mergedText":"x".repeat(MAX / 8 - 300),"expectedRows":[{"id":n.to_string()}]}]})
        .to_string()
    };
    let lines: Vec<_> = (0..8).map(old).collect();
    let full = lines.join("\n") + "\n";
    assert!((MAX - 2_000..=MAX).contains(&full.len()), "{}", full.len());
    crate::store::paths::secure_dir(world.file().parent().unwrap()).unwrap();
    fs::write(world.file(), &full).unwrap();
    let run = world.run(JobName::ConsolidateDaily);
    assert_eq!(run.outcome, JobOutcome::Completed, "{run:?}");
    assert_eq!(count(&run, "compactionProposals"), Some(1));
    assert_eq!(count(&run, "proposalsFailed"), None);
    assert!(count(&run, "knowledgePromoted").is_some());
    let text = world.text();
    assert!(text.len() <= MAX);
    let now: Vec<_> = text.lines().collect();
    assert_eq!(now.len(), 9);
    assert!(world.said().contains(NOON[2]));
    assert_eq!(now[1..8], lines[1..]);
    assert!(!now[0].contains("xx") && now[0].contains("fingerprints"));
}

/// The file cannot be used at all. The rest of the daily job is done, and in the nightly one the cards whose
/// time is up go and the unanswered critical ones lapse. That one says that something is left.
#[test]
fn proposals_that_cannot_be_read_keep_nothing_back() {
    let world = World::new();
    world.pair(1, NOON);
    let cards = world.overdue();
    fs::create_dir_all(world.file()).unwrap();
    world.switch(false);
    let run = world.run(JobName::AutoAcceptStale);
    assert_eq!(run.outcome, JobOutcome::Failed, "{run:?}");
    assert_eq!(count(&run, "expiredDeleted"), Some(1));
    assert_eq!(world.left(&cards), (true, "note".into()));

    world.switch(true);
    let run = world.run(JobName::ConsolidateDaily);
    assert_eq!(run.outcome, JobOutcome::Completed, "{run:?}");
    assert_eq!(count(&run, "compactionProposals"), Some(0));
    assert_eq!(count(&run, "proposalsFailed"), Some(2));
    assert!(count(&run, "knowledgePromoted").is_some());

    fs::remove_dir(world.file()).unwrap();
    let run = world.run(JobName::ConsolidateDaily);
    assert_eq!(count(&run, "compactionProposals"), Some(1), "{run:?}");
    assert_eq!(count(&run, "proposalsFailed"), None);
    let run = world.run(JobName::AutoAcceptStale);
    assert_eq!(run.outcome, JobOutcome::Completed, "{run:?}");
}

/// The stores of the engine, but one time it is asked for a table there is none to be had.
struct OnceBusy {
    world: Arc<World>,
    asked: AtomicUsize,
    busy: usize,
}

impl MutationStores for OnceBusy {
    fn existing_private(&self, context: &RequestContext) -> Result<Option<Arc<Store>>, StoreError> {
        if self.asked.fetch_add(1, Ordering::SeqCst) == self.busy {
            return Err(StoreError::Busy);
        }
        self.world.engine.live_stores.existing_private(context)
    }
}

/// Whichever of the two cannot be done, the other one is, and the run says that something is left. The next
/// one does it.
#[test]
fn neither_deadline_waits_for_the_other() {
    let world = Arc::new(World::new());
    let runs = world.temp.path().join("runs");
    fs::create_dir(&runs).unwrap();
    for (busy, left) in [(0, (false, "note")), (1, (true, "person"))] {
        let cards = world.overdue();
        let base = world.temp.path().join("db");
        let stores = OnceBusy {
            world: world.clone(),
            asked: AtomicUsize::new(0),
            busy,
        };
        let scope = Arc::new(LanceScope {
            operations: world.engine.operations.clone(),
            stores: Arc::new(stores),
            policy: engine_capture::workspace_capture_policy(&base),
        });
        let registry = Registry::new(&runs, Arc::new(|| NOW)).unwrap();
        let body = Deadlines(CriticalExpiry { scope, base });
        registry.bind_scoped(Arc::new(body)).unwrap();
        let run = || {
            let (job, cancel) = (JobName::AutoAcceptStale, Cancel::never());
            let options = options("harness");
            registry
                .run_authorized(job, &alpha(), &options, &cancel, &cancel, world.grant(job))
                .unwrap()
        };
        assert_eq!(run().outcome, JobOutcome::Failed, "{busy}");
        assert_eq!(world.left(&cards), (left.0, left.1.into()), "{busy}");
        assert_eq!(run().outcome, JobOutcome::Completed, "{busy}");
        assert_eq!(world.left(&cards), (true, "note".into()), "{busy}");
    }
}
