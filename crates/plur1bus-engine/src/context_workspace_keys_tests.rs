//! The key file as a request meets it: which key counts, which claims pass, what is refused.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "isolated fixture errors are fatal"
)]

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use serde_json::{json, Value};

use super::super::{user_pool_key, workspace_pool_key, RequestContext};
use super::*;
use crate::{
    contract::{
        testing::FakeHost, EgressGate, EngineConfig, HostError, JournalBacklog, LlmPort,
        PlatformCapabilities, SecretPort,
    },
    neo::merged::Layout,
    rpc::diagnostics::reported,
    store::state_file::StateFile,
};

/// A host that counts the questions about each agent's directory and can leave one unanswered.
struct Probe {
    inner: FakeHost,
    asked_other: AtomicUsize,
    silent: AtomicBool,
}

impl HostServices for Probe {
    fn state_dir(&self) -> &Path {
        self.inner.state_dir()
    }
    fn config(&self) -> EngineConfig {
        self.inner.config()
    }
    fn workspace_dir(&self, agent: &AgentId) -> Result<Option<PathBuf>, HostError> {
        if agent.as_str() == "beta" {
            self.asked_other.fetch_add(1, Ordering::SeqCst);
            if self.silent.load(Ordering::SeqCst) {
                return Err(HostError::Unavailable);
            }
        }
        self.inner.workspace_dir(agent)
    }
    fn llm(&self) -> Option<&dyn LlmPort> {
        None
    }
    fn secrets(&self) -> Option<&dyn SecretPort> {
        None
    }
    fn egress(&self) -> &dyn EgressGate {
        self.inner.egress()
    }
    fn emit(&self, _: &str, _: Value) {}
    fn now_ms(&self) -> i64 {
        0
    }
    fn platform(&self) -> &PlatformCapabilities {
        self.inner.platform()
    }
    fn journal_backlog(&self) -> Option<JournalBacklog> {
        None
    }
}

struct Home {
    _scratch: tempfile::TempDir,
    root: PathBuf,
    host: Probe,
}

fn key_of(directory: &Path) -> String {
    format!("workspace-dir:v1:{}", directory.display())
}

/// A store with the agents alpha, beta and gamma, each with a directory of its own.
fn home() -> Home {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path().to_path_buf();
    let inner = FakeHost::new(
        root.join("state"),
        serde_json::from_value(json!({"baseDbPath": root.join("db")})).unwrap(),
    );
    fs::create_dir_all(root.join("moved-from")).unwrap();
    for agent in ["alpha", "beta", "gamma"] {
        fs::create_dir_all(root.join("db").join(agent)).unwrap();
        fs::create_dir_all(root.join("agents").join(agent)).unwrap();
        inner.set_workspace(&agent.parse().unwrap(), root.join("agents").join(agent));
    }
    reported::take();
    Home {
        _scratch: scratch,
        root,
        host: Probe {
            inner,
            asked_other: AtomicUsize::new(0),
            silent: AtomicBool::new(false),
        },
    }
}

fn entry(agent: &str, key: &str) -> Value {
    json!({"agentId": agent, "workspaceKey": key, "source": "import", "recordedAt": 1_796_083_200_000_u64})
}

fn sharing(agent: &str, key: &str, with: &[&str]) -> Value {
    let mut entry = entry(agent, key);
    entry["sharedWith"] = json!(with);
    entry
}

impl Home {
    fn natural(&self, agent: &str) -> String {
        key_of(&self.root.join("agents").join(agent))
    }

    /// The key alpha brings along.
    fn old(&self) -> String {
        key_of(&self.root.join("moved-from"))
    }

    fn file(&self) -> PathBuf {
        self.root.join("db").join(FILE)
    }

    fn write(&self, agents: &[Value]) {
        StateFile::store(&self.file(), &json!({"schemaVersion": 1, "agents": agents})).unwrap();
    }

    fn write_raw(&self, bytes: &[u8]) {
        self.write(&[]);
        fs::write(self.file(), bytes).unwrap();
    }

    fn build(&self, agent: &str, claim: &str, trust: &str) -> Result<RequestContext, EngineError> {
        RequestContext::build(
            &serde_json::from_value(json!({
                "agentId": agent, "workspace": claim, "channel": "telegram", "accountId": "fixture",
                "user": format!("user:v2:{}", "0".repeat(64)),
                "chat": {"id": "fixture", "kind": "direct"}, "trust": trust
            }))
            .unwrap(),
            &serde_json::from_value(json!({"origin": "user", "background": false})).unwrap(),
            &self.host,
        )
    }

