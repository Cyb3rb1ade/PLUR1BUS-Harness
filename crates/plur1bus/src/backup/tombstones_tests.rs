//! The lines of a registry as the engine writes them, and what a backup and a restore make of them.
use super::super::archive::verify;
use super::super::create::{create, testkit};
use super::super::restore::{restore, RestoreOpts, RestoreReport};
use super::*;
use crate::paths::Layout;
use serde_json::{json, Value};

/// A line of the deletion `n`, with what it says beside its status.
fn line(n: u32, status: &str, more: Value) -> String {
    let mut row = json!({"schemaVersion": 1, "agentId": "bernd", "scope": "agent-private", "status": status,
        "memoryId": format!("{n:08}-0000-4000-8000-000000000000"), "contentFingerprint": "a".repeat(64),
        "tombstoneId": format!("t{n}"), "deletedAt": "2026-12-24T00:00:00.000Z"});
    for (key, value) in more.as_object().unwrap() {
        row[key] = value.clone();
    }
    row.to_string()
}
fn of(n: u32, status: &str) -> String {
    line(n, status, json!({}))
}
/// What was found out later about a deletion.
fn refs(n: u32, how: &str, turns: &[&str], dreams: Option<&[&str]>) -> String {
    let turns: Vec<_> = turns
        .iter()
        .map(|id| json!({"id": id, "extent": "message"}))
        .collect();
    let mut neo = json!({"v": 1, "match": how, "turns": turns, "derived": [], "sources": []});
    if let Some(dreams) = dreams {
        neo["dreams"] = json!(dreams);
    }
    line(
        n,
        "attempted",
        json!({"purpose": "refs", "refs": {"neo": neo}}),
    )
}
fn record(lines: &[String]) -> Record {
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    Record::read(text.as_bytes(), "bernd", What::Forgotten).expect("a whole record")
}
/// The lines of the home after the backup was added, once and again.
fn added(home: &[String], backup: &[String]) -> Vec<String> {
    let backup = record(backup);
    let mut all = home.to_vec();
    all.extend(record(home).missing(&backup));
    assert_eq!(
        record(&all).missing(&backup),
        [""; 0],
        "a second time adds nothing"
    );
    all
}

#[test]
fn a_deletion_that_is_not_on_record_is_taken_over_whole() {
    let home = [of(1, "attempted"), of(1, "committed")];
    // Also one that failed, and one that was tried again with the same words.
    let backup = [
        of(2, "attempted"),
        of(3, "attempted"),
        of(2, "failed"),
        of(3, "failed"),
        of(3, "attempted"),
        of(4, "attempted"),
        of(4, "committed"),
    ];
    assert_eq!(added(&[], &backup), backup);
    assert_eq!(added(&home, &backup), [&home[..], &backup].concat());
}

#[test]
fn of_two_states_of_a_deletion_the_one_that_hides_wins() {
    let (tried, done, failed) = (of(1, "attempted"), of(1, "committed"), of(1, "failed"));
    let it = |lines: &[&String]| -> Vec<String> { lines.iter().map(|it| (*it).clone()).collect() };
    let open = it(&[&tried]);
    let over = it(&[&tried, &failed]);
    let gone = it(&[&tried, &done]);
    for (home, backup, all) in [
        (&open, &gone, it(&[&tried, &done])),
        (&over, &gone, it(&[&tried, &failed, &done])),
        (&gone, &open, gone.clone()),
        (&gone, &over, gone.clone()),
        // That it failed is known only to the home whose card stayed.
        (&open, &over, open.clone()),
        // The card that comes back is the one whose deletion is still open.
        (&over, &open, it(&[&tried, &failed, &tried])),
        (&over, &over, over.clone()),
    ] {
        assert_eq!(&added(home, backup), &all, "{home:?} {backup:?}");
    }
}

#[test]
fn what_was_found_out_later_comes_too() {
    let begun = [of(1, "attempted"), of(1, "committed")];
    let named = refs(1, "run", &["a"], Some(&["d"]));
    let later = [&begun[..], std::slice::from_ref(&named)].concat();
    assert_eq!(added(&begun, &later), later);
    assert_eq!(
        added(&later, &begun),
        later,
        "the later line of the home stays the last one"
    );
}

