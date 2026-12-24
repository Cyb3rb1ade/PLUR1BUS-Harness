#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "fixture assertions and a deliberately failing drain"
)]
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

fn base(name: &str) -> PathBuf {
    PathBuf::from(format!("/drain-lane-test/{name}"))
}

fn owner(agent: &str, person: &str) -> Owner {
    Owner {
        agent: agent.into(),
        person: person.into(),
        workspace: format!("workspace-of-{agent}"),
    }
}

fn hand(lane: &Lane, base: &Path, owner: &Owner, job: impl FnOnce(&Cancel) + Send + 'static) {
    let ticket = Ticket::new(base, owner);
    assert!(lane.submit(owner.clone(), ticket, Box::new(job)).is_ok());
}

fn soon() -> Instant {
    Instant::now() + Duration::from_secs(10)
}

fn finished(base: &Path, agent: &str, person: &str) {
    assert!(!matches!(
        wait(base, agent, person, soon()),
        Waited::Expired(_)
    ));
}

/// A drain that says when it runs and goes on once the returned sender is used or dropped.
fn held(started: &Arc<AtomicUsize>) -> (std::sync::mpsc::Sender<()>, impl FnOnce(&Cancel) + Send) {
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let started = started.clone();
    (go, move |_: &Cancel| {
        started.fetch_add(1, SeqCst);
        let _ = wait.recv_timeout(Duration::from_secs(10));
    })
}

