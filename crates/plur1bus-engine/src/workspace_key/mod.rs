//! `plur1bus memory workspace-key`: show, set, clear and repair the workspace key an agent keeps
//! (`control/workspace-keys.json`). It runs without a Core; the CLI holds the locks of the home
//! while something is changed. No card is rewritten.
//!
//! A key can hold a path and with it the name of a person. Messages and the JSON document name
//! keys by [`id_of`]; the readable text shows the path only when it is asked for, which the CLI does
//! for a terminal.

mod check;
pub(crate) mod findings;
mod render;
mod survey;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub use crate::context::workspace_keys::edit::Believe;
use crate::{
    capture::retained_work,
    context::workspace_keys::{
        edit::{directory_key, files, Dispute, Fault, KeyFile, Noted, Remains},
        Directories,
    },
    contract::{AgentId, EngineError, StoreError},
    neo::capture_journal::pending_work,
    ops::workspace_policy::{PolicyError, PolicyStore},
    store::{atomic_write::atomic_write, lock::JobLock, paths::secure_dir},
};
use survey::{Counts, Survey};

/// How long the lock of the file is honoured, as in the engine's own writer.
const LOCK_STALE: Duration = Duration::from_secs(30);
const LOCK: &str = "workspace-keys";

/// What to do.
#[derive(Debug)]
pub enum Action {
    /// Say what is fixed and what the store holds, for one agent or all.
    Show {
        /// The one agent.
        agent: Option<String>,
    },
    /// Let an agent keep a key found in the store.
    Set {
        /// The agent.
        agent: String,
        /// The key, as `show` names it.
        key: String,
        /// The agents that keep it as well.
        share_with: Vec<String>,
    },
    /// Take the key of an agent back.
    Clear {
        /// The agent.
        agent: String,
    },
    /// Bring the file and the notes in line again after one of them was lost or damaged.
    Repair {
        /// Which of the two to believe where they contradict each other: `file` or `notes`.
        from: Option<Believe>,
    },
    /// Say in what state the file is and what the engine found, without a look at the cards.
    Check,
}

/// Do what the plan with this revision says.
#[derive(Debug)]
pub struct Apply {
    /// `revision` of the plan.
    pub revision: String,
    /// A new directory for copies of the files that change.
    pub backup: PathBuf,
}

/// One call of the command.
#[derive(Debug)]
pub struct Request {
    /// The Harness home.
    pub home: PathBuf,
    /// What to do.
    pub action: Action,
    /// `None`: only say what would change.
    pub apply: Option<Apply>,
    /// Name the directories in the readable text.
    pub paths: bool,
}

/// What the command answers.
#[derive(Debug)]
pub struct Outcome {
    /// Schema id of the `--json` document.
    pub schema: &'static str,
    /// The `--json` document.
    pub value: Value,
    /// The readable form.
    pub human: String,
}

/// Why nothing was done. The message names agents and key ids, no path.
#[derive(Debug, PartialEq)]
pub struct Failure {
    /// Contract error code.
    pub error: &'static str,
    /// Stable reason.
    pub reason: &'static str,
    /// What to tell the user.
    pub message: String,
}

fn failure(error: &'static str, reason: &'static str, message: impl Into<String>) -> Failure {
    Failure {
        error,
        reason,
        message: message.into(),
    }
}

impl From<EngineError> for Failure {
    fn from(_: EngineError) -> Self {
        failure(
            "E_STORAGE",
            "store-unreadable",
            "the memory store cannot be read; `plur1bus import verify` says which part",
        )
    }
}

impl From<StoreError> for Failure {
    fn from(_: StoreError) -> Self {
        failure(
            "E_STORAGE",
            "workspace-keys-not-written",
            "the change could not be written completely; check space and rights, then run the same command again",
        )
    }
}

impl From<PolicyError> for Failure {
    fn from(_: PolicyError) -> Self {
        StoreError::Unavailable.into()
    }
}

/// The short name of a key: the same in every store, and without the path.
#[must_use]
pub fn id_of(key: &str) -> String {
    let digest = format!("{:x}", Sha256::digest(key.as_bytes()));
    format!("wk-{}", &digest[..12])
}

/// Where the agents of a Harness home work (`packages/core/src/paths.ts`, `workspaceDir`).
struct Home(PathBuf);

impl Directories for Home {
    fn directory(&self, agent: &AgentId) -> Result<Option<PathBuf>, EngineError> {
        let agents = self.0.join("agents");
        Ok(Some(agents.join(agent.as_str()).join("workspace")))
    }
}

/// Where a home keeps its memory, and the agents of its configuration.
struct Place {
    home: Home,
    base: PathBuf,
    root: PathBuf,
    neo: PathBuf,
    registered: BTreeSet<String>,
}

