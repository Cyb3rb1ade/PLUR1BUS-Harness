//! `repair` and `check` on the home of [`super`]: what is left of the file and the notes, and what
//! can be made of it.

use super::*;

/// One agent alone, two that share, and nobody has started a Core.
fn kept() -> Imported {
    let home = imported();
    home.apply(|| home.set(ALPHA, &home.old, &[BETA])).unwrap();
    home.apply(|| home.set(GAMMA, &home.directory(GAMMA), &[]))
        .unwrap();
    home
}

fn repair(from: Option<Believe>) -> Action {
    Action::Repair { from }
}

impl Imported {
    fn lose_file(&self) {
        fs::remove_file(self.base.join(KEYS)).unwrap();
    }

    fn write_note(&self, agent: &str, key: &str) {
        let note = json!({"schemaVersion":1, "agentId":agent, "workspaceKey":key});
        let path = self.base.join(format!("_workspace-keys/{agent}.json"));
        StateFile::store(&path, &note).unwrap();
    }

    fn damage_note(&self, agent: &str) {
        let path = self.base.join(format!("_workspace-keys/{agent}.json"));
        fs::write(path, "{").unwrap();
    }

    fn sorted(&self) -> Vec<(String, String, String, Vec<String>)> {
        let mut entries = self.entries();
        entries.sort();
        entries
    }

    fn all_served(&self) -> bool {
        KeyFile::load(&self.base).is_ok()
            && [ALPHA, BETA, GAMMA].iter().all(|agent| self.served(agent))
    }

    fn check(&self) -> Value {
        self.call(Action::Check, None, false).unwrap().value
    }

    /// Neither the directory of this test nor that of the plugin is in `text`.
    fn hides_paths(&self, text: &str) {
        let scratch = self.home.parent().unwrap().file_name().unwrap();
        let plain = with_plain_paths(text);
        for path in [scratch.to_str().unwrap(), "plugin/workspace"] {
            assert!(!plain.contains(path), "{text}");
        }
    }

    fn refusal(&self, from: Option<Believe>) -> Failure {
        let refused = self.call(repair(from), None, false).unwrap_err();
        self.hides_paths(&refused.message);
        refused
    }
}

/// The notes hold every key. Two that name the same one shared it, which the answer says, because the
/// question the CLI asks is made of it.
#[test]
fn a_lost_file_is_built_from_the_notes() {
    let home = kept();
    let before = home.sorted();
    home.lose_file();
    assert_eq!(home.check()["file"], "gone");
    let untouched = files_of(&home.home);

    let plan = home.call(repair(None), None, false).unwrap();
    assert_eq!(files_of(&home.home), untouched);
    assert_eq!(plan.value["changes"], true);
    assert_eq!(plan.value["agentId"], Value::Null);
    assert_eq!(plan.value["from"], "notes");
    let old = id_of(&home.old);
    assert_eq!(
        plan.value["kept"],
        json!([
            {"agentId":ALPHA, "key":old, "sharedWith":[BETA]},
            {"agentId":BETA, "key":old, "sharedWith":[ALPHA]},
            {"agentId":GAMMA, "key":id_of(&home.directory(GAMMA)), "sharedWith":[]},
        ])
    );
    let shares = format!("{ALPHA} shares the workspace with {BETA}");
    assert!(plan.human.contains(&shares), "{}", plan.human);
    home.hides_paths(&plan.human);
    home.hides_paths(&plan.value.to_string());

    let done = home.apply(|| repair(None)).unwrap();
    assert_eq!(done.value["applied"], true);
    assert_eq!(done.value["backedUp"], true);
    assert_eq!(home.sorted(), before);
    assert!(home.all_served());
    let again = home.apply(|| repair(None)).unwrap();
    assert_eq!(again.value["changes"], false);
}

