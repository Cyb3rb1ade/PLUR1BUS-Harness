//! A forgotten card takes the copies of it along that a promotion wrote, wherever they are. What somebody
//! wrote or changed stays, and what cannot be done at once is made up for. On files a real promotion wrote.
use super::*;
use crate::{ops::tombstone_refs::MissingRefs, rpc::diagnostics::reported};
use std::time::SystemTime;

const KEPT: (&str, &str) = ("knowledge", "changed-copies-kept");
const LEFT: (&str, &str) = ("knowledge", "copies-not-taken-out");

impl Fixture {
    fn forget(&self, id: &str) {
        let engine = self.engine();
        let request = asks(self.root(), DIRECT, &json!({ "id": id }));
        call(&engine, "engine.memory.forget", &request).unwrap();
        engine.close(None).unwrap();
    }
    /// What the recovery pass reports, each time it runs.
    fn passes(&self) -> impl Fn() -> Vec<(&'static str, &'static str)> {
        let engine = self.engine();
        let stores = engine.live_stores.recall_pools().unwrap();
        let missing = MissingRefs::new(self.base(), self.base().join("_neo"), stores);
        let missing = missing.with_diaries(self.host.clone());
        move || {
            let _ = &engine;
            reported::take();
            missing.run(&Cancel::never());
            reported::take()
        }
    }
    fn registry(&self) -> PathBuf {
        self.root().join("_tombstones/agent.jsonl")
    }
    fn cache(&self) -> PathBuf {
        let workspace = self.root().join("workspace-agent");
        workspace.join(".adaptive-learning/knowledge-cache.json")
    }
}

fn changed(path: &Path) -> SystemTime {
    fs::metadata(path).unwrap().modified().unwrap()
}

/// `text` without the section of a card and the empty line in front of it.
fn without(text: &str, id: &str) -> String {
    text.replacen(&format!("\n{}", section(text, id)), "", 1)
}

/// One card in the workspace and in the file of its person. Only the copies of this one go, and with them
/// the cache, which has the text of every section.
#[test]
fn a_forgotten_card_takes_its_copies_along_from_every_file() {
    let (f, ids) = garden(&[
        (GROUP, ME, GROUP_CARD),
        (DIRECT, ME, DIRECT_CARD),
        (GROUP, OTHER, THEIR_CARD),
    ]);
    let workspace = format!("{}{OWN}", f.workspace_text());
    f.run(true).unwrap();
    fs::write(f.workspace(), &workspace).unwrap();
    fs::write(f.cache(), DIRECT_CARD).unwrap();
    let (mine, theirs) = (f.person_text(ME), f.person_text(OTHER));
    assert!(mine.contains(&ids[1]) && theirs.contains(&ids[2]));
    reported::take();
    f.forget(&ids[1]);
    assert_eq!(f.workspace_text(), without(&workspace, &ids[1]));
    assert_eq!(f.person_text(ME), without(&mine, &ids[1]));
    assert_eq!(f.person_text(OTHER), theirs);
    assert!(!f.cache().exists());
    assert_eq!(reported::take(), []);
    // Nothing is left to do, and that writes nothing.
    let at = changed(&f.workspace());
    assert_eq!(f.passes()(), []);
    assert_eq!(changed(&f.workspace()), at);
}

/// What somebody wrote below the copy stays under a heading with its date, also if an editor turned every
/// line break into that of Windows.
#[test]
fn what_somebody_wrote_below_the_copy_stays() {
    for line_break in ["\n", "\r\n"] {
        let (f, ids) = garden(&[(DIRECT, ME, DIRECT_CARD), (GROUP, ME, GROUP_CARD)]);
        let text = f.workspace_text();
        let copy = section(&text, &ids[0]);
        let own = |text: &str| text.replace('\n', line_break);
        fs::write(
            f.workspace(),
            own(&text.replace(&copy, &format!("{copy}{NOTE}"))),
        )
        .unwrap();
        f.forget(&ids[0]);
        let rest = text.replace(&copy, &format!("## 2026-01-13\n{NOTE}"));
        assert_eq!(f.workspace_text(), own(&rest), "{line_break:?}");
        f.forget(&ids[1]);
        assert_eq!(f.workspace_text(), own(&without(&rest, &ids[1])));
    }
}

