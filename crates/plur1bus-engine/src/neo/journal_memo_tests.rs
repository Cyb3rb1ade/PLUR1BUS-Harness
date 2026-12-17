//! RY-B4: the memo parses only what follows a verified prefix and falls back to a full
//! parse for every other file state a crash or another writer can leave.
#![allow(clippy::unwrap_used, reason = "test assertions")]
use super::super::journal_io::{self, PARSED};
use crate::{contract::Cancel, store::directory::TrustedDirectory};
use std::fs::{self, OpenOptions};
use std::io::Write;

const NAME: &str = "memo-source.jsonl";

fn dir() -> (tempfile::TempDir, TrustedDirectory) {
    let root = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = TrustedDirectory::open(root.path()).unwrap();
    (root, dir)
}
fn line(id: usize) -> String {
    format!("{{\"id\":\"row-{id}\",\"text\":\"value {id}\"}}\n")
}
fn append(root: &tempfile::TempDir, text: &str) {
    let mut file = OpenOptions::new()
        .append(true)
        .create(true)
        .open(root.path().join(NAME))
        .unwrap();
    file.write_all(text.as_bytes()).unwrap();
}
/// Rows through the memo, the bytes parsed for them, and a check against a full parse.
fn read(dir: &TrustedDirectory) -> (usize, usize) {
    let before = PARSED.with(std::cell::Cell::get);
    let rows = journal_io::shared_rows(dir, NAME, &Cancel::never()).unwrap();
    let parsed = PARSED.with(std::cell::Cell::get) - before;
    let bytes = journal_io::bytes(dir, NAME, &Cancel::never())
        .unwrap()
        .unwrap();
    assert_eq!(
        *rows,
        journal_io::parse_lines(&bytes, &Cancel::never()).unwrap()
    );
    (rows.len(), parsed)
}

#[test]
fn appended_lines_are_parsed_alone() {
    let (root, dir) = dir();
    let first: String = (0..50).map(line).collect();
    append(&root, &first);
    assert_eq!(read(&dir), (50, first.len()));
    append(&root, &line(50));
    assert_eq!(read(&dir), (51, line(50).len()));
    // Unchanged bytes parse nothing.
    assert_eq!(read(&dir), (51, 0));
}

#[test]
fn a_torn_last_line_never_becomes_part_of_the_verified_prefix() {
    let (root, dir) = dir();
    let first: String = (0..3).map(line).collect();
    let torn = line(3);
    let (head, rest) = torn.split_at(9);
    append(&root, &format!("{first}{head}"));
    // The partial line is not a row and is not parsed.
    assert_eq!(read(&dir), (3, first.len()));
    // The interrupted writer's line completes; only it and the next line are parsed.
    append(&root, &format!("{rest}{}", line(4)));
    assert_eq!(read(&dir), (5, torn.len() + line(4).len()));
    // A torn tail that is truncated and rewritten differently is equally safe.
    append(&root, "{\"id\":\"half");
    assert_eq!(read(&dir), (5, 0));
    let bytes = fs::read(root.path().join(NAME)).unwrap();
    let end = bytes.iter().rposition(|b| *b == b'\n').unwrap() + 1;
    fs::write(
        root.path().join(NAME),
        [&bytes[..end], line(5).as_bytes()].concat(),
    )
    .unwrap();
    assert_eq!(read(&dir), (6, line(5).len()));
}

#[test]
fn an_offset_past_the_end_of_the_file_parses_it_in_full() {
    let (root, dir) = dir();
    append(&root, &(0..5).map(line).collect::<String>());
    assert_eq!(read(&dir).0, 5);
    // A truncation (a cap, a repair) leaves the remembered offset behind the end.
    let shorter: String = (0..2).map(line).collect();
    fs::write(root.path().join(NAME), &shorter).unwrap();
    assert_eq!(read(&dir), (2, shorter.len()));
    // Growing again past the old length with other bytes is not mistaken for an append.
    let other: String = (10..20).map(line).collect();
    fs::write(root.path().join(NAME), &other).unwrap();
    assert_eq!(read(&dir), (10, other.len()));
}

#[test]
fn a_rewritten_prefix_of_the_same_length_parses_in_full() {
    let (root, dir) = dir();
    let original: String = (0..4).map(line).collect();
    append(&root, &original);
    assert_eq!(read(&dir).0, 4);
    // Same length, one changed byte in the first row, then an appended row.
    let changed = original.replacen("value 0", "value 9", 1);
    assert_eq!(changed.len(), original.len());
    fs::write(root.path().join(NAME), format!("{changed}{}", line(4))).unwrap();
    assert_eq!(read(&dir), (5, changed.len() + line(4).len()));
}

#[test]
fn a_replaced_file_is_read_through_the_identity_checked_path() {
    let (root, dir) = dir();
    let original: String = (0..4).map(line).collect();
    append(&root, &original);
    assert_eq!(read(&dir).0, 4);
    // A new inode under the same name with different rows: a full parse.
    let staged = root.path().join("staged.jsonl");
    let other: String = (20..26).map(line).collect();
    fs::write(&staged, &other).unwrap();
    fs::rename(&staged, root.path().join(NAME)).unwrap();
    assert_eq!(read(&dir), (6, other.len()));
    // A new inode whose bytes extend the remembered ones: parsing is a function of the
    // bytes, so only the new line is parsed, and the result equals a full parse.
    fs::write(&staged, format!("{other}{}", line(26))).unwrap();
    fs::rename(&staged, root.path().join(NAME)).unwrap();
    assert_eq!(read(&dir), (7, line(26).len()));
}

