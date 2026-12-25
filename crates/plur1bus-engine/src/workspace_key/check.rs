//! The state of the keys for `1staid check` and for the change of the engine: the file, the notes,
//! the switch for capture and what the engine found. No table is opened, so it is quick, and it may
//! run beside an engine.

use std::{collections::BTreeSet, time::Duration};

use serde_json::{json, Value};

use super::{
    findings::{self, Finding},
    Failure, Outcome, Place,
};
use crate::{
    context::workspace_keys::edit::{directory_key, Fault, KeyFile, Noted},
    ops::workspace_policy::PolicyStore,
};

/// An engine that writes the file and the note of an agent does so within this time.
const WRITING: Duration = Duration::from_millis(100);

pub(super) fn run(place: &Place) -> Result<Outcome, Failure> {
    let mut state = look(place)?;
    if state["file"] == "gone"
        || state["refused"]
            .as_array()
            .is_some_and(|all| !all.is_empty())
    {
        // Perhaps a file was read before an engine replaced it, and a note after that.
        std::thread::sleep(WRITING);
        state = look(place)?;
    }
    Ok(Outcome {
        schema: "memory.workspace-key.check/1",
        value: state,
        human: String::new(),
    })
}

fn look(place: &Place) -> Result<Value, Failure> {
    let keys = match KeyFile::load(&place.base) {
        Ok(keys) => keys,
        Err(fault) => {
            let file = match fault {
                Fault::Gone => "gone",
                Fault::Unusable => "unusable",
            };
            return Ok(json!({"file":file, "refused":[], "findings":[], "moved":[]}));
        }
    };
    let mut agents = place.registered.clone();
    agents.extend(keys.agents());
    let mut refused = Vec::new();
    for agent in &agents {
        let fixed = keys.fixed(agent).map(|fixed| fixed.key);
        let agrees = match keys.noted(agent) {
            Noted::No => true,
            Noted::Key(noted) => fixed == Some(noted.as_str()),
            Noted::Unreadable => false,
        };
        let reason = if !agrees {
            "contradicted"
        } else if !keys.serves(&place.home, agent)? {
            "conflict"
        } else {
            continue;
        };
        refused.push(json!({"agentId":agent, "reason":reason}));
    }
    let file = if keys.is_empty() { "none" } else { "ok" };
    Ok(
        json!({"file":file, "refused":refused, "findings":found(place, &keys)?,
        "moved":moved(place, &keys)?}),
    )
}

/// What the engine found, except what is no longer so: a backup can bring an old file back, and an
/// agent that is gone is not looked at again.
fn found(place: &Place, keys: &KeyFile) -> Result<Vec<Finding>, Failure> {
    let mut findings = findings::load(&place.base);
    findings.retain(|found| place.registered.contains(&found.agent_id));
    let mut settled = BTreeSet::new();
    for found in &findings {
        let agent = &found.agent_id;
        let fixed = keys.fixed(agent).map(|fixed| fixed.key.to_owned());
        let away = fixed.is_some() && fixed != directory_key(&place.home, agent)?;
        let over = match found.category.as_str() {
            findings::EARLIER_KEY | findings::NOT_RECORDED => fixed.is_some(),
            findings::UNDER_DIRECTORY => !away,
            _ => fixed.is_some() && !away,
        };
        if over {
            settled.insert(agent.clone());
        }
    }
    findings.retain(|found| !settled.contains(&found.agent_id));
    Ok(findings)
}

/// The agents whose key is not their directory. `captureOnWithNode`: capture is switched off under
/// the key only, and the Node engine, which asks under the directory, would capture.
fn moved(place: &Place, keys: &KeyFile) -> Result<Vec<Value>, Failure> {
    let policies = PolicyStore::new(&place.base).and_then(|store| store.list());
    let policies = policies.unwrap_or_default();
    let off = |agent: &str, key: &str| {
        policies.as_array().into_iter().flatten().any(|policy| {
            policy["agentId"] == agent
                && policy["workspaceIdentity"] == key
                && policy["enabled"] == false
        })
    };
    let mut moved = Vec::new();
    for agent in keys.agents() {
        let (Some(fixed), Some(own)) = (keys.fixed(&agent), directory_key(&place.home, &agent)?)
        else {
            continue;
        };
        if fixed.key != own {
            let on = off(&agent, fixed.key) && !off(&agent, &own);
            moved.push(json!({"agentId":agent, "captureOnWithNode":on}));
        }
    }
    Ok(moved)
}
