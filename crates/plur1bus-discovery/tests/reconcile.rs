#![allow(clippy::unwrap_used, reason = "checked TypeScript fixture")]

use plur1bus_discovery::reconcile::{self, Input, Metadata};
use serde_json::{json, Value};

#[test]
fn model_reconciliation_replays_the_typescript_catalog() {
    let vectors: Value = serde_json::from_str(include_str!(
        "../../../fixtures/parity/discovery/reconcile.json"
    ))
    .unwrap();
    let table = Metadata::load(include_str!(
        "../../../packages/core/catalog/model-metadata.json"
    ))
    .unwrap();
    for case in vectors["cases"].as_array().unwrap() {
        let input: Input = serde_json::from_value(case["input"].clone()).unwrap();
        let actual = match reconcile::apply(&input, &table) {
            Ok(result) => serde_json::to_value(result).unwrap(),
            Err(error) => json!({"error":error.message()}),
        };
        assert_eq!(actual, case["expected"], "{}", case["name"]);
    }
}

#[test]
fn override_projection_and_conflicts_match_the_recorded_catalog() {
    use plur1bus_discovery::overrides::{self, Request};

    let vectors: Value = serde_json::from_str(include_str!(
        "../../../fixtures/parity/discovery/reconcile.json"
    ))
    .unwrap();
    let table = Metadata::load(include_str!(
        "../../../packages/core/catalog/model-metadata.json"
    ))
    .unwrap();
    for case in vectors["overrides"].as_array().unwrap() {
        let input = &case["input"];
        let catalog = serde_json::from_value(input["catalog"].clone()).unwrap();
        let request: Request = serde_json::from_value(input["request"].clone()).unwrap();
        let actual = match overrides::apply(
            &catalog,
            &request,
            input["now"].as_str().unwrap(),
            &table,
            input["vendor"].as_str(),
        ) {
            Ok(result) => serde_json::to_value(result).unwrap(),
            Err(error) => serde_json::to_value(error).unwrap(),
        };
        assert_eq!(actual, case["expected"], "{}", case["name"]);
    }
}

#[test]
fn metadata_reload_changes_table_rows_and_preserves_overrides() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../fixtures/parity/discovery/reconcile.json"
    ))
    .unwrap();
    let replay = &fixture["refreshed"];
    let input = &replay["input"];
    let table = Metadata::load(&input["table"].to_string()).unwrap();
    let catalog = serde_json::from_value(input["catalog"].clone()).unwrap();
    let result = reconcile::reenrich(&catalog, &table, |_| input["vendor"].as_str());
    assert_eq!(serde_json::to_value(result).unwrap(), replay["expected"]);
    for case in fixture["patterns"].as_array().unwrap() {
        assert_eq!(
            Metadata::load(&case["input"].to_string()).is_ok(),
            case["valid"]
        );
    }
}

#[test]
fn an_available_manually_sourced_model_is_preserved_by_a_scan() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../fixtures/parity/discovery/reconcile.json"
    ))
    .unwrap();
    let mut input: Input = serde_json::from_value(fixture["cases"][0]["input"].clone()).unwrap();
    let table = Metadata::load(include_str!(
        "../../../packages/core/catalog/model-metadata.json"
    ))
    .unwrap();
    let previous = reconcile::apply(&input, &table).unwrap();
    input.catalog = previous.catalog;
    let model = &mut input.catalog.models[0];
    model.source = reconcile::Source::Manual;
    let id = model.id.clone();
    let before = serde_json::to_value(&*model).unwrap();
    assert_eq!(before["status"], "available");
    let output = reconcile::apply(&input, &table).unwrap();
    assert!(output.shadowed.contains(&id));
    assert!(!output.unavailable.contains(&id));
    let after = output.catalog.models.iter().find(|m| m.id == id).unwrap();
    assert_eq!(serde_json::to_value(after).unwrap(), before);
}