/// A copy with another text or without its marker is not proved to be the promotion's. It stays, and that
/// is told without its text, once for each state of the file.
#[test]
fn a_copy_somebody_changed_stays() {
    type Change = fn(&str) -> String;
    let changes: [Change; 3] = [
        |copy| copy.replace("larch", "oak"),
        |copy| copy.split_once('\n').unwrap().1.to_owned(),
        |copy| copy.replace("> The", ">  The"),
    ];
    for change in changes {
        let (f, ids) = garden(&[(DIRECT, ME, CHANGED_CARD)]);
        let text = f.workspace_text();
        let copy = section(&text, &ids[0]);
        let text = text.replace(&copy, &change(&copy));
        assert!(!text.contains(&copy));
        fs::write(f.workspace(), &text).unwrap();
        reported::take();
        f.forget(&ids[0]);
        assert_eq!(f.workspace_text(), text);
        assert_eq!(reported::take(), [KEPT]);
        let pass = f.passes();
        assert_eq!([pass(), pass()], [vec![KEPT], vec![]]);
        fs::write(f.workspace(), format!("{text}\n")).unwrap();
        assert_eq!(pass(), [KEPT]);
    }
}

/// A deletion of an earlier version, or a file that a backup brought back while the deletion stands.
#[test]
fn a_copy_that_is_back_goes_again() {
    let (f, ids) = garden(&[(DIRECT, ME, DIRECT_CARD), (GROUP, ME, GROUP_CARD)]);
    let text = f.workspace_text();
    f.forget(&ids[0]);
    let pass = f.passes();
    assert_eq!(pass(), []);
    for _ in 0..2 {
        fs::write(f.workspace(), &text).unwrap();
        fs::write(f.cache(), DIRECT_CARD).unwrap();
        assert_eq!(pass(), []);
        assert_eq!(f.workspace_text(), without(&text, &ids[0]));
        assert!(!f.cache().exists());
    }
    // The registry of the backup knew of one more.
    let rows = fs::read_to_string(f.registry()).unwrap();
    let more = rows
        .replace(&ids[0], &ids[1])
        .replace("tombstoneId\":\"", "tombstoneId\":\"1");
    fs::write(f.registry(), format!("{rows}{more}")).unwrap();
    assert_eq!(pass(), []);
    assert_eq!(f.workspace_text(), "# Knowledge\n");
}

/// The next start does it as well, also where Neo is switched off and never was used.
#[test]
fn the_start_makes_up_for_it_without_neo() {
    let (f, ids) = garden(&[(DIRECT, ME, DIRECT_CARD)]);
    let text = f.workspace_text();
    f.forget(&ids[0]);
    fs::write(f.workspace(), &text).unwrap();
    let mut config = serde_json::to_value(f.host.config()).unwrap();
    config["neo"] = json!({"enabled":false});
    f.host.set_config(serde_json::from_value(config).unwrap());
    let neo = f.base().join("_neo");
    let _ = fs::remove_dir_all(&neo);
    let engine = f.engine();
    engine_capture::ProcessCapture::open(&engine, &f.base()).unwrap();
    recovery_settled(&engine);
    engine.close(None).unwrap();
    assert_eq!(f.workspace_text(), "# Knowledge\n");
    assert!(!neo.exists());
}

/// While a promotion holds its locks the card is forgotten and the file left alone.
#[test]
fn a_file_that_is_being_written_is_waited_for() {
    for name in ["knowledge-update.lock", "knowledge-pending.lock"] {
        let (f, ids) = garden(&[(DIRECT, ME, DIRECT_CARD)]);
        let text = f.workspace_text();
        let place = f.root().join("workspace-agent/.adaptive-learning");
        let lock = Lock::try_acquire(&place.join(name), Duration::from_secs(300), None);
        let lock = lock.unwrap().unwrap();
        f.forget(&ids[0]);
        let pass = f.passes();
        assert_eq!([pass(), pass()], [[LEFT], [LEFT]], "{name}");
        assert_eq!(f.workspace_text(), text, "{name}");
        drop(lock);
        assert_eq!(pass(), [], "{name}");
        assert_eq!(f.workspace_text(), "# Knowledge\n", "{name}");
    }
}

