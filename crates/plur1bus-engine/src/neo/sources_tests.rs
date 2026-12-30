//! Which rows a tombstone takes from the readers, and which it leaves to them.
#![allow(clippy::unwrap_used, reason = "test assertions")]
use super::*;
use crate::text::json::parse_json;
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs};

const TEXT: &str = "The fence at the harbor is blue.";

fn row(value: &Value) -> Json {
    parse_json(&value.to_string()).unwrap()
}
/// A message of `owner` in one of the agent's runs.
fn turn(id: &str, owner: &str, role: &str, run: &str, content: &str) -> Value {
    json!({"id":id,"agentId":"agent","ownerUserId":owner,"role":role,"content":content,
        "captureContext":{"origin":"user","background":false,"runId":run}})
}

struct Base(tempfile::TempDir);
impl Base {
    fn new() -> Self {
        Self(tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap())
    }
    fn registry(&self, agent: &str) -> TombstoneRegistry {
        TombstoneRegistry::new(&self.0.path().join("db"), agent).unwrap()
    }
    /// A tombstone of the user's card with [`TEXT`]; `more` replaces fields of it.
    fn bury(&self, agent: &str, more: &Value) {
        let mut row = json!({"schemaVersion":1,"tombstoneId":uuid::Uuid::new_v4(),
            "memoryId":uuid::Uuid::new_v4(),"canonicalOriginId":"card","agentId":agent,
            "scope":"agent-private","workspaceId":"w","workspaceKey":"w","ownerUserId":"anna",
            "storedBy":agent,"deletedAt":"2026-12-24T10:00:00.000Z","actor":"principal",
            "actorType":"human","reason":"MemoryOps.forget","sourceOp":"forget","archiveRef":"",
            "previousVersion":"","contentFingerprint":content_fingerprint(TEXT),
            "sourceFingerprint":"","refs":{},"status":"committed"});
        for (key, value) in more.as_object().unwrap() {
            row[key] = value.clone();
        }
        self.registry(agent)
            .append(&parse_json(&row.to_string()).unwrap())
            .unwrap();
    }
    fn read(&self) -> Forgotten {
        Forgotten::read(&self.0.path().join("db"), "agent").unwrap()
    }
    fn hides(&self, kind: RecordKind, value: &Value) -> bool {
        self.read().hides(kind, &row(value))
    }
}
fn refs(how: &str, turns: &Value, sources: &Value) -> Value {
    json!({"refs":{"neo":{"v":1,"match":how,"turns":turns,"derived":["behavior_1"],
        "sources":sources}}})
}
fn source(run: &str, role: &str) -> Value {
    json!([{"runId":run,"role":role,"messageKey":message_key(TEXT)}])
}

/// The turn that is named goes with everything derived from it, and no other does: not one
/// that says the same, begins the same or came in the same run.
#[test]
fn a_named_turn_goes_with_what_was_derived_from_it() {
    use RecordKind::{Behavior, Candidates, Reactions, Turns};
    let base = Base::new();
    let named = json!([{"id":"turn_1","extent":"message"}]);
    base.bury("agent", &refs("run", &named, &json!([])));
    let gone = [
        (Turns, turn("turn_1", "anna", "user", "", TEXT)),
        (
            Candidates,
            json!({"id":"mem_1","sourceTurnIds":["turn_1"],"statement":"else"}),
        ),
        (
            Candidates,
            json!({"id":"mem_1","origin":{"sourceTurnIds":["turn_1"]}}),
        ),
        (
            Reactions,
            json!({"id":"react_1","turnId":"turn_1","evidence":TEXT}),
        ),
        (Behavior, json!({"id":"behavior_1","statement":TEXT})),
    ];
    for (kind, value) in &gone {
        assert!(base.hides(*kind, value), "{value}");
    }
    let longer = format!("{TEXT} It was painted by the neighbours in the spring.");
    let kept = [
        (Turns, turn("turn_2", "anna", "user", "run-2", TEXT)),
        (Turns, turn("turn_3", "anna", "user", "run-1", &longer)),
        (Turns, turn("turn_4", "anna", "assistant", "run-1", TEXT)),
        (Turns, turn("turn_5", "bert", "user", "run-1", TEXT)),
        (
            Candidates,
            json!({"id":"mem_2","sourceTurnIds":["turn_2"],"statement":TEXT}),
        ),
        (
            Reactions,
            json!({"id":"react_2","turnId":"turn_2","evidence":TEXT}),
        ),
        (Behavior, json!({"id":"behavior_2","statement":TEXT})),
    ];
    for (kind, value) in &kept {
        assert!(!base.hides(*kind, value), "{value}");
    }
}