/// Damaged text is as good as none. Text that only everybody may read, as after a copy by hand, still
/// says where a key comes from.
#[test]
fn a_file_the_engine_does_not_use_is_replaced() {
    let home = kept();
    let own = home.directory(GAMMA);
    home.write_entries(&[
        (ALPHA, &home.old, "import", &[BETA]),
        (BETA, &home.old, "import", &[ALPHA]),
        (GAMMA, &own, "recorded", &[]),
    ]);
    let good = fs::read(home.base.join(KEYS)).unwrap();
    let source = |home: &Imported| home.sorted()[2].2.clone();

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let path = home.base.join(KEYS);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(home.check()["file"], "unusable");
        let done = home.apply(|| repair(None)).unwrap();
        assert_eq!(done.value["from"], "file");
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(home.all_served());
        assert_eq!(source(&home), "recorded");
    }

    fs::write(home.base.join(KEYS), &good[..good.len() / 2]).unwrap();
    assert_eq!(home.check()["file"], "unusable");
    assert_eq!(
        home.refusal(Some(Believe::File)).reason,
        "workspace-keys-unreadable"
    );
    home.apply(|| repair(None)).unwrap();
    assert!(home.all_served());
    // The note does not say who wrote it.
    assert_eq!(source(&home), "import");
}

/// Whoever may write the file could have put an entry into it, so there a note has to agree.
#[cfg(unix)]
#[test]
fn an_entry_in_an_untrusted_file_needs_a_note_or_a_word() {
    use std::os::unix::fs::PermissionsExt;
    for believe in [Believe::File, Believe::Notes] {
        let home = kept();
        fs::remove_file(home.base.join(format!("_workspace-keys/{GAMMA}.json"))).unwrap();
        let mode = fs::Permissions::from_mode(0o666);
        fs::set_permissions(home.base.join(KEYS), mode).unwrap();
        let refused = home.refusal(None);
        assert_eq!(refused.reason, "workspace-keys-contradicted");
        assert!(refused.message.contains(GAMMA), "{}", refused.message);
        assert!(!refused.message.contains(ALPHA), "{}", refused.message);
        home.apply(|| repair(Some(believe))).unwrap();
        assert!(home.all_served());
        let kept = home.entries().iter().any(|entry| entry.0 == GAMMA);
        assert_eq!(kept, believe == Believe::File);
        assert_eq!(home.note(GAMMA).is_some(), kept);
    }
}

/// Only a person can say who is right; the same choice then finishes an interrupted repair.
#[test]
fn a_contradiction_needs_a_choice() {
    let own = |home: &Imported| home.directory(ALPHA);
    for believe in [Believe::File, Believe::Notes] {
        for entry_gone in [false, true] {
            let home = kept();
            home.write_note(ALPHA, &own(&home));
            if entry_gone {
                let hers = home.directory(GAMMA);
                home.write_entries(&[
                    (BETA, &home.old, "import", &[]),
                    (GAMMA, &hers, "import", &[]),
                ]);
            }
            assert_eq!(
                home.check()["refused"],
                json!([{"agentId":ALPHA, "reason":"contradicted"}])
            );
            let before = files_of(&home.home);
            let refused = home.refusal(None);
            assert_eq!(refused.reason, "workspace-keys-contradicted");
            assert!(refused.message.contains("--from notes"));
            assert_eq!(files_of(&home.home), before);

            let action = || repair(Some(believe));
            let plan = home.call(action(), None, false).unwrap();
            STOP_BEFORE_NOTES.set(true);
            let stopped = home.call(action(), Some(home.as_planned(&plan)), false);
            STOP_BEFORE_NOTES.set(false);
            assert_eq!(stopped.unwrap_err().reason, "workspace-keys-not-written");
            home.apply(action).unwrap();

            let kept = match (believe, entry_gone) {
                (Believe::Notes, _) => Some(own(&home)),
                (Believe::File, false) => Some(home.old.clone()),
                (Believe::File, true) => None,
            };
            assert_eq!(home.note(ALPHA), kept);
            let entries = home.entries();
            let entry = entries.iter().find(|entry| entry.0 == ALPHA);
            assert_eq!(entry.map(|entry| entry.1.clone()), kept);
            assert!(home.all_served(), "{believe:?} {entry_gone}");
        }
    }
}

