//! The private cards that name no person, through the process engine: what the background run of the
//! agent's owner does with them, what the run of anybody else leaves alone, and what nobody sees more of.
#![allow(clippy::unwrap_used, reason = "synthetic fixture failures are fatal")]
use super::*;
use crate::{
    capture::row_defaults::schema_defaults,
    context::{harness_user_principal, RouteVocabulary},
    contract::{testing::FakeHost, MemoryRow},
    jobs::{authority::JobAuthority, lance_scope::LanceScope},
    ops::write::MutationStores,
    recall::acl,
    store::Store,
};
use std::{collections::BTreeMap, fs, time::Instant};

/// 2026-01-13T12:00:00Z.
const NOW: i64 = 1_768_305_600_000;
const DAY: i64 = 86_400_000;
const OWNER: &str = "agent-owner";
const MEMBER: &str = "agent-member";

struct Home {
    scratch: tempfile::TempDir,
    host: Arc<FakeHost>,
    engine: ProcessEngine,
    workspace: String,
}

fn alpha() -> AgentId {
    "alpha".parse().unwrap()
}

fn id(number: u128) -> String {
    uuid::Uuid::from_u128(number).to_string()
}

impl Home {
    fn new(more: Value) -> Self {
        let root = fs::canonicalize(std::env::temp_dir()).unwrap();
        let scratch = tempfile::tempdir_in(root).unwrap();
        // Without Neo: a table that is taken over is looked after whether or not anything else is there.
        let mut config = json!({"baseDbPath":scratch.path().join("db"), "neo":{"enabled":false},
            "dailyConsolidation":{"enabled":true}});
        for (key, value) in more.as_object().unwrap() {
            config[key] = value.clone();
        }
        let host = Arc::new(FakeHost::new(
            scratch.path().join("state"),
            serde_json::from_value(config).unwrap(),
        ));
        host.set_now_ms(NOW);
        host.set_workspace(&alpha(), scratch.path().to_owned());
        let engine = ProcessEngine::new(host.clone(), Some(Seam::FlatEmbedder)).unwrap();
        let _opened = engine.open(&alpha()).unwrap();
        Self {
            workspace: format!("workspace-dir:v1:{}", scratch.path().display()),
            scratch,
            host,
            engine,
        }
    }

    fn authority(&self, job: JobName, person: &str) -> JobAuthority {
        JobAuthority::from_host(
            self.host.as_ref(),
            job,
            &alpha(),
            serde_json::from_value(json!({"agentId":"alpha", "workspace":self.workspace,
                "user":harness_user_principal(person), "channel":"telegram", "accountId":"bot",
                "chat":{"id":"","kind":"direct"}, "trust":"proved"}))
            .unwrap(),
            serde_json::from_value(json!({"origin":"cron", "background":true})).unwrap(),
            RouteVocabulary::shared(),
        )
        .unwrap()
    }

    fn store(&self) -> Arc<Store> {
        let authority = self.authority(JobName::ConsolidateDaily, OWNER);
        let stores = &self.engine.live_stores;
        stores
            .existing_private(authority.request())
            .unwrap()
            .unwrap()
    }

    /// Run the job as the server does: the owner's run carries the mark, nobody else's does.
    fn run(&self, job: JobName, person: &str) -> JobRun {
        let mut authority = self.authority(job, person);
        if person == OWNER {
            authority = authority.with_agent_owner();
        }
        let options = serde_json::from_value(json!({"trigger":"harness"})).unwrap();
        self.engine
            .run_authorized_job(authority, options, &Cancel::never())
            .unwrap()
    }

    /// A card as the Node engine of the Harness writes it: `storedBy` is all it names.
    fn node_card(&self, number: u128) -> MemoryRow {
        let mut row = schema_defaults(vec![0.; 384]);
        row.id = id(number);
        row.text = format!("Fixture card {number}");
        row.stored_by = "alpha".into();
        row.created_at = (NOW - 30 * DAY).into();
        row.half_life_days = 30.into();
        row
    }

    fn rows(&self) -> BTreeMap<String, MemoryRow> {
        let rows = self.store().scan(&Default::default(), 1_000).unwrap();
        rows.into_iter().map(|row| (row.id.clone(), row)).collect()
    }
}

fn count(run: &JobRun, name: &str) -> Option<u64> {
    run.counts.get(name).and_then(|count| count.as_u64())
}

fn json_of(row: &MemoryRow) -> Value {
    serde_json::to_value(row).unwrap()
}

