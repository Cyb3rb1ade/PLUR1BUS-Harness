//! The verdicts of the old store after `import deletions` (Ü92, Ü94): how much was read for one goes with
//! it, and what is lost there is not forgotten here.

use super::*;

/// Write the verdicts of the old store.
fn old_file(world: &World, content: &str) {
    let there = world.fixture.base.join("_sensitivity");
    fs::create_dir_all(&there).unwrap();
    fs::write(there.join("verdicts.jsonl"), content).unwrap();
}
/// The lines of the Harness store.
fn new_file(world: &World) -> Vec<Value> {
    let here = world.store().join("_sensitivity/verdicts.jsonl");
    let content = fs::read_to_string(here).unwrap_or_default();
    let lines = content.lines().map(serde_json::from_str);
    lines.collect::<Result<_, _>>().unwrap()
}
fn verdict(id: &str, level: &str, whole: bool) -> String {
    let mut line = json!({"id":id,"sensitivity":level,"at":7});
    if whole {
        line["full"] = json!(true);
    }
    line.to_string() + "\n"
}
fn nothing_more(world: &World, request: &Request) {
    let home = world.scratch.path().join("home/state");
    let before = all(&home);
    let again = run(request).unwrap().value;
    assert_eq!(again["changes"], false, "{again}");
    assert_eq!(all(&home), before);
}

#[test]
fn how_much_was_read_goes_with_a_verdict() {
    let world = World::new();
    let first = verdict("whole", "personal", true)
        + &verdict("start", "personal", false)
        + &verdict("harmless", "banal", true)
        + &verdict("private", "confidential", false);
    old_file(&world, &first);
    let done = world.takes_over().value;
    assert_eq!(
        done["verdicts"],
        json!({"inSource":4,"added":4,"lost":0,"namingNoCard":0})
    );
    let line = |id: &str| {
        let lines = new_file(&world);
        let of = lines.into_iter().filter(|line| line["id"] == id);
        of.map(|line| (line["sensitivity"].clone(), line["full"].clone()))
            .collect::<Vec<_>>()
    };
    for (id, level, full) in [
        ("whole", "personal", json!(true)),
        ("start", "personal", Value::Null),
        ("harmless", "banal", json!(true)),
        ("private", "confidential", Value::Null),
    ] {
        assert_eq!(line(id), [(json!(level), full)], "{id}");
    }
    nothing_more(&world, &world.request(true));
    // The plugin has read the rest of one by now.
    old_file(&world, &(first + &verdict("start", "personal", true)));
    assert_eq!(world.takes_over().value["verdicts"]["added"], 1);
    assert_eq!(line("start").last().unwrap().1, json!(true));
    nothing_more(&world, &world.request(true));
    assert_eq!(world.state(), "yes");
}

/// A line that still names its card costs that card alone, so nobody has to decide anything. One that names
/// none does not come over silently, and when somebody goes on, the store knows of the loss.
#[test]
fn a_loss_in_the_old_file_is_one_in_the_new() {
    let world = World::new();
    let torn = "{\"id\":\"torn\",\"sensi\n{\"id\":\"short\n{\"id\n";
    old_file(&world, &(verdict("known", "banal", true) + torn));
    let done = world.takes_over().value;
    assert_eq!(
        done["verdicts"],
        json!({"inSource":1,"added":3,"lost":2,"namingNoCard":0})
    );
    assert_eq!(done["unreadableLines"], json!({}));
    let lines = new_file(&world);
    let lost = json!({"id":"torn","sensitivity":"confidential","lost":true});
    assert_eq!(lines[1..], [lost, json!({"idStart":"short","lost":true})]);
    nothing_more(&world, &world.request(true));

    let damaged = verdict("known", "banal", true) + torn + "\0\0\0\n[]\n";
    old_file(&world, &damaged);
    let home = world.scratch.path().join("home");
    let before = all(&home);
    let refused = run(&world.request(true)).map(drop).unwrap_err();
    assert_eq!(refused.reason, "source-damaged");
    assert!(
        refused.message.contains("verdicts.jsonl: 2"),
        "{}",
        refused.message
    );
    assert_eq!(all(&home), before);
    let request = Request {
        skip_unreadable: true,
        ..world.request(true)
    };
    let done = run(&request).unwrap();
    assert_eq!(done.value["verdicts"]["namingNoCard"], 2);
    assert!(done.human.contains("judged again"), "{}", done.human);
    assert_eq!(
        new_file(&world)[3..],
        [json!({"lost":true}), json!({"lost":true})]
    );
    nothing_more(&world, &request);
    assert_eq!(world.state(), "yes");
    // The store does not vouch for itself without them.
    let here = world.store().join("_sensitivity/verdicts.jsonl");
    let content = fs::read_to_string(&here).unwrap();
    fs::write(&here, content.replace("{\"lost\":true}\n", "")).unwrap();
    assert_eq!(world.state(), "incomplete");
}
