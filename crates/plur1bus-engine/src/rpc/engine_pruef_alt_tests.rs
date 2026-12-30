//! Zum Vergleich: dieselben Ablaeufe auf main.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "fixture assertions"
)]
use super::*;

const FIRST: &str = "The first pruefregal is red.";
const SECOND: &str = "The second pruefregal is green.";
const THIRD: &str = "The third pruefregal is blue.";

/// Ein Host, dessen Neo-Schritte eine Sekunde auf den Arbeitsbereich warten.
fn impatient(root: &Path) -> Arc<FakeHost> {
    let host = neo_host(root);
    let mut config = serde_json::to_value(host.config()).unwrap();
    config["neo"]["agentEndBudgetMs"] = json!(1000);
    host.set_config(serde_json::from_value(config).unwrap());
    host
}

fn opened(host: &Arc<FakeHost>, root: &Path) -> ProcessEngine {
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    engine_capture::ProcessCapture::open(&engine, &root.join("db")).unwrap();
    recovery_settled(&engine);
    engine
}

fn by_a(root: &Path, run: &str, text: &str) -> TurnRecord {
    said(user_turn(root, "owner-a", run), run, text)
}

fn partition(root: &Path) -> PathBuf {
    let workspaces = fs::read_dir(root.join("db/_neo/workspaces")).unwrap();
    let mut found: Vec<_> = workspaces.map(|entry| entry.unwrap().path()).collect();
    assert_eq!(found.len(), 1);
    found.remove(0)
}

/// Beide Sperren, die jeder Schreiber des Arbeitsbereichs nimmt.
struct Holder(
    #[allow(dead_code, reason = "held")] crate::store::kernel_lease::KernelLease,
    #[allow(dead_code, reason = "held")] crate::store::lock::LockGuard,
);

fn hold(root: &Path) -> Holder {
    use crate::store::{directory::TrustedDirectory, kernel_lease, lock::Lock};
    let partition = partition(root);
    let leases = TrustedDirectory::open(&partition.join(".native-capture-leases")).unwrap();
    let kernel = kernel_lease::acquire(&leases, "workspace", &Cancel::never(), &mut || {}).unwrap();
    let neo = Lock::try_acquire_neo(&partition.join(".neo-write.lock"), Duration::from_secs(300));
    Holder(kernel, neo.unwrap().unwrap())
}

fn drain_host(root: &Path) -> Arc<FakeHost> {
    let host = neo_host(root);
    let mut config = serde_json::to_value(host.config()).unwrap();
    config["neo"]["embeddingDrain"] = json!({"enabled":true,"impact":"all"});
    host.set_config(serde_json::from_value(config).unwrap());
    host
}

fn over(channel: &str, turn: TurnRecord) -> TurnRecord {
    let mut value = serde_json::to_value(turn).unwrap();
    value["principal"]["channel"] = json!(channel);
    serde_json::from_value(value).unwrap()
}

fn register(channel: &str) {
    crate::context::RouteVocabulary::shared()
        .register(channel)
        .unwrap();
}

fn pending_entries(root: &Path) -> usize {
    let mut latest = BTreeMap::new();
    let queue = fs::read_to_string(partition(root).join("embedding-queue.jsonl")).unwrap();
    for line in queue.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        latest.insert(row["id"].to_string(), row["status"] == "pending");
    }
    latest.into_values().filter(|pending| *pending).count()
}

/// Zu 4, 7, 9, 10 und 16: Neo kann den Turn nicht nehmen, die Karte ist gespeichert.
#[test]
fn m01_neo_belegt() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    let engine = opened(&host, root);
    assert_eq!(capture(&engine, by_a(root, "run-0", FIRST))["stored"], 1);
    let held = hold(root);
    let told = capture(&engine, by_a(root, "run-1", SECOND));
    engine.close(None).unwrap();
    drop(held);
    let left = waiting(root);
    let engine = opened(&host, root);
    let next = capture(&engine, by_a(root, "run-2", THIRD));
    let again = capture(&engine, by_a(root, "run-1", SECOND));
    eprintln!(
        "M01 told {told}; Akten danach {left}; naechster Turn {next}; noch einmal geliefert {again}; Neo hat sie {}",
        in_journal(root, SECOND).len()
    );
    engine.close(None).unwrap();
}

