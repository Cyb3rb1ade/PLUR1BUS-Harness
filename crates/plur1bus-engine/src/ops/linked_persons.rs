//! `plur1bus memory person`: say whose a person of a plugin or of the Node engine is
//! (`control/linked-persons.json`, Z4). It runs without a Core; the CLI holds the locks of the home while
//! something is written. No card is changed, and without `apply` nothing is.
//!
//! Such a person is a hash and cannot be traced back, only tried: who knows channel, account and user id
//! computes it and compares. So the identities that are linked in the Harness are tried. Whatever none of
//! them gives stays open until the one who runs the command says whose it is, and what an identity proves
//! cannot be said otherwise. Nothing is guessed.
//!
//! The readable text and the document hold no card and no chat, and of a user id its last digits.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    path::{Path, PathBuf},
};

use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    context::{
        harness_user_principal,
        linked_persons::{is_former, Link, LinkedPersons, Proof},
        principal_key,
    },
    contract::StoreError,
    recall::origin::{
        accounts::{ChatAccounts, CHANNEL},
        is_user, RowOrigin,
    },
    store::{OpenMode, Store},
    verify::inventory,
    workspace_key::{store_base, Failure},
};

/// Schema id of the `--json` document.
pub const SCHEMA: &str = "memory.person/1";
/// The channel of the terminal. Its caller is the owner of the installation.
const TERMINAL: &str = "cli";
/// What the host of the plugin calls an account nobody gave a name.
const UNNAMED: &str = "default";

/// The persons of the Harness and what is linked to them, as the CLI reads them from the Core's files.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct People {
    /// Everybody somebody can be.
    pub people: Vec<Human>,
    /// The identities that are linked now, and the terminal the command runs in.
    pub identities: Vec<Identity>,
}

/// One person of the Harness.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Human {
    /// The id, as `plur1bus user ls` shows it.
    pub id: String,
    /// The name, for the readable text alone.
    pub name: String,
}

/// Who somebody is on a channel.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Identity {
    /// The channel, `cli` for the terminal.
    pub channel: String,
    /// The account of the bot, or the computer.
    pub account_id: String,
    /// The user of the channel, or of the computer.
    pub user_id: String,
    /// Whose identity it is.
    pub person_id: String,
}

/// What to do.
#[derive(Debug)]
pub enum Action {
    /// Say who is in the store and whose each is.
    Show,
    /// Say whose one is, or let everybody count whom an identity proves.
    Set {
        /// The one, as `show` names it.
        former: Option<String>,
        /// The id of the person of the Harness.
        person: Option<String>,
    },
    /// Take one back, or the file as a whole.
    Clear {
        /// The one, as `show` names it.
        former: Option<String>,
    },
}

/// One call of the command.
#[derive(Debug)]
pub struct Request {
    /// The Harness home.
    pub home: PathBuf,
    /// What to do.
    pub action: Action,
    /// Who there is.
    pub people: People,
    /// Write; otherwise only say what would change.
    pub apply: bool,
    /// The time now, in milliseconds.
    pub now_ms: i64,
}

/// What the command answers.
#[derive(Debug)]
pub struct Outcome {
    /// The `--json` document.
    pub value: Value,
    /// The readable form.
    pub human: String,
}

fn failure(error: &'static str, reason: &'static str, message: impl Into<String>) -> Failure {
    Failure {
        error,
        reason,
        message: message.into(),
    }
}

fn unreadable(_: StoreError) -> Failure {
    failure(
        "E_STORAGE",
        "store-unreadable",
        "the memory store cannot be read; `plur1bus import verify` says which part",
    )
}

fn unusable(_: StoreError) -> Failure {
    failure(
        "E_CONFLICT",
        "linked-persons-unusable",
        "control/linked-persons.json in the store cannot be used, so nobody is anybody of the old installation; take it away with `plur1bus memory person clear --apply`, then set them again",
    )
}

fn not_written(_: StoreError) -> Failure {
    failure(
        "E_STORAGE",
        "linked-persons-not-written",
        "the change could not be written; check space and rights, then run the same command again",
    )
}

fn not_found() -> Failure {
    failure(
        "E_NOT_FOUND",
        "linked-person-not-found",
        "the store has no such person; `plur1bus memory person show` lists them",
    )
}

