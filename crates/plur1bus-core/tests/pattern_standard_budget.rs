#![allow(clippy::unwrap_used, reason = "validation contract assertions")]

use plur1bus_core::toolcall::{json::V, validation::validate_arguments};

fn check_public_match_budget(pattern: &str) {
    let item_rule = V::obj([("pattern", V::s(pattern))]);
    let branch = V::obj([("items", item_rule)]);
    let schema = V::obj([("anyOf", V::Arr(vec![branch; 32]))]);
    let sample = V::s(&"a".repeat(512));
    let small = V::Arr(vec![sample.clone()]);
    let large = V::Arr(vec![sample; 256]);
    assert!(validate_arguments(&schema, Some(&small), None)
        .unwrap()
        .is_empty());
    let issues = validate_arguments(&schema, Some(&large), None).unwrap();
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].message.lossy(), "pattern match budget exhausted");
    assert!(validate_arguments(&schema, Some(&small), None)
        .unwrap()
        .is_empty());
}

#[test]
fn grouped_repetition_reaches_the_public_match_budget() {
    check_public_match_budget("^(a+)+$");
}

#[test]
fn repeated_alternation_reaches_the_public_match_budget() {
    check_public_match_budget("^(a|aa)+$");
}
