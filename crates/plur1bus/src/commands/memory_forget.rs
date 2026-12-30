//! `plur1bus memory forget`: what belongs to the card is shown and asked about once, and what is left is
//! said afterwards (A1, Ü103).
//!
//! A long message is stored as a whole and in pieces, each a card of its own. The Rust engine lists them
//! for the topic `message:<id>`, takes all of them for the ID `message:<id>` and names in `remains` what
//! an answer leaves. The other engine knows none of the three, so nothing is asked and nothing promised.
use super::memory::{connect, require_agent};
use super::memory_ops::{connect_or_unavailable, print_unsupported_hint, require_supports};
use crate::output::Out;
use crate::paths::Layout;
use plur1bus_rpc::Client;
use serde_json::{json, Value};
use std::io::{IsTerminal, Write};
use std::time::Duration;

/// The caller's words.
pub(super) struct Forget {
    pub agent: String,
    pub id: String,
    pub yes: bool,
    pub whole_message: bool,
}

pub(super) fn run(out: &Out, layout: &Layout, config: &Value, caller: &Value, asked: Forget) {
    require_agent(out, config, &asked.agent);
    let rust = crate::engine_process::selected(config);
    let (agent, id) = (asked.agent.as_str(), asked.id.as_str());
    let mut whole = asked.whole_message;
    if whole && rust != Ok(true) {
        out.fail(
            "E_NOT_AVAILABLE",
            "--whole-message needs the Rust engine (engine.implementation: rust)",
            json!({ "applied": false }),
        );
    }
    // G18: destructive — a TTY (and not --json) is prompted; a script needs --yes.
    if !asked.yes {
        if !std::io::stdin().is_terminal() || out.json {
            let more = match rust {
                Ok(true) if !whole => {
                    "; add --whole-message to forget every card of the message it is from"
                }
                _ => "",
            };
            out.fail(
                "E_INVALID_PARAMS",
                &format!("re-run with --yes to forget {id}{more}"),
                json!({ "applied": false }),
            );
        }
        let rest = match rust {
            Ok(true) => Rest::ask(layout, caller, agent, id),
            _ => Rest::default(),
        };
        match rest.question(agent, id, whole) {
            Some(all) => whole = all,
            None => out.fail("E_CANCELLED", "not applied", json!({ "applied": false })),
        }
    }
    let target = if whole {
        format!("message:{id}")
    } else {
        id.to_owned()
    };
    let mut core = connect_or_unavailable(out, layout);
    require_supports(out, &core, "memory.forget");
    let params = json!({ "caller": caller, "agentId": agent, "id": target });
    match core.call("memory.forget", params) {
        Ok(done) => out.ok("memory.forget/1", &done, || said(rust, agent, &done)),
        Err(failure) => {
            print_unsupported_hint(out, &failure);
            out.from_rpc_error(&failure);
        }
    }
}