/// The short name of a person of the old installation.
fn id_of(former: &str) -> String {
    let hash = former.rsplit(':').next().unwrap_or_default();
    format!("fp-{}", hash.get(..12).unwrap_or(hash))
}

/// What the store has of one of them.
#[derive(Debug, Default)]
struct Found {
    /// Cards shared with the person.
    shared: usize,
    /// Those of them in a table a plugin wrote, which the engine does not read yet.
    closed: usize,
    reminders: usize,
    /// Private cards without a person from the direct chat with this user.
    private: usize,
    agents: BTreeSet<String>,
}

impl Found {
    /// Something waits for the answer. Private cards are read without it.
    fn waits(&self) -> bool {
        self.shared + self.reminders > 0
    }

    fn amounts(&self) -> String {
        let some = |count: usize, one: &str, more: &str| {
            let plural = if count == 1 { "" } else { "s" };
            (count > 0).then(|| format!("{count} {one}{plural}{more}"))
        };
        let amounts = [
            some(self.shared, "shared card", ""),
            some(self.reminders, "reminder", ""),
            some(self.private, "private card", " from the direct chat"),
        ];
        let amounts: Vec<_> = amounts.into_iter().flatten().collect();
        if amounts.is_empty() {
            "nothing in the store any more".to_owned()
        } else {
            amounts.join(", ")
        }
    }
}

/// Who is in a store under a name of the old installation.
#[derive(Debug, Default)]
struct Survey {
    found: BTreeMap<String, Found>,
    /// The users of the direct chats in it, by the name they have there, with account and user id.
    chats: BTreeMap<String, (String, String)>,
}

impl Survey {
    fn take(base: &Path) -> Result<Self, StoreError> {
        let mut survey = Self::default();
        let base = match base.canonicalize() {
            Ok(base) => base,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(survey),
            Err(error) => return Err(error.into()),
        };
        // A card can lie in two namespaces, and in a generation beside them.
        let mut seen = HashSet::new();
        let own = inventory::agent_tables(&base)
            .into_iter()
            .map(|it| (it, true));
        let shared = inventory::shared_tables(&base).into_iter();
        for (path, private) in own.chain(shared.map(|it| (it, false))) {
            let place = path.file_name().unwrap_or_default().to_os_string();
            let store = Store::open(&path, OpenMode::ReadOnly, None)?;
            let closed = store.origin_unverified_now()?;
            for row in store.filed_rows()? {
                let chat = RowOrigin::new(&row.session_key, &row.origin);
                let user = chat.direct_user();
                let user = user.map(|(account, user)| (account.to_owned(), user.to_owned()));
                let by_chat = user.map(|(account, user)| {
                    let former = principal_key(CHANNEL, &account, &user);
                    survey.chats.insert(former.clone(), (account, user));
                    former
                });
                // Nobody gets to see the dream of an old installation, whoever it was.
                if row.dream || !seen.insert((place.clone(), row.id.clone())) {
                    continue;
                }
                let former = if is_former(&row.owner) {
                    row.owner.clone()
                } else {
                    match by_chat {
                        Some(former) if private && row.owner.is_empty() && !row.reminder => former,
                        _ => continue,
                    }
                };
                let found = survey.found.entry(former).or_default();
                if row.owner.is_empty() {
                    found.private += 1;
                } else if row.reminder {
                    found.reminders += 1;
                } else {
                    found.shared += 1;
                    found.closed += usize::from(closed);
                }
                found.agents.insert(row.agent);
            }
        }
        Ok(survey)
    }

    /// Channel, account and the end of the user id, where a direct chat in the store says them.
    fn known_as(&self, former: &str) -> Option<(&str, String)> {
        let (account, user) = self.chats.get(former)?;
        let end = user.len().checked_sub(4).filter(|end| *end > 0);
        let end = end.and_then(|end| user.get(end..)).unwrap_or_default();
        Some((account, format!("…{end}")))
    }
}

/// Whose somebody is by the identities that are linked now, as id of the person.
struct Proofs(BTreeMap<String, (String, Proof)>);

