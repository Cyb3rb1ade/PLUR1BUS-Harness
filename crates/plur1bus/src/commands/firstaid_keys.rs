//! The workspace keys agents keep (`memory workspace-key`), for two readers: the row `engine.workspace-keys` of
//! `1staid check`, and the hint before `engine.implementation` is changed. A one-shot of the engine binary reads the key
//! file, the notes and what the engine found; it opens no table and names no path.
use super::firstaid::Check;
use crate::engine_process::selected;
use crate::paths::Layout;
use serde_json::Value;
use std::time::{Duration, Instant};

const KEYS: &str = "engine.workspace-keys";
/// How long the one-shot may take, within the budget of the pass.
const TIMEOUT: Duration = Duration::from_millis(1500);
const REPAIR: &str =
    "stop the core (`plur1bus daemon stop`), then `plur1bus memory workspace-key repair`";

/// What the store says about its keys.
enum State {
    /// Nobody keeps a key, and the engine has nothing to say.
    Nothing,
    Unknown,
    /// The answer of `plur1bus-engine workspace-key check`.
    Known(Value),
}

fn state(layout: &Layout, config: &Value, deadline: Instant) -> State {
    let engine = &config["engine"];
    let elsewhere = ["baseDbPath", "baseDbPathOverride"]
        .iter()
        .any(|key| engine[key].is_string());
    let store = layout.state().join("lancedb");
    let traces = [
        "control/workspace-keys.json",
        "control/workspace-keys-findings.json",
        "_workspace-keys",
    ];
    if !elsewhere && !traces.iter().any(|name| store.join(name).exists()) {
        return State::Nothing;
    }
    let args = [
        "workspace-key".as_ref(),
        "check".as_ref(),
        "--home".as_ref(),
        layout.home.as_os_str(),
    ];
    let deadline = deadline.min(Instant::now() + TIMEOUT);
    match crate::engine_process::one_shot(&args, deadline) {
        Some(answer) if answer["ok"] == true => State::Known(answer["value"].clone()),
        _ => State::Unknown,
    }
}

pub(super) fn check(layout: &Layout, deadline: Instant) -> Check {
    let config = plur1bus_config::read(&layout.config_path()).ok();
    let engine = config.as_ref().and_then(|config| selected(config).ok());
    let (Some(config), Some(rust)) = (&config, engine) else {
        return Check::skip(
            KEYS,
            "the engine selection cannot be read (see config.valid)",
        );
    };
    match state(layout, config, deadline) {
        State::Nothing => Check::ok(KEYS, "no agent keeps a workspace key yet"),
        State::Unknown => Check::skip(KEYS, "the workspace keys could not be read"),
        State::Known(state) => row(state, rust),
    }
}

/// The agents in `list`, those for which `wanted` holds, as one text.
fn agents(list: &Value, wanted: impl Fn(&Value) -> bool) -> Option<String> {
    let entries = list.as_array().map_or(&[][..], Vec::as_slice);
    let entries = entries.iter().filter(|entry| wanted(entry));
    let names: Vec<_> = entries
        .filter_map(|entry| entry["agentId"].as_str())
        .collect();
    (!names.is_empty()).then(|| names.join(", "))
}

/// The row names the worst; the detail holds all of it.
fn row(state: Value, rust: bool) -> Check {
    let (summary, hint, fails) = finding(&state, rust);
    match (summary, hint) {
        (summary, Some(hint)) if fails => Check::fail(KEYS, summary, Some(state), Some(hint)),
        (summary, Some(hint)) => Check::warn(KEYS, summary, Some(state), Some(hint)),
        (summary, None) => Check {
            detail: Some(state),
            ..Check::ok(KEYS, summary)
        },
    }
}

