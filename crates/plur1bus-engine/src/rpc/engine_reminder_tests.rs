//! A reminder from being said to coming up again, through the methods of the process.
use super::handover::{asks, call, core};
use super::*;
use crate::{
    context::{harness_user_principal, RouteVocabulary},
    contract::{AddressRules, AgentContext, Decision, JobName, Principal},
    jobs::{authority::JobAuthority, stranded_reminders},
    rpc::diagnostics::reported,
};

const SAID: &str = "Bitte erinnere mich in 2 Minuten an den Testbericht.";
const DUE_IN: i64 = 120_000;
const MODES: [&str; 2] = ["shadow", "active"];
/// The direct chat of somebody else with the same agent.
const THEIRS: Chat = Chat {
    id: "Beta",
    key: "agent:agent:telegram:bot:direct:beta",
    ..DIRECT
};

/// Who speaks: a person known to the Core, or nobody it can name.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Who {
    Me,
    Them,
    Nobody,
    /// Somebody a client says is me, which nothing proves.
    Claimed,
}
use Who::{Claimed, Me, Nobody, Them};

fn turn(root: &Path, who: Who, chat: Chat, run: &str) -> Value {
    turn_with(root, who, chat, run, SAID)
}
fn turn_with(root: &Path, who: Who, chat: Chat, run: &str, text: &str) -> Value {
    let mut turn = chat.turn(root, run, &json!([{"role":"user","content":text}]));
    match who {
        Me => {}
        Them => turn["principal"]["user"] = json!(harness_user_principal("somebody-else")),
        Nobody => {
            turn["principal"].as_object_mut().unwrap().remove("user");
            turn["principal"]["trust"] = json!("inferred");
        }
        Claimed => turn["principal"]["trust"] = json!("inferred"),
    }
    turn
}
fn say(engine: &ProcessEngine, root: &Path, who: Who, chat: Chat, run: &str) {
    let done = capture(
        engine,
        serde_json::from_value(turn(root, who, chat, run)).unwrap(),
    );
    assert_eq!(done["stored"], 1, "{who:?} {chat:?}: {done}");
}
/// Whether the reminder block of a recall by `who` in `chat` names the reminder.
fn reminded(engine: &ProcessEngine, root: &Path, who: Who, chat: Chat) -> bool {
    nudge(engine, root, who, chat).contains("Testbericht")
}
/// The reminder block of a recall by `who` in `chat`.
fn nudge(engine: &ProcessEngine, root: &Path, who: Who, chat: Chat) -> String {
    let asked = turn(root, who, chat, "ask");
    let query =
        json!({"query":"Was steht an?","principal":asked["principal"],"agent":asked["agent"]});
    let request = json!({"query":query,"options":{"reranker":"off"}});
    let result = call(engine, "engine.recall", &request).unwrap();
    let mut blocks = result["blocks"].as_array().unwrap().iter();
    let block = blocks.find(|block| block["name"] == "reminder");
    block.map_or_else(String::new, |block| block["text"].as_str().unwrap().into())
}
fn reminders(root: &Path) -> Vec<MemoryRow> {
    let mut rows = rows(root, "agent");
    rows.retain(|row| row.memory_kind == "reminder");
    rows
}
fn setup(root: &Path, mode: &str) -> (Arc<FakeHost>, ProcessEngine) {
    let host = core(root, mode);
    let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
    (host, engine)
}
fn wait_until_due(host: &FakeHost) {
    host.set_now_ms(host.now_ms() + DUE_IN + 1);
}
/// What the host proves of `who` for the reminders of the agent.
fn grant(host: &FakeHost, root: &Path, who: Who) -> JobAuthority {
    let chat = if who == Them { THEIRS } else { DIRECT };
    let principal: Principal =
        serde_json::from_value(turn(root, who, chat, "job")["principal"].clone()).unwrap();
    let agent: AgentContext =
        serde_json::from_value(json!({"origin":"cron","background":true})).unwrap();
    let selected = principal.agent_id.clone();
    let job = JobName::ReminderDispatch;
    let vocabulary = RouteVocabulary::shared();
    JobAuthority::from_host(host, job, &selected, principal, agent, vocabulary).unwrap()
}
/// Run the dispatch job for the person of the tests.
fn dispatch(engine: &ProcessEngine, host: &FakeHost, root: &Path) -> Value {
    let options = serde_json::from_value(json!({"trigger":"harness"})).unwrap();
    let run = engine.run_authorized_job(grant(host, root, Me), options, &Cancel::never());
    serde_json::to_value(run.unwrap()).unwrap()
}
/// Set these columns of the reminders in the table.
fn rewrite(root: &Path, columns: &[(&str, &str)]) {
    let path = root.join("db/current/agent");
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let database = lancedb::connect(path.to_str().unwrap()).execute().await;
        let table = database.unwrap().open_table("memories").execute().await;
        let mut update = table.unwrap().update().only_if("memoryKind = 'reminder'");
        for (column, value) in columns {
            update = update.column(*column, format!("'{value}'"));
        }
        update.execute().await.unwrap();
    });
}
/// Make the reminders of the table what an earlier version left: no person, no agent, the bare directory.
fn unname(root: &Path, with_chat: bool) {
    let directory = fs::canonicalize(root.join("workspace-agent")).unwrap();
    let directory = directory.display().to_string();
    let mut columns = vec![
        ("ownerUserId", ""),
        ("agentId", ""),
        ("workspaceId", ""),
        ("workspaceKey", directory.as_str()),
        ("sourceUrl", ""),
    ];
    if !with_chat {
        columns.push(("sessionKey", ""));
    }
    rewrite(root, &columns);
}
/// Have `who` be reminded of what they said in `made`. An earlier version did that in a group too, which is
/// why there are such reminders; now one is made of a reminder from a direct chat.
fn say_as_before(
    engine: ProcessEngine,
    root: &Path,
    host: &Arc<FakeHost>,
    made: Chat,
) -> ProcessEngine {
    if made.kind == "direct" {
        say(&engine, root, Me, made, "run");
        return engine;
    }
    say(&engine, root, Me, DIRECT, "run");
    drop(engine);
    let chat = [
        ("sessionKey", made.key),
        ("origin", made.origin),
        ("sourceUrl", ""),
    ];
    rewrite(root, &chat);
    ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap()
}