/// What is there of the message of a card before it is forgotten.
#[derive(Debug, Default, PartialEq)]
struct Rest {
    /// The other cards that hold the message or a piece of it. `--whole-message` takes them.
    cards: Vec<String>,
    /// Cards that were made from one of these and others. They stay.
    merged: Vec<String>,
    /// The shared copies of all these. They stay.
    copies: Vec<String>,
    /// The card itself was made from more than one, so there is no one message to forget.
    of_many: bool,
    /// Nobody could say.
    unknown: bool,
}
impl Rest {
    fn ask(layout: &Layout, caller: &Value, agent: &str, id: &str) -> Self {
        let unknown = Self {
            unknown: true,
            ..Self::default()
        };
        // Whether the core can be reached at all, the deletion itself says.
        let Ok(mut core) = connect(layout, Duration::from_secs(30)) else {
            return Self::default();
        };
        match Self::list(&mut core, caller, agent, id) {
            Ok(list) => Self::read(&list, id).unwrap_or(unknown),
            // A shared copy is no part of a message, and what is not there the deletion says too.
            Err(failure) if failure.code_name() == "E_NOT_FOUND" => Self::default(),
            Err(_) => unknown,
        }
    }
    fn list(
        core: &mut Client,
        caller: &Value,
        agent: &str,
        id: &str,
    ) -> Result<Value, plur1bus_rpc::RpcError> {
        let topic = format!("message:{id}");
        let params = json!({ "caller": caller, "agentId": agent, "topic": topic, "limit": 100 });
        core.call("memory.list", params)
    }
    /// `None` for the answer of an engine that took the topic for words to search for.
    fn read(list: &Value, id: &str) -> Option<Self> {
        let mut rest = Self::default();
        for card in list["items"].as_array()? {
            let found = card["id"].as_str()?;
            if card.get("score").is_some() {
                return None;
            }
            let merged = card["sourceId"].is_string();
            if card["scope"] != "agent-private" {
                rest.copies.push(found.to_owned());
            } else if found == id {
                rest.of_many = merged;
            } else if merged {
                rest.merged.push(found.to_owned());
            } else {
                rest.cards.push(found.to_owned());
            }
        }
        rest.unknown = list["truncated"] == true;
        Some(rest)
    }
    /// What to know before the answer, one line for each kind of card.
    fn told(&self, id: &str, whole: bool) -> Vec<String> {
        let mut told = Vec::new();
        let named = |cards: &[String]| cards.join(", ");
        let cards = named(&self.cards);
        if !self.cards.is_empty() && self.of_many {
            told.push(format!(
                "{id} was made from several cards. Their messages are also in {cards}, which stay."
            ));
        } else if !self.cards.is_empty() {
            told.push(format!(
                "The message {id} is from is also stored, whole or in part, in {cards}."
            ));
        }
        if !self.merged.is_empty() {
            let merged = named(&self.merged);
            told.push(format!(
                "Made from it and other cards: {merged}. They stay."
            ));
        }
        if !self.copies.is_empty() {
            let copies = named(&self.copies);
            told.push(format!(
                "Shared copies: {copies}. They stay until they are forgotten by their own ID."
            ));
        }
        if self.unknown {
            told.push("Not everything that belongs to it could be looked up.".to_owned());
        }
        if whole && self.of_many {
            told.push("--whole-message takes only this card then.".to_owned());
        }
        told
    }
    /// Ask once. `Some(true)` is the whole message, `Some(false)` the one card, `None` neither.
    fn question(&self, agent: &str, id: &str, whole: bool) -> Option<bool> {
        for line in self.told(id, whole) {
            eprintln!("{line}");
        }
        let all = self.cards.len() + 1;
        let choice = !whole && !self.cards.is_empty() && !self.of_many;
        if choice {
            eprint!(
                "forget for {agent}: y = only {id}, a = all {all} cards of the message? [y/a/N] "
            );
        } else if whole && !self.of_many && all > 1 {
            eprint!(
                "forget {id} and the {} other cards of its message for {agent}? [y/N] ",
                all - 1
            );
        } else {
            eprint!("forget {id} for {agent}? [y/N] ");
        }
        std::io::stderr().flush().ok();
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).ok();
        match line.trim().to_ascii_lowercase().as_str() {
            "y" => Some(whole),
            "a" if choice => Some(true),
            _ => None,
        }
    }
}

/// The answer for a person.
fn said(rust: Result<bool, &'static str>, agent: &str, done: &Value) -> String {
    let id = done["id"].as_str().unwrap_or("?");
    let also = done["alsoForgotten"].as_array().map_or(0, Vec::len);
    let mut said = match also {
        0 => format!("forgot {id}"),
        1 => format!("forgot {id} and 1 other card of its message"),
        _ => format!("forgot {id} and {also} other cards of its message"),
    };
    // Of a shared card only the copy is withdrawn; it has no tombstone.
    if let Some(tombstone) = done["tombstoneId"].as_str() {
        let kept = what_stays(rust, done["alreadyForgotten"] == true);
        said.push_str(&format!(" (tombstone {tombstone})\n{kept}"));
    }
    for line in left(agent, &done["remains"]) {
        said.push('\n');
        said.push_str(&line);
    }
    said
}

/// What the answer names as left, with the command for it.
fn left(agent: &str, remains: &Value) -> Vec<String> {
    let list = |name: &str| remains[name].as_array().cloned().unwrap_or_default();
    let ids = |cards: &[Value]| {
        let ids = cards.iter().filter_map(|card| card["id"].as_str());
        ids.collect::<Vec<_>>().join(", ")
    };
    let of_kind = |kinds: &[&str]| {
        let mut cards = list("cards");
        cards.retain(|card| kinds.iter().any(|kind| card["kind"] == *kind));
        ids(&cards)
    };
    let mut left = Vec::new();
    let command = format!("plur1bus memory forget --agent {agent}");
    let same = of_kind(&["whole", "part"]);
    if !same.is_empty() {
        left.push(format!(
            "The message is still stored, whole or in part, in {same}. `{command} --whole-message <id>` forgets one with all of its message."
        ));
    }
    let merged = of_kind(&["merged"]);
    if !merged.is_empty() {
        left.push(format!(
            "Made from it and other cards: {merged}. `{command} <id>` forgets one."
        ));
    }
    let original = of_kind(&["original"]);
    if !original.is_empty() {
        left.push(format!(
            "Only the shared copy was taken back. The card it was made from is still there: {original}."
        ));
    }
    let copies = ids(&list("copies"));
    if !copies.is_empty() {
        left.push(format!(
            "Shared copies can still be read: {copies}. `{command} <id>` takes one back."
        ));
    }
    let media = list("media");
    let media: Vec<_> = media.iter().filter_map(Value::as_str).collect();
    if !media.is_empty() {
        let media = media.join(", ");
        left.push(format!(
            "Media that came with the message: {media}. `plur1bus media rm <id>` deletes one that is stored here."
        ));
    }
    if let Some(more) = remains["withheld"].as_u64() {
        left.push(format!(
            "More from other chats that is not shown here: {more}."
        ));
    }
    if remains["truncated"] == true {
        left.push("There is more than is named here.".to_owned());
    }
    if remains["unchecked"] == true {
        left.push("Not everything that is left could be looked up.".to_owned());
    }
    left
}