impl Proofs {
    fn of(people: &People, survey: &Survey, names: &ChatAccounts) -> Self {
        let mut proofs = BTreeMap::new();
        for it in &people.identities {
            let proof = if it.channel == TERMINAL {
                Proof::Terminal
            } else {
                Proof::Identity
            };
            let former = principal_key(&it.channel, &it.account_id, &it.user_id);
            proofs.insert(former, (it.person_id.clone(), proof));
        }
        // The Harness knows a bot by its id, the plugin by the name somebody gave the account. The user
        // is the same one: Telegram gives everybody one id, for all bots.
        let telegram = || people.identities.iter().filter(|it| it.channel == CHANNEL);
        let mut accounts: BTreeSet<_> = names.names().collect();
        accounts.insert(UNNAMED);
        accounts.extend(survey.chats.values().map(|(account, _)| account.as_str()));
        accounts.extend(telegram().map(|it| it.account_id.as_str()));
        let mut users = BTreeMap::<&str, BTreeSet<&str>>::new();
        for it in telegram() {
            users.entry(&it.user_id).or_default().insert(&it.person_id);
        }
        for (user, persons) in users {
            // Linked to two persons, it says nothing about an account that is linked to none.
            let (Some(person), 1) = (persons.first(), persons.len()) else {
                continue;
            };
            if !is_user(CHANNEL, user) {
                continue;
            }
            for account in &accounts {
                proofs
                    .entry(principal_key(CHANNEL, account, user))
                    .or_insert_with(|| ((*person).to_owned(), Proof::SameUser));
            }
        }
        Self(proofs)
    }

    fn get(&self, former: &str) -> Option<&(String, Proof)> {
        self.0.get(former)
    }
}

/// How many are open, for `import verify` and `1staid`: those for whom something waits.
#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Open {
    /// Persons of an old installation in the store.
    pub persons: usize,
    /// Those of whom nobody has said whose they are.
    pub open: usize,
    /// The cards that were shared with these.
    pub cards: usize,
    /// Their reminders.
    pub reminders: usize,
    /// The file is there and cannot be used, so it says nothing about anybody.
    pub unusable: bool,
}

impl Open {
    /// Count them in the store at `base`.
    ///
    /// # Errors
    ///
    /// A table that cannot be read.
    pub fn count(base: &Path) -> Result<Self, StoreError> {
        let file = LinkedPersons::read(base);
        let mut open = Self {
            unusable: file.is_err(),
            ..Self::default()
        };
        let known = file.ok().flatten().unwrap_or_default();
        for (former, found) in Survey::take(base)?.found {
            if !found.waits() {
                continue;
            }
            open.persons += 1;
            if known.get(&former).is_none() {
                open.open += 1;
                open.cards += found.shared;
                open.reminders += found.reminders;
            }
        }
        Ok(open)
    }

    /// The same for the store of a Harness home.
    ///
    /// # Errors
    ///
    /// A home without a readable configuration or a table that cannot be read.
    pub fn count_in(home: &Path) -> Result<Self, Failure> {
        Self::count(&store_base(home)?).map_err(unreadable)
    }
}

/// Run the command.
///
/// # Errors
///
/// A store or a file that cannot be read or written, somebody the store or the Harness does not have, and
/// a statement that nothing proves or that an identity contradicts.
pub fn run(request: &Request) -> Result<Outcome, Failure> {
    run_in(&store_base(&request.home)?, request)
}

/// The same for a store base that is known.
pub(crate) fn run_in(base: &Path, request: &Request) -> Result<Outcome, Failure> {
    let file = LinkedPersons::read(base);
    if matches!(request.action, Action::Clear { former: None }) {
        return clear_all(base, &file, request.apply);
    }
    let survey = Survey::take(base).map_err(unreadable)?;
    // Without it the names in the store are left.
    let names = ChatAccounts::read(base).ok().flatten().unwrap_or_default();
    let view = View {
        proofs: Proofs::of(&request.people, &survey, &names),
        people: &request.people,
        survey,
    };
    match &request.action {
        Action::Show => Ok(view.show(file)),
        Action::Set { former, person } => {
            let known = file.map_err(unusable)?.unwrap_or_default();
            view.set(base, known, former.as_deref(), person.as_deref(), request)
        }
        Action::Clear { former } => {
            let known = file.map_err(unusable)?.unwrap_or_default();
            view.clear(base, known, former.as_deref().unwrap_or_default(), request)
        }
    }
}