#[test]
fn a_malformed_appended_line_fails_like_a_full_parse_and_is_not_remembered() {
    let (root, dir) = dir();
    append(&root, &(0..3).map(line).collect::<String>());
    assert_eq!(read(&dir).0, 3);
    append(&root, "not json\n");
    assert!(journal_io::shared_rows(&dir, NAME, &Cancel::never()).is_err());
    assert!(
        journal_io::parse_lines(&fs::read(root.path().join(NAME)).unwrap(), &Cancel::never())
            .is_err()
    );
}

#[test]
fn a_missing_file_has_no_rows() {
    let (_root, dir) = dir();
    assert!(journal_io::shared_rows(&dir, NAME, &Cancel::never())
        .unwrap()
        .is_empty());
}

fn since(dir: &TrustedDirectory, mark: Option<&super::Mark>) -> (Option<usize>, super::Mark) {
    let bytes = journal_io::bytes(dir, NAME, &Cancel::never())
        .unwrap()
        .unwrap_or_default();
    let (_, start, mark) =
        super::since(&dir.path().join(NAME), &bytes, mark, &Cancel::never()).unwrap();
    (start, mark)
}

/// Review W3 (P5): a mark past the end of a shortened file gives no start.
#[test]
fn a_mark_past_the_end_of_a_shortened_file_gives_no_start() {
    let (root, dir) = dir();
    append(&root, &(0..6).map(line).collect::<String>());
    let (_, mark) = since(&dir, None);
    append(&root, &line(6));
    assert_eq!(since(&dir, Some(&mark)).0, Some(6));
    fs::write(root.path().join(NAME), (0..2).map(line).collect::<String>()).unwrap();
    assert_eq!(since(&dir, Some(&mark)).0, None);
    // Growing back past the old length with other rows is no continuation either.
    append(&root, &(20..30).map(line).collect::<String>());
    assert_eq!(since(&dir, Some(&mark)).0, None);
}

/// Review W1: a file over the held limit gets no mark (no copy of its bytes is held) and
/// adds nothing to the held estimate.
#[test]
fn a_file_just_over_the_held_limit_takes_the_full_path() {
    let (root, dir) = dir();
    let big = format!("{{\"id\":\"big\",\"text\":\"{}\"}}\n", "x".repeat(1 << 20));
    let lines = super::HELD_BYTES / big.len() + 1;
    let text: String = (0..lines)
        .map(|i| big.replacen("\"big\"", &format!("\"big-{i}\""), 1))
        .collect();
    assert!(text.len() > super::HELD_BYTES && text.len() < super::HELD_BYTES + 2 * big.len());
    append(&root, &text);
    let (start, mark) = since(&dir, None);
    assert_eq!(start, None);
    assert_eq!(since(&dir, Some(&mark)).0, None);
    let held = super::held();
    assert!(held < super::super::memo_lru::JOURNAL_HELD);
    assert!(
        journal_io::shared_rows(&dir, NAME, &Cancel::never())
            .unwrap()
            .len()
            == lines
    );
}

/// Review P17: the appended rows count toward the same MAX_ROWS bound as a full parse.
#[test]
fn appended_rows_count_toward_the_row_bound() {
    let (root, dir) = dir();
    let rows: String = (0..journal_io::MAX_ROWS)
        .map(|i| format!("{{\"id\":\"{i}\"}}\n"))
        .collect();
    append(&root, &rows);
    assert_eq!(
        journal_io::shared_rows(&dir, NAME, &Cancel::never())
            .unwrap()
            .len(),
        journal_io::MAX_ROWS
    );
    append(&root, "{\"id\":\"one-too-many\"}\n");
    assert!(journal_io::shared_rows(&dir, NAME, &Cancel::never()).is_err());
}

/// Review H6: `latest_of` keeps the row `latest` keeps, with equal times, invalid (NaN)
/// times and missing times.
#[test]
fn latest_of_agrees_with_latest() {
    use crate::text::{js::JsString, json::parse_json};
    let rows: Vec<_> = [
        r#"{"id":"a","updatedAt":"2026-01-01T00:00:00Z","n":1}"#,
        r#"{"id":"a","updatedAt":"2026-01-01T00:00:00Z","n":2}"#,
        r#"{"id":"b","updatedAt":"not a date","n":1}"#,
        r#"{"id":"b","updatedAt":"2026-01-01T00:00:00Z","n":2}"#,
        r#"{"id":"b","updatedAt":"not a date","n":3}"#,
        r#"{"id":"c","n":1}"#,
        r#"{"id":"c","n":2}"#,
        r#"{"id":"d","createdAt":"2026-02-01T00:00:00Z","n":1}"#,
        r#"{"id":"d","createdAt":"2026-01-01T00:00:00Z","n":2}"#,
    ]
    .iter()
    .map(|row| parse_json(row).unwrap())
    .collect();
    let latest = journal_io::latest(rows.clone()).unwrap();
    for id in ["a", "b", "c", "d", "e"] {
        let key = JsString::from(id);
        let expected = latest
            .iter()
            .find(|row| journal_io::id(row).unwrap() == key);
        assert_eq!(
            journal_io::latest_of(&rows, &key).unwrap(),
            expected,
            "{id}"
        );
    }
}