#[test]
fn what_two_homes_found_out_is_put_together() {
    let begun = [of(1, "attempted"), of(1, "committed")];
    let with = |line: String| [&begun[..], &[line]].concat();
    let neo = |lines: &[String]| -> Value {
        let last: Value = serde_json::from_str(lines.last().unwrap()).unwrap();
        assert_eq!(
            (&last["status"], &last["purpose"]),
            (&json!("attempted"), &json!("refs"))
        );
        let ids = |key: &str| -> Vec<String> {
            let items = last["refs"]["neo"][key].as_array().into_iter().flatten();
            items
                .map(|it| it["id"].as_str().or(it.as_str()).unwrap().to_owned())
                .collect()
        };
        json!([
            last["refs"]["neo"]["match"],
            ids("turns"),
            last["refs"]["neo"].get("dreams")
        ])
    };
    let home = with(refs(1, "run", &["a", "b"], Some(&["d"])));
    let backup = with(refs(1, "text", &["b", "c"], Some(&["e"])));
    let all = added(&home, &backup);
    assert_eq!(all[..4], [&home[..], &backup[2..]].concat());
    assert_eq!(neo(&all), json!(["text", ["a", "b", "c"], ["d", "e"]]));
    // One of them was not sure, or has not looked for the dreams: neither is that then.
    let unsure = with(refs(1, "open", &[], None));
    for all in [added(&home, &unsure), added(&unsure, &home)] {
        assert_eq!(neo(&all), json!(["wide", ["a", "b"], null]));
    }
    // What the backup found includes what the home did: its line is enough.
    let more = with(refs(1, "run", &["a", "b", "c"], Some(&["d", "e"])));
    assert_eq!(added(&home, &more), [&home[..], &more[2..]].concat());
}

/// `tests/fixtures/tombstones/lines.jsonl` of the engine, whose own test reads the same file.
#[test]
fn a_line_is_read_or_refused_as_the_engine_does_it() {
    let cases = include_str!("../../../plur1bus-engine/tests/fixtures/tombstones/lines.jsonl");
    read_as_the_engine_does(cases, What::Forgotten);
    let cases = include_str!("../../../plur1bus-engine/tests/fixtures/tombstones/withdrawn.jsonl");
    read_as_the_engine_does(cases, What::TakenBack);
}

fn read_as_the_engine_does(cases: &str, what: What) {
    for case in cases.lines() {
        let case: Value = serde_json::from_str(case).unwrap();
        let text = case["text"].as_str().unwrap();
        let read = Record::read(text.as_bytes(), "agent", what);
        let seen = match &read {
            Ok(record) if record.whole < text.len() => "interrupted",
            Ok(_) => "whole",
            Err(_) => "damaged",
        };
        assert_eq!(seen, case["is"], "{}", case["why"]);
    }
    assert!(cases.lines().count() > 20);
}

#[test]
fn only_names_that_a_writer_can_make_are_registries() {
    for (name, record) in [
        ("a.jsonl", ("a", What::Forgotten)),
        ("A-b_9.jsonl", ("A-b_9", What::Forgotten)),
        ("a.withdrawn.log", ("a", What::TakenBack)),
    ] {
        assert_eq!(record_of(name), Some(record), "{name}");
    }
    let long = format!("{}.jsonl", "a".repeat(65));
    for name in [
        ".jsonl",
        "a.b.jsonl",
        "a.jsonl.lock",
        "a.corrupt.log",
        "a.withdrawn.log.lock",
        "a.withdrawn.corrupt.log",
        "a.b.withdrawn.log",
        "a.removals.log",
        "._a.jsonl",
        &long,
    ] {
        assert_eq!(record_of(name), None, "{name}");
    }
}

struct Homes {
    dir: tempfile::TempDir,
    old: Layout,
    new: Layout,
}
const BERND: &str = "state/_tombstones/bernd.jsonl";
const INSIDE: &str = "state/lancedb/ns/_tombstones/bernd.jsonl";

