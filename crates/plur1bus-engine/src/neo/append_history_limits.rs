//! How long and how much evidence of rows that left the journals is kept.
//!
//! It keeps a turn that is delivered again from being recorded twice. The replay journal of the
//! captures goes back seven days, so evidence may go when it is older than [`YOUNG_MS`]. It goes only
//! where a list or the file is over its bound, the oldest first. Where the young ones alone are too many,
//! the oldest of them go as well: a message that is told twice is better than a Neo that stands still.
use crate::{
    neo::{derived_fields::field, journal_io},
    text::json::{write_json, TolerantJsonValue as Json},
};

/// Entries of one list, and bytes of the file.
const ENTRIES: usize = 20_000;
const BYTES: usize = 32 * 1024 * 1024;
/// The same where only young evidence is left. Beyond [`journal_io::MAX_ROWS`] or
/// [`journal_io::MAX_BYTES`] the file could not be read any more.
const MOST_ENTRIES: usize = journal_io::MAX_ROWS / 10 * 9;
const MOST_BYTES: usize = journal_io::MAX_BYTES / 4 * 3;
/// Thirty days.
const YOUNG_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// What [`shorten`] did.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Shortened {
    pub any: bool,
    /// Evidence went that is younger than its age bound.
    pub young: bool,
}

/// When the row was said. Without a time it is from before evidence had one, and old.
fn said(row: &Json) -> i64 {
    let time = match field(row, "createdAt") {
        Ok(Json::String(time)) => chrono::DateTime::parse_from_rfc3339(&time.to_utf8_lossy())
            .map(|time| time.timestamp_millis())
            .ok(),
        _ => None,
    };
    time.unwrap_or(i64::MIN)
}

struct Kept {
    list: usize,
    at: usize,
    said: i64,
    bytes: usize,
}