/// What a person asks to be reminded of comes up in their direct chat once it is due, whether or not the
/// dispatch job ran before.
#[test]
fn a_captured_reminder_comes_up_in_the_direct_chat_of_its_person() {
    for mode in MODES {
        for job in [false, true] {
            let scratch = scratch();
            let root = scratch.path();
            let (host, engine) = setup(root, mode);
            say(&engine, root, Me, DIRECT, "run");
            let case = format!("{mode}, job {job}");
            assert!(!reminded(&engine, root, Me, DIRECT), "{case}: not due");
            wait_until_due(&host);
            if job {
                let run = dispatch(&engine, &host, root);
                assert_eq!(run["outcome"], "completed", "{case}: {run}");
                assert_eq!(run["counts"]["dispatched"], 1, "{case}: {run}");
                assert_eq!(run["counts"]["withoutPerson"], 0, "{case}: {run}");
            }
            assert!(reminded(&engine, root, Me, DIRECT), "{case}");
            assert!(!reminded(&engine, root, Me, DIRECT), "{case}: once");
            let shown = reminders(root).remove(0);
            assert_eq!(shown.reminder_status, "presented", "{case}");
            let at = shown.reminded_at.as_f64();
            assert_eq!(at, Some(host.now_ms() as f64), "{case}");
            let run = dispatch(&engine, &host, root);
            assert_eq!(run["counts"]["dispatched"], 0, "{case}: {run}");
        }
    }
}