/// 11: Das Archiv ist nicht zu beschreiben. Die Doku: eine Kappung, die nicht geht, "never refuses
/// the turn".
#[test]
fn m11_ein_unbrauchbares_archiv_haelt_neo_an() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    let mut config = serde_json::to_value(host.config()).unwrap();
    config["neo"]["maxRecords"] = json!(500);
    host.set_config(serde_json::from_value(config).unwrap());
    let engine = opened(&host, root);
    assert_eq!(capture(&engine, by_a(root, "run-0", FIRST))["stored"], 1);
    engine.close(None).unwrap();
    let journal = partition(root).join("turn-journal.jsonl");
    let mut text = fs::read_to_string(&journal).unwrap();
    let row: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
    for n in 0..520 {
        let mut more = row.clone();
        more["id"] = json!(format!("turn_filler{n}"));
        more["content"] = json!(format!("filler {n}"));
        text.push_str(&format!("{more}\n"));
    }
    fs::write(&journal, text).unwrap();
    let archives = partition(root).join("archives");
    assert!(!archives.exists());
    fs::write(&archives, b"kein Verzeichnis").unwrap();
    let engine = opened(&host, root);
    let mut missing = Vec::new();
    for n in 1..4 {
        let text = format!("The pruefregal number {n} holds {n} boxes.");
        let told = capture(&engine, by_a(root, &format!("run-{n}"), &text));
        assert_eq!(told["stored"], 1, "{told}");
        if in_journal(root, &text).is_empty() {
            missing.push(n);
        }
    }
    eprintln!("M11 fehlen {missing:?}; waiting {}", waiting(root));
    engine.close(None).unwrap();
    assert_eq!(missing, Vec::<i32>::new());
}

/// Der Motor vor seinem Ende. Der Core hat seine Kanaele angemeldet.
#[test]
fn m17_kind() {
    let Some(root) = std::env::var_os("PRUEF_P17_ROOT") else {
        return;
    };
    let root = PathBuf::from(root);
    let channel = std::env::var("PRUEF_P17_KANAL").unwrap();
    register(&channel);
    let engine = opened(&drain_host(&root), &root);
    // Eine Nachricht ist fertig und beantwortet, ihr Drain kommt nicht mehr dran.
    crate::capture::drain_lane::gate(&root.join("db"), Some(false));
    let first = capture(&engine, over(&channel, by_a(&root, "run-0", FIRST)));
    assert_eq!(first["stored"], 1, "{first}");
    // Die zweite trifft das Ende des Prozesses beim Anbieter: Neo hat sie, die Karte fehlt.
    let there = root.join("steht");
    let _hook = EmbedHook::on("second pruefregal", move |_, _| {
        fs::write(&there, "").unwrap();
        loop {
            std::thread::sleep(Duration::from_secs(1));
        }
    });
    let second = over(&channel, by_a(&root, "run-1", SECOND));
    let _ = engine.capture(second, options()).unwrap().done.recv();
}

fn killed_over(channel: &str) -> tempfile::TempDir {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path().to_path_buf();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "rpc::engine::capture_tests::abort::pruef::alt::m17_kind",
            "--nocapture",
        ])
        .env("PRUEF_P17_ROOT", &root)
        .env("PRUEF_P17_KANAL", channel)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    until("the child never got there", || root.join("steht").exists());
    child.kill().unwrap();
    child.wait().unwrap();
    scratch
}

fn restarted(channel: &str, known_at_start: bool) -> (usize, usize, Vec<String>, usize, usize) {
    let scratch = killed_over(channel);
    let root = scratch.path();
    assert_eq!(waiting(root), 1);
    assert_eq!(rows(root, "agent").len(), 1);
    let before = pending_entries(root);
    if known_at_start {
        register(channel);
    }
    // Der Core lebt und antwortet, hat sich mit dem neuen Motor aber noch nicht verbunden.
    let engine = ProcessEngine::new(drain_host(root), Some(Seam::FlatEmbedder)).unwrap();
    // Auf main beginnt das Nachholen erst mit dem Oeffnen oder mit einem Turn.
    std::thread::sleep(Duration::from_secs(1));
    // Einen Augenblick spaeter meldet er seine Kanaele an und oeffnet den Agenten.
    register(channel);
    engine.open(&"agent".parse().unwrap()).unwrap();
    std::thread::sleep(Duration::from_secs(6));
    let found = (
        rows(root, "agent").len(),
        in_journal(root, SECOND).len(),
        reasons(root),
        waiting(root),
        pending_entries(root),
    );
    eprintln!("M17 {channel}, beim Start bekannt {known_at_start}: Eintraege vorher {before}; (Karten, in Neo, beiseite, wartet, Eintraege offen) = {found:?}");
    engine.close(None).unwrap();
    found
}

