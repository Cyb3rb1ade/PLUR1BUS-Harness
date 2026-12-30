//! What becomes of a mined skill when cards it was made from are gone.
//!
//! The text of a skill is made from its cards. So a proposal nobody has decided about goes as soon as one
//! of them is forgotten, and also when none of them is left; the next run makes a new one of what remains,
//! if that is enough. A skill that was taken over may be in use. It stays, and a `review` in its entry says
//! that the owner has to look at it; until then it is not extended, and the model hears its name alone. Of
//! any other entry only the name stays, so that nobody proposes the same again.
//!
//! The job does this before it reads the ledger for the model. `forget` does it after its deletion is on
//! record, and the recovery pass makes up for what was not possible then ([`crate::ops::tombstone_refs`]).
use super::{MAX_BYTES, PROPOSALS};
use crate::{
    contract::{Cancel, EngineError, MemoryRow, StoreError},
    jobs::ledger::io,
    recall::knowledge::private_key_of,
    store::{
        directory::TrustedDirectory,
        kernel_lease::{self, KernelLease},
    },
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

pub(super) const ROOT: &str = "_skills";
pub(crate) const LEASE: &str = "skill-miner";
/// What stays of an entry that keeps only its name.
const WITHOUT_TEXT: [&str; 9] = [
    "id",
    "skillName",
    "status",
    "agentId",
    "workspaceKey",
    "aclBindings",
    "proposedAt",
    "updatedAt",
    "evidence",
];

/// How a card stands that a skill was made from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Card {
    There,
    /// It ended, was replaced or is no evidence any more.
    Gone,
    Forgotten,
}

/// What [`settle`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Settled {
    pub(crate) withdrawn: usize,
    /// Skills that were taken over and that the owner has to look at from now on.
    pub(crate) for_review: usize,
    pub(crate) emptied: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Fate {
    Stays,
    Goes,
    Review,
    KeepsItsName,
}

/// The cards an entry names. One that names none was not made from cards of this store.
pub(super) fn named(item: &Value) -> impl Iterator<Item = &str> {
    item["evidence"]["memoryIds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

/// Whether the owner has to look at a skill in use, because a card it was made from was forgotten.
pub(super) fn under_review(item: &Value) -> bool {
    item["review"].is_object()
}

fn fate(item: &Value, card: &dyn Fn(&str) -> Card) -> Fate {
    let cards: BTreeSet<_> = named(item).map(|id| card(id) as u8).collect();
    let forgotten = cards.contains(&(Card::Forgotten as u8));
    let none_left = !cards.is_empty() && !cards.contains(&(Card::There as u8));
    match item["status"].as_str() {
        Some("pending_review") if forgotten || none_left => Fate::Goes,
        Some("active" | "activation_partial") if forgotten => Fate::Review,
        Some("pending_review" | "active" | "activation_partial") => Fate::Stays,
        _ if forgotten => Fate::KeepsItsName,
        _ => Fate::Stays,
    }
}

fn entries(ledger: &str) -> Result<Vec<(&str, Value)>, StoreError> {
    ledger
        .split_inclusive('\n')
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            Ok((
                line,
                serde_json::from_str(line).map_err(|_| StoreError::Corrupt)?,
            ))
        })
        .collect()
}

/// The last line of each entry, by its ID.
fn latest<'a>(entries: &'a [(&str, Value)]) -> Result<BTreeMap<&'a str, usize>, StoreError> {
    let mut latest = BTreeMap::new();
    for (index, (_, item)) in entries.iter().enumerate() {
        latest.insert(item["id"].as_str().ok_or(StoreError::Corrupt)?, index);
    }
    Ok(latest)
}

/// What is left of a ledger, `None` if that is all of it.
fn rest(
    ledger: &str,
    at: &str,
    card: &dyn Fn(&str) -> Card,
) -> Result<(Option<String>, Settled), StoreError> {
    let entries = entries(ledger)?;
    let latest = latest(&entries)?;
    let mut settled = Settled::default();
    let mut rest = String::with_capacity(ledger.len());
    for (index, (line, item)) in entries.iter().enumerate() {
        let last = latest[item["id"].as_str().ok_or(StoreError::Corrupt)?];
        let is_last = last == index;
        let mut item = item.clone();
        match fate(&entries[last].1, card) {
            Fate::Goes => {
                settled.withdrawn += usize::from(is_last);
                continue;
            }
            Fate::Review if is_last && !under_review(&item) => {
                item["review"] = json!({"reason":"evidence-forgotten","since":at});
                settled.for_review += 1;
            }
            Fate::KeepsItsName if !is_last => continue,
            Fate::KeepsItsName => {
                let fields = item.as_object_mut().ok_or(StoreError::Corrupt)?;
                let before = fields.len();
                fields.retain(|name, _| WITHOUT_TEXT.contains(&name.as_str()));
                settled.emptied += usize::from(fields.len() < before);
            }
            Fate::Review | Fate::Stays => {}
        }
        if item == entries[index].1 {
            rest.push_str(line);
        } else {
            rest.push_str(&format!("{item}\n"));
        }
    }
    Ok(((rest != ledger).then_some(rest), settled))
}