/// What `memory forget` says about the text. Only the Rust engine keeps a forgotten message from
/// dreams, episodes and jobs; if the engine is not known, nothing is promised.
fn what_stays(rust: Result<bool, &'static str>, already_forgotten: bool) -> &'static str {
    match rust {
        Ok(true) if already_forgotten => {
            // The other engine or an older version may not have named the message.
            "It was already forgotten. The text is not erased."
        }
        Ok(true) => {
            "The text is not erased. If the card came from a message, that message stays in the \
             conversation log, but new dreams, episodes and background jobs no longer use it, \
             and earlier dreams made from it are hidden and taken out of the diary. Other cards \
             and messages that say the same are still used. What was made from it before stays \
             too, apart from the dreams: lines the agent learned about its tone, and notes on \
             recurring topics."
        }
        Ok(false) | Err(_) => {
            "The text is not erased. If the card came from a message, that message stays in the \
             conversation log, and dreams, episodes and background jobs can still use it."
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only a selection that can be read and names the Rust engine promises anything.
    #[test]
    fn forget_promises_only_what_the_selected_engine_keeps() {
        let says = |config: Value, already: bool| {
            what_stays(crate::engine_process::selected(&config), already)
        };
        let rust = json!({"engine":{"implementation":"rust"}});
        assert!(says(rust.clone(), false).contains("no longer use it"));
        assert!(says(rust.clone(), false).contains("are hidden and taken out of the diary"));
        assert!(!says(rust, true).contains("use it"));
        for config in [
            json!({}),
            json!({"engine":{"implementation":"node"}}),
            json!({"engine":{"implementation":"else"}}),
            json!({"engine":{"implementation":7}}),
            json!("unreadable"),
        ] {
            for already in [false, true] {
                let said = says(config.clone(), already);
                assert!(said.contains("can still use it"), "{config}: {said}");
                assert!(!said.contains("no longer"), "{config}: {said}");
                assert!(!said.contains("hidden"), "{config}: {said}");
            }
        }
    }

    fn card(id: &str) -> Value {
        json!({"id":id,"scope":"agent-private","text":"secret words","summary":"secret words"})
    }

    #[test]
    fn a_list_of_a_message_is_told_by_kind() {
        let mut merged = card("m-3");
        merged["sourceId"] = "m-2".into();
        let mut copy = card("c-1");
        copy["scope"] = "user".into();
        copy["sharedBy"] = "bernd".into();
        copy["sourceId"] = "m-2".into();
        let list = json!({"items":[card("m-2"),card("m-1"),merged,copy],"truncated":false});
        let rest = Rest::read(&list, "m-1");
        let expected = Rest {
            cards: vec!["m-2".into()],
            merged: vec!["m-3".into()],
            copies: vec!["c-1".into()],
            ..Rest::default()
        };
        assert_eq!(rest, Some(expected));
        let told = rest.unwrap_or_default().told("m-1", false).join("\n");
        assert!(!told.contains("secret"), "{told}");
        for id in ["m-1", "m-2", "m-3", "c-1"] {
            assert!(told.contains(id), "{told}");
        }
        // An engine that searched for the words of the topic says nothing about the message.
        let mut hit = card("m-2");
        hit["score"] = json!(0.4);
        let hits = json!({"items":[hit],"truncated":false});
        assert_eq!(Rest::read(&hits, "m-1"), None);
        assert_eq!(Rest::read(&json!({}), "m-1"), None);
    }

    #[test]
    fn what_is_left_comes_with_its_command() {
        let remains = json!({
            "cards":[{"id":"m-2","kind":"whole"},{"id":"m-3","kind":"part"},{"id":"m-4","kind":"merged"}],
            "copies":[{"id":"c-1","scope":"workspace"}],"media":["0a1b"],"withheld":2,
            "truncated":true,"unchecked":true});
        let left = left("bernd", &remains);
        assert_eq!(left.len(), 7, "{left:?}");
        let forget = "plur1bus memory forget --agent bernd";
        assert!(left[0].contains("in m-2, m-3."), "{left:?}");
        assert!(left[0].contains(&format!("`{forget} --whole-message <id>`")));
        assert!(left[1].contains("m-4") && left[1].contains(&format!("`{forget} <id>`")));
        assert!(left[2].contains("c-1") && left[2].contains(&format!("`{forget} <id>`")));
        assert!(left[3].contains("0a1b") && left[3].contains("`plur1bus media rm <id>`"));
        assert!(left[4].contains('2'));
        assert!(super::left("bernd", &Value::Null).is_empty());
        let back = json!({"cards":[{"id":"m-2","kind":"original"}]});
        let back = super::left("bernd", &back);
        assert_eq!(back.len(), 1);
        assert!(back[0].contains("still there: m-2."), "{back:?}");
    }
}
