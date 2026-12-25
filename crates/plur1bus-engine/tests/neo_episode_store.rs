//! Native capture journals over real files: authority, replay and interrupted publication.
#![allow(clippy::unwrap_used, clippy::panic, reason = "fixture assertions")]
#[path = "recall_support.rs"]
mod support;
use plur1bus_engine::{
    capture::shared_scope::CapturePolicy,
    context::{harness_user_principal, RequestContext},
    contract::{Cancel, EngineError, TurnRecord},
    neo::{
        episode_store::EpisodeStore, merged::Layout, session_store::SessionStore,
        turn_batch::MessageMetadata,
    },
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

#[path = "support/neo_episode.rs"]
mod fixtures;
use fixtures::*;
#[test]
fn continuation_commits_episodes_and_session_state_together() {
    let mut f = setup();
    let all = f.turn.messages.clone();
    f.turn.messages.truncate(3);
    assert_eq!(
        f.journal
            .process(&f.turn, &f.context, &Cancel::never())
            .unwrap(),
        1
    );
    let first = rows(&f.directory, "episodes.jsonl");
    f.host.time.fetch_add(60_000, Ordering::SeqCst);
    f.turn.messages = all;
    assert_eq!(
        f.journal
            .process(&f.turn, &f.context, &Cancel::never())
            .unwrap(),
        1
    );
    let episodes = rows(&f.directory, "episodes.jsonl");
    assert_eq!(episodes.len(), 2);
    assert_eq!(episodes[1]["id"], first[0]["id"]);
    assert_eq!(episodes[1]["revision"], 1);
    assert_eq!(episodes[1]["memoryIds"].as_array().unwrap().len(), 5);
    let turns = rows(&f.directory, "turn-journal.jsonl");
    for id in episodes[1]["memoryIds"].as_array().unwrap() {
        assert!(turns.iter().any(|row| &row["id"] == id));
    }
    assert_eq!(episodes[1]["ownerUserId"], f.context.owner_user_id);
    assert_eq!(episodes[1]["visibility"]["scope"], "agent_private");
    assert_eq!(
        f.journal
            .process(&f.turn, &f.context, &Cancel::never())
            .unwrap(),
        0
    );
    assert_eq!(rows(&f.directory, "episodes.jsonl"), episodes);
    let checkpoint = SessionStore::open(f.root.path(), f.host.clone()).unwrap();
    assert_eq!(
        checkpoint
            .read(
                &f.turn.principal,
                &f.turn.agent,
                &plur1bus_engine::text::js::JsString::from("stable-session"),
                &Cancel::never()
            )
            .unwrap()
            .count,
        5.
    );
}

#[test]
fn host_tool_metadata_survives_journal_to_episode_and_repeat_processing() {
    use plur1bus_engine::{
        contract::{Message, MessageRole},
        neo::turn_batch::MessageMetadata,
    };

    let mut f = setup();
    f.turn.messages.insert(
        2,
        Message {
            role: MessageRole::Tool,
            content: "Found three calendar items.".into(),
        },
    );
    let mut metadata = vec![MessageMetadata::default(); f.turn.messages.len()];
    metadata[2] = MessageMetadata {
        timestamp_ms: Some(1_794_139_203_000),
        tool_name: Some("calendar".into()),
        tool_call_id: Some("tool-1".into()),
        is_error: false,
    };
    let run = || {
        f.journal
            .process_host_messages(&f.turn, &f.context, &metadata, &Cancel::never())
    };
    assert_eq!(run().unwrap(), 1);
    let turns = rows(&f.directory, "turn-journal.jsonl");
    let tool = &turns[2];
    assert_eq!(tool["role"], "tool");
    assert_eq!(tool["visibility"]["scope"], "agent_private");
    assert_eq!(tool["origin"]["sourceToolCallIds"], json!(["tool-1"]));
    assert_eq!(tool["ownerUserId"], f.context.owner_user_id);
    let episode = rows(&f.directory, "episodes.jsonl").pop().unwrap();
    assert!(episode["memoryIds"]
        .as_array()
        .unwrap()
        .contains(&tool["id"]));
    assert_eq!(run().unwrap(), 0);
    assert_eq!(rows(&f.directory, "turn-journal.jsonl"), turns);
}
#[test]
fn interrupted_episode_publication_does_not_advance_and_recovers_once() {
    let f = setup();
    f.policy.stop_after_first.store(true, Ordering::SeqCst);
    assert!(f
        .journal
        .process(&f.turn, &f.context, &Cancel::never())
        .is_err());
    assert_eq!(rows(&f.directory, "episodes.jsonl").len(), 1);
    let checkpoint = SessionStore::open(f.root.path(), f.host.clone()).unwrap();
    let key = plur1bus_engine::text::js::JsString::from("stable-session");
    assert_eq!(
        checkpoint
            .read(&f.turn.principal, &f.turn.agent, &key, &Cancel::never())
            .unwrap()
            .count,
        0.
    );
    f.policy.stop_after_first.store(false, Ordering::SeqCst);
    f.policy.allowed.store(true, Ordering::SeqCst);
    f.journal
        .process(&f.turn, &f.context, &Cancel::never())
        .unwrap();
    assert_eq!(rows(&f.directory, "episodes.jsonl").len(), 1);
    assert_eq!(
        checkpoint
            .read(&f.turn.principal, &f.turn.agent, &key, &Cancel::never())
            .unwrap()
            .count,
        5.
    );
}
#[test]
fn separate_sessions_never_continue_each_others_episode() {
    let mut f = setup();
    f.journal
        .process(&f.turn, &f.context, &Cancel::never())
        .unwrap();
    f.turn.session_key = Some("another-session".into());
    f.journal
        .process(&f.turn, &f.context, &Cancel::never())
        .unwrap();
    let episodes = rows(&f.directory, "episodes.jsonl");
    assert_eq!(episodes.len(), 2);
    assert_ne!(episodes[0]["id"], episodes[1]["id"]);
    assert!(!episodes[1]["continued"].as_bool().unwrap_or(false));
}
#[test]
fn changed_source_after_interruption_cannot_be_acknowledged() {
    let f = setup();
    f.policy.stop_after_first.store(true, Ordering::SeqCst);
    assert!(f
        .journal
        .process(&f.turn, &f.context, &Cancel::never())
        .is_err());
    let checkpoint = native_file(&f.directory, "native-episode-pending-");
    let pending = fs::read(&checkpoint).unwrap();
    let mut source = rows(&f.directory, "turn-journal.jsonl");
    source[0]["content"] = json!("changed after planning");
    fs::write(
        f.directory.join("turn-journal.jsonl"),
        source.iter().map(|r| format!("{r}\n")).collect::<String>(),
    )
    .unwrap();
    f.policy.stop_after_first.store(false, Ordering::SeqCst);
    f.policy.allowed.store(true, Ordering::SeqCst);
    assert!(f
        .journal
        .process(&f.turn, &f.context, &Cancel::never())
        .is_err());
    assert_eq!(fs::read(checkpoint).unwrap(), pending);
    let state = SessionStore::open(f.root.path(), f.host).unwrap();
    assert_eq!(
        state
            .read(
                &f.turn.principal,
                &f.turn.agent,
                &plur1bus_engine::text::js::JsString::from("stable-session"),
                &Cancel::never()
            )
            .unwrap()
            .count,
        0.
    );
}
#[test]
fn repeated_content_ids_match_full_journal_and_incognito_writes_nothing() {
    let mut f = setup();
    f.turn.incognito = true;
    assert_eq!(
        f.journal
            .process(&f.turn, &f.context, &Cancel::never())
            .unwrap(),
        0
    );
    assert!(!f.directory.exists());
    f.turn.incognito = false;
    let message = f.turn.messages[0].clone();
    f.turn.messages = vec![message.clone()];
    f.journal
        .process(&f.turn, &f.context, &Cancel::never())
        .unwrap();
    f.turn.messages = vec![message.clone(), message.clone(), message];
    f.journal
        .process(&f.turn, &f.context, &Cancel::never())
        .unwrap();
    let episodes = rows(&f.directory, "episodes.jsonl");
    let turns = rows(&f.directory, "turn-journal.jsonl");
    assert_eq!(
        episodes[1]["memoryIds"],
        json!(turns.iter().map(|r| &r["id"]).collect::<Vec<_>>())
    );
    assert_eq!(turns.len(), 3);
    assert_ne!(turns[0]["id"], turns[2]["id"]);
}
/// What each run said, in a session that goes on.
fn said(f: &Fixture, run: &str, messages: &[(&str, &str)]) -> TurnRecord {
    let mut turn = serde_json::to_value(&f.turn).unwrap();
    turn["runId"] = json!(run);
    turn["messages"] = messages
        .iter()
        .map(|(role, content)| json!({"role":role,"content":content}))
        .collect();
    serde_json::from_value(turn).unwrap()
}
/// The latest revision of each episode, as the messages it tells of.
fn told(f: &Fixture) -> Vec<Vec<String>> {
    let turns = rows(&f.directory, "turn-journal.jsonl");
    let content = |id: &Value| {
        let row = turns.iter().find(|row| row["id"] == *id).unwrap();
        row["content"].as_str().unwrap().to_owned()
    };
    let mut latest: Vec<Value> = Vec::new();
    for row in rows(&f.directory, "episodes.jsonl") {
        latest.retain(|old| old["id"] != row["id"]);
        latest.push(row);
    }
    let ids = |row: &Value| {
        row["memoryIds"]
            .as_array()
            .unwrap()
            .iter()
            .map(content)
            .collect()
    };
    latest.iter().map(ids).collect()
}
const TALK: [[(&str, &str); 2]; 3] = [
    [
        ("user", "Which labels do the finished parcels get?"),
        ("assistant", "The finished parcels get green labels."),
    ],
    [
        ("user", "And the open ones on the second shelf?"),
        ("assistant", "The open ones get yellow labels."),
    ],
    [
        ("user", "Then order both colours for the archive."),
        ("assistant", "Both colours are ordered."),
    ],
];
fn all(talk: &[[(&str, &str); 2]]) -> Vec<String> {
    let messages = talk.iter().flatten();
    messages.map(|(_, text)| (*text).to_owned()).collect()
}

/// A host sends only what was said in the run, one that has as many messages as the one before.
/// An earlier run that comes once more changes nothing.
#[test]
fn turns_of_the_same_length_are_all_told() {
    let f = setup();
    for (n, talk) in TALK.iter().enumerate() {
        let turn = said(&f, &format!("run-{n}"), talk);
        f.journal
            .process(&turn, &f.context, &Cancel::never())
            .unwrap();
        assert_eq!(told(&f), [all(&TALK[..=n])]);
    }
    // Not even the state of the session is written again.
    let state = || fs::read(native_file(&f.directory, "native-hook-state-")).unwrap();
    let before = (
        fs::read(f.directory.join("episodes.jsonl")).unwrap(),
        state(),
    );
    f.host.time.fetch_add(60_000, Ordering::SeqCst);
    for n in [2, 0, 1] {
        let turn = said(&f, &format!("run-{n}"), &TALK[n]);
        f.journal
            .process(&turn, &f.context, &Cancel::never())
            .unwrap();
    }
    let after = (
        fs::read(f.directory.join("episodes.jsonl")).unwrap(),
        state(),
    );
    assert_eq!(after, before);
    assert_eq!(rows(&f.directory, "turn-journal.jsonl").len(), 6);
}

/// A longer run used to lose as many of its messages as the one before had.
#[test]
fn a_longer_turn_is_told_from_its_beginning() {
    let f = setup();
    let first = said(&f, "run-0", &TALK[0]);
    let second = said(&f, "run-1", &TALK[1..].concat());
    for turn in [first, second] {
        f.journal
            .process(&turn, &f.context, &Cancel::never())
            .unwrap();
    }
    assert_eq!(told(&f), [all(&TALK)]);
}

/// Another host sends the whole conversation each time, or what is left of it after it was
/// shortened. Only what the run added is new.
#[test]
fn a_host_that_sends_the_whole_conversation_has_nothing_told_twice() {
    let f = setup();
    let whole = TALK.concat();
    for (run, messages) in [
        ("run-0", &whole[..2]),
        ("run-1", &whole[..4]),
        ("run-2", &whole[2..]),
    ] {
        let turn = said(&f, run, messages);
        f.journal
            .process(&turn, &f.context, &Cancel::never())
            .unwrap();
    }
    assert_eq!(told(&f), [all(&TALK)]);
    assert_eq!(rows(&f.directory, "turn-journal.jsonl").len(), 6);
}

/// The state of a session knows 2000 told messages. In a long conversation that comes as a whole
/// each time, a closed episode still tells of the first ones, and those take no place of a later
/// one.
#[test]
fn a_message_only_an_episode_knows_takes_no_place_in_the_session_state() {
    let f = setup();
    let whole = TALK.concat();
    let tell = |end: usize| {
        let mut turn = said(&f, "run", &whole[..end]);
        turn.run_id = None;
        f.journal
            .process(&turn, &f.context, &Cancel::never())
            .unwrap();
    };
    tell(2);
    let path = native_file(&f.directory, "native-hook-state-");
    let state = || fs::read_to_string(&path).unwrap();
    let known = || {
        let state: Value = serde_json::from_str(&state()).unwrap();
        let sessions = state["agentEnd"]["episodeSessions"].as_object().unwrap();
        assert_eq!(sessions.len(), 1);
        let session = sessions.values().next().unwrap();
        session["episodedTurnIds"].clone()
    };
    let later: Vec<_> = (0..2000).map(|n| format!("turn_later_{n}")).collect();
    let field = |ids: &Value| format!("\"episodedTurnIds\":{ids}");
    let long = state().replacen(&field(&known()), &field(&json!(later)), 1);
    fs::write(&path, long).unwrap();
    assert_eq!(known(), json!(later));
    f.host.time.fetch_add(5 * 3_600_000, Ordering::SeqCst);
    tell(4);
    assert_eq!(told(&f), [all(&TALK[..1]), all(&TALK[1..2])]);
    let turns = rows(&f.directory, "turn-journal.jsonl");
    let mut expected: Vec<_> = later[2..].iter().map(|id| json!(id)).collect();
    expected.extend(turns[2..].iter().map(|row| row["id"].clone()));
    assert_eq!(known(), json!(expected));
}

/// The cap of the journal takes the oldest rows and keeps what tells them from new ones.
fn cap(f: &Fixture, count: usize) {
    let path = f.directory.join("turn-journal.jsonl");
    let mut taken = rows(&f.directory, "turn-journal.jsonl");
    let left = taken.split_off(count);
    let left: String = left.iter().map(|row| format!("{row}\n")).collect();
    fs::write(path, left).unwrap();
    for row in &mut taken {
        let keep = [
            "id",
            "ownerUserId",
            "agentId",
            "workspaceKey",
            "scope",
            "visibility",
        ];
        let keep = [
            &keep[..],
            &[
                "origin",
                "normalizedStatement",
                "createdAt",
                "captureContext",
            ],
        ];
        let keep = keep.concat();
        row.as_object_mut()
            .unwrap()
            .retain(|key, _| keep.contains(&key.as_str()));
    }
    let history = json!({"version":"1","records":[taken,[],[],[],[]]});
    fs::write(
        f.directory.join("native-append-history.json"),
        format!("{history}\n"),
    )
    .unwrap();
}

/// The person has the session open for days: messages of earlier runs are not told again when
/// their episode is long closed, whether the host names its runs or not.
#[test]
fn an_earlier_message_does_not_open_a_new_episode() {
    for named in [true, false] {
        let f = setup();
        let whole = TALK.concat();
        for (n, end) in [2, 4, 6].into_iter().enumerate() {
            if n == 2 {
                cap(&f, 2);
            }
            f.host.time.fetch_add(5 * 3_600_000, Ordering::SeqCst);
            let mut turn = said(&f, &format!("run-{n}"), &whole[..end]);
            turn.run_id = turn.run_id.filter(|_| named);
            f.journal
                .process(&turn, &f.context, &Cancel::never())
                .unwrap();
        }
        let episodes = rows(&f.directory, "episodes.jsonl");
        assert_eq!(episodes.len(), 3);
        for episode in episodes {
            assert_eq!(episode["memoryIds"].as_array().unwrap().len(), 2);
        }
        let path = f.directory.join("turn-journal.jsonl");
        assert_eq!(fs::read_to_string(path).unwrap().lines().count(), 4);
    }
}

/// What was left out before is not made up for: an earlier run is in the journal and in no
/// episode, and the host sends it along.
#[test]
fn an_earlier_run_without_an_episode_is_left_alone() {
    let f = setup();
    let whole = TALK.concat();
    let cancel = Cancel::never();
    let first = said(&f, "run-0", &whole[..2]);
    f.journal.record(&first, &f.context, &cancel).unwrap();
    f.journal
        .process(&said(&f, "run-1", &whole[..4]), &f.context, &cancel)
        .unwrap();
    assert_eq!(rows(&f.directory, "turn-journal.jsonl").len(), 4);
    assert_eq!(told(&f), [all(&TALK[1..2])]);
}

/// A run whose messages were said at these times.
fn at(f: &Fixture, run: &str, messages: &[(&str, &str)], times: &[i64]) {
    heard(&f.journal, &f.context, &said(f, run, messages), times);
}
fn heard(journal: &EpisodeStore, context: &RequestContext, turn: &TurnRecord, times: &[i64]) {
    let metadata: Vec<_> = times
        .iter()
        .map(|time| MessageMetadata {
            timestamp_ms: Some(1_794_000_000_000 + time),
            ..MessageMetadata::default()
        })
        .collect();
    journal
        .process_host_messages(turn, context, &metadata, &Cancel::never())
        .unwrap();
}
/// The journal as IDs and texts.
fn written(f: &Fixture) -> Vec<(String, String)> {
    let text = |row: &Value, key: &str| row[key].as_str().unwrap().to_owned();
    rows(&f.directory, "turn-journal.jsonl")
        .iter()
        .map(|row| (text(row, "id"), text(row, "content")))
        .collect()
}
const OK: [[(&str, &str); 2]; 3] = [
    [("user", "ok"), ("assistant", "Then I order the parcels.")],
    [
        ("user", "ok"),
        ("assistant", "Then I clear the second shelf."),
    ],
    [("user", "ok"), ("assistant", "Then I send the list.")],
];

/// The same word in a later run is another message, and it gets the ID it has for a host that
/// sends the whole conversation at once.
#[test]
fn the_same_words_later_are_another_message() {
    let f = setup();
    for (n, talk) in OK.iter().enumerate() {
        let time = n as i64 * 60_000;
        at(&f, &format!("run-{n}"), talk, &[time, time + 1000]);
    }
    assert_eq!(told(&f), [all(&OK)]);
    let turns = written(&f);
    assert_eq!(turns.len(), 6);
    let whole = setup();
    let mut turn = said(&whole, "run", &OK.concat());
    // IDs name the workspace, which is another directory here.
    turn.principal
        .workspace
        .clone_from(&f.turn.principal.workspace);
    let known = whole.root.path().join("workspaces");
    assert!(!known.exists());
    let journal = EpisodeStore::open(
        whole.root.path(),
        f.host.clone(),
        f.policy.clone(),
        Arc::new(plur1bus_engine::capture::emotion_pool::EmotionalPool::new(
            f.host.clone(),
            json!({}),
        )),
    )
    .unwrap();
    journal
        .process(&turn, &f.context, &Cancel::never())
        .unwrap();
    let directory = known.join(Layout::for_key(&f.context.workspace_key).canonical);
    let ids: Vec<_> = rows(&directory, "turn-journal.jsonl")
        .iter()
        .map(|row| row["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        turns.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>(),
        ids
    );
}

/// A run that comes again has the times it had. No order and no restart makes a second row.
#[test]
fn a_run_that_comes_again_is_known_by_its_times() {
    let f = setup();
    let times = [[0, 1000], [60_000, 61_000], [120_000, 121_000]];
    for n in 0..3 {
        at(&f, &format!("run-{n}"), &OK[n], &times[n]);
    }
    let (turns, episodes) = (written(&f), told(&f));
    let mood =
        plur1bus_engine::capture::emotion_pool::EmotionalPool::new(f.host.clone(), json!({}));
    let again = EpisodeStore::open(
        f.root.path(),
        f.host.clone(),
        f.policy.clone(),
        Arc::new(mood),
    );
    let again = again.unwrap();
    for n in [2, 0, 1, 1] {
        heard(
            &again,
            &f.context,
            &said(&f, &format!("run-{n}"), &OK[n]),
            &times[n],
        );
        assert_eq!(written(&f), turns);
    }
    assert_eq!(told(&f), episodes);
}

/// The whole conversation each time, with the times: earlier messages are known by them, also
/// if the beginning is left out.
#[test]
fn a_whole_conversation_with_times_is_written_once() {
    let f = setup();
    let whole = OK.concat();
    let times = [0, 1000, 60_000, 61_000, 120_000, 121_000];
    at(&f, "run-0", &whole[..2], &times[..2]);
    at(&f, "run-1", &whole[..4], &times[..4]);
    at(&f, "run-2", &whole[2..], &times[2..]);
    assert_eq!(told(&f), [all(&OK)]);
    assert_eq!(written(&f).len(), 6);
}

/// The cap of the journal has taken the first row. Its time is still known, so a later message
/// gets an ID of its own, the episode finds it, and the first run that comes again is known. A
/// history from before times were kept leaves a doubt.
#[test]
fn the_cap_of_the_journal_does_not_change_which_message_it_is() {
    for times_kept in [true, false] {
        let f = setup();
        let hour = 3_600_000;
        at(&f, "run-0", &OK[0], &[0, 1000]);
        at(&f, "run-1", &OK[1], &[5 * hour, 5 * hour + 1000]);
        cap(&f, 2);
        if !times_kept {
            let path = f.directory.join("native-append-history.json");
            let text = fs::read_to_string(&path).unwrap();
            fs::write(&path, text.replace("\"createdAt\"", "\"unknown\"")).unwrap();
        }
        at(&f, "run-2", &OK[2], &[10 * hour, 10 * hour + 1000]);
        at(&f, "run-0", &OK[0], &[0, 1000]);
        let turns = written(&f);
        assert_eq!(turns.len(), if times_kept { 4 } else { 3 });
        let last = rows(&f.directory, "episodes.jsonl").pop().unwrap();
        let expected: Vec<_> = turns[2..].iter().map(|(id, _)| id).collect();
        assert_eq!(last["memoryIds"], json!(expected));
    }
}

/// Without a doubt only: a message without a time, with an earlier or the same one, or of a run
/// that has these words already is taken for the known one.
#[test]
fn in_doubt_the_same_words_are_the_known_message() {
    let f = setup();
    at(&f, "run-0", &OK[0], &[60_000, 61_000]);
    let first = written(&f);
    let word = &OK[0][..1];
    at(&f, "run-1", word, &[60_000]);
    at(&f, "run-2", word, &[1000]);
    at(&f, "run-0", word, &[90_000]);
    f.journal
        .process(&said(&f, "run-3", word), &f.context, &Cancel::never())
        .unwrap();
    assert_eq!(written(&f), first);
    at(&f, "run-4", word, &[90_000]);
    assert_eq!(written(&f).len(), 3);
}

/// Within a run each message counts, also with one time for all of them, and once only.
#[test]
fn the_same_words_twice_in_one_run_are_two_messages() {
    let f = setup();
    let twice = [
        ("user", "ok"),
        ("assistant", "Then I order."),
        ("user", "ok"),
    ];
    for _ in 0..2 {
        at(&f, "run-0", &twice, &[0, 0, 0]);
        assert_eq!(written(&f).len(), 3);
    }
    let later = 60_000;
    for _ in 0..2 {
        at(&f, "run-1", &twice, &[later, later, later]);
        assert_eq!(written(&f).len(), 6);
    }
}

/// Two people say the same in one session, and then one of them again (#1074).
#[test]
fn the_same_words_of_two_people_stay_apart_when_they_are_repeated() {
    let f = setup();
    let person = |name: &str| {
        let mut turn = turn(f.root.path(), name);
        turn.messages = said(&f, "x", &[("user", "ok")]).messages;
        let context = RequestContext::build(&turn.principal, &turn.agent, f.host.as_ref()).unwrap();
        (turn, context)
    };
    let people = [person("one"), person("two")];
    let say = |who: usize, run: &str, time: i64| {
        let (mut turn, context) = people[who].clone();
        turn.run_id = Some(run.into());
        heard(&f.journal, &context, &turn, &[time]);
    };
    let talk = [
        (0, "a", 0),
        (1, "b", 1000),
        (0, "c", 2000),
        (1, "d", 3000),
        (0, "e", 4000),
    ];
    for (count, (who, run, time)) in talk.into_iter().enumerate() {
        say(who, run, time);
        let turns = rows(&f.directory, "turn-journal.jsonl");
        assert_eq!(turns.len(), count + 1);
        assert_eq!(
            turns[count]["ownerUserId"],
            json!(people[who].1.owner_user_id)
        );
    }
    let turns = written(&f);
    let mut ids: Vec<_> = turns.iter().map(|(id, _)| id).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 5);
    for (who, run, time) in talk {
        say(who, run, time);
    }
    assert_eq!(written(&f), turns);
}

/// No later line of an episode has fewer messages than the one before.
fn nothing_lost(f: &Fixture) {
    let mut known = std::collections::BTreeMap::<String, Vec<Value>>::new();
    for row in rows(&f.directory, "episodes.jsonl") {
        let ids = row["memoryIds"].as_array().unwrap().clone();
        let before = known.insert(row["id"].as_str().unwrap().to_owned(), ids.clone());
        assert!(before.unwrap_or_default().iter().all(|id| ids.contains(id)));
    }
}
fn sorted(mut told: Vec<Vec<String>>) -> Vec<Vec<String>> {
    told.sort();
    told
}

/// A turn that waited comes when the session has gone on for hours. It gets an episode of its own,
/// and the session goes on with the open one.
#[test]
fn a_turn_that_comes_hours_late_leaves_the_open_episode_alone() {
    const HOUR: i64 = 3_600_000;
    let more = [
        ("user", "And who puts the labels on the parcels?"),
        ("assistant", "The night shift does that."),
    ];
    for (late, together) in [
        (0, false),
        (5 * HOUR - 1_801_000, false),
        (5 * HOUR - 600_000, true),
    ] {
        let f = setup();
        f.host
            .time
            .store(1_794_000_000_000 + 6 * HOUR, Ordering::SeqCst);
        at(&f, "run-b", &TALK[1], &[5 * HOUR, 5 * HOUR + 1000]);
        at(&f, "run-a", &TALK[0], &[late, late + 1]);
        at(
            &f,
            "run-c",
            &TALK[2],
            &[5 * HOUR + 60_000, 5 * HOUR + 61_000],
        );
        at(
            &f,
            "run-d",
            &more,
            &[5 * HOUR + 120_000, 5 * HOUR + 121_000],
        );
        let open = [all(&TALK[1..]), all(&[more])].concat();
        let expected = if together {
            vec![[all(&TALK[..1]), open].concat()]
        } else {
            vec![all(&TALK[..1]), open]
        };
        assert_eq!(sorted(told(&f)), sorted(expected), "{late}");
        nothing_lost(&f);
        // It is not told again.
        let before = fs::read(f.directory.join("episodes.jsonl")).unwrap();
        at(&f, "run-a", &TALK[0], &[late, late + 1]);
        let after = fs::read(f.directory.join("episodes.jsonl")).unwrap();
        assert_eq!(after, before);
    }
}

/// The clock of the computer was ahead and is set right while the session goes on.
#[test]
fn a_session_goes_on_when_the_clock_is_set_back() {
    for (back, together) in [(3 * 3_600_000, false), (600_000, true)] {
        let f = setup();
        for (n, talk) in [1, 0, 2].into_iter().enumerate() {
            f.journal
                .process(
                    &said(&f, &format!("run-{n}"), &TALK[talk]),
                    &f.context,
                    &Cancel::never(),
                )
                .unwrap();
            let step = if n == 0 { -back } else { 60_000 };
            f.host.time.fetch_add(step, Ordering::SeqCst);
        }
        let later = [all(&TALK[..1]), all(&TALK[2..])].concat();
        if together {
            assert_eq!(told(&f).len(), 1);
            assert_eq!(told(&f)[0].len(), 6);
        } else {
            assert_eq!(told(&f), [all(&TALK[1..2]), later]);
        }
        nothing_lost(&f);
    }
}

#[test]
fn concurrent_writers_and_checkpoint_cas_do_not_duplicate_or_skip_episodes() {
    let f = setup();
    std::thread::scope(|scope| {
        let threads: Vec<_> = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    f.journal
                        .process(&f.turn, &f.context, &Cancel::never())
                        .unwrap()
                })
            })
            .collect();
        assert_eq!(
            threads
                .into_iter()
                .map(|t| t.join().unwrap())
                .sum::<usize>(),
            1
        );
    });
    assert_eq!(rows(&f.directory, "episodes.jsonl").len(), 1);
    let before = fs::read(native_file(&f.directory, "native-hook-state-")).unwrap();
    f.journal
        .process(&f.turn, &f.context, &Cancel::never())
        .unwrap();
    assert_eq!(
        before,
        fs::read(native_file(&f.directory, "native-hook-state-")).unwrap()
    );
}
/// Two people say the same in one session. The second one's episode is a new one, names only
/// their own messages, and leaves the first one's journal and episode as they are.
#[test]
fn a_different_principal_never_inherits_or_continues_an_episode() {
    let mut f = setup();
    f.journal
        .process(&f.turn, &f.context, &Cancel::never())
        .unwrap();
    let files = ["turn-journal.jsonl", "episodes.jsonl"];
    let first = files.map(|name| fs::read(f.directory.join(name)).unwrap());
    let one = std::mem::replace(&mut f.turn, turn(f.root.path(), "two"));
    let two = RequestContext::build(&f.turn.principal, &f.turn.agent, f.host.as_ref()).unwrap();
    let one_context = std::mem::replace(&mut f.context, two);
    let process = |turn, context| f.journal.process(turn, context, &Cancel::never()).unwrap();
    assert_eq!(process(&f.turn, &f.context), 1);
    for (name, first) in files.iter().zip(&first) {
        assert!(fs::read(f.directory.join(name)).unwrap().starts_with(first));
    }
    assert_eq!(process(&f.turn, &f.context), 0);
    assert_eq!(process(&one, &one_context), 0);
    let turns = rows(&f.directory, "turn-journal.jsonl");
    let episodes = rows(&f.directory, "episodes.jsonl");
    assert_eq!((turns.len(), episodes.len()), (10, 2));
    assert_ne!(episodes[0]["id"], episodes[1]["id"]);
    assert!(!episodes[1]["continued"].as_bool().unwrap_or(false));
    for (episode, context) in episodes.iter().zip([&one_context, &f.context]) {
        assert_eq!(episode["ownerUserId"], context.owner_user_id);
        let own: Vec<_> = turns
            .iter()
            .filter(|row| row["ownerUserId"] == context.owner_user_id)
            .map(|row| row["id"].clone())
            .collect();
        assert_eq!(own.len(), 5);
        assert_eq!(episode["memoryIds"], json!(own));
    }
}
#[cfg(unix)]
#[test]
fn episode_child_fixture() {
    use std::io::{Read, Write};
    let Some(root) = std::env::var_os("PLUR1BUS_EPISODE_CRASH_FIXTURE") else {
        return;
    };
    let root = PathBuf::from(root);
    let after_checkpoint = std::env::var_os("PLUR1BUS_EPISODE_AFTER_CHECKPOINT").is_some();
    struct Pause {
        directory: PathBuf,
        after_checkpoint: bool,
    }
    impl CapturePolicy for Pause {
        fn allowed(&self, _: &RequestContext) -> Result<bool, EngineError> {
            let episode =
                fs::metadata(self.directory.join("episodes.jsonl")).is_ok_and(|m| m.len() > 0);
            let checkpoint = fs::read_dir(&self.directory).is_ok_and(|mut entries| {
                entries.any(|e| {
                    e.unwrap()
                        .file_name()
                        .to_string_lossy()
                        .starts_with("native-hook-state-")
                })
            });
            if episode && (!self.after_checkpoint || checkpoint) {
                println!("EPISODE_CRASH_BOUNDARY");
                std::io::stdout().flush().unwrap();
                let _ = std::io::stdin().read(&mut [0]);
            }
            Ok(true)
        }
    }
    let host = Arc::new(support::TestHost::new(root.join("state")));
    host.set_workspace("alpha", root.clone());
    host.time.store(1_794_139_200_000, Ordering::SeqCst);
    let t = turn(&root, "one");
    let ctx = RequestContext::build(&t.principal, &t.agent, host.as_ref()).unwrap();
    let directory = root
        .join("workspaces")
        .join(Layout::for_key(&ctx.workspace_key).canonical);
    let policy = Arc::new(Pause {
        directory,
        after_checkpoint,
    });
    let mood = Arc::new(plur1bus_engine::capture::emotion_pool::EmotionalPool::new(
        host.clone(),
        json!({}),
    ));
    EpisodeStore::open(&root, host, policy, mood)
        .unwrap()
        .process(&t, &ctx, &Cancel::never())
        .unwrap();
}
#[cfg(unix)]
#[test]
fn sigkill_before_and_after_checkpoint_recovers_without_new_revision() {
    use std::{
        io::{BufRead, BufReader},
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    for after_checkpoint in [false, true] {
        let f = setup();
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                std::any::type_name_of_val(&episode_child_fixture)
                    .split_once("::")
                    .map_or("", |(_, name)| name),
                "--nocapture",
            ])
            .env("PLUR1BUS_EPISODE_CRASH_FIXTURE", f.root.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        if after_checkpoint {
            command.env("PLUR1BUS_EPISODE_AFTER_CHECKPOINT", "1");
        }
        let mut child = command.spawn().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                if line.unwrap().contains("EPISODE_CRASH_BOUNDARY") {
                    let _ = tx.send(());
                    break;
                }
            }
        });
        let ready = rx.recv_timeout(Duration::from_secs(20));
        child.kill().unwrap();
        assert!(!child.wait().unwrap().success());
        reader.join().unwrap();
        ready.unwrap();
        let original = fs::read(f.directory.join("episodes.jsonl")).unwrap();
        let checkpoint = SessionStore::open(f.root.path(), f.host.clone()).unwrap();
        let key = plur1bus_engine::text::js::JsString::from("stable-session");
        assert_eq!(
            checkpoint
                .read(&f.turn.principal, &f.turn.agent, &key, &Cancel::never())
                .unwrap()
                .count,
            if after_checkpoint { 5. } else { 0. }
        );
        let deadline = Cancel::with_deadline(Instant::now() + Duration::from_secs(5));
        f.journal.process(&f.turn, &f.context, &deadline).unwrap();
        assert_eq!(
            fs::read(f.directory.join("episodes.jsonl")).unwrap(),
            original
        );
        assert_eq!(
            checkpoint
                .read(&f.turn.principal, &f.turn.agent, &key, &Cancel::never())
                .unwrap()
                .count,
            5.
        );
        let pending: Value = serde_json::from_slice(
            &fs::read(native_file(&f.directory, "native-episode-pending-")).unwrap(),
        )
        .unwrap();
        assert!(pending["plan"].is_null());
    }
}
