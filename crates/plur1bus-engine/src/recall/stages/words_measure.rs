//! Messung fuer Ü114, wird nicht eingecheckt.
#![allow(clippy::unwrap_used, clippy::print_stdout, clippy::cast_lossless)]
use super::*;
use std::time::{Duration, Instant};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 11) as f64 / (1_u64 << 53) as f64
    }
    fn below(&mut self, n: usize) -> usize {
        ((self.next() * n as f64) as usize).min(n - 1)
    }
}

fn median(times: &mut [Duration]) -> (f64, f64) {
    times.sort();
    let ms = |at: usize| times[at].as_secs_f64() * 1000.0;
    (ms(times.len() / 2), ms(times.len() - 1))
}

#[test]
#[ignore = "Messung"]
fn measure() {
    let count: usize = std::env::var("ZEILEN").map_or(10_000, |n| n.parse().unwrap());
    let width = 1024;
    let mut rng = Rng(5);
    let syllables = [
        "ba", "ber", "da", "dorf", "ei", "fel", "ge", "haus", "in", "keit", "la", "ler", "mo", "müh",
        "na", "ord", "pa", "rei", "sche", "stra", "ße", "ta", "ung", "über", "ver", "wein", "zu", "zeit",
    ];
    let words = (0..8_000)
        .map(|_| {
            (0..2 + rng.below(3))
                .map(|_| syllables[rng.below(syllables.len())])
                .collect::<String>()
        })
        .collect::<Vec<_>>();
    // Haeufige Woerter haeufig: der Rang faellt wie bei Zipf.
    let pick = |rng: &mut Rng| (((words.len() + 1) as f64).powf(rng.next()) - 1.0) as usize;
    let identity = serde_json::from_value(serde_json::json!({
        "provider":"fixture", "model":"fixture-space", "revision":"1",
        "dimension":width, "normalization":"l2", "prefixScheme":"[]", "instruction":"",
        "dtype":"float32", "tokenCap":null, "pooling":"mean", "artifacts":[]
    }))
    .unwrap();
    let scratch = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let store = Store::create(&scratch.path().join("agent"), &identity, width).unwrap();
    let mut bytes = 0;
    for part in 0..count.div_ceil(500) {
        let rows = (part * 500..count.min((part + 1) * 500))
            .map(|n| {
                let mut row = crate::capture::row_defaults::schema_defaults(vec![0.03; width]);
                row.id = format!("00000000-0000-4000-8000-{n:012}");
                row.text = (0..30 + rng.below(50))
                    .map(|_| words[pick(&mut rng)].as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                row.summary = row.text.clone();
                row.created_at = (n as i64).into();
                bytes += row.text.len() * 2;
                row
            })
            .collect::<Vec<_>>();
        store.upsert(&rows).unwrap();
    }
    println!("{count} Karten, {} Zeichen Text je Karte", bytes / count / 2);
    let filter = RowFilter {
        status: Some("active".into()),
        ..RowFilter::default()
    };
    let (mut all, mut scan) = (Vec::new(), Vec::new());
    let mut found = 0;
    for _ in 0..24 {
        let question = (0..8)
            .map(|_| words[40 + rng.below(4_000)].as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let at = Instant::now();
        let wanted = words_of(&question);
        let ranked = ranking(&store, &filter, &wanted, &Cancel::never()).unwrap();
        scan.push(at.elapsed());
        let ids = ranked.iter().take(40).map(|(id, _)| id.as_str());
        let rows = store.get_many(&ids.collect::<Vec<_>>()).unwrap();
        all.push(at.elapsed());
        found += rows.len();
    }
    let mut none = Vec::new();
    for _ in 0..8 {
        let at = Instant::now();
        store.each_text(&filter, |_, _, _| true).unwrap();
        none.push(at.elapsed());
    }
    println!("Nur lesen {:?} ms", median(&mut none));
    println!("Suche {:?} ms, mit 40 Karten {:?} ms (Median, laengste); gefunden {found}", median(&mut scan), median(&mut all));
}