impl Place {
    fn open(home: &Path) -> Result<Self, Failure> {
        let unusable = || {
            failure(
                "E_CONFIG_INVALID",
                "config-unusable",
                "the configuration of this home cannot be used (see `plur1bus 1staid check`)",
            )
        };
        let home = crate::rpc::layout::trusted_home(home).map_err(|_| unusable())?;
        let (config, _) = crate::rpc::config::load(&home).map_err(|_| unusable())?;
        let base = crate::contract::configured_base(&config).ok_or_else(unusable)?;
        let root = crate::recall::namespace_routes::layout_root(&base, &config)
            .unwrap_or_else(|_| base.clone());
        let raw = serde_json::to_value(&config).map_err(|_| unusable())?;
        let neo = crate::rpc::engine::neo_directory(&raw["neo"], &base);
        let registered =
            plur1bus_config::read(&home.join("config.json")).map_err(|_| unusable())?;
        let registered = registered["agents"]
            .as_object()
            .into_iter()
            .flat_map(|agents| agents.keys().cloned())
            .collect();
        Ok(Self {
            home: Home(home),
            base,
            root,
            neo,
            registered,
        })
    }
}

/// The store base of a home, for a command that needs nothing else of it.
pub(crate) fn store_base(home: &Path) -> Result<PathBuf, Failure> {
    Ok(Place::open(home)?.base)
}

/// Where the agents of a home work now and the keys they file their cards under now, for a command that changes a file
/// in a workspace.
pub(crate) struct Workplaces {
    place: Place,
    keys: KeyFile,
}

impl Workplaces {
    pub(crate) fn open(home: &Path) -> Result<Self, Failure> {
        let place = Place::open(home)?;
        let keys = KeyFile::load(&place.base).map_err(|fault| refused(&fault))?;
        Ok(Self { place, keys })
    }

    pub(crate) fn base(&self) -> &Path {
        &self.place.base
    }

    /// The agents of the configuration and those with a fixed key.
    pub(crate) fn agents(&self) -> BTreeSet<String> {
        let mut agents = self.place.registered.clone();
        agents.extend(self.keys.agents());
        agents
    }

    /// The key of `agent` and its directory, which need not be there.
    pub(crate) fn of(&self, agent: &str) -> Result<Option<(String, PathBuf)>, EngineError> {
        let own = directory_key(&self.place.home, agent)?;
        let directory = own
            .as_deref()
            .and_then(|key| key.strip_prefix("workspace-dir:v1:"))
            .map(PathBuf::from);
        let fixed = self.keys.fixed(agent).map(|fixed| fixed.key.to_owned());
        Ok(fixed.or(own).zip(directory))
    }
}

fn refused(fault: &Fault) -> Failure {
    match fault {
        Fault::Gone => failure(
            "E_CONFLICT",
            "workspace-keys-gone",
            "control/workspace-keys.json is gone from the store, but notes say that there was one; put it back first: plur1bus memory workspace-key repair",
        ),
        Fault::Unusable => failure(
            "E_CONFLICT",
            "workspace-keys-unusable",
            "control/workspace-keys.json in the store cannot be used; put it right first: plur1bus memory workspace-key repair",
        ),
    }
}

/// Everything the command looks at, once.
struct Scene {
    home: Home,
    base: PathBuf,
    neo: PathBuf,
    keys: Result<KeyFile, Fault>,
    survey: Survey,
    /// The agents of the configuration, the store and the key file.
    agents: BTreeSet<String>,
}

impl Scene {
    fn open(home: &Path) -> Result<Self, Failure> {
        let Place {
            home,
            base,
            root,
            neo,
            registered: mut agents,
        } = Place::open(home)?;
        let mut survey = Survey::take(&base, &root, &neo);
        let keys = KeyFile::load(&base);
        agents.extend(survey.found.keys().cloned());
        agents.extend(survey.without_key.keys().cloned());
        if let Ok(keys) = &keys {
            // A namespace has a directory in the store like an agent; it holds no cards itself.
            let known = keys.known_agents()?;
            agents.extend(known.into_iter().filter(|name| keys.fixed(name).is_some()));
        }
        let mut assigned = BTreeSet::new();
        for agent in &agents {
            let own = directory_key(&home, agent)?;
            let mut known: BTreeSet<_> = own.iter().cloned().collect();
            known.extend(
                survey
                    .found
                    .get(agent)
                    .into_iter()
                    .flatten()
                    .map(|it| it.0.clone()),
            );
            if let Ok(keys) = &keys {
                known.extend(keys.fixed(agent).map(|fixed| fixed.key.to_owned()));
                if let Noted::Key(noted) = keys.noted(agent) {
                    known.insert(noted);
                }
            }
            let directory = own.as_deref();
            let directory = directory.and_then(|key| key.strip_prefix("workspace-dir:v1:"));
            survey.personal(&base, agent, &known, directory, &mut assigned);
        }
        survey.rest(&base, &assigned);
        Ok(Self {
            home,
            base,
            neo,
            keys,
            survey,
            agents,
        })
    }

