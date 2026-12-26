//! The row `memory.neo` of `1staid check`: whether the Rust engine can go on with its Neo journals and with captures that
//! are open. A one-shot of the engine binary looks at the files; the core need not run.
use super::firstaid::Check;
use crate::engine_process::selected;
use crate::paths::Layout;
use serde_json::Value;
use std::path::Path;
use std::time::{Duration, Instant};

const NEO: &str = "memory.neo";
/// How long the one-shot may take, within the budget of the pass.
const TIMEOUT: Duration = Duration::from_millis(1500);
const REPAIR: &str = "stop the core (`plur1bus daemon stop`) and put the file back from a backup; docs/engine-stores.md, \"A root is known by its ID\", says how without one";

pub(super) fn check(layout: &Layout, deadline: Instant) -> Check {
    let config = plur1bus_config::read(&layout.config_path()).ok();
    let engine = config.as_ref().and_then(|config| selected(config).ok());
    let (Some(config), Some(true)) = (&config, engine) else {
        return Check::skip(
            NEO,
            "the Node engine is selected or the selection cannot be read",
        );
    };
    let engine = &config["engine"];
    let base = ["baseDbPathOverride", "baseDbPath"]
        .iter()
        .find_map(|key| engine[key].as_str())
        .map_or_else(|| layout.state().join("lancedb"), Into::into);
    if !base.is_dir() {
        return Check::ok(NEO, "there is no memory store yet");
    }
    let neo = engine["neo"]["statePath"]
        .as_str()
        .filter(|path| !path.is_empty());
    let mut args = vec!["neo-check".as_ref(), "--root".as_ref(), base.as_os_str()];
    if let Some(neo) = neo {
        args.extend(["--neo".as_ref(), Path::new(neo).as_os_str()]);
    }
    let deadline = deadline.min(Instant::now() + TIMEOUT);
    row(crate::engine_process::one_shot(&args, deadline))
}

