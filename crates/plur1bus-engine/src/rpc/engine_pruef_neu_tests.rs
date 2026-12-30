//! Prueftests, die Helfer brauchen, die es erst in den PRs gibt.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "fixture assertions"
)]
use super::*;

const HOUR: i64 = 60 * 60 * 1000;
const DAY: i64 = 24 * HOUR;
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
/// `count` eigene Versuche der wartenden Akte: der Host antwortet mit einem Fehler.
fn attempts(root: &Path, host: &Arc<FakeHost>, count: usize) {
    host.set_failing(true);
    for _ in 0..count {
        opened(host, root).close(None).unwrap();
    }
    host.set_failing(false);
}
/// Dieselbe Akte hat ihre Versuche verbraucht und liegt beiseite.
fn used_up(root: &Path, host: &Arc<FakeHost>) {
    one_waits(root, host);
    attempts(root, host, 6);
    assert_eq!(waiting(root), 0);
    assert_eq!(reasons(root), ["recovery-exhausted"]);
}
fn forget(root: &Path, engine: &ProcessEngine, text: &str) {
    let cards = rows(root, "agent");
    let card = cards.iter().find(|card| card.text == text).unwrap();
    let caller = user_turn_value(root, "owner-a", "run-forget");
    let request = json!({"id":card.id,"p":caller["principal"],"a":caller["agent"]});
    methods::dispatch(engine, "engine.memory.forget", &request, &Cancel::never()).unwrap();
}

/// 3: Die Akte des ersten Versuchs liegt noch, und ihr Abschluss scheitert an etwas, das
/// vergeht. Die Wiederholung unter der anderen Kennung geht trotzdem weiter.
#[test]
fn p03_die_wiederholung_geht_auch_ohne_den_abschluss_der_akte_weiter() {
    let scratch = scratch();
    let root = scratch.path();
    crate::capture::accept::hold_back(root.join("state"));
    let text = "Please remember that the pruefschleuse closes at nine in the evening.";
    let core = Arc::new(CrashHost {
        inner: neo_host(root),
        root: root.to_path_buf(),
        phase: "recovery-fails".into(),
    });
    let engine = ProcessEngine::new(core, Some(Seam::FlatEmbedder)).unwrap();
    let first = said(live(root), "journal:line", text);
    let cancel = first.cancel.clone();
    let once = AtomicBool::new(false);
    let _hook = EmbedHook::on("pruefschleuse", move |_, _| {
        if !once.swap(true, Ordering::SeqCst) {
            cancel.cancel();
            std::thread::sleep(Duration::from_millis(500));
        }
    });
    let first = capture(&engine, first);
    assert_eq!(first["stored"], 0, "{first}");
    assert_eq!(waiting(root), 1);
    fs::write(root.join("fail"), "").unwrap();
    let line = capture(&engine, said(journaled(root), "journal:line", text));
    fs::remove_file(root.join("fail")).unwrap();
    let found = in_journal(root, text);
    eprintln!(
        "P03 first {first}; line {line}; Neo {found:?}; waiting {}",
        waiting(root)
    );
    engine.close(None).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
}

/// 4: Doku und PR: "the same turn is delivered again and finished". Der Test im PR loescht dafuer
/// das Replay-Tagebuch. Ohne das?
#[test]
fn p04_dieselbe_nachricht_noch_einmal_liefern() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    used_up(root, &host);
    let engine = opened(&host, root);
    let again = capture(&engine, by_a(root, "run-1", SECOND));
    let found = in_journal(root, SECOND);
    eprintln!(
        "P04 again {again}; Neo {found:?}; aside {:?}",
        reasons(root)
    );
    engine.close(None).unwrap();
    assert_eq!((found.len(), reasons(root).len()), (1, 0), "{again}");
}

/// 5a: Der Arbeitsbereich wird abgeschaltet, nachdem etwas beiseitegelegt wurde.
#[test]
fn p05a_widerruf_nach_dem_beiseitelegen() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    used_up(root, &host);
    revoke_for(root, &by_a(root, "run-1", SECOND));
    let engine = opened(&host, root);
    host.set_now_ms(host.now_ms() + 3 * HOUR);
    let swept = engine
        .capture
        .look_at_clock_for_test(Duration::from_secs(60));
    let text = with_text(root, SECOND);
    eprintln!(
        "P05a swept {swept:?}; aside {:?}; mit Text {text}",
        reasons(root)
    );
    engine.close(None).unwrap();
    assert_eq!(text, 0);
}

