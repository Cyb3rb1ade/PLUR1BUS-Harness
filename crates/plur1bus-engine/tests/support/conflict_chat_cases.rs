//! RS2-7c: a conflict is resolved into one card only if both cards were certainly made in one chat.
use super::*;

const COLUMNS: [&str; 3] = ["sessionKey", "sensitivity", "sensitivitySource"];

/// The fixture on a table of the engine, with these columns set; what is not set stays NULL.
fn own_table(new: &[(&str, &str)], existing: &[(&str, &str)]) -> Fixture {
    own(setup_on(|dir| {
        plugin_binding::own_columns(dir);
        plugin_binding::set_columns(dir, NEW_ID, new);
        plugin_binding::set_columns(dir, EXISTING_ID, existing);
    }))
}
fn prepare(f: &Fixture) -> Result<plur1bus_engine::ops::conflicts::ApplicationPlan, EngineError> {
    let proposal = propose(f);
    f.ledger.prepare_application(
        &request(f, &proposal),
        &f.principal,
        &f.agent,
        &Cancel::never(),
    )
}
fn columns(f: &Fixture, id: &str) -> [String; 3] {
    plugin_binding::columns_of(&table(f), id, COLUMNS)
        // A new card never holds NULL.
        .map(Option::unwrap)
}

/// The new card is a version of the existing one: it stays in their chat, wherever it was confirmed,
/// and keeps a strict level of either card.
#[test]
fn rs2_7c_a_resolved_conflict_stays_in_the_chat_of_its_cards() {
    for (new, existing, level) in [
        (["banal", "llm"], ["banal", "llm"], ["", ""]),
        (
            ["confidential", "rules"],
            ["banal", "llm"],
            ["confidential", "rules"],
        ),
        (["", ""], ["secret", "llm"], ["secret", "llm"]),
        // What a model found goes before what the other card is only suspected of.
        (
            ["confidential", "llm"],
            ["confidential", ""],
            ["confidential", "llm"],
        ),
    ] {
        let set = |[level, source]: [&'static str; 2]| {
            [
                ("sessionKey", HERE),
                ("sensitivity", level),
                ("sensitivitySource", source),
            ]
        };
        let f = own_table(&set(new), &set(existing));
        let plan = prepare(&f).unwrap();
        let verifier = authorize(&plan);
        let proof = uuid::Uuid::new_v4().to_string();
        let auth = ApplicationAuthorization {
            verifier: &verifier,
            proof: &proof,
        };
        let applied = f
            .ledger
            .apply_application(&plan, Some(&auth), &f.principal, &f.agent, &Cancel::never())
            .unwrap();
        assert_eq!(columns(&f, &applied.new_id), [HERE, level[0], level[1]]);
    }
}

/// Two chats, one unknown, both unknown and two cards from before the columns: refused, and neither the
/// table nor the receipts change.
#[test]
fn rs2_7c_cards_that_are_not_certainly_of_one_chat_stay_two() {
    let key = |key: &'static str| vec![("sessionKey", key)];
    let short = "agent:alpha:telegram:direct:here";
    for (new, existing) in [
        (key(HERE), key(THERE)),
        (key(HERE), key("")),
        (key(""), key(HERE)),
        (key(HERE), vec![]),
        (key(""), key("")),
        (key("no chat"), key("no chat")),
        // Without its bot account a direct chat is nobody's in particular.
        (key(short), key(short)),
        (vec![], vec![]),
        (key(HERE), vec![("sessionKey", HERE), ("origin", "group")]),
    ] {
        let f = own_table(&new, &existing);
        let before = plugin_binding::contents(&table(&f));
        assert_binding_refusal(prepare(&f).map(drop));
        assert_eq!(
            plugin_binding::contents(&table(&f)),
            before,
            "{new:?} {existing:?}"
        );
    }
}

/// A plugin table from before the six newer columns is asked too.
#[test]
fn rs2_7c_a_table_with_the_ten_older_columns_is_asked() {
    for (existing, merges) in [(HERE, true), (THERE, false), ("", false)] {
        let f = own(setup_on(|dir| {
            plugin_binding::older_columns_with_session(dir, NEW_ID, HERE);
            plugin_binding::set_columns(dir, EXISTING_ID, &[("sessionKey", existing)]);
        }));
        let plan = prepare(&f).map(drop);
        if merges {
            plan.unwrap();
        } else {
            assert_binding_refusal(plan);
        }
    }
}