/// One place decides how much of a message goes: all of it, also for an extent that only a
/// later version writes.
#[test]
fn the_whole_message_goes_whatever_the_extent_says() {
    let base = Base::new();
    let part = json!([{"id":"turn_1","extent":"part","spans":[[0, 4]]}, {"id":"turn_2"}]);
    base.bury("agent", &refs("run", &part, &json!([])));
    for id in ["turn_1", "turn_2"] {
        let value = turn(id, "anna", "user", "", TEXT);
        assert!(base.hides(RecordKind::Turns, &value), "{id}");
    }
}

/// A turn that comes after its card is gone is recognized, and so is what is derived from it.
/// The same run, role, beginning and person are all needed.
#[test]
fn a_turn_that_comes_later_is_recognized_with_what_is_derived_from_it() {
    let base = Base::new();
    base.bury("agent", &refs("none", &json!([]), &source("run-1", "user")));
    let late = turn("turn_9", "anna", "user", "run-1", TEXT);
    let traced = crate::text::json::write_json(&trace(&row(&late), "run-1"));
    let traced: Value = serde_json::from_str(&traced).unwrap();
    let derived = |kind, owner: &str, traced: &Value| {
        let value = json!({"id":"derived","agentId":"agent","ownerUserId":owner,
            "statement":"short","evidence":"short","captureContext":traced});
        base.hides(kind, &value)
    };
    assert!(base.hides(RecordKind::Turns, &late));
    for kind in [
        RecordKind::Candidates,
        RecordKind::Reactions,
        RecordKind::Behavior,
    ] {
        assert!(derived(kind, "anna", &traced), "{kind:?}");
        assert!(!derived(kind, "bert", &traced), "{kind:?}");
        let run_only = json!({"runId":"run-1","role":"user"});
        assert!(!derived(kind, "anna", &run_only), "{kind:?}");
    }
    for (owner, role, run, text) in [
        ("bert", "user", "run-1", TEXT),
        ("anna", "assistant", "run-1", TEXT),
        ("anna", "user", "run-2", TEXT),
        ("anna", "user", "run-1", "The gate at the harbor is green."),
    ] {
        let value = turn("turn_9", owner, role, run, text);
        assert!(!base.hides(RecordKind::Turns, &value), "{value}");
    }
}

/// A tombstone without references (an earlier version, the Node plugin) hides a message whose
/// whole text is the forgotten one. A person that it names is never exceeded, and neither is a
/// role; it knows the role only if its search failed.
#[test]
fn without_references_only_the_same_whole_text_goes_and_never_another_persons() {
    let same = format!("  {}\n", TEXT.to_uppercase());
    let marked = format!("<!-- media-output-id: 0a1b2c3d-4e5f -->\n{TEXT}");
    let longer = format!("{TEXT} It carries blue buoys.");
    let of = |owner: &str, role: &str, text: &str| turn("turn_1", owner, role, "", text);
    let plugin = Base::new();
    plugin.bury("agent", &json!({}));
    let open = Base::new();
    open.bury("agent", &refs("open", &json!([]), &source("run-1", "user")));
    for base in [&plugin, &open] {
        for text in [TEXT, &same, &marked] {
            assert!(base.hides(RecordKind::Turns, &of("anna", "user", text)));
            // The plugin does not always name the person of a turn.
            assert!(base.hides(RecordKind::Turns, &of("", "user", text)));
            assert!(!base.hides(RecordKind::Turns, &of("bert", "user", text)));
        }
        for role in ["user", "assistant"] {
            assert!(!base.hides(RecordKind::Turns, &of("bert", role, TEXT)));
            let else_said = of("anna", role, "The gate is green.");
            assert!(!base.hides(RecordKind::Turns, &else_said));
        }
        let derived = json!({"id":"behavior_7","ownerUserId":"anna","statement":TEXT});
        assert!(base.hides(RecordKind::Behavior, &derived));
        assert!(!base.hides(RecordKind::Turns, &of("anna", "user", &longer)));
    }
    assert!(plugin.hides(RecordKind::Turns, &of("anna", "assistant", TEXT)));
    assert!(!open.hides(RecordKind::Turns, &of("anna", "assistant", TEXT)));
}

