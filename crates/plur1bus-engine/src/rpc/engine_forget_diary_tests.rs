//! The diary tells the same as the card of a dream, so its entry goes with that. Only what the
//! engine wrote and nobody changed since is taken out; the file belongs to the person.
use super::*;
use crate::{ops::tombstone_refs::MissingRefs, rpc::diagnostics::reported};
use std::time::SystemTime;

/// What stands there instead of the narrative and its fingerprint.
const GONE: &str = "Eintrag entfernt";
const NOTE: &str = "\r\nMeine eigene Notiz.\r\n\tMit Tabulator\u{a0}und so.  \n\n\n";

/// What every diary below this place says, of the workspace and of the persons.
fn diaries(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(diaries(&path));
        } else if path.ends_with("DREAMS.md") {
            found.push(text(&path));
        }
    }
    found
}

impl World {
    /// Dream with the diary of the person, as the process does it, or in the workspace.
    fn dream_into(&self, job: JobName, private: bool) -> MemoryRow {
        let run = self.run_into(job, private);
        assert_eq!(run.outcome, JobOutcome::Completed);
        dreams(self.root()).pop().unwrap()
    }
    fn run_into(&self, job: JobName, private: bool) -> JobRun {
        let caller = user_turn_value(self.root(), "owner-a", "job");
        let mut authority = JobAuthority::from_host(
            self.host.as_ref(),
            job,
            &"agent".parse().unwrap(),
            serde_json::from_value(caller["principal"].clone()).unwrap(),
            serde_json::from_value(json!({"origin":"cron","background":true})).unwrap(),
            crate::context::RouteVocabulary::shared(),
        )
        .unwrap();
        if private {
            crate::store::paths::secure_dir(self.host.state_dir()).unwrap();
            authority = authority.with_private_diary();
        }
        let options: RunOptions = serde_json::from_value(json!({"trigger":"harness"})).unwrap();
        self.engine
            .run_authorized_job(authority, options, &Cancel::never())
            .unwrap()
    }
    fn diary(&self, private: bool) -> PathBuf {
        let workspace = self.host.workspace_dir(&"agent".parse().unwrap());
        if !private {
            return workspace.unwrap().unwrap().join("DREAMS.md");
        }
        let agent = self.host.state_dir().join("dream-diaries/agent");
        let person = fs::read_dir(agent).unwrap().next().unwrap().unwrap();
        person.path().join("DREAMS.md")
    }
    /// The engine starts, does what waits, and is there.
    fn starts(&mut self) {
        self.restart();
        engine_capture::ProcessCapture::open(&self.engine, &self.root().join("db")).unwrap();
        recovery_settled(&self.engine);
    }
}
/// The recovery pass, and what it reports.
fn passes(world: &World) -> impl Fn() -> Vec<(&'static str, &'static str)> {
    let base = world.root().join("db");
    let stores = world.engine.live_stores.recall_pools().unwrap();
    let missing =
        MissingRefs::new(base.clone(), base.join("_neo"), stores).with_diaries(world.host.clone());
    move || {
        reported::take();
        missing.run(&Cancel::never());
        reported::take()
    }
}
fn text(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}
fn changed(path: &Path) -> SystemTime {
    fs::metadata(path).unwrap().modified().unwrap()
}
/// The diary with the entry of the only dream in it taken out.
fn without(before: &str) -> String {
    let start = before.find("Im stillen Garten").unwrap();
    let footer = before.find("<sub>PLUR1BUS").unwrap();
    let end = footer + before[footer..].find("</sub>").unwrap();
    let parts: Vec<_> = before[footer..end].split(" · ").collect();
    let (label, run) = (parts[1], parts[3]);
    format!(
        "{}{GONE}\n\n<sub>PLUR1BUS · {label} · {run}{}",
        &before[..start],
        &before[end..]
    )
}

/// Every byte beside the entry stays, whoever wrote it, and the next dream is written as ever.
#[test]
fn the_entry_of_a_forgotten_dream_is_taken_out() {
    for (job, private) in [
        (JobName::LightDream, false),
        (JobName::LightDream, true),
        (JobName::RemDream, true),
    ] {
        let world = world("Kornelkirschspeicher", false);
        if job == JobName::RemDream {
            world.later(7 * DAY);
        }
        world.dream_into(job, private);
        let path = world.diary(private);
        let before = format!("{NOTE}{}{NOTE}", text(&path));
        fs::write(&path, &before).unwrap();
        assert!(before.contains(TOLD));
        reported::take();
        world.forget();
        assert_eq!(text(&path), without(&before), "{job} {private}");
        assert_eq!(reported::take(), []);
        // The story is still in the record of the dream.
        assert!(records(world.root())[0]["narrative"]
            .to_string()
            .contains(TOLD));
        world.later(2 * DAY);
        let said = [("user", "Der Zaun am Hafen ist morgen fertig.".to_owned())];
        capture(&world.engine, turn_of(world.root(), "run-later", &said));
        world.dream_into(JobName::LightDream, private);
        assert_eq!(text(&path).matches(TOLD).count(), 1);
        assert_eq!(text(&path).matches(GONE).count(), 1);
        world.engine.close(None).unwrap();
    }
}