/// Bring the lists to their bounds, and empty the one of the queue.
pub(super) fn shorten(lists: &mut [Vec<Json>], now_ms: i64) -> Shortened {
    let mut done = Shortened::default();
    if let Some(queue) = lists
        .get_mut(super::QUEUE)
        .filter(|queue| !queue.is_empty())
    {
        queue.clear();
        done.any = true;
    }
    let mut all = Vec::new();
    for (list, rows) in lists.iter().enumerate() {
        for (at, row) in rows.iter().enumerate() {
            all.push(Kept {
                list,
                at,
                said: said(row),
                bytes: write_json(row).len() + 1,
            });
        }
    }
    let mut counts: Vec<_> = lists.iter().map(Vec::len).collect();
    let mut bytes: usize = all.iter().map(|one| one.bytes).sum();
    if counts.iter().all(|count| *count <= ENTRIES) && bytes <= BYTES {
        return done;
    }
    all.sort_by_key(|one| (one.said, one.list, one.at));
    let mut goes: Vec<_> = lists.iter().map(|rows| vec![false; rows.len()]).collect();
    // The old ones first, then what has to go in any case.
    for (young, entries, most) in [(false, ENTRIES, BYTES), (true, MOST_ENTRIES, MOST_BYTES)] {
        for one in &all {
            let is_young = one.said > now_ms.saturating_sub(YOUNG_MS);
            if (is_young && !young)
                || goes[one.list][one.at]
                || (counts[one.list] <= entries && bytes <= most)
            {
                continue;
            }
            goes[one.list][one.at] = true;
            counts[one.list] -= 1;
            bytes -= one.bytes;
            done.any = true;
            done.young |= is_young;
        }
    }
    for (rows, goes) in lists.iter_mut().zip(&goes) {
        let mut at = 0;
        rows.retain(|_| {
            at += 1;
            !goes[at - 1]
        });
    }
    done
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "test assertions")]
    use super::*;
    use crate::text::json::parse_json;

    const NOW: i64 = 1_800_000_000_000;
    const DAY: i64 = 24 * 60 * 60 * 1000;

    /// Evidence that was said this many days ago, with this many bytes beside its ID and time.
    fn row(id: usize, days: i64, filler: usize) -> Json {
        let time =
            chrono::DateTime::from_timestamp_millis(NOW - days * DAY + i64::try_from(id).unwrap())
                .unwrap();
        let row = serde_json::json!({"id":format!("turn_{id}"),"createdAt":time.to_rfc3339(),
            "captureContext":"x".repeat(filler)});
        parse_json(&row.to_string()).unwrap()
    }
    fn ids(rows: &[Json]) -> Vec<String> {
        rows.iter()
            .map(|row| journal_io::id(row).unwrap().to_utf8_lossy())
            .collect()
    }
    fn five(first: Vec<Json>) -> Vec<Vec<Json>> {
        vec![first, vec![], vec![], vec![], vec![]]
    }

    #[test]
    fn nothing_goes_within_the_bounds_however_old() {
        let mut lists = five((0..ENTRIES).map(|id| row(id, 400, 0)).collect());
        assert_eq!(shorten(&mut lists, NOW), Shortened::default());
        assert_eq!(lists[0].len(), ENTRIES);
    }

    #[test]
    fn the_oldest_go_and_none_that_is_young() {
        // Eight more than fit: three old ones, one of them without a time, and the rest young.
        let mut rows: Vec<_> = (0..ENTRIES + 5).map(|id| row(id, 29, 0)).collect();
        rows.insert(7, row(90_001, 31, 0));
        rows.insert(3, row(90_000, 32, 0));
        rows.push(parse_json(r#"{"id":"timeless"}"#).unwrap());
        let mut lists = five(rows);
        let done = shorten(&mut lists, NOW);
        assert_eq!(
            done,
            Shortened {
                any: true,
                young: false
            }
        );
        let left = ids(&lists[0]);
        // The young ones all stay, in their order, although they are more than the bound.
        let young: Vec<_> = (0..ENTRIES + 5).map(|id| format!("turn_{id}")).collect();
        assert_eq!(left, young);
    }

    #[test]
    fn a_list_goes_down_to_its_bound_and_not_further() {
        let mut lists = five((0..ENTRIES + 10).map(|id| row(id, 40, 0)).collect());
        lists[1] = vec![row(1, 400, 0)];
        assert!(shorten(&mut lists, NOW).any);
        let left = ids(&lists[0]);
        assert_eq!((left.len(), left[0].as_str()), (ENTRIES, "turn_10"));
        // The other list is within its own.
        assert_eq!(lists[1].len(), 1);
    }

    #[test]
    fn the_bytes_of_all_lists_have_a_bound_together() {
        let filler = 8 * 1024;
        let fits = BYTES / (filler + 200);
        let mut lists = five((0..fits).map(|id| row(id, 60, filler)).collect());
        lists[1] = (0..fits).map(|id| row(id, 50, filler)).collect();
        let done = shorten(&mut lists, NOW);
        assert_eq!(
            done,
            Shortened {
                any: true,
                young: false
            }
        );
        // The older list pays, the newer one is whole.
        assert!(lists[0].len() < fits / 5, "{}", lists[0].len());
        assert_eq!(lists[1].len(), fits);
    }

    #[test]
    fn only_young_evidence_goes_before_the_file_is_full() {
        let mut lists = five((0..journal_io::MAX_ROWS).map(|id| row(id, 1, 0)).collect());
        let done = shorten(&mut lists, NOW);
        assert_eq!(
            done,
            Shortened {
                any: true,
                young: true
            }
        );
        let left = ids(&lists[0]);
        assert_eq!(left.len(), MOST_ENTRIES);
        let first = format!("turn_{}", journal_io::MAX_ROWS - MOST_ENTRIES);
        assert_eq!(left[0], first);
    }

    #[test]
    fn the_queue_keeps_no_evidence() {
        let mut lists = five(vec![row(1, 1, 0)]);
        lists[super::super::QUEUE] = vec![row(2, 1, 0)];
        assert_eq!(
            shorten(&mut lists, NOW),
            Shortened {
                any: true,
                young: false
            }
        );
        assert_eq!(lists[super::super::QUEUE].len(), 0);
        assert_eq!(lists[0].len(), 1);
    }
}
