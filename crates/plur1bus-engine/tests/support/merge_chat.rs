//! RS2-7c: a fact is folded into a stored card only in the chat that card was certainly made in.
//!
//! R-RS27-2 replaces the part of R-Ü9-6 that these cases used to hold: two cards without a binding
//! merged, and a table with only the ten older plugin columns was not asked at all.
use super::*;

/// The chat of the fixture's request, as the engine writes it.
const HERE: &str = "agent:alpha:telegram:fixture:direct:fixture";
const REFUSED: &str = "native-merge-chat-binding-mismatch";
const LEVEL: [&str; 2] = ["sensitivity", "sensitivitySource"];

#[derive(Clone, Copy, Debug)]
enum Table {
    /// Of the engine: three columns, NULL in the cards from before them.
    Own,
    /// Extended by a plugin from 7.21.2 on.
    Older,
    /// Extended by a plugin from 7.25 on.
    Newer,
}
const TABLES: [Table; 3] = [Table::Own, Table::Older, Table::Newer];

fn columns(table: Table, dir: &Path, set: &[(&str, &str)]) {
    match table {
        Table::Own => plugin_binding::own_columns(dir),
        Table::Older => plugin_binding::older_columns_with_session(dir, SOURCE, ""),
        Table::Newer => plugin_binding::lock_with_bindings(dir, &[]),
    }
    plugin_binding::set_columns(dir, SOURCE, set);
}
fn on(table: Table, set: &[(&str, &str)]) -> (Fixture, Arc<Store>, PathBuf) {
    plugin_setup(|dir| columns(table, dir, set))
}
fn key_and_level(dir: &Path, id: &str) -> [String; 3] {
    let [a, b] = LEVEL;
    plugin_binding::columns_of(dir, id, ["sessionKey", a, b])
        // A new card never holds NULL.
        .map(Option::unwrap)
}
fn receipts(f: &Fixture) -> usize {
    let mut found = 0;
    for dir in std::fs::read_dir(f.base.root.path().join("neo/workspaces")).unwrap() {
        for entry in std::fs::read_dir(dir.unwrap().path()).unwrap() {
            let name = entry.unwrap().file_name();
            found += usize::from(name.to_string_lossy().starts_with("native-durable-merge-"));
        }
    }
    found
}

#[test]
fn rs2_7c_a_card_of_this_chat_merges_and_the_replacement_stays_in_it() {
    for table in TABLES {
        let (f, store, dir) = on(table, &[("sessionKey", HERE)]);
        let result = run(&f, &Cancel::never()).unwrap().unwrap();
        assert!(store.get(SOURCE).unwrap().is_none());
        let row = store.get(&result.replacement_id).unwrap().unwrap();
        assert_eq!(row.text, "A synthetic decision with additional context");
        assert_eq!(
            key_and_level(&dir, &row.id),
            [HERE, "", ""],
            "{table:?}: the chat, and no judgment about another text"
        );
    }
}

/// Another chat, a chat that cannot be told and a card from before the columns: a refusal before any
/// inference, and nothing is written, not even a receipt.
#[test]
fn rs2_7c_a_card_of_another_or_an_unknown_chat_is_never_merged() {
    for table in TABLES {
        let mut cards: Vec<Vec<(&str, &str)>> = [
            "agent:alpha:telegram:fixture:direct:other",
            "agent:alpha:telegram:other:direct:fixture",
            "agent:alpha:telegram:direct:fixture",
            "agent:alpha:telegram:group:fixture",
            "no chat",
            "",
        ]
        .into_iter()
        .map(|key| vec![("sessionKey", key)])
        .collect();
        // Columns that contradict each other, and nothing said at all: NULL in the engine's own table.
        cards.push(vec![("sessionKey", HERE), ("origin", "group")]);
        cards.push(Vec::new());
        for set in cards {
            let case = format!("{table:?} {set:?}");
            let (f, _store, dir) = on(table, &set);
            let before = plugin_binding::contents(&dir);
            match run(&f, &Cancel::never()) {
                Err(EngineError::NotAvailable { reason }) => assert_eq!(reason, REFUSED, "{case}"),
                other => panic!("{case}: {other:?}"),
            }
            assert_eq!(f.host.calls.load(Ordering::SeqCst), 0, "{case}");
            assert_eq!(f.embed.calls.load(Ordering::SeqCst), 0, "{case}");
            assert_eq!(plugin_binding::contents(&dir), before, "{case}");
            assert_eq!(receipts(&f), 0, "{case}");
        }
    }
}