/// Every way a private card can be without a person, and every row beside it that is none of them.
fn table(home: &Home) -> (Vec<MemoryRow>, Vec<MemoryRow>) {
    let node = home.node_card(1);
    // As the plugin's automatic capture and as its tool write one.
    let mut captured = home.node_card(2);
    captured.workspace_key = home.workspace.clone();
    let mut saved = home.node_card(3);
    saved.agent_id = "alpha".into();
    saved.stored_by.clear();
    saved.workspace_id = home.workspace.clone();
    saved.workspace_key = home.workspace.clone();
    saved.scope.clear();
    let kept = |number: u128, change: &dyn Fn(&mut MemoryRow)| {
        let mut row = home.node_card(number);
        change(&mut row);
        row
    };
    let others = vec![
        kept(20, &|row| row.never_forget = 1.into()),
        kept(21, &|row| row.memory_class = "core".into()),
        kept(22, &|row| row.status = "superseded".into()),
        kept(23, &|row| {
            row.owner_user_id = harness_user_principal(MEMBER)
        }),
        kept(24, &|row| row.owner_user_id = "user:v1:somebody".into()),
        kept(25, &|row| row.agent_id = "beta".into()),
        kept(26, &|row| {
            row.workspace_key = "workspace-dir:v1:/elsewhere".into()
        }),
        kept(27, &|row| row.scope = "workspace".into()),
        kept(28, &|row| row.scope = "user".into()),
        kept(29, &|row| row.memory_kind = "reminder".into()),
        kept(30, &|row| {
            row.origin = "dream".into();
            row.memory_class = "dream".into();
        }),
        // Expired, and still kept: for good, somebody else's, and a dream nobody can place.
        kept(40, &|row| {
            row.never_forget = 1.into();
            row.expires_at = (NOW - 1).into();
        }),
        kept(41, &|row| {
            row.owner_user_id = harness_user_principal(MEMBER);
            row.expires_at = (NOW - 1).into();
        }),
        kept(42, &|row| {
            row.origin = "dream".into();
            row.memory_class = "dream".into();
            row.expires_at = (NOW - 1).into();
        }),
    ];
    (vec![node, captured, saved], others)
}

#[test]
fn the_owners_night_fades_them_and_deletes_the_expired() {
    let home = Home::new(json!({}));
    let (cards, others) = table(&home);
    let mut expired = home.node_card(10);
    expired.expires_at = (NOW - 1).into();
    let mut at_the_limit = home.node_card(11);
    at_the_limit.expires_at = NOW.into();
    let store = home.store();
    store.upsert(&cards).unwrap();
    store.upsert(&others).unwrap();
    store.upsert(&[expired.clone(), at_the_limit]).unwrap();
    let before = home.rows();

    let run = home.run(JobName::ConsolidateDaily, OWNER);
    assert_eq!(run.outcome, JobOutcome::Completed, "{run:?}");
    assert_eq!(count(&run, "ownerlessExpired"), Some(1));
    assert_eq!(count(&run, "ownerlessDecayed"), Some(4));
    assert_eq!(count(&run, "ownerlessAmbiguous"), None);
    // These two are about cards that name the person of the run.
    assert_eq!(count(&run, "expiredDeleted"), Some(0));

    let after = home.rows();
    assert!(!after.contains_key(&expired.id));
    assert_eq!(after.len(), before.len() - 1);
    for (id, row) in &after {
        let mut expected = json_of(&before[id]);
        if cards.iter().any(|card| &card.id == id) || id == &self::id(11) {
            // Thirty days with a half-life of thirty days. Nothing else in the row changes, least of all
            // whom it names.
            expected["memoryStrength"] = json!(0.5);
            expected["lastDynamicsAt"] = json!(NOW as f64);
        }
        assert_eq!(json_of(row), expected);
    }

    // The same night again changes nothing, the next one goes on from there.
    let again = home.run(JobName::ConsolidateDaily, OWNER);
    assert_eq!(count(&again, "ownerlessExpired"), Some(0));
    assert_eq!(count(&again, "ownerlessDecayed"), Some(0));
    home.host.set_now_ms(NOW + 30 * DAY);
    let later = home.run(JobName::ConsolidateDaily, OWNER);
    assert_eq!(count(&later, "ownerlessExpired"), Some(1));
    assert_eq!(count(&later, "ownerlessDecayed"), Some(3));
    let strength = home.rows()[&id(1)].memory_strength.as_f64().unwrap();
    assert!((strength - 0.25).abs() < 1e-9, "{strength}");

    // A card at the lowest strength keeps it and is not written again.
    home.host.set_now_ms(NOW + 3_000 * DAY);
    let faded = home.run(JobName::ConsolidateDaily, OWNER);
    assert_eq!(count(&faded, "ownerlessDecayed"), Some(3));
    home.host.set_now_ms(NOW + 3_001 * DAY);
    let faded = home.run(JobName::ConsolidateDaily, OWNER);
    assert_eq!(count(&faded, "ownerlessDecayed"), Some(0));
}