/// Nobody can tell the key of an agent whose note is damaged and whose entry is gone. It is not
/// guessed: the others are served again, and this one once the operator has said which it is.
#[test]
fn an_agent_whose_key_nobody_can_tell_stays_refused() {
    let home = kept();
    home.damage_note(ALPHA);
    // With the entry there is no doubt.
    let done = home.apply(|| repair(None)).unwrap();
    assert_eq!(done.value["unknown"], json!([]));
    assert_eq!(home.note(ALPHA), Some(home.old.clone()));

    home.damage_note(ALPHA);
    home.lose_file();
    let done = home.apply(|| repair(None)).unwrap();
    assert_eq!(done.value["unknown"], json!([ALPHA]));
    assert!(done.human.contains(&format!("clear --agent {ALPHA}")));
    assert!(!home.served(ALPHA));
    assert!(home.served(BETA) && home.served(GAMMA));
    // Repairing again changes nothing about it, and there is a way out.
    let again = home.call(repair(None), None, false).unwrap();
    assert_eq!(again.value["changes"], false);
    assert_eq!(again.value["unknown"], json!([ALPHA]));
    home.apply(|| home.clear(ALPHA)).unwrap();
    home.apply(|| home.set(ALPHA, &home.old, &[BETA])).unwrap();
    assert!(home.all_served());
}

#[test]
fn without_a_file_and_without_a_note_there_is_nothing_to_repair_or_nothing_to_go_by() {
    let home = imported();
    for from in [None, Some(Believe::File), Some(Believe::Notes)] {
        let plan = home.call(repair(from), None, false).unwrap();
        assert_eq!(plan.value["changes"], false);
        assert!(plan.human.contains("nothing to repair"), "{}", plan.human);
    }
    fs::create_dir_all(home.base.join("control")).unwrap();
    fs::write(home.base.join(KEYS), "{").unwrap();
    let refused = home.refusal(None);
    assert_eq!(refused.reason, "workspace-keys-unreadable");
    assert!(refused.message.contains("backup"), "{}", refused.message);
}

/// The key of one agent is the directory of another. Everybody was refused, so the repair goes on, and
/// says who still is; `clear` then works again.
#[test]
fn a_repair_ends_where_the_other_commands_work_again() {
    let home = imported();
    home.write_note(ALPHA, &home.directory(BETA));
    fs::create_dir_all(home.base.join("control")).unwrap();
    let done = home.apply(|| repair(None)).unwrap();
    assert_eq!(done.value["refused"], json!([ALPHA, BETA]));
    assert!(done.human.contains("--share-with"), "{}", done.human);
    assert_eq!(home.check()["refused"][0]["reason"], "conflict");
    assert!(home.served(GAMMA));
    home.apply(|| home.clear(ALPHA)).unwrap();
    assert!(home.all_served());
}

/// A file that can be used is not replaced by notes that would shut somebody out.
#[test]
fn a_repair_shuts_nobody_out() {
    let home = kept();
    home.apply(|| home.clear(GAMMA)).unwrap();
    home.write_note(ALPHA, &home.directory(GAMMA));
    let refused = home.refusal(Some(Believe::Notes));
    assert_eq!(refused.reason, "workspace-key-conflict");
    assert!(refused.message.contains(GAMMA), "{}", refused.message);
    home.apply(|| repair(Some(Believe::File))).unwrap();
    assert!(home.all_served());
}

/// `set` does not take recall away from an agent that is served. One that is refused has none to lose,
/// so its own key is not kept from it; the answer says what to expect.
#[test]
fn a_repair_gives_a_key_back_whose_shared_cards_are_locked() {
    let home = kept();
    home.write_note(GAMMA, &home.old);
    let done = home.apply(|| repair(Some(Believe::Notes))).unwrap();
    assert_eq!(done.value["agents"][0]["agentId"], GAMMA);
    assert_eq!(done.value["agents"][0]["recallRefused"], true);
    assert_eq!(home.note(GAMMA), Some(home.old.clone()));
    assert!(home.all_served());
}