/// The text, what to do (none: all is well), and whether the engine that runs refuses something.
fn finding(state: &Value, rust: bool) -> (String, Option<String>, bool) {
    let refused =
        |reason: &'static str| agents(&state["refused"], move |it| it["reason"] == reason);
    let found =
        |category: &'static str| agents(&state["findings"], move |it| it["category"] == category);
    if let Some(what) = match state["file"].as_str() {
        Some("gone") => Some("is gone, but notes say that there was one"),
        Some("unusable") => Some("cannot be used"),
        _ => None,
    } {
        let text = if rust {
            format!("the workspace key file {what}: the engine refuses every request that needs a workspace")
        } else {
            format!("the workspace key file {what}; the Node engine does not need it, the Rust engine would refuse")
        };
        return (text, Some(REPAIR.into()), rust);
    }
    if let Some(who) = refused("contradicted") {
        let text = format!("the workspace key file and the notes contradict each other: the Rust engine refuses {who}");
        return (text, Some(REPAIR.into()), rust);
    }
    if let Some(who) = refused("conflict") {
        let text = format!("the workspace key of one agent is the directory of another: the Rust engine refuses {who}");
        let hint = "`plur1bus memory workspace-key show`; then name them together with `set --share-with`, or `clear` one of them";
        return (text, Some(hint.into()), rust);
    }
    if !rust {
        if let Some(who) = agents(&state["moved"], |it| it["captureOnWithNode"] == true) {
            let text = format!("automatic capture is switched off for {who} under the workspace key they keep; the Node engine does not know that key and captures");
            let hint = "switch automatic capture off again for these agents";
            return (text, Some(hint.into()), false);
        }
        if let Some(who) = agents(&state["moved"], |_| true) {
            let text = format!("the Node engine does not know the workspace key of {who}, which is not that of the directory: shared cards, journals and reminders under it are not seen, and new ones go under the directory");
            let hint = "`plur1bus memory workspace-key show` lists what is under which key";
            return (text, Some(hint.into()), false);
        }
        return (
            "the Node engine does not use the workspace keys".into(),
            None,
            false,
        );
    }
    if let Some(who) = found("earlier-key-found") {
        let text = format!("the store holds something of {who} under another workspace key, so none was written down");
        let hint = "`plur1bus memory workspace-key show`, then `set` the one to keep";
        return (text, Some(hint.into()), false);
    }
    if let Some(who) = found("cards-under-the-directory") {
        let text = format!("something of {who} lies under the directory and not under the workspace key that is kept, so it is not seen");
        let hint = "`plur1bus memory workspace-key show` lists what is under which key";
        return (text, Some(hint.into()), false);
    }
    if let Some(who) = agents(&state["findings"], |_| true) {
        let text =
            format!("the workspace keys of {who} could not be looked through or written down");
        let hint = "check space and rights of the memory store, then restart the core";
        return (text, Some(hint.into()), false);
    }
    let text = if state["file"] == "ok" {
        "the workspace keys and their notes agree"
    } else {
        "no agent keeps a workspace key yet"
    };
    (text.into(), None, false)
}

/// What to know before the engine is changed: the lines for stderr, none if nothing else than the engine changes hands.
pub(super) fn engine_change(layout: &Layout, before: &Value, after: &Value) -> Vec<String> {
    let (Ok(from), Ok(to)) = (selected(before), selected(after)) else {
        return Vec::new();
    };
    if from == to {
        return Vec::new();
    }
    match state(layout, before, Instant::now() + TIMEOUT) {
        State::Known(state) => change_lines(&state, to),
        State::Nothing | State::Unknown => Vec::new(),
    }
}