#[test]
fn nobody_elses_night_touches_them() {
    let home = Home::new(json!({"gc":{"enabled":true, "minMemoryStrength":0.9}}));
    let (cards, others) = table(&home);
    let mut expired = home.node_card(10);
    expired.expires_at = (NOW - 1).into();
    let mut weak = home.node_card(12);
    weak.memory_strength = serde_json::Number::from_f64(0.1).unwrap();
    let mut kept = [cards, vec![expired, weak]].concat();
    // His own expired card is gone, as before; the rest of the table is not his business.
    kept.extend(others.into_iter().filter(|row| row.id != id(41)));
    home.store().upsert(&kept).unwrap();
    let before: BTreeMap<_, _> = home
        .rows()
        .into_iter()
        .map(|(k, r)| (k, json_of(&r)))
        .collect();
    for job in [JobName::ConsolidateDaily, JobName::GcRun] {
        let run = home.run(job, MEMBER);
        assert_eq!(run.outcome, JobOutcome::Completed, "{run:?}");
        for name in ["ownerlessExpired", "ownerlessDecayed", "ownerlessAmbiguous"] {
            assert_eq!(count(&run, name), None, "{run:?}");
        }
        let after: BTreeMap<_, _> = home
            .rows()
            .into_iter()
            .map(|(k, r)| (k, json_of(&r)))
            .collect();
        assert_eq!(after, before, "{job:?}");
    }
}

/// Upkeep does not make them the owner's: what makes dreams, skills and knowledge still does not find
/// them, and who could read one before can read it after, nobody else.
#[test]
fn they_stay_without_a_person() {
    let home = Home::new(json!({}));
    let (cards, _) = table(&home);
    home.store().upsert(&cards).unwrap();
    let readable = || {
        [OWNER, MEMBER].map(|person| {
            let authority = home.authority(JobName::ConsolidateDaily, person);
            let rows = home.rows();
            let allowed = rows
                .values()
                .map(|row| acl::allowed(row, authority.request()).is_ok());
            allowed.collect::<Vec<_>>()
        })
    };
    let before = readable();
    let run = home.run(JobName::ConsolidateDaily, OWNER);
    assert_eq!(count(&run, "ownerlessDecayed"), Some(3));
    assert_eq!(readable(), before);
    let owner = home.authority(JobName::RemDream, OWNER).with_agent_owner();
    let store = home.store();
    let week = NOW - 40 * DAY..NOW + DAY;
    let filter = LanceScope::filter(&owner);
    assert!(store
        .rem_candidates(&filter, week, 0, 100)
        .unwrap()
        .is_empty());
    assert_eq!(store.count(&filter).unwrap(), 0);
    let rows = home.rows();
    assert!(rows
        .values()
        .all(|row| !LanceScope::owns_agent_row(row, owner.request())));
}

/// Two rows with one ID: nobody can say which of them a change means, so both stay as they are, and the
/// answer says how many there are.
#[test]
fn an_id_with_two_rows_is_left_alone() {
    let home = Home::new(json!({}));
    let mut expired = home.node_card(5);
    expired.expires_at = (NOW - 1).into();
    let store = home.store();
    store
        .upsert(&[home.node_card(4), expired, home.node_card(6)])
        .unwrap();
    let table = store.location().to_str().unwrap().to_owned();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        use futures::TryStreamExt;
        use lancedb::query::{ExecutableQuery, QueryBase};
        let connection = lancedb::connect(&table).execute().await.unwrap();
        let memories = connection.open_table("memories").execute().await.unwrap();
        let doubled = format!("id IN ('{}', '{}')", id(4), id(5));
        let rows = memories.query().only_if(doubled).execute().await.unwrap();
        let rows: Vec<_> = rows.try_collect().await.unwrap();
        let schema = memories.schema().await.unwrap();
        let rows = arrow_array::RecordBatchIterator::new(rows.into_iter().map(Ok), schema);
        memories.add(rows).execute().await.unwrap();
    });
    let run = home.run(JobName::ConsolidateDaily, OWNER);
    assert_eq!(run.outcome, JobOutcome::Completed, "{run:?}");
    assert_eq!(count(&run, "ownerlessAmbiguous"), Some(4));
    assert_eq!(count(&run, "ownerlessExpired"), Some(0));
    assert_eq!(count(&run, "ownerlessDecayed"), Some(1));
    let mut strengths: Vec<_> = store
        .scan(&Default::default(), 100)
        .unwrap()
        .into_iter()
        .map(|row| (row.id, row.memory_strength.as_f64().unwrap()))
        .collect();
    strengths.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let expected = [(4, 1.), (4, 1.), (5, 1.), (5, 1.), (6, 0.5)];
    assert_eq!(
        strengths,
        expected.map(|(number, strength)| (id(number), strength))
    );
}

