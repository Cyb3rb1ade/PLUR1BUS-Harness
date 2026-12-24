//! A REM pattern that rests on a forgotten card is neither surfaced by recall nor carried
//! forward by the REM dream.
#![allow(clippy::unwrap_used, reason = "isolated fixture errors are fatal")]

use super::*;
use crate::{
    capture::row_defaults::schema_defaults,
    context::{harness_user_principal, RouteVocabulary},
    contract::{testing::FakeHost, LlmResult},
    jobs::authority::JobAuthority,
    neo::merged::Layout,
    ops::write::MutationStores,
    rpc::methods,
    store::tombstone::{content_fingerprint, TombstoneRegistry},
    text::json::parse_json,
};
use std::{fs, path::PathBuf};

const NOW: i64 = 1_768_305_600_000;
const DAY: i64 = 86_400_000;

fn id(number: u128) -> String {
    uuid::Uuid::from_u128(number).to_string()
}

fn card(number: u128) -> &'static str {
    match number {
        1 => "Tomatoes grow beside the southern wall.",
        2 => "Rainwater collects in a green barrel every autumn.",
        3 => "My neighbour borrowed the hedge trimmer on Friday.",
        4 => "Bees visited lavender during July afternoons.",
        _ => "Compost needs turning before winter arrives.",
    }
}

struct Fixture {
    temp: tempfile::TempDir,
    base: PathBuf,
    host: Arc<FakeHost>,
    engine: ProcessEngine,
    owner: String,
    workspace: String,
}

impl Fixture {
    /// Cards 1 to 4 lie in last week's dream window; card 9 is older than it.
    fn new() -> Self {
        let temp = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let base = temp.path().join("db");
        let host = Arc::new(FakeHost::new(
            temp.path().join("state"),
            serde_json::from_value(json!({"baseDbPath":base,"neo":{"enabled":true},
                "merging":{"enabled":true},"timezone":"UTC",
                "continuityEngine":{"patternSurfacing":{"enabled":true}},
                "dreaming":{"narrative":{"enabled":false}}}))
            .unwrap(),
        ));
        host.set_now_ms(NOW);
        host.set_workspace(&"alpha".parse().unwrap(), temp.path().to_owned());
        let completion: Arc<crate::jobs::llm::CompleteFor> = Arc::new(|_, _, _| {
            Ok(LlmResult {
                text: r#"{"patternName":"Garten","description":"Der Garten kehrt wieder.","participants":["Nachbar"],"relatedTopics":["garten"],"confidence":0.8}"#.into(),
                model: None,
                usage: None,
            })
        });
        let engine =
            ProcessEngine::with_job_completion(host.clone(), Some(Seam::FlatEmbedder), &completion)
                .unwrap();
        let workspace = format!("workspace-dir:v1:{}", temp.path().display());
        let fixture = Self {
            temp,
            base,
            host,
            engine,
            owner: harness_user_principal("pattern-owner"),
            workspace,
        };
        let _opened = fixture.engine.open(&"alpha".parse().unwrap()).unwrap();
        let rows: Vec<_> = [1, 2, 3, 4, 9]
            .into_iter()
            .map(|number| {
                let mut vector = vec![0.; 384];
                vector[0] = 1.;
                let mut row = schema_defaults(vector);
                row.id = id(number);
                row.agent_id = "alpha".into();
                row.stored_by = row.agent_id.clone();
                row.owner_user_id = fixture.owner.clone();
                row.workspace_id = fixture.workspace.clone();
                row.workspace_key = fixture.workspace.clone();
                // Distinct wording: recall drops near-duplicates.
                row.text = card(number).into();
                row.summary = row.text.clone();
                let age = if number == 9 { 30 } else { 7 };
                row.created_at = (NOW - age * DAY).into();
                row
            })
            .collect();
        fixture
            .engine
            .live_stores
            .existing_private(fixture.grant().request())
            .unwrap()
            .unwrap()
            .upsert(&rows)
            .unwrap();
        fs::create_dir_all(fixture.temp.path()).unwrap();
        crate::store::paths::secure_dir(fixture.patterns_file().parent().unwrap()).unwrap();
        fixture
    }

    fn principal(&self) -> Value {
        json!({"agentId":"alpha","workspace":self.workspace,"user":self.owner,
            "channel":"telegram","accountId":"fixture","chat":{"id":"fixture","kind":"direct"},
            "trust":"proved"})
    }

    fn grant(&self) -> JobAuthority {
        JobAuthority::from_host(
            self.host.as_ref(),
            JobName::RemDream,
            &"alpha".parse().unwrap(),
            serde_json::from_value(self.principal()).unwrap(),
            serde_json::from_value(json!({"origin":"cron","background":true})).unwrap(),
            RouteVocabulary::shared(),
        )
        .unwrap()
    }

    fn patterns_file(&self) -> PathBuf {
        self.base
            .join("_neo/workspaces")
            .join(Layout::for_key(&self.workspace).canonical)
            .join("pattern-analysis.jsonl")
    }

    fn pattern(&self, name: &str, members: &[u128]) -> Value {
        json!({"id":name,"scope":"agent_private","agentId":"alpha",
            "workspaceKey":self.workspace,"ownerUserId":self.owner,"patternName":name,
            "description":format!("{name} description"),"patternKey":name,
            "relatedTopics":[name],"participants":[],"memberCount":members.len(),
            "memberIds":members.iter().map(|&number| id(number)).collect::<Vec<_>>(),
            "confidence":1,"trend":"neu","previousPatternId":null,
            "createdAt":"2026-01-12T12:00:00Z"})
    }

    fn write_patterns(&self, rows: &[Value]) -> String {
        let text: String = rows.iter().map(|row| format!("{row}\n")).collect();
        fs::write(self.patterns_file(), &text).unwrap();
        text
    }

