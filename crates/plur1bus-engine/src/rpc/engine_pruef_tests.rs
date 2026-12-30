//! Prueftests zu PR #1124 und #1125. Nur im Pruefbaum, nicht fuer den PR.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "fixture assertions"
)]
use super::*;
use crate::embedding::seam::{EmbedHook, REFUSES_MARKED, UNEMBEDDABLE};
use std::{collections::BTreeMap, time::Instant};

/// `REFUSES_MARKED` gilt fuer den ganzen Prozess, also immer nur ein Test damit.
static REFUSING: Mutex<()> = Mutex::new(());
fn refusing() -> std::sync::MutexGuard<'static, ()> {
    REFUSING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn with(turn: TurnRecord, run: &str, messages: &Value) -> TurnRecord {
    let mut value = serde_json::to_value(turn).unwrap();
    value["runId"] = json!(run);
    value["messages"] = messages.clone();
    serde_json::from_value(value).unwrap()
}
fn said(turn: TurnRecord, run: &str, text: &str) -> TurnRecord {
    with(turn, run, &json!([{"role":"user","content":text}]))
}
/// Unter welchen IDs die Nachricht im Neo-Journal steht, je mit der Personenkennung.
fn in_journal(root: &Path, text: &str) -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
    let workspaces = fs::read_dir(root.join("db/_neo/workspaces"));
    for workspace in workspaces.into_iter().flatten().flatten() {
        let journal = fs::read_to_string(workspace.path().join("turn-journal.jsonl"));
        for line in journal.unwrap_or_default().lines() {
            let Ok(row) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            if row["content"] == text {
                let person = row["ownerUserId"].as_str().unwrap_or("").to_owned();
                found.insert(row["id"].as_str().unwrap().to_owned(), person);
            }
        }
    }
    found
}
fn until(what: &str, holds: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !holds() {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}
fn scopes(root: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(root.join("db/_capture-admissions"));
    let mut found: Vec<_> = entries
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir() && !path.ends_with(".leases"))
        .collect();
    found.sort();
    found
}
/// Was beiseite liegt: Grund und ganzer Inhalt.
fn aside(root: &Path) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for scope in scopes(root) {
        let files = fs::read_dir(scope.join("set-aside"));
        for file in files.into_iter().flatten().flatten() {
            if file.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let text = fs::read_to_string(file.path()).unwrap();
            let value: Value = serde_json::from_str(&text).unwrap();
            let reason = value["record"]["setAside"].as_str().unwrap_or("?");
            found.push((reason.to_owned(), text));
        }
    }
    found
}
fn reasons(root: &Path) -> Vec<String> {
    aside(root).into_iter().map(|(reason, _)| reason).collect()
}
fn with_text(root: &Path, text: &str) -> usize {
    let all = aside(root);
    all.iter().filter(|(_, whole)| whole.contains(text)).count()
}
/// Die Akten, die noch warten.
fn waiting(root: &Path) -> usize {
    let base = root.join("db");
    crate::capture::retained_work(&base).unwrap().0.len()
}