/// An application that was confirmed before the chat was asked is finished, and the ledger is free for
/// the next one. The new card names no chat and keeps the strictest level of the two.
#[cfg(feature = "testkit")]
#[test]
fn rs2_7c_an_application_confirmed_before_the_chat_was_asked_is_finished() {
    for (new, existing, expected) in [
        (vec![], vec![], ["", "", ""]),
        (
            vec![("sessionKey", HERE)],
            vec![("sessionKey", THERE)],
            ["", "", ""],
        ),
        (
            vec![("sessionKey", HERE)],
            vec![("sessionKey", HERE)],
            [HERE, "", ""],
        ),
        (
            vec![("sensitivity", "confidential")],
            vec![("sensitivity", "banal"), ("sensitivitySource", "llm")],
            ["", "confidential", ""],
        ),
        (
            vec![],
            vec![("sensitivity", "banal"), ("sensitivitySource", "somebody")],
            ["", "banal", "somebody"],
        ),
    ] {
        let (f, successor) = recovery_cases::pending_fixture();
        plugin_binding::own_columns(&table(&f));
        plugin_binding::set_columns(&table(&f), NEW_ID, &new);
        plugin_binding::set_columns(&table(&f), EXISTING_ID, &existing);
        let parts = recovery_cases::reopen(f.root.path(), true);
        let ledger = ConflictLedger::open(parts.reader, parts.journal).unwrap();
        assert_eq!(ledger.recover_applications(&Cancel::never()).unwrap(), 0);
        assert_eq!(columns(&f, &successor), expected, "{new:?} {existing:?}");
    }
}

#[cfg(feature = "testkit")]
struct Both([Arc<Store>; 2]);
#[cfg(feature = "testkit")]
impl ReadStores for Both {
    fn sources(&self, _: &RequestContext) -> Result<Vec<ReadSource>, StoreError> {
        let private = |store: &Arc<Store>| ReadSource {
            store: store.clone(),
            kind: SourceKind::Private,
            optional: false,
        };
        Ok(self.0.iter().map(private).collect())
    }
}
/// The fixture's ledger after a restart, with the new card in a second table, as in another namespace.
#[cfg(feature = "testkit")]
fn apart(f: &Fixture) -> recovery_cases::Reopened {
    let mut parts = recovery_cases::reopen(f.root.path(), true);
    let base = f.root.path().join("store");
    let identity = parts.store.identity().unwrap().clone();
    let other = Store::create(&f.root.path().join("legacy/alpha"), &identity, 4).unwrap();
    other
        .upsert(std::slice::from_ref(&f.request.new.row))
        .unwrap();
    parts.store.delete(&[NEW_ID]).unwrap();
    parts.reader = Arc::new(MemoryReader::new(
        Arc::new(OperationContext::new(parts.host.clone())),
        Arc::new(Both([parts.store.clone(), Arc::new(other)])),
        Arc::new(Embed(identity)),
        base,
    ));
    parts
}

/// The other table is not asked: a card that lies there is of an unknown chat. An application begun
/// before that mattered is finished, and as nobody looked at the level of that card, the new one counts
/// as confidential.
#[cfg(feature = "testkit")]
#[test]
fn rs2_7c_a_card_of_another_table_is_of_an_unknown_chat() {
    let f = own_table(&[("sessionKey", HERE)], &[("sessionKey", HERE)]);
    let proposal = propose(&f);
    let parts = apart(&f);
    let before = plugin_binding::contents(&table(&f));
    let ledger = ConflictLedger::open(parts.reader, parts.journal).unwrap();
    let asked = ledger.prepare_application(
        &request(&f, &proposal),
        &f.principal,
        &f.agent,
        &Cancel::never(),
    );
    assert_binding_refusal(asked.map(drop));
    assert_eq!(plugin_binding::contents(&table(&f)), before);

    let (f, successor) = recovery_cases::pending_fixture();
    plugin_binding::own_columns(&table(&f));
    let parts = apart(&f);
    ConflictLedger::open(parts.reader, parts.journal).unwrap();
    assert_eq!(columns(&f, &successor), ["", "confidential", ""]);
}
