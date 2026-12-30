//! Ü113: messages that a host offers again from the history of a chat, through the methods of the
//! process. Before the message that is new they can name everything that was said there before.
use super::handover::{asks, call, core};
use super::*;
use crate::{neo::turn_batch::MessageMetadata, store::RowPatch};
use sha2::{Digest, Sha256};

const SAID: &str = "The orchard gate is painted in dark green.";
/// Stored whole and in parts.
const PARTED: &str = "The cellar is dry since the spring. The pump runs twice in every week. \
    The lamp at the stairs was replaced. The key for it hangs behind the door. The shelf holds \
    forty jars of plums. The window stays open in summer. The cat sleeps on the sacks. The \
    old barrel is given away.";
const ANSWER: &str = "I have made a note of that for you.";
const NEW: &str = "The ladder is lent to the neighbours until Friday.";
const NEW_ANSWER: &str = "Then I will ask for the ladder on Friday.";
/// When the host says it is.
const NOW: i64 = 1_768_305_600_000;

/// More than the 600 characters that are kept of a message here.
fn long() -> String {
    let line =
        |at: usize| format!("Line {at} of the log names the boiler and the pressure in it, ");
    (0..14).map(line).collect()
}
fn host_of(root: &Path) -> Arc<FakeHost> {
    let host = core(root, "shadow");
    let mut config = serde_json::to_value(host.config()).unwrap();
    config["duplicateThreshold"] = json!(0.95);
    config["captureMaxChars"] = json!(600);
    host.set_config(serde_json::from_value(config).unwrap());
    host
}
/// An engine that tells texts apart.
fn engine(root: &Path) -> ProcessEngine {
    ProcessEngine::new(host_of(root), Some(Seam::HashEmbedder)).unwrap()
}
fn by(role: &str, text: &str) -> Value {
    json!({"role":role,"content":text})
}
fn hear(root: &Path, engine: &ProcessEngine, chat: Chat, run: &str, messages: &[Value]) -> Value {
    let turn = chat.turn(root, run, &json!(messages));
    capture(engine, serde_json::from_value(turn).unwrap())
}
/// The turn of `text`, offered once more before something new is said.
fn again(text: &str) -> [Value; 4] {
    [
        by("user", text),
        by("assistant", ANSWER),
        by("user", NEW),
        by("assistant", NEW_ANSWER),
    ]
}
/// The texts of the cards that are there, each as often as it is.
fn live(root: &Path) -> Vec<String> {
    let rows = rows(root, "agent").into_iter();
    let mut texts: Vec<_> = rows
        .filter(|row| row.status == "active")
        .map(|row| row.text)
        .collect();
    texts.sort();
    texts
}
fn with(mut texts: Vec<String>, more: &[&str]) -> Vec<String> {
    texts.extend(more.iter().map(|text| (*text).to_owned()));
    texts.sort();
    texts
}
/// What can become of the cards of a message.
const FATES: [&str; 4] = ["kept", "forgotten", "corrected", "archived"];
fn meets(root: &Path, engine: &ProcessEngine, chat: Chat, fate: &str) {
    let of_user = |row: &MemoryRow| row.source_message_role == "user" && row.status == "active";
    for (at, card) in rows(root, "agent").into_iter().filter(of_user).enumerate() {
        match fate {
            "forgotten" => {
                let request = asks(root, chat, &json!({"id":card.id}));
                call(engine, "engine.memory.forget", &request).unwrap();
            }
            "corrected" => {
                let text = format!("Number {at} is something else altogether.");
                let request = asks(root, chat, &json!({"id":card.id,"newText":text}));
                call(engine, "engine.memory.correct", &request).unwrap();
            }
            "archived" => {
                let path = root.join("db/current/agent");
                let store = Store::open(&path, OpenMode::ReadWrite, None).unwrap();
                let archived = RowPatch {
                    status: Some("archived".into()),
                    ..RowPatch::default()
                };
                store.patch(&card.id, &archived).unwrap();
            }
            _ => {}
        }
    }
}