impl Homes {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = (dir.path().join("old"), dir.path().join("new"));
        Self {
            dir,
            old: Layout::new(old),
            new: Layout::new(new),
        }
    }
    fn backup(&self) -> Result<PathBuf, BackupError> {
        self.backup_of(&[])
    }
    /// A backup of the old home whose store has these files.
    fn backup_of(&self, store: &[(&str, &str)]) -> Result<PathBuf, BackupError> {
        let mut snap = testkit::staged(&self.old, b"db", false);
        for (name, text) in store {
            let path = below(&snap.dir.join("store"), name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
            let (sha256, bytes) = super::super::archive::hash_file(&path).unwrap();
            let path = format!("store/{name}");
            snap.files.push(super::super::create::SnapFile {
                path,
                bytes,
                sha256,
            });
        }
        let out = self.dir.path().join("backup.tar.gz");
        create(&self.old, &out, &snap).map(|_| out)
    }
    fn restore(&self, out: &Path, fail_at: Option<&str>) -> Result<RestoreReport, BackupError> {
        let opts = RestoreOpts {
            dry_run: false,
            force: false,
            fail_at: fail_at.map(String::from),
            keep: None,
        };
        restore(&self.new, out, &opts)
    }
}
fn write(home: &Layout, path: &str, text: &str) {
    let path = below(&home.home, path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}
fn text(home: &Layout, path: &str) -> Option<String> {
    fs::read_to_string(below(&home.home, path)).ok()
}
fn lines(lines: &[String]) -> String {
    lines.iter().map(|line| format!("{line}\n")).collect()
}

#[test]
fn a_backup_takes_every_record_to_an_empty_home() {
    let homes = Homes::new();
    let bernd = lines(&[of(1, "attempted"), of(1, "committed")]);
    let anna = bernd.replace("bernd", "anna");
    write(&homes.old, BERND, &bernd);
    write(&homes.old, "state/_tombstones/anna.jsonl", &anna);
    // Neither of these is a record.
    write(&homes.old, "state/_tombstones/bernd.jsonl.lock", "{}");
    write(&homes.old, "state/_tombstones/bernd.corrupt.log", "{\"half");
    let report = homes.restore(&homes.backup().unwrap(), None).unwrap();
    assert_eq!(text(&homes.new, BERND), Some(bernd));
    assert_eq!(text(&homes.new, "state/_tombstones/anna.jsonl"), Some(anna));
    let dir = homes.new.state().join(DIR);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
    assert!(!report.nothing_on_record);
    let unit = report
        .units
        .iter()
        .find(|unit| unit.target == "state/_tombstones");
    assert_eq!(unit.unwrap().action, "merge");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for path in [dir.clone(), dir.join("bernd.jsonl")] {
            assert_eq!(fs::metadata(path).unwrap().permissions().mode() & 0o077, 0);
        }
    }
}

/// The record that is there keeps every byte and its order. Nothing of it is moved to the pre-restore copy: whoever
/// puts that back by hand must not lose what was added.
#[test]
fn a_restore_adds_to_the_record_that_is_there() {
    let homes = Homes::new();
    write(
        &homes.old,
        BERND,
        &lines(&[of(1, "committed"), of(2, "committed")]),
    );
    let out = homes.backup().unwrap();
    let mine = format!("{}\r\n\n{}", of(3, "committed"), of(2, "committed"));
    write(&homes.new, BERND, &mine);
    write(&homes.new, "state/_tombstones/clara.jsonl", "");
    write(&homes.new, "state/lancedb/t.lance", "old");
    let report = homes.restore(&out, None).unwrap();
    let all = format!("{mine}\n{}\n", of(1, "committed"));
    assert_eq!(text(&homes.new, BERND).as_ref(), Some(&all));
    assert_eq!(
        text(&homes.new, "state/_tombstones/clara.jsonl").as_deref(),
        Some("")
    );
    assert!(!Path::new(&report.pre_restore.unwrap())
        .join("state/_tombstones")
        .exists());
    homes.restore(&out, None).unwrap();
    assert_eq!(text(&homes.new, BERND), Some(all));
}

/// Whatever goes wrong later, the records are as they were.
#[test]
fn a_restore_that_fails_leaves_the_records_as_they_were() {
    let homes = Homes::new();
    write(&homes.old, BERND, &lines(&[of(1, "committed")]));
    write(&homes.old, "state/_tombstones/anna.jsonl", "");
    let out = homes.backup().unwrap();
    let mine = format!("{}\n{{\"half", of(2, "committed"));
    for before in [None, Some(&mine)] {
        for at in ["forgotten", "swap:0", "swap-after:1"] {
            if let Some(before) = before {
                write(&homes.new, BERND, before);
            }
            let error = homes.restore(&out, Some(at)).err().unwrap();
            assert!(error.detail.contains("put back untouched"), "{at}: {error}");
            assert_eq!(text(&homes.new, BERND).as_ref(), before, "{at}");
            let left = fs::read_dir(homes.new.state().join(DIR)).map_or(0, Iterator::count);
            assert_eq!(left, usize::from(before.is_some()), "{at}");
        }
    }
}

