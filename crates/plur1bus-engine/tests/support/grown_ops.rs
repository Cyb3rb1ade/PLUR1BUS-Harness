//! Shared by the merge and insert suites: the fixture table with number columns as an older
//! plugin's `addColumns` left them, and the durable receipts written for it.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// Replace two number columns of the table below `store` by required `Int64` ones at the end.
/// The handle that created the table keeps the old schema: reopen before using it.
pub fn grow(store: &Path) {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let table = lancedb::connect(store.to_str().unwrap())
            .execute()
            .await
            .unwrap()
            .open_table("memories")
            .execute()
            .await
            .unwrap();
        table
            .drop_columns(&["halfLifeDays", "versionNumber"])
            .await
            .unwrap();
        table
            .add_columns(
                lancedb::table::NewColumnTransform::SqlExpressions(vec![
                    ("halfLifeDays".into(), "30".into()),
                    ("versionNumber".into(), "1".into()),
                ]),
                None,
            )
            .await
            .unwrap();
    });
}

/// The one receipt below `root` whose file name starts with `prefix`.
pub fn receipt(root: &Path, prefix: &str) -> PathBuf {
    let mut dirs = vec![root.to_owned()];
    let mut found = Vec::new();
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else if path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(prefix)
            {
                found.push(path);
            }
        }
    }
    assert_eq!(found.len(), 1, "{prefix}");
    found.remove(0)
}

pub fn read(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn fingerprint(plan: &Value) -> String {
    format!(
        "sha256:{:x}",
        Sha256::digest(serde_json::to_vec(plan).unwrap())
    )
}

/// Put the unrounded half-life into the planned row, with a matching digest: what an engine
/// without the fitting step would have prepared.
pub fn unround(path: &Path, row: &str, days: f64) {
    let mut receipt = read(path);
    assert_eq!(receipt["fingerprint"], fingerprint(&receipt["plan"]));
    assert_eq!(receipt["stage"], 0);
    receipt["plan"][row]["halfLifeDays"] = json!(days);
    receipt["fingerprint"] = fingerprint(&receipt["plan"]).into();
    std::fs::write(path, serde_json::to_vec(&receipt).unwrap()).unwrap();
}