/// One sentence makes a memory and a reminder, two cards with the same text. Who forgets the memory
/// is still reminded: an appointment that vanishes silently does more harm than one that comes up
/// once more. Forgotten by its own ID, the reminder is gone.
#[test]
fn a_reminder_stays_until_it_is_forgotten_itself() {
    for also in [false, true] {
        let scratch = scratch();
        let root = scratch.path();
        let (host, engine) = setup(root, "active");
        say(&engine, root, Me, DIRECT, "run");
        let reminder = reminders(root).remove(0);
        let mut memory = rows(root, "agent");
        memory.retain(|row| row.memory_kind != "reminder");
        assert_eq!(memory.len(), 1);
        assert_eq!(memory[0].text, reminder.text);
        let forget = |id: &str| {
            let request = asks(root, DIRECT, &json!({ "id": id }));
            assert!(call(&engine, "engine.memory.forget", &request).is_ok());
        };
        forget(&memory[0].id);
        if also {
            forget(&reminder.id);
        }
        wait_until_due(&host);
        dispatch(&engine, &host, root);
        assert_eq!(reminded(&engine, root, Me, DIRECT), !also);
        assert!(!reminded(&engine, root, Me, DIRECT));
        engine.close(None).unwrap();
    }
}

/// Wherever a person made it, a reminder comes up for that person in a direct chat and nowhere else: not
/// for somebody else, not in a group, not for a speaker nobody can name.
#[test]
fn a_reminder_comes_up_for_its_person_and_nobody_else() {
    for mode in MODES {
        for made in [DIRECT, GROUP, TERMINAL] {
            let scratch = scratch();
            let root = scratch.path();
            let (host, engine) = setup(root, mode);
            let engine = say_as_before(engine, root, &host, made);
            wait_until_due(&host);
            let others = [
                (Them, THEIRS),
                (Them, DIRECT),
                (Them, TERMINAL),
                (Them, GROUP),
                (Me, GROUP),
                (Me, CHANNEL),
                (Nobody, DIRECT),
                (Nobody, GROUP),
                (Nobody, TERMINAL),
                (Claimed, DIRECT),
                (Claimed, TERMINAL),
            ];
            for (who, chat) in others {
                assert!(
                    !reminded(&engine, root, who, chat),
                    "{mode} {made:?}: {who:?} {chat:?}"
                );
            }
            // Asking elsewhere used nothing up.
            let asked = if made.id == TERMINAL.id {
                DIRECT
            } else {
                TERMINAL
            };
            assert!(reminded(&engine, root, Me, asked), "{mode} {made:?}");
        }
    }
}

/// Two people who ask for the same thing in the same instant are both reminded, one person once.
#[test]
fn the_same_reminder_of_two_people_is_two() {
    for mode in MODES {
        let scratch = scratch();
        let root = scratch.path();
        let (host, engine) = setup(root, mode);
        for (at, (who, chat)) in [(Me, DIRECT), (Them, THEIRS), (Me, TERMINAL)]
            .into_iter()
            .enumerate()
        {
            let said = turn(root, who, chat, &format!("run-{at}"));
            capture(&engine, serde_json::from_value(said).unwrap());
        }
        assert_eq!(reminders(root).len(), 2, "{mode}");
        wait_until_due(&host);
        assert!(reminded(&engine, root, Me, DIRECT), "{mode}");
        assert!(reminded(&engine, root, Them, THEIRS), "{mode}");
        assert!(!reminded(&engine, root, Them, THEIRS), "{mode}");
    }
}

/// Nobody would ever see a reminder without a person, so none is made; what was said is kept as a card.
#[test]
fn without_a_person_there_is_a_card_and_no_reminder() {
    for who in [Nobody, Claimed] {
        let scratch = scratch();
        let root = scratch.path();
        let (_, engine) = setup(root, "shadow");
        say(&engine, root, who, DIRECT, "run");
        assert!(reminders(root).is_empty(), "{who:?}");
        assert_eq!(rows(root, "agent").len(), 1, "{who:?}");
    }
}

