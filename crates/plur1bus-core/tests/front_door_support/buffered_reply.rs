//! In-memory delivery check for the fake legacy peer.

use super::*;

// Model a buffered transport whose Write::flush leaves the final frame pending
// until Accepted::drain. A disconnect discards any bytes still in transit.
pub(crate) fn delivers_final_reply() {
    #[derive(Default)]
    struct Wire {
        pending: Vec<u8>,
        delivered: Vec<u8>,
        drains: usize,
        closed: bool,
    }
    struct Buffered(Arc<Mutex<Wire>>);
    impl Write for Buffered {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            let mut wire = self.0.lock().unwrap();
            assert!(!wire.closed);
            wire.pending.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let legacy = Arc::new(Legacy {
        home: PathBuf::new(),
        instance: String::new(),
        owner: "example".into(),
        api: String::new(),
        link: "fixture".into(),
        subs: Mutex::new(HashMap::new()),
        next: AtomicU64::new(1),
        closers: Mutex::new(Vec::new()),
    });
    let frame = json!({"frontDoor": {"token": legacy.link, "caller": "owner"}});
    let mut wrong_caller = frame.clone();
    wrong_caller["token"] = json!(legacy.owner);
    wrong_caller["frontDoor"]["caller"] = json!("other");
    for (params, reason) in [
        (json!({}), "front-door-link"),
        (frame, "client-token"),
        (wrong_caller, "front-door-link"),
    ] {
        let wire = Arc::new(Mutex::new(Wire::default()));
        let on_drain = wire.clone();
        let on_close = wire.clone();
        let request = json!({"jsonrpc": "2.0", "id": 1, "method": "core.auth", "params": params});
        let connection = Accepted {
            reader: Box::new(std::io::Cursor::new(format!("{request}\n").into_bytes())),
            writer: Box::new(Buffered(wire.clone())),
            peer_pid: None,
            read_timeout: Box::new(|_| Ok(())),
            drain: Box::new(move || {
                let mut wire = on_drain.lock().unwrap();
                assert!(!wire.closed);
                let pending = std::mem::take(&mut wire.pending);
                wire.delivered.extend(pending);
                wire.drains += 1;
            }),
            closer: Arc::new(move || {
                let mut wire = on_close.lock().unwrap();
                wire.pending.clear();
                wire.closed = true;
            }),
        };
        serve(&legacy, connection, "", false);
        let wire = wire.lock().unwrap();
        assert!(wire.closed, "the test peer has to end the connection");
        assert_eq!(
            wire.drains, 1,
            "the last {reason} reply has to be drained once"
        );
        let reply: Value = serde_json::from_slice(&wire.delivered).unwrap();
        assert_eq!(reply["id"], 1);
        assert_eq!(reply["error"]["data"]["reason"], reason);
        assert_eq!(wire.delivered.last(), Some(&b'\n'));
    }
}
