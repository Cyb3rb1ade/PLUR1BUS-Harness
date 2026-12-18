#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "fixture assertions and a deliberately failing drain"
)]
use super::*;
use std::sync::{Arc, Mutex};

fn base(name: &str) -> PathBuf {
    PathBuf::from(format!("/drain-lane-test/{name}"))
}

#[test]
fn drains_run_in_the_order_they_were_handed_over() {
    let lane = Lane::default();
    let base = base("order");
    let seen = Arc::new(Mutex::new(Vec::new()));
    gate(&base, Some(false));
    for n in 0..5 {
        let seen = seen.clone();
        let job: Job = Box::new(move |_| seen.lock().unwrap().push(n));
        assert!(lane.submit(Ticket::new(&base, "a"), job).is_ok());
    }
    assert!(seen.lock().unwrap().is_empty());
    gate(&base, None);
    assert!(matches!(
        wait(&base, "a", Instant::now() + Duration::from_secs(10)),
        Waited::Drained(_)
    ));
    assert_eq!(*seen.lock().unwrap(), vec![0, 1, 2, 3, 4]);
}

#[test]
fn a_reader_waits_for_pending_drains_and_a_short_budget_ends_the_wait() {
    let lane = Lane::default();
    let base = base("wait");
    assert_eq!(wait(&base, "a", Instant::now()), Waited::Idle);
    gate(&base, Some(false));
    let done = Arc::new(Mutex::new(false));
    let flag = done.clone();
    let job: Job = Box::new(move |_| *flag.lock().unwrap() = true);
    assert!(lane.submit(Ticket::new(&base, "a"), job).is_ok());
    // Another agent has nothing pending.
    assert_eq!(wait(&base, "b", Instant::now()), Waited::Idle);
    assert!(matches!(
        wait(&base, "a", Instant::now() + Duration::from_millis(30)),
        Waited::Expired(waited) if waited >= Duration::from_millis(25)
    ));
    assert!(!*done.lock().unwrap());
    let release = base.clone();
    let releaser = thread::spawn(move || {
        thread::sleep(Duration::from_millis(50));
        gate(&release, None);
    });
    let waited = wait(&base, "a", Instant::now() + Duration::from_secs(10));
    assert!(matches!(waited, Waited::Drained(d) if d >= Duration::from_millis(40)));
    assert!(*done.lock().unwrap());
    releaser.join().unwrap();
    assert_eq!(wait(&base, "a", Instant::now()), Waited::Idle);
}

fn counting(ran: &Arc<Mutex<usize>>) -> Job {
    let ran = ran.clone();
    Box::new(move |_| *ran.lock().unwrap() += 1)
}

#[test]
fn closing_runs_the_queued_drains_within_its_budget_and_takes_no_new_ones() {
    let lane = Arc::new(Lane::default());
    let base = base("close-graceful");
    gate(&base, Some(false));
    let ran = Arc::new(Mutex::new(0));
    for _ in 0..3 {
        assert!(lane.submit(Ticket::new(&base, "a"), counting(&ran)).is_ok());
    }
    let closing = lane.clone();
    let closer = thread::spawn(move || closing.close(Duration::from_secs(10)));
    thread::sleep(Duration::from_millis(20));
    gate(&base, None);
    assert!(closer.join().unwrap());
    assert_eq!(*ran.lock().unwrap(), 3);
    // Closed: a drain handed over now is dropped unrun and releases its waiters.
    assert!(lane.submit(Ticket::new(&base, "a"), counting(&ran)).is_ok());
    assert_eq!(*ran.lock().unwrap(), 3);
    assert_eq!(wait(&base, "a", Instant::now()), Waited::Idle);
}

#[test]
fn past_the_close_budget_queued_drains_are_dropped_and_release_their_waiters() {
    let lane = Lane::default();
    let base = base("close-budget");
    gate(&base, Some(false));
    let ran = Arc::new(Mutex::new(0));
    for _ in 0..3 {
        assert!(lane.submit(Ticket::new(&base, "a"), counting(&ran)).is_ok());
    }
    assert!(!lane.close(Duration::from_millis(20)));
    gate(&base, None);
    assert!(matches!(
        wait(&base, "a", Instant::now() + Duration::from_secs(10)),
        Waited::Drained(_)
    ));
    assert_eq!(*ran.lock().unwrap(), 0);
}

#[test]
fn a_panicking_drain_does_not_stop_the_drains_behind_it() {
    let lane = Lane::default();
    let base = base("panic");
    let ran = Arc::new(Mutex::new(false));
    let failing: Job = Box::new(|_| panic!("drain failed"));
    assert!(lane.submit(Ticket::new(&base, "a"), failing).is_ok());
    let flag = ran.clone();
    let next: Job = Box::new(move |_| *flag.lock().unwrap() = true);
    assert!(lane.submit(Ticket::new(&base, "a"), next).is_ok());
    assert!(matches!(
        wait(&base, "a", Instant::now() + Duration::from_secs(10)),
        Waited::Drained(_)
    ));
    assert!(*ran.lock().unwrap());
}