/// 5b: Abgeschaltet, waehrend die Akte noch wartet, und eine Einstellung ist inzwischen anders.
#[test]
fn p05b_widerruf_und_eine_andere_einstellung() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    one_waits(root, &host);
    revoke_for(root, &by_a(root, "run-1", SECOND));
    let mut config = serde_json::to_value(host.config()).unwrap();
    config["duplicateThreshold"] = json!(0.97);
    host.set_config(serde_json::from_value(config).unwrap());
    opened(&host, root).close(None).unwrap();
    let text = with_text(root, SECOND);
    eprintln!(
        "P05b waiting {}; aside {:?}; mit Text {text}",
        waiting(root),
        reasons(root)
    );
    assert_eq!((waiting(root), text), (0, 0));
}

/// 5c: Abgeschaltet, und die Akte hat ihre Versuche verbraucht.
#[test]
fn p05c_widerruf_einer_akte_ohne_versuche() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    one_waits(root, &host);
    attempts(root, &host, 5);
    assert_eq!(waiting(root), 1);
    revoke_for(root, &by_a(root, "run-1", SECOND));
    opened(&host, root).close(None).unwrap();
    let text = with_text(root, SECOND);
    eprintln!(
        "P05c waiting {}; aside {:?}; mit Text {text}",
        waiting(root),
        reasons(root)
    );
    assert_eq!((waiting(root), text), (0, 0));
}

/// 5d: Zum Vergleich, was die Doku sagt: abgeschaltet, sonst nichts.
#[test]
fn p05d_widerruf_einer_wartenden_akte() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    one_waits(root, &host);
    revoke_for(root, &by_a(root, "run-1", SECOND));
    opened(&host, root).close(None).unwrap();
    assert_eq!((waiting(root), aside(root).len()), (0, 0));
}

/// 6: Ein Prozess endet zwischen Schreiben und Umbenennen. Neben der Akte raeumt der Motor so
/// etwas nach einer Stunde weg. Im Verzeichnis fuer Beiseitegelegtes?
#[test]
fn p06_eine_halb_geschriebene_datei_bleibt_nicht_liegen() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    used_up(root, &host);
    let scope = scopes(root)
        .into_iter()
        .find(|scope| scope.join("set-aside").is_dir())
        .unwrap();
    let mut files = fs::read_dir(scope.join("set-aside")).unwrap();
    let record = files.next().unwrap().unwrap();
    let name = record.file_name().into_string().unwrap();
    let content = fs::read(record.path()).unwrap();
    // Wie `atomic_write` seine halbe Datei nennt.
    let temporary = format!(".{name}.4711.{:012x}.tmp", 7);
    let beside = scope.join(&temporary);
    let inside = scope.join("set-aside").join(&temporary);
    fs::write(&beside, &content).unwrap();
    fs::write(&inside, &content).unwrap();
    // Neun Tage spaeter, nach der Uhr der Dateien.
    host.set_now_ms(modified_ms(&inside) + 9 * DAY);
    let engine = opened(&host, root);
    host.set_now_ms(host.now_ms() + 2 * HOUR);
    let swept = engine
        .capture
        .look_at_clock_for_test(Duration::from_secs(60));
    engine.close(None).unwrap();
    let left = fs::read_to_string(&inside).is_ok_and(|text| text.contains(SECOND));
    eprintln!(
        "P06 swept {swept:?}; Akten {:?}; neben der Akte {}; bei Beiseitegelegtem {left}",
        reasons(root),
        beside.exists()
    );
    assert_eq!(reasons(root), Vec::<String>::new());
    assert!(!beside.exists());
    assert!(!left, "der Text liegt noch da");
}

/// 7: Nur Beiseitegelegtes ist uebrig, und niemand sagt etwas. Der Motor laeuft acht Tage.
#[test]
fn p07_nur_beiseitegelegtes_und_niemand_spricht() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    used_up(root, &host);
    host.set_now_ms(host.now_ms() + 8 * DAY);
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    engine.resume_left_behind();
    let composed = engine.capture.is_composed();
    if composed {
        assert!(engine.capture.recovered_for_test(Duration::from_secs(60)));
    }
    eprintln!("P07 composed {composed}; aside {:?}", reasons(root));
    engine.close(None).unwrap();
    assert_eq!(reasons(root), Vec::<String>::new());
}