/// Whatever became of its cards, a message from the history makes no card again, also after a restart.
#[test]
fn what_the_history_offers_again_makes_no_card() {
    let mut wrong = Vec::new();
    for text in [SAID, PARTED, &long()] {
        for fate in FATES {
            let scratch = scratch();
            let root = scratch.path();
            let first = engine(root);
            let turn = [by("user", text), by("assistant", ANSWER)];
            let said = hear(root, &first, DIRECT, "first", &turn);
            let parts = if text == PARTED { 10 } else { 2 };
            assert_eq!(said["stored"], parts, "{said}");
            meets(root, &first, DIRECT, fate);
            let before = live(root);
            first.close(None).unwrap();
            drop(first);
            let engine = engine(root);
            // The same turn once more, as the journal of the Core offers it.
            let same = hear(root, &engine, DIRECT, "first", &turn);
            assert_eq!(same["reason"], "duplicate-turn", "{fate}: {same}");
            hear(root, &engine, DIRECT, "second", &again(text));
            let (now, expected) = (live(root), with(before, &[NEW, NEW_ANSWER]));
            if now != expected {
                wrong.push(format!("{fate}: {now:#?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The same words are another message in another chat, in another role, from another person, and when
/// somebody says them now.
#[test]
fn the_same_words_can_be_another_message() {
    let somebody = |mut turn: Value| {
        turn["principal"]["user"] = json!(crate::context::harness_user_principal("somebody-else"));
        turn
    };
    for case in ["chat", "role", "person", "now"] {
        let scratch = scratch();
        let root = scratch.path();
        let engine = engine(root);
        let turn = [by("user", SAID), by("assistant", ANSWER)];
        hear(root, &engine, GROUP, "first", &turn);
        meets(root, &engine, GROUP, "corrected");
        assert!(!live(root).contains(&SAID.to_owned()));
        let mut messages = again(SAID);
        let mut chat = GROUP;
        match case {
            "chat" => chat = DIRECT,
            "role" => messages.swap(0, 1),
            "now" => messages.swap(0, 2),
            _ => {}
        }
        if case == "role" {
            messages[0] = by("user", ANSWER);
            messages[1] = by("assistant", SAID);
        }
        let mut turn = chat.turn(root, "second", &json!(messages));
        if case == "person" {
            turn = somebody(turn);
        }
        capture(&engine, serde_json::from_value(turn).unwrap());
        let count = live(root).iter().filter(|text| *text == SAID).count();
        assert_eq!(count, 1, "{case}: {:?}", live(root));
    }
}

/// A message that was said after its card was made is another one, even if it lies in the history: its own
/// turn may have been lost.
#[test]
fn a_message_later_than_the_card_is_stored() {
    for (said_at, stored) in [(NOW - 1_000, 0), (NOW + 4_000, 0), (NOW + 60_000, 1)] {
        let scratch = scratch();
        let root = scratch.path();
        let engine = engine(root);
        let turn = [by("user", SAID), by("assistant", ANSWER)];
        hear(root, &engine, DIRECT, "first", &turn);
        meets(root, &engine, DIRECT, "corrected");
        let turn = DIRECT.turn(root, "second", &json!(again(SAID)));
        let dated = |timestamp_ms| MessageMetadata {
            timestamp_ms,
            ..MessageMetadata::default()
        };
        let metadata = vec![
            dated(Some(said_at)),
            dated(None),
            dated(Some(said_at + 1_000)),
            dated(None),
        ];
        let turn = serde_json::from_value(turn).unwrap();
        let handle = engine.capture_host_turn(turn, options(), Some(metadata));
        done(&handle.unwrap());
        let count = live(root).iter().filter(|text| *text == SAID).count();
        assert_eq!(count, stored, "{said_at}: {:?}", live(root));
    }
}

/// The columns a plugin has added to a table since 7.29.5.
const HASHED: [(&str, &str); 2] = [
    ("retrievalOperationId", "nullif('', '')"),
    ("sourceTextHash", "nullif('', '')"),
];
/// How many cards with this text have this hash.
fn hashed(root: &Path, text: &str, hash: &str) -> usize {
    let path = root.join("db/current/agent");
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let connection = lancedb::connect(path.to_str().unwrap()).execute().await;
        let memories = connection.unwrap().open_table("memories").execute().await;
        let filter = format!("text = '{text}' AND sourceTextHash = '{hash}'");
        memories.unwrap().count_rows(Some(filter)).await.unwrap()
    })
}
fn hash_of(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

/// A message that is longer than what is kept of it reads differently each time it is summarized. In a table
/// with the hash of the whole message it is known by that, and is not summarized again. One that only begins
/// alike is another message.
#[test]
fn a_long_message_is_known_by_the_hash_of_all_of_it() {
    const SUMMARIES: [&str; 2] = [
        "The log names the boiler and its pressure fourteen times.",
        "Fourteen lines are about how hot the water gets.",
    ];
    for fate in FATES {
        let scratch = scratch();
        let root = scratch.path();
        let host = host_of(root);
        let mut config = serde_json::to_value(host.config()).unwrap();
        // Otherwise a long message is cut.
        config["merging"] = json!({"enabled":true});
        host.set_config(serde_json::from_value(config).unwrap());
        for summary in SUMMARIES {
            let summary = serde_json::from_value(json!({ "text": summary })).unwrap();
            host.queue_llm_result(Ok(summary));
        }
        let open = || ProcessEngine::new(host.clone(), Some(Seam::HashEmbedder)).unwrap();
        let first = open();
        plugin_table_for(&first, root, &[&PLUGIN[..], &HASHED].concat());
        let turn = [by("user", &long()), by("assistant", ANSWER)];
        assert_eq!(hear(root, &first, DIRECT, "first", &turn)["stored"], 2);
        assert_eq!(hashed(root, SUMMARIES[0], &hash_of(&long())), 1, "{fate}");
        assert_eq!(hashed(root, ANSWER, ""), 1, "{fate}");
        meets(root, &first, DIRECT, fate);
        let before = live(root);
        first.close(None).unwrap();
        drop(first);
        let engine = open();
        hear(root, &engine, DIRECT, "second", &again(&long()));
        let before = with(before, &[NEW, NEW_ANSWER]);
        assert_eq!(live(root), before, "{fate}");
        let calls = host.llm_calls();
        let summaries = calls.iter().flat_map(|call| &call.messages);
        let summaries = summaries.filter(|said| said.content.starts_with("Summarize this text"));
        assert_eq!(summaries.count(), 1, "{fate}");
        let other = format!("{}The last line names the water.", long());
        hear(root, &engine, DIRECT, "third", &again(&other));
        assert_eq!(live(root), with(before, &[SUMMARIES[1]]), "{fate}");
    }
}

/// A turn that is cut off takes its cards back only as it wrote them, and the hash is part of that.
#[test]
fn a_card_with_the_hash_is_taken_back_with_it() {
    use crate::store::origin_stamp::OriginStamp;
    let scratch = scratch();
    let root = scratch.path();
    let engine = engine(root);
    plugin_table_for(&engine, root, &[&PLUGIN[..], &HASHED].concat());
    let done = hear(root, &engine, DIRECT, "run", &[by("user", &long())]);
    assert_eq!(done["stored"], 1, "{done}");
    let row = rows(root, "agent").remove(0);
    let [session_key, _, sensitivity, sensitivity_source] = stored(root).remove(0).1;
    let mut stamp = OriginStamp {
        session_key,
        sensitivity,
        sensitivity_source,
        source_text_hash: String::new(),
    };
    let path = root.join("db/current/agent");
    let store = Store::open(&path, OpenMode::ReadWrite, None).unwrap();
    assert!(store.delete_capture_admission_row(&row, &stamp).is_err());
    stamp.source_text_hash = hash_of(&long());
    store.delete_capture_admission_row(&row, &stamp).unwrap();
    assert!(store.get(&row.id).unwrap().is_none());
}
