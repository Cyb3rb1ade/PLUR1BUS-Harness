//! What the agent teaches itself: which cards count, when the owner has to be asked, and what becomes of a
//! skill whose cards are gone. Over real captures and through the job, as the scheduler runs it.
use super::super::handover::asks;
use super::*;
use crate::{
    context::RequestContext,
    neo::turn_batch::MessageMetadata,
    ops::tombstone_refs::MissingRefs,
    recall::{
        acl::AclSubject,
        origin::{OriginFilter, Surface},
        remarks::gate,
        render::RenderRequest,
    },
    store::{directory::TrustedDirectory, kernel_lease},
};

/// One procedure in separate messages.
const CHECKS: [&str; 4] = [
    "I always verify the checksums before a release.",
    "We always publish checksums beside every release archive.",
    "For a release I always want the checksums signed.",
    "A release always waits until its checksums were read twice.",
];
/// Only what was said twice in the direct chat may pass without the owner.
const REPEATED: &str = r#"{"enabled":true,"autoApply":"on","autoApplyEvidence":"direct-repeated"}"#;

impl Fixture {
    fn miner(settings: &str) -> Self {
        let f = Self::new("shadow", &json!({}));
        f.set_miner(settings);
        *f.answer.lock().unwrap() = json!({"skillName":"release-checksums",
            "skillTitle":"Release checksums","description":"Checks before a release.",
            "instructions":"Verify every checksum before publishing.","confidence":0.9})
        .to_string();
        f
    }
    fn set_miner(&self, settings: &str) {
        let mut config = serde_json::to_value(self.host.config()).unwrap();
        config["skillMiner"] = serde_json::from_str(settings).unwrap();
        self.host
            .set_config(serde_json::from_value(config).unwrap());
    }
    fn teach(&self, chat: Chat, text: &str) -> String {
        let said = json!([{"role":"user","content":text}]);
        self.say(chat, &format!("run {text}"), &said);
        id_of(self.root(), text)
    }
    /// The same in a turn in which the agent ran `tool` before it answered.
    fn teach_after(&self, tool: &str, text: &str) -> String {
        let messages = json!([{"role":"user","content":text},
            {"role":"tool","content":"What the tool found."},
            {"role":"assistant","content":"I have looked at it."}]);
        let turn = DIRECT.turn(self.root(), &format!("run {text}"), &messages);
        let mut metadata = vec![MessageMetadata::default(); 3];
        metadata[1].tool_name = Some(tool.into());
        let turn = serde_json::from_value(turn).unwrap();
        let handle = self
            .engine
            .capture_host_turn(turn, options(), Some(metadata))
            .unwrap();
        assert_eq!(done(&handle)["reason"], Value::Null);
        id_of(self.root(), text)
    }
    fn skills(&self) -> PathBuf {
        let binding = private_key(self.grant(JobName::SkillMiner).request()).unwrap();
        self.root().join("db/_skills").join(binding)
    }
    fn proposals(&self) -> Vec<Value> {
        let ledger = self.skills().join("skill-proposals.jsonl");
        fs::read_to_string(ledger)
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
    /// What the job makes of the cards there are now, as if it had never run.
    fn first_run(&self) -> (Value, Vec<Value>) {
        let _ = fs::remove_dir_all(self.root().join("db/_skills"));
        let done = self.run(JobName::SkillMiner);
        assert_eq!(done["outcome"], "completed", "{done}");
        (done["counts"].clone(), self.proposals())
    }
}

/// A long message is stored as a whole and in pieces. The person still said it once, so it is no recurring
/// procedure, and the model is not even asked.
#[test]
fn a_message_that_left_many_cards_was_said_once() {
    let f = Fixture::miner(REPEATED);
    let long: Vec<_> = (1..=12)
        .map(|n| format!("I always verify checksum list {n} before the release."))
        .collect();
    f.teach(DIRECT, &long.join("\n\n"));
    let cards = rows(f.root(), "agent").len();
    assert!(cards > 3, "{cards}");
    let (counts, proposals) = f.first_run();
    assert_eq!(counts["scanned"], cards);
    assert_eq!(counts["llmCalls"], 0, "{counts}");
    assert_eq!(proposals, [Value::Null; 0]);

    f.teach(DIRECT, CHECKS[0]);
    f.teach(DIRECT, CHECKS[1]);
    let (_, proposals) = f.first_run();
    assert_eq!(proposals.len(), 1, "{proposals:?}");
    assert_eq!(proposals[0]["evidence"]["messages"], 3, "{proposals:?}");
}

/// Every setting but the one word asks, and so does every card that is not certainly the person's own from
/// a direct chat. Whatever the answer, the skill is only proposed.
#[test]
fn the_owner_is_asked_unless_cards_and_settings_are_certain() {
    let f = Fixture::miner("{}");
    let ids = CHECKS[..3].iter().map(|text| f.teach(DIRECT, text));
    let ids: Vec<_> = ids.collect();
    let asked = |settings: &str| {
        f.set_miner(settings);
        let (counts, proposals) = f.first_run();
        assert_eq!(proposals.len(), 1, "{settings}: {counts}");
        let [proposal] = &proposals[..] else {
            unreachable!()
        };
        assert_eq!(proposal["status"], "pending_review");
        let reason = proposal["approvalReason"].as_str().map(str::to_owned);
        assert_eq!(proposal["needsApproval"], reason.is_some(), "{proposal}");
        assert_eq!(counts["needApproval"], usize::from(reason.is_some()));
        reason
    };
    let on = r#"{"enabled":true,"autoApply":"on"}"#;
    let with_floor = |floor: &str| {
        let more = format!(r#","autoApplyMinConfidence":{floor}}}"#);
        REPEATED.replace('}', &more)
    };
    for (settings, reason) in [
        (r#"{"enabled":true}"#, Some("auto-apply-off")),
        (
            r#"{"enabled":true,"autoApply":"host"}"#,
            Some("auto-apply-off"),
        ),
        (on, Some("not-reviewed")),
        (REPEATED, None),
        (with_floor("0.9").as_str(), None),
        (with_floor("0.95").as_str(), Some("low-confidence")),
        (with_floor("null").as_str(), None),
    ] {
        assert_eq!(asked(settings).as_deref(), reason, "{settings}");
    }
    // A card whose chat nobody knows, then a confidential one: what the table says beside the card counts.
    f.sql(&ids[1], &[("sessionKey", "")]);
    assert_eq!(asked(REPEATED).as_deref(), Some("chat-unknown"));
    f.sql(&ids[1], &[("sessionKey", DIRECT.key)]);
    assert_eq!(asked(REPEATED), None);
    f.sql(&ids[1], &[("sensitivity", "confidential")]);
    assert_eq!(asked(REPEATED).as_deref(), Some("confidential-evidence"));
    f.sql(&ids[1], &[("sensitivity", "")]);
    for id in &ids {
        f.sql(id, &[("epistemicStatus", "corroborated")]);
    }
    assert_eq!(asked(on), None);
    // One card from the group is enough, although the others were all confirmed.
    f.teach(GROUP, CHECKS[3]);
    assert_eq!(asked(REPEATED).as_deref(), Some("group-evidence"));
}

/// What is said in a turn in which the agent reads a page can repeat the page. It stays a card and is no
/// evidence, neither for the count nor for the model.
#[test]
fn what_was_said_beside_a_text_from_outside_is_no_evidence() {
    let f = Fixture::miner(REPEATED);
    f.teach(DIRECT, CHECKS[0]);
    f.teach_after("file.read", CHECKS[1]);
    let beside = f.teach_after("web.fetch", CHECKS[2]);
    let (counts, proposals) = f.first_run();
    assert_eq!(
        (&counts["scanned"], &counts["llmCalls"]),
        (&json!(2), &json!(0))
    );
    assert_eq!(proposals, [Value::Null; 0]);
    assert!(f.recall(DIRECT).contains(CHECKS[2]));

    f.teach(DIRECT, CHECKS[3]);
    let (_, proposals) = f.first_run();
    let named = proposals[0]["evidence"]["memoryIds"].as_array().unwrap();
    assert_eq!(named.len(), 3);
    assert!(!named.contains(&json!(beside)));
    let asked = f.asked.lock().unwrap().join("\n");
    assert!(
        asked.contains(CHECKS[3]) && !asked.contains(CHECKS[2]),
        "{asked}"
    );
}

/// A value nobody meant stops the start instead of being read as the milder one.
#[test]
fn the_settings_of_the_miner_are_checked() {
    for (miner, good) in [
        (json!({"autoApplyEvidence":"reviewed"}), true),
        (json!({"autoApplyEvidence":"direct-repeated"}), true),
        (json!({"autoApplyEvidence":"always"}), false),
        (json!({"autoApplyMinConfidence":0}), true),
        (json!({"autoApplyMinConfidence":1}), true),
        (json!({"autoApplyMinConfidence":null}), true),
        (json!({"autoApplyMinConfidence":1.01}), false),
        (json!({"autoApplyMinConfidence":-0.1}), false),
        (json!({"autoApplyMinConfidence":"0.8"}), false),
        (json!({"autoApplyMinimum":0.8}), false),
    ] {
        let config = json!({"skillMiner":miner});
        assert_eq!(crate::config::validate(&config).is_ok(), good, "{config}");
    }
}

const LEFT: (&str, &str) = ("skills", "proposals-not-taken-out");
/// What the model wrote (`Fixture::miner`).
const WRITTEN: &str = "Verify every checksum";

impl Fixture {
    fn ledger(&self) -> PathBuf {
        self.skills().join("skill-proposals.jsonl")
    }
    fn text(&self) -> String {
        fs::read_to_string(self.ledger()).unwrap()
    }
    fn forget(&self, id: &str) {
        let request = asks(self.root(), DIRECT, &json!({ "id": id }));
        call(&self.engine, "engine.memory.forget", &request).unwrap();
    }
    /// What the recovery pass reports, each time it runs.
    fn passes(&self) -> impl Fn() -> Vec<(&'static str, &'static str)> {
        let stores = self.engine.live_stores.recall_pools().unwrap();
        let base = self.root().join("db");
        let missing = MissingRefs::new(base.clone(), base.join("_neo"), stores);
        let missing = missing.with_diaries(self.host.clone());
        move || {
            reported::take();
            missing.run(&Cancel::never());
            reported::take()
        }
    }
    /// Three messages and what the miner made of them.
    fn with_a_proposal() -> (Self, Vec<String>) {
        let f = Self::miner(REPEATED);
        let ids = CHECKS[..3].iter().map(|text| f.teach(DIRECT, text));
        let ids = ids.collect();
        assert_eq!(f.first_run().1.len(), 1);
        assert!(f.text().contains(WRITTEN));
        (f, ids)
    }
}

/// The text was made from the forgotten card, so it goes with it, also where the miner is switched off by
/// now. What is left of the evidence can make a new one, and the model does not hear of the old one.
#[test]
fn an_open_proposal_goes_with_each_of_its_cards() {
    let (f, ids) = Fixture::with_a_proposal();
    f.set_miner(r#"{"enabled":false}"#);
    f.forget(&ids[1]);
    assert_eq!(f.text(), "");
    assert_eq!(f.passes()(), []);

    f.set_miner(REPEATED);
    f.teach(DIRECT, CHECKS[3]);
    f.host.set_now_ms(f.host.now_ms() + 86_400_000);
    f.asked.lock().unwrap().clear();
    let done = f.run(JobName::SkillMiner);
    assert_eq!(done["counts"]["proposalsCreated"], 1, "{done}");
    let asked = f.asked.lock().unwrap().join("\n");
    assert!(!asked.contains(WRITTEN), "{asked}");
    assert!(!asked.contains(CHECKS[1]), "{asked}");
}

/// Cards also end without being forgotten. A proposal waits as long as one of them is left.
#[test]
fn a_proposal_without_any_card_is_withdrawn() {
    let (f, ids) = Fixture::with_a_proposal();
    let run = || {
        f.host.set_now_ms(f.host.now_ms() + 86_400_000);
        f.run(JobName::SkillMiner)["counts"]["proposalsWithdrawn"].clone()
    };
    for id in &ids[..2] {
        f.sql(id, &[("status", "superseded")]);
    }
    assert_eq!(run(), 0);
    assert!(f.text().contains(WRITTEN));
    f.sql(&ids[2], &[("status", "superseded")]);
    assert_eq!(run(), 1);
    assert_eq!(f.text(), "");
}

/// Somebody took the skill over and may work with it. It stays, and its entry says once that the owner has
/// to look at it.
#[test]
fn a_skill_that_was_taken_over_waits_for_its_owner() {
    let (f, ids) = Fixture::with_a_proposal();
    let active = f.text().replace("pending_review", "active");
    fs::write(f.ledger(), active).unwrap();
    f.forget(&ids[0]);
    let [skill] = &f.proposals()[..] else {
        panic!("{}", f.text())
    };
    assert_eq!(skill["status"], "active");
    assert_eq!(skill["review"]["reason"], "evidence-forgotten");
    assert!(f.text().contains(WRITTEN));
    let noted = f.text();
    f.forget(&ids[1]);
    assert_eq!(f.passes()(), []);
    assert_eq!(f.text(), noted);

    // The same procedure is found again. Nothing is built on the old text, and the model hears the name only.
    f.teach(DIRECT, CHECKS[3]);
    f.teach(
        DIRECT,
        "I always compare the checksums of a release with the list.",
    );
    f.host.set_now_ms(f.host.now_ms() + 86_400_000);
    f.asked.lock().unwrap().clear();
    let done = f.run(JobName::SkillMiner);
    assert_eq!(done["counts"]["proposalsCreated"], 0, "{done}");
    assert_eq!(f.text(), noted);
    let asked = f.asked.lock().unwrap().join("\n");
    assert!(
        asked.contains("release-checksums") && !asked.contains(WRITTEN),
        "{asked}"
    );
}

/// Whoever forgets does not wait for a miner that asks its model. The recovery pass makes up for it, and
/// also for a ledger that a backup brought back.
#[test]
fn a_ledger_the_miner_works_on_is_waited_for() {
    let (f, ids) = Fixture::with_a_proposal();
    let before = f.text();
    let directory = TrustedDirectory::open(&f.skills()).unwrap();
    let lease = kernel_lease::try_acquire(&directory, "skill-miner").unwrap();
    assert!(lease.is_some());
    f.forget(&ids[0]);
    let pass = f.passes();
    assert_eq!([pass(), pass()], [[LEFT], [LEFT]]);
    assert_eq!(f.text(), before);
    drop(lease);
    for _ in 0..2 {
        assert_eq!(pass(), []);
        assert_eq!(f.text(), "");
        fs::write(f.ledger(), &before).unwrap();
    }
}

/// The card was corrected before it was forgotten. The skill was made from what it said first.
#[test]
fn an_earlier_version_of_a_forgotten_card_is_forgotten_too() {
    let (f, ids) = Fixture::with_a_proposal();
    let before = f.text();
    let more = json!({"id":ids[0],"newText":"I always verify the signature before a release."});
    let corrected = call(
        &f.engine,
        "engine.memory.correct",
        &asks(f.root(), DIRECT, &more),
    );
    f.forget(corrected.unwrap()["id"].as_str().unwrap());
    assert_eq!(f.text(), "");
    fs::write(f.ledger(), before).unwrap();
    assert_eq!(f.passes()(), []);
    assert_eq!(f.text(), "");
}

/// Each question to the model names the skills there are. If a card is forgotten between two of them, the
/// run ends: the next question could still hold what was made from it.
#[test]
fn a_run_ends_when_a_card_is_forgotten_meanwhile() {
    let (f, ids) = Fixture::with_a_proposal();
    // Newer than the first ones and without a word in common, so they come first and by themselves.
    f.later(7);
    for when in ["morning", "midday", "evening"] {
        f.teach(
            DIRECT,
            &format!("Usually the greenhouse window gets opened at {when}."),
        );
        f.teach(
            DIRECT,
            &format!("I prefer the library cupboard sorted by {when}."),
        );
    }
    f.asked.lock().unwrap().clear();
    let answer = f.answer.lock().unwrap();
    std::thread::scope(|scope| {
        let job = scope.spawn(|| {
            let options = serde_json::from_value(json!({"trigger":"manual"})).unwrap();
            let grant = f.grant(JobName::SkillMiner);
            f.engine
                .run_authorized_job(grant, options, &Cancel::never())
        });
        // The model has the question and is still thinking.
        let end = Instant::now() + Duration::from_secs(60);
        while f.asked.try_lock().is_ok() {
            assert!(Instant::now() < end, "the model was not asked");
            std::thread::sleep(Duration::from_millis(1));
        }
        f.forget(&ids[0]);
        drop(answer);
        let _ = job.join().unwrap();
    });
    let asked = f.asked.lock().unwrap();
    assert_eq!(asked.len(), 1, "{asked:#?}");
    assert!(asked[0].contains(WRITTEN));
}

const TITLE: &str = "“Release checksums”";

impl Fixture {
    fn later(&self, days: i64) {
        let now = self.host.now_ms() + days * 86_400_000;
        self.host.set_now_ms(now);
    }
    /// What a recall in `chat` says about skills. `person` asks.
    fn hears(&self, chat: Chat, person: &str) -> Option<String> {
        let mut turn = chat.turn(self.root(), "ask", &Value::Null);
        turn["principal"]["user"] = json!(harness_user_principal(person));
        let query = json!({"query":"What about the release?","principal":turn["principal"],
            "agent":turn["agent"]});
        let request = json!({"query":query,"options":{"reranker":"off"}});
        let result = without_read_lock(|| call(&self.engine, "engine.recall", &request));
        let result = result.unwrap();
        let blocks = result["blocks"].as_array().unwrap().iter();
        let text: String = blocks.filter_map(|block| block["text"].as_str()).collect();
        let start = text.find("<skill-hint>")?;
        Some(text[start..].to_owned())
    }
    fn cap(&self, chars: usize) {
        let mut config = serde_json::to_value(self.host.config()).unwrap();
        config["recall"]["globalInjectMaxChars"] = json!(chars);
        self.host
            .set_config(serde_json::from_value(config).unwrap());
    }
}

/// The word about a draft is for the person whose cards it was made from, alone with the agent. It is said
/// once, and then not again before there is another draft and six days are over. Where the check is applied
/// it is also held back where one of the cards is, here in the other direct chat of the same person.
#[test]
fn a_draft_is_named_once_and_only_to_its_owner_in_a_direct_chat() {
    for mode in ["shadow", "active"] {
        let (f, _) = Fixture::with_a_proposal();
        let mut config = serde_json::to_value(f.host.config()).unwrap();
        config["recall"]["contextWeighting"] = json!({"mode":mode});
        f.host.set_config(serde_json::from_value(config).unwrap());
        for chat in [GROUP, CHANNEL] {
            assert_eq!(f.hears(chat, "local-owner"), None, "{mode} {chat:?}");
        }
        assert_eq!(f.hears(THEIRS, "somebody-else"), None, "{mode}");
        f.set_miner(r#"{"enabled":false}"#);
        assert_eq!(f.hears(DIRECT, "local-owner"), None, "{mode}");
        f.set_miner(REPEATED);
        let said = f.hears(DIRECT, "local-owner").unwrap();
        assert!(
            said.contains(TITLE) && said.contains("only a draft"),
            "{said}"
        );
        f.later(7);
        assert_eq!(f.hears(DIRECT, "local-owner"), None, "{mode}");

        let another = f
            .text()
            .replace("\"skill-", "\"skill-0")
            .replace("Release", "Final");
        fs::write(f.ledger(), f.text() + &another).unwrap();
        let elsewhere = f.hears(TERMINAL, "local-owner");
        assert_eq!(elsewhere.is_some(), mode == "shadow", "{mode}");
        let said = elsewhere
            .or_else(|| f.hears(DIRECT, "local-owner"))
            .unwrap();
        assert!(
            said.contains("“Final checksums”.") && !said.contains(TITLE),
            "{said}"
        );
        let third = another
            .replace("skill-0", "skill-00")
            .replace("Final", "Third");
        fs::write(f.ledger(), f.text() + &third).unwrap();
        f.later(5);
        assert_eq!(f.hears(DIRECT, "local-owner"), None, "{mode}");
        f.later(1);
        assert!(f.hears(DIRECT, "local-owner").is_some(), "{mode}");
    }
}

/// More drafts than one word has room for are named the next time.
#[test]
fn a_draft_that_was_only_counted_is_named_later() {
    let (f, _) = Fixture::with_a_proposal();
    let first = f.text();
    let more = ["A", "B", "C", "D"].map(|name| {
        let id = format!("\"skill-{name}");
        first.replace("\"skill-", &id).replace("Release", name)
    });
    fs::write(f.ledger(), first + &more.concat()).unwrap();
    let said = f.hears(DIRECT, "local-owner").unwrap();
    assert!(said.contains(" and 2 more."), "{said}");
    f.later(6);
    let rest = f.hears(DIRECT, "local-owner").unwrap();
    assert!(!rest.contains("more"), "{rest}");
    let titles = ["Release", "A", "B", "C", "D"].map(|name| format!("“{name} checksums”"));
    for title in titles {
        assert_ne!(said.contains(&title), rest.contains(&title), "{title}");
    }
    f.later(6);
    assert_eq!(f.hears(DIRECT, "local-owner"), None);
}

/// The block of the memories is cut from its end, where the word stands. What was cut off was not said, so
/// it comes again as soon as there is room.
#[test]
fn a_word_that_was_cut_off_was_not_said() {
    let (f, _) = Fixture::with_a_proposal();
    let state = f.skills().join("skill-hints.json");
    f.cap(1_200);
    let result = f.result(DIRECT);
    let cut = result["deferrals"].as_array().unwrap();
    assert!(cut.iter().any(|it| it["block"] == "memories"), "{result}");
    assert!(!state.exists());
    f.cap(17_000);
    assert!(f.hears(DIRECT, "local-owner").unwrap().contains(TITLE));
    assert!(state.exists());
    assert_eq!(f.hears(DIRECT, "local-owner"), None);
}

/// The owner hears of a skill in use that rests on something they forgot, and nothing of a draft that does
/// and could not be taken back yet.
#[test]
fn what_rests_on_a_forgotten_card_is_told_or_kept_back() {
    let (f, ids) = Fixture::with_a_proposal();
    let directory = TrustedDirectory::open(&f.skills()).unwrap();
    let lease = kernel_lease::try_acquire(&directory, "skill-miner").unwrap();
    f.forget(&ids[0]);
    assert!(f.text().contains(WRITTEN));
    assert_eq!(f.hears(DIRECT, "local-owner"), None);
    drop(lease);

    let active = f.text().replace("pending_review", "active");
    fs::write(f.ledger(), active).unwrap();
    assert_eq!(f.passes()(), []);
    // The skill can be in use although nobody mines any more.
    f.set_miner(r#"{"enabled":false}"#);
    assert_eq!(f.hears(GROUP, "local-owner"), None);
    let said = f.hears(DIRECT, "local-owner").unwrap();
    assert!(
        said.contains("was forgotten") && said.contains(TITLE),
        "{said}"
    );
    f.later(7);
    assert_eq!(f.hears(DIRECT, "local-owner"), None);
}

/// An overlay is a text made from cards. It belongs to its person, and where the check is applied it stays
/// in its chat and goes with each of the cards that set it off.
#[test]
fn an_overlay_follows_recall() {
    for mode in ["shadow", "active"] {
        let (f, ids) = garden(mode, &json!({}));
        let table = f.root().join("db/current/agent");
        let table = Arc::new(Store::open(&table, OpenMode::ReadOnly, None).unwrap());
        let raw = serde_json::to_value(f.host.config()).unwrap();
        let read = |chat: Chat, overlay: &Value| {
            let agent = serde_json::from_value(json!({"origin":"user","background":false}));
            let (principal, host) = (f.principal(chat), f.host.as_ref());
            let asked = RequestContext::build(&principal, &agent.unwrap(), host).unwrap();
            let base = f.root().join("db");
            let origin = OriginFilter::new(&asked, Surface::Recall, &raw, &base);
            origin.attach(Some(vec![table.clone()]));
            let mut render = RenderRequest::new(AclSubject::from_context(&asked), 0.);
            render.overlays = vec![overlay.clone()];
            without_read_lock(|| gate(&mut render, &asked, Some(&origin)));
            !render.overlays.is_empty()
        };
        let made = |person: &str, key: &str, cards: &[&String]| {
            json!({"agentId":"agent","ownerUserId":harness_user_principal(person),"sessionKey":key,
                "targetMemoryId":ids[0],"shiftType":"meaning","shiftDescription":"It was a relief.",
                "provenance":{"triggerMemoryIds":cards}})
        };
        let own = made("local-owner", DIRECT.key, &[&ids[0], &ids[1]]);
        assert!(read(DIRECT, &own), "{mode}");
        let shadow = mode == "shadow";
        for (chat, overlay) in [
            // Another direct chat of the same person, and the group.
            (TERMINAL, &own),
            (GROUP, &own),
            // Made nobody knows where.
            (DIRECT, &made("local-owner", "", &[&ids[0]])),
            // One of its cards was said elsewhere, or is not there at all.
            (
                DIRECT,
                &made("local-owner", DIRECT.key, &[&ids[0], &ids[GROUP_CARD]]),
            ),
            (DIRECT, &made("local-owner", DIRECT.key, &[&"gone".into()])),
            (DIRECT, &made("local-owner", DIRECT.key, &[])),
        ] {
            assert_eq!(read(chat, overlay), shadow, "{mode} {chat:?} {overlay}");
        }
        let theirs = made("somebody-else", DIRECT.key, &[&ids[0]]);
        assert!(!read(DIRECT, &theirs), "{mode}");
        assert!(!read(DIRECT, &json!({"targetMemoryId":ids[0]})), "{mode}");
    }
}