    fn require_agent(&self, agent: &str) -> Result<(), Failure> {
        if self.agents.contains(agent) {
            return Ok(());
        }
        Err(failure(
            "E_AGENT_UNKNOWN",
            "agent-unknown",
            format!("neither the configuration nor the memory store knows agent {agent}"),
        ))
    }

    fn keys(&self) -> Result<&KeyFile, Failure> {
        self.keys.as_ref().map_err(refused)
    }

    fn directory_key(&self, agent: &str) -> Result<String, Failure> {
        let key = directory_key(&self.home, agent)?;
        Ok(key.unwrap_or_default())
    }

    /// The key that `agent` has with these entries.
    fn effective(&self, keys: &KeyFile, agent: &str) -> Result<String, Failure> {
        match keys.fixed(agent) {
            Some(fixed) => Ok(fixed.key.to_owned()),
            None => self.directory_key(agent),
        }
    }
}

/// Run one call.
///
/// # Errors
/// [`Failure`] when nothing was done, or when a write failed; the same call then finishes it.
pub fn run(request: &Request) -> Result<Outcome, Failure> {
    let scene = match &request.action {
        Action::Check => return check::run(&Place::open(&request.home)?),
        _ => Scene::open(&request.home)?,
    };
    match &request.action {
        Action::Check => check::run(&Place::open(&request.home)?),
        Action::Repair { from } => {
            let change = plan_repair(&scene, *from)?;
            finish(&scene, &change, request)
        }
        Action::Show { agent } => show(&scene, agent.as_deref(), request.paths),
        Action::Set {
            agent,
            key,
            share_with,
        } => {
            let change = plan_set(&scene, agent, key, share_with)?;
            finish(&scene, &change, request)
        }
        Action::Clear { agent } => {
            let change = plan_clear(&scene, agent)?;
            finish(&scene, &change, request)
        }
    }
}

fn counts_json(counts: Counts) -> Value {
    let files = counts.files;
    json!({"private":counts.private, "reminders":counts.reminders, "shared":counts.shared,
        "journalLines":counts.journal, "waitingConversations":counts.waiting,
        "unfinished":counts.open, "sessions":counts.sessions,
        "personalFiles":{"knowledge":files.knowledge, "style":files.voice,
            "skillProposals":files.skills, "mood":files.mood}})
}

fn show(scene: &Scene, only: Option<&str>, paths: bool) -> Result<Outcome, Failure> {
    if let Some(agent) = only {
        scene.require_agent(agent)?;
    }
    let mut views = Vec::new();
    for agent in &scene.agents {
        if only.is_none_or(|only| only == agent) {
            views.push(view(scene, agent)?);
        }
    }
    let file = match &scene.keys {
        Ok(keys) if keys.is_empty() => "none",
        Ok(_) => "ok",
        Err(Fault::Gone) => "gone",
        Err(Fault::Unusable) => "unusable",
    };
    let agents: Vec<_> = views.iter().map(View::json).collect();
    Ok(Outcome {
        schema: "memory.workspace-key.show/1",
        value: json!({"file":file, "agents":agents, "unreadable":scene.survey.unreadable,
            "unassignedFolders":scene.survey.unassigned}),
        human: render::show(file, &views, &scene.survey, paths),
    })
}

/// What one agent has under one key, and the cards the workspace shares.
struct Under {
    counts: Counts,
    /// All shared cards of the workspace and the other agents they come from.
    workspace: Option<(u64, Vec<String>)>,
}

/// One agent as `show` presents it.
struct View {
    agent: String,
    fixed: Option<(String, bool, Vec<String>)>,
    /// The note names another key, or cannot be read.
    contradicted: bool,
    directory: String,
    /// Every key with something under it, the fixed one and that of the directory.
    keys: BTreeMap<String, Under>,
    without_key: u64,
}