struct View<'a> {
    survey: Survey,
    proofs: Proofs,
    people: &'a People,
}

impl View<'_> {
    /// The person of the Harness with this principal, as id and name.
    fn person(&self, principal: &str) -> Option<&Human> {
        let mut people = self.people.people.iter();
        people.find(|it| harness_user_principal(&it.id) == principal)
    }

    fn name(&self, id: &str) -> String {
        let human = self.people.people.iter().find(|it| it.id == id);
        human.map_or_else(|| id.to_owned(), |it| format!("{} ({})", it.name, it.id))
    }

    /// Who is meant by what `show` said, or by the name itself.
    fn find<'b>(
        &self,
        said: &str,
        known: impl Iterator<Item = &'b str>,
    ) -> Result<String, Failure> {
        let said = said.trim();
        let all: BTreeSet<_> = known
            .map(str::to_owned)
            .chain(self.survey.found.keys().cloned())
            .collect();
        let mut matching = all
            .into_iter()
            .filter(|former| former == said || id_of(former) == said);
        match (matching.next(), matching.next()) {
            (Some(former), None) => Ok(former),
            _ => Err(not_found()),
        }
    }

    fn title(&self, former: &str) -> String {
        let nothing = Found::default();
        let found = self.survey.found.get(former).unwrap_or(&nothing);
        let who = self.survey.known_as(former);
        let who = who.map(|(account, user)| format!(" {CHANNEL} {account}, user {user}:"));
        let agents: Vec<_> = found.agents.iter().map(String::as_str).collect();
        let agents = if agents.is_empty() {
            String::new()
        } else {
            format!(" ({})", agents.join(", "))
        };
        let who = who.unwrap_or_else(|| ":".to_owned());
        format!("{}{who} {}{agents}", id_of(former), found.amounts())
    }

    fn row(&self, former: &str) -> Value {
        let nothing = Found::default();
        let found = self.survey.found.get(former).unwrap_or(&nothing);
        let who = self.survey.known_as(former);
        json!({"id":id_of(former), "sharedCards":found.shared, "closedCards":found.closed,
            "reminders":found.reminders, "privateCards":found.private, "agents":found.agents,
            "channel":who.as_ref().map(|_| CHANNEL), "account":who.as_ref().map(|it| it.0),
            "user":who.as_ref().map(|it| &it.1)})
    }

    fn show(&self, file: Result<Option<LinkedPersons>, StoreError>) -> Outcome {
        let state = match &file {
            Ok(None) => "none",
            Ok(Some(_)) => "ok",
            Err(_) => "unusable",
        };
        let known = file.ok().flatten().unwrap_or_default();
        let mut all: BTreeSet<_> = known.iter().map(|(former, _)| former).collect();
        all.extend(self.survey.found.keys().map(String::as_str));
        let (mut lines, mut rows) = (Vec::new(), Vec::new());
        for former in all {
            let link = known.get(former);
            let proof = self.proofs.get(former);
            let mut row = self.row(former);
            lines.push(self.title(former));
            let person = link.map(|link| self.person(&link.person));
            let proved = |link: &Link| {
                proof.is_some_and(|(id, _)| harness_user_principal(id) == link.person)
            };
            let (state, text) = match (link, proof) {
                (Some(link), _) => {
                    let who = person.flatten().map_or_else(
                        || "somebody this Harness does not have any more".to_owned(),
                        |it| self.name(&it.id),
                    );
                    let how = match link.proof {
                        Proof::Stated => "as was said",
                        _ if proved(link) => "as an identity proves",
                        _ => "but no identity proves it any more: `clear` it if the link was wrong",
                    };
                    ("assigned", format!("is {who}, {how}"))
                }
                (None, Some((id, proof))) => (
                    "provable",
                    format!(
                        "not assigned; {} gives {}: `plur1bus memory person set --apply`",
                        reason(*proof),
                        self.name(id)
                    ),
                ),
                (None, None) => (
                    "open",
                    "not assigned, and no linked identity says whose it is".to_owned(),
                ),
            };
            lines.push(format!("    {text}"));
            row["state"] = state.into();
            row["personId"] = match (person.flatten(), proof) {
                (Some(human), _) => human.id.as_str().into(),
                (None, Some((id, _))) if link.is_none() => id.as_str().into(),
                _ => Value::Null,
            };
            row["proof"] = link
                .map(|link| link.proof)
                .or(proof.map(|(_, proof)| *proof))
                .map(Proof::as_str)
                .into();
            row["proved"] = link.map_or(proof.is_some(), proved).into();
            rows.push(row);
        }
        if rows.is_empty() {
            lines.push("the store has nobody of an old installation".into());
        }
        if state == "unusable" {
            lines.push("control/linked-persons.json cannot be used, so nobody is anybody".into());
        }
        Outcome {
            value: json!({"action":"show", "file":state, "persons":rows}),
            human: lines.join("\n"),
        }
    }

    fn set(
        &self,
        base: &Path,
        mut known: LinkedPersons,
        former: Option<&str>,
        person: Option<&str>,
        request: &Request,
    ) -> Result<Outcome, Failure> {
        let mut changes = Vec::new();
        match (former, person) {
            (None, None) => {
                let open = self.survey.found.keys();
                let open = open.filter(|former| known.get(former).is_none());
                for former in open {
                    if let Some((id, proof)) = self.proofs.get(former) {
                        changes.push((former.clone(), id.clone(), *proof));
                    }
                }
            }
            (None, Some(_)) => {
                return Err(failure(
                    "E_INVALID_PARAMS",
                    "linked-person-unnamed",
                    "say as well who of the old installation that is: `--former <id>`, as `plur1bus memory person show` lists them",
                ))
            }
            (Some(former), person) => {
                let former = self.find(former, known.iter().map(|(former, _)| former))?;
                let proof = self.proofs.get(&former);
                let (id, proof) = match (person, proof) {
                    (None, Some((id, proof))) => (id.clone(), *proof),
                    (None, None) => {
                        return Err(failure(
                            "E_CONFLICT",
                            "linked-person-unproved",
                            "no linked identity says whose that is. If you know it, say so with `--person <id>` (`plur1bus user ls`), or link the identity first",
                        ))
                    }
                    (Some(said), proof) => {
                        let said = said.trim();
                        if !self.people.people.iter().any(|it| it.id == said) {
                            return Err(failure(
                                "E_NOT_FOUND",
                                "linked-person-unknown",
                                "this Harness has no such person; `plur1bus user ls` lists them",
                            ));
                        }
                        match proof {
                            Some((id, _)) if id != said => {
                                return Err(failure(
                                    "E_CONFLICT",
                                    "linked-person-proved-otherwise",
                                    "a linked identity proves that this is somebody else; take that link back first if it is wrong (`plur1bus user unlink`)",
                                ))
                            }
                            Some((id, proof)) => (id.clone(), *proof),
                            None => (said.to_owned(), Proof::Stated),
                        }
                    }
                };
                let principal = harness_user_principal(&id);
                let same = known
                    .get(&former)
                    .is_some_and(|link| link.person == principal && link.proof == proof);
                if !same {
                    changes.push((former, id, proof));
                }
            }
        }
        let applied = request.apply && !changes.is_empty();
        let mut lines = Vec::new();
        let mut rows = Vec::new();
        for (former, id, proof) in &changes {
            let before = known.get(former).map(|link| self.person(&link.person));
            let before = before.map(|human| {
                human.map_or_else(|| "somebody else".to_owned(), |it| self.name(&it.id))
            });
            let from = before.map_or_else(String::new, |before| format!(", until now {before}"));
            let how = match proof {
                Proof::Stated => "as you say; no linked identity proves it".to_owned(),
                proof => format!("{} proves it", reason(*proof)),
            };
            lines.push(self.title(former));
            lines.push(format!("    is {}{from}: {how}", self.name(id)));
            let mut row = self.row(former);
            row["personId"] = id.as_str().into();
            row["proof"] = proof.as_str().into();
            rows.push(row);
            known.set(
                former,
                Link {
                    person: harness_user_principal(id),
                    proof: *proof,
                    recorded_at: u64::try_from(request.now_ms).unwrap_or(0),
                },
            );
        }
        let closed: usize = changes
            .iter()
            .filter_map(|(former, ..)| Some(self.survey.found.get(former)?.closed))
            .sum();
        if closed > 0 {
            lines.push(format!(
                "{closed} of the shared cards lie in a table a plugin wrote; they are not read before the engine reads such tables at all"
            ));
        }
        if applied {
            known.write(base).map_err(not_written)?;
        }
        lines.push(if changes.is_empty() && former.is_some() {
            "that is said already".to_owned()
        } else if changes.is_empty() {
            "nobody to assign: what a linked identity proves is assigned already".to_owned()
        } else {
            ending(applied).to_owned()
        });
        Ok(self.outcome("set", &changes, rows, applied, &lines))
    }

    fn clear(
        &self,
        base: &Path,
        mut known: LinkedPersons,
        former: &str,
        request: &Request,
    ) -> Result<Outcome, Failure> {
        let former = self.find(former, known.iter().map(|(former, _)| former))?;
        let mut changes = Vec::new();
        let mut lines = vec![self.title(&former)];
        let mut rows = Vec::new();
        if let Some(link) = known.get(&former) {
            let id = self.person(&link.person).map(|human| human.id.clone());
            let who = id.as_deref().map_or_else(
                || "somebody this Harness does not have any more".to_owned(),
                |id| self.name(id),
            );
            lines.push(format!("    is no longer {who}"));
            let mut row = self.row(&former);
            row["personId"] = id.clone().into();
            row["proof"] = link.proof.as_str().into();
            rows.push(row);
            changes.push((former.clone(), id.unwrap_or_default(), link.proof));
        }
        let applied = request.apply && !changes.is_empty();
        if applied {
            known.clear(&former);
            known.write(base).map_err(not_written)?;
        }
        lines.push(if changes.is_empty() {
            "    is assigned to nobody".to_owned()
        } else {
            ending(applied).to_owned()
        });
        Ok(self.outcome("clear", &changes, rows, applied, &lines))
    }

    fn outcome(
        &self,
        action: &str,
        changes: &[(String, String, Proof)],
        rows: Vec<Value>,
        applied: bool,
        lines: &[String],
    ) -> Outcome {
        let count = |of: fn(&Found) -> usize| -> usize {
            let found = changes.iter().map(|change| &change.0);
            found
                .filter_map(|former| self.survey.found.get(former))
                .map(of)
                .sum()
        };
        Outcome {
            value: json!({"action":action, "changes":!changes.is_empty(), "applied":applied,
                "count":changes.len(), "cards":count(|it| it.shared),
                "reminders":count(|it| it.reminders), "persons":rows}),
            human: lines.join("\n"),
        }
    }
}

