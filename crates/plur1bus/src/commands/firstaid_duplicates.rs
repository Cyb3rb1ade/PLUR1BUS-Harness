//! The row `memory.duplicates` of `1staid check`: cards that more than one row of a table has under one ID, as an old
//! version of the plugin left them (docs/engine-stores.md, "More than one row under one ID"). A one-shot of the engine
//! binary finds them; it reads the tables, writes nothing and prints their number and IDs only.
use super::firstaid::Check;
use super::firstaid_neo::store_base;
use crate::engine_process::{one_shot, selected};
use crate::paths::Layout;
use serde_json::Value;
use std::time::{Duration, Instant};

const DUPLICATES: &str = "memory.duplicates";
/// How long the one-shot may take, within the budget of the pass.
const TIMEOUT: Duration = Duration::from_millis(1500);

pub(super) fn check(layout: &Layout, deadline: Instant) -> Check {
    let config = plur1bus_config::read(&layout.config_path()).ok();
    let engine = config.as_ref().and_then(|config| selected(config).ok());
    let (Some(config), Some(true)) = (&config, engine) else {
        return Check::skip(
            DUPLICATES,
            "the Node engine is selected or the selection cannot be read",
        );
    };
    let base = store_base(&config["engine"], layout);
    if !base.is_dir() {
        return Check::ok(DUPLICATES, "there is no memory store yet");
    }
    let args = [
        "duplicate-ids".as_ref(),
        "--root".as_ref(),
        base.as_os_str(),
    ];
    let deadline = deadline.min(Instant::now() + TIMEOUT);
    row(one_shot(&args, deadline))
}

fn row(found: Option<Value>) -> Check {
    match found.as_ref().and_then(|found| found["duplicateIds"].as_u64()) {
        None => Check::skip(DUPLICATES, "the cards could not be counted"),
        Some(0) => Check::ok(DUPLICATES, "every card is stored once"),
        Some(count) => Check::warn(
            DUPLICATES,
            format!("{count} card(s) are stored more than once under the same ID; the newest copy is read, and none can be changed"),
            found,
            Some("to change such a card, forget it (`plur1bus memory forget --agent <agent> <id>`), which removes every copy, and say it again; `plur1bus --json 1staid check` names the cards".into()),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::super::firstaid::Status;
    use super::row;
    use serde_json::json;

    #[test]
    fn a_doubled_card_is_reported_and_a_failed_count_is_no_finding() {
        let answer = json!({"duplicateIds":2,"cards":[{"id":"a","table":"alpha"},{"id":"b","table":"alpha"}]});
        let found = row(Some(answer.clone()));
        assert_eq!(found.status, Status::Warn);
        assert!(found.summary.starts_with("2 card"), "{}", found.summary);
        assert_eq!(found.detail, Some(answer));
        assert!(found.hint.is_some());
        let none = row(Some(json!({"duplicateIds":0,"cards":[]})));
        assert_eq!(none.status, Status::Ok);
        assert_eq!(row(None).status, Status::Skip);
        assert_eq!(row(Some(json!({}))).status, Status::Skip);
    }
}