/// While the key file is damaged nothing is changed.
#[test]
fn a_damaged_key_file_is_waited_for() {
    let (f, ids) = garden(&[(DIRECT, ME, DIRECT_CARD)]);
    let text = f.workspace_text();
    f.forget(&ids[0]);
    fs::write(f.workspace(), &text).unwrap();
    let pass = f.passes();
    let keys = f.base().join("control/workspace-keys.json");
    let before = fs::read(&keys).ok();
    fs::create_dir_all(keys.parent().unwrap()).unwrap();
    fs::write(&keys, "{").unwrap();
    assert_eq!(pass(), [LEFT]);
    assert_eq!(f.workspace_text(), text);
    match before {
        Some(before) => fs::write(&keys, before).unwrap(),
        None => fs::remove_file(&keys).unwrap(),
    }
    assert_eq!(pass(), []);
    assert_eq!(f.workspace_text(), "# Knowledge\n");
}

/// The agent works in another directory than its cards name. The file there changes, and what lies in the
/// old one stays byte for byte.
#[test]
fn the_file_is_in_the_directory_the_agent_works_in_now() {
    let (f, ids) = garden(&[(DIRECT, ME, DIRECT_CARD)]);
    let text = f.workspace_text();
    f.forget(&ids[0]);
    fs::write(f.workspace(), &text).unwrap();
    let new = f.root().join("moved");
    fs::create_dir_all(new.join("memory")).unwrap();
    fs::write(new.join("memory/KNOWLEDGE.md"), &text).unwrap();
    f.host.set_workspace(&"agent".parse().unwrap(), new.clone());
    assert_eq!(f.passes()(), []);
    let moved = fs::read_to_string(new.join("memory/KNOWLEDGE.md")).unwrap();
    assert_eq!(moved, "# Knowledge\n");
    assert_eq!(f.workspace_text(), text);
}

/// An attempt that has not ended takes nothing out: the card can come back.
#[test]
fn only_a_deletion_that_is_done_takes_a_copy_out() {
    let (f, ids) = garden(&[(DIRECT, ME, DIRECT_CARD)]);
    let text = f.workspace_text();
    f.forget(&ids[0]);
    fs::write(f.workspace(), &text).unwrap();
    // The engine is there already: its start would finish the attempt, since the card is gone from the table.
    let pass = f.passes();
    let rows = fs::read_to_string(f.registry()).unwrap();
    let tried = rows.lines().next().unwrap();
    assert!(tried.contains("\"attempted\""));
    fs::write(f.registry(), format!("{tried}\n")).unwrap();
    assert_eq!(pass(), []);
    assert_eq!(f.workspace_text(), text);
}

/// The dreams that go with a deletion are cards too, and can be promoted like them.
#[test]
fn a_card_that_goes_with_a_deletion_takes_its_copy_along() {
    let (f, ids) = garden(&[(DIRECT, ME, DIRECT_CARD), (GROUP, ME, GROUP_CARD)]);
    f.forget(&ids[0]);
    let rows = fs::read_to_string(f.registry()).unwrap();
    let rows = rows.lines().map(|row| {
        let mut row = serde_json::from_str::<Value>(row).unwrap();
        row["refs"] = json!({"neo":{"v":1,"match":"none","turns":[],"derived":[],"sources":[],
            "dreams":[ids[1]]}});
        format!("{row}\n")
    });
    fs::write(f.registry(), rows.collect::<String>()).unwrap();
    assert_eq!(f.passes()(), []);
    assert_eq!(f.workspace_text(), "# Knowledge\n");
}

/// The copy of a card that was corrected stays for now. Once the corrected card is forgotten it goes with it,
/// at once or later.
#[test]
fn the_copy_of_an_earlier_version_goes_with_the_card() {
    let (f, ids) = garden(&[(DIRECT, ME, CHANGED_CARD)]);
    let text = f.workspace_text();
    let engine = f.engine();
    let new = "The fence is made of oak, not of larch.";
    let request = asks(f.root(), DIRECT, &json!({"id":ids[0],"newText":new}));
    call(&engine, "engine.memory.correct", &request).unwrap();
    engine.close(None).unwrap();
    let corrected = id_of(f.root(), new);
    assert_ne!(corrected, ids[0], "{corrected}");
    assert_eq!(f.passes()(), []);
    assert_eq!(f.workspace_text(), text);
    f.forget(&corrected);
    assert_eq!(f.workspace_text(), "# Knowledge\n");
    fs::write(f.workspace(), &text).unwrap();
    assert_eq!(f.passes()(), []);
    assert_eq!(f.workspace_text(), "# Knowledge\n");
}