/// 8: Die Loeschliste eines anderen Agenten ist beschaedigt. Vergessen und Ablauf fuer alle anderen?
#[test]
fn p08_eine_beschaedigte_loeschliste_haelt_das_aufraeumen_aller_auf() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    used_up(root, &host);
    // Eine beiseitegelegte Akte des anderen Agenten, in mehreren Bereichen: welcher zuerst
    // gelesen wird, sagt das Dateisystem.
    let (_, text) = aside(root).remove(0);
    let mut other: Value = serde_json::from_str(&text).unwrap();
    other["record"]["proof"]["agent"] = json!("other");
    let admissions = root.join("db/_capture-admissions");
    for n in 0..12_u64 {
        let scope = admissions.join(format!("{:016x}", n.wrapping_mul(0x1234_5678_9abc_def1)));
        let dir = scope.join("set-aside");
        fs::create_dir_all(&dir).unwrap();
        #[cfg(unix)]
        for dir in [&dir, &scope] {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let file = dir.join(format!("{}.json", "a".repeat(64)));
        fs::write(file, other.to_string()).unwrap();
    }
    let registry =
        crate::store::tombstone::TombstoneRegistry::new(&root.join("db"), "other").unwrap();
    let engine = opened(&host, root);
    fs::create_dir_all(registry.path().parent().unwrap()).unwrap();
    fs::write(registry.path(), b"{\"kaputt\":\n{\"auch\":\n").unwrap();
    let mine = || {
        let all = aside(root);
        all.iter()
            .filter(|(_, text)| text.contains("\"agent\":\"agent\"") && text.contains(SECOND))
            .count()
    };
    let before = mine();
    forget(root, &engine, SECOND);
    let after_forget = mine();
    host.set_now_ms(host.now_ms() + 8 * DAY);
    let swept = engine
        .capture
        .look_at_clock_for_test(Duration::from_secs(60));
    let after_week = mine();
    eprintln!(
        "P08 vorher {before}, nach dem Vergessen {after_forget}, nach acht Tagen {after_week} ({swept:?})"
    );
    engine.close(None).unwrap();
    assert_eq!((after_forget, after_week), (0, 0));
}

/// 9: Waehrend die Nachricht auf Neo wartet, wird ihre Karte gelesen.
#[test]
fn p09_eine_gelesene_karte_kostet_neo_die_nachricht() {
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
        "P09 Neo {found:?}; aside {:?}; waiting {}",
        reasons(root),
        waiting(root)
    );
    engine.close(None).unwrap();
    assert_eq!(found.len(), 1, "{:?}", reasons(root));
}

/// 9b: Dasselbe mit einem echten Recall derselben Person, solange der Arbeitsbereich belegt ist.
#[test]
fn p09b_ein_recall_kostet_neo_die_nachricht() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    crate::capture::accept::hold_back(root.join("state"));
    let engine = opened(&host, root);
    assert_eq!(capture(&engine, by_a(root, "run-0", FIRST))["stored"], 1);
    let held = hold(root);
    assert_eq!(capture(&engine, by_a(root, "run-1", SECOND))["stored"], 1);
    let card = |text: &str| {
        let all = rows(root, "agent");
        serde_json::to_value(all.iter().find(|card| card.text == text).unwrap()).unwrap()
    };
    let before = card(SECOND);
    let caller = user_turn_value(root, "owner-a", "run-recall");
    let recall = methods::dispatch(
        &engine,
        "engine.recall",
        &json!({"query":{"query":"Which colour is the second pruefregal?",
            "principal":caller["principal"],"agent":{"origin":"user","background":false}},
            "options":{"reranker":"off"}}),
        &Cancel::never(),
    );
    let ok = recall.is_ok();
    std::thread::sleep(Duration::from_secs(2));
    let after = card(SECOND);
    drop(held);
    capture(&engine, by_a(root, "run-2", THIRD));
    let found = in_journal(root, SECOND);
    eprintln!(
        "P09b recall ok {ok}; Karte geaendert {}; Neo {found:?}; aside {:?}; waiting {}",
        before != after,
        reasons(root),
        waiting(root)
    );
    engine.close(None).unwrap();
    assert_eq!(found.len(), 1, "{:?}", reasons(root));
}