fn row(state: Option<Value>) -> Check {
    let Some(state) = state else {
        return Check::skip(NEO, "the state of Neo could not be read");
    };
    let fault = |key: &str, what: &str| {
        let how = match state[key].as_str()? {
            "root-id-missing" => "is gone",
            _ => "cannot be read",
        };
        Some(format!(
            "the ID of {what} (`root-id.json`) {how}: the engine refuses"
        ))
    };
    let faults: Vec<_> = [
        fault("root", "the Neo store")
            .map(|text| format!("{text} journals, episodes and embeddings")),
        fault("captures", "the open captures").map(|text| format!("{text} new messages")),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !faults.is_empty() {
        return Check::fail(NEO, faults.join("; "), Some(state), Some(REPAIR.into()));
    }
    if state["cutOff"].as_u64() > Some(0) {
        let text = "a decision about a memory was cut off and is not finished yet; until then nothing is recorded in Neo there";
        let hint = "it is finished at the next start or with the next message; if it stays, look at `workspace-keys` above and at `engine.status.degraded` in the log";
        return Check::warn(NEO, text, Some(state), Some(hint.into()));
    }
    if let Some(text) = standing(&state) {
        let hint = "what waits is taken up at the next start of the engine and by itself; if it stays, look at `capture` and `neo` in the engine's log. What was set aside is kept for seven days and then removed";
        return Check::warn(NEO, text, Some(state), Some(hint.into()));
    }
    if let Some(text) = nearly_full(&state) {
        let hint = "the daily consolidation job shortens the journals; look at `plur1bus jobs` whether it runs. A full journal takes no further message; those are then set aside for seven days";
        return Check::warn(NEO, text, Some(state), Some(hint.into()));
    }
    if let Some(count @ 1..) = state["givenUp"].as_u64() {
        let text = format!("{count} decision(s) about a memory were cut off and could not be finished in the last seven days; the entries are as they were");
        let hint = "decide again under Memory > Curation if the entry is still listed";
        return Check::warn(NEO, text, Some(state), Some(hint.into()));
    }
    Check::ok(NEO, "Neo and the open captures know their store")
}

/// Which journals are nearly full.
fn nearly_full(state: &Value) -> Option<String> {
    let journals = state["nearlyFull"]
        .as_array()
        .filter(|all| !all.is_empty())?;
    let told: Vec<_> = journals
        .iter()
        .take(5)
        .map(|journal| {
            let name = journal["journal"].as_str().unwrap_or("?");
            let agent = journal["agent"].as_str().unwrap_or("an agent");
            format!("{name} of {agent}")
        })
        .collect();
    Some(format!(
        "{} Neo journal(s) are nearly full: {}",
        journals.len(),
        told.join(", ")
    ))
}

/// Which agents' Neo does not go on, and why.
fn standing(state: &Value) -> Option<String> {
    let agents = state["standing"].as_array().filter(|all| !all.is_empty())?;
    let told: Vec<_> = agents
        .iter()
        .take(5)
        .map(|agent| {
            let mut why = Vec::new();
            if let Some(count @ 1..) = agent["waiting"].as_u64() {
                why.push(format!("{count} message(s) wait to be finished"));
            }
            for (reason, count) in agent["setAside"].as_object().into_iter().flatten() {
                why.push(format!("{count} message(s) set aside ({reason})"));
            }
            for plan in agent["plans"].as_array().into_iter().flatten() {
                why.push(format!(
                    "a prepared {} step is open",
                    plan.as_str().unwrap_or("Neo")
                ));
            }
            let since = agent["sinceMs"].as_u64();
            let since = since.map_or_else(String::new, |at| {
                format!(", since {}", crate::ext::iso8601(at))
            });
            let name = agent["agent"].as_str().unwrap_or("?");
            format!("{name}: {}{since}", why.join(", "))
        })
        .collect();
    let more = agents.len() - told.len();
    let more = if more > 0 {
        format!(" and {more} more")
    } else {
        String::new()
    };
    Some(format!(
        "Neo does not go on for {} agent(s): {}{more}",
        agents.len(),
        told.join("; ")
    ))
}

#[cfg(test)]
mod tests {
    use super::super::firstaid::Status;
    use super::*;
    use serde_json::json;

    fn of(root: Value, captures: Value, cut_off: u64, given_up: u64) -> Check {
        row(Some(
            json!({"root":root,"captures":captures,"cutOff":cut_off,"givenUp":given_up}),
        ))
    }

    #[test]
    fn the_worst_state_is_told_and_a_check_that_failed_is_no_finding() {
        assert_eq!(row(None).status, Status::Skip);
        assert_eq!(of(Value::Null, Value::Null, 0, 0).status, Status::Ok);
        let given_up = of(Value::Null, Value::Null, 0, 2);
        assert_eq!(given_up.status, Status::Warn);
        assert!(given_up.summary.starts_with("2 "), "{}", given_up.summary);
        let cut_off = of(Value::Null, Value::Null, 1, 2);
        assert_eq!(cut_off.status, Status::Warn);
        assert!(cut_off.summary.contains("cut off and is not finished"));
        let mut still = json!({"root":null,"captures":null,"cutOff":0,"givenUp":2,"standing":[
            {"agent":"bernd","waiting":6,"setAside":{"recovery-exhausted":2},"plans":["embedding"],
                "sinceMs":1_798_265_688_558_i64}]});
        let told = row(Some(still.clone()));
        assert_eq!(told.status, Status::Warn);
        assert_eq!(
            told.summary,
            "Neo does not go on for 1 agent(s): bernd: 6 message(s) wait to be finished, 2 message(s) set \
             aside (recovery-exhausted), a prepared embedding step is open, since 2026-12-26T06:14:48.558Z"
        );
        assert!(told.hint.is_some());
        still["standing"] = json!([]);
        still["nearlyFull"] = json!([{"agent":"bernd","journal":"turn-journal.jsonl"}]);
        let full = row(Some(still.clone()));
        assert_eq!(full.status, Status::Warn);
        assert_eq!(
            full.summary,
            "1 Neo journal(s) are nearly full: turn-journal.jsonl of bernd"
        );
        still["nearlyFull"] = json!([]);
        assert!(row(Some(still)).summary.starts_with("2 "));
        let lost = of(json!("root-id-missing"), json!("root-id-damaged"), 1, 2);
        assert_eq!(lost.status, Status::Fail);
        assert!(lost.summary.contains("is gone"), "{}", lost.summary);
        assert!(lost.summary.contains("cannot be read"), "{}", lost.summary);
        assert!(lost.hint.is_some());
    }
}