/// The last line that the engine did not finish never counted. It is set aside as the engine does it.
#[test]
fn an_interrupted_line_is_set_aside() {
    let homes = Homes::new();
    write(
        &homes.old,
        BERND,
        &format!("{}\n{{\"half", of(1, "committed")),
    );
    let out = homes.backup().unwrap();
    write(
        &homes.new,
        BERND,
        &format!("{}\n{{\"other", of(2, "committed")),
    );
    let aside = "state/_tombstones/bernd.corrupt.log";
    write(&homes.new, aside, "earlier\n");
    homes.restore(&out, None).unwrap();
    let all = lines(&[of(2, "committed"), of(1, "committed")]);
    assert_eq!(text(&homes.new, BERND), Some(all));
    assert_eq!(
        text(&homes.new, aside).as_deref(),
        Some("earlier\n{\"other\n")
    );
}

#[test]
fn a_damaged_record_refuses_the_backup_and_the_restore() {
    let bad = format!("{}\nno line\n{}\n", of(1, "committed"), of(2, "committed"));
    let refused = |error: Option<BackupError>, names: &str| {
        let error = error.unwrap();
        assert_eq!(error.reason, "tombstones-damaged");
        assert!(error.detail.contains(names), "{error}");
        assert!(error.detail.contains("line 2"), "{error}");
        assert!(!error.detail.contains("no line"), "{error}");
    };
    let homes = Homes::new();
    write(&homes.old, BERND, &bad);
    refused(homes.backup().err(), "bernd.jsonl");
    assert!(!homes.dir.path().join("backup.tar.gz").exists());

    write(&homes.old, BERND, &lines(&[of(1, "committed")]));
    let out = homes.backup().unwrap();
    for path in [BERND, INSIDE] {
        write(&homes.new, path, &bad);
        refused(homes.restore(&out, None).err(), "bernd.jsonl");
        assert_eq!(text(&homes.new, path).as_ref(), Some(&bad));
        assert!(!homes
            .new
            .state()
            .join(".restore-reapply-tombstones")
            .exists());
        assert!(!homes.new.home.join("backups").exists());
        fs::remove_file(below(&homes.new.home, path)).unwrap();
    }
}

/// The archive is whole and one of its records is not.
#[test]
fn an_archive_with_a_damaged_record_is_refused_before_anything_changes() {
    let homes = Homes::new();
    let bad = "{\"schemaVersion\":1}\n";
    let error = homes
        .backup_of(&[("ns/_tombstones/bernd.jsonl", bad)])
        .err()
        .unwrap();
    assert_eq!(error.reason, "tombstones-damaged");
    assert!(
        error.detail.contains("store/ns/_tombstones/bernd.jsonl"),
        "{error}"
    );
    assert!(
        !homes.dir.path().join("backup.tar.gz").exists(),
        "it could not be restored"
    );
}

#[cfg(unix)]
#[test]
fn a_link_is_no_record() {
    let homes = Homes::new();
    let elsewhere = homes.dir.path().join("elsewhere");
    fs::write(&elsewhere, lines(&[of(1, "committed")])).unwrap();
    let dir = homes.old.state().join(DIR);
    fs::create_dir_all(&dir).unwrap();
    std::os::unix::fs::symlink(&elsewhere, dir.join("bernd.jsonl")).unwrap();
    assert_eq!(homes.backup().err().unwrap().reason, "tombstones-damaged");
    fs::remove_dir_all(&dir).unwrap();
    std::os::unix::fs::symlink(homes.dir.path(), &dir).unwrap();
    assert_eq!(homes.backup().err().unwrap().reason, "tombstones-damaged");
}

