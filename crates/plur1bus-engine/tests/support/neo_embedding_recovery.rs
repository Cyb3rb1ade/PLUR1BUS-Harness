//! Prepared publications preserve original caller grants and exact old/new file states.
use super::*;
use plur1bus_engine::text::{
    js::JsString,
    json::{parse_json, write_json, TolerantJsonValue as Json},
};
pub(super) struct Interrupt {
    pub directory: PathBuf,
    pub stop: AtomicBool,
    pub phase: String,
}
impl Interrupt {
    pub fn reached(&self) -> bool {
        match self.phase.as_str() {
            "prepared" => fs::read_dir(&self.directory).is_ok_and(|mut e| {
                e.any(|v| {
                    v.unwrap()
                        .file_name()
                        .to_string_lossy()
                        .starts_with("native-embedding-pending-")
                })
            }),
            "vectors" => {
                fs::metadata(self.directory.join("vectors.0.f32")).is_ok_and(|m| m.len() > 0)
            }
            "manifest" => self.directory.join("vector-index.json").exists(),
            "target" => rows(&self.directory, "memory-candidates.jsonl")
                .iter()
                .any(|r| r["embeddingStatus"] == "fresh"),
            "queue" => rows(&self.directory, "embedding-queue.jsonl")
                .iter()
                .any(|r| r["status"] == "done"),
            _ => panic!("unknown fixture boundary"),
        }
    }
}
impl CapturePolicy for Interrupt {
    fn allowed(&self, ctx: &RequestContext) -> Result<bool, EngineError> {
        Ok(!(self.stop.load(Ordering::SeqCst) && ctx.chat_id() == "fixture" && self.reached()))
    }
}
pub(super) fn prepare(phase: &str) -> (Fixture, Arc<Interrupt>, EmbeddingDrain) {
    let f = setup();
    f.journal
        .process(&f.turn, &f.context, &Cancel::never())
        .unwrap();
    let policy = Arc::new(Interrupt {
        directory: f.directory.clone(),
        stop: AtomicBool::new(true),
        phase: phase.into(),
    });
    let mood = Arc::new(plur1bus_engine::capture::emotion_pool::EmotionalPool::new(
        f.host.clone(),
        json!({}),
    ));
    let episodes =
        Arc::new(EpisodeStore::open(f.root.path(), f.host.clone(), policy.clone(), mood).unwrap());
    let provider = Arc::new(Embedder::new());
    let worker = EmbeddingDrain::new(episodes, Some(provider.clone())).unwrap();
    assert!(worker
        .drain(
            &f.turn.principal,
            &f.turn.agent,
            &DrainOptions {
                impact: Impact::All,
                ..Default::default()
            },
            &Cancel::never()
        )
        .is_err());
    assert_eq!(provider.calls.lock().unwrap().len(), 12);
    (f, policy, worker)
}
pub(super) fn expected_vectors(f: &Fixture) -> Vec<u8> {
    use base64::Engine;
    let value: Value = serde_json::from_slice(
        &fs::read(native_file(&f.directory, "native-embedding-pending-")).unwrap(),
    )
    .unwrap();
    base64::engine::general_purpose::STANDARD
        .decode(value["plan"]["vectors"]["suffix"].as_str().unwrap())
        .unwrap()
}
#[test]
fn recovery_cannot_borrow_later_chat_authority_and_new_capture_goes_on() {
    let (f, policy, worker) = prepare("prepared");
    let path = native_file(&f.directory, "native-embedding-pending-");
    let original = fs::read(&path).unwrap();
    let mut later = serde_json::to_value(&f.turn).unwrap();
    later["principal"]["chat"]["id"] = json!("later-chat");
    let later: TurnRecord = serde_json::from_value(later).unwrap();
    assert!(worker
        .drain(
            &later.principal,
            &later.agent,
            &DrainOptions::default(),
            &Cancel::never()
        )
        .is_err());
    assert_eq!(fs::read(&path).unwrap(), original);
    // A turn of the same person does not wait for the plan, and leaves it as it is.
    let before = rows(&f.directory, "embedding-queue.jsonl").len();
    let mut next = f.turn.clone();
    next.run_id = Some("run-beside".into());
    next.messages = serde_json::from_value(json!([
        {"role":"user","content":"Remember that the harbour project moves its crates on Monday"}
    ]))
    .unwrap();
    let recorded = f
        .journal
        .record(&next, &f.context, &Cancel::never())
        .unwrap();
    assert_eq!(recorded.turns, 1);
    let added = rows(&f.directory, "embedding-queue.jsonl").len() - before;
    assert!(added > 0);
    assert_eq!(fs::read(&path).unwrap(), original);
    policy.stop.store(false, Ordering::SeqCst);
    worker
        .drain(
            &later.principal,
            &later.agent,
            &DrainOptions {
                impact: Impact::All,
                ..Default::default()
            },
            &Cancel::never(),
        )
        .unwrap();
    let value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert!(value["plan"].is_null());
    // The entries of the plan and the new ones, each settled once.
    let queue = rows(&f.directory, "embedding-queue.jsonl");
    assert_eq!(queue.len(), 24 + 2 * added);
    assert_eq!(
        queue.iter().filter(|row| row["status"] == "done").count(),
        12 + added
    );
}
#[test]
fn exact_partial_binary_suffix_is_resumed_without_any_provider_call() {
    let (f, policy, _) = prepare("vectors");
    let expected = expected_vectors(&f);
    fs::write(f.directory.join("vectors.0.f32"), &expected[..17]).unwrap();
    policy.stop.store(false, Ordering::SeqCst);
    let provider = Arc::new(Embedder::new());
    let worker = drain(&f, provider.clone());
    assert_eq!(
        worker
            .drain(
                &f.turn.principal,
                &f.turn.agent,
                &DrainOptions {
                    impact: Impact::All,
                    ..Default::default()
                },
                &Cancel::never()
            )
            .unwrap()
            .processed,
        0
    );
    assert!(provider.calls.lock().unwrap().is_empty());
    assert_eq!(
        fs::read(f.directory.join("vectors.0.f32")).unwrap(),
        expected
    );
}
#[test]
fn corrupt_vector_tail_source_or_plan_is_retained_without_further_publication() {
    for corruption in ["tail", "source", "owner", "space", "manifest", "payload"] {
        let (f, policy, _) = prepare("vectors");
        policy.stop.store(false, Ordering::SeqCst);
        let path = native_file(&f.directory, "native-embedding-pending-");
        let mut plan: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        match corruption {
            "tail" => {
                let mut b = fs::read(f.directory.join("vectors.0.f32")).unwrap();
                b[0] ^= 1;
                fs::write(f.directory.join("vectors.0.f32"), b).unwrap();
            }
            "source" => {
                let mut r = rows(&f.directory, "memory-candidates.jsonl");
                r[0]["statement"] = json!("changed after plan");
                fs::write(
                    f.directory.join("memory-candidates.jsonl"),
                    r.iter().map(|v| format!("{v}\n")).collect::<String>(),
                )
                .unwrap();
            }
            "owner" => {
                plan["plan"]["caller"]["principal"]["user"] = json!(harness_user_principal("two"))
            }
            "space" => {
                plan["plan"]["vectors"]["space"]["workspaceIdentity"] = json!("foreign-workspace")
            }
            "manifest" => plan["plan"]["vectors"]["manifest"]["entries"]
                .as_object_mut()
                .unwrap()
                .clear(),
            _ => plan["plan"]["changes"][0]["after"]["statement"] = json!("invented replacement"),
        }
        fs::write(&path, serde_json::to_vec(&plan).unwrap()).unwrap();
        // RE-D159: a corrupt plan or source closes only its own binding's plans (removed);
        // nothing is published from it and the recovery as a whole does not fail.
        let report = f.journal.recover_pending(&Cancel::never()).unwrap();
        assert_eq!(report.closed, 1, "{corruption}");
        assert!(!path.exists(), "{corruption}");
        assert!(!f.directory.join("vector-index.json").exists());
    }
}
#[cfg(unix)]
#[test]
fn sidecar_symlinks_and_hardlinks_are_not_written() {
    for hard in [false, true] {
        let (f, policy, _) = prepare("vectors");
        policy.stop.store(false, Ordering::SeqCst);
        let path = f.directory.join("vectors.0.f32");
        let outside = f.root.path().join("outside-vectors");
        fs::rename(&path, &outside).unwrap();
        let before = fs::read(&outside).unwrap();
        if hard {
            fs::hard_link(&outside, &path).unwrap();
        } else {
            std::os::unix::fs::symlink(&outside, &path).unwrap();
        }
        // RE-D159: the linked sidecar closes this binding's plans; nothing is written through it.
        let report = f.journal.recover_pending(&Cancel::never()).unwrap();
        assert_eq!(report.closed, 1, "hard: {hard}");
        assert_eq!(fs::read(outside).unwrap(), before);
    }
}

