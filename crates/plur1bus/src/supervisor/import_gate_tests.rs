//! Direct callers must obey maintenance admission even after bypassing the RPC pre-dispatch check.
use super::*;

// Independent homes still share the process-wide extension writer. Only the
// fixtures entering queue() need to agree on who owns it during each test.
static QUEUE_TEST: Mutex<()> = Mutex::new(());

fn fixture() -> (tempfile::TempDir, Layout, Arc<Shared>) {
    let temp = tempfile::tempdir().unwrap();
    let layout = Layout::new(temp.path().to_path_buf());
    let shared = Arc::new(Shared {
        state: Mutex::new(test_state()),
        maintenance: Default::default(),
        wake: Default::default(),
        config: Mutex::new(config::initial(&layout)),
        log: Log::none(),
        subscribers: Default::default(),
        out_logs: Default::default(),
    });
    (temp, layout, shared)
}

#[test]
fn an_idle_metadata_reader_does_not_report_import_maintenance() {
    let (_temp, _layout, shared) = fixture();
    let idle = relock(&shared.maintenance);
    let (send, receive) = std::sync::mpsc::channel();
    let reader = {
        let shared = shared.clone();
        std::thread::spawn(move || send.send(imports::busy(&shared)).unwrap())
    };
    let early = receive.recv_timeout(Duration::from_millis(50));
    drop(idle);
    let busy = early.unwrap_or_else(|_| receive.recv_timeout(Duration::from_secs(2)).unwrap());
    reader.join().unwrap();
    assert!(
        !busy,
        "idle maintenance metadata contention is not an admitted import"
    );
}

#[test]
fn a_public_config_writer_waits_for_idle_metadata_without_a_false_busy_refusal() {
    let (_temp, layout, shared) = fixture();
    let idle = relock(&shared.maintenance);
    let (send, receive) = std::sync::mpsc::channel();
    let writer = {
        let shared = shared.clone();
        let layout = layout.clone();
        std::thread::spawn(move || {
            send.send(config::set(
                &shared,
                &layout,
                vec![("supervisor.graceMs".into(), json!(15000))],
                None,
                false,
            ))
            .unwrap();
        })
    };
    let early = receive.recv_timeout(Duration::from_millis(50));
    drop(idle);
    let result = early.unwrap_or_else(|_| receive.recv_timeout(Duration::from_secs(2)).unwrap());
    writer.join().unwrap();
    assert!(
        result.is_ok(),
        "idle metadata must not refuse a valid configuration: {result:?}"
    );
    assert!(layout.config_path().exists());
}

#[test]
fn public_config_writer_rechecks_the_reservation_under_its_write_lock() {
    let (_temp, layout, shared) = fixture();
    relock(&shared.maintenance).preparing = true;
    let before = relock(&shared.config).revision.clone();
    let result = config::set(
        &shared,
        &layout,
        vec![("supervisor.graceMs".into(), json!(15000))],
        None,
        false,
    );
    assert_eq!(result, Err(config::SetError::MaintenanceBusy));
    assert_eq!(relock(&shared.config).revision, before);
    assert!(
        !layout.config_path().exists(),
        "late public writer must create no configuration file"
    );
    assert!(
        !layout.audit_log().exists(),
        "refused writer must emit no successful-write audit"
    );
}

#[test]
fn late_module_control_cannot_enqueue_behind_an_import_reservation() {
    let (_temp, _layout, shared) = fixture();
    relock(&shared.maintenance).preparing = true;
    let result = modules::push_module_op(
        &shared,
        "fixture",
        ModuleVerb::Start,
        Duration::from_secs(1),
    );
    let error = result
        .err()
        .expect("maintenance must reject a late module operation");
    assert_eq!(error.error, "E_CONFLICT");
    assert_eq!(error.reason.as_deref(), Some("busy"));
    assert!(
        shared.lock().module_ops.is_empty(),
        "no operation may run after the cold snapshot"
    );
}

/// A Rust engine slot does not replace the same live preflight proof required on either engine.
#[test]
fn an_engine_slot_does_not_bypass_the_import_preflight() {
    let _serial = relock(&QUEUE_TEST);
    let (_temp, layout, shared) = fixture();
    {
        let mut state = shared.lock();
        state.no_core = false;
        state.slots.push(Slot::new(Role::engine(), 1.0));
    }
    let attempt = || {
        import_admission::queue(
            &shared,
            &layout,
            "admin.import.apply",
            &json!({
                "planId": "00000000-0000-4000-8000-000000000001",
                "preflightId": "00000000-0000-4000-8000-000000000002",
            }),
            None,
            None,
        )
    };
    {
        let _writer = crate::ext::try_mutation().unwrap();
        let busy = attempt().expect_err("an active extension writer must block admission");
        assert_eq!(busy.code, "E_CONFLICT");
        assert_eq!(busy.reason, Some("busy"));
        assert!(!imports::busy(&shared));
    }
    let error = attempt().expect_err("no maintenance without a genuine preflight");
    assert_eq!(error.code, "E_NOT_FOUND");
    assert!(!imports::busy(&shared), "nothing was reserved");
}