/// While something else changes the store the recall does not wait. The reminder is shown, and as that
/// could not be noted it comes up again: better twice than never.
#[test]
fn a_reminder_that_cannot_be_noted_as_shown_comes_up_again() {
    let scratch = scratch();
    let root = scratch.path();
    let (host, engine) = setup(root, "shadow");
    say(&engine, root, Me, DIRECT, "run");
    wait_until_due(&host);
    {
        let _busy = engine.operations.mutation().unwrap();
        reported::take();
        assert!(reminded(&engine, root, Me, DIRECT));
        assert!(reminded(&engine, root, Me, DIRECT));
        let mut said = reported::take();
        said.retain(|(component, _)| *component == "reminders");
        assert_eq!(said, [("reminders", "not-noted-as-shown"); 2]);
    }
    assert!(reminded(&engine, root, Me, DIRECT));
    assert!(!reminded(&engine, root, Me, DIRECT));
}

/// A reminder that was settled between being read and being noted as shown stays settled.
#[test]
fn only_an_unchanged_reminder_is_noted_as_shown() {
    let scratch = scratch();
    let root = scratch.path();
    let (host, engine) = setup(root, "shadow");
    say(&engine, root, Me, DIRECT, "run");
    drop(engine);
    let store = Store::open(&root.join("db/current/agent"), OpenMode::ReadWrite, None).unwrap();
    let read = reminders(root).remove(0);
    let mut settled = read.clone();
    settled.reminder_status = "acknowledged".into();
    store.upsert(std::slice::from_ref(&settled)).unwrap();
    assert_eq!(store.present_reminders(&[&read], host.now_ms()).unwrap(), 0);
    assert_eq!(reminders(root).remove(0).reminder_status, "acknowledged");
}

/// The same for one made in a thread of a direct chat: it comes up in the whole chat and in no other,
/// also not in one whose id only begins alike.
#[test]
fn a_reminder_without_a_person_from_a_thread_comes_up_in_its_chat() {
    let telegram = |id: &'static str| Chat {
        account: "4711",
        id,
        ..DIRECT
    };
    let room = |id: &'static str| Chat { id, ..MATRIX };
    for (made, same, others) in [
        (
            telegram("99:7"),
            [telegram("99"), telegram("99:8")],
            vec![telegram("990"), telegram("99:garden"), telegram("9")],
        ),
        (
            telegram("99"),
            [telegram("99"), telegram("99:8")],
            vec![telegram("990:8"), telegram("99:8:8")],
        ),
        // The key of this chat begins with the key of the room without a server.
        (
            MATRIX_THREAD,
            [MATRIX, room("!Room:example.org:8448:$Other")],
            vec![room("!Room"), room("!Room:example.org"), OTHER_MATRIX_BOT],
        ),
    ] {
        for own in same {
            let scratch = scratch();
            let root = scratch.path();
            let (host, engine) = setup(root, "active");
            say(&engine, root, Me, made, "run");
            drop(engine);
            unname(root, true);
            let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
            wait_until_due(&host);
            for other in &others {
                assert!(
                    !reminded(&engine, root, Me, *other),
                    "{made:?} in {other:?}"
                );
            }
            assert!(reminded(&engine, root, Me, own), "{made:?} in {own:?}");
        }
    }
}

