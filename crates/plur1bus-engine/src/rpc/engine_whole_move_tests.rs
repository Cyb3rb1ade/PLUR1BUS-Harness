//! The steps of a move from a plugin together, as a user takes them one after the other: the tables, what was
//! forgotten, the name of the bot, recall in the own chat, a backup, another home. Each step has tests of
//! its own; these are about what one step leaves for the next.
use super::*;
use crate::{
    context::harness_user_principal,
    ops::{
        chat_accounts::{run_in, Action, Request as Names},
        snapshot::snapshot_create::{prepare, CreateRequest, SnapshotRoots},
        tombstone_refs::MissingRefs,
    },
    rpc::diagnostics::reported,
};
use sha2::{Digest, Sha256};

/// The plugin called the account of its bot `bot`.
const BOT: &str = "100001";
/// Telegram numbers its users, and only such a chat can be under the name of a bot.
const ANN: &str = "7001";
const SEEN: [u32; 2] = [1, plugin_7293::TOOL_SAVED];
const NONE: [u32; 0] = [];

/// The Harness as somebody finds it in a direct chat, or why recall is refused there.
fn recalled(home: &Path, bot: &str, peer: &str) -> Result<Value, String> {
    let (engine, _host) = engine_in(home);
    let workspace = format!("workspace-dir:v1:{}", home.join("workspace").display());
    let call = json!({"query":{"query":"What about the fixture garden?",
        "principal":{"agentId":AGENT, "workspace":workspace, "user":harness_user_principal("ann"),
            "channel":"telegram", "accountId":bot, "chat":{"id":peer,"kind":"direct"}, "trust":"proved"},
        "agent":{"origin":"user","background":false}}, "options":{"reranker":"off"}});
    let answer = methods::dispatch(&engine, "engine.recall", &call, &Cancel::never());
    engine.close(None).unwrap();
    answer.map_err(|error| error.reason.to_owned())
}

/// Which cards of the installation an answer has, by number.
fn cards(answer: &Value) -> Vec<u32> {
    let text = answer.to_string();
    let all = (1..=100).filter(|number| text.contains(&card_id(*number)));
    all.collect()
}

fn assign(base: &Path) {
    let request = Names {
        home: PathBuf::new(),
        action: Action::Set {
            name: "bot".into(),
            bot: BOT.into(),
        },
        apply: true,
        now_ms: NOW,
    };
    let done = run_in(base, &request).unwrap_or_else(|failure| panic!("{}", failure.message));
    assert_eq!(done.value["applied"], true);
}

/// A backup of `home/state`, brought into `to`: the store as the engine copies it, the records of what was
/// forgotten as the archive does (`backup/restore.rs`).
fn restored(home: &Path, to: &Path) {
    let state = home.join("state");
    let out = state.join("memory/.snapshots");
    let request = CreateRequest {
        state_dir: &state,
        base: &state.join("lancedb"),
        out: &out,
        label: None,
        now_ms: NOW,
        free_bytes: None,
        progress: None,
        stopped: None,
    };
    let roots = SnapshotRoots::new(&state);
    let made = prepare(&roots, request).unwrap();
    let made = made.execute(&Cancel::never()).unwrap();
    fs::create_dir_all(to.join("workspace")).unwrap();
    copy(&made.dir.join("store"), &to.join("state/lancedb"));
    copy(&state.join("_tombstones"), &to.join("state/_tombstones"));
}

/// The direct chat of the installation, with the number Telegram gives a user.
fn from_a_numbered_chat(table: &Path) {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let table = lancedb::connect(table.to_str().unwrap()).execute().await;
        let table = table.unwrap().open_table("memories").execute().await;
        let direct = format!("sessionKey = '{}'", plugin_7293::DIRECT_SESSION);
        let edit = table.unwrap().update().only_if(direct);
        let chat = format!("'agent:{AGENT}:telegram:bot:direct:{ANN}'");
        let done = edit.column("sessionKey", chat).execute().await.unwrap();
        assert!(done.rows_updated >= 3);
    });
}