/// 10: Ein Turn mit zwei Nachrichten wartet auf Neo; eine davon wird vergessen.
#[test]
fn p10_eine_vergessene_nachricht_nimmt_die_andere_mit() {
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
        "P10 vergessen {gone:?}; die andere {kept:?}; aside {:?}; waiting {}",
        reasons(root),
        waiting(root)
    );
    engine.close(None).unwrap();
    assert!(gone.is_empty());
    assert_eq!(kept.len(), 1, "die andere Nachricht fehlt in Neo");
}

/// 11: Das Archiv ist nicht zu beschreiben. Die Doku: eine Kappung, die nicht geht, "never refuses
/// the turn".
#[test]
fn p11_ein_unbrauchbares_archiv_haelt_neo_an() {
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
    eprintln!(
        "P11 fehlen {missing:?}; aside {:?}; waiting {}",
        reasons(root),
        waiting(root)
    );
    engine.close(None).unwrap();
    assert_eq!(missing, Vec::<i32>::new());
}

/// 12: Hoechstens 512 je Bereich, dann geht die aelteste. Dafuer gibt es im PR keinen Test.
#[test]
fn p12_mehr_als_512_beiseitegelegte() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    used_up(root, &host);
    let scope = scopes(root)
        .into_iter()
        .find(|scope| scope.join("set-aside").is_dir())
        .unwrap();
    let dir = scope.join("set-aside");
    let one = fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
    let content = fs::read(&one).unwrap();
    fs::remove_file(&one).unwrap();
    let start = std::time::SystemTime::now() - Duration::from_secs(10_000);
    for n in 0..512_u64 {
        let path = dir.join(format!("{n:064x}.json"));
        fs::write(&path, &content).unwrap();
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(start + Duration::from_secs(n)).unwrap();
    }
    // Noch eine: Neo kann sein Journal nicht lesen.
    fs::write(partition(root).join("turn-journal.jsonl"), b"{\"id\":\n").unwrap();
    let engine = opened(&host, root);
    let told = capture(
        &engine,
        by_a(root, "run-9", "The ninth pruefregal is grey."),
    );
    engine.close(None).unwrap();
    let left = fs::read_dir(&dir).unwrap().count();
    let oldest = dir.join(format!("{:064x}.json", 0)).exists();
    let second = dir.join(format!("{:064x}.json", 1)).exists();
    eprintln!("P12 {told}; {left} Dateien; aelteste da {oldest}, zweitaelteste da {second}");
    assert_eq!((left, oldest, second), (512, false, true));
}

/// 14: Ein Start nimmt liegengebliebene Eintraege auf, aber der Anbieter ist noch nicht so weit.
#[test]
fn p14_ein_start_ohne_anbieter_und_danach_kommt_keiner_mehr() {
    let _one = refusing();
    let scratch = scratch();
    let root = scratch.path();
    let host = neo_host(root);
    let mut config = serde_json::to_value(host.config()).unwrap();
    config["neo"]["embeddingDrain"] = json!({"enabled":true,"impact":"all"});
    host.set_config(serde_json::from_value(config).unwrap());
    let text = format!("Please remember that the pruefwaage is broken. {UNEMBEDDABLE}");
    let states = || {
        let mut latest = BTreeMap::new();
        let queue = fs::read_to_string(partition(root).join("embedding-queue.jsonl")).unwrap();
        for line in queue.lines() {
            let row: Value = serde_json::from_str(line).unwrap();
            let state = row["status"].as_str().unwrap().to_owned();
            latest.insert(row["id"].to_string(), state);
        }
        latest.into_values().collect::<Vec<_>>()
    };
    let engine = opened(&host, root);
    crate::capture::drain_lane::gate(&root.join("db"), Some(false));
    assert_eq!(capture(&engine, by_a(root, "run-0", &text))["stored"], 1);
    host.set_away(true);
    crate::capture::drain_lane::gate(&root.join("db"), None);
    engine.close(None).unwrap();
    let left = states();
    host.set_away(false);
    REFUSES_MARKED.store(true, Ordering::SeqCst);
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    engine.resume_left_behind();
    until("nobody takes them up", || {
        states().iter().all(|state| state != "pending")
    });
    REFUSES_MARKED.store(false, Ordering::SeqCst);
    std::thread::sleep(Duration::from_secs(5));
    let after = states();
    engine.close(None).unwrap();
    // Und beim naechsten Start?
    let engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
    engine.resume_left_behind();
    let composed = engine.capture.is_composed();
    std::thread::sleep(Duration::from_secs(3));
    let next = states();
    eprintln!(
        "P14 vorher {left:?}; danach {after:?}; naechster Start composed {composed}: {next:?}"
    );
    engine.close(None).unwrap();
    assert!(next.iter().all(|state| state == "done"), "{next:?}");
}