#[test]
fn another_principal_cannot_append_behind_an_unfinished_shared_vector_prefix() {
    let (f, policy, _) = prepare("manifest");
    let vector = fs::read(f.directory.join("vectors.0.f32")).unwrap();
    let other = turn(f.root.path(), "two");
    // Construct a worker before the interruption's original grant is revoked. Its per-call
    // recovery path still must see every foreign pending vector publication in this directory.
    policy.stop.store(false, Ordering::SeqCst);
    let mood = Arc::new(plur1bus_engine::capture::emotion_pool::EmotionalPool::new(
        f.host.clone(),
        json!({}),
    ));
    let other_store =
        Arc::new(EpisodeStore::open(f.root.path(), f.host.clone(), policy, mood).unwrap());
    // Startup recovery is deliberately allowed to complete the original owner's plan first.
    // The stronger per-call fence is tested below against a new plan introduced after open.
    let provider = Arc::new(Embedder::new());
    let pending_path = native_file(&f.directory, "native-embedding-pending-");
    let pending = fs::read(&pending_path).unwrap();
    let worker = EmbeddingDrain::new(other_store, Some(provider.clone())).unwrap();
    fs::write(&pending_path, pending).unwrap();
    assert!(worker
        .drain(
            &other.principal,
            &other.agent,
            &DrainOptions::default(),
            &Cancel::never()
        )
        .is_err());
    assert!(provider.calls.lock().unwrap().is_empty());
    assert_eq!(fs::read(f.directory.join("vectors.0.f32")).unwrap(), vector);
}