fn until(what: &str, done: impl Fn() -> bool) {
    let end = soon();
    while !done() {
        assert!(Instant::now() < end, "{what}");
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn no_agent_waits_for_another_agents_drain() {
    let (lane, base) = (Lane::default(), base("agents"));
    let started = Arc::new(AtomicUsize::new(0));
    let (go, slow) = held(&started);
    hand(&lane, &base, &owner("a", "p"), slow);
    until("the slow drain runs", || started.load(SeqCst) == 1);
    let ran = Arc::new(AtomicUsize::new(0));
    let flag = ran.clone();
    hand(&lane, &base, &owner("b", "p"), move |_| {
        flag.fetch_add(1, SeqCst);
    });
    finished(&base, "b", "p");
    assert_eq!(ran.load(SeqCst), 1);
    // The slow one still runs.
    assert!(matches!(
        wait(&base, "a", "p", Instant::now()),
        Waited::Expired(_)
    ));
    drop(go);
    finished(&base, "a", "p");
}

/// A drain works off its owner's whole backlog: one that waits is enough, whoever handed it
/// over, and everyone who handed one over is done with it.
#[test]
fn drains_that_would_wait_for_the_same_owner_are_merged() {
    let (lane, base) = (Lane::default(), base("merge"));
    let started = Arc::new(AtomicUsize::new(0));
    let (go, slow) = held(&started);
    hand(&lane, &base, &owner("a", "p"), slow);
    until("the first drain runs", || started.load(SeqCst) == 1);
    let ran = Arc::new(Mutex::new(Vec::new()));
    for n in 0..100 {
        let ran = ran.clone();
        hand(&lane, &base, &owner("a", "p"), move |_| lock(&ran).push(n));
    }
    // Another person of the same agent has a backlog of its own.
    let other = ran.clone();
    hand(&lane, &base, &owner("a", "q"), move |_| {
        lock(&other).push(1000)
    });
    assert_eq!(lock(&lane.0.state).waiting["a"].len(), 2);
    assert!(lock(&ran).is_empty());
    drop(go);
    finished(&base, "a", "p");
    finished(&base, "a", "q");
    assert_eq!(*lock(&ran), [99, 1000]);
}

#[test]
fn drains_are_bounded_and_the_agents_take_turns() {
    let (lane, base) = (Lane::default(), base("turns"));
    let started = Arc::new(AtomicUsize::new(0));
    let mut holds = Vec::new();
    for n in 0..MAX_RUNNING {
        let (go, slow) = held(&started);
        hand(&lane, &base, &owner(&format!("busy-{n}"), "p"), slow);
        holds.push(go);
    }
    until("all places are taken", || {
        started.load(SeqCst) == MAX_RUNNING
    });
    let order = Arc::new(Mutex::new(Vec::new()));
    for (agent, person) in [
        ("a", "1"),
        ("a", "2"),
        ("a", "3"),
        ("b", "1"),
        ("b", "2"),
        ("c", "1"),
    ] {
        let order = order.clone();
        hand(&lane, &base, &owner(agent, person), move |_| {
            lock(&order).push(format!("{agent}{person}"));
        });
    }
    thread::sleep(Duration::from_millis(20));
    assert!(lock(&order).is_empty());
    // One place becomes free: whoever gets it, no agent goes twice before the others.
    holds.pop();
    for (agent, person) in [("a", "3"), ("b", "2"), ("c", "1")] {
        finished(&base, agent, person);
    }
    assert_eq!(*lock(&order), ["a1", "b1", "c1", "a2", "b2", "a3"]);
    holds.clear();
    assert!(lane.close(Duration::from_secs(10)));
}

#[test]
fn drains_of_one_workspace_run_one_after_the_other() {
    let (lane, base) = (Lane::default(), base("workspace"));
    let started = Arc::new(AtomicUsize::new(0));
    let (go, slow) = held(&started);
    let shared = |agent: &str| Owner {
        workspace: "shared".into(),
        ..owner(agent, "p")
    };
    hand(&lane, &base, &shared("a"), slow);
    until("the first drain runs", || started.load(SeqCst) == 1);
    let seen = started.clone();
    hand(&lane, &base, &shared("b"), move |_| {
        seen.fetch_add(1, SeqCst);
    });
    thread::sleep(Duration::from_millis(20));
    assert_eq!(started.load(SeqCst), 1);
    drop(go);
    finished(&base, "b", "p");
    assert_eq!(started.load(SeqCst), 2);
}

#[test]
fn a_reader_waits_for_its_own_drains_and_a_short_patience_ends_the_wait() {
    let (lane, base) = (Lane::default(), base("wait"));
    assert_eq!(wait(&base, "a", "p", Instant::now()), Waited::Idle);
    let started = Arc::new(AtomicUsize::new(0));
    let (go, slow) = held(&started);
    hand(&lane, &base, &owner("a", "p"), slow);
    // Another agent and another person have nothing pending.
    assert_eq!(wait(&base, "b", "p", Instant::now()), Waited::Idle);
    assert_eq!(wait(&base, "a", "q", Instant::now()), Waited::Idle);
    assert!(matches!(
        wait(&base, "a", "p", Instant::now() + Duration::from_millis(30)),
        Waited::Expired(waited) if waited >= Duration::from_millis(25)
    ));
    let releaser = thread::spawn(move || {
        thread::sleep(Duration::from_millis(50));
        drop(go);
    });
    let waited = wait(&base, "a", "p", soon());
    assert!(matches!(waited, Waited::Drained(d) if d >= Duration::from_millis(40)));
    releaser.join().unwrap();
    assert_eq!(wait(&base, "a", "p", Instant::now()), Waited::Idle);
}

#[test]
fn closing_runs_the_drains_handed_over_within_its_budget_and_takes_no_new_ones() {
    let (lane, base) = (Arc::new(Lane::default()), base("close-graceful"));
    let started = Arc::new(AtomicUsize::new(0));
    let (go, slow) = held(&started);
    hand(&lane, &base, &owner("a", "p"), slow);
    for person in ["q", "r"] {
        let ran = started.clone();
        hand(&lane, &base, &owner("a", person), move |_| {
            ran.fetch_add(1, SeqCst);
        });
    }
    let closing = lane.clone();
    let closer = thread::spawn(move || closing.close(Duration::from_secs(10)));
    until("the lane is closed", || lock(&lane.0.state).closed);
    drop(go);
    assert!(closer.join().unwrap());
    assert_eq!(started.load(SeqCst), 3);
    // Closed: a drain handed over now is left out and releases its waiters.
    let late = started.clone();
    hand(&lane, &base, &owner("a", "p"), move |_| {
        late.fetch_add(1, SeqCst);
    });
    assert_eq!(started.load(SeqCst), 3);
    assert_eq!(wait(&base, "a", "p", Instant::now()), Waited::Idle);
}

/// Also with no budget at all: the running drain hears the stop, the waiting one is left
/// out, and nobody waits for a drain that takes long to stop, neither the closer nor
/// whoever drops the lane.
#[test]
fn past_the_close_budget_the_lane_stops_at_once() {
    for budget in [Duration::ZERO, Duration::from_millis(20)] {
        let (lane, base) = (Lane::default(), base(&format!("close-{budget:?}")));
        let (started, stopped) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (runs, heard) = (started.clone(), stopped.clone());
        let (go, slow_to_stop) = std::sync::mpsc::channel::<()>();
        hand(&lane, &base, &owner("a", "p"), move |stop| {
            runs.fetch_add(1, SeqCst);
            until("the drain hears the stop", || stop.is_cancelled());
            heard.fetch_add(1, SeqCst);
            let _ = slow_to_stop.recv_timeout(Duration::from_secs(10));
        });
        until("the drain runs", || started.load(SeqCst) == 1);
        let late = started.clone();
        hand(&lane, &base, &owner("a", "q"), move |_| {
            late.fetch_add(1, SeqCst);
        });
        let at = Instant::now();
        assert!(!lane.close(budget));
        drop(lane);
        assert!(at.elapsed() < Duration::from_secs(2), "{:?}", at.elapsed());
        drop(go);
        finished(&base, "a", "p");
        finished(&base, "a", "q");
        assert_eq!((started.load(SeqCst), stopped.load(SeqCst)), (1, 1));
    }
}

#[test]
fn a_panicking_drain_does_not_stop_the_drains_behind_it() {
    let (lane, base) = (Lane::default(), base("panic"));
    hand(&lane, &base, &owner("a", "p"), |_| panic!("drain failed"));
    let ran = Arc::new(AtomicUsize::new(0));
    let flag = ran.clone();
    hand(&lane, &base, &owner("a", "q"), move |_| {
        flag.fetch_add(1, SeqCst);
    });
    finished(&base, "a", "p");
    finished(&base, "a", "q");
    assert_eq!(ran.load(SeqCst), 1);
}

/// Whoever waited for a drain that another one is merged into waits for both: the merged
/// drain takes the first one's place, it does not finish it.
#[test]
fn a_reader_of_a_waiting_drain_waits_on_when_another_one_is_merged_into_it() {
    let (lane, base) = (Arc::new(Lane::default()), base("merge-tickets"));
    let started = Arc::new(AtomicUsize::new(0));
    let (go, slow) = held(&started);
    // The agent is busy with another person's drain, so this person's drains wait.
    hand(&lane, &base, &owner("a", "q"), slow);
    until("the first drain runs", || started.load(SeqCst) == 1);
    let ran = Arc::new(AtomicUsize::new(0));
    hand(&lane, &base, &owner("a", "p"), |_| {});
    let (merging, into, ran_in) = (lane.clone(), base.clone(), ran.clone());
    let merger = thread::spawn(move || {
        thread::sleep(Duration::from_millis(50));
        hand(&merging, &into, &owner("a", "p"), move |_| {
            ran_in.fetch_add(1, SeqCst);
        });
    });
    // This reader started before the merge: it knows of the first drain only.
    let end = Instant::now() + Duration::from_millis(300);
    assert!(matches!(wait(&base, "a", "p", end), Waited::Expired(_)));
    merger.join().unwrap();
    assert_eq!(ran.load(SeqCst), 0);
    drop(go);
    finished(&base, "a", "p");
    assert_eq!(ran.load(SeqCst), 1);
}