    /// The rows that a run appended to the file that held `before`.
    fn appended(&self, before: &str) -> Vec<Value> {
        fs::read_to_string(self.patterns_file())
            .unwrap()
            .strip_prefix(before)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn recall(&self) -> String {
        self.recall_result()["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|block| block["text"].as_str())
            .collect()
    }

    fn recall_result(&self) -> Value {
        methods::dispatch(
            &self.engine,
            "engine.recall",
            &json!({"query":{"query":"What about the garden?","principal":self.principal(),
                "agent":{"origin":"user","background":false}},"options":{"reranker":"off"}}),
            &Cancel::never(),
        )
        .unwrap()
    }

    fn forget(&self, number: u128) {
        methods::dispatch(
            &self.engine,
            "engine.memory.forget",
            &json!({"p":self.principal(),"a":{"origin":"user","background":false},
                "id":id(number)}),
            &Cancel::never(),
        )
        .unwrap();
    }

    fn rem(&self) -> JobOutcome {
        self.engine
            .run_authorized_job(
                self.grant(),
                serde_json::from_value(json!({"trigger":"manual"})).unwrap(),
                &Cancel::never(),
            )
            .unwrap()
            .outcome
    }
}

#[test]
fn recall_does_not_surface_a_pattern_with_a_forgotten_source() {
    let f = Fixture::new();
    // Three of its four sources stay recalled: the overlap alone would still carry it.
    let mixed = f.pattern("MixedPattern", &[1, 2, 4, 3]);
    f.write_patterns(std::slice::from_ref(&mixed));
    let shown = f.recall();
    assert!(shown.contains("MixedPattern"), "{shown}");
    f.forget(3);
    let after = f.recall();
    assert!(after.contains(card(1)), "{after}");
    assert!(!after.contains("MixedPattern"), "{after}");
    // A pattern that would score lower, without a forgotten source, takes its place.
    let mut clean = f.pattern("CleanPattern", &[1, 2]);
    clean["confidence"] = json!(0.72);
    f.write_patterns(&[mixed, clean]);
    let after = f.recall();
    assert!(after.contains("CleanPattern"), "{after}");
    assert!(!after.contains("MixedPattern"), "{after}");
}

/// A pattern of another agent of the same person is judged by that agent's registry, and a
/// registry that cannot be read degrades the recall like it does for the cards themselves.
#[test]
fn recall_judges_a_pattern_by_the_registry_of_its_agent() {
    let f = Fixture::new();
    let mut shared = f.pattern("SharedPattern", &[1, 2, 3]);
    shared["scope"] = json!("global_user");
    shared["agentId"] = json!("beta");
    f.write_patterns(&[shared]);
    assert!(f.recall().contains("SharedPattern"));
    let row = json!({"schemaVersion":1,"tombstoneId":uuid::Uuid::new_v4(),"memoryId":id(3),
        "canonicalOriginId":id(3),"agentId":"beta","scope":"agent-private",
        "status":"committed","deletedAt":"2026-01-01T00:00:00.000Z",
        "contentFingerprint":content_fingerprint(card(3))});
    let registry = TombstoneRegistry::new(&f.base, "beta").unwrap();
    let path = registry
        .append(&parse_json(&row.to_string()).unwrap())
        .unwrap();
    // The registry is sound: the cards still come, only the pattern of `beta` goes.
    let after = f.recall();
    assert!(after.contains(card(1)), "{after}");
    assert!(!after.contains("SharedPattern"), "{after}");
    fs::write(path, "not a registry line\n").unwrap();
    let damaged = f.recall_result();
    assert_eq!(damaged["degraded"]["reason"], "error", "{damaged}");
    assert!(!damaged.to_string().contains("SharedPattern"), "{damaged}");
}

#[test]
fn rem_dream_does_not_carry_a_pattern_with_a_forgotten_source_forward() {
    let f = Fixture::new();
    let mut tainted = f.pattern("tainted", &[1, 9]);
    // The same topic and participant as the new pattern: without the check it is continued.
    tainted["relatedTopics"] = json!(["garten"]);
    tainted["participants"] = json!(["Nachbar"]);
    let before = f.write_patterns(&[tainted, f.pattern("untouched", &[1, 2])]);
    f.forget(9);
    assert_eq!(f.rem(), JobOutcome::Completed);
    let new = f.appended(&before);
    let names: Vec<_> = new.iter().map(|row| row["patternName"].clone()).collect();
    assert_eq!(names, [json!("Garten"), json!("untouched")], "{new:?}");
    assert_eq!(new[0]["trend"], "neu");
    assert_eq!(new[0]["previousPatternId"], Value::Null);
    assert_eq!(new[1]["trend"], "verschwunden");
}

/// The dream record is durable before the patterns are. A card forgotten in between is not in
/// this week's evidence, so only the check at publication keeps its pattern out.
#[cfg(unix)]
#[test]
fn a_resumed_rem_dream_does_not_publish_a_pattern_whose_source_was_forgotten_since() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let before = f.write_patterns(&[f.pattern("tainted", &[1, 9])]);
    let file = f.patterns_file();
    let mode = |mode| fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
    mode(0o400);
    assert_eq!(f.rem(), JobOutcome::Failed);
    let record = file.parent().unwrap().join("dream-diary.jsonl");
    assert!(
        fs::read_to_string(record).unwrap().contains("tainted"),
        "the interrupted run stored the pattern in its record"
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), before);
    mode(0o600);
    f.forget(9);
    assert_eq!(f.rem(), JobOutcome::Completed);
    let new = f.appended(&before);
    let names: Vec<_> = new.iter().map(|row| row["patternName"].clone()).collect();
    assert_eq!(names, [json!("Garten")], "{new:?}");
}
