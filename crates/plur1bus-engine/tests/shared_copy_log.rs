//! RS2-7c: a shared copy notes the chat of its original, in a table other people read. No log line may
//! name that chat. What the methods answer is checked in `src/rpc/engine_handover_tests.rs`.
//!
//! A logger belongs to the whole process, so this is a program of its own with one test.
#![cfg(feature = "testkit")]
#![allow(clippy::unwrap_used, reason = "a broken fixture stops the test")]
#[allow(dead_code, reason = "only one of the shared helpers is used here")]
#[path = "support/plugin_binding.rs"]
mod plugin_binding;

use plur1bus_engine::{
    context::harness_user_principal,
    contract::{testing::FakeHost, AgentContext, Cancel, Engine, Principal, TurnRecord},
    rpc::{engine::ProcessEngine, seams::Seam},
};
use serde_json::{from_value, json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

struct Capture(Mutex<Vec<String>>);
impl log::Log for Capture {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }
    fn log(&self, record: &log::Record<'_>) {
        let line = format!("{} {}", record.target(), record.args());
        let mut lines = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        lines.push(line);
    }
    fn flush(&self) {}
}
static LOG: Capture = Capture(Mutex::new(Vec::new()));

/// Part of both chat ids below, and of nothing else.
const PEER: &str = "peer7731leak";
const TEXT: &str = "The orchard gate is painted in dark green.";

/// A person over `agent` in a chat, as the core names them.
fn principal(root: &Path, agent: &str, person: &str, chat: &Value) -> Principal {
    let workspace = fs::canonicalize(root.join("workspace")).unwrap();
    from_value(json!({
        "agentId":agent, "workspace":format!("workspace-dir:v1:{}", workspace.display()),
        "user":harness_user_principal(person), "channel":"telegram", "accountId":"bot",
        "chat":chat, "trust":"proved"
    }))
    .unwrap()
}
fn shared_tables(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for kind in ["users", "workspaces"] {
        let pools = fs::read_dir(root.join("db/.plur1bus-shared").join(kind)).unwrap();
        let pools = pools.map(|pool| pool.unwrap().path());
        found.extend(pools.filter(|path| path.join("memories.lance").is_dir()));
    }
    found
}

