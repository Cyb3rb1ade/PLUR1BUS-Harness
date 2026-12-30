//! A deadline is kept every night, whatever keeps the rest of the deep phase back.
use super::*;
use crate::dreams::types::SchedulePatch;
use crate::rbac::types::Role;
use serde_json::Value;
use std::path::Path;
use std::sync::atomic::{AtomicI64, Ordering};

const NOW: i64 = 1_750_000_000_000;
const DEADLINES: &str = "auto-accept-stale";

struct Night {
    store: DreamStore,
    ticks: Ticks,
}

/// What time it is, and how many runs there were.
struct Ticks {
    at: AtomicI64,
    runs: AtomicI64,
}
impl Clock for Ticks {
    fn now(&self) -> i64 {
        self.at.load(Ordering::Relaxed)
    }
}
impl IdSource for Ticks {
    fn next_id(&self) -> String {
        format!("run-{}", self.runs.fetch_add(1, Ordering::Relaxed))
    }
}

/// The jobs of a deep phase. What is named in `fails` does.
#[derive(Default)]
struct Jobs {
    fails: Vec<&'static str>,
    no_route: bool,
    /// The person has no rights any more once a job has run.
    leaves: bool,
    ran: Vec<String>,
}
impl DreamJobs for Jobs {
    fn active_agent(&self, _: &str) -> bool {
        !(self.leaves && !self.ran.is_empty())
    }
    fn current_person(&self, user_id: &str) -> Option<Principal> {
        (user_id == "owner").then(person)
    }
    fn available(&self) -> Vec<Job> {
        let job = |name: &str, needs_llm| Job {
            name: name.to_owned(),
            needs_llm,
        };
        vec![
            job("consolidate-daily", true),
            job(DEADLINES, false),
            job("gc-run", false),
        ]
    }
    fn has_model_route(&self, _: &str) -> bool {
        !self.no_route
    }
    fn execute(&mut self, job: &Job, _: &JobContext<'_>) -> R<JobReceipt> {
        self.ran.push(job.name.clone());
        let fails = self.fails.contains(&job.name.as_str());
        Ok(JobReceipt {
            outcome: if fails {
                JobOutcome::Failed
            } else {
                JobOutcome::Completed
            },
            reason: fails.then(|| format!("{} failed", job.name)),
            tokens_in: None,
            tokens_out: None,
            diary_written: None,
        })
    }
}

fn person() -> Principal {
    Principal {
        kind: Some(PrincipalKind::Person),
        ..Principal::new("owner", Role::Owner)
    }
}

impl Night {
    fn after(captures: usize) -> Self {
        let store = DreamStore::open(Path::new(":memory:")).unwrap();
        sync_agents(&store, &["alpha"], &Settings::default(), NOW).unwrap();
        for _ in 0..captures {
            store.record_capture("alpha", 5.0, NOW).unwrap();
        }
        let ticks = Ticks {
            at: AtomicI64::new(NOW),
            runs: AtomicI64::new(0),
        };
        Self { store, ticks }
    }

    /// Run the deep phase; the audit log takes `audited` entries before it is full.
    fn run(&self, jobs: &mut Jobs, abort: &AbortSignal, audited: usize) -> (DreamRun, usize) {
        let mut entries = 0;
        let mut audit = |_: &AuditEvent| {
            entries += 1;
            if entries > audited {
                return Err("full".to_owned());
            }
            Ok(())
        };
        let request = RunRequest {
            who: &person(),
            agent: "alpha",
            phase: Phase::Deep,
            trigger: Trigger::Cron,
            scheduled_for: Some(self.ticks.now()),
            abort,
        };
        let mut ports = Ports {
            clock: &self.ticks,
            ids: &self.ticks,
            jobs,
            audit: &mut audit,
            settings: &Settings::default(),
            breaker_sessions: 3,
            require_diary: false,
            native_dues: true,
            candidates: None,
        };
        let run = run_phase(&self.store, &request, &mut ports).unwrap();
        (run, entries)
    }