#[test]
fn m17_neustart_des_motors_bei_lebendem_core() {
    assert_eq!(restarted("matrix", false), (2, 1, vec![], 0, 0));
}

/// Der Rueckweg: `p19_bestand_fuer_den_rueckweg` der neuen Fassung hat den Bestand angelegt.
#[test]
fn m19_der_alte_stand_liest_den_neuen() {
    let Some(root) = std::env::var_os("PRUEF_BESTAND") else {
        return;
    };
    let root = fs::canonicalize(PathBuf::from(root)).unwrap();
    register("cli");
    let (before, offen) = (aside(&root).len(), pending_entries(&root));
    let engine = opened(&drain_host(&root), &root);
    let text = "The fourth pruefregal is yellow.";
    let told = capture(&engine, by_a(&root, "run-3", text));
    let cards = rows(&root, "agent");
    let card = cards.iter().find(|card| card.text == SECOND).unwrap();
    let caller = user_turn_value(&root, "owner-a", "run-forget");
    let request = json!({"id":card.id,"p":caller["principal"],"a":caller["agent"]});
    methods::dispatch(&engine, "engine.memory.forget", &request, &Cancel::never()).unwrap();
    std::thread::sleep(Duration::from_secs(6));
    eprintln!(
        "M19 beiseite {before}, Eintraege offen {offen}; neuer Turn {told}, in Neo {}; danach offen {}; beiseite mit vergessenem Text {}",
        in_journal(&root, text).len(),
        pending_entries(&root),
        with_text(&root, SECOND)
    );
    engine.close(None).unwrap();
    assert_eq!(
        (told["stored"].clone(), in_journal(&root, text).len()),
        (json!(1), 1)
    );
}

/// 23: Der Arbeitsbereich ist laenger belegt; jeder Neo-Schritt wartet hier hoechstens eine Sekunde.
/// Was kostet das die naechsten Turns derselben Person?
#[test]
fn m23_ein_belegter_arbeitsbereich_und_die_naechsten_turns() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    let engine = opened(&host, root);
    assert_eq!(capture(&engine, by_a(root, "run-0", FIRST))["stored"], 1);
    let held = hold(root);
    let mut took = Vec::new();
    for n in 1..9 {
        let text = format!("The pruefregal number {n} holds {n} boxes.");
        let started = Instant::now();
        let told = capture(&engine, by_a(root, &format!("run-{n}"), &text));
        took.push((started.elapsed().as_millis(), told["stored"].clone()));
    }
    let left = waiting(root);
    drop(held);
    engine.close(None).unwrap();
    eprintln!("M23 Dauer in ms und gespeichert {took:?}; danach warten {left}");
    assert!(took.last().unwrap().0 < 3000, "{took:?}");
}

/// Die zweite Nachricht hat ihre Karte, Neo hat sie nicht; der Prozess ist zu Ende.
fn one_waits(root: &Path, host: &Arc<FakeHost>) {
    let engine = opened(host, root);
    assert_eq!(capture(&engine, by_a(root, "run-0", FIRST))["stored"], 1);
    let held = hold(root);
    let told = capture(&engine, by_a(root, "run-1", SECOND));
    assert_eq!(told["stored"], 1, "{told}");
    engine.close(None).unwrap();
    drop(held);
    assert_eq!(waiting(root), 1);
    assert!(in_journal(root, SECOND).is_empty());
}

fn forget(root: &Path, engine: &ProcessEngine, text: &str) {
    let cards = rows(root, "agent");
    let card = cards.iter().find(|card| card.text == text).unwrap();
    let caller = user_turn_value(root, "owner-a", "run-forget");
    let request = json!({"id":card.id,"p":caller["principal"],"a":caller["agent"]});
    methods::dispatch(engine, "engine.memory.forget", &request, &Cancel::never()).unwrap();
}