#[test]
fn a_moved_installation_recalls_the_same_after_a_backup_in_another_home() {
    let world = World::new();
    let home = world.scratch.path().join("home");
    let forgotten = plugin_7293::AUTO_CAPTURED;
    from_a_numbered_chat(&world.store().join(AGENT));
    world.forgets(&[record(forgotten, "words of the card", &json!({}))]);
    let refused = Err("native-recall-deletions-unverified".to_owned());
    assert_eq!(recalled(&home, BOT, ANN), refused);
    world.takes_over();
    // The id of a bot is not the name the plugin gave it.
    assert_eq!(cards(&recalled(&home, BOT, ANN).unwrap()), NONE);
    assign(&world.store());

    let elsewhere = world.scratch.path().join("elsewhere");
    restored(&home, &elsewhere);
    let own = [&home, &elsewhere].map(|home| recalled(home, BOT, ANN).unwrap());
    assert_eq!(cards(&own[0]), SEEN);
    assert_eq!(own[0]["blocks"], own[1]["blocks"]);
    for home in [&home, &elsewhere] {
        for (bot, peer) in [(BOT, "7002"), ("100002", ANN)] {
            let other = recalled(home, bot, peer).unwrap();
            assert_eq!(cards(&other), NONE, "{bot} {peer}");
        }
    }

    // What is left behind closes and never opens: without the name nothing comes up, without the
    // records nothing is read.
    let base = elsewhere.join("state/lancedb");
    fs::remove_file(base.join("control/chat-accounts.json")).unwrap();
    assert_eq!(cards(&recalled(&elsewhere, BOT, ANN).unwrap()), NONE);
    assign(&base);
    fs::remove_dir_all(elsewhere.join("state/_tombstones")).unwrap();
    let missing = Err("deletion-records-unverified".to_owned());
    assert_eq!(recalled(&elsewhere, BOT, ANN), missing);
}

/// A copy of a card as a promotion writes it, here and in the plugin.
fn promoted(number: u32, text: &str) -> String {
    let id = card_id(number);
    let digest = Sha256::digest(format!("{AGENT}\0{id}\0{text}"));
    format!("\n<!-- plur1bus-promotion:{digest:x} -->\n## 2026-12-01 · {id}\n\n> {text}\n")
}

/// The workspace comes over with its `KNOWLEDGE.md`. What the plugin forgot goes from it with the first pass
/// after the records are here, also a deletion whose end nobody recorded. The receipt of the move and a
/// deletion that failed take nothing out.
#[test]
fn the_records_of_a_plugin_take_the_promoted_copies_along() {
    let world = World::new();
    let gone = [plugin_7293::AUTO_CAPTURED, 7];
    let kept = [1, plugin_7293::TOOL_SAVED];
    let failed = record(kept[1], "failed", &json!({"status":"attempted"}));
    let mut end = failed.clone();
    end["status"] = json!("failed");
    world.forgets(&[
        record(gone[0], "forgotten", &json!({})),
        record(gone[1], "cut off", &json!({"status":"attempted"})),
        failed,
        end,
    ]);
    let head = "# Knowledge\n";
    let copies = |numbers: &[u32]| {
        let copies = numbers.iter().map(|number| promoted(*number, "A card."));
        format!("{head}{}", copies.collect::<String>())
    };
    let path = world.workspace.join("memory/KNOWLEDGE.md");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let whole = copies(&[kept[0], gone[0], kept[1], gone[1]]);
    fs::write(&path, &whole).unwrap();

    let (engine, host) = engine_in(&world.scratch.path().join("home"));
    let stores = engine.live_stores.recall_pools().unwrap();
    let missing = MissingRefs::new(world.store(), world.store().join("_neo"), stores);
    let missing = missing.with_diaries(host);
    let pass = || {
        reported::take();
        missing.run(&Cancel::never());
        assert_eq!(reported::take(), []);
        fs::read_to_string(&path).unwrap()
    };
    assert_eq!(pass(), whole, "no record is here yet");
    world.takes_over();
    assert_eq!(pass(), copies(&kept));
    assert_eq!(world.state(), "yes");
    engine.close(None).unwrap();
}

/// Without a deletion the records are a receipt alone, and that is about no card.
#[test]
fn the_receipt_alone_is_no_deletion() {
    let world = World::new();
    fs::remove_file(world.records()).unwrap();
    world.takes_over();
    assert_eq!(world.lines(), 1);
    assert_eq!(world.registry().adopted().unwrap(), 1);
    assert!(world.registry().gone().unwrap().is_empty());
}