/// The lines that are complete; an append that was cut off is none.
fn committed(bytes: &[u8]) -> Result<&str, StoreError> {
    let end = bytes.iter().rposition(|byte| *byte == b'\n');
    let whole = &bytes[..end.map_or(0, |index| index + 1)];
    std::str::from_utf8(whole).map_err(|_| StoreError::Corrupt)
}

/// Bring the ledger in `dir` in line with its cards. `lease` shows that nobody else writes it.
///
/// # Errors
///
/// The ledger cannot be read or written. It then is as it was.
pub(crate) fn settle(
    dir: &TrustedDirectory,
    lease: &KernelLease,
    at: &str,
    card: &dyn Fn(&str) -> Card,
    cancel: &Cancel,
) -> Result<Settled, EngineError> {
    let Some(bytes) = io::read(dir, PROPOSALS, MAX_BYTES, cancel)? else {
        return Ok(Settled::default());
    };
    let (rest, settled) = rest(committed(&bytes)?, at, card)?;
    if let Some(rest) = rest {
        let held = || -> Result<(), EngineError> {
            lease.check(dir)?;
            Ok(())
        };
        let (old, new) = (Some(bytes.as_slice()), rest.as_bytes());
        io::replace(dir, PROPOSALS, old, new, MAX_BYTES, cancel, &held)?;
    }
    Ok(settled)
}

/// The cards that the entries of the ledger in `dir` were made from.
pub(crate) fn cards_named(
    dir: &TrustedDirectory,
    cancel: &Cancel,
) -> Result<HashSet<String>, EngineError> {
    let Some(bytes) = io::read(dir, PROPOSALS, MAX_BYTES, cancel)? else {
        return Ok(HashSet::new());
    };
    let entries = entries(committed(&bytes)?)?;
    let cards = entries.iter().flat_map(|(_, item)| named(item));
    Ok(cards.map(str::to_owned).collect())
}

/// Take out what was mined from these cards, which are forgotten. `false` if somebody else works on the
/// ledger now: whoever forgets does not wait for a model.
pub(crate) fn withdraw(
    base: &Path,
    forgotten: &[MemoryRow],
    at: &str,
    cancel: &Cancel,
) -> Result<bool, EngineError> {
    let mut ledgers = HashMap::<_, HashSet<&str>>::new();
    for card in forgotten {
        let binding = private_key_of(&card.agent_id, &card.owner_user_id, &card.workspace_key);
        let cards = ledgers.entry(binding).or_default();
        cards.insert(card.id.as_str());
    }
    let mut done = true;
    for (binding, cards) in ledgers {
        let binding = binding.ok_or(StoreError::InvalidInput)?;
        let Some(dir) = there(
            TrustedDirectory::open(base)
                .and_then(|base| base.open_child(ROOT))
                .and_then(|root| root.open_child(&binding)),
        )?
        else {
            continue;
        };
        let card = |id: &str| match cards.contains(id) {
            true => Card::Forgotten,
            false => Card::There,
        };
        match kernel_lease::try_acquire(&dir, LEASE)? {
            Some(lease) => {
                settle(&dir, &lease, at, &card, cancel)?;
            }
            None => done = false,
        }
    }
    Ok(done)
}

/// A ledger, whose it is and how it stands.
pub(crate) struct Ledger {
    pub(crate) dir: TrustedDirectory,
    pub(crate) agent: String,
    pub(crate) stand: (PathBuf, SystemTime, u64),
}

/// The ledgers of all persons, and whether one of them cannot be read.
pub(crate) fn ledgers(base: &Path, cancel: &Cancel) -> Result<(Vec<Ledger>, bool), EngineError> {
    let root = there(TrustedDirectory::open(base).and_then(|base| base.open_child(ROOT)))?;
    let (mut found, mut unread) = (Vec::new(), false);
    let Some(root) = root else {
        return Ok((found, unread));
    };
    for entry in fs::read_dir(root.path()).map_err(StoreError::from)? {
        let entry = entry.map_err(StoreError::from)?;
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let ledger = root
            .open_child(&name)
            .map_err(EngineError::from)
            .and_then(|dir| ledger(dir, cancel));
        cancel.check()?;
        match ledger {
            Ok(ledger) => found.extend(ledger),
            Err(_) => unread = true,
        }
    }
    Ok((found, unread))
}