fn view(scene: &Scene, agent: &str) -> Result<View, Failure> {
    let survey = &scene.survey;
    let directory = scene.directory_key(agent)?;
    let keys = scene.keys.as_ref().ok();
    let fixed = keys.and_then(|keys| keys.fixed(agent));
    let mut names: BTreeSet<&str> = BTreeSet::from([directory.as_str()]);
    names.extend(fixed.as_ref().map(|fixed| fixed.key));
    let found = survey.found.get(agent).into_iter().flatten();
    names.extend(
        found
            .filter(|(_, counts)| !counts.is_empty())
            .map(|(key, _)| key.as_str()),
    );
    let keys_of = names.into_iter().map(|key| {
        let workspace = survey.pools.get(key).map(|pool| {
            let others = pool.agents.iter().filter(|other| *other != agent);
            (pool.cards, others.cloned().collect())
        });
        let counts = survey.counts(agent, key);
        (key.to_owned(), Under { counts, workspace })
    });
    let keys_of = keys_of.collect();
    let contradicted = keys.is_some_and(|keys| match keys.noted(agent) {
        Noted::No => false,
        Noted::Key(noted) => fixed.as_ref().is_none_or(|fixed| fixed.key != noted),
        Noted::Unreadable => true,
    });
    Ok(View {
        agent: agent.to_owned(),
        fixed: fixed.map(|f| (f.key.to_owned(), f.given, f.shared_with.to_vec())),
        contradicted,
        directory,
        keys: keys_of,
        without_key: survey.without_key.get(agent).copied().unwrap_or(0),
    })
}

impl View {
    fn json(&self) -> Value {
        let keys: Vec<_> = self
            .keys
            .iter()
            .map(|(key, under)| {
                let counts = under.counts;
                let mut entry = json!({"key":id_of(key), "directory":*key == self.directory,
                    "cards":counts_json(counts), "captureOff":counts.capture_off});
                if let Some((cards, others)) = &under.workspace {
                    entry["workspace"] = json!({"cards":cards, "otherAgents":others});
                }
                entry
            })
            .collect();
        let fixed = self.fixed.as_ref().map(|(key, given, shared)| {
            json!({"key":id_of(key), "source":if *given {"import"} else {"recorded"},
                "sharedWith":shared})
        });
        json!({"agentId":self.agent, "fixed":fixed, "contradicted":self.contradicted,
            "directory":id_of(&self.directory), "keys":keys, "cardsWithoutKey":self.without_key})
    }
}

/// What one agent gets and gives up.
struct Step {
    agent: String,
    from: String,
    to: String,
    /// Its capture is off today and would not be under the new key; it is switched off there.
    keep_off: bool,
    /// Recall is refused before and after because of a plugin's tables.
    locked: bool,
}

/// What a repair says beside its steps.
struct Repair {
    /// Who was believed.
    from: Believe,
    /// Everyone who keeps a key afterwards.
    kept: Vec<String>,
    /// The note cannot be read and there is no entry: the engine goes on refusing these.
    unknown: BTreeSet<String>,
    /// Refused all the same, because the key of one is the directory of another.
    refused: Vec<String>,
    /// Unfinished captures of the agents in the steps.
    waiting: Vec<String>,
}

struct Change {
    action: &'static str,
    /// The one agent the command names; a repair names none.
    agent: Option<String>,
    repair: Option<Repair>,
    after: KeyFile,
    /// The file has to be written.
    rewrite: bool,
    /// The agents whose note is brought in line.
    notes: BTreeSet<String>,
    steps: Vec<Step>,
    /// Something is left to write.
    pending: bool,
    undo: Vec<String>,
    /// Waiting captures that nobody can read, so nobody can say whose they are.
    unreadable: u64,
}

fn plan_set(
    scene: &Scene,
    agent: &str,
    wanted: &str,
    share_with: &[String],
) -> Result<Change, Failure> {
    let keys = scene.keys()?;
    let mut members = BTreeSet::from([agent.to_owned()]);
    members.extend(share_with.iter().cloned());
    for member in &members {
        scene.require_agent(member)?;
    }
    let key = find_key(scene, keys, &members, wanted)?;
    for member in &members {
        let known = keys.fixed(member).map(|fixed| fixed.key);
        let agrees = match keys.noted(member) {
            Noted::No => true,
            Noted::Unreadable => false,
            // Two answers, after an interruption or a change by hand: this command picks one.
            Noted::Key(noted) => noted == key || known == Some(&key) || known == Some(&noted),
        };
        if !agrees {
            return Err(failure(
                "E_CONFLICT",
                "workspace-key-contradicted",
                format!("the key file and the note of {member} name different keys; choose one of the two, or clear it first: plur1bus memory workspace-key clear --agent {member}"),
            ));
        }
        if member != agent && known.is_some_and(|known| known != key) {
            return Err(failure(
                "E_CONFLICT",
                "other-key-fixed",
                format!("{member} keeps another key; clear it first: plur1bus memory workspace-key clear --agent {member}"),
            ));
        }
    }
    let unnamed: Vec<_> = keys
        .holders(&key)
        .into_iter()
        .filter(|holder| !members.contains(*holder))
        .collect();
    if !unnamed.is_empty() {
        return Err(failure(
            "E_CONFLICT",
            "workspace-key-conflict",
            format!(
                "{} is the key of {}; to share the workspace, name everyone who keeps it: {}",
                id_of(&key),
                unnamed.join(", "),
                share_flags(
                    unnamed
                        .iter()
                        .copied()
                        .chain(share_with.iter().map(String::as_str))
                )
            ),
        ));
    }
    let after = keys.with(&key, &members, now_ms());
    change(scene, "set", agent, after, members)
}