/// Off under either of the two keys is off under the one that is kept.
#[test]
fn a_repair_keeps_capture_switched_off() {
    let home = kept();
    let own = home.directory(ALPHA);
    let policy = PolicyStore::new(&home.base).unwrap();
    let gone = "workspace-dir:v1:/gone/before";
    policy
        .set(
            &json!({"agentId":ALPHA, "workspaceIdentity":gone, "enabled":false,
                "expectedRevision":0, "actorId":"fixture"}),
            1,
        )
        .unwrap();
    home.write_note(ALPHA, gone);
    let done = home.apply(|| repair(Some(Believe::File))).unwrap();
    assert_eq!(done.value["agents"][0]["captureStaysOff"], true);
    let asked = json!({"agentId":ALPHA, "workspaceIdentity":home.old, "directoryIdentity":own});
    assert_eq!(policy.get_effective(&asked).unwrap()["enabled"], false);
}

fn finding(agent: &str, category: &str) -> findings::Finding {
    findings::Finding {
        agent_id: agent.into(),
        category: category.into(),
        at: 1_796_083_200_000,
    }
}

/// The check is quick, names no path, and leaves out what is no longer so.
#[test]
fn the_check_says_what_is_wrong_now() {
    let home = imported();
    let nothing = json!({"file":"none", "refused":[], "findings":[], "moved":[]});
    assert_eq!(home.check(), nothing);
    let note = |agent: &str, category: &str| {
        let found = finding(agent, category);
        findings::replace(&home.base, &[agent.into()].into(), Some(found)).unwrap();
    };
    fs::create_dir_all(home.base.join("control")).unwrap();
    note(ALPHA, findings::EARLIER_KEY);
    note(BETA, findings::SEARCH_INCOMPLETE);
    note("agent-deleted", findings::EARLIER_KEY);
    note(GAMMA, "of-a-later-version");
    assert_eq!(
        home.check()["findings"],
        json!([
            finding(ALPHA, findings::EARLIER_KEY),
            finding(BETA, findings::SEARCH_INCOMPLETE)
        ])
    );

    // The command takes back what was said about the agents it changes.
    home.apply(|| home.set(ALPHA, &home.old, &[])).unwrap();
    let left = findings::load(&home.base);
    assert!(left.iter().all(|found| found.agent_id != ALPHA), "{left:?}");
    let state = home.check();
    assert_eq!(state["file"], "ok");
    assert_eq!(
        state["moved"],
        json!([{"agentId":ALPHA, "captureOnWithNode":false}])
    );
    home.hides_paths(&state.to_string());
    // A backup from before brings the finding back, but not the state.
    note(ALPHA, findings::EARLIER_KEY);
    note(BETA, findings::UNDER_DIRECTORY);
    assert_eq!(home.check()["findings"], json!([]));
    note(ALPHA, findings::UNDER_DIRECTORY);
    assert_eq!(home.check()["findings"][0]["agentId"], ALPHA);

    let policy = PolicyStore::new(&home.base).unwrap();
    let switch = |key: &str| {
        let switch = json!({"agentId":ALPHA, "workspaceIdentity":key, "enabled":false,
            "expectedRevision":0, "actorId":"fixture"});
        policy.set(&switch, 1).unwrap();
        home.check()["moved"][0]["captureOnWithNode"].clone()
    };
    assert_eq!(switch(&home.old), true);
    assert_eq!(switch(&home.directory(ALPHA)), false);

    home.lose_file();
    let mut gone = nothing;
    gone["file"] = "gone".into();
    assert_eq!(home.check(), gone);
}

#[test]
fn findings_that_cannot_be_read_count_as_none_and_are_replaced() {
    let home = imported();
    let path = home.base.join("control/workspace-keys-findings.json");
    let agents: BTreeSet<String> = [ALPHA.to_owned()].into();
    let old = json!({"schemaVersion":0, "findings":[finding(BETA, findings::EARLIER_KEY)]});
    for text in ["{", "[]", &old.to_string()] {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        assert_eq!(home.check()["findings"], json!([]));
        assert!(findings::speaks_of(&home.base, ALPHA));
        let found = finding(ALPHA, findings::NOT_RECORDED);
        findings::replace(&home.base, &agents, Some(found.clone())).unwrap();
        assert_eq!(findings::load(&home.base), [found]);
        findings::replace(&home.base, &agents, None).unwrap();
        assert!(!path.exists());
        assert!(!findings::speaks_of(&home.base, ALPHA));
    }
}