fn change_lines(state: &Value, to_rust: bool) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(who) = agents(&state["moved"], |it| it["captureOnWithNode"] == true) {
        if !to_rust {
            lines.push(format!("warning: automatic capture is switched off for {who} under the workspace key they keep. The Node engine does not know that key and would capture again. Switch it off once more first; the Rust engine then switches it off for both"));
        }
    }
    if let Some(who) = agents(&state["moved"], |_| true) {
        lines.push(format!("note: the workspace key of {who} is not that of the directory. Only the Rust engine knows it, so shared cards, journals and reminders that one engine writes for them are not seen by the other"));
    }
    let broken = state["file"] == "gone" || state["file"] == "unusable";
    if to_rust && (broken || agents(&state["refused"], |_| true).is_some()) {
        lines.push(format!("warning: the workspace keys are not in order, and the Rust engine will refuse the agents concerned. {REPAIR}"));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::super::firstaid::Status;
    use super::*;
    use serde_json::json;

    fn known(file: &str) -> Value {
        json!({"file": file, "refused": [], "findings": [], "moved": []})
    }

    /// The worst comes first, and nothing that counts is lost behind it.
    #[test]
    fn the_row_names_the_worst_and_what_to_do() {
        let mut state = known("ok");
        assert_eq!(row(state.clone(), true).status, Status::Ok);
        let found =
            |agent: &str, category: &str| json!({"agentId": agent, "category": category, "at": 1});
        for (category, step) in [
            ("search-incomplete", "restart the core"),
            ("not-recorded", "restart the core"),
            ("cards-under-the-directory", "workspace-key show"),
            ("earlier-key-found", "`set`"),
        ] {
            let findings = state["findings"].as_array_mut().unwrap();
            findings.push(found(category, category));
            let row = row(state.clone(), true);
            assert_eq!(row.status, Status::Warn, "{category}");
            assert!(row.summary.contains(category), "{}", row.summary);
            assert!(row.hint.unwrap().contains(step), "{category}");
        }
        for (reason, step) in [("conflict", "--share-with"), ("contradicted", "repair")] {
            let refused = state["refused"].as_array_mut().unwrap();
            refused.push(json!({"agentId": reason, "reason": reason}));
            let row = row(state.clone(), true);
            assert_eq!(row.status, Status::Fail);
            assert!(row.summary.contains(reason), "{}", row.summary);
            assert!(row.hint.unwrap().contains(step), "{reason}");
            assert_eq!(row.detail.unwrap(), state);
        }
        for file in ["gone", "unusable"] {
            state["file"] = file.into();
            let row = row(state.clone(), true);
            assert_eq!(row.status, Status::Fail);
            assert!(row.hint.unwrap().contains("repair"));
        }
    }

    /// The Node engine refuses nothing because of the file, and what the Rust engine found does not matter to it. That
    /// it would capture where that was switched off does.
    #[test]
    fn with_the_node_engine_only_its_own_side_counts() {
        let mut state = known("ok");
        state["findings"] = json!([{"agentId": "a", "category": "earlier-key-found", "at": 1}]);
        assert_eq!(row(state.clone(), false).status, Status::Ok);
        state["moved"] = json!([{"agentId": "a", "captureOnWithNode": false}]);
        let moved = row(state.clone(), false);
        assert_eq!(moved.status, Status::Warn);
        assert!(!moved.summary.contains("capture"), "{}", moved.summary);
        assert_eq!(row(state.clone(), true).status, Status::Warn);
        state["moved"][0]["captureOnWithNode"] = true.into();
        let captured = row(state, false);
        assert!(captured.summary.contains("capture"), "{}", captured.summary);
        assert_eq!(row(known("gone"), false).status, Status::Warn);
    }

    #[test]
    fn a_change_of_the_engine_says_what_the_other_one_will_not_see() {
        let mut state = known("ok");
        assert!(change_lines(&state, true).is_empty() && change_lines(&state, false).is_empty());
        state["moved"] = json!([{"agentId": "a", "captureOnWithNode": true},
            {"agentId": "b", "captureOnWithNode": false}]);
        let to_node = change_lines(&state, false);
        assert_eq!(to_node.len(), 2);
        assert!(to_node[0].starts_with("warning: automatic capture is switched off for a under"));
        assert!(to_node[1].starts_with("note: the workspace key of a, b is"));
        assert_eq!(change_lines(&state, true).len(), 1);
        let broken = change_lines(&known("unusable"), true);
        assert!(broken[0].contains("repair"), "{broken:?}");
        assert!(change_lines(&known("unusable"), false).is_empty());
    }
}
