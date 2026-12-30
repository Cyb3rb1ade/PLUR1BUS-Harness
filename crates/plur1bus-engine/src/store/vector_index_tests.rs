//! A table with a compressed vector index gives every search the distances of the stored vectors (Ü111).
#![allow(clippy::unwrap_used, reason = "physical store assertions")]

use super::{backend_error, OpenMode, RowFilter, Store};
use crate::{
    capture::{
        dedupe::{distance_to_score, score_is_duplicate, too_far},
        row_defaults::schema_defaults,
    },
    contract::{MemoryRow, VectorSpaceIdentity},
};
use lancedb::{
    index::{
        vector::{IvfHnswPqIndexBuilder, IvfPqIndexBuilder},
        Index,
    },
    DistanceType,
};
use serde_json::json;
use std::collections::BTreeSet;

const ROWS: usize = 300;
const WIDTH: usize = 32;
const DUPLICATE: f64 = 0.95;

/// Values that look random and are the same in every run.
struct Values(u64);

impl Values {
    fn next(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.0 >> 40) as f32 / (1_u32 << 23) as f32 - 1.0
    }

    fn unit(&mut self) -> Vec<f32> {
        unit((0..WIDTH).map(|_| self.next()).collect())
    }
}

fn unit(values: Vec<f32>) -> Vec<f32> {
    let length = values.iter().map(|value| value * value).sum::<f32>().sqrt();
    values.iter().map(|value| value / length).collect()
}

fn distance(left: &[f32], right: &[f32]) -> f64 {
    let squares = left
        .iter()
        .zip(right)
        .map(|(l, r)| f64::from(l - r).powi(2));
    squares.sum()
}

fn row(number: usize, vector: Vec<f32>) -> MemoryRow {
    let mut row = schema_defaults(vector);
    row.id = format!("00000000-0000-4000-8000-{number:012}");
    row.text = format!("Fixture card {number}.");
    row.agent_id = "agent".into();
    row.stored_by = "agent".into();
    row.owner_user_id = "owner".into();
    row.workspace_key = "workspace".into();
    row
}

/// A table as the plugin hands it over: the index covers every row.
fn table(directory: &std::path::Path, rows: &[MemoryRow], index: Index) -> Store {
    let identity: VectorSpaceIdentity = serde_json::from_value(json!({
        "provider":"fixture", "model":"fixture-space", "revision":"1",
        "dimension":WIDTH, "normalization":"l2", "prefixScheme":"[]", "instruction":"",
        "dtype":"float32", "tokenCap":null, "pooling":"mean", "artifacts":[]
    }))
    .unwrap();
    let store = Store::create(directory, &identity, WIDTH).unwrap();
    store.upsert(rows).unwrap();
    let table = store.table.clone();
    let build = async move {
        let built = table.create_index(&["vector"], index).execute().await;
        built.map_err(backend_error)
    };
    store.executor.run(build).unwrap();
    drop(store);
    Store::open(directory, OpenMode::ReadWrite, None).unwrap()
}

#[test]
fn a_compressed_index_changes_no_distance_and_hides_no_card() {
    let mut values = Values(11);
    let rows = (0..ROWS)
        .map(|number| row(number, values.unit()))
        .collect::<Vec<_>>();
    // Coarse on purpose: so few cards would otherwise be kept almost exactly.
    let pq = || {
        let index = IvfPqIndexBuilder::default().num_partitions(1);
        index.num_sub_vectors(4).num_bits(4)
    };
    let hnsw = IvfHnswPqIndexBuilder::default().num_partitions(1);
    let hnsw = hnsw.num_sub_vectors(4).num_bits(4).num_edges(16);
    for (name, index) in [
        ("hnsw", Index::IvfHnswPq(hnsw.ef_construction(100))),
        ("pq", Index::IvfPq(pq())),
        // Distances of this one are on another scale altogether.
        (
            "cosine",
            Index::IvfPq(pq().distance_type(DistanceType::Cosine)),
        ),
    ] {
        let scratch = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let store = table(&scratch.path().join("agent"), &rows, index);
        for said in [3, 140, 299] {
            // The text of a card once more, in slightly other words.
            let near = unit(
                rows[said]
                    .vector
                    .iter()
                    .map(|value| value + 0.02 * values.next())
                    .collect(),
            );
            let mut exact = rows
                .iter()
                .map(|row| (row.id.clone(), distance(&row.vector, &near)))
                .collect::<Vec<_>>();
            exact.sort_by(|left, right| left.1.total_cmp(&right.1));
            exact.truncate(12);
            assert_eq!(exact[0].0, rows[said].id);
            let same = |found: Vec<(String, f64)>, search: &str| {
                let ids = |rows: &[(String, f64)]| {
                    rows.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>()
                };
                assert_eq!(ids(&found), ids(&exact), "{name}: {search}");
                for ((_, found), (_, exact)) in found.iter().zip(&exact) {
                    assert!((found - exact).abs() < 1e-5, "{name}: {search}");
                }
            };
            let cards = store.search(&near, 12, &RowFilter::default()).unwrap();
            let cards = cards.into_iter();
            same(
                cards
                    .map(|card| (card.row.id, f64::from(card.distance)))
                    .collect(),
                "recall",
            );
            let cards = store
                .search_private_normal_candidates(&near, 12, "agent", "owner", "workspace")
                .unwrap();
            let cards = cards.into_iter();
            same(
                cards
                    .map(|card| (card.id, f64::from(card.distance)))
                    .collect(),
                "duplicates",
            );
            let cards = store.memory_records(Some(&near), None, 12, 0).unwrap();
            let cards = cards.into_iter().map(|(card, score)| {
                // The score is all that comes back: 1 / (1 + distance).
                (card.row.id, 1.0 / score.unwrap() - 1.0)
            });
            same(cards.collect(), "list");
            // Whether the text is stored already. The index would apply the limit to its own distances.
            let cards = store.chats_within(&near, too_far(DUPLICATE), 640).unwrap();
            let duplicates = cards
                .iter()
                .filter(|card| {
                    let score = distance_to_score(card["_distance"].as_f64());
                    score_is_duplicate(score, DUPLICATE)
                })
                .map(|card| card["id"].as_str().unwrap().to_owned())
                .collect::<BTreeSet<_>>();
            assert_eq!(
                duplicates,
                BTreeSet::from([rows[said].id.clone()]),
                "{name}: stored already"
            );
        }
    }
}