/// The model is asked in between. The chat is looked at again before anything is written.
#[test]
fn rs2_7c_a_card_that_leaves_the_chat_during_the_decision_is_not_merged() {
    let (f, _store, dir) = on(Table::Own, &[("sessionKey", HERE)]);
    let moved = dir.clone();
    *f.host.effect.lock().unwrap() = Some(Arc::new(move || {
        let dir = moved.clone();
        // The engine waits for this answer on a thread that may run a runtime of its own.
        std::thread::spawn(move || {
            plugin_binding::set_columns(&dir, SOURCE, &[("sessionKey", "")]);
        })
        .join()
        .unwrap();
    }));
    match run(&f, &Cancel::never()) {
        Err(EngineError::NotAvailable { reason }) => assert_eq!(reason, REFUSED),
        other => panic!("{other:?}"),
    }
    assert_eq!(f.host.calls.load(Ordering::SeqCst), 1);
    assert_eq!(receipts(&f), 0);
}

/// A confidential card, and one whose level cannot be read, make a card that says the same. A milder
/// level was given to another text and is left out.
#[test]
fn rs2_7c_the_replacement_keeps_a_strict_level_and_no_other() {
    for table in TABLES {
        for (level, source, kept) in [
            ("confidential", "rules", true),
            ("confidential", "llm", true),
            ("private", "rules", true),
            ("banal", "somebody", true),
            ("banal", "llm", false),
            ("personal", "llm", false),
        ] {
            let set = [("sessionKey", HERE), (LEVEL[0], level), (LEVEL[1], source)];
            let (f, _store, dir) = on(table, &set);
            let result = run(&f, &Cancel::never()).unwrap().unwrap();
            let expected = if kept {
                [HERE, level, source]
            } else {
                [HERE, "", ""]
            };
            assert_eq!(
                key_and_level(&dir, &result.replacement_id),
                expected,
                "{table:?}"
            );
        }
    }
}

/// A merge that was begun before the chat was asked is finished, whatever its card says: an open receipt
/// stops every later merge. Its card names the chat only if it is the same one for certain.
#[test]
fn rs2_7c_a_merge_begun_before_the_chat_was_asked_is_finished() {
    let other = "agent:alpha:telegram:fixture:direct:other";
    for stop in ["prepared", "archived"] {
        for (set, expected) in [
            (vec![], ["", "", ""]),
            (vec![("sessionKey", other)], ["", "", ""]),
            (vec![("sessionKey", HERE)], [HERE, "", ""]),
            (
                vec![(LEVEL[0], "confidential"), (LEVEL[1], "rules")],
                ["", "confidential", "rules"],
            ),
            (
                vec![("sessionKey", other), (LEVEL[0], "secret")],
                ["", "secret", ""],
            ),
        ] {
            // The table has no origin column yet, so nobody was asked.
            let mut f = setup();
            f.merge = f.merge.with_observer(Arc::new(move |stage| {
                if stage == stop {
                    Err(StoreError::Unavailable.into())
                } else {
                    Ok(())
                }
            }));
            assert!(run(&f, &Cancel::never()).is_err());
            assert_eq!(receipts(&f), 1);
            let (f, store, dir) = changed(f, |dir| columns(Table::Own, dir, &set));
            assert_eq!(f.merge.recover_pending(&Cancel::never()).unwrap(), 1);
            assert_eq!(f.merge.recover_pending(&Cancel::never()).unwrap(), 0);
            assert!(store.get(SOURCE).unwrap().is_none(), "{set:?}");
            let rows = store
                .scan(&plur1bus_engine::store::RowFilter::default(), 10)
                .unwrap();
            let made = rows
                .iter()
                .find(|row| row.text == "A synthetic decision with additional context")
                .unwrap();
            assert_eq!(key_and_level(&dir, &made.id), expected, "{stop} {set:?}");
        }
    }
}