/// Where the search failed, the message of a piece is found by how it begins: of the same
/// person and in the same role.
#[test]
fn a_failed_search_hides_what_begins_like_the_message() {
    let preface = "It is written here at length. ".repeat(8);
    let message = format!("{preface}{TEXT}");
    let other = format!("{preface}The gate is green.");
    let base = Base::new();
    let begins = json!([{"runId":"run-1","role":"user","messageKey":message_key(&message)}]);
    base.bury("agent", &refs("open", &json!([]), &begins));
    let of = |owner: &str, role: &str, text: &str| {
        base.hides(RecordKind::Turns, &turn("turn_1", owner, role, "", text))
    };
    assert!(of("anna", "user", &message) && of("anna", "user", &other));
    assert!(!of("bert", "user", &message));
    assert!(!of("anna", "assistant", &message));
    assert!(!of("anna", "user", "Something else is written here."));
}

/// A deletion that was taken back hides nothing, an interrupted one does, and a later record
/// of the same deletion replaces what the first one refers to.
#[test]
fn the_latest_record_of_a_deletion_counts() {
    let id = json!(uuid::Uuid::new_v4());
    let memory = json!(uuid::Uuid::new_v4());
    let said = turn("turn_1", "anna", "user", "run-1", TEXT);
    let twice = turn("turn_2", "anna", "user", "run-2", TEXT);
    let base = Base::new();
    let step = |status: &str, refs: &Value| {
        base.bury(
            "agent",
            &json!({"tombstoneId":id,"memoryId":memory,"status":status,"refs":refs}),
        );
        [&said, &twice].map(|turn| base.hides(RecordKind::Turns, turn))
    };
    assert_eq!(step("attempted", &json!({})), [true, true]);
    assert_eq!(step("failed", &json!({})), [false, false]);
    assert_eq!(step("committed", &json!({})), [true, true]);
    let named = json!([{"id":"turn_1","extent":"message"}]);
    let found = refs("run", &named, &json!([]));
    assert_eq!(step("committed", &found["refs"]), [true, false]);
}

/// Each agent's record speaks for that agent's rows. One that cannot be read hides them, and
/// the reader's own is an error.
#[test]
fn a_record_that_cannot_be_read_hides_the_rows_of_its_agent() {
    let base = Base::new();
    let named = json!([{"id":"turn_1","extent":"message"}]);
    base.bury("other", &refs("run", &named, &json!([])));
    let of = |agent: &str, id: &str| {
        let mut value = turn(id, "anna", "user", "", "Good morning.");
        value["agentId"] = json!(agent);
        value
    };
    assert!(base.hides(RecordKind::Turns, &of("other", "turn_1")));
    assert!(!base.hides(RecordKind::Turns, &of("other", "turn_2")));
    assert!(!base.hides(RecordKind::Turns, &of("agent", "turn_1")));
    let path = base.registry("other").path().to_owned();
    fs::write(&path, "damaged\n").unwrap();
    assert!(base.hides(RecordKind::Turns, &of("other", "turn_2")));
    assert!(!base.hides(RecordKind::Turns, &of("agent", "turn_2")));
    fs::rename(&path, base.registry("agent").path()).unwrap();
    assert!(Forgotten::read(&base.0.path().join("db"), "agent").is_err());
}

/// The latest revision of a row decides for all of them. What a person corrected is not the
/// forgotten text any more; what was corrected into it does not come back in its old words.
#[test]
fn the_latest_revision_decides_for_the_earlier_ones() {
    let base = Base::new();
    base.bury("agent", &json!({}));
    let revision = |id: &str, at: u32, text: &str| {
        row(&json!({"id":id,"ownerUserId":"anna","updatedAt":at,"statement":text}))
    };
    let mut rows = vec![
        revision("corrected", 1, TEXT),
        revision("into", 1, "The fence is grey."),
        revision("corrected", 2, "The fence is green."),
        revision("into", 2, TEXT),
    ];
    let kept = [rows[0].clone(), rows[2].clone()];
    without_forgotten(&base.read(), RecordKind::Candidates, &mut rows).unwrap();
    assert_eq!(rows, kept);
}

/// A source text up to the test module in it. One in a file of its own is only named there.
fn without_test_module(text: &str) -> &str {
    const TEST: &str = "\n#[cfg(test)]\n";
    let module = text.match_indices(TEST).find(|(at, _)| {
        let mut after = text[at + TEST.len()..].lines();
        after
            .find(|line| !line.starts_with('#') && !line.starts_with(')'))
            .is_some_and(|line| line.starts_with("mod ") && line.ends_with('{'))
    });
    module.map_or(text, |(at, _)| &text[..at])
}

