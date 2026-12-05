#![allow(clippy::unwrap_used)]

use crate as engine;
use crate::contract::{test_clock, Cancel, CancelReason};
use std::time::{Duration, Instant};

#[path = "../../tests/fixtures/capture/emotion_golden_support.rs"]
mod golden;
use golden::{array, fixture, get, run_recorded_case, string};

fn assert_live_millisecond(cancel: &Cancel) {
    assert_eq!(cancel.remaining(), Some(Duration::from_millis(1)));
    assert!(cancel.check().is_ok());
}

fn run_timed_golden(name: &str, timing: fn(&Cancel)) {
    let data = fixture();
    let cases = array(get(get(&data, "results"), "engine"));
    let mut matching = cases
        .iter()
        .filter(|case| string(get(case, "name")) == name);
    let case = matching.next().unwrap();
    assert!(matching.next().is_none(), "{name}: duplicate golden case");
    test_clock::with(Instant::now(), || run_recorded_case(case, Some(timing)));
}

#[test]
fn zero_timeout_keeps_the_recorded_tier_three_result_before_the_deadline() {
    run_timed_golden("timeout-zero-immediate", assert_live_millisecond);
}

#[test]
fn expired_tier_three_deadline_discards_a_valid_recorded_completion() {
    run_timed_golden("timeout", |cancel| {
        assert_live_millisecond(cancel);
        test_clock::advance(Duration::from_millis(20));
        assert_eq!(cancel.check().unwrap_err().reason, CancelReason::Deadline);
    });
}