/// A reminder of an earlier version names no person. If it says in which direct chat it was made, it comes
/// up there, as only one person has that chat. If not, it is shown to nobody, stays and is counted.
#[test]
fn a_reminder_without_a_person_comes_up_in_its_own_direct_chat_or_is_counted() {
    for (made, with_chat, there) in [
        (DIRECT, true, true),
        (TERMINAL, true, true),
        (GROUP, true, false),
        (DIRECT, false, false),
    ] {
        for mode in MODES {
            let case = format!("{mode} {made:?} {with_chat}");
            let scratch = scratch();
            let root = scratch.path();
            let (host, engine) = setup(root, mode);
            drop(say_as_before(engine, root, &host, made));
            unname(root, with_chat);
            let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
            wait_until_due(&host);
            let run = dispatch(&engine, &host, root);
            assert_eq!(run["counts"]["dispatched"], 0, "{case}: {run}");
            let counted = usize::from(!there);
            assert_eq!(run["counts"]["withoutPerson"], counted, "{case}: {run}");
            assert_eq!(
                stranded_reminders(&root.join("db")).unwrap(),
                counted,
                "{case}"
            );
            for (who, chat) in [
                (Them, THEIRS),
                (Me, GROUP),
                (Me, DIRECT),
                (Me, TERMINAL),
                (Nobody, DIRECT),
            ] {
                let own = there && who == Me && chat.id == made.id;
                assert_eq!(
                    reminded(&engine, root, who, chat),
                    own,
                    "{case}: {who:?} {chat:?}"
                );
            }
            let status = &reminders(root).remove(0).reminder_status;
            let expected = if there { "presented" } else { "scheduled" };
            assert_eq!(status, expected, "{case}");
        }
    }
}

/// Embedding a table anew leaves a copy of every row; a reminder in both is one.
#[test]
fn a_reminder_without_a_person_counts_once_for_all_generations() {
    fn copy(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let to = to.join(entry.file_name());
            if entry.path().is_dir() {
                copy(&entry.path(), &to);
            } else {
                fs::copy(entry.path(), to).unwrap();
            }
        }
    }
    let scratch = scratch();
    let root = scratch.path();
    let (_, engine) = setup(root, "shadow");
    say(&engine, root, Me, DIRECT, "run");
    drop(engine);
    unname(root, false);
    let base = root.join("db");
    copy(
        &base.join("current/agent"),
        &base.join("generations/next/agent"),
    );
    assert_eq!(stranded_reminders(&base).unwrap(), 1);
}

/// The next request to `listener`, read to its end: a socket that is closed with something unread
/// can take the answer back.
fn delivery(listener: &std::net::TcpListener) -> std::net::TcpStream {
    use std::io::{BufRead, BufReader, Read};
    // A job that sends nothing fails the test instead of leaving it here.
    listener.set_nonblocking(true).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    let socket = loop {
        if let Ok((socket, _)) = listener.accept() {
            break socket;
        }
        assert!(std::time::Instant::now() < deadline, "nothing was sent");
        std::thread::sleep(Duration::from_millis(5));
    };
    socket.set_nonblocking(false).unwrap();
    let mut reader = BufReader::new(socket);
    let mut length = 0;
    loop {
        let mut line = String::new();
        assert!(reader.read_line(&mut line).unwrap() > 0);
        if line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap();
            }
        }
    }
    reader.read_exact(&mut vec![0; length]).unwrap();
    reader.into_inner()
}
/// A reminder that is due and goes to a webhook.
fn with_webhook(root: &Path) -> (Arc<FakeHost>, ProcessEngine, std::net::TcpListener) {
    let (host, engine) = setup(root, "shadow");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut config = serde_json::to_value(host.config()).unwrap();
    let url = format!("http://{}/remind", listener.local_addr().unwrap());
    config["reminders"] = json!({"deliveryMode":"webhook","webhookUrl":url});
    host.set_config(serde_json::from_value(config).unwrap());
    host.set_egress(Decision::Allow {
        address_rules: AddressRules {
            allow_loopback: true,
            ..Default::default()
        },
    });
    say(&engine, root, Me, DIRECT, "run");
    wait_until_due(&host);
    (host, engine, listener)
}