fn ledger(dir: TrustedDirectory, cancel: &Cancel) -> Result<Option<Ledger>, EngineError> {
    let Some(file) = there(dir.open_file(PROPOSALS))? else {
        return Ok(None);
    };
    let file = file.metadata().map_err(StoreError::from)?;
    let at = file.modified().map_err(StoreError::from)?;
    let stand = (dir.path().join(PROPOSALS), at, file.len());
    let Some(bytes) = io::read(&dir, PROPOSALS, MAX_BYTES, cancel)? else {
        return Ok(None);
    };
    // The name of the directory is a hash, and one ledger has one agent.
    let entries = entries(committed(&bytes)?)?;
    let agent = entries.first().map(|(_, item)| {
        let agent = item["aclBindings"]["agentId"].as_str();
        agent.map(str::to_owned).ok_or(StoreError::Corrupt)
    });
    Ok(agent.transpose()?.map(|agent| Ledger { dir, agent, stand }))
}

fn there<T>(found: Result<T, StoreError>) -> Result<Option<T>, StoreError> {
    match found {
        Ok(found) => Ok(Some(found)),
        Err(StoreError::Io {
            kind: std::io::ErrorKind::NotFound,
        }) => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "ledgers written here")]
mod tests {
    use super::*;

    fn entry(id: &str, status: &str, cards: &[&str]) -> String {
        let item = json!({"id":id,"skillName":format!("skill-{id}"),"status":status,
            "description":"What the card said.","instructions":"Do what the card said.",
            "evidence":{"memoryIds":cards}});
        format!("{item}\n")
    }

    /// `f…` is forgotten, `g…` is gone and everything else is there.
    fn card(id: &str) -> Card {
        match id.as_bytes()[0] {
            b'f' => Card::Forgotten,
            b'g' => Card::Gone,
            _ => Card::There,
        }
    }

    fn after(ledger: &str) -> (Option<String>, Settled) {
        rest(ledger, "2026-12-30T00:00:00.000Z", &card).unwrap()
    }

    /// One forgotten card is enough, because the text was made from it. Of cards that only ended one that
    /// is left is enough to stay.
    #[test]
    fn an_open_proposal_goes_with_its_cards() {
        for (cards, stays) in [
            (vec!["a", "b"], true),
            (vec!["a", "g"], true),
            (vec!["g1", "g2"], false),
            (vec!["a", "b", "f"], false),
            (vec!["f"], false),
            // Not made from cards of this store.
            (vec![], true),
        ] {
            let other = entry("other", "pending_review", &["a"]);
            // An entry is written once more when its benefit is filled in.
            let first = entry("p", "pending_review", &cards);
            let again = first.replace("\"description\"", "\"benefit\":\"More.\",\"description\"");
            let ledger = [first, other.clone(), again].concat();
            let (left, settled) = after(&ledger);
            if stays {
                assert_eq!((left, settled), (None, Settled::default()), "{cards:?}");
            } else {
                assert_eq!(left, Some(other), "{cards:?}");
                assert_eq!(settled.withdrawn, 1, "{cards:?}");
            }
        }
    }

    /// Nothing is taken away from under whoever uses a skill. The note comes once and keeps its time.
    #[test]
    fn a_skill_in_use_is_only_noted_for_its_owner() {
        for status in ["active", "activation_partial"] {
            let ledger = entry("s", status, &["a", "f"]);
            let (left, settled) = after(&ledger);
            let left = left.unwrap();
            let item: Value = serde_json::from_str(&left).unwrap();
            assert_eq!(item["review"]["reason"], "evidence-forgotten");
            assert_eq!(item["instructions"], "Do what the card said.");
            assert_eq!(item["status"], status);
            assert_eq!(settled.for_review, 1);
            let later = rest(&left, "2027-01-01T00:00:00.000Z", &card).unwrap();
            assert_eq!(later, (None, Settled::default()));
            assert_eq!(after(&entry("s", status, &["g"])).0, None);
        }
    }

    /// The name still says what was turned down, the text is gone from every line.
    #[test]
    fn a_rejected_skill_keeps_its_name_alone() {
        let first = entry("r", "pending_review", &["f"]);
        let ledger = [first, entry("r", "rejected", &["f"])].concat();
        let (left, settled) = after(&ledger);
        let left = left.unwrap();
        assert!(!left.contains("the card said"), "{left}");
        assert_eq!(left.lines().count(), 1);
        let item: Value = serde_json::from_str(&left).unwrap();
        assert_eq!(
            (&item["skillName"], &item["status"]),
            (&json!("skill-r"), &json!("rejected"))
        );
        assert_eq!(settled.emptied, 1);
        assert_eq!(after(&left), (None, Settled::default()));
    }

    #[test]
    fn a_ledger_that_cannot_be_read_is_an_error() {
        for ledger in ["{\"id\":\"a\"\n", "[1]\n", "{\"status\":\"active\"}\n"] {
            assert_eq!(
                rest(ledger, "", &card),
                Err(StoreError::Corrupt),
                "{ledger}"
            );
        }
        // An append that was cut off is no line yet.
        assert_eq!(committed(b"{}\n{\"id\"").unwrap(), "{}\n");
        assert_eq!(committed(b"{\"id\"").unwrap(), "");
    }
}
