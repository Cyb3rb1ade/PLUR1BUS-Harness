//! The row `memory.persons` of `1staid check`: persons of an old installation for whom shared cards or reminders wait
//! and of whom nobody has said whose they are (`memory person`). A one-shot of the engine binary counts them; it opens
//! the tables read-only and prints numbers only.
use super::firstaid::Check;
use super::firstaid_neo::store_base;
use crate::engine_process::selected;
use crate::paths::Layout;
use serde_json::Value;
use std::time::{Duration, Instant};

const PERSONS: &str = "memory.persons";
/// How long the one-shot may take, within the budget of the pass.
const TIMEOUT: Duration = Duration::from_millis(1500);

pub(super) fn check(layout: &Layout, deadline: Instant) -> Check {
    let config = plur1bus_config::read(&layout.config_path()).ok();
    let engine = config.as_ref().and_then(|config| selected(config).ok());
    let (Some(config), Some(true)) = (&config, engine) else {
        return Check::skip(
            PERSONS,
            "the Node engine is selected or the selection cannot be read",
        );
    };
    if !store_base(layout, config).is_dir() {
        return Check::ok(PERSONS, "there is no memory store yet");
    }
    let args = [
        "linked-person".as_ref(),
        "check".as_ref(),
        "--home".as_ref(),
        layout.home.as_os_str(),
    ];
    let deadline = deadline.min(Instant::now() + TIMEOUT);
    let answer = crate::engine_process::one_shot(&args, deadline);
    row(answer
        .filter(|answer| answer["ok"] == true)
        .map(|answer| answer["value"].clone()))
}

fn row(state: Option<Value>) -> Check {
    let Some(state) = state else {
        return Check::skip(
            PERSONS,
            "the persons of an old installation could not be counted",
        );
    };
    if state["unusable"] == true {
        return Check::warn(
            PERSONS,
            "control/linked-persons.json in the memory store cannot be used, so nobody finds what was shared with them in the old installation",
            Some(state),
            Some("stop the core, then `plur1bus memory person clear --apply` and set them again".into()),
        );
    }
    let count = |name: &str| state[name].as_u64().unwrap_or_default();
    let (persons, open) = (count("persons"), count("open"));
    if open > 0 {
        let summary = format!(
            "nobody has said whose {open} of {persons} person(s) of an old installation are: {} shared card(s) and {} reminder(s) wait",
            count("cards"),
            count("reminders")
        );
        let hint = "`plur1bus memory person show`; what is not yours to say can stay open";
        return Check::warn(PERSONS, summary, Some(state), Some(hint.into()));
    }
    let summary = if persons == 0 {
        "nothing waits for a person of an old installation".to_owned()
    } else {
        format!("{persons} person(s) of an old installation, each assigned")
    };
    Check {
        detail: Some(state),
        ..Check::ok(PERSONS, summary)
    }
}

#[cfg(test)]
mod tests {
    use super::super::firstaid::Status;
    use super::*;
    use serde_json::json;

    #[test]
    fn who_is_open_is_counted_and_a_failed_count_is_no_finding() {
        let state = |persons: u64, open: u64, unusable: bool| json!({"persons": persons, "open": open, "cards": 3, "reminders": 1, "unusable": unusable});
        let open = row(Some(state(2, 1, false)));
        assert_eq!(open.status, Status::Warn);
        assert!(
            open.summary.contains("1 of 2 person(s)"),
            "{}",
            open.summary
        );
        assert!(
            open.summary.contains("3 shared card(s) and 1 reminder(s)"),
            "{}",
            open.summary
        );
        assert_eq!(row(Some(state(2, 0, false))).status, Status::Ok);
        assert_eq!(row(Some(state(0, 0, false))).status, Status::Ok);
        assert_eq!(row(Some(state(2, 0, true))).status, Status::Warn);
        assert_eq!(row(None).status, Status::Skip);
    }
}