/// Ein Host, der nur fuer einzelne Agenten weg ist.
struct AwayFor {
    inner: Arc<FakeHost>,
    agents: Mutex<Vec<String>>,
}
impl HostServices for AwayFor {
    fn state_dir(&self) -> &Path {
        self.inner.state_dir()
    }
    fn config(&self) -> EngineConfig {
        self.inner.config()
    }
    fn workspace_dir(&self, agent: &AgentId) -> Result<Option<PathBuf>, HostError> {
        let away = self.agents.lock().unwrap();
        if away.iter().any(|one| one == agent.as_str()) {
            return Err(HostError::Unavailable);
        }
        drop(away);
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

/// 15: Bei einem Agenten haengt etwas auf Dauer. Wie lange wartet danach ein anderer nach einer
/// Stoerung von einem Augenblick?
#[test]
fn p15_wer_haengt_verzoegert_alle_anderen() {
    let scratch = scratch();
    let root = scratch.path();
    let host = Arc::new(AwayFor {
        inner: neo_host(root),
        agents: Mutex::new(Vec::new()),
    });
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    let cut_off = |agent: &str, marker: &'static str, turn: TurnRecord| {
        let (away, name) = (host.clone(), agent.to_owned());
        let once = AtomicBool::new(false);
        let _hook = EmbedHook::on(marker, move |_, _| {
            if !once.swap(true, Ordering::SeqCst) {
                away.agents.lock().unwrap().push(name.clone());
            }
        });
        capture(&engine, turn)
    };
    let of = |agent: &str| {
        let waits = crate::capture::retained_work(&root.join("db")).unwrap().0;
        waits.iter().filter(|(one, _)| one == agent).count()
    };
    let text = "The pruefdauerhaenger is stored in the cellar.";
    cut_off("agent", "pruefdauerhaenger", by_a(root, "run-stuck", text));
    assert_eq!(of("agent"), 1);
    // 1, 2, 4, 8 Sekunden: danach waere die naechste Runde in 16.
    std::thread::sleep(Duration::from_secs(17));
    let text = "The pruefkurzhaenger is stored in the attic.";
    let other = said(foreign_owner_turn(root, "run-brief"), "run-brief", text);
    cut_off("other", "pruefkurzhaenger", other);
    assert_eq!(of("other"), 1);
    host.agents.lock().unwrap().retain(|one| one != "other");
    let started = Instant::now();
    until("the other one waits", || of("other") == 0);
    let took = started.elapsed();
    eprintln!("P15 der andere wartet nach dem Ende seiner Stoerung {took:?}");
    host.agents.lock().unwrap().clear();
    engine.close(None).unwrap();
    assert!(took < Duration::from_secs(4), "{took:?}");
}

/// 16: Eine Akte mit frueheren eigenen Versuchen wartet auf den Host. Eine fremde Lieferung
/// desselben Turns stoesst sie an und scheitert ebenfalls. Kommt danach noch jemand wieder?
#[test]
fn p16_nach_einer_fremden_lieferung_kommt_keiner_mehr_zurueck() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    one_waits(root, &host);
    attempts(root, &host, 3);
    let core = Arc::new(CrashHost {
        inner: host.clone(),
        root: root.to_path_buf(),
        phase: "recovery-fails".into(),
    });
    fs::write(root.join("fail"), "").unwrap();
    let engine = ProcessEngine::new(core, Some(Seam::FlatEmbedder)).unwrap();
    engine_capture::ProcessCapture::open(&engine, &root.join("db")).unwrap();
    recovery_settled(&engine);
    std::thread::sleep(Duration::from_millis(1500));
    let mut line = serde_json::to_value(by_a(root, "run-1", SECOND)).unwrap();
    line["principal"]["user"] = json!(crate::context::harness_user_principal("owner-b"));
    let line = capture(&engine, serde_json::from_value(line).unwrap());
    let before = engine.capture.retries_for_test();
    std::thread::sleep(Duration::from_secs(4));
    fs::remove_file(root.join("fail")).unwrap();
    std::thread::sleep(Duration::from_secs(20));
    let retries = engine.capture.retries_for_test() - before;
    eprintln!(
        "P16 line {line}; Runden seither {retries}; waiting {}; Neo {:?}",
        waiting(root),
        in_journal(root, SECOND)
    );
    engine.close(None).unwrap();
    assert_eq!(waiting(root), 0);
}