fn plan_clear(scene: &Scene, agent: &str) -> Result<Change, Failure> {
    let keys = scene.keys()?;
    if keys.fixed(agent).is_none() && keys.noted(agent) == Noted::No {
        scene.require_agent(agent)?;
    }
    let after = keys.without(agent);
    change(
        scene,
        "clear",
        agent,
        after,
        BTreeSet::from([agent.to_owned()]),
    )
}

/// Bring file and notes in line. Nothing is refused because the result is not yet perfect: whoever is
/// refused now is not worse off, and `set` and `clear` need a file that can be used.
fn plan_repair(scene: &Scene, from: Option<Believe>) -> Result<Change, Failure> {
    let remains = Remains::read(&scene.base)?;
    let disputes = remains.disputes();
    let believe = match from {
        Some(Believe::File) if !remains.has_file() && !remains.is_nothing() => {
            return Err(failure(
                "E_CONFLICT",
                "workspace-keys-unreadable",
                "control/workspace-keys.json is gone or cannot be read, so only the notes are left: --from notes",
            ));
        }
        Some(believe) => believe,
        None if !disputes.is_empty() => return Err(choose(&disputes)),
        None if remains.has_file() => Believe::File,
        None => Believe::Notes,
    };
    if !remains.is_nothing() && !remains.has_file() && !remains.has_note() {
        return Err(failure(
            "E_CONFLICT",
            "workspace-keys-unreadable",
            "neither control/workspace-keys.json nor a note in _workspace-keys/ can be read; put both back from a backup. Without one, move both out of the store: the engine then looks for the keys as on a first start",
        ));
    }
    let after = remains.repaired(believe, now_ms());
    let unknown = remains.unknown(&after);
    let mut notes = after.agents();
    notes.extend(remains.notes.keys().cloned());
    notes.retain(|agent| !unknown.contains(agent));

    let mut steps = Vec::new();
    for Dispute { agent, file, note } in &disputes {
        let to = scene.effective(&after, agent)?;
        let own = scene.directory_key(agent)?;
        let given_up = if believe == Believe::File { note } else { file };
        let from = given_up.clone().unwrap_or(own);
        if from != to {
            steps.push(step(scene, agent, from, to, true)?);
        }
    }
    if let Some(before) = remains.file().filter(|_| remains.usable) {
        refuse_shut_out(scene, &before, &after, &BTreeSet::new())?;
    }
    let mut refused = Vec::new();
    for agent in scene.agents.iter().chain(&after.agents()) {
        if !refused.contains(agent) && !after.serves(&scene.home, agent)? {
            refused.push(agent.clone());
        }
    }
    let notes_behind = notes.iter().any(|agent| {
        let noted = remains.notes.get(agent).cloned().flatten();
        noted.as_deref() != after.fixed(agent).map(|fixed| fixed.key)
            || remains.notes.get(agent).is_some_and(Option::is_none)
    });
    let same = remains
        .file()
        .is_some_and(|before| after.same_entries(&before));
    let intact = remains.usable && same;
    let rewrite = !(intact || remains.is_nothing());
    let (waiting, unreadable) = waiting(scene, &steps)?;
    Ok(Change {
        action: "repair",
        agent: None,
        pending: rewrite || notes_behind,
        rewrite,
        repair: Some(Repair {
            from: believe,
            kept: after.agents().into_iter().collect(),
            unknown,
            refused,
            waiting: waiting.iter().map(Waiting::named).collect(),
        }),
        undo: Vec::new(),
        after,
        notes,
        steps,
        unreadable: if disputes.is_empty() { 0 } else { unreadable },
    })
}

/// File and notes contradict each other, and only a person can say who is right.
fn choose(disputes: &[Dispute]) -> Failure {
    let name = |key: &Option<String>| key.as_deref().map_or("no key".to_owned(), id_of);
    let lines: Vec<_> = disputes
        .iter()
        .map(|Dispute { agent, file, note }| {
            format!("{agent} (file: {}, note: {})", name(file), name(note))
        })
        .collect();
    failure(
        "E_CONFLICT",
        "workspace-keys-contradicted",
        format!(
            "the key file and the notes do not agree about {}. Say whom to believe: --from file or --from notes; with --dry-run each shows what it would do",
            lines.join(", ")
        ),
    )
}