/// A person who is shown the reminder while its delivery is on the way has seen it: the job neither calls
/// that a failure nor sends it again, whether the webhook refuses it or never answers.
#[test]
fn a_reminder_shown_during_its_delivery_is_settled() {
    use std::io::Write;
    for answers in [true, false] {
        let scratch = scratch();
        let root = scratch.path();
        let (host, engine, listener) = with_webhook(root);
        let run = std::thread::scope(|scope| {
            let shown = scope.spawn(|| {
                let mut socket = delivery(&listener);
                let shown = reminded(&engine, root, Me, DIRECT);
                if answers {
                    write!(
                        socket,
                        "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n"
                    )
                    .unwrap();
                }
                shown
            });
            let run = dispatch(&engine, &host, root);
            assert!(shown.join().unwrap());
            run
        });
        assert_eq!(run["outcome"], "completed", "{run}");
        for open in ["unsettled", "unconfirmed"] {
            assert_eq!(run["counts"][open], 0, "{run}");
        }
        assert_eq!(run["counts"]["failed"], usize::from(answers), "{run}");
        assert_eq!(reminders(root).remove(0).reminder_status, "presented");
        assert_eq!(dispatch(&engine, &host, root)["counts"]["dispatched"], 0);
    }
}

/// A webhook that takes the reminder and never answers may have delivered it. The job says so and does
/// not send it again. It is not lost: it comes up in the person's next direct chat, once.
#[test]
fn a_reminder_without_an_answer_from_its_webhook_comes_up_once_in_the_chat() {
    let scratch = scratch();
    let root = scratch.path();
    let (host, engine, listener) = with_webhook(root);
    let run = std::thread::scope(|scope| {
        let taken = scope.spawn(|| drop(delivery(&listener)));
        let run = dispatch(&engine, &host, root);
        taken.join().unwrap();
        run
    });
    assert_eq!(run["outcome"], "incomplete", "{run}");
    assert_eq!(run["reason"], "reminder_delivery_unconfirmed", "{run}");
    assert_eq!(run["counts"]["unconfirmed"], 1, "{run}");
    assert_eq!(run["counts"]["unsettled"], 0, "{run}");
    assert_eq!(reminders(root).remove(0).reminder_status, "pending");
    host.set_now_ms(host.now_ms() + 24 * 3_600_000);
    let next = dispatch(&engine, &host, root);
    assert_eq!(next["outcome"], "completed", "{next}");
    assert_eq!(next["counts"]["dispatched"], 0, "{next}");
    assert!(reminded(&engine, root, Me, DIRECT));
    assert!(!reminded(&engine, root, Me, DIRECT));
    assert_eq!(reminders(root).remove(0).reminder_status, "presented");
}

/// Answer the next request to `listener` with this status line.
fn answering<'scope>(
    scope: &'scope std::thread::Scope<'scope, '_>,
    listener: &'scope std::net::TcpListener,
    answer: &'static str,
) -> std::thread::ScopedJoinHandle<'scope, ()> {
    use std::io::Write;
    scope.spawn(move || {
        let mut socket = delivery(listener);
        write!(socket, "HTTP/1.1 {answer}\r\nContent-Length: 0\r\n\r\n").unwrap();
    })
}

/// A webhook that breaks down over a reminder, answers too late or sends it on to somewhere else may have
/// delivered it all the same. It is not asked again; the next direct chat mentions the reminder.
#[test]
fn a_webhook_that_does_not_plainly_refuse_is_not_asked_again() {
    for answer in [
        "503 Unavailable",
        "500 Error",
        "408 Timeout",
        "302 Found\r\nLocation: /b",
    ] {
        let scratch = scratch();
        let root = scratch.path();
        let (host, engine, listener) = with_webhook(root);
        let run = std::thread::scope(|scope| {
            answering(scope, &listener, answer);
            dispatch(&engine, &host, root)
        });
        assert_eq!(
            run["reason"], "reminder_delivery_unconfirmed",
            "{answer}: {run}"
        );
        assert_eq!(run["counts"]["failed"], 0, "{answer}: {run}");
        host.set_now_ms(host.now_ms() + 600_000);
        let next = dispatch(&engine, &host, root);
        assert_eq!(next["counts"]["dispatched"], 0, "{answer}: {next}");
        assert!(reminded(&engine, root, Me, DIRECT), "{answer}");
        assert!(!reminded(&engine, root, Me, DIRECT), "{answer}");
    }
}