/// Where the direct chat of a card tells whose it is, the run of that person looks after it, under the
/// consent of that person; the owner's run leaves it alone. What names no such chat stays the owner's.
#[test]
fn a_card_from_a_direct_chat_is_looked_after_for_its_person() {
    use crate::{
        context::{
            linked_persons::{Link, LinkedPersons, Proof},
            principal_key,
        },
        rpc::diagnostics::reported,
        store::origin_stamp::OriginStamp,
    };
    let home = Home::new(json!({"gc":{"enabled":true, "minMemoryStrength":0.9}}));
    let store = home.store();
    let base = home.scratch.path().join("db");
    for (number, session, origin) in [
        (1, "agent:alpha:telegram:default:direct:123456789", "dm"),
        // Another account, another user, a group, no chat, and one that contradicts itself.
        (2, "telegram:4711:direct:123456789", "dm"),
        (3, "agent:alpha:telegram:default:direct:987654321", "dm"),
        (4, "agent:alpha:telegram:group:-123456789", "group"),
        (5, "", "dm"),
        (6, "agent:alpha:telegram:default:direct:123456789", "group"),
    ] {
        let mut row = home.node_card(number);
        row.origin = origin.into();
        let stamp = OriginStamp {
            session_key: session.into(),
            ..OriginStamp::default()
        };
        store.upsert_stamped(&row, &stamp).unwrap();
    }
    let night = std::cell::Cell::new(NOW);
    let looked_after = |job: JobName, person: &str| {
        night.set(night.get() + DAY);
        home.host.set_now_ms(night.get());
        let before = home.rows();
        let run = home.run(job, person);
        assert_eq!(run.outcome, JobOutcome::Completed, "{run:?}");
        let changed = home.rows().into_iter().filter(|(id, row)| {
            row.last_dynamics_at != before[id].last_dynamics_at || row.status != before[id].status
        });
        let number = |id: String| uuid::Uuid::parse_str(&id).unwrap().as_u128();
        changed.map(|(id, _)| number(id)).collect::<Vec<_>>()
    };
    let daily = |person| looked_after(JobName::ConsolidateDaily, person);
    assert_eq!(daily(OWNER), [1, 2, 3, 4, 5, 6]);
    assert!(daily(MEMBER).is_empty());

    let mut links = LinkedPersons::default();
    let link = Link {
        person: harness_user_principal(MEMBER),
        proof: Proof::Stated,
        recorded_at: 1,
    };
    links.set(&principal_key("telegram", "default", "123456789"), link);
    links.write(&base).unwrap();
    assert_eq!(daily(OWNER), [2, 3, 4, 5, 6]);
    assert_eq!(daily(MEMBER), [1]);
    assert!(daily("somebody-else").is_empty());

    // With a file nobody can use it cannot be told whose they are, so nobody's consent covers them.
    let file = base.join("control/linked-persons.json");
    let good = fs::read(&file).unwrap();
    fs::write(&file, "{").unwrap();
    reported::take();
    assert!(daily(OWNER).is_empty());
    assert!(daily(MEMBER).is_empty());
    let said = reported::take();
    assert!(
        said.contains(&("memory", "linked-persons-unusable")),
        "{said:?}"
    );
    fs::write(&file, good).unwrap();

    let collected = |person| looked_after(JobName::GcRun, person);
    assert_eq!(collected(MEMBER), [1]);
    assert_eq!(collected(OWNER), [2, 3, 4, 5, 6]);
}