/// The way back from every state, also from a file that cannot be read. The store is not asked.
fn clear_all(
    base: &Path,
    file: &Result<Option<LinkedPersons>, StoreError>,
    apply: bool,
) -> Result<Outcome, Failure> {
    let count = file
        .as_ref()
        .ok()
        .map(|it| it.as_ref().map_or(0, LinkedPersons::len));
    let changes = !matches!(file, Ok(None));
    let applied = apply && changes;
    if applied {
        LinkedPersons::default().write(base).map_err(not_written)?;
    }
    let human = match count {
        _ if !changes => "nobody of the old installation is assigned".to_owned(),
        Some(count) => format!(
            "{count} assigned, all taken back; no card is changed\n{}",
            ending(applied)
        ),
        None => format!(
            "control/linked-persons.json cannot be used and is taken away\n{}",
            ending(applied)
        ),
    };
    Ok(Outcome {
        value: json!({"action":"clear", "changes":changes, "applied":applied, "count":count,
            "persons":[]}),
        human,
    })
}

fn reason(proof: Proof) -> &'static str {
    match proof {
        Proof::Identity => "a linked identity",
        Proof::SameUser => "a linked identity of the same Telegram user",
        Proof::Terminal => "the terminal of this computer",
        Proof::Stated => "somebody",
    }
}

fn ending(applied: bool) -> &'static str {
    if applied {
        "done"
    } else {
        "nothing was written; run it again with --apply, with the core stopped"
    }
}