/// A registry inside the store comes with the store. What the replaced one had on record is not lost with it.
#[test]
fn a_record_inside_the_store_is_added_to_as_well() {
    let homes = Homes::new();
    let theirs = lines(&[of(1, "committed")]);
    let store = [
        ("ns/_tombstones/bernd.jsonl", theirs.as_str()),
        ("ns/table", ""),
    ];
    let out = homes.backup_of(&store).unwrap();
    write(&homes.new, INSIDE, &lines(&[of(2, "committed")]));
    let anna = lines(&[of(3, "committed")]).replace("bernd", "anna");
    write(&homes.new, "state/lancedb/ns/_tombstones/anna.jsonl", &anna);
    // Its tables are not in the backup.
    write(
        &homes.new,
        "state/lancedb/gone/_tombstones/anna.jsonl",
        &anna,
    );
    homes.restore(&out, None).unwrap();
    let all = lines(&[of(2, "committed"), of(1, "committed")]);
    assert_eq!(text(&homes.new, INSIDE), Some(all));
    assert_eq!(
        text(&homes.new, "state/lancedb/ns/_tombstones/anna.jsonl"),
        Some(anna)
    );
    assert!(!homes.new.state().join("lancedb/gone").exists());
}

/// Its card is still there in the copy of the store that was made before, and the engine would give the attempt up.
#[test]
fn a_backup_waits_once_for_a_deletion_that_has_begun() {
    let homes = Homes::new();
    write(&homes.old, BERND, &lines(&[of(1, "attempted")]));
    let path = below(&homes.old.home, BERND);
    let done = std::thread::spawn(move || {
        std::thread::sleep(SETTLE / 3);
        fs::write(path, lines(&[of(1, "attempted"), of(1, "committed")])).unwrap();
    });
    let out = homes.backup().unwrap();
    done.join().unwrap();
    homes.restore(&out, None).unwrap();
    assert!(text(&homes.new, BERND).unwrap().contains("committed"));
    // What was found out later is no beginning.
    let later = [
        of(1, "attempted"),
        of(1, "committed"),
        refs(1, "run", &[], None),
    ];
    assert!(!record(&later).is_open());
    assert!(record(&later[..1]).is_open());
    assert!(!record(&[of(1, "attempted"), of(1, "failed")]).is_open());
}

/// What is forgotten while the backup is made is on record in it, whatever was copied before.
#[test]
fn the_record_is_copied_after_the_data() {
    let homes = Homes::new();
    for n in 0..150 {
        write(&homes.old, &format!("agents/bernd/{n:03}"), "x");
    }
    write(&homes.old, BERND, "");
    let (path, backups) = (
        below(&homes.old.home, BERND),
        homes.old.home.join("backups"),
    );
    let meanwhile = std::thread::spawn(move || {
        let begun = || {
            let staged = fs::read_dir(&backups).into_iter().flatten().flatten();
            staged
                .map(|it| it.path().join("agents/bernd/000"))
                .any(|it| it.exists())
        };
        while !begun() {
            std::thread::yield_now();
        }
        fs::write(path, lines(&[of(1, "committed")])).unwrap();
    });
    let out = homes.backup().unwrap();
    meanwhile.join().unwrap();
    homes.restore(&out, None).unwrap();
    assert_eq!(text(&homes.new, BERND), Some(lines(&[of(1, "committed")])));
}

#[test]
fn verify_reads_the_records() {
    let homes = Homes::new();
    write(&homes.old, BERND, &lines(&[of(1, "committed")]));
    let manifest = verify(&homes.backup().unwrap()).unwrap();
    assert!(manifest.has_registry());
    assert_eq!(manifest.schema, super::super::manifest::SCHEMA);
}

const TAKEN_BACK: &str = "state/_tombstones/bernd.withdrawn.log";

/// A line about the card `n` that was taken back.
fn taken_back(n: u32, status: &str) -> String {
    json!({"schemaVersion": 1, "withdrawalId": format!("{n:08}-0000-4000-8000-0000000000aa"), "agentId": "bernd",
        "status": status, "memoryId": format!("{n:08}-0000-4000-8000-000000000000"), "place": "shared",
        "at": "2026-12-24T00:00:00.000Z", "source": "MemoryOps.forget"})
    .to_string()
}

