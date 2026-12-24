//! A second process that tries to write a SQLite file, for the tests of POSIX record locks.
//!
//! Such a lock belongs to the process and the inode: closing any descriptor of the file releases
//! it, and only another process can tell.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::print_stdout,
    reason = "test probe"
)]

use std::{path::Path, process::Command, time::Duration};

use rusqlite::{Connection, ErrorCode};

const CHILD: &str = "PLUR1BUS_ENGINE_SECOND_WRITER";

/// The second process: this test binary run again. Without the variable there is nothing to do.
#[test]
fn second_writer_child() {
    let Some(path) = std::env::var_os(CHILD) else {
        return;
    };
    let db = Connection::open(path).unwrap();
    db.busy_timeout(Duration::ZERO).unwrap();
    let verdict = match db
        .execute_batch("BEGIN IMMEDIATE; CREATE TABLE IF NOT EXISTS second_writer (x); COMMIT;")
    {
        Ok(()) => "wrote",
        Err(error) if error.sqlite_error_code() == Some(ErrorCode::DatabaseBusy) => "refused",
        Err(error) => panic!("{error}"),
    };
    println!("\nsecond-writer:{verdict}");
}

/// Whether another process can take the write lock on `path` and commit right now.
pub(crate) fn second_process_writes(path: &Path) -> bool {
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "store::second_writer::second_writer_child",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD, path)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    match (
        text.contains("second-writer:wrote"),
        text.contains("second-writer:refused"),
    ) {
        (true, false) => true,
        (false, true) => false,
        _ => panic!("the second process gave no verdict: {output:?}"),
    }
}

/// The probe itself: a transaction nobody interferes with keeps the second process out.
#[test]
fn a_held_transaction_refuses_the_second_process() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("probe.sqlite");
    let db = Connection::open(&path).unwrap();
    db.execute_batch("BEGIN IMMEDIATE; CREATE TABLE held (x);")
        .unwrap();
    assert!(!second_process_writes(&path));
    db.execute_batch("COMMIT").unwrap();
    assert!(second_process_writes(&path));
}