/// One file that cannot be read keeps no other copy back. It is told every time, but the search is not done again
/// before something changed, and then it is, whatever was wrong with the file.
#[test]
fn a_file_that_cannot_be_read_keeps_no_other_copy_back() {
    type Break = fn(&Path);
    type Mend = fn(&Path, &str);
    #[cfg_attr(not(unix), allow(unused_mut, reason = "Unix has more of them"))]
    let mut faults: Vec<(Break, Mend)> = vec![(
        |path| fs::write(path, b"# Knowledge\n\xff\n").unwrap(),
        |path, text| fs::write(path, text).unwrap(),
    )];
    #[cfg(unix)]
    {
        // Neither changes the time or the length of the file.
        use std::os::unix::fs::PermissionsExt;
        faults.push((
            |path| fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap(),
            |path, _| fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap(),
        ));
        faults.push((
            |path| fs::hard_link(path, path.with_extension("other")).unwrap(),
            |path, _| fs::remove_file(path.with_extension("other")).unwrap(),
        ));
    }
    for (at, (spoil, mend)) in faults.into_iter().enumerate() {
        let (f, ids) = garden(&[
            (DIRECT, ME, DIRECT_CARD),
            (GROUP, OTHER, THEIR_CARD),
            (DIRECT, ME, CHANGED_CARD),
        ]);
        let text = f.workspace_text();
        f.run(true).unwrap();
        let text = text.replace("larch", "oak");
        fs::write(f.workspace(), &text).unwrap();
        let (mine, theirs) = (f.person_text(ME), f.person_text(OTHER));
        spoil(&f.person(OTHER));
        for id in &ids {
            f.forget(id);
        }
        let rest = without(&without(&text, &ids[0]), &ids[1]);
        assert_eq!(f.workspace_text(), rest, "{at}");
        assert_eq!(f.person_text(ME), "# Knowledge\n", "{at}");
        // Back from a backup, with the file still broken.
        fs::write(f.workspace(), &text).unwrap();
        fs::write(f.person(ME), &mine).unwrap();
        let pass = f.passes();
        assert_eq!(pass(), [KEPT, LEFT], "{at}");
        assert_eq!(f.workspace_text(), rest, "{at}");
        assert_eq!(f.person_text(ME), "# Knowledge\n", "{at}");
        // The changed copy is told only by a search.
        assert_eq!([pass(), pass()], [[LEFT], [LEFT]], "{at}");
        mend(&f.person(OTHER), &theirs);
        assert_eq!(f.person_text(OTHER), theirs, "{at}");
        assert_eq!(pass(), [KEPT], "{at}");
        assert_eq!(f.person_text(OTHER), "# Knowledge\n", "{at}");
        assert_eq!(pass(), [], "{at}");
    }
}

/// What `knowledge-to-person` kept aside holds the text too. No chat can open it, so the pass does it. What
/// somebody wrote stays there as well, and so does the place it came from.
#[test]
fn a_copy_that_was_kept_aside_goes_later() {
    let (f, ids) = garden(&[(DIRECT, ME, DIRECT_CARD), (GROUP, ME, GROUP_CARD)]);
    let text = f.workspace_text();
    let copy = section(&text, &ids[0]);
    fs::write(
        f.workspace(),
        text.replace(&copy, &format!("{copy}{NOTE}")) + OWN,
    )
    .unwrap();
    // A file of the person that is there already is kept aside as well.
    let before = format!("# Knowledge\n\n{copy}{OWN}");
    fs::create_dir_all(f.person(ME).parent().unwrap()).unwrap();
    fs::write(f.person(ME), &before).unwrap();
    let numbers = f.run(true).unwrap();
    let kept = f.base().join(numbers["backup"].as_str().unwrap()).join("0");
    let aside = || {
        let mut files = Vec::new();
        files_under(&kept, &mut files);
        let files = files.into_iter();
        files
            .map(|path| (path.clone(), fs::read_to_string(path).unwrap()))
            .collect::<BTreeMap<_, _>>()
    };
    let old = aside();
    assert_eq!(old.len(), 3, "{old:?}");
    f.forget(&ids[0]);
    assert_eq!(aside(), old);
    let pass = f.passes();
    assert_eq!(pass(), []);
    for (path, new) in aside() {
        let old = &old[&path];
        let wanted = match path.file_name().unwrap().to_str().unwrap() {
            "place.json" => old.clone(),
            "workspace.md" => old.replace(&copy, "## 2026-01-13\n"),
            _ => format!("# Knowledge\n{OWN}"),
        };
        assert_eq!(new, wanted, "{path:?}");
    }
    let done = aside();
    assert_eq!(pass(), []);
    assert_eq!(aside(), done);
}