/// What was taken back counts as much as what was forgotten: the backup has it, and a restore puts the record of the
/// home and the one of the archive together, whichever is older.
#[test]
fn what_was_taken_back_is_put_together_as_well() {
    let (first, second) = (taken_back(1, "withdrawn"), taken_back(2, "withdrawn"));
    let returned = taken_back(1, "returned");
    for (theirs, mine) in [
        (vec![&first], vec![&first, &second]),
        (vec![&first, &returned], vec![&second, &first]),
        (vec![&second], vec![]),
        (vec![], vec![&first]),
    ] {
        let text_of =
            |of: &[&String]| lines(&of.iter().map(|it| (*it).clone()).collect::<Vec<_>>());
        let homes = Homes::new();
        write(&homes.old, BERND, "");
        if !theirs.is_empty() {
            write(&homes.old, TAKEN_BACK, &text_of(&theirs));
        }
        if !mine.is_empty() {
            write(&homes.new, TAKEN_BACK, &text_of(&mine));
        }
        let out = homes.backup().unwrap();
        let format = if theirs.is_empty() { 2 } else { 5 };
        let schema = format!("plur1bus.backup/{format}");
        assert_eq!(verify(&out).unwrap().schema, schema);
        let mut all = mine.clone();
        all.extend(theirs.iter().filter(|line| !mine.contains(line)));
        for _ in 0..2 {
            homes.restore(&out, None).unwrap();
            assert_eq!(text(&homes.new, TAKEN_BACK), Some(text_of(&all)));
        }
    }
}

#[test]
fn a_damaged_record_of_what_was_taken_back_refuses_the_backup_and_the_restore() {
    let homes = Homes::new();
    let good = lines(&[taken_back(1, "withdrawn")]);
    let bad = format!("{good}no line\n{good}");
    let refused = |error: Option<BackupError>| {
        let error = error.unwrap();
        assert_eq!(error.reason, "tombstones-damaged");
        assert!(error.detail.contains("bernd.withdrawn.log"), "{error}");
        assert!(error.detail.contains("line 2"), "{error}");
    };
    write(&homes.old, TAKEN_BACK, &bad);
    refused(homes.backup().err());
    write(&homes.old, TAKEN_BACK, &good);
    let out = homes.backup().unwrap();
    write(&homes.new, TAKEN_BACK, &bad);
    refused(homes.restore(&out, None).err());
    assert_eq!(text(&homes.new, TAKEN_BACK), Some(bad));
}

/// A binary that does not know the file would refuse the archive as malformed. So the format says that it is newer.
#[test]
fn the_record_of_what_was_taken_back_needs_format_5() {
    let homes = Homes::new();
    write(&homes.old, BERND, "");
    write(
        &homes.old,
        TAKEN_BACK,
        &lines(&[taken_back(1, "withdrawn")]),
    );
    let mut manifest = verify(&homes.backup().unwrap()).unwrap();
    manifest.validate().unwrap();
    for format in 2..5 {
        manifest.schema = format!("plur1bus.backup/{format}");
        let error = manifest.validate().unwrap_err();
        assert!(error.detail.contains("is not in format"), "{error}");
    }
}

/// Plain text that a plugin copied out of a vault, inside one of its tables. No record speaks of it.
#[test]
fn copies_of_a_vault_are_neither_backed_up_nor_restored() {
    use super::super::manifest::is_left_out;
    const EXPORT: &str = "bernd/.plur1bus-authority/legacy-exports/note.md";
    for (path, left_out) in [
        ("store/bernd/.plur1bus-authority/legacy-exports", true),
        (
            "store/bernd/.plur1bus-authority/legacy-exports/a/b.md",
            true,
        ),
        (
            "store/generations/g/bernd/.plur1bus-authority/legacy-exports/b.md",
            true,
        ),
        ("store/.plur1bus-authority/legacy-exports/b.md", true),
        ("store/bernd/.plur1bus-authority/inventory.json", false),
        (
            "store/bernd/.plur1bus-authority/other/legacy-exports/b.md",
            false,
        ),
        ("store/bernd/legacy-exports/b.md", false),
        (
            "agents/bernd/.plur1bus-authority/legacy-exports/b.md",
            false,
        ),
    ] {
        assert_eq!(is_left_out(path), left_out, "{path}");
    }
    let homes = Homes::new();
    let error = homes.backup_of(&[(EXPORT, "a forgotten text")]);
    let out = error.unwrap();
    let manifest = verify(&out).unwrap();
    assert!(manifest
        .files
        .iter()
        .all(|file| !file.path.contains("legacy-exports")));
    assert!(manifest
        .dirs
        .iter()
        .all(|dir| !dir.contains("legacy-exports")));
    homes.restore(&out, None).unwrap();
    assert!(!homes.new.state().join("lancedb").join(EXPORT).exists());
}
