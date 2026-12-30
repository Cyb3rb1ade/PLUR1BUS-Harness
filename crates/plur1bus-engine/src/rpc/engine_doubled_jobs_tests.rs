//! Ü109: maintenance leaves a card alone that more than one row has, says how many there are, and does
//! the rest of its work. One such card used to stop the daily consolidation every night.
use super::*;
use crate::store::{OpenMode, Store};

const TEXT: &str = "The synthetic backup runs every night at three.";

/// Cards of the fixture's owner: two that are free and one with a second, older row, all weak.
fn planted(f: &OriginJobs) -> (std::path::PathBuf, [String; 3]) {
    let table = memories_table(&f._temp.path().join("db")).unwrap();
    let store = Store::open(&table, OpenMode::ReadWrite, None).unwrap();
    let card = store
        .get(&uuid::Uuid::from_u128(1).to_string())
        .unwrap()
        .unwrap();
    let id = |number: u128| uuid::Uuid::from_u128(number).to_string();
    let rows = [2, 3, 4, 5].map(|number| {
        let mut row = card.clone();
        row.id = id(number);
        row.text = TEXT.into();
        row.memory_strength = serde_json::Number::from_f64(0.2).unwrap();
        row.created_at = (NOW - 20 * 86_400_000 + i64::try_from(number).unwrap()).into();
        row.type_ = "geburtstag".into();
        row
    });
    store.upsert(&rows).unwrap();
    drop(store);
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let connection = lancedb::connect(table.to_str().unwrap()).execute().await;
        let memories = connection.unwrap().open_table("memories").execute().await;
        let update = memories.unwrap().update();
        let update = update.only_if(format!("id = '{}'", id(5)));
        let update = update.column("id", format!("'{}'", id(4)));
        update.execute().await.unwrap();
    });
    (table, [2, 3, 4].map(id))
}
/// Every row under this ID, as it is stored.
fn rows_with(table: &Path, id: &str) -> Vec<String> {
    let store = Store::open(table, OpenMode::ReadOnly, None).unwrap();
    let mut rows: Vec<_> = tokio::runtime::Runtime::new().unwrap().block_on(async {
        use futures::TryStreamExt;
        use lancedb::query::{ExecutableQuery, QueryBase};
        let connection = lancedb::connect(table.to_str().unwrap()).execute().await;
        let memories = connection.unwrap().open_table("memories").execute().await;
        let found = memories.unwrap().query().only_if(format!("id = '{id}'"));
        let found = found.execute().await.unwrap();
        let found = found.try_collect::<Vec<_>>().await.unwrap();
        found
            .iter()
            .flat_map(|batch| (0..batch.num_rows()).map(|row| format!("{:?}", batch.slice(row, 1))))
            .collect()
    });
    drop(store);
    rows.sort();
    rows
}
/// The fixture's engine anew, so that it finds the table as it was taken over.
fn reopened(f: &OriginJobs, more: &Value) -> ProcessEngine {
    let mut config = serde_json::to_value(f.host.config()).unwrap();
    for (name, value) in more.as_object().unwrap() {
        config[name] = value.clone();
    }
    f.host.set_config(serde_json::from_value(config).unwrap());
    let completion: Arc<crate::jobs::llm::CompleteFor> =
        Arc::new(|_, _, _| Err(HostError::Unavailable));
    let engine =
        ProcessEngine::with_job_completion(f.host.clone(), Some(Seam::FlatEmbedder), &completion)
            .unwrap();
    engine.open(&alpha()).unwrap();
    engine
}
fn run(f: &OriginJobs, engine: &ProcessEngine, job: JobName) -> Value {
    let grant = job_grant(&f.host, &job, &f.principal);
    let run = engine.run_authorized_job(grant, options("harness"), &Cancel::never());
    serde_json::to_value(run.unwrap()).unwrap()
}

#[test]
fn maintenance_skips_a_card_with_two_rows_and_names_it() {
    let completed = serde_json::to_value(JobOutcome::Completed).unwrap();
    for (job, config, count, done) in [
        (JobName::ConsolidateDaily, json!({}), "dynamicsDecayed", 3),
        (
            JobName::GcRun,
            json!({"gc":{"minMemoryStrength":0.5}}),
            "archived",
            2,
        ),
        (JobName::AutoAcceptStale, json!({}), "expired", 2),
    ] {
        let f = origin_jobs(false);
        let (table, [free, other, doubled]) = planted(&f);
        let engine = reopened(&f, &config);
        let before = rows_with(&table, &doubled);
        assert_eq!(before.len(), 2);
        let singles = [&free, &other].map(|id| rows_with(&table, id));
        let done_by = run(&f, &engine, job);
        assert_eq!(done_by["outcome"], completed, "{job:?}: {done_by}");
        assert_eq!(done_by["counts"][count], done, "{job:?}: {done_by}");
        assert_eq!(done_by["counts"]["duplicateIds"], 1, "{job:?}: {done_by}");
        assert_eq!(rows_with(&table, &doubled), before, "{job:?}");
        for (id, before) in [&free, &other].into_iter().zip(singles) {
            assert_ne!(rows_with(&table, id), before, "{job:?}");
        }
    }
    // Where no ID is doubled, nothing is said about it.
    let f = origin_jobs(false);
    let quiet = run(&f, &f.engine, JobName::ConsolidateDaily);
    assert!(quiet["counts"].get("duplicateIds").is_none(), "{quiet}");
}
