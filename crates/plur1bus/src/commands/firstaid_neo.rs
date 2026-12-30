//! The row `memory.neo` of `1staid check`: whether the Rust engine can go on with its Neo journals and with captures that
//! are open. A one-shot of the engine binary looks at the files; the core need not run.
use super::firstaid::Check;
use crate::engine_process::selected;
use crate::paths::Layout;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const NEO: &str = "memory.neo";
/// How long the one-shot may take, within the budget of the pass.
const TIMEOUT: Duration = Duration::from_millis(1500);
const REPAIR: &str = "stop the core (`plur1bus daemon stop`) and put the file back from a backup; docs/engine-stores.md, \"A root is known by its ID\", says how without one";

/// Where the engine keeps its tables, from the `engine` part of the configuration.
pub(super) fn store_base(engine: &Value, layout: &Layout) -> PathBuf {
    ["baseDbPathOverride", "baseDbPath"]
        .iter()
        .find_map(|key| engine[key].as_str())
        .map_or_else(|| layout.state().join("lancedb"), Into::into)
}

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
    let base = store_base(engine, layout);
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
    if let Some(count @ 1..) = state["givenUp"].as_u64() {
        let text = format!("{count} decision(s) about a memory were cut off and could not be finished in the last seven days; the entries are as they were");
        let hint = "decide again under Memory > Curation if the entry is still listed";
        return Check::warn(NEO, text, Some(state), Some(hint.into()));
    }
    Check::ok(NEO, "Neo and the open captures know their store")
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
        let lost = of(json!("root-id-missing"), json!("root-id-damaged"), 1, 2);
        assert_eq!(lost.status, Status::Fail);
        assert!(lost.summary.contains("is gone"), "{}", lost.summary);
        assert!(lost.summary.contains("cannot be read"), "{}", lost.summary);
        assert!(lost.hint.is_some());
    }
}
