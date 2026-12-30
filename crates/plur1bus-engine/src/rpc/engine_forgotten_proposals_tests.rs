//! What other agents proposed for a shared card quotes it, and the list of proposals shows that.
use super::*;

const ROOF: &str = "The roof is gold";

/// Two cards of one agent, shared with the other agent of the same person.
struct Shared {
    f: Fixture,
    sharer: Value,
    proposer: Value,
    gate: String,
    roof: String,
}

impl Shared {
    fn new() -> Self {
        let f = Fixture::new(json!({"neo":{"enabled":false}}));
        let cards = [(LIVE, "The gate is red"), (SECOND, "The roof is red")];
        let cards = cards.map(|(id, text)| f.card(id, "agent", text));
        f.private().upsert(&cards).unwrap();
        let (sharer, proposer) = (f.user("agent"), f.user("other"));
        let (gate, roof) = (String::new(), String::new());
        let mut shared = Self {
            f,
            sharer,
            proposer,
            gate,
            roof,
        };
        let share = |id: &str| {
            let request = json!({"id":id,"target":"user"});
            shared.text("share", &shared.sharer, request, "sharedId")
        };
        (shared.gate, shared.roof) = (share(LIVE), share(SECOND));
        shared
    }

    fn call(&self, method: &str, who: &Value, more: Value) -> Result<Value, WireError> {
        let method = format!("engine.memory.{method}");
        self.f.call(&method, &with(who.clone(), more))
    }

    fn text(&self, method: &str, who: &Value, more: Value, key: &str) -> String {
        let answer = self.call(method, who, more).unwrap();
        answer[key].as_str().unwrap().to_owned()
    }

    fn propose(&self, copy: &str, new: &str) -> Value {
        let proposal = json!({"sharedId":copy,"newText":new});
        json!({ "proposalId": self.text("propose", &self.proposer, proposal, "proposalId") })
    }

    /// The new texts in the lists of both agents.
    fn proposed(&self) -> [Vec<String>; 2] {
        [&self.sharer, &self.proposer].map(|who| {
            let list = self.call("proposals.list", who, json!({"q":{}})).unwrap();
            let list = list["items"].as_array().unwrap().iter();
            list.map(|one| one["newText"].as_str().unwrap().to_owned())
                .collect()
        })
    }

    fn files(&self) -> PathBuf {
        self.f.base.parent().unwrap().join("_proposals/agent")
    }
}

/// So it goes when the card is forgotten, or its shared copy alone, whatever was decided about it.
#[test]
fn what_was_proposed_for_a_card_goes_with_it() {
    for copy_alone in [false, true] {
        let mut shared = Shared::new();
        let sharer = shared.sharer.clone();
        let refused = shared.propose(&shared.gate, "The gate is gold");
        shared.call("proposals.reject", &sharer, refused).unwrap();
        shared.propose(&shared.roof, ROOF);
        // The copy is another one then, and what was proposed for the earlier one quotes an earlier text.
        let taken = shared.propose(&shared.gate, "The gate is green");
        shared.gate = shared.text("proposals.accept", &sharer, taken, "id");
        shared.propose(&shared.gate, "The gate is blue");
        assert!(shared.proposed().iter().all(|list| list.len() == 4));

        let forgotten = if copy_alone {
            shared.gate.clone()
        } else {
            let cards = shared.f.private().scan(&Default::default(), 10).unwrap();
            let mut cards = cards.into_iter();
            cards
                .find(|card| card.text == "The gate is green")
                .unwrap()
                .id
        };
        let forget = json!({ "id": forgotten });
        shared.call("forget", &sharer, forget).unwrap();
        assert!(shared.proposed().iter().all(|list| list == &[ROOF]));
        assert_eq!(std::fs::read_dir(shared.files()).unwrap().count(), 1);
    }
}

/// Nobody looks for it later, because no tombstone names a copy that was taken back.
#[cfg(unix)]
#[test]
fn a_copy_stays_while_what_was_proposed_for_it_cannot_go() {
    use std::os::unix::fs::PermissionsExt;
    let shared = Shared::new();
    let sharer = &shared.sharer;
    shared.propose(&shared.gate, "The gate is gold");
    let rights = |mode| {
        let rights = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(shared.files(), rights).unwrap();
    };
    let card = || json!({ "id": shared.gate });
    rights(0o500);
    let stays = shared.call("forget", sharer, card());
    rights(0o700);
    assert_eq!(stays.unwrap_err().reason, "storage");
    shared.call("show", sharer, card()).unwrap();
    shared.call("forget", sharer, card()).unwrap();
    assert_eq!(shared.proposed(), [vec![], Vec::<String>::new()]);
    assert_eq!(
        shared.call("show", sharer, card()).unwrap_err().reason,
        "not-found"
    );
}