#[test]
fn an_issued_import_ticket_cannot_stop_core_after_a_rejected_capture_edit() {
    let _serial = relock(&QUEUE_TEST);
    use super::import_records as records;
    let catalog: std::collections::BTreeMap<String, Value> = serde_json::from_str(include_str!(
        "../../../../packages/core/src/import/source-catalog.json"
    ))
    .unwrap();
    let family = catalog.keys().next().unwrap();
    for (edit, refused) in [
        (
            Some(r#"{"schemaVersion":1,"engine":{"captureChunkingJev":{"apiKey":null}}}"#),
            true,
        ),
        (
            Some(
                r#"{"schemaVersion":1,"engine":{"captureChunkingJev":{"apiKey":{}}},"eng\u0069ne":{}}"#,
            ),
            true,
        ),
        (Some(r#"{"schemaVersion":-1}"#), false),
        (None, false),
    ] {
        let (_temp, layout, shared) = fixture();
        shared.lock().no_core = false;
        let revision = relock(&shared.config).revision.clone().unwrap();
        let now = now_ms();
        let plans = records::directory(&layout, &["imports", "plans"]).unwrap();
        let tickets = records::directory(&layout, &["imports", "preflight"]).unwrap();
        let plan = uuid::Uuid::new_v4().to_string();
        let run = uuid::Uuid::new_v4().to_string();
        let ticket = uuid::Uuid::new_v4().to_string();
        let ticket_path = tickets.join(format!("{ticket}.json"));
        records::write(
            &layout,
            &plans.join(format!("{plan}.json")),
            &json!({
                "schema": "import.plan/1", "id": plan, "runId": run, "ownerId": "local-owner",
                "sourceType": family, "sourceSha256": "a".repeat(64), "configRevision": revision,
                "createdAt": iso8601(now - 1000), "expiresAt": iso8601(now + 60_000), "options": {}
            }),
        )
        .unwrap();
        let (_, digest) = records::plan(&layout, &plan).unwrap();
        records::write(
            &layout,
            &ticket_path,
            &json!({
                "schema": "import.preflight/1", "id": ticket, "planId": plan, "runId": run,
                "ownerId": "local-owner", "operation": "apply", "planSha256": digest,
                "sourceSha256": "a".repeat(64), "targetSha256": "b".repeat(64),
                "createdAt": iso8601(now - 1000), "expiresAt": iso8601(now + 60_000)
            }),
        )
        .unwrap();
        if let Some(text) = edit {
            std::fs::write(layout.config_path(), text).unwrap();
            config::poll_file(&shared, &layout);
            let current = relock(&shared.config);
            assert!(current.rejected.is_some());
            assert_eq!(current.revision.as_ref(), Some(&revision));
        }
        let result = import_admission::queue(
            &shared,
            &layout,
            "admin.import.apply",
            &json!({"planId":plan, "preflightId":ticket}),
            None,
            None,
        );
        assert!(
            !ticket_path.exists(),
            "an authenticated one-use ticket stays consumed"
        );
        if refused {
            let error =
                result.expect_err("known capture rejection must precede the maintenance stop");
            assert_eq!(error.code, "E_CONFIG_INVALID");
            assert_eq!(error.reason, Some("config-invalid"));
            assert_eq!(error.message, plur1bus_config::INLINE_CAPTURE_PATH);
            assert!(error.data.is_null());
            assert!(!imports::busy(&shared));
            assert!(!layout.home.join("imports").join(&run).exists());
            assert_eq!(
                std::fs::read_to_string(layout.config_path()).unwrap(),
                edit.unwrap()
            );
        } else {
            assert_eq!(result.unwrap()["state"], "queued");
        }
    }
}

/// RE-D172 (B7): while an import maintenance holds the home, the supervisor starts no Rust engine (it starts once the
/// maintenance is over).
#[test]
fn no_engine_slot_is_added_while_import_maintenance_holds_the_home() {
    let (_temp, layout, shared) = fixture();
    shared.lock().no_core = false;
    std::fs::write(
        layout.config_path(),
        r#"{"schemaVersion":1,"engine":{"implementation":"rust"}}"#,
    )
    .unwrap();
    relock(&shared.maintenance).preparing = true;
    let mut monitors = Monitors::new();
    reconcile_engine(&shared, &layout, &mut monitors);
    assert!(shared.lock().slot("engine").is_none());
    assert!(monitors.is_empty());
}