/// The files that read the journals without [`Sources`] or a reader that knows the deletions,
/// and why each may; with the number of places where a file does other things too. A new place
/// is a decision: whoever uses what a message says belongs behind [`Sources`].
#[test]
fn every_raw_read_of_the_journals_has_a_reason() {
    const RAW: [&str; 11] = [
        "journal_io::rows(",
        "journal_io::shared_rows(",
        "journal_io::parse_rows(",
        "journal_io::parse_rows_of(",
        "journal_io::bytes(",
        "journal_memo::owned(",
        "tail::read(",
        "with_operation_reader(",
        "Forgotten::none()",
        ".raw(Raw::",
        // Another policy would know of no deletions unless it says so.
        "CapturePolicy for ",
    ];
    // Compared with, capped, moved, repaired or indexed. A row that was left out here would be
    // written a second time, or lost.
    const WRITER: &str = "a writer needs every row";
    const EPISODES: &str = "asks the deletions before a turn is told, and again after that";
    let expected: [(&str, Option<usize>, &str); 34] = [
        (
            "capture/shared_scope.rs",
            Some(2),
            "the policy that reads the record, and the answer of one without",
        ),
        ("neo/append_cap.rs", None, WRITER),
        ("neo/append_cap_io.rs", None, WRITER),
        ("neo/append_history.rs", None, WRITER),
        ("neo/append_history_offsets.rs", None, WRITER),
        ("neo/append_source.rs", None, WRITER),
        ("neo/candidate_projection.rs", None, WRITER),
        ("neo/capture_cap.rs", None, WRITER),
        ("neo/capture_journal.rs", None, WRITER),
        ("neo/capture_plan.rs", None, WRITER),
        ("neo/capture_recovery.rs", None, WRITER),
        (
            "neo/capture_transaction.rs",
            Some(2),
            "defines the raw access",
        ),
        (
            "neo/check.rs",
            None,
            "counts rows and names the agent for `1staid check`",
        ),
        (
            "neo/correction_effects.rs",
            Some(3),
            "correction events and graph edges",
        ),
        (
            "neo/curation_store.rs",
            Some(1),
            "drops what is hidden after the latest revision is known",
        ),
        ("neo/derived_seal.rs", None, WRITER),
        (
            "neo/dream_sources.rs",
            Some(8),
            "dreams and patterns by their key",
        ),
        (
            "neo/embedding_plan.rs",
            Some(6),
            "asks the deletions for each target; one place only tells whose entries wait",
        ),
        ("neo/embedding_publication.rs", None, WRITER),
        ("neo/embedding_vectors.rs", None, WRITER),
        ("neo/episode_io.rs", None, WRITER),
        ("neo/episode_plan.rs", Some(2), EPISODES),
        ("neo/episode_rebuild.rs", Some(3), EPISODES),
        (
            "neo/episode_recovery.rs",
            Some(1),
            "looks which messages an episode names already, and hands on none",
        ),
        (
            "neo/forgotten_dreams.rs",
            Some(2),
            "looks for the dreams that told of what is forgotten, and for their diary entries",
        ),
        (
            "neo/forgotten_later.rs",
            Some(1),
            "looks for the messages of earlier deletions",
        ),
        (
            "neo/forgotten_source.rs",
            Some(3),
            "looks for the message to forget",
        ),
        ("neo/journal_index.rs", None, WRITER),
        ("neo/journal_index_offsets.rs", None, WRITER),
        ("neo/merged.rs", Some(3), "drops what is hidden itself"),
        ("neo/retention.rs", None, WRITER),
        ("neo/revision_io.rs", None, WRITER),
        (
            "neo/root_adoption.rs",
            None,
            "gives whole files their new owner",
        ),
        ("neo/sources.rs", Some(2), "the filter itself"),
    ];
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let counted = |name: &str| expected.iter().any(|it| it.0 == name && it.1.is_some());
    let mut found: BTreeMap<String, Option<usize>> = BTreeMap::new();
    let mut open = vec![source.clone()];
    while let Some(dir) = open.pop() {
        for entry in fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                open.push(path);
                continue;
            }
            let name = path.strip_prefix(&source).unwrap().to_str().unwrap();
            if !name.ends_with(".rs") || name.ends_with("_tests.rs") {
                continue;
            }
            let text = fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
            let code = without_test_module(&text);
            let count: usize = RAW.iter().map(|call| code.matches(call).count()).sum();
            if count > 0 {
                let name = name.replace('\\', "/");
                let count = counted(&name).then_some(count);
                found.insert(name, count);
            }
        }
    }
    let expected: BTreeMap<_, _> = expected
        .into_iter()
        .map(|(name, count, _)| (name.to_owned(), count))
        .collect();
    assert_eq!(found, expected);
}