/// The collector counts the whole table as the Node engine did and takes the weakest first, whoever they
/// are or are not from. Each is in the archive before it leaves.
#[test]
fn the_owners_collector_archives_the_weakest_of_all() {
    let home = Home::new(json!({"gc":{"enabled":true, "maxMemoryCount":3}}));
    let strength = |mut row: MemoryRow, strength: f64| {
        row.memory_strength = serde_json::Number::from_f64(strength).unwrap();
        row
    };
    let own = |number| {
        let mut row = home.node_card(number);
        row.agent_id = "alpha".into();
        row.owner_user_id = harness_user_principal(OWNER);
        row.workspace_id = home.workspace.clone();
        row.workspace_key = home.workspace.clone();
        row
    };
    let (cards, others) = table(&home);
    let [node, captured, saved] = cards.try_into().ok().unwrap();
    let mut protected = strength(home.node_card(50), 0.01);
    protected.never_forget = 1.into();
    let store = home.store();
    store
        .upsert(&[
            strength(node, 0.1),
            strength(captured, 0.6),
            strength(saved, 0.2),
            strength(own(60), 0.3),
            strength(own(61), 0.9),
            strength(own(62), 0.8),
            protected,
        ])
        .unwrap();
    // Neither counted nor touched: other people's and other agents' rows, reminders, shared cards.
    let not_collected: Vec<_> = others
        .into_iter()
        .filter(|row| (23..=30).contains(&uuid::Uuid::parse_str(&row.id).unwrap().as_u128()))
        .map(|row| strength(row, 0.01))
        .collect();
    store.upsert(&not_collected).unwrap();

    let run = home.run(JobName::GcRun, OWNER);
    assert_eq!(run.outcome, JobOutcome::Completed, "{run:?}");
    assert_eq!(count(&run, "archived"), Some(3));
    let archived: Vec<_> = home
        .rows()
        .into_iter()
        .filter(|(_, row)| row.status == "archived")
        .map(|(id, _)| id)
        .collect();
    assert_eq!(archived, [id(1), id(3), id(60)]);
    let files = fs::read_dir(home.scratch.path().join("archive/alpha")).unwrap();
    let mut kept: Vec<_> = files
        .map(|file| {
            let row: Value =
                serde_json::from_slice(&fs::read(file.unwrap().path()).unwrap()).unwrap();
            (
                row["id"].as_str().unwrap().to_owned(),
                row["ownerUserId"].clone(),
            )
        })
        .collect();
    kept.sort_by(|a, b| a.0.cmp(&b.0));
    let owner = harness_user_principal(OWNER);
    let expected = [
        (id(1), json!("")),
        (id(3), json!("")),
        (id(60), json!(owner)),
    ];
    assert_eq!(kept, expected);
    let again = home.run(JobName::GcRun, OWNER);
    assert_eq!(count(&again, "archived"), None, "{again:?}");
}

/// A night over 50,000 cards, and what one commit for each card would take. Not a check of a limit:
///
/// `cargo test --release -p plur1bus-engine --features testkit --lib -- --ignored --nocapture ownerless_night`
#[test]
#[ignore = "a measurement"]
fn an_ownerless_night_over_a_large_table() {
    const CARDS: u128 = 50_000;
    let home = Home::new(json!({"gc":{"enabled":true, "minMemoryStrength":0.02}}));
    let store = home.store();
    let mut written = Instant::now();
    for start in (0..CARDS).step_by(5_000) {
        let rows: Vec<_> = (start..start + 5_000)
            .map(|number| {
                let mut row = home.node_card(number + 1);
                row.text =
                    format!("Fixture card {number} about the harbour and its {number} boats.");
                row.vector[(number % 384) as usize] = 1.;
                row.created_at = (NOW - (number as i64 % 300) * DAY - 1).into();
                if number % 100 == 0 {
                    row.expires_at = (NOW - 1).into();
                }
                row
            })
            .collect();
        store.upsert(&rows).unwrap();
    }
    println!("written in {:?}", written.elapsed());
    for lexical in [false, true] {
        if lexical {
            written = Instant::now();
            store.ensure_text_index().unwrap();
            println!("text index in {:?}", written.elapsed());
        }
        for night in 0..3 {
            let at = NOW + i64::from(night + 1 + 10 * i32::from(lexical)) * DAY;
            home.host.set_now_ms(at);
            let started = Instant::now();
            let run = home.run(JobName::ConsolidateDaily, OWNER);
            println!(
                "lexical={lexical} night {night}: {:?} {:?}",
                started.elapsed(),
                run.counts
            );
        }
        let started = Instant::now();
        let run = home.run(JobName::GcRun, OWNER);
        println!(
            "lexical={lexical} gc: {:?} {:?}",
            started.elapsed(),
            run.counts
        );
        // One card, one commit: what a night does for the cards of a person.
        let rows = store.scan(&Default::default(), 20).unwrap();
        let started = Instant::now();
        for row in &rows {
            store.write_daily_decay(row, 0.5, NOW + 100 * DAY).unwrap();
        }
        println!(
            "lexical={lexical} twenty single writes: {:?}",
            started.elapsed()
        );
    }
}