/// A webhook that refuses to the last leaves the reminder to the next direct chat. Until then nobody else is
/// told, and it is not lost.
#[test]
fn a_reminder_refused_to_the_last_comes_up_in_the_chat() {
    let scratch = scratch();
    let root = scratch.path();
    let (host, engine, listener) = with_webhook(root);
    for attempt in 1..=5 {
        let run = std::thread::scope(|scope| {
            answering(scope, &listener, "403 Forbidden");
            dispatch(&engine, &host, root)
        });
        assert_eq!(run["counts"]["failed"], 1, "{attempt}: {run}");
        host.set_now_ms(host.now_ms() + 300_000);
    }
    let run = dispatch(&engine, &host, root);
    assert_eq!(run["counts"]["dispatched"], 0, "{run}");
    assert!(reminded(&engine, root, Me, DIRECT));
    assert!(!reminded(&engine, root, Me, DIRECT));
}

/// Two hours late a reminder disturbs nobody any more. It waits for the next conversation.
#[test]
fn what_is_long_past_goes_to_no_webhook() {
    let scratch = scratch();
    let root = scratch.path();
    let (host, engine, listener) = with_webhook(root);
    host.set_now_ms(host.now_ms() + 120 * 60_000);
    let run = dispatch(&engine, &host, root);
    assert_eq!(run["counts"]["dispatched"], 0, "{run}");
    listener.set_nonblocking(true).unwrap();
    assert!(listener.accept().is_err());
    assert!(reminded(&engine, root, Me, DIRECT));
    assert!(!reminded(&engine, root, Me, DIRECT));
}

/// "Weck mich um 7" is too short to be a memory, and it is a request all the same.
#[test]
fn a_message_too_short_to_be_a_memory_still_sets_a_reminder() {
    let scratch = scratch();
    let root = scratch.path();
    let (host, engine) = setup(root, "active");
    for (run, text) in [
        ("run-1", "Weck mich in 2 min"),
        ("run-2", "Wie geht es dir?"),
    ] {
        let said = turn_with(root, Me, DIRECT, run, text);
        let done = capture(&engine, serde_json::from_value(said).unwrap());
        assert_eq!(done["stored"], 0, "{text}: {done}");
        assert_eq!(pending_admissions(root), 0, "{text}");
    }
    let found = rows(root, "agent");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].memory_kind, "reminder");
    assert_eq!(found[0].text, "Weck mich in 2 min");
    wait_until_due(&host);
    assert!(nudge(&engine, root, Me, DIRECT).contains("Weck mich"));
}

/// What the Core says about when a message was written decides, and not when its turn ended.
#[test]
fn a_length_of_time_counts_from_the_message() {
    let scratch = scratch();
    let root = scratch.path();
    let (host, engine) = setup(root, "active");
    let said_at = host.now_ms() - 60_000;
    let metadata = json!([{"timestamp":said_at,"isError":false}]);
    let handle = engine
        .capture_host_turn(
            serde_json::from_value(turn(root, Me, DIRECT, "run")).unwrap(),
            serde_json::from_value(json!({})).unwrap(),
            Some(serde_json::from_value(metadata).unwrap()),
        )
        .unwrap();
    let done = handle.done.recv_timeout(Duration::from_secs(60)).unwrap();
    assert_eq!(serde_json::to_value(done).unwrap()["stored"], 1);
    let due = reminders(root).remove(0).remind_at.as_i64();
    assert_eq!(due, Some(said_at + DUE_IN));
}

#[path = "engine_reminder_delivery_tests.rs"]
mod delivery_by_the_host;