/// Without any origin column nothing is known about any card of the table, and it merges as before.
#[test]
fn rs2_7c_a_table_without_origin_columns_merges_as_before() {
    let f = setup();
    assert!(run(&f, &Cancel::never()).unwrap().is_some());
    assert!(f.base.store.get(SOURCE).unwrap().is_none());
}

/// A fact that is stored as a card of its own names the chat of its request, as after a capture.
#[test]
fn rs2_7c_a_fact_stored_separately_names_its_chat() {
    for table in TABLES {
        let (f, store, dir) = on(table, &[]);
        store
            .delete(&[SOURCE, "00000000-0000-4000-8000-000000000002"])
            .unwrap();
        let (principal, agent) = (&f.base.principal, &f.base.agent);
        let never = Cancel::never();
        let params =
            parse_json(r#"{"text":"A synthetic decision","category":"decision"}"#).unwrap();
        let plan = f
            .merge
            .select_normal(&params, principal, agent, &never)
            .unwrap();
        let id = uuid::Uuid::new_v4();
        f.merge
            .store_selected(&plan, id, principal, agent, &never)
            .unwrap();
        assert_eq!(
            key_and_level(&dir, &id.to_string()),
            [HERE, "banal", "rules"],
            "{table:?}"
        );
    }
}

fn selected(f: &Fixture, text: &str) -> plur1bus_engine::ops::durable_merge::NormalCandidatePlan {
    let params = json!({"text":text,"category":"decision","ttl":"session"}).to_string();
    let params = parse_json(&params).unwrap();
    let (principal, agent) = (&f.base.principal, &f.base.agent);
    f.merge
        .select_normal(&params, principal, agent, &Cancel::never())
        .unwrap()
}

/// RS2-7d: a stored card with the same text is a duplicate unless it was certainly made in another chat.
/// Then the fact becomes a card of its own.
#[test]
fn rs2_7d_a_card_of_another_chat_is_no_duplicate() {
    use plur1bus_engine::ops::durable_merge::NormalCandidateKind;
    let other = "agent:alpha:telegram:fixture:direct:other";
    for (table, key, duplicate) in [
        (Table::Own, Some(HERE), true),
        (Table::Own, Some(""), true),
        (Table::Own, None, true),
        (Table::Own, Some(other), false),
        (Table::Older, Some(other), false),
        (
            Table::Newer,
            Some("agent:alpha:telegram:group:fixture"),
            false,
        ),
    ] {
        let set = key.map(|key| ("sessionKey", key));
        let (f, store, _dir) = on(table, set.as_slice());
        let plan = selected(&f, "A synthetic decision");
        let found =
            matches!(plan.kind(), NormalCandidateKind::Duplicate { id, .. } if id == SOURCE);
        assert_eq!(found, duplicate, "{table:?} {key:?}: {:?}", plan.kind());
        if !duplicate {
            assert_eq!(plan.kind(), &NormalCandidateKind::Separate);
            let (principal, agent) = (&f.base.principal, &f.base.agent);
            let id = uuid::Uuid::new_v4();
            f.merge
                .store_selected(&plan, id, principal, agent, &Cancel::never())
                .unwrap();
            assert!(store.get(SOURCE).unwrap().is_some());
            assert!(store.get(&id.to_string()).unwrap().is_some());
        }
    }
}

/// RS2-7d: only a card that RS2-7c would let the fact into is proposed for a merge, also where another
/// one is as near.
#[test]
fn rs2_7d_only_a_card_of_this_chat_is_proposed_for_a_merge() {
    use plur1bus_engine::ops::durable_merge::NormalCandidateKind;
    for (key, merges) in [(Some(HERE), true), (Some(""), false), (None, false)] {
        let set = key.map(|key| ("sessionKey", key));
        let (f, _store, _dir) = on(Table::Own, set.as_slice());
        // Near enough for a merge, too far for a duplicate.
        *f.embed.vector.lock().unwrap() = vec![0.8, 0.6, 0., 0.];
        let plan = selected(&f, "What was decided today");
        let expected = matches!(plan.kind(), NormalCandidateKind::Merge { id, .. } if id == SOURCE);
        assert_eq!(expected, merges, "{key:?}: {:?}", plan.kind());
        if !merges {
            assert_eq!(plan.kind(), &NormalCandidateKind::Separate, "{key:?}");
        }
    }
}

/// Ü96: with `exact` only a card of this very chat stands for the fact, and only if it says all of it. A nearness of vectors is no
/// reason to ask a model.
#[test]
fn with_exact_only_the_same_card_of_this_chat_is_a_duplicate() {
    use plur1bus_engine::ops::durable_merge::NormalCandidateKind;
    type Edit = fn(&mut MemoryRow);
    let nothing: Edit = |_| {};
    let other = "agent:alpha:telegram:fixture:direct:other";
    let cases: [(&str, Option<&str>, Edit, bool); 12] = [
        ("here", Some(HERE), nothing, true),
        ("unknown chat", Some(""), nothing, false),
        ("old card", None, nothing, false),
        ("other chat", Some(other), nothing, false),
        (
            "a line more",
            Some(HERE),
            |row| row.text.push_str("\r\n"),
            false,
        ),
        (
            "role",
            Some(HERE),
            |row| row.source_message_role = "user".into(),
            false,
        ),
        (
            "source",
            Some(HERE),
            |row| row.source_url = "https://example.org/a".into(),
            false,
        ),
        (
            "evidence",
            Some(HERE),
            |row| row.evidence_quote = "Somebody said so".into(),
            false,
        ),
        (
            "origin",
            Some(HERE),
            |row| row.origin = "group".into(),
            false,
        ),
        (
            "lifetime",
            Some(HERE),
            |row| row.expires_at = 0.into(),
            false,
        ),
        (
            "validity",
            Some(HERE),
            |row| row.valid_from = 1.into(),
            false,
        ),
        (
            "disputed",
            Some(HERE),
            |row| row.epistemic_status = "disputed".into(),
            false,
        ),
    ];
    for (case, key, edit, duplicate) in cases {
        let f = setup();
        f.host.config.lock().unwrap()["merging"]["policy"] = "exact".into();
        let mut source = f.base.store.get(SOURCE).unwrap().unwrap();
        // As the fact itself would be stored.
        source.origin = "dm".into();
        edit(&mut source);
        f.base.store.upsert(&[source]).unwrap();
        let set = key.map(|key| ("sessionKey", key));
        let (f, _store, _dir) = changed(f, |dir| columns(Table::Own, dir, set.as_slice()));
        let plan = selected(&f, "A synthetic decision");
        let found =
            matches!(plan.kind(), NormalCandidateKind::Duplicate { id, .. } if id == SOURCE);
        assert_eq!(found, duplicate, "{case}: {:?}", plan.kind());
        if !duplicate {
            assert_eq!(plan.kind(), &NormalCandidateKind::Separate, "{case}");
        }
        assert_eq!(f.host.calls.load(Ordering::SeqCst), 0, "{case}");
        // Near enough for a merge, and still nothing to ask about.
        *f.embed.vector.lock().unwrap() = vec![0.8, 0.6, 0., 0.];
        let plan = selected(&f, "What was decided today");
        assert_eq!(plan.kind(), &NormalCandidateKind::Separate, "{case}");
    }
}