/// A dream that the person forgets has its entry taken out too.
#[test]
fn a_dream_that_is_forgotten_itself_leaves_the_diary() {
    let world = world("Eberescherspeicher", false);
    let dream = world.dream_into(JobName::LightDream, true);
    let path = world.diary(true);
    let before = text(&path);
    world.forget_card(&dream.id);
    assert_eq!(text(&path), without(&before));
    world.engine.close(None).unwrap();
}

/// What the person changed is theirs. It stays as it is, and that is told without its text.
#[test]
fn an_entry_that_was_changed_stays() {
    type Change = fn(&str) -> String;
    let changes: [Change; 4] = [
        |text| text.replace("aus blauem Glas", "aus blauem Glas, ganz wie damals"),
        |text| text.replace("<sub>PLUR1BUS", "<sub>Mein PLUR1BUS"),
        |text| text.replace("---\n\n*", "---\n\n*Ein Dienstag, "),
        |text| text.replace(TOLD, "Weg"),
    ];
    for change in changes {
        let world = world("Hagebuttenspeicher", false);
        let dream = world.dream_into(JobName::LightDream, true);
        let path = world.diary(true);
        let mine = change(&text(&path));
        fs::write(&path, &mine).unwrap();
        reported::take();
        world.forget();
        assert_eq!(text(&path), mine);
        assert!(!world.sees(&dream));
        let kept = ("dream-diary", "changed-entries-kept");
        assert_eq!(reported::take(), [kept]);
        // The pass says so as well, and then only when something is new.
        let pass = passes(&world);
        assert_eq!(pass(), [kept]);
        assert_eq!(pass(), []);
        fs::write(&path, format!("{mine}\n")).unwrap();
        assert_eq!(pass(), [kept]);
        world.engine.close(None).unwrap();
    }
}

/// The deletion is of an earlier version or of the Node plugin. Once done the file is left alone.
#[test]
fn an_earlier_deletion_takes_the_entry_out_later() {
    let mut world = world("Moosbeerspeicher", false);
    world.dream_into(JobName::LightDream, true);
    let path = world.diary(true);
    let before = text(&path);
    world.forget();
    world.as_before(true);
    fs::write(&path, &before).unwrap();
    world.starts();
    assert_eq!(text(&path), without(&before));
    let at = changed(&path);
    world.starts();
    assert_eq!(changed(&path), at);
    world.engine.close(None).unwrap();
}

/// A diary that is a link is not followed. The card is forgotten all the same, and the entry
/// is taken out when the file is one again.
#[cfg(unix)]
#[test]
fn a_diary_that_cannot_be_written_is_waited_for() {
    let mut world = world("Aroniaspeicher", false);
    let dream = world.dream_into(JobName::LightDream, true);
    let path = world.diary(true);
    let before = text(&path);
    let elsewhere = world.root().join("elsewhere.md");
    fs::rename(&path, &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &path).unwrap();
    world.forget();
    assert!(!world.sees(&dream));
    let pass = passes(&world);
    for _ in 0..2 {
        assert_eq!(pass(), [("dream-diary", "entries-not-taken-out")]);
    }
    assert_eq!(text(&elsewhere), before);
    fs::remove_file(&path).unwrap();
    fs::rename(&elsewhere, &path).unwrap();
    world.starts();
    assert_eq!(text(&path), without(&before));
    world.engine.close(None).unwrap();
}