// ---- 17: Der Motor startet neu, waehrend der Core lebt ----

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
/// Der Motor vor seinem Ende. Der Core hat seine Kanaele angemeldet.
#[test]
fn p17_kind() {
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
            "rpc::engine::capture_tests::abort::pruef::neu::p17_kind",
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
fn pending_entries(root: &Path) -> usize {
    let mut latest = BTreeMap::new();
    let queue = fs::read_to_string(partition(root).join("embedding-queue.jsonl")).unwrap();
    for line in queue.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        latest.insert(row["id"].to_string(), row["status"] == "pending");
    }
    latest.into_values().filter(|pending| *pending).count()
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
    engine.resume_left_behind();
    assert!(engine.capture.recovered_for_test(Duration::from_secs(60)));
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
    eprintln!("P17 {channel}, beim Start bekannt {known_at_start}: Eintraege vorher {before}; (Karten, in Neo, beiseite, wartet, Eintraege offen) = {found:?}");
    engine.close(None).unwrap();
    found
}
/// Der Core meldet `matrix` an, sobald er sich verbindet. Der Start holt vorher schon nach.
#[test]
fn p17_neustart_des_motors_bei_lebendem_core() {
    assert_eq!(restarted("matrix", false), (2, 1, vec![], 0, 0));
}
/// Zum Vergleich: der Kanal ist beim Nachholen bekannt.
#[test]
fn p17_neustart_mit_bekanntem_kanal() {
    assert_eq!(restarted("signal", true), (2, 1, vec![], 0, 0));
}
/// Und einer der vier Kanaele, die der Motor immer kennt.
#[test]
fn p17_neustart_mit_telegram() {
    assert_eq!(restarted("telegram", false), (2, 1, vec![], 0, 0));
}

/// 19: Der Rueckweg. Legt an, was die neue Fassung hinterlaesst: eine beiseitegelegte Akte, einen
/// erledigten Plan mit `caller` und offene Eintraege. Ein Test auf `main` liest es danach.
#[test]
fn p19_bestand_fuer_den_rueckweg() {
    let Some(root) = std::env::var_os("PRUEF_BESTAND") else {
        return;
    };
    let root = PathBuf::from(root);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let root = fs::canonicalize(root).unwrap();
    used_up(&root, &impatient(&root));
    let host = drain_host(&root);
    let engine = opened(&host, &root);
    crate::capture::drain_lane::gate(&root.join("db"), Some(false));
    let third = capture(&engine, by_a(&root, "run-2", THIRD));
    host.set_away(true);
    crate::capture::drain_lane::gate(&root.join("db"), None);
    engine.close(None).unwrap();
    let plans = fs::read_dir(partition(&root)).unwrap();
    let plans: Vec<_> = plans
        .map(|entry| entry.unwrap())
        .filter(|entry| entry.file_name().to_string_lossy().contains("pending-"))
        .map(|entry| (entry.file_name(), fs::read_to_string(entry.path()).unwrap()))
        .collect();
    eprintln!(
        "P19 third {third}; aside {:?}; waiting {}; offene Eintraege {}; Plaene {plans:?}",
        reasons(&root),
        waiting(&root),
        pending_entries(&root)
    );
    assert_eq!(third["stored"], 1);
}

/// 21: Beim Nachholen laesst sich die Akte nicht schreiben (volle Platte; hier: kein Schreibrecht).
/// Drei Sekunden spaeter geht es wieder. Kommt der Motor zurueck?
#[test]
fn p21_nachholen_bei_voller_platte() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    one_waits(root, &host);
    let scope = scopes(root).remove(0);
    let mode = |mode| fs::set_permissions(&scope, fs::Permissions::from_mode(mode)).unwrap();
    mode(0o500);
    let engine = opened(&host, root);
    std::thread::sleep(Duration::from_secs(3));
    mode(0o700);
    std::thread::sleep(Duration::from_secs(20));
    eprintln!(
        "P21 waiting {}; Neo {:?}; aside {:?}; Runden {}",
        waiting(root),
        in_journal(root, SECOND),
        reasons(root),
        engine.capture.retries_for_test()
    );
    engine.close(None).unwrap();
    assert_eq!(waiting(root), 0);
}

