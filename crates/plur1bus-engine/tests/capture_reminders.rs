//! The reminders recall puts into a prompt are taken out of a message as Node does it, unit by unit.
#![allow(clippy::unwrap_used, reason = "golden assertions")]
use plur1bus_engine::{
    capture::reminders,
    text::{
        js::JsString,
        json::{parse_json, TolerantJsonValue as Json},
    },
};

fn get<'a>(value: &'a Json, key: &str) -> &'a Json {
    let Json::Object(fields) = value else {
        return &Json::Null;
    };
    let field = fields.iter().find(|(name, _)| *name == JsString::from(key));
    field.map_or(&Json::Null, |(_, value)| value)
}

#[test]
fn an_injected_reminder_is_removed_as_in_node() {
    let golden = include_str!("fixtures/capture/golden/reminder-extraction.json");
    let golden = parse_json(golden).unwrap();
    let Json::Array(cases) = get(&golden, "stripped") else {
        unreachable!("the golden has no such section");
    };
    assert_eq!(cases.len(), 41);
    for case in cases {
        let (Json::String(text), Json::String(line)) = (get(case, "text"), get(case, "line"))
        else {
            unreachable!("the golden has no such case");
        };
        let left = reminders::strip_nudge(text).unwrap();
        assert_eq!(left.to_json(), line.to_utf8_lossy());
    }
}
