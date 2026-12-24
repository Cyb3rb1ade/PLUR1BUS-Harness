//! Capture into an agent table whose `halfLifeDays` an older plugin version appended as `Int64`.
use super::*;

/// Replace the column the way `addColumns` with the literal `30` left it.
fn grow(root: &Path) {
    let path = root.join("db/current/agent");
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let table = lancedb::connect(path.to_str().unwrap())
            .execute()
            .await
            .unwrap()
            .open_table("memories")
            .execute()
            .await
            .unwrap();
        table.drop_columns(&["halfLifeDays"]).await.unwrap();
        table
            .add_columns(
                lancedb::table::NewColumnTransform::SqlExpressions(vec![(
                    "halfLifeDays".into(),
                    "30".into(),
                )]),
                None,
            )
            .await
            .unwrap();
    });
}

/// A configured half-life of zero or less passes the capture formula unrounded: the only way
/// a capture computes a fraction. The planned rows must carry what the table will hold, or
/// the engine takes its own rows for changed ones.
#[test]
fn a_capture_on_a_grown_table_settles_with_the_rounded_half_life() {
    let scratch = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let root = scratch.path();
    let engine = ProcessEngine::new(host(root), Some(Seam::FlatEmbedder)).unwrap();
    assert_eq!(capture(&engine, turn("agent", "run-1"))["stored"], 2);
    drop(engine);
    grow(root);

    let days = json!({"transient":-0.5,"longContext":-0.5,"project":-0.5,"episodic":-0.5});
    let host = host(root);
    let mut config = serde_json::to_value(host.config()).unwrap();
    config["recall"] = json!({"halfLifeDaysMap":days});
    host.set_config(serde_json::from_value(config).unwrap());
    let engine = ProcessEngine::new(host, Some(Seam::FlatEmbedder)).unwrap();
    assert_eq!(
        capture(&engine, turn("agent", "run-2")),
        json!({"stored":2,"skipped":0})
    );
    let stored = rows(root, "agent");
    assert_eq!(stored.len(), 4);
    let whole = stored
        .iter()
        .filter(|row| row.half_life_days.as_f64() == Some(1.))
        .count();
    assert_eq!(whole, 2);
    assert_eq!(
        capture(&engine, turn("agent", "run-2")),
        json!({"reason":"duplicate-turn","skipped":1,"stored":0})
    );
    assert_eq!(rows(root, "agent").len(), 4);
}
