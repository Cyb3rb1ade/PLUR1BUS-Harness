//! Actual C4 continuation plans and preservation of persisted open state on known spans.
#![allow(clippy::unwrap_used, clippy::panic, reason = "fixture assertions")]
use plur1bus_engine::{
    contract::Cancel,
    neo::episode_state::{self, Options},
    text::{
        js::JsString,
        json::{parse_json, write_json, TolerantJsonValue as Json},
    },
};
fn field<'a>(v: &'a Json, name: &str) -> Option<&'a Json> {
    let Json::Object(fields) = v else { return None };
    fields
        .iter()
        .find(|(k, _)| k == &JsString::from(name))
        .map(|(_, v)| v)
}
fn at<'a>(v: &'a Json, name: &str) -> &'a Json {
    field(v, name).unwrap()
}
fn array(v: &Json) -> &[Json] {
    let Json::Array(v) = v else { panic!("array") };
    v
}
fn string(v: &Json) -> &JsString {
    let Json::String(v) = v else { panic!("string") };
    v
}
fn number(v: &Json) -> f64 {
    let Json::Number(v) = v else { panic!("number") };
    v.parse().unwrap()
}

#[test]
fn actual_open_episode_transitions_match_node_without_model_work() {
    let fixture = parse_json(include_str!(
        "fixtures/capture/golden/neo-episode-state.json"
    ))
    .unwrap();
    for case in array(at(&fixture, "cases")) {
        let input = at(case, "options");
        let ids = field(input, "episodedTurnIds")
            .map(array)
            .unwrap_or(&[])
            .iter()
            .map(|v| string(v).clone())
            .collect::<Vec<_>>();
        let allocated = array(at(case, "allocatedIds"));
        let mut cursor = 0;
        let names = at(input, "participantNames");
        let options = Options {
            now: string(at(case, "now")),
            workspace_key: string(at(input, "workspaceKey")),
            agent_id: string(at(input, "agentId")),
            session_key: string(at(input, "sessionKey")),
            participant_names: Some((string(at(names, "user")), string(at(names, "assistant")))),
            mood: field(input, "mood"),
            open_episode: field(input, "openEpisode"),
            episoded_turn_ids: &ids,
            max_gap_minutes: field(input, "maxGapMinutes").map_or(30., number),
            max_episode_turns: field(input, "maxEpisodeTurns").map_or(50, |v| number(v) as usize),
        };
        let actual = episode_state::extract(
            array(at(case, "turns")),
            &options,
            &mut || {
                let id = string(&allocated[cursor]).clone();
                cursor += 1;
                Ok(id)
            },
            &Cancel::never(),
        )
        .unwrap();
        if string(at(case, "name")).to_utf8_lossy() == "gap--100" {
            // Differs on purpose (ruling of 25 December 2026, `docs/engine-stores.md`, "Native
            // episode/checkpoint publication"): Node gives the ID of the open episode to a turn
            // from long before it, and one of the two is lost. Here that turn gets its own, and
            // the open episode stays as it is. Both results are checked.
            let node = at(case, "output");
            assert_eq!(
                (cursor, allocated.len(), array(at(node, "episodes")).len()),
                (1, 2, 2)
            );
            let open = at(input, "openEpisode");
            assert_eq!(at(node, "continuedId"), at(open, "id"));
            assert_eq!(at(&array(at(node, "episodes"))[0], "id"), at(open, "id"));
            let [own] = array(at(&actual, "episodes")) else {
                panic!("one episode")
            };
            assert_eq!(at(own, "id"), &allocated[0]);
            assert_eq!(array(at(own, "memoryIds")), [turn_id("turn-3")]);
            assert_eq!(at(&actual, "openEpisode"), open);
            assert_eq!(at(&actual, "continuedId"), &Json::Null);
            continue;
        }
        assert_eq!(
            write_json(&actual),
            write_json(at(case, "output")),
            "{}",
            write_json(at(case, "name"))
        );
        assert_eq!(cursor, allocated.len(), "UUID allocation order");
    }
}