    /// What the Core sends: a proved person and the key of the agent's real directory.
    fn core_request(&self, agent: &str) -> Result<RequestContext, EngineError> {
        self.build(agent, &self.natural(agent), "proved")
    }
}

fn refused(result: Result<RequestContext, EngineError>) -> &'static str {
    match result {
        Ok(context) => panic!("served with {:?}", context.workspace_key),
        Err(error) => refusal(&error).unwrap_or_else(|| panic!("another failure: {error:?}")),
    }
}

fn conflicting(result: Result<RequestContext, EngineError>) -> bool {
    matches!(result, Err(EngineError::Invalid { field, message })
        if field == "workspace" && message == "conflicting workspace identity")
}

fn sha(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

#[test]
fn without_a_file_keys_and_folder_names_are_the_same_bytes_as_before() {
    let home = home();
    let directory = home.root.join("agents").join("alpha");
    let key = format!("workspace-dir:v1:{}", directory.to_str().unwrap());
    // The hashes are worked out here and not taken from the functions under test.
    let pool = format!("w-{}", &sha(&key)[..62]);
    let neo = &sha(&json!(["neo-stable-id-v1", "workspace", key]).to_string())[..20];
    let check = |trust: &str| {
        let context = home.build("alpha", &key, trust).unwrap();
        assert_eq!(context.workspace_key, key);
        assert_eq!(context.workspace_id, key);
        assert_eq!(context.fixed_workspace_path(), None);
        assert_eq!(workspace_pool_key(&context.workspace_key), pool);
        let folder = Layout::for_key(&context.workspace_key).canonical;
        assert!(folder.ends_with(&format!("--{neo}")), "{folder}");
        context
    };
    let before = [check("proved"), check("inferred")];
    let user = &before[0].owner_user_id;
    assert_eq!(user_pool_key(user), format!("u-{}", &sha(user)[..62]));
    assert_eq!(home.host.asked_other.load(Ordering::SeqCst), 0);

    // An entry for somebody else changes nothing for this agent either.
    home.write(&[entry("beta", &home.old())]);
    assert_eq!([check("proved"), check("inferred")], before);
    assert!(reported::take().is_empty());
}

#[test]
fn an_agent_with_an_entry_keeps_its_key_in_another_directory() {
    let home = home();
    for key in [home.old(), "workspace:v1:garden".to_owned()] {
        home.write(&[entry("alpha", &key)]);
        for (claim, trust) in [
            (home.natural("alpha"), "proved"),
            (key.clone(), "proved"),
            (home.natural("alpha"), "inferred"),
            // An inferred claim is not read, with or without the file.
            ("workspace:v1:elsewhere".to_owned(), "inferred"),
        ] {
            let context = home.build("alpha", &claim, trust).unwrap();
            assert_eq!(context.workspace_key, key, "{claim} {trust}");
            assert_eq!(context.workspace_id, key);
            let path = key.strip_prefix("workspace-dir:v1:").unwrap_or(&key);
            assert_eq!(context.fixed_workspace_path(), Some(path));
        }
    }
    assert!(reported::take().is_empty());
}

#[test]
fn every_other_claimed_workspace_is_still_refused() {
    let home = home();
    home.write(&[entry("alpha", &home.old())]);
    let inside = home.root.join("agents").join("alpha").join("inside");
    fs::create_dir_all(&inside).unwrap();
    for claim in [
        home.natural("beta"),
        key_of(&home.root.join("agents")),
        key_of(&inside),
        key_of(&home.root.join("nowhere")),
        "workspace:v1:garden".to_owned(),
    ] {
        assert!(
            conflicting(home.build("alpha", &claim, "proved")),
            "{claim}"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_claim_through_a_link_to_the_agents_directory_means_that_directory() {
    let home = home();
    home.write(&[entry("alpha", &home.old())]);
    let link = home.root.join("link");
    std::os::unix::fs::symlink(home.root.join("agents"), &link).unwrap();
    let context = home.build("alpha", &key_of(&link.join("alpha")), "proved");
    assert_eq!(context.unwrap().workspace_key, home.old());
    assert!(conflicting(home.build(
        "alpha",
        &key_of(&link.join("beta")),
        "proved"
    )));
}

/// KNOWN-GAP, older than the key file: Node's `realpathSync` keeps the spelling it was given,
/// the system function answers with the one on the disk. Where the file system does not tell
/// the two apart, a home typed in another spelling makes the Core claim another key than the
/// engine finds. Without a file that stays as it was; an agent with an entry is served.
#[test]
fn another_spelling_of_the_directory_is_refused_only_without_an_entry() {
    let home = home();
    let typed = home.root.join("AGENTS").join("Alpha");
    if fs::canonicalize(&typed).is_err() {
        return; // This file system tells the spellings apart.
    }
    if cfg!(windows) {
        return; // There the engine keeps the given spelling as Node does.
    }
    home.host
        .inner
        .set_workspace(&"alpha".parse().unwrap(), typed.clone());
    let claim = key_of(&typed);
    assert!(conflicting(home.build("alpha", &claim, "proved")));
    home.write(&[entry("alpha", &home.old())]);
    let context = home.build("alpha", &claim, "proved").unwrap();
    assert_eq!(context.workspace_key, home.old());
}

/// Nobody is served from a file that cannot be trusted: not the agent with an entry, not one
/// without, and an inferred request does not go on without a workspace.
fn assert_unusable(home: &Home, category: &'static str) {
    for agent in ["alpha", "beta"] {
        for trust in ["proved", "inferred"] {
            assert_eq!(
                refused(home.build(agent, &home.natural(agent), trust)),
                UNUSABLE,
                "{category} {agent} {trust}"
            );
            assert_eq!(reported::take(), [("workspace-keys", category)]);
        }
    }
}

#[test]
fn a_damaged_file_refuses_every_request_that_needs_a_workspace() {
    let home = home();
    let old = home.old();
    let good = entry("alpha", &old);
    let with = |field: &str, value: Value| {
        let mut changed = good.clone();
        changed[field] = value;
        json!({"schemaVersion": 1, "agents": [changed]})
    };
    let mut without_source = good.clone();
    without_source.as_object_mut().unwrap().remove("source");
    let file = |agents: Value| json!({"schemaVersion": 1, "agents": agents});
    let cases = [
        ("damaged", json!([])),
        ("damaged", json!({"agents": [good]})),
        ("damaged", json!({"schemaVersion": 1})),
        (
            "damaged",
            json!({"schemaVersion": 1, "agents": [good], "more": 1}),
        ),
        ("damaged", file(json!([without_source]))),
        ("damaged", with("source", json!("guessed"))),
        ("damaged", with("note", json!("x"))),
        ("damaged", with("recordedAt", json!(0))),
        ("damaged", with("agentId", json!("../alpha"))),
        ("damaged", with("workspaceKey", json!(""))),
        ("damaged", with("workspaceKey", json!("garden"))),
        ("damaged", with("workspaceKey", json!(format!(" {old}")))),
        (
            "damaged",
            with("workspaceKey", json!("workspace-dir:v2:/x")),
        ),
        (
            "unknown-version",
            json!({"schemaVersion": 2, "agents": [good]}),
        ),
        ("unknown-version", json!({"schemaVersion": 2, "people": {}})),
        ("agent-listed-twice", file(json!([good, good]))),
        (
            "agent-listed-twice",
            file(json!([good, entry("alpha", "workspace:v1:garden")])),
        ),
        (
            "sharing-not-declared",
            file(json!([good, entry("beta", &old)])),
        ),
        (
            "sharing-not-declared",
            file(json!([
                sharing("alpha", &old, &["beta"]),
                entry("beta", &old)
            ])),
        ),
        (
            "sharing-not-declared",
            file(json!([sharing("alpha", &old, &["beta"])])),
        ),
        (
            "sharing-not-declared",
            file(json!([
                sharing("alpha", &old, &["beta", "beta"]),
                sharing("beta", &old, &["alpha"])
            ])),
        ),
    ];
    for (category, value) in cases {
        home.write_raw(value.to_string().as_bytes());
        assert_unusable(&home, category);
    }
    let text = file(json!([good])).to_string();
    let twice = text.replacen("\"agentId\"", "\"agentId\":\"beta\",\"agentId\"", 1);
    let large = format!("{text}{}", " ".repeat(1024 * 1024));
    for bytes in [
        b"".as_slice(),
        b"{",
        b"\xff\xfe",
        twice.as_bytes(),
        large.as_bytes(),
    ] {
        home.write_raw(bytes);
        assert_unusable(&home, "damaged");
    }
    // A request without any workspace does not need the file.
    let nobody = home.build("delta", "workspace:v1:x", "inferred").unwrap();
    assert_eq!(nobody.workspace_key, "");
    // One that only claims a workspace does.
    assert_eq!(
        refused(home.build("delta", "workspace:v1:x", "proved")),
        UNUSABLE
    );
    home.write(&[good]);
    assert_eq!(home.core_request("alpha").unwrap().workspace_key, old);
}

#[test]
fn something_else_in_the_files_place_is_refused() {
    let home = home();
    home.write(&[]);
    fs::remove_file(home.file()).unwrap();
    fs::create_dir(home.file()).unwrap();
    for agent in ["alpha", "beta"] {
        assert_eq!(refused(home.core_request(agent)), UNUSABLE);
    }
}

/// A file that was there and is gone does not hand the agents over to their directories. An
/// empty list does, because somebody wrote it.
#[test]
fn a_file_that_disappears_refuses_until_it_is_back() {
    for damaged in [false, true] {
        let home = home();
        assert_eq!(
            home.core_request("beta").unwrap().workspace_key,
            home.natural("beta")
        );
        home.write(&[entry("alpha", &home.old())]);
        if damaged {
            home.write_raw(b"{");
            assert_unusable(&home, "damaged");
        } else {
            assert!(home.core_request("alpha").is_ok());
        }
        fs::remove_file(home.file()).unwrap();
        assert_unusable(&home, "file-gone");
        // Its folder with it, too.
        fs::remove_dir(home.file().parent().unwrap()).unwrap();
        assert_unusable(&home, "file-gone");
        // Another store of the same process never had one.
        let other = self::home();
        assert!(other.core_request("alpha").is_ok());

        home.write(&[entry("alpha", &home.old())]);
        assert_eq!(
            home.core_request("alpha").unwrap().workspace_key,
            home.old()
        );
        home.write(&[]);
        for agent in ["alpha", "beta"] {
            let context = home.core_request(agent).unwrap();
            assert_eq!(context.workspace_key, home.natural(agent));
        }
    }
}

#[cfg(unix)]
#[test]
fn a_file_others_could_have_touched_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let home = home();
    home.write(&[entry("alpha", &home.old())]);
    let mode = |mode| fs::set_permissions(home.file(), fs::Permissions::from_mode(mode)).unwrap();
    assert_eq!(
        fs::metadata(home.file()).unwrap().permissions().mode() & 0o777,
        0o600
    );
    for open in [0o640, 0o604, 0o620, 0o602] {
        mode(open);
        assert_unusable(&home, "untrusted-file");
    }
    mode(0o000);
    assert_unusable(&home, "unreadable");
    mode(0o600);
    assert_eq!(
        home.core_request("alpha").unwrap().workspace_key,
        home.old()
    );

    let aside = home.root.join("aside.json");
    fs::rename(home.file(), &aside).unwrap();
    std::os::unix::fs::symlink(&aside, home.file()).unwrap();
    assert_unusable(&home, "untrusted-file");
    // A link to nothing is not "no file".
    fs::remove_file(&aside).unwrap();
    assert_unusable(&home, "untrusted-file");
}

#[test]
fn a_key_that_is_another_agents_directory_refuses_both() {
    let home = home();
    home.write(&[entry("alpha", &home.natural("beta"))]);
    for agent in ["alpha", "beta"] {
        for trust in ["proved", "inferred"] {
            let result = home.build(agent, &home.natural(agent), trust);
            assert_eq!(refused(result), CONFLICT, "{agent} {trust}");
            assert_eq!(
                reported::take(),
                [("workspace-keys", "key-of-another-agent")]
            );
        }
    }
    // The third agent has nothing to do with it.
    let gamma = home.core_request("gamma").unwrap();
    assert_eq!(gamma.workspace_key, home.natural("gamma"));

    // An entry of its own does not free beta's directory: its rows from before are there.
    home.write(&[
        entry("alpha", &home.natural("beta")),
        entry("beta", &home.old()),
    ]);
    assert_eq!(refused(home.core_request("alpha")), CONFLICT);
}

#[test]
fn an_agent_whose_directory_is_gone_still_owns_its_key() {
    let home = home();
    home.write(&[entry("alpha", &home.natural("beta"))]);
    fs::remove_dir(home.root.join("agents/beta")).unwrap();
    assert_eq!(refused(home.core_request("alpha")), CONFLICT);
}

#[test]
fn agents_of_a_namespace_are_known_too() {
    let home = home();
    fs::rename(home.root.join("db/beta"), home.root.join("aside")).unwrap();
    fs::create_dir_all(home.root.join("db/current/beta")).unwrap();
    home.write(&[entry("alpha", &home.natural("beta"))]);
    assert_eq!(refused(home.core_request("alpha")), CONFLICT);
}

#[test]
fn a_host_that_does_not_answer_about_another_agent_leaves_the_question_open() {
    let home = home();
    home.write(&[entry("alpha", &home.old())]);
    home.host.silent.store(true, Ordering::SeqCst);
    for _ in 0..2 {
        assert!(matches!(
            home.core_request("alpha"),
            Err(EngineError::Host(HostError::Unavailable))
        ));
    }
    assert_eq!(home.host.asked_other.load(Ordering::SeqCst), 2);
    home.host.silent.store(false, Ordering::SeqCst);
    for _ in 0..3 {
        assert_eq!(
            home.core_request("alpha").unwrap().workspace_key,
            home.old()
        );
    }
    // The good answer is kept, so later requests do not ask again.
    assert_eq!(home.host.asked_other.load(Ordering::SeqCst), 3);
    home.host.silent.store(true, Ordering::SeqCst);
    assert!(home.core_request("alpha").is_ok());

    // Another version of the file asks anew.
    home.write(&[entry("alpha", &home.natural("beta"))]);
    assert!(matches!(
        home.core_request("alpha"),
        Err(EngineError::Host(HostError::Unavailable))
    ));
    home.host.silent.store(false, Ordering::SeqCst);
    assert_eq!(refused(home.core_request("alpha")), CONFLICT);
}

/// The kept answer cannot go stale to anyone's harm: whoever comes into the directory later is
/// refused before it can store under the key.
#[test]
fn an_agent_that_comes_into_the_directory_later_is_refused() {
    let home = home();
    home.write(&[entry("alpha", &home.old())]);
    assert!(home.core_request("alpha").is_ok());
    home.host
        .inner
        .set_workspace(&"delta".parse().unwrap(), home.root.join("moved-from"));
    for trust in ["proved", "inferred"] {
        let late = home.build("delta", &home.old(), trust);
        assert_eq!(refused(late), CONFLICT, "{trust}");
    }
    // Nor does it get the key by claiming it without a directory.
    let claimed = home.build("epsilon", &home.old(), "proved");
    assert_eq!(refused(claimed), CONFLICT);
    assert_eq!(
        home.core_request("alpha").unwrap().workspace_key,
        home.old()
    );
}

#[test]
fn two_agents_share_a_key_only_when_both_entries_say_so() {
    let home = home();
    let old = home.old();
    home.write(&[
        sharing("alpha", &old, &["beta"]),
        sharing("beta", &old, &["alpha"]),
    ]);
    for agent in ["alpha", "beta"] {
        assert_eq!(home.core_request(agent).unwrap().workspace_key, old);
    }
    assert_eq!(
        home.core_request("gamma").unwrap().workspace_key,
        home.natural("gamma")
    );
    // The key may be the directory of one of them.
    let key = home.natural("beta");
    home.write(&[
        sharing("alpha", &key, &["beta"]),
        sharing("beta", &key, &["alpha"]),
    ]);
    for agent in ["alpha", "beta"] {
        assert_eq!(home.core_request(agent).unwrap().workspace_key, key);
    }
    // But not that of a third.
    let key = home.natural("gamma");
    home.write(&[
        sharing("alpha", &key, &["beta"]),
        sharing("beta", &key, &["alpha"]),
    ]);
    for agent in ["alpha", "beta", "gamma"] {
        assert_eq!(refused(home.core_request(agent)), CONFLICT, "{agent}");
    }
}

/// An agent without an entry shares a recorded key only from inside that directory, and only
/// while everybody who holds the key works there. Naming the key is not enough.
#[test]
fn a_recorded_key_is_shared_by_working_there_and_not_by_a_claim() {
    let home = home();
    let set = |agent: &str, at: &str| {
        home.host
            .inner
            .set_workspace(&agent.parse().unwrap(), home.root.join(at));
    };
    let mut holder = entry("alpha", &home.old());
    holder["source"] = json!("recorded");
    set("alpha", "moved-from");
    set("beta", "moved-from");
    home.write(std::slice::from_ref(&holder));
    for agent in ["alpha", "beta"] {
        let context = home.build(agent, &home.old(), "proved").unwrap();
        assert_eq!(context.workspace_key, home.old(), "{agent}");
        assert_eq!(context.fixed_workspace_path(), None);
    }
    assert_eq!(
        refused(home.build("epsilon", &home.old(), "proved")),
        CONFLICT
    );
    // The holder does not answer: that is no permission.
    home.write(&[holder.clone(), entry("gamma", "workspace:v1:garden")]);
    home.host.silent.store(true, Ordering::SeqCst);
    assert!(matches!(
        home.build("alpha", &home.old(), "proved"),
        Err(EngineError::Host(HostError::Unavailable))
    ));
    home.host.silent.store(false, Ordering::SeqCst);
    // The holder has left before the other came.
    set("alpha", "agents/alpha");
    for agent in ["alpha", "beta"] {
        assert_eq!(
            refused(home.build(agent, &home.old(), "proved")),
            CONFLICT,
            "{agent}"
        );
    }
}

/// The engine writes the first entry while a request is between "there is no file" and "was there one?".
/// The request is served, and with the file; only a file that is still missing after that is gone.
#[test]
fn a_file_written_while_a_request_looks_is_not_a_lost_one() {
    for noted in [true, false] {
        let home = home();
        let base = home.root.join("db");
        let key = home.natural("alpha");
        let write = {
            let (base, key) = (base.clone(), key.clone());
            move || {
                STOP_BEFORE_NOTES.set(!noted);
                record(&base, &key, &["alpha".to_owned()], 1).unwrap();
                STOP_BEFORE_NOTES.set(false);
            }
        };
        AFTER_MISSING.set(Some(Box::new(write)));
        let context = home.core_request("alpha").unwrap();
        assert_eq!(context.workspace_key, key, "{noted}");
        assert!(reported::take().is_empty(), "{noted}");
        assert!(load(&home.host).unwrap().is_some());

        fs::remove_file(home.file()).unwrap();
        AFTER_MISSING.set(Some(Box::new(|| {})));
        assert_eq!(refused(home.core_request("alpha")), UNUSABLE);
        assert_eq!(reported::take(), [("workspace-keys", "file-gone")]);
    }
}

/// The engine writes the entry of a second agent and its note after a request of that agent has read
/// the file. The note is newer than what the request knows, and no sign that an entry was lost.
#[test]
fn an_entry_written_after_the_file_was_read_is_not_a_lost_one() {
    let home = home();
    let base = home.root.join("db");
    let add = |agent: &str| {
        record(&base, &home.natural(agent), &[agent.to_owned()], 1).unwrap();
    };
    add("alpha");
    let earlier = load(&home.host).unwrap().unwrap();
    let beta: AgentId = "beta".parse().unwrap();
    add("beta");
    earlier
        .require_unclaimed(&home.host, &beta, &home.natural("beta"), true)
        .unwrap();
    assert!(reported::take().is_empty());

    // Another key than the one that was written down is still refused.
    let other = earlier.require_unclaimed(&home.host, &beta, &home.natural("gamma"), true);
    assert_eq!(refusal(&other.unwrap_err()), Some(UNUSABLE));
    assert_eq!(reported::take(), [("workspace-keys", "entry-gone")]);
    // So is an entry that is really gone.
    let alone = fs::read(home.file()).unwrap();
    let mut alone: Value = serde_json::from_slice(&alone).unwrap();
    alone["agents"]
        .as_array_mut()
        .unwrap()
        .retain(|entry| entry["agentId"] == "alpha");
    StateFile::store(&home.file(), &alone).unwrap();
    assert_eq!(refused(home.core_request("beta")), UNUSABLE);
    assert_eq!(reported::take(), [("workspace-keys", "entry-gone")]);
}

/// `cargo test -p plur1bus-engine --release --lib -- --ignored --nocapture key_file_cost`
#[test]
#[ignore = "measurement"]
#[allow(clippy::print_stderr, reason = "the measurement is the output")]
fn key_file_cost() {
    let home = home();
    let measure = |label: &str| {
        let rounds = 20_000_u32;
        home.core_request("alpha").unwrap();
        let started = std::time::Instant::now();
        for _ in 0..rounds {
            home.core_request("alpha").unwrap();
        }
        eprintln!("{label}: {:?} per context", started.elapsed() / rounds);
        let started = std::time::Instant::now();
        for _ in 0..rounds {
            load(&home.host).unwrap();
        }
        eprintln!("{label}: {:?} of that in load", started.elapsed() / rounds);
    };
    measure("no file");
    let file = |others: usize| {
        let mut agents = vec![entry("alpha", &home.old())];
        agents.extend(
            (0..others).map(|n| entry(&format!("other-{n}"), &format!("workspace:v1:other-{n}"))),
        );
        home.write(&agents);
    };
    file(0);
    measure("one entry");
    file(9);
    measure("ten entries");
}