/// The value at `path`.
fn at<'a>(value: &'a mut Json, path: &[&str]) -> &'a mut Json {
    path.iter().fold(value, |value, key| match value {
        Json::Object(fields) => {
            let key = JsString::from(*key);
            &mut fields.iter_mut().find(|(name, _)| *name == key).unwrap().1
        }
        _ => panic!("{key}"),
    })
}
/// `plan` from before the root had an ID, for the directories `/a` or `/b`.
fn earlier_plan(plan: &str, dir: &str, stale: bool) -> (String, String) {
    let (file, digest) = former::former_file(plan, dir, dir);
    let mut file = parse_json(&file).unwrap();
    let ownership = at(&mut file, &["ownership"]).clone();
    let Json::Object(space) = at(&mut file, &["plan", "vectors", "space"]) else {
        panic!("a plan without a vector space");
    };
    let before = space.len();
    space.retain(|(name, _)| *name != JsString::from("neoRootId"));
    assert_eq!(space.len(), before - 1);
    let Json::Object(own) = ownership else {
        panic!("a plan without an owner");
    };
    let paths = [
        "workspaceDirectory",
        "neoRoot",
        "workspaceFileIdentity",
        "neoRootFileIdentity",
    ]
    .map(JsString::from);
    space.extend(own.into_iter().filter(|(name, _)| paths.contains(name)));
    *at(&mut file, &["plan", "vectors", "space", "version"]) = Json::Number("1".into());
    if stale {
        // Made for a vector file that went on since.
        let after = at(&mut file, &["plan", "vectors", "manifest"]).clone();
        *at(&mut file, &["plan", "vectors", "oldManifest"]) = after;
        *at(&mut file, &["plan", "vectors", "manifest", "entries"]) = Json::Object(Vec::new());
    }
    (write_json(&file), digest)
}

/// Two plans from before the root had an ID, of one owner at two paths. One that fits the vector
/// file goes on without asking the provider again. What no plan covers is still in the queue.
#[test]
fn nothing_is_left_unembedded_when_several_open_plans_meet() {
    for fits in [true, false] {
        let (f, policy, _) = prepare("prepared");
        policy.stop.store(false, Ordering::SeqCst);
        let path = native_file(&f.directory, "native-embedding-pending-");
        let plan = fs::read_to_string(&path).unwrap();
        fs::remove_file(path).unwrap();
        for (dir, stale) in [("/a", !fits), ("/b", true)] {
            let (plan, digest) = earlier_plan(&plan, dir, stale);
            let file = format!("native-embedding-pending-{digest}.json");
            fs::write(f.directory.join(file), plan).unwrap();
        }
        let checkpoint = native_file(&f.directory, "native-hook-state-");
        let state = fs::read_to_string(&checkpoint).unwrap();
        let (state, digest) = former::former_file(&state, "/a", "/a");
        fs::remove_file(checkpoint).unwrap();
        let file = format!("native-hook-state-{digest}.json");
        fs::write(f.directory.join(file), state).unwrap();
        fs::remove_file(native_file(&f.directory, "native-capture-pending-")).unwrap();
        fs::remove_file(native_file(&f.directory, "native-episode-pending-")).unwrap();
        fs::remove_file(f.root.path().join("root-id.json")).unwrap();

        let provider = Arc::new(Embedder::new());
        drain(&f, provider.clone())
            .drain(
                &f.turn.principal,
                &f.turn.agent,
                &DrainOptions {
                    impact: Impact::All,
                    ..Default::default()
                },
                &Cancel::never(),
            )
            .unwrap();
        let asked = provider.calls.lock().unwrap().len();
        assert_eq!(asked, if fits { 0 } else { 12 });
        let mut status = std::collections::BTreeMap::new();
        for row in rows(&f.directory, "embedding-queue.jsonl") {
            status.insert(row["id"].to_string(), row["status"].clone());
        }
        assert_eq!(status.len(), 12);
        assert!(status.values().all(|status| status == "done"), "{status:?}");
    }
}