/// Ein Host, dessen erste Antwort nach dem Eintrag in Neo auf sich warten laesst: ein Core, der
/// haengt, bevor er neu gestartet wird.
struct Hangs {
    inner: Arc<FakeHost>,
    root: PathBuf,
    text: String,
    entered: AtomicBool,
    release: AtomicBool,
}
impl HostServices for Hangs {
    fn state_dir(&self) -> &Path {
        self.inner.state_dir()
    }
    fn config(&self) -> EngineConfig {
        self.inner.config()
    }
    fn workspace_dir(&self, agent: &AgentId) -> Result<Option<PathBuf>, HostError> {
        if !self.entered.load(Ordering::SeqCst)
            && !in_journal(&self.root, &self.text).is_empty()
            && !self.entered.swap(true, Ordering::SeqCst)
        {
            let end = Instant::now() + Duration::from_secs(60);
            while !self.release.load(Ordering::SeqCst) {
                assert!(Instant::now() < end, "never released");
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        self.inner.workspace_dir(agent)
    }
    fn llm(&self) -> Option<&dyn LlmPort> {
        self.inner.llm()
    }
    fn secrets(&self) -> Option<&dyn SecretPort> {
        self.inner.secrets()
    }
    fn egress(&self) -> &dyn EgressGate {
        self.inner.egress()
    }
    fn emit(&self, event: &str, payload: Value) {
        self.inner.emit(event, payload);
    }
    fn now_ms(&self) -> i64 {
        self.inner.now_ms()
    }
    fn platform(&self) -> &PlatformCapabilities {
        self.inner.platform()
    }
    fn journal_backlog(&self) -> Option<JournalBacklog> {
        self.inner.journal_backlog()
    }
}

/// 1: Der erste Versuch haengt nach dem Eintrag in Neo. Der Core geht, die CLI schreibt die Zeile
/// ins Journal, der naechste Core liefert sie unter der anderen Kennung, solange der erste noch
/// laeuft.
#[test]
fn p01_wiederholung_waehrend_der_erste_versuch_noch_laeuft() {
    let scratch = scratch();
    let root = scratch.path();
    let text = "Please remember that the pruefhafen gate opens at seven in the morning.";
    let host = Arc::new(Hangs {
        inner: neo_host(root),
        root: root.to_path_buf(),
        text: text.into(),
        entered: AtomicBool::new(false),
        release: AtomicBool::new(false),
    });
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    let first = said(live(root), "journal:line", text);
    let cancel = first.cancel.clone();
    let first = engine.capture(first, options()).unwrap();
    until("the first attempt hangs", || {
        host.entered.load(Ordering::SeqCst)
    });
    assert_eq!(in_journal(root, text).len(), 1);
    cancel.cancel();
    let line = engine
        .capture(said(journaled(root), "journal:line", text), options())
        .unwrap();
    std::thread::sleep(Duration::from_secs(1));
    host.release.store(true, Ordering::SeqCst);
    let (first, line) = (done(&first), done(&line));
    std::thread::sleep(Duration::from_secs(4));
    let found = in_journal(root, text);
    eprintln!(
        "P01 first {first}; line {line}; Neo {found:?}; aside {:?}; waiting {}; cards {}",
        reasons(root),
        waiting(root),
        rows(root, "agent").len()
    );
    engine.close(None).unwrap();
    assert_eq!(first["stored"], 0, "{first}");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(reasons(root), Vec::<String>::new());
}

/// 2: Der Anbieter faellt fuer die Karte aus. Neo hat die Nachricht schon, der Aufrufer hoert
/// `capture-incomplete`, und die Zeile kommt spaeter unter der anderen Kennung.
#[test]
fn p02_anbieter_faellt_aus_und_die_zeile_kommt_wieder() {
    let _one = refusing();
    let scratch = scratch();
    let root = scratch.path();
    let text = format!("Please remember that the pruefkran lifts ten tons. {UNEMBEDDABLE}");
    let engine = ProcessEngine::new(neo_host(root), Some(Seam::FlatEmbedder)).unwrap();
    REFUSES_MARKED.store(true, Ordering::SeqCst);
    let first = capture(&engine, said(live(root), "journal:line", &text));
    REFUSES_MARKED.store(false, Ordering::SeqCst);
    let before = in_journal(root, &text);
    let line = capture(&engine, said(journaled(root), "journal:line", &text));
    let found = in_journal(root, &text);
    eprintln!("P02 first {first}; line {line}; before {before:?}; Neo {found:?}");
    engine.close(None).unwrap();
    assert_eq!(first["stored"], 0, "{first}");
    assert!(handled(&line), "{line}");
    assert_eq!(found.len(), 1, "{found:?}");
}

/// 13: Der erste Versuch wird nach Neo abgebrochen, die Akte bleibt. Eine Sekunde spaeter holt
/// der Motor sie nach, aber der Anbieter ist noch weg (deshalb hing der Turn). Danach kommt die
/// Zeile unter der anderen Kennung, und der Anbieter ist wieder da.
#[test]
fn p13_nachholen_ohne_anbieter_schliesst_die_akte() {
    let _one = refusing();
    let scratch = scratch();
    let root = scratch.path();
    let text =
        format!("Please remember that the pruefbagger is parked in hall five. {UNEMBEDDABLE}");
    let engine = ProcessEngine::new(neo_host(root), Some(Seam::FlatEmbedder)).unwrap();
    let first = said(live(root), "journal:line", &text);
    let cancel = first.cancel.clone();
    let once = AtomicBool::new(false);
    let _hook = EmbedHook::on("pruefbagger", move |_, _| {
        if !once.swap(true, Ordering::SeqCst) {
            cancel.cancel();
            std::thread::sleep(Duration::from_millis(500));
        }
    });
    REFUSES_MARKED.store(true, Ordering::SeqCst);
    let first = capture(&engine, first);
    let kept = waiting(root);
    // Fuenf Sekunden Ausfall. Wer in dieser Zeit nachholt, findet keinen Anbieter.
    std::thread::sleep(Duration::from_secs(5));
    let later = waiting(root);
    REFUSES_MARKED.store(false, Ordering::SeqCst);
    let cards = rows(root, "agent").len();
    let line = capture(&engine, said(journaled(root), "journal:line", &text));
    let found = in_journal(root, &text);
    eprintln!(
        "P13 first {first}; Akten danach {kept}, nach dem Ausfall {later}; Karten {cards}; line {line}; Neo {found:?}"
    );
    engine.close(None).unwrap();
    assert_eq!(first["stored"], 0, "{first}");
    assert_eq!(found.len(), 1, "{found:?}");
}

/// Ein Kindprozess mit dem Test `name`; er endet hart, sobald er die Datei `steht` geschrieben hat.
fn child(name: &str, more: &[(&str, &str)]) -> tempfile::TempDir {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path().to_path_buf();
    let name = format!("rpc::engine::capture_tests::abort::pruef::{name}");
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &name, "--nocapture"])
        .env("PRUEF_KIND_ROOT", &root)
        .envs(more.iter().copied())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    until("the child never got there", || root.join("steht").exists());
    child.kill().unwrap();
    child.wait().unwrap();
    scratch
}
fn stands(root: &Path) -> ! {
    fs::write(root.join("steht"), "").unwrap();
    loop {
        std::thread::sleep(Duration::from_secs(1));
    }
}
/// Wie viele Dateien unter den offenen Captures diesen Text enthalten.
fn files_with(root: &Path, text: &str) -> usize {
    fn walk(dir: &Path, text: &str) -> usize {
        let entries = fs::read_dir(dir).into_iter().flatten().flatten();
        entries
            .map(|entry| match entry.path() {
                path if path.is_dir() => walk(&path, text),
                path => usize::from(
                    fs::read(path)
                        .is_ok_and(|bytes| String::from_utf8_lossy(&bytes).contains(text)),
                ),
            })
            .sum()
    }
    walk(&root.join("db/_capture-admissions"), text)
}
const KEPT: &str = "The pruefkeller key hangs behind the door.";
fn kept_turn(root: &Path) -> TurnRecord {
    said(user_turn(root, "owner-a", "run-1"), "run-1", KEPT)
}
/// Der Prozess endet, waehrend Neo auf den Arbeitsbereich wartet: die Akte liegt, sonst nichts.
#[test]
fn p05_kind() {
    let Some(root) = std::env::var_os("PRUEF_KIND_ROOT") else {
        return;
    };
    let root = PathBuf::from(root);
    let engine = ProcessEngine::new(neo_host(&root), Some(Seam::FlatEmbedder)).unwrap();
    let first = said(
        user_turn(&root, "owner-a", "run-0"),
        "run-0",
        "The pruefkeller is dry.",
    );
    assert_eq!(capture(&engine, first)["stored"], 1);
    let workspaces = fs::read_dir(root.join("db/_neo/workspaces")).unwrap();
    let workspace = workspaces
        .map(|entry| entry.unwrap().path())
        .next()
        .unwrap();
    let leases = workspace.join(".native-capture-leases");
    let leases = crate::store::directory::TrustedDirectory::open(&leases).unwrap();
    let _held =
        crate::store::kernel_lease::acquire(&leases, "workspace", &Cancel::never(), &mut || {})
            .unwrap();
    let _second = engine.capture(kept_turn(&root), options()).unwrap();
    until("no record", || waiting(&root) == 1);
    stands(&root);
}
/// 5e: Danach wird der Arbeitsbereich abgeschaltet, und eine Einstellung ist beim naechsten Start
/// anders. Laeuft auf beiden Staenden.
#[test]
fn p05e_absturz_dann_abgeschaltet_und_andere_einstellung() {
    let scratch = child("p05_kind", &[]);
    let root = scratch.path();
    assert_eq!((waiting(root), files_with(root, KEPT)), (1, 1));
    revoke_for(root, &kept_turn(root));
    let host = neo_host(root);
    let mut config = serde_json::to_value(host.config()).unwrap();
    config["duplicateThreshold"] = json!(0.97);
    host.set_config(serde_json::from_value(config).unwrap());
    let engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
    engine_capture::ProcessCapture::open(&engine, &root.join("db")).unwrap();
    recovery_settled(&engine);
    engine.close(None).unwrap();
    let left = files_with(root, KEPT);
    eprintln!(
        "P05e waiting {}; Dateien mit dem Text {left}; die vorhandenen Tests saehen {}; aside {:?}",
        waiting(root),
        // Wie `admissions_with_content` in engine_capture_tests.rs, nur mit diesem Text.
        admission_files(root)
            .iter()
            .filter(|path| fs::read_to_string(path).is_ok_and(|text| text.contains(KEPT)))
            .count(),
        reasons(root)
    );
    assert_eq!(left, 0);
}

#[path = "engine_pruef_neu_tests.rs"]
mod neu;