/// 20: Sicherung und Einspielen an anderer Stelle: Beiseitegelegtes ist dabei, und `memory forget`
/// erreicht es dort.
#[test]
fn p20_beiseitegelegtes_in_einer_sicherung() {
    fn copy(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap().flatten() {
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy(&entry.path(), &target);
            } else {
                fs::copy(entry.path(), target).unwrap();
            }
        }
    }
    use crate::ops::snapshot::snapshot_create::{prepare, CreateRequest, SnapshotRoots};
    let scratch = scratch();
    let root = scratch.path();
    used_up(root, &impatient(root));
    let state = root.join("state");
    let out = state.join("memory/.snapshots");
    let request = CreateRequest {
        state_dir: &state,
        base: &root.join("db"),
        out: &out,
        label: None,
        now_ms: 1_767_268_800_123,
        free_bytes: None,
        progress: None,
        stopped: None,
    };
    let snapshot = prepare(&SnapshotRoots::new(&state), request).unwrap();
    let snapshot = snapshot.execute(&Cancel::never()).unwrap();
    let home = super::super::scratch();
    let home = home.path();
    copy(&snapshot.dir.join("store"), &home.join("db"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fn private(dir: &Path) {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
            for entry in fs::read_dir(dir).unwrap().flatten() {
                if entry.file_type().unwrap().is_dir() {
                    private(&entry.path());
                }
            }
        }
        private(&home.join("db"));
    }
    let there = (reasons(home), with_text(home, SECOND));
    let engine = opened(&impatient(home), home);
    let opened_there = with_text(home, SECOND);
    forget(home, &engine, SECOND);
    let forgotten = with_text(home, SECOND);
    eprintln!("P20 im neuen Haus {there:?}, nach dem Start {opened_there}, nach dem Vergessen {forgotten}");
    engine.close(None).unwrap();
    assert_eq!((there.1, opened_there, forgotten), (1, 1, 0));
}

/// 22: Ein `memory forget` neben 512 beiseitegelegten Akten und einer Loeschliste mit 3000 Zeilen.
#[test]
fn p22_vergessen_neben_vielen_beiseitegelegten() {
    let scratch = scratch();
    let root = scratch.path();
    let host = impatient(root);
    used_up(root, &host);
    let engine = opened(&host, root);
    let first = rows(root, "agent");
    let first = first
        .iter()
        .find(|card| card.text == FIRST)
        .unwrap()
        .id
        .clone();
    let started = Instant::now();
    forget(root, &engine, FIRST);
    let alone = started.elapsed();
    let registry =
        crate::store::tombstone::TombstoneRegistry::new(&root.join("db"), "agent").unwrap();
    let mut list = fs::read_to_string(registry.path()).unwrap();
    let line = list.lines().last().unwrap().to_owned();
    for _ in 0..3000 {
        list.push_str(&line.replace(&first, &uuid::Uuid::new_v4().to_string()));
        list.push('\n');
    }
    fs::write(registry.path(), list).unwrap();
    let scope = scopes(root)
        .into_iter()
        .find(|scope| scope.join("set-aside").is_dir())
        .unwrap();
    let dir = scope.join("set-aside");
    let one = fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
    let content = fs::read_to_string(&one).unwrap().replace(SECOND, THIRD);
    for n in 0..511_u64 {
        fs::write(dir.join(format!("{n:064x}.json")), &content).unwrap();
    }
    let started = Instant::now();
    forget(root, &engine, SECOND);
    let beside = started.elapsed();
    let left = with_text(root, SECOND);
    eprintln!("P22 vergessen allein {alone:?}, neben 512 Akten {beside:?}; Text noch da {left}");
    engine.close(None).unwrap();
    assert_eq!(left, 0);
}

/// 23: Der Arbeitsbereich ist laenger belegt; jeder Neo-Schritt wartet hier hoechstens eine Sekunde.
/// Was kostet das die naechsten Turns derselben Person?
#[test]
fn p23_ein_belegter_arbeitsbereich_und_die_naechsten_turns() {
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
    eprintln!("P23 Dauer in ms und gespeichert {took:?}; danach warten {left}");
    assert!(took.last().unwrap().0 < 3000, "{took:?}");
}