#[test]
fn no_log_line_names_the_chat_a_shared_copy_notes() {
    log::set_logger(&LOG).unwrap();
    log::set_max_level(log::LevelFilter::Trace);
    let agent: AgentContext = from_value(json!({"origin":"user","background":false})).unwrap();
    let never = Cancel::never();
    for mode in ["shadow", "active"] {
        for (id, kind) in [("-100:peer7731leak", "group"), ("peer7731leak", "direct")] {
            let scratch = fs::canonicalize(std::env::temp_dir()).unwrap();
            let scratch = tempfile::tempdir_in(scratch).unwrap();
            let root = scratch.path();
            fs::create_dir(root.join("workspace")).unwrap();
            let config = json!({
                "baseDbPath":root.join("db"), "neo":{"enabled":false},
                "namespaces":{"activeWriteNamespace":"current"}, "duplicateThreshold":1.01,
                "recall":{"contextWeighting":{"mode":mode}}
            });
            let host = Arc::new(FakeHost::new(
                root.join("state"),
                from_value(config).unwrap(),
            ));
            host.set_now_ms(1_768_305_600_000);
            for name in ["agent", "other"] {
                host.set_workspace(&name.parse().unwrap(), root.join("workspace"));
            }
            let engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
            let chat = json!({"id":id,"kind":kind});
            let owner = principal(root, "agent", "owner", &chat);
            let turn: TurnRecord = from_value(json!({
                "agentId":"agent", "principal":owner, "agent":agent, "runId":"run",
                "sessionKey":"agent:agent:main", "incognito":false,
                "messages":[{"role":"user","content":TEXT}]
            }))
            .unwrap();
            let handle = engine
                .capture(turn, from_value(json!({})).unwrap())
                .unwrap();
            handle.done.recv_timeout(Duration::from_secs(60)).unwrap();

            let memory = engine.memory();
            let all = || from_value(json!({"since":0,"limit":50})).unwrap();
            let listed = serde_json::to_value(memory.list(all(), &owner, &agent).unwrap()).unwrap();
            let card = listed["items"][0]["id"].as_str().unwrap();
            let mut copies = Vec::new();
            for target in ["user", "workspace"] {
                let target = from_value(json!(target)).unwrap();
                let options = from_value(json!({})).unwrap();
                let shared = memory.share(card, target, options, &owner, &agent).unwrap();
                let shared = serde_json::to_value(shared).unwrap();
                copies.push(shared["sharedId"].as_str().unwrap().to_owned());
            }
            // The copies do name the chat; otherwise there would be nothing to find.
            let tables = shared_tables(root);
            assert_eq!(tables.len(), 2);
            for (table, copy) in tables.iter().zip(&copies) {
                let [key] = plugin_binding::columns_of(table, copy, ["sessionKey"]);
                assert!(key.unwrap().contains(PEER));
            }

            // What is asked here names another chat, so the chat could only come from a copy.
            let elsewhere = json!({"id":"elsewhere","kind":"direct"});
            for (name, person) in [
                ("agent", "owner"),
                ("other", "owner"),
                ("other", "somebody"),
            ] {
                let reader = principal(root, name, person, &elsewhere);
                let _ = memory.list(all(), &reader, &agent);
                for id in copies.iter().map(String::as_str).chain(["no-such-id"]) {
                    let _ = memory.show(id, &reader, &agent);
                    let options = from_value(json!({})).unwrap();
                    let _ = memory.propose(id, "It is gone.", options, &reader, &agent);
                    let target = from_value(json!("workspace")).unwrap();
                    let options = from_value(json!({})).unwrap();
                    let _ = memory.share(id, target, options, &reader, &agent);
                }
                let pending = from_value(json!({})).unwrap();
                let _ = memory.proposals().list(pending, &reader, &agent);
                let query = json!({"query":"orchard gate","principal":reader,"agent":agent});
                let query = from_value(query).unwrap();
                let options = from_value(json!({"reranker":"off"})).unwrap();
                engine.recall(query, options, &never).unwrap();
            }
            if mode == "active" {
                // RS2-7d: the log does not tell a card that is held back from one that is missing. Only
                // the imported verdicts, which cannot be read here, keep this one back.
                let judged = [("sensitivity", "banal"), ("sensitivitySource", "llm")];
                for (table, copy) in tables.iter().zip(&copies) {
                    plugin_binding::set_columns(table, copy, &judged);
                }
                fs::create_dir_all(root.join("db/_sensitivity/verdicts.jsonl")).unwrap();
                let reader = principal(root, "other", "owner", &elsewhere);
                let ask = |id: &str| {
                    let logged = || LOG.0.lock().unwrap_or_else(PoisonError::into_inner);
                    let before = logged().len();
                    let options = from_value(json!({})).unwrap();
                    let answer = memory.propose(id, TEXT, options, &reader, &agent);
                    let lines = logged()[before..].to_vec();
                    let engine = |line: &String| line.starts_with("plur1bus_engine");
                    let lines = lines.into_iter().filter(engine).collect::<Vec<_>>();
                    (format!("{:?}", answer.unwrap_err()), lines)
                };
                let missing = ask("00000000-0000-4000-8000-000000000009");
                for copy in &copies {
                    assert_eq!(ask(copy), missing);
                }
                // The same for a change of its owner from another chat (RS2-7f).
                let reader = principal(root, "agent", "owner", &elsewhere);
                let ask = |change: &str, id: &str| {
                    let logged = || LOG.0.lock().unwrap_or_else(PoisonError::into_inner);
                    let before = logged().len();
                    let options = from_value(json!({})).unwrap();
                    let target = from_value(json!("user")).unwrap();
                    let refused = match change {
                        "forget" => memory.forget(id, &reader, &agent).map(|_| ()),
                        "correct" => memory.correct(id, TEXT, &reader, &agent).map(|_| ()),
                        _ => memory
                            .share(id, target, options, &reader, &agent)
                            .map(|_| ()),
                    };
                    let lines = logged()[before..].to_vec();
                    let engine = |line: &String| line.starts_with("plur1bus_engine");
                    let lines = lines.into_iter().filter(engine).collect::<Vec<_>>();
                    (format!("{:?}", refused.unwrap_err()), lines)
                };
                for change in ["forget", "correct", "share"] {
                    let missing = ask(change, "00000000-0000-4000-8000-000000000009");
                    for id in copies.iter().map(String::as_str).chain([card]) {
                        assert_eq!(ask(change, id), missing, "{change}");
                    }
                }
            }
            // In `active` a card is changed in its own chat.
            let place = if mode == "active" { &chat } else { &elsewhere };
            let owner = principal(root, "agent", "owner", place);
            memory
                .correct(&copies[0], "It is gone.", &owner, &agent)
                .unwrap();
            memory.forget(&copies[1], &owner, &agent).unwrap();
            engine.close(None).unwrap();
        }
    }
    let lines = LOG.0.lock().unwrap_or_else(PoisonError::into_inner);
    let engine = lines
        .iter()
        .filter(|line| line.starts_with("plur1bus_engine"));
    assert!(engine.count() > 0, "the engine logs something: {lines:?}");
    let named = lines.iter().filter(|line| line.contains(PEER));
    assert_eq!(named.collect::<Vec<_>>(), Vec::<&String>::new());
}