    /// What ran, and how the phase ended.
    fn night(&self, mut jobs: Jobs) -> (Vec<String>, Value) {
        let (run, entries) = self.run(&mut jobs, &AbortSignal::new(), 1);
        assert_eq!(
            entries,
            usize::from(!jobs.ran.is_empty()),
            "one run, one entry"
        );
        assert_eq!(
            run.result.counts.get("jobs").copied().unwrap_or(0.0),
            jobs.ran.len() as f64
        );
        let end = json!([run.result.outcome, run.result.reason]);
        (jobs.ran, end)
    }
}

/// The four conditions of the plan, and the breaker, which counts sessions of a model only.
#[test]
fn nothing_that_keeps_the_phase_back_keeps_a_deadline() {
    let only = vec![DEADLINES.to_owned()];
    let quiet = Night::after(2);
    let skipped = json!(["skipped", "min_corpus"]);
    assert_eq!(
        quiet.night(Jobs::default()),
        (only.clone(), skipped.clone())
    );
    // The next night is as quiet. What waits for the phase is counted as before.
    quiet.ticks.at.store(NOW + 86_400_000, Ordering::Relaxed);
    assert_eq!(quiet.night(Jobs::default()), (only.clone(), skipped));
    let waiting = quiet.store.schedule("alpha", Phase::Deep).unwrap().unwrap();
    assert_eq!(waiting.captures_acc, 2);

    let without_model = Jobs {
        no_route: true,
        ..Jobs::default()
    };
    let end = json!(["skipped", "no_llm_route"]);
    assert_eq!(Night::after(3).night(without_model), (only.clone(), end));

    let failing = Jobs {
        fails: vec!["consolidate-daily"],
        ..Jobs::default()
    };
    let end = json!(["failed", "consolidate-daily failed"]);
    let ran = vec!["consolidate-daily".to_owned(), DEADLINES.to_owned()];
    assert_eq!(Night::after(3).night(failing), (ran, end));

    let broken = Night::after(3);
    let open = SchedulePatch {
        breaker_state: Some(Breaker::Open),
        breaker_until: Some(Some(NOW + 1)),
        ..SchedulePatch::default()
    };
    broken
        .store
        .update_schedule("alpha", Phase::Rem, open)
        .unwrap();
    let end = json!(["skipped", "breaker_open"]);
    assert_eq!(broken.night(Jobs::default()), (only, end));
}

/// It keeps the others from nothing either, and the run tells of it.
#[test]
fn a_missed_deadline_keeps_nothing_back_and_is_told() {
    let missed = || Jobs {
        fails: vec![DEADLINES],
        ..Jobs::default()
    };
    let end = json!(["failed", "auto-accept-stale failed"]);
    let all = ["consolidate-daily", DEADLINES, "gc-run"].map(str::to_owned);
    assert_eq!(Night::after(3).night(missed()), (all.to_vec(), end.clone()));
    let only = vec![DEADLINES.to_owned()];
    assert_eq!(Night::after(0).night(missed()), (only, end));
}

/// Once a day is enough while nothing is new, and a run that went through is not repeated for it.
#[test]
fn a_deadline_that_was_kept_is_not_kept_again_for_the_same() {
    let night = Night::after(3);
    let (ran, end) = night.night(Jobs::default());
    assert_eq!((ran.len(), end), (3, json!(["completed", null])));
    let again = night.night(Jobs::default());
    assert_eq!(again, (vec![], json!(["skipped", "idempotent"])));
}

/// It is the work of its person: without the rights, without a record of it or once it is cancelled there is
/// none.
#[test]
fn a_deadline_needs_the_rights_of_its_person() {
    let cancelled = AbortSignal::new();
    cancelled.abort();
    let mut jobs = Jobs::default();
    let (run, _) = Night::after(0).run(&mut jobs, &cancelled, 1);
    assert_eq!(run.result.reason.as_deref(), Some("cancelled"));
    let (run, _) = Night::after(0).run(&mut jobs, &AbortSignal::new(), 0);
    assert_eq!(run.result.reason.as_deref(), Some("audit_unavailable"));
    assert!(jobs.ran.is_empty());
    let leaves = Jobs {
        leaves: true,
        ..Jobs::default()
    };
    let end = json!(["aborted", "rights-changed"]);
    let ran = vec!["consolidate-daily".to_owned()];
    assert_eq!(Night::after(3).night(leaves), (ran, end));
}