fn turn_id(id: &str) -> Json {
    Json::String(JsString::from(id))
}
/// A message said this many minutes after noon.
fn said(name: &str, minutes: i64) -> Json {
    let time = 1_794_139_200_000 + minutes * 60_000;
    parse_json(&format!(
        r#"{{"id":"{name}","role":"user","content":"Fact {name}","createdAt":{time}}}"#
    ))
    .unwrap()
}
/// The episodes for `turns` beside an open one, as `(goes on, messages)`, and the messages of the
/// one that is open then.
fn beside(open: &[Json], turns: &[Json], now: i64) -> (Vec<(bool, Vec<String>)>, Vec<String>) {
    let now = chrono::DateTime::from_timestamp_millis(1_794_139_200_000 + now * 60_000).unwrap();
    let now = JsString::from(now.to_rfc3339().as_str());
    let (workspace, agent) = (JsString::from("workspace"), JsString::from("alpha"));
    let told: Vec<_> = open.iter().map(|t| string(at(t, "id")).clone()).collect();
    let list = Json::Array(open.to_vec());
    let end = write_json(at(open.last().unwrap(), "createdAt"));
    let state = format!(
        r#"{{"id":"open","revision":4,"endTime":{end},"turns":{}}}"#,
        write_json(&list)
    );
    let state = parse_json(&state).unwrap();
    let options = Options {
        now: &now,
        workspace_key: &workspace,
        agent_id: &agent,
        session_key: &agent,
        participant_names: None,
        mood: None,
        open_episode: Some(&state),
        episoded_turn_ids: &told,
        max_gap_minutes: 30.,
        max_episode_turns: 50,
    };
    let mut count = 0;
    let mut allocate = || {
        count += 1;
        Ok(JsString::from(format!("new-{count}").as_str()))
    };
    let result = episode_state::extract(turns, &options, &mut allocate, &Cancel::never()).unwrap();
    let texts = |ids: Vec<&Json>| -> Vec<String> {
        ids.into_iter()
            .map(|id| string(id).to_utf8_lossy())
            .collect()
    };
    let episodes = array(at(&result, "episodes")).iter().map(|row| {
        let goes_on = at(row, "id") == &turn_id("open");
        assert_eq!(field(row, "continued").is_some(), goes_on);
        assert_eq!(field(row, "revision").map(number), goes_on.then_some(5.));
        let ids = array(at(row, "memoryIds")).iter().collect();
        (goes_on, texts(ids))
    });
    let next = array(at(at(&result, "openEpisode"), "turns")).iter();
    let next = texts(next.map(|turn| at(turn, "id")).collect());
    (episodes.collect(), next)
}

/// The open episode goes on where its messages are, whatever comes before or after them.
#[test]
fn a_late_turn_gets_an_episode_of_its_own() {
    let open = [said("b1", 300), said("b2", 301)];
    let list = |names: &[&str]| -> Vec<String> { names.iter().map(|n| (*n).into()).collect() };
    let late = [said("a1", 0), said("a2", 1)];
    assert_eq!(
        beside(&open, &late, 302),
        (vec![(false, list(&["a1", "a2"]))], list(&["b1", "b2"]))
    );
    // Half an hour before is still the same conversation, a minute more is not.
    assert_eq!(
        beside(&open, &[said("a", 270)], 302),
        (
            vec![(true, list(&["a", "b1", "b2"]))],
            list(&["a", "b1", "b2"])
        )
    );
    assert_eq!(
        beside(&open, &[said("a", 269)], 302),
        (vec![(false, list(&["a"]))], list(&["b1", "b2"]))
    );
    // Both at once: the late one, one that goes on, and one long after.
    let both = [said("a", 0), said("b3", 302), said("c", 400)];
    assert_eq!(
        beside(&open, &both, 400),
        (
            vec![
                (false, list(&["a"])),
                (true, list(&["b1", "b2", "b3"])),
                (false, list(&["c"]))
            ],
            list(&["c"])
        )
    );
}

/// An episode that would lose messages to the cap does not go on.
#[test]
fn a_late_turn_never_parts_the_open_episode() {
    let open: Vec<_> = (0..49).map(|n| said(&format!("b{n}"), 100 + n)).collect();
    let late = [said("a1", 90), said("a2", 91)];
    let own = vec!["a1".to_owned(), "a2".to_owned()];
    assert_eq!(beside(&open, &late, 149), (vec![(false, own.clone())], own));
}

/// The clock was set back by more than half an hour. The episode from the time after now would
/// keep every turn apart from the next one.
#[test]
fn an_open_episode_from_after_now_does_not_stay_open() {
    let open = [said("b1", 300)];
    let list = |names: &[&str]| -> Vec<String> { names.iter().map(|n| (*n).into()).collect() };
    assert_eq!(
        beside(&open, &[said("c", 200)], 200),
        (vec![(false, list(&["c"]))], list(&["c"]))
    );
    assert_eq!(
        beside(&open, &[said("c", 280)], 280),
        (vec![(true, list(&["c", "b1"]))], list(&["c", "b1"]))
    );
}

#[test]
fn cancellation_and_id_allocation_failure_return_no_partial_plan() {
    let now = JsString::from("2026-11-08T12:00:00.000Z");
    let empty = JsString::from("");
    let turns = [parse_json(r#"{"id":"turn-one","role":"user","content":"Fact","createdAt":"2026-11-08T12:00:00.000Z"}"#).unwrap()];
    let options = Options {
        now: &now,
        workspace_key: &empty,
        agent_id: &empty,
        session_key: &empty,
        participant_names: None,
        mood: None,
        open_episode: None,
        episoded_turn_ids: &[],
        max_gap_minutes: 30.,
        max_episode_turns: 50,
    };
    let cancel = Cancel::never();
    cancel.cancel();
    let mut calls = 0;
    assert!(episode_state::extract(
        &turns,
        &options,
        &mut || {
            calls += 1;
            Ok(JsString::from("unused"))
        },
        &cancel
    )
    .is_err());
    assert_eq!(calls, 0);
    assert!(episode_state::extract(
        &turns,
        &options,
        &mut || { Err(plur1bus_engine::contract::StoreError::Unavailable.into()) },
        &Cancel::never()
    )
    .is_err());
    let cancel = Cancel::never();
    assert!(episode_state::extract(
        &turns,
        &options,
        &mut || {
            cancel.cancel();
            Ok(JsString::from("unused"))
        },
        &cancel
    )
    .is_err());
}