fn share_flags<'a>(agents: impl Iterator<Item = &'a str>) -> String {
    let agents: BTreeSet<_> = agents.collect();
    let flags: Vec<_> = agents
        .iter()
        .map(|agent| format!("--share-with {agent}"))
        .collect();
    flags.join(" ")
}

/// The key named `wanted` among those that the store, the file or the directory give one of
/// `members`. Nothing else can be set: a key that nobody of them had would let them into a
/// workspace that is not theirs.
fn find_key(
    scene: &Scene,
    keys: &KeyFile,
    members: &BTreeSet<String>,
    wanted: &str,
) -> Result<String, Failure> {
    for member in members {
        let mut candidates = vec![scene.directory_key(member)?];
        candidates.extend(keys.fixed(member).map(|fixed| fixed.key.to_owned()));
        if let Noted::Key(noted) = keys.noted(member) {
            candidates.push(noted);
        }
        let found = scene.survey.found.get(member).into_iter().flatten();
        candidates.extend(found.map(|(key, _)| key.clone()));
        if let Some(key) = candidates.into_iter().find(|key| id_of(key) == wanted) {
            return Ok(key);
        }
    }
    let names: Vec<_> = members.iter().map(String::as_str).collect();
    Err(failure(
        "E_NOT_FOUND",
        "workspace-key-not-found",
        format!(
            "the store holds nothing of {} under this key; `plur1bus memory workspace-key show` lists the keys",
            names.join(", ")
        ),
    ))
}

/// Check what `after` means for everyone and put it together.
fn change(
    scene: &Scene,
    action: &'static str,
    agent: &str,
    after: KeyFile,
    notes: BTreeSet<String>,
) -> Result<Change, Failure> {
    let before = scene.keys()?;
    let mut steps = Vec::new();
    for member in &notes {
        let from = scene.effective(before, member)?;
        let to = scene.effective(&after, member)?;
        if from != to {
            steps.push(step(scene, member, from, to, false)?);
        }
    }
    refuse_shut_out(scene, before, &after, &notes)?;
    let unreadable = if steps.is_empty() {
        0
    } else {
        refuse_waiting(scene, &steps)?
    };
    let notes_behind = notes.iter().any(|member| {
        let wanted = after.fixed(member);
        match before.noted(member) {
            Noted::No => wanted.is_some(),
            Noted::Key(noted) => wanted.is_none_or(|fixed| fixed.key != noted),
            Noted::Unreadable => true,
        }
    });
    let rewrite = !after.same_entries(before);
    Ok(Change {
        action,
        agent: Some(agent.to_owned()),
        repair: None,
        rewrite,
        pending: notes_behind || rewrite,
        undo: undo(scene, before, &after, &notes),
        after,
        notes,
        steps,
        unreadable,
    })
}

/// `refused`: the engine serves the agent nothing today, so there is nothing to lose.
fn step(
    scene: &Scene,
    agent: &str,
    from: String,
    to: String,
    refused: bool,
) -> Result<Step, Failure> {
    let survey = &scene.survey;
    let directory = scene.directory_key(agent)?;
    let off = |key: &str| {
        survey.counts(agent, key).capture_off || survey.counts(agent, &directory).capture_off
    };
    let pool_locked = |key: &str| survey.pools.get(key).is_some_and(|pool| pool.locked);
    let locked = survey.locked.contains(agent) || pool_locked(&from);
    if pool_locked(&to) && !locked && !refused {
        return Err(failure(
            "E_CONFLICT",
            "workspace-pool-locked",
            format!("a plugin wrote the shared cards under {}, and the engine does not read such tables yet; {agent} is served today and would lose recall", id_of(&to)),
        ));
    }
    Ok(Step {
        keep_off: off(&from) && !off(&to),
        locked: locked || pool_locked(&to),
        agent: agent.to_owned(),
        from,
        to,
    })
}

/// Refuse what would leave an agent without service: one of `members` in any case, another one if
/// it is served today.
fn refuse_shut_out(
    scene: &Scene,
    before: &KeyFile,
    after: &KeyFile,
    members: &BTreeSet<String>,
) -> Result<(), Failure> {
    let mut agents = after.known_agents()?;
    agents.extend(scene.agents.iter().cloned());
    let mut out = Vec::new();
    for agent in &agents {
        let expected = after.fixed(agent).is_some() && members.contains(agent);
        if !after.serves(&scene.home, agent)? && (expected || before.serves(&scene.home, agent)?) {
            out.push(agent.as_str());
        }
    }
    if out.is_empty() {
        return Ok(());
    }
    Err(failure(
        "E_CONFLICT",
        "workspace-key-conflict",
        format!(
            "then the key of one agent would be the directory of another, and the engine would refuse {}; agents that work in one workspace have to be named together (--share-with)",
            out.join(", ")
        ),
    ))
}