/// An attempt that has not ended takes nothing out: the card can come back.
#[test]
fn only_a_deletion_that_is_done_takes_the_entry_out() {
    let world = world("Quittenbaumspeicher", false);
    world.dream_into(JobName::LightDream, true);
    let path = world.diary(true);
    let before = text(&path);
    world.forget();
    fs::write(&path, &before).unwrap();
    let rows = text(&registry(world.root()));
    let tried = rows.lines().next().unwrap();
    fs::write(registry(world.root()), format!("{tried}\n")).unwrap();
    let pass = passes(&world);
    assert_eq!(pass(), []);
    assert_eq!(text(&path), before);
    fs::write(registry(world.root()), rows).unwrap();
    // What a file manager leaves there is no diary.
    let people = path.parent().unwrap().parent().unwrap();
    fs::write(people.join(".DS_Store"), "x").unwrap();
    // Dreams of another workspace that cannot be read do not keep this one waiting.
    let elsewhere = world.root().join("db/_neo/workspaces/elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let damaged = elsewhere.join("dream-diary.jsonl");
    fs::write(&damaged, "{\"id\":\n").unwrap();
    let left = [("dream-diary", "entries-not-taken-out")];
    assert_eq!(pass(), left);
    assert_eq!(text(&path), without(&before));
    assert_eq!(pass(), left);
    fs::remove_file(damaged).unwrap();
    assert_eq!(pass(), []);
    world.engine.close(None).unwrap();
}

/// The Node plugin also knew a diary named in small letters.
#[test]
fn a_diary_with_the_earlier_name_is_one_too() {
    let world = world("Weichselspeicher", false);
    world.dream_into(JobName::LightDream, false);
    let path = world.diary(false);
    let before = text(&path);
    let earlier = path.with_file_name("dreams.md");
    fs::rename(&path, path.with_file_name("between")).unwrap();
    fs::rename(path.with_file_name("between"), &earlier).unwrap();
    world.forget();
    assert_eq!(text(&earlier), without(&before));
    world.engine.close(None).unwrap();
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// A backup from before the deletion brings the store and the workspace back, and keeps the
/// record of what was forgotten (`plur1bus backup restore`). The dream stays hidden, and its
/// entry is taken out once more.
#[test]
fn a_restored_backup_does_not_bring_the_entry_back() {
    let mut world = world("Zieralchenspeicher", false);
    let dream = world.dream_into(JobName::LightDream, false);
    let path = world.diary(false);
    let before = text(&path);
    let workspace = path.parent().unwrap().to_owned();
    world.engine.close(None).unwrap();
    let (root, backup) = (world.root().to_owned(), world.root().join("backup"));
    copy(&root.join("db"), &backup.join("db"));
    copy(&workspace, &backup.join("workspace"));
    world.restart();
    world.forget();
    assert_eq!(text(&path), without(&before));
    world.engine.close(None).unwrap();
    for (from, to) in [("db", root.join("db")), ("workspace", workspace)] {
        fs::remove_dir_all(&to).unwrap();
        copy(&backup.join(from), &to);
    }
    fs::remove_dir_all(&backup).unwrap();
    assert_eq!(text(&path), before);
    world.starts();
    assert!(!world.sees(&dream));
    assert_eq!(text(&path), without(&before));
    // Also while the engine runs, with the next pass: the file alone came back.
    fs::write(&path, &before).unwrap();
    world.later(2 * HOUR);
    let budget = Duration::from_secs(60);
    assert_eq!(
        world.engine.capture.look_at_clock_for_test(budget),
        Some(true)
    );
    assert_eq!(text(&path), without(&before));
    world.engine.close(None).unwrap();
}

/// The message is forgotten after the entry was written and before the card is: `forget` does
/// not know the dream yet, so the job takes its entry back.
#[test]
fn a_dream_whose_message_is_forgotten_meanwhile_takes_its_entry_back() {
    let world = world(LISTENS.0, true);
    crate::store::paths::secure_dir(world.host.state_dir()).unwrap();
    let forget = Mutex::new(Some(taken_back(&world)));
    let _hook = EmbedHook::on(LISTENS.1, move |_, _| {
        if let Some(forget) = forget.lock().unwrap().take() {
            forget();
        }
    });
    let caller = user_turn_value(world.root(), "owner-a", "job");
    let authority = JobAuthority::from_host(
        world.host.as_ref(),
        JobName::LightDream,
        &"agent".parse().unwrap(),
        serde_json::from_value(caller["principal"].clone()).unwrap(),
        serde_json::from_value(json!({"origin":"cron","background":true})).unwrap(),
        crate::context::RouteVocabulary::shared(),
    )
    .unwrap()
    .with_private_diary();
    let options: RunOptions = serde_json::from_value(json!({"trigger":"harness"})).unwrap();
    let run = world
        .engine
        .run_authorized_job(authority, options, &Cancel::never());
    assert_ne!(run.unwrap().outcome, JobOutcome::Completed);
    assert!(dreams(world.root()).is_empty());
    let diary = text(&world.diary(true));
    assert!(!diary.contains(LISTENS.1), "{diary}");
    assert_eq!(diary.matches(GONE).count(), 1);
    world.engine.close(None).unwrap();
}

/// A diary that is switched off, or a dream without a narrative, is no failure of the run, for which the
/// Core takes `written: false`.
#[test]
fn a_dream_without_an_entry_by_setting_reports_no_failed_diary() {
    for (job, narrative, reason) in [
        (
            JobName::LightDream,
            json!({"diary":false}),
            "diary_disabled",
        ),
        (JobName::RemDream, json!({"diary":false}), "diary_disabled"),
        (
            JobName::RemDream,
            json!({"enabled":false}),
            "diary_not_requested",
        ),
    ] {
        let world = world("Preiselbeerspeicher", false);
        let mut config = serde_json::to_value(world.host.config()).unwrap();
        config["dreaming"]["narrative"] = narrative;
        world
            .host
            .set_config(serde_json::from_value(config).unwrap());
        if job == JobName::RemDream {
            world.later(7 * DAY);
        }
        let run = world.run_into(job, true);
        assert_eq!(run.outcome, JobOutcome::Completed, "{job}: {run:?}");
        assert_eq!(run.reason.as_deref(), Some(reason), "{job}");
        assert!(run.diary.is_none(), "{job}: {:?}", run.diary);
        assert_eq!(diaries(world.root()), [""; 0], "{job}");
        world.engine.close(None).unwrap();
    }
}

#[path = "engine_diary_confidential_tests.rs"]
mod confidential;
#[path = "engine_forget_move_tests.rs"]
mod moved;