/// 9: Waehrend die Nachricht auf Neo wartet, wird ihre Karte gelesen.
#[test]
fn m09_eine_gelesene_karte_kostet_neo_die_nachricht() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    one_waits(root, &host);
    let cards = rows(root, "agent");
    let before = cards.iter().find(|card| card.text == SECOND).unwrap();
    // Was ein Recall in die Zeile schreibt.
    let store = Store::open(&root.join("db/current/agent"), OpenMode::ReadWrite, None).unwrap();
    let patch = crate::store::RowPatch {
        retrieval_count: Some(1.0),
        last_retrieved_at: Some(before.updated_at.as_f64().unwrap() + 1.0),
        ..Default::default()
    };
    store.patch(&before.id, &patch).unwrap();
    drop(store);
    let engine = opened(&host, root);
    capture(&engine, by_a(root, "run-2", THIRD));
    let found = in_journal(root, SECOND);
    eprintln!(
        "M09 Neo {found:?}; aside {:?}; waiting {}",
        reasons(root),
        waiting(root)
    );
    engine.close(None).unwrap();
    assert_eq!(found.len(), 1, "{:?}", reasons(root));
}

/// 10: Ein Turn mit zwei Nachrichten wartet auf Neo; eine davon wird vergessen.
#[test]
fn m10_eine_vergessene_nachricht_nimmt_die_andere_mit() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    let engine = opened(&host, root);
    assert_eq!(capture(&engine, by_a(root, "run-0", FIRST))["stored"], 1);
    let held = hold(root);
    let both = json!([{"role":"user","content":SECOND},{"role":"user","content":THIRD}]);
    let turn = with(user_turn(root, "owner-a", "run-1"), "run-1", &both);
    let told = capture(&engine, turn);
    assert_eq!(told["stored"], 2, "{told}");
    engine.close(None).unwrap();
    drop(held);
    assert_eq!(waiting(root), 1);
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    engine.capture.hold_recovery();
    forget(root, &engine, SECOND);
    engine.close(None).unwrap();
    let engine = opened(&host, root);
    let (gone, kept) = (in_journal(root, SECOND), in_journal(root, THIRD));
    eprintln!(
        "M10 vergessen {gone:?}; die andere {kept:?}; aside {:?}; waiting {}",
        reasons(root),
        waiting(root)
    );
    engine.close(None).unwrap();
    assert!(gone.is_empty());
    assert_eq!(kept.len(), 1, "die andere Nachricht fehlt in Neo");
}

/// `count` Starts, bei denen der Host dem Nachholen mit einem Fehler antwortet.
fn refused(root: &Path, count: usize) {
    fs::write(root.join("fail"), "").unwrap();
    for _ in 0..count {
        let core = Arc::new(CrashHost {
            inner: impatient(root),
            root: root.to_path_buf(),
            phase: "recovery-refused".into(),
        });
        let engine = ProcessEngine::new(core, Some(Seam::FlatEmbedder)).unwrap();
        engine_capture::ProcessCapture::open(&engine, &root.join("db")).unwrap();
        recovery_settled(&engine);
        engine.close(None).unwrap();
    }
    fs::remove_file(root.join("fail")).unwrap();
}

/// 4: Die Akte hat ihre fuenf Versuche verbraucht; danach wird derselbe Turn noch einmal geliefert.
#[test]
fn m04_dieselbe_nachricht_noch_einmal_liefern() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    one_waits(root, &host);
    let mut left = Vec::new();
    for _ in 0..6 {
        refused(root, 1);
        left.push(waiting(root));
    }
    let kept = files_with(root, SECOND);
    let engine = opened(&host, root);
    let again = capture(&engine, by_a(root, "run-1", SECOND));
    eprintln!(
        "M04 wartet nach jedem Start {left:?}; Dateien mit dem Text {kept}; noch einmal {again}; Neo hat sie {}",
        in_journal(root, SECOND).len()
    );
    engine.close(None).unwrap();
}

/// 5c: Abgeschaltet, und die Akte hat ihre Versuche verbraucht.
#[test]
fn m05c_widerruf_einer_akte_ohne_versuche() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    one_waits(root, &host);
    refused(root, 5);
    let before = files_with(root, SECOND);
    revoke_for(root, &by_a(root, "run-1", SECOND));
    opened(&host, root).close(None).unwrap();
    let left = files_with(root, SECOND);
    eprintln!("M05c Dateien mit dem Text vor dem Start {before}, danach {left}");
    assert_eq!((before, left), (1, 0));
}