/// Refuse while an agent that gets another key has unfinished captures: they are bound to the old
/// one and would be dropped. Those that are bound to the new one wait for just this.
fn refuse_waiting(scene: &Scene, steps: &[Step]) -> Result<u64, Failure> {
    let (waiting, unreadable) = waiting(scene, steps)?;
    if waiting.is_empty() {
        return Ok(unreadable);
    }
    // Without an entry the core leaves alone what was begun under another key than that of the
    // directory.
    let keys = scene.keys()?;
    let mut first = Vec::new();
    for found in waiting
        .iter()
        .filter(|found| keys.fixed(&found.agent).is_none())
    {
        let directory = scene.directory_key(&found.agent)?;
        let others = found.keys.iter().filter(|key| **key != directory);
        first.extend(others.map(|key| format!("{} of {}", id_of(key), found.agent)));
    }
    let advice = if first.is_empty() {
        "Start the core and let it finish them, at the latest after the next message of that person; then stop it and run this command again".to_owned()
    } else {
        format!(
            "They were begun under an earlier key, and the core does not touch them before that key is set: {}. Set it, start the core and let it finish them, at the latest after the next message of that person; then stop it and run this command again",
            first.join(", ")
        )
    };
    let waiting: Vec<_> = waiting.iter().map(Waiting::named).collect();
    Err(failure(
        "E_CONFLICT",
        "captures-pending",
        format!("unfinished captures of {}. {advice}", waiting.join(", ")),
    ))
}

/// Unfinished captures of one agent that its new key does not fit.
struct Waiting {
    agent: String,
    files: usize,
    keys: BTreeSet<String>,
}

impl Waiting {
    fn named(&self) -> String {
        format!("{} ({} files)", self.agent, self.files)
    }
}

/// The agents in `steps` with unfinished captures that the new key does not fit, and how many files
/// nobody can read.
fn waiting(scene: &Scene, steps: &[Step]) -> Result<(Vec<Waiting>, u64), Failure> {
    let (captures, unreadable) = retained_work(&scene.base)?;
    let (plans, unreadable_plans) = pending_work(&scene.neo)?;
    let waiting = steps.iter().filter_map(|step| {
        let bound = captures.iter().chain(&plans);
        let keys: Vec<_> = bound
            .filter(|(agent, key)| *agent == step.agent && *key != step.to)
            .map(|(_, key)| key.clone())
            .collect();
        (!keys.is_empty()).then(|| Waiting {
            agent: step.agent.clone(),
            files: keys.len(),
            keys: keys.into_iter().collect(),
        })
    });
    Ok((waiting.collect(), unreadable + unreadable_plans))
}

/// The commands that bring the entries back. One whose key left no trace cannot be named again.
fn undo(
    scene: &Scene,
    before: &KeyFile,
    after: &KeyFile,
    members: &BTreeSet<String>,
) -> Vec<String> {
    let mut commands = Vec::new();
    for member in members {
        let was = before.fixed(member);
        let same = |key: &str| after.fixed(member).is_some_and(|now| now.key == key);
        match was {
            Some(fixed) if same(fixed.key) => {}
            Some(fixed) => {
                let traces = !scene.survey.counts(member, fixed.key).is_empty()
                    || scene
                        .directory_key(member)
                        .is_ok_and(|key| key == fixed.key);
                if traces {
                    let shared = share_flags(fixed.shared_with.iter().map(String::as_str));
                    commands.push(
                        format!(
                            "plur1bus memory workspace-key set --agent {member} --key {} {shared}",
                            id_of(fixed.key)
                        )
                        .trim_end()
                        .to_owned(),
                    );
                }
            }
            None if after.fixed(member).is_some() => {
                commands.push(format!(
                    "plur1bus memory workspace-key clear --agent {member}"
                ));
            }
            None => {}
        }
    }
    commands
}

fn now_ms() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |now| i64::try_from(now.as_millis()).unwrap_or(i64::MAX))
}

impl Change {
    /// Changes with the file, a note, the switch for capture or the store.
    fn revision(&self, scene: &Scene) -> String {
        let mut hash = Sha256::new();
        for file in files(&scene.base).into_iter().chain([policy_file()]) {
            hash.update(file.to_string_lossy().as_bytes());
            hash.update(fs::read(scene.base.join(&file)).unwrap_or_default());
        }
        hash.update(self.steps_json(&scene.survey).to_string().as_bytes());
        format!("{:x}", hash.finalize())
    }

