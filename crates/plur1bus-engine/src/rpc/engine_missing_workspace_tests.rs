//! The folder of one agent is gone: deleted, renamed, or on a disk that is not there.
use super::*;
use crate::{ops::tombstone_refs::MissingRefs, rpc::diagnostics::reported};

/// That is about this agent alone, and it leaves nothing half done behind.
#[test]
fn a_missing_workspace_folder_holds_back_its_own_agent_only() {
    let f = Fixture::new(json!({}));
    let root = f.base.parent().unwrap();
    let elsewhere = root.join("workspace-other");
    std::fs::create_dir(&elsewhere).unwrap();
    f.host
        .set_workspace(&"other".parse().unwrap(), elsewhere.clone());
    let cards = |agent: &str, cards: &[(&str, &str)]| {
        let store = f.base.join("current").join(agent);
        let store = Store::create(&store, &f.identity(), f.width()).unwrap();
        let cards = cards.iter().map(|(id, text)| f.card(id, agent, text));
        store.upsert(&cards.collect::<Vec<_>>()).unwrap();
    };
    cards("agent", &[(LIVE, "The gate is red")]);
    let fourth = "44444444-4444-4444-8444-444444444444";
    let roof = [(FOREIGN, "The roof is red"), (SECOND, "The wall is red")];
    cards("other", &[roof[0], roof[1], (fourth, "The path is red")]);
    let (mine, theirs) = (f.user("agent"), f.user("other"));
    let ask = |method: &str, who: &Value, more: Value| {
        f.call(&format!("engine.memory.{method}"), &with(who.clone(), more))
    };
    ask("forget", &theirs, json!({ "id": fourth })).unwrap();
    std::fs::remove_dir_all(&f.workspace).unwrap();

    let new = |id: &str| json!({"id":id,"newText":"It is painted in blue now"});
    assert!(ask("correct", &mine, new(LIVE)).is_err());
    assert!(ask("forget", &mine, json!({ "id": LIVE })).is_err());
    let card = f.reopen().get(LIVE).unwrap().unwrap();
    assert_eq!(
        (card.status.as_str(), &*card.text),
        ("active", "The gate is red")
    );
    assert!(!f.workspace.exists() && !root.join("_tombstones/agent.jsonl").exists());

    ask("correct", &theirs, new(FOREIGN)).unwrap();
    ask("forget", &theirs, json!({ "id": SECOND })).unwrap();
    // The recovery pass asks for the folders of all agents who forgot something.
    let records = root.join("_tombstones");
    let of_other = std::fs::read_to_string(records.join("other.jsonl")).unwrap();
    let last = of_other.lines().last().unwrap();
    let of_agent = last.replace("\"agentId\":\"other\"", "\"agentId\":\"agent\"");
    std::fs::write(
        records.join("agent.jsonl"),
        of_agent.replace(SECOND, LIVE) + "\n",
    )
    .unwrap();
    let evidence = elsewhere.join(".adaptive-learning/conflict-evidence");
    std::fs::create_dir_all(&evidence).unwrap();
    std::fs::write(
        evidence.join("one.json"),
        format!("{{\"newMemoryId\":\"{SECOND}\"}}"),
    )
    .unwrap();
    let stores = f.engine.live_stores.recall_pools().unwrap();
    let missing = MissingRefs::new(f.base.clone(), f.base.join("_neo"), stores);
    reported::take();
    missing.with_diaries(f.host.clone()).run(&Cancel::never());
    assert_eq!(reported::take(), []);
    assert_eq!(std::fs::read_dir(&evidence).unwrap().count(), 0);

    // It is back, and the agent goes on.
    std::fs::remove_file(records.join("agent.jsonl")).unwrap();
    std::fs::create_dir(&f.workspace).unwrap();
    ask("forget", &mine, json!({ "id": LIVE })).unwrap();
}