    fn steps_json(&self, survey: &Survey) -> Value {
        let side = |agent: &str, key: &str| {
            let pool = survey.pools.get(key);
            let others = pool.into_iter().flat_map(|pool| &pool.agents);
            json!({"key":id_of(key), "cards":counts_json(survey.counts(agent, key)),
                "workspaceCards":pool.map_or(0, |pool| pool.cards),
                "otherAgents":others.filter(|other| *other != agent).collect::<Vec<_>>()})
        };
        let steps = self.steps.iter().map(|step| {
            json!({"agentId":step.agent, "from":side(&step.agent, &step.from),
                "to":side(&step.agent, &step.to), "captureStaysOff":step.keep_off,
                "recallRefused":step.locked,
                "filesNoLongerRead":survey.counts(&step.agent, &step.from).files.total()})
        });
        steps.collect()
    }
}

fn policy_file() -> PathBuf {
    PathBuf::from("control/workspace-policy.json")
}

fn finish(scene: &Scene, change: &Change, request: &Request) -> Result<Outcome, Failure> {
    let revision = change.revision(scene);
    let mut backed_up = false;
    if let Some(apply) = &request.apply {
        if apply.revision != revision {
            return Err(failure(
                "E_CONFLICT",
                "workspace-keys-changed",
                "the store changed since the preview; run the command again",
            ));
        }
        if change.pending {
            backed_up = write(scene, change, &apply.backup)?;
        }
    }
    let applied = request.apply.is_some() && change.pending;
    let schema = match change.action {
        "set" => "memory.workspace-key.set/1",
        "clear" => "memory.workspace-key.clear/1",
        _ => "memory.workspace-key.repair/1",
    };
    let mut value = json!({"action":change.action, "agentId":change.agent, "changes":change.pending,
        "applied":applied, "backedUp":backed_up, "revision":revision,
        "agents":change.steps_json(&scene.survey), "unreadablePending":change.unreadable,
        "unreadable":scene.survey.unreadable, "unassignedFolders":scene.survey.unassigned,
        "undo":change.undo});
    if let Some(repair) = &change.repair {
        let kept = repair.kept.iter().filter_map(|agent| {
            let fixed = change.after.fixed(agent)?;
            Some(json!({"agentId":agent, "key":id_of(fixed.key), "sharedWith":fixed.shared_with}))
        });
        value["from"] = if repair.from == Believe::File {
            "file".into()
        } else {
            "notes".into()
        };
        value["kept"] = kept.collect();
        value["unknown"] = json!(repair.unknown);
        value["refused"] = json!(repair.refused);
        value["waiting"] = json!(repair.waiting);
    }
    Ok(Outcome {
        schema,
        value,
        human: render::change(change, &scene.survey, applied, request.paths),
    })
}

/// Copy, then write: the switch for capture, the file, the notes. In this order an interruption
/// leaves capture off rather than on. Returns whether there was something to copy.
fn write(scene: &Scene, change: &Change, backup: &Path) -> Result<bool, Failure> {
    let lease = JobLock::acquire(&scene.base.join("control"), LOCK, LOCK_STALE)
        .map_err(|_| StoreError::Busy)?;
    let mut copied = false;
    for file in files(&scene.base).into_iter().chain([policy_file()]) {
        let bytes = match fs::read(scene.base.join(&file)) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            bytes => bytes.map_err(StoreError::from)?,
        };
        let copy = backup.join(&file);
        secure_dir(copy.parent().unwrap_or(backup))?;
        atomic_write(&copy, &bytes).map_err(StoreError::from)?;
        copied = true;
    }
    let policy = PolicyStore::new(&scene.base)?;
    for step in change.steps.iter().filter(|step| step.keep_off) {
        let mut switch = json!({"agentId":step.agent, "workspaceIdentity":step.to});
        switch["expectedRevision"] = policy.get(&switch)?["revision"].clone();
        switch["directoryIdentity"] = scene.directory_key(&step.agent)?.into();
        switch["enabled"] = false.into();
        switch["actorId"] = "operator".into();
        policy.set(&switch, now_ms())?;
    }
    if !lease.is_owned() {
        return Err(StoreError::Busy.into());
    }
    change.after.store(change.rewrite, &change.notes)?;
    // What the engine said about these agents was about their keys of before. It is no part of the
    // change, so a failure is none of it.
    let _ = findings::replace(&scene.base, &change.notes, None);
    Ok(copied)
}

#[cfg(test)]
mod tests;
