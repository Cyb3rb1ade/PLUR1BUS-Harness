//! Bounded inventory of private native pending files; filenames and stored callers confer no grant.
use super::*;
use crate::neo::{
    caller::{self, Caller},
    derived_fields::{field, str_field, validate_object},
    embedding_drain::Impact,
    embedding_plan::waiting_owners,
    embedding_vectors, revision_io,
};
use crate::text::json::parse_json;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};
const MAX_CALLERS: usize = 512;

fn pending_kind(name: &str) -> Result<Option<&'static str>, StoreError> {
    // Atomic-write temporary siblings are uncommitted and never recovery authority.
    if !name.ends_with(".json") {
        return Ok(None);
    }
    let (suffix, prefix) = if let Some(s) = name.strip_prefix("native-capture-pending-") {
        (s, "native-capture-pending-")
    } else if let Some(s) = name.strip_prefix("native-episode-pending-") {
        (s, "native-episode-pending-")
    } else if let Some(s) = name.strip_prefix("native-embedding-pending-") {
        (s, "native-embedding-pending-")
    } else {
        return Ok(None);
    };
    let hash = suffix.strip_suffix(".json").ok_or(StoreError::Corrupt)?;
    if hash.len() != 64
        || !hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(StoreError::Corrupt);
    }
    Ok(Some(prefix))
}
fn active_caller(value: &Json, episode: bool) -> Result<Option<Caller>, StoreError> {
    validate_object(value)?;
    let raw = if episode {
        let plan = field(value, "plan")?;
        if plan == &Json::Null {
            return Ok(None);
        }
        validate_object(plan)?;
        field(plan, "caller")?
    } else {
        let Json::Array(groups) = field(value, "records")? else {
            return Err(StoreError::Corrupt);
        };
        if groups.len() != FILES.len() || groups.iter().any(|v| !matches!(v, Json::Array(_))) {
            return Err(StoreError::Corrupt);
        }
        if groups
            .iter()
            .all(|v| matches!(v, Json::Array(rows) if rows.is_empty()))
        {
            return Ok(None);
        }
        field(value, "caller")?
    };
    Ok(Some(caller::decode(raw)?))
}
/// The caller and ownership stored in a plan file, and the digest of the file.
type Planned = ((Caller, Json), String);
/// The three plan files a binding can have.
const PLAN_PREFIXES: [&str; 3] = [
    "native-capture-pending-",
    "native-episode-pending-",
    "native-embedding-pending-",
];
/// Whether something written at `at_ms` is past the seven-day bound of retained input at
/// `now_ms` (RE-D163), inclusive like the pin's pending TTL.
pub(in crate::neo) fn past_age_bound(at_ms: i64, now_ms: i64) -> bool {
    now_ms.saturating_sub(at_ms) > crate::capture::replay_guard::REPLAY_GUARD_TTL_MS
}
/// One owner binding's prepared plans in one workspace directory (RE-D159).
pub(in crate::neo) struct PendingPlans {
    /// Canonical workspace directory name under `workspaces/`.
    pub canonical: String,
    /// The binding digest shared by its capture, episode and embedding plan files.
    pub digest: String,
    /// The plan files present for this binding.
    pub files: Vec<String>,
    /// The stored caller and ownership proof, when a file holding them could be read.
    pub caller: Option<(Caller, Json)>,
    /// When the oldest plan file that holds content was written (its modification time,
    /// milliseconds since the epoch); None when no such time could be read.
    pub written_ms: Option<i64>,
    /// The plan files that hold content, by name, each with the digest of its bytes.
    pub contents: BTreeMap<String, String>,
}
impl PendingPlans {
    /// Which plans these are: attempts are counted for this content, not for the binding.
    fn identity(&self) -> String {
        let mut hash = Sha256::new();
        for (name, content) in &self.contents {
            hash.update(format!("{name}/{content}\n").as_bytes());
        }
        format!("{:x}", hash.finalize())
    }
    /// Keep the oldest modification time among the plan files that hold content.
    fn note_written(&mut self, at: Option<i64>) {
        self.written_ms = match (self.written_ms, at) {
            (Some(known), Some(at)) => Some(known.min(at)),
            (known, at) => known.or(at),
        };
    }
}
/// A plan file's own modification time; a link is not followed.
fn modified_ms(directory: &TrustedDirectory, name: &str) -> Option<i64> {
    let time = fs::symlink_metadata(directory.path().join(name))
        .ok()?
        .modified()
        .ok()?;
    let since = time.duration_since(std::time::UNIX_EPOCH).ok()?;
    i64::try_from(since.as_millis()).ok()
}
/// Prepared plans by owner binding. A file that cannot be read or attributed is counted,
/// kept and never fails anyone else's recovery; only cancellation and the root fail it.
pub(in crate::neo) struct PlanInventory {
    pub plans: Vec<PendingPlans>,
    pub unreadable: usize,
    /// Bindings whose plan files are all settled: no rows, nothing to recover.
    pub settled: usize,
}
/// What the current host and policy allow for one binding's prepared plans.
pub(in crate::neo) enum PlanAssessment {
    Ready,
    Revoked,
    Maintenance,
    /// The binding now resolves to another workspace, directory, proof or caller.
    Changed,
}
/// An agent and the workspace key that something is bound to, once for each.
type Bound = Vec<(String, String)>;
fn bound(caller: &Caller, ownership: &Json) -> (String, String) {
    let key = str_field(ownership, "workspaceIdentity");
    let key = key.map_or_else(|_| String::new(), JsString::to_utf8_lossy);
    (caller.principal.agent_id.to_string(), key)
}
/// The agent and the workspace key of each binding with a prepared plan, of every plan that waits for
/// its place and of a decision that was cut off, and how many files nobody can read. Looks only, and
/// needs no host; a missing root holds nothing.
/// The root need not have an ID yet: a restored store may not have been started since.
pub(crate) fn pending_work(neo: &Path) -> Result<(Bound, u64), EngineError> {
    let cancel = Cancel::never();
    let (mut pending, mut unreadable) = (Vec::new(), 0);
    let root = optional(TrustedDirectory::open(neo))?;
    let workspaces = root.map(|root| optional(root.open_child("workspaces")));
    let Some(workspaces) = workspaces.transpose()?.flatten() else {
        return Ok((pending, 0));
    };
    for workspace in fs::read_dir(workspaces.path()).map_err(StoreError::from)? {
        let workspace = workspace.map_err(StoreError::from)?;
        let Some(name) = workspace.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !workspace.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let directory = workspaces.open_child(&name)?;
        // One binding has up to three plan files.
        let mut bindings = BTreeSet::new();
        for file in fs::read_dir(directory.path()).map_err(StoreError::from)? {
            let file = file.map_err(StoreError::from)?.file_name();
            let Some(file) = file.to_str() else { continue };
            let caller = match pending_kind(file) {
                Ok(None) => continue,
                Ok(Some(prefix)) => CaptureJournal::plan_caller(&directory, file, prefix, &cancel)
                    .map(|caller| caller.map(|caller| (&file[prefix.len()..], caller))),
                Err(error) => Err(error.into()),
            };
            match caller {
                Ok(Some((binding, ((caller, ownership), _)))) => {
                    if bindings.insert(binding.to_owned()) {
                        pending.push(bound(&caller, &ownership));
                    }
                }
                Ok(None) => {}
                Err(_) => unreadable += 1,
            }
        }
        // A decision that was cut off is bound to the key, too.
        match revision_io::unfinished(&directory, &cancel) {
            Ok(Some(state)) => match field(&state, "caller").and_then(caller::decode) {
                Ok(caller) => {
                    pending.push(bound(&caller, field(&state, "ownership").unwrap_or(&state)));
                }
                Err(_) => unreadable += 1,
            },
            Ok(None) => {}
            Err(_) => unreadable += 1,
        }
        // Plans from before the root had an ID that wait for their place ([`root_adoption`]).
        let Some(waiting) = optional(directory.open_child(root_adoption::WAITING))? else {
            continue;
        };
        let Some(files) = optional(fs::read_dir(waiting.path()).map_err(StoreError::from))? else {
            continue;
        };
        for file in files {
            let file = file.map_err(StoreError::from)?.file_name();
            let Some(file) = file.to_str().filter(|file| file.ends_with(".json")) else {
                continue;
            };
            let kind = if file.ends_with(root_adoption::WAITING_EPISODE) {
                root_adoption::EPISODE
            } else {
                CAPTURE
            };
            match CaptureJournal::plan_caller(&waiting, file, kind, &cancel) {
                Ok(Some(((caller, ownership), _))) => pending.push(bound(&caller, &ownership)),
                Ok(None) => {}
                Err(_) => unreadable += 1,
            }
        }
    }
    Ok((pending, unreadable))
}
/// One prepared plan that is not finished, for `1staid check`.
pub(crate) struct OpenPlan {
    pub agent: String,
    /// `capture`, `episode` or `embedding`.
    pub kind: &'static str,
    pub written_ms: i64,
}
/// The prepared plans below the Neo root. Looks only; a file nobody can read is left out.
pub(crate) fn open_plans(neo: &Path) -> Result<Vec<OpenPlan>, EngineError> {
    let cancel = Cancel::never();
    let mut open = Vec::new();
    let root = optional(TrustedDirectory::open(neo))?;
    let workspaces = root.map(|root| optional(root.open_child("workspaces")));
    let Some(workspaces) = workspaces.transpose()?.flatten() else {
        return Ok(open);
    };
    for workspace in fs::read_dir(workspaces.path()).map_err(StoreError::from)? {
        let Ok(name) = workspace
            .map_err(StoreError::from)?
            .file_name()
            .into_string()
        else {
            continue;
        };
        let Ok(directory) = workspaces.open_child(&name) else {
            continue;
        };
        for file in fs::read_dir(directory.path()).map_err(StoreError::from)? {
            let Ok(file) = file.map_err(StoreError::from)?.file_name().into_string() else {
                continue;
            };
            let Ok(Some(prefix)) = pending_kind(&file) else {
                continue;
            };
            let plan = CaptureJournal::plan_caller(&directory, &file, prefix, &cancel);
            if let (Ok(Some(((caller, _), _))), Some(written_ms)) =
                (plan, modified_ms(&directory, &file))
            {
                open.push(OpenPlan {
                    agent: caller.principal.agent_id.to_string(),
                    kind: prefix
                        .trim_start_matches("native-")
                        .trim_end_matches("-pending-"),
                    written_ms,
                });
            }
        }
    }
    Ok(open)
}
/// The callers below the Neo root whose queue entries wait for a drain that takes this impact,
/// from the last capture plan of each binding. A process that ended after the answer and before the
/// drain leaves neither a plan nor a record, only these. Looks only: whoever drains for such a
/// caller asks the host, the policy and the deletions as ever. What cannot be read is left out.
pub(crate) fn waiting_callers(
    neo: &Path,
    impact: Impact,
    cancel: &Cancel,
) -> Result<Vec<(Principal, AgentContext)>, EngineError> {
    let mut waiting = Vec::new();
    let root = optional(TrustedDirectory::open(neo))?;
    let workspaces = root.map(|root| optional(root.open_child("workspaces")));
    let Some(workspaces) = workspaces.transpose()?.flatten() else {
        return Ok(waiting);
    };
    for workspace in fs::read_dir(workspaces.path()).map_err(StoreError::from)? {
        cancel.check()?;
        let name = workspace.map_err(StoreError::from)?.file_name();
        let Some(directory) = name
            .to_str()
            .and_then(|name| workspaces.open_child(name).ok())
        else {
            continue;
        };
        let owners = waiting_owners(&directory, impact, cancel).unwrap_or_default();
        if owners.is_empty() {
            continue;
        }
        for file in fs::read_dir(directory.path()).map_err(StoreError::from)? {
            let file = file.map_err(StoreError::from)?.file_name();
            let Some(file) = file.to_str() else { continue };
            if !matches!(pending_kind(file), Ok(Some(CAPTURE))) {
                continue;
            }
            let caller = || -> Result<Option<Caller>, EngineError> {
                let bytes = journal_io::bytes(&directory, file, cancel)?;
                let bytes = bytes.ok_or(StoreError::Corrupt)?;
                let text = std::str::from_utf8(&bytes).map_err(|_| StoreError::Corrupt)?;
                let plan = parse_json(text).map_err(|_| StoreError::Corrupt)?;
                let ownership = field(&plan, "ownership")?;
                let mut owner = [String::new(), String::new(), String::new()];
                for (to, key) in
                    owner
                        .iter_mut()
                        .zip(["agentId", "ownerUserId", "workspaceIdentity"])
                {
                    *to = str_field(ownership, key)?.to_utf8_lossy();
                }
                if !owners.contains(&owner) {
                    return Ok(None);
                }
                Ok(Some(caller::decode(field(&plan, "caller")?)?))
            };
            // One from before the plan kept its caller has none: the person's next turn drains.
            if let Ok(Some(caller)) = caller() {
                waiting.push((caller.principal, caller.agent));
            }
        }
    }
    Ok(waiting)
}
/// The agent and the workspace key of each session state, and how many files nobody can read.
pub(crate) fn session_owners(neo: &Path) -> Result<(Bound, u64), EngineError> {
    let (mut owners, mut unreadable) = (Vec::new(), 0);
    let root = optional(TrustedDirectory::open(neo))?;
    let workspaces = root.map(|root| optional(root.open_child("workspaces")));
    let Some(workspaces) = workspaces.transpose()?.flatten() else {
        return Ok((owners, 0));
    };
    for workspace in fs::read_dir(workspaces.path()).map_err(StoreError::from)? {
        let workspace = workspace.map_err(StoreError::from)?;
        let Some(name) = workspace.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !workspace.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let directory = workspaces.open_child(&name)?;
        for file in fs::read_dir(directory.path()).map_err(StoreError::from)? {
            let file = file.map_err(StoreError::from)?.file_name();
            let Some(file) = file.to_str().filter(|file| {
                file.starts_with(root_adoption::SESSIONS) && file.ends_with(".json")
            }) else {
                continue;
            };
            let owner = || -> Result<(String, String), EngineError> {
                let bytes = journal_io::bytes(&directory, file, &Cancel::never())?;
                let bytes = bytes.ok_or(StoreError::Corrupt)?;
                let text = std::str::from_utf8(&bytes).map_err(|_| StoreError::Corrupt)?;
                let value = parse_json(text).map_err(|_| StoreError::Corrupt)?;
                let ownership = field(&value, "ownership")?;
                let text = |key| Ok::<_, StoreError>(str_field(ownership, key)?.to_utf8_lossy());
                Ok((text("agentId")?, text("workspaceIdentity")?))
            };
            match owner() {
                Ok(owner) => owners.push(owner),
                Err(_) => unreadable += 1,
            }
        }
    }
    Ok((owners, unreadable))
}
impl CaptureJournal {
    /// Read-only inventory by owner binding; nothing is bound or replayed here.
    pub(in crate::neo) fn recovery_plans(
        &self,
        cancel: &Cancel,
    ) -> Result<PlanInventory, EngineError> {
        self.recovery_plans_within(cancel, journal_io::MAX_ROWS, None)
    }
    /// [`Self::recovery_plans`] of one workspace directory.
    pub(in crate::neo) fn recovery_plans_of(
        &self,
        canonical: &str,
        cancel: &Cancel,
    ) -> Result<PlanInventory, EngineError> {
        self.recovery_plans_within(cancel, journal_io::MAX_ROWS, Some(canonical))
    }
    /// [`Self::recovery_plans`] with an explicit bound of entries scanned per workspace
    /// directory. The bound belongs to each directory (RE-D162 / m2): a large workspace of
    /// one owner never cuts short the scan of another owner's directory.
    fn recovery_plans_within(
        &self,
        cancel: &Cancel,
        entries: usize,
        only: Option<&str>,
    ) -> Result<PlanInventory, EngineError> {
        cancel.check()?;
        self.root.assert_unchanged()?;
        let mut inventory = PlanInventory {
            plans: Vec::new(),
            unreadable: 0,
            settled: 0,
        };
        let Some(workspaces) = optional(self.root.open_child("workspaces"))? else {
            return Ok(inventory);
        };
        for entry in fs::read_dir(workspaces.path()).map_err(StoreError::from)? {
            cancel.check()?;
            let entry = entry.map_err(StoreError::from)?;
            let Ok(name) = entry.file_name().into_string() else {
                inventory.unreadable += 1;
                continue;
            };
            if only.is_some_and(|only| only != name) {
                continue;
            }
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => {}
                Ok(kind) if !kind.is_symlink() => continue,
                _ => {
                    inventory.unreadable += 1;
                    continue;
                }
            }
            let Ok(directory) = workspaces.open_child(&name) else {
                inventory.unreadable += 1;
                continue;
            };
            let Ok(items) = fs::read_dir(directory.path()) else {
                inventory.unreadable += 1;
                continue;
            };
            let mut found: Vec<PendingPlans> = Vec::new();
            let mut scanned = 0;
            for item in items {
                cancel.check()?;
                scanned += 1;
                if scanned > entries || found.len() >= MAX_CALLERS {
                    inventory.unreadable += 1;
                    break;
                }
                let Ok(filename) = item.map_err(StoreError::from)?.file_name().into_string() else {
                    inventory.unreadable += 1;
                    continue;
                };
                let prefix = match pending_kind(&filename) {
                    Ok(Some(prefix)) => prefix,
                    Ok(None) => continue,
                    Err(_) => {
                        inventory.unreadable += 1;
                        continue;
                    }
                };
                let digest = filename[prefix.len()..filename.len() - 5].to_owned();
                let caller = match Self::plan_caller(&directory, &filename, prefix, cancel) {
                    Ok(caller) => caller,
                    Err(EngineError::Cancelled(cancelled)) => {
                        return Err(EngineError::Cancelled(cancelled))
                    }
                    Err(_) => {
                        inventory.unreadable += 1;
                        continue;
                    }
                };
                let index = match found.iter().position(|plan| plan.digest == digest) {
                    Some(index) => index,
                    None => {
                        found.push(PendingPlans {
                            canonical: name.clone(),
                            digest,
                            files: Vec::new(),
                            caller: None,
                            written_ms: None,
                            contents: BTreeMap::new(),
                        });
                        found.len() - 1
                    }
                };
                if let Some((caller, content)) = caller {
                    found[index].note_written(modified_ms(&directory, &filename));
                    found[index].contents.insert(filename.clone(), content);
                    found[index].caller.get_or_insert(caller);
                }
                found[index].files.push(filename);
            }
            // A binding without a caller has only settled plan files: a capture plan
            // without rows, or an episode or embedding file whose plan is null. It holds no
            // turn content and nothing to recover; it is counted, not listed.
            let (active, settled): (Vec<_>, Vec<_>) =
                found.into_iter().partition(|plan| plan.caller.is_some());
            inventory.settled += settled.len();
            inventory.plans.extend(active);
        }
        self.root.assert_unchanged()?;
        cancel.check()?;
        Ok(inventory)
    }
    /// One binding's prepared plans as they are now, from its three plan file names; None
    /// when no file of it holds a plan any more. No directory is listed.
    pub(in crate::neo) fn binding_plans(
        &self,
        canonical: &str,
        digest: &str,
        cancel: &Cancel,
    ) -> Result<Option<PendingPlans>, EngineError> {
        cancel.check()?;
        self.root.assert_unchanged()?;
        let Some(workspaces) = optional(self.root.open_child("workspaces"))? else {
            return Ok(None);
        };
        let Some(directory) = optional(workspaces.open_child(canonical))? else {
            return Ok(None);
        };
        let mut plans = PendingPlans {
            canonical: canonical.to_owned(),
            digest: digest.to_owned(),
            files: Vec::new(),
            caller: None,
            written_ms: None,
            contents: BTreeMap::new(),
        };
        for prefix in PLAN_PREFIXES {
            let filename = format!("{prefix}{digest}.json");
            if pending_kind(&filename)? != Some(prefix)
                || journal_io::bytes(&directory, &filename, cancel)?.is_none()
            {
                continue;
            }
            match Self::plan_caller(&directory, &filename, prefix, cancel) {
                Ok(caller) => {
                    if let Some((caller, content)) = caller {
                        plans.note_written(modified_ms(&directory, &filename));
                        plans.contents.insert(filename.clone(), content);
                        plans.caller.get_or_insert(caller);
                    }
                    plans.files.push(filename);
                }
                Err(EngineError::Cancelled(cancelled)) => {
                    return Err(EngineError::Cancelled(cancelled))
                }
                // Unreadable: kept and counted by the inventory, never recovery authority.
                Err(_) => {}
            }
        }
        Ok(plans.caller.is_some().then_some(plans))
    }
    /// The key of the binding a caller's own journal writes use: its workspace directory
    /// under the Neo root and its binding digest. None for a caller the journal does not
    /// bind. This asks the host.
    pub(in crate::neo) fn binding_key(
        &self,
        principal: &Principal,
        agent: &AgentContext,
    ) -> Result<Option<String>, EngineError> {
        let binding = match self.bind(principal, agent) {
            Ok(binding) => binding,
            Err(EngineError::Store(StoreError::InvalidInput | StoreError::Unavailable)) => {
                return Ok(None)
            }
            Err(error) => return Err(error),
        };
        let digest = binding
            .file
            .strip_prefix("native-capture-pending-")
            .and_then(|name| name.strip_suffix(".json"))
            .ok_or(StoreError::Corrupt)?;
        Ok(Some(format!("{}/{digest}", binding.layout.canonical)))
    }
    /// The caller and ownership stored in one plan file, and the digest of the file; None for
    /// a settled (empty) plan.
    fn plan_caller(
        directory: &TrustedDirectory,
        filename: &str,
        prefix: &str,
        cancel: &Cancel,
    ) -> Result<Option<Planned>, EngineError> {
        let bytes = journal_io::bytes(directory, filename, cancel)?.ok_or(StoreError::Corrupt)?;
        let value = parse_json(std::str::from_utf8(&bytes).map_err(|_| StoreError::Corrupt)?)
            .map_err(|_| StoreError::Corrupt)?;
        let Some(caller) = active_caller(&value, prefix != "native-capture-pending-")? else {
            return Ok(None);
        };
        let ownership = field(&value, "ownership")?.clone();
        Ok(Some((
            (caller, ownership),
            format!("{:x}", Sha256::digest(&bytes)),
        )))
    }
    /// Check one binding's plans against the current host, policy and binding. Host and
    /// store errors are returned for classification; refusals are assessments.
    pub(in crate::neo) fn assess_plans(
        &self,
        plans: &PendingPlans,
        cancel: &Cancel,
    ) -> Result<PlanAssessment, EngineError> {
        cancel.check()?;
        let Some((caller, ownership)) = &plans.caller else {
            return Ok(PlanAssessment::Changed);
        };
        // Its channel was registered when the plan was made. Not yet again is no other caller.
        if RequestContext::waits_for_channel(&caller.principal) {
            return Err(crate::contract::HostError::Unavailable.into());
        }
        let ctx = RequestContext::build(&caller.principal, &caller.agent, self.host.as_ref())?;
        match self.policy.decision(&ctx)? {
            crate::capture::shared_scope::PolicyDecision::Allowed => {}
            crate::capture::shared_scope::PolicyDecision::Revoked => {
                return Ok(PlanAssessment::Revoked)
            }
            crate::capture::shared_scope::PolicyDecision::Maintenance => {
                return Ok(PlanAssessment::Maintenance)
            }
        }
        let binding = match self.bind(&caller.principal, &caller.agent) {
            Ok(binding) => binding,
            // A caller that no longer binds to a user workspace is a changed binding.
            Err(EngineError::Store(StoreError::InvalidInput)) => {
                return Ok(PlanAssessment::Changed)
            }
            Err(error) => return Err(error),
        };
        let expected = format!("native-capture-pending-{}.json", plans.digest);
        if binding.proof.kept() != ownership
            || binding.layout.canonical != plans.canonical
            || binding.file != expected
        {
            return Ok(PlanAssessment::Changed);
        }
        let Some(actual) = self.directory(&binding, false)? else {
            return Ok(PlanAssessment::Changed);
        };
        let listed = self
            .root
            .open_child("workspaces")?
            .open_child(&plans.canonical)?;
        if actual.identity_parts() != listed.identity_parts() {
            return Ok(PlanAssessment::Changed);
        }
        Ok(PlanAssessment::Ready)
    }
    /// Apply the age bound to one binding's plan files (RE-D163), under the workspace
    /// leases. The age is read again here, per file: only a plan file that holds content
    /// and is itself older than seven days is removed. A plan written since the inventory
    /// (the owner's own turn can add one at any time) stays, as does a settled file and one
    /// whose content or time cannot be read. Returns the number removed and whether a plan
    /// with content is left.
    pub(in crate::neo) fn discard_expired_plans(
        &self,
        plans: &PendingPlans,
        cancel: &Cancel,
    ) -> Result<(usize, bool), EngineError> {
        self.with_plan_leases(plans, cancel, |directory| {
            let now = self.host.now_ms();
            let (mut removed, mut left) = (0, false);
            for prefix in PLAN_PREFIXES {
                let file = format!("{prefix}{}.json", plans.digest);
                if journal_io::bytes(directory, &file, cancel)?.is_none() {
                    continue;
                }
                match Self::plan_caller(directory, &file, prefix, cancel) {
                    Ok(Some(_)) => {}
                    Err(EngineError::Cancelled(cancelled)) => {
                        return Err(EngineError::Cancelled(cancelled))
                    }
                    // Settled or unreadable: no content this bound could apply to.
                    Ok(None) | Err(_) => continue,
                }
                if !modified_ms(directory, &file).is_some_and(|at| past_age_bound(at, now)) {
                    left = true;
                    continue;
                }
                Self::give_up_vectors(directory, &file, cancel)?;
                match directory.remove_file(&file) {
                    Ok(()) => removed += 1,
                    Err(StoreError::Io {
                        kind: std::io::ErrorKind::NotFound,
                    }) => {}
                    Err(error) => return Err(error.into()),
                }
            }
            Ok((removed, left))
        })
    }
    /// Remove one binding's prepared plans: their turn content is discarded, journals
    /// already written stay. Needs no host or policy authority, only the workspace leases.
    pub(in crate::neo) fn discard_plans(
        &self,
        plans: &PendingPlans,
        cancel: &Cancel,
    ) -> Result<(), EngineError> {
        self.with_plan_leases(plans, cancel, |directory| {
            for file in &plans.files {
                Self::give_up_vectors(directory, file, cancel)?;
                match directory.remove_file(file) {
                    Ok(())
                    | Err(StoreError::Io {
                        kind: std::io::ErrorKind::NotFound,
                    }) => {}
                    Err(error) => return Err(error.into()),
                }
            }
            Ok(())
        })
    }
    /// Before an embedding plan goes: vectors of it may be written already, and then the vector
    /// file has to say whose space it is, or no later drain could use it.
    fn give_up_vectors(
        directory: &TrustedDirectory,
        file: &str,
        cancel: &Cancel,
    ) -> Result<(), EngineError> {
        if !file.starts_with("native-embedding-pending-") {
            return Ok(());
        }
        let plan = embedding_vectors::load(directory, file, cancel);
        let Ok(vectors) =
            plan.and_then(|plan| Ok(field(field(&plan, "plan")?, "vectors")?.clone()))
        else {
            // Settled or unreadable: it names no vectors.
            return Ok(());
        };
        match embedding_vectors::begun(directory, &vectors, cancel) {
            Ok(true) => embedding_vectors::withdraw(directory, &vectors, &|| Ok(())),
            Err(error @ EngineError::Cancelled(_)) => Err(error),
            // A vector file nobody may read is not the plan's any more either.
            Ok(false) | Err(_) => Ok(()),
        }
    }
    /// Run `action` on a binding's workspace directory under the workspace lease and the
    /// Neo write lock, waiting for both within `cancel`.
    fn with_plan_leases<T>(
        &self,
        plans: &PendingPlans,
        cancel: &Cancel,
        action: impl FnOnce(&TrustedDirectory) -> Result<T, EngineError>,
    ) -> Result<T, EngineError> {
        self.with_directory_leases(&plans.canonical, cancel, action)
    }
    pub(super) fn with_directory_leases<T>(
        &self,
        canonical: &str,
        cancel: &Cancel,
        action: impl FnOnce(&TrustedDirectory) -> Result<T, EngineError>,
    ) -> Result<T, EngineError> {
        let directory = self.root.open_child("workspaces")?.open_child(canonical)?;
        let locks = directory.create_child(".native-capture-leases")?;
        let _kernel = kernel_lock::acquire(&locks, "workspace", cancel, &mut || {})?;
        let _neo = loop {
            cancel.check()?;
            directory.assert_unchanged()?;
            if let Some(guard) = Lock::try_acquire_neo(
                &directory.path().join(".neo-write.lock"),
                Duration::from_secs(300),
            )? {
                break guard;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        action(&directory)
    }
    /// Remove what interrupted atomic writes left in the workspace directories (RE-D163): a
    /// whole plan under a temporary name, older than an hour by the host's clock. Directory
    /// entries and file times only; no lease, no host callback. Returns the number removed.
    pub(in crate::neo) fn remove_stale_temporaries(
        &self,
        cancel: &Cancel,
    ) -> Result<usize, EngineError> {
        cancel.check()?;
        let Some(workspaces) = optional(self.root.open_child("workspaces"))? else {
            return Ok(0);
        };
        let now = self.host.now_ms();
        let mut removed = 0;
        for entry in fs::read_dir(workspaces.path()).map_err(StoreError::from)? {
            cancel.check()?;
            let Ok(entry) = entry else { continue };
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                continue;
            }
            if let Ok(directory) = workspaces.open_child(&name) {
                // One workspace's failure is its own; the others are still looked at.
                removed += directory.remove_stale_temporaries(now).unwrap_or(0);
                removed += Self::expire_waiting(&directory, now).unwrap_or(0);
            }
        }
        Ok(removed)
    }
    /// The age bound also holds for plans that wait for their place.
    fn expire_waiting(directory: &TrustedDirectory, now: i64) -> Result<usize, StoreError> {
        let Some(waiting) = optional(directory.open_child(root_adoption::WAITING))? else {
            return Ok(0);
        };
        let mut removed = 0;
        for entry in fs::read_dir(waiting.path())? {
            let Ok(name) = entry?.file_name().into_string() else {
                continue;
            };
            if modified_ms(&waiting, &name).is_some_and(|at| past_age_bound(at, now)) {
                waiting.remove_file(&name)?;
                removed += 1;
            }
        }
        Ok(removed)
    }
    /// The durable recovery attempt count of a binding's plans (RE-D159): `change > 0` counts
    /// one before an attempt starts, `change < 0` gives one back (maintenance), `0` clears it.
    /// Returns the attempts made before this call. The file belongs to the binding and names
    /// the plan content it was counted for: a count that stayed behind, because its removal
    /// failed, is no count of the next plan. Plans that change are plans that made progress.
    pub(in crate::neo) fn note_plan_attempt(
        &self,
        plans: &PendingPlans,
        change: i64,
    ) -> Result<u32, EngineError> {
        let dir = self.root.create_child(ATTEMPTS)?;
        let name = attempts_file(&plans.canonical, &plans.digest);
        let plan = plans.identity();
        let before = match journal_io::bytes(&dir, &name, &Cancel::never())? {
            None => 0,
            Some(bytes) => match serde_json::from_slice::<serde_json::Value>(&bytes) {
                Ok(count) if count.is_object() && count["plan"] != plan.as_str() => 0,
                // A count that cannot be read allows exactly one more attempt (RE-D162 / m1):
                // it stands for the bound minus one, so this attempt runs and writes the
                // bound. Neither "exhausted at once" nor "counted from zero again".
                count => count
                    .ok()
                    .and_then(|count| count["attempts"].as_u64())
                    .and_then(|count| u32::try_from(count).ok())
                    .unwrap_or(crate::capture::failure::MAX_RECOVERY_ATTEMPTS - 1),
            },
        };
        let after = if change == 0 {
            match dir.remove_file(&name) {
                Ok(())
                | Err(StoreError::Io {
                    kind: std::io::ErrorKind::NotFound,
                }) => return Ok(before),
                Err(error) => return Err(error.into()),
            }
        } else if change > 0 {
            before.saturating_add(1)
        } else {
            before.saturating_sub(1)
        };
        crate::store::state_file::StateFile::store(
            &dir.path().join(&name),
            &object(vec![
                ("attempts", Json::Number(after.to_string())),
                ("plan", text(&plan)),
            ]),
        )?;
        Ok(before)
    }
    /// Forget a binding's attempt count (RE-D162 / m1): after its owner's own successful
    /// live replay, and when a new plan is written for it. A count never outlives the plan
    /// it was counted for. Creates nothing; a failure leaves a count that no other plan takes
    /// for its own ([`Self::note_plan_attempt`]).
    pub(in crate::neo) fn forget_attempts(&self, canonical: &str, digest: &str) {
        if let Ok(Some(dir)) = optional(self.root.open_child(ATTEMPTS)) {
            let _ = dir.remove_file(&attempts_file(canonical, digest));
        }
    }
}
/// The directory under the Neo root that holds the attempt counts, one file per binding.
pub(in crate::neo) const ATTEMPTS: &str = ".native-recovery-attempts";
pub(in crate::neo) fn attempts_file(canonical: &str, digest: &str) -> String {
    format!(
        "{:x}.json",
        Sha256::digest(format!("{canonical}/{digest}").as_bytes())
    )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "test assertions")]
    use super::*;
    use crate::contract::testing::FakeHost;
    use std::sync::Arc;

    struct Allow;
    impl CapturePolicy for Allow {
        fn allowed(&self, _context: &RequestContext) -> Result<bool, EngineError> {
            Ok(true)
        }
    }

    fn journal() -> (tempfile::TempDir, CaptureJournal) {
        let root = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let host = Arc::new(FakeHost::new(
            root.path().join("state"),
            serde_json::from_value(serde_json::json!({})).unwrap(),
        ));
        let journal = CaptureJournal::open(root.path(), host, Arc::new(Allow)).unwrap();
        (root, journal)
    }

    #[test]
    fn replay_syncs_a_visible_row_from_an_interrupted_append() {
        use crate::{context::harness_user_principal, store::durability_probe::Probe};
        use serde_json::json;

        let root = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let host = Arc::new(FakeHost::new(
            root.path().join("state"),
            serde_json::from_value(json!({})).unwrap(),
        ));
        host.set_workspace(&"agent".parse().unwrap(), root.path().to_path_buf());
        let journal = CaptureJournal::open(root.path(), host, Arc::new(Allow)).unwrap();
        let principal = serde_json::from_value(json!({
            "agentId": "agent", "workspace": format!("workspace-dir:v1:{}", root.path().display()),
            "user": harness_user_principal("owner"), "channel": "telegram", "accountId": "fixture",
            "chat": {"id": "fixture", "kind": "direct"}, "trust": "proved"
        }))
        .unwrap();
        let agent = serde_json::from_value(json!({"origin": "user", "background": false})).unwrap();
        let binding = journal.bind(&principal, &agent).unwrap();
        let dir = journal.directory(&binding, true).unwrap().unwrap();
        let mut row = object(vec![("id", text("durability-probe"))]);
        capture_plan::stamp(&mut row, &binding.ctx).unwrap();
        let mut plan = vec![Vec::new(); FILES.len()];
        plan[0].push(row.clone());
        let caller = caller::encode(&principal, &agent).unwrap();
        let cancel = Cancel::never();
        let complete = format!("{}\n", write_json(&row));
        // Exercise the file states that can reach replay before the directory is durable.
        for (visible, expected_appends, expected_file_syncs) in [
            (None, 1, 1),
            (Some(complete.as_str()), 0, 1),
            (Some("{\"id\":"), 1, 2),
        ] {
            journal_io::write_plan(&dir, &binding.file, &binding.proof, &plan, &caller).unwrap();
            if let Some(visible) = visible {
                // A line can be readable even when the interrupted writer never synced it.
                fs::write(dir.path().join(FILES[0]), visible).unwrap();
            }
            let probe = Probe::start(root.path());
            assert_eq!(
                journal.recover(&principal, &agent, &cancel).unwrap(),
                expected_appends
            );
            assert_eq!(
                probe.counts().get("append-file"),
                Some(&expected_file_syncs)
            );
            #[cfg(unix)]
            assert_eq!(probe.counts().get("trusted-directory"), Some(&1));
            assert_eq!(
                journal_io::rows(&dir, FILES[0], &cancel).unwrap(),
                vec![row.clone()]
            );
        }
    }

    /// RE-D162 / m2: the scan bound belongs to each workspace directory. Two directories
    /// with four unreadable plan files each, bound five: every file is seen. A counter
    /// shared by both directories would stop in the second one after its first file.
    #[test]
    fn the_plan_scan_bound_is_per_workspace_directory() {
        let (root, journal) = journal();
        for workspace in ["one", "two"] {
            let directory = root.path().join("workspaces").join(workspace);
            fs::create_dir_all(&directory).unwrap();
            for index in 0..4_u32 {
                let name = format!("native-capture-pending-{index:064x}.json");
                fs::write(directory.join(name), b"not a plan").unwrap();
            }
        }
        let inventory = journal
            .recovery_plans_within(&Cancel::never(), 5, None)
            .unwrap();
        assert!(inventory.plans.is_empty());
        assert_eq!(inventory.unreadable, 8);
        // The bound itself still holds within one directory: three files, then the stop.
        let inventory = journal
            .recovery_plans_within(&Cancel::never(), 3, None)
            .unwrap();
        assert_eq!(inventory.unreadable, 8);
        let inventory = journal
            .recovery_plans_within(&Cancel::never(), 1, None)
            .unwrap();
        assert_eq!(inventory.unreadable, 4);
    }

    /// RE-D162 / m1: an attempt count that cannot be read allows exactly one more attempt;
    /// a readable one counts up and down; forgetting it starts from zero.
    #[test]
    fn an_unreadable_attempt_count_allows_exactly_one_more_attempt() {
        let (root, journal) = journal();
        let mut plans = PendingPlans {
            canonical: "workspace".into(),
            digest: "d".repeat(64),
            files: Vec::new(),
            caller: None,
            written_ms: None,
            contents: BTreeMap::from([("plan".into(), "one".into())]),
        };
        let bound = crate::capture::failure::MAX_RECOVERY_ATTEMPTS;
        assert_eq!(journal.note_plan_attempt(&plans, 1).unwrap(), 0);
        assert_eq!(journal.note_plan_attempt(&plans, 1).unwrap(), 1);
        assert_eq!(journal.note_plan_attempt(&plans, -1).unwrap(), 2);
        assert_eq!(journal.note_plan_attempt(&plans, 1).unwrap(), 1);
        let file = root
            .path()
            .join(ATTEMPTS)
            .join(attempts_file(&plans.canonical, &plans.digest));
        fs::write(&file, b"not a count").unwrap();
        // One more attempt: fewer than the bound were made before it, the bound after it.
        assert_eq!(journal.note_plan_attempt(&plans, 1).unwrap(), bound - 1);
        assert_eq!(journal.note_plan_attempt(&plans, 1).unwrap(), bound);
        // Another plan of the binding starts from zero, whatever stayed behind; so does one
        // whose count was written before counts named their plan.
        plans.contents.insert("plan".into(), "two".into());
        assert_eq!(journal.note_plan_attempt(&plans, 1).unwrap(), 0);
        assert_eq!(journal.note_plan_attempt(&plans, 1).unwrap(), 1);
        fs::write(&file, br#"{"attempts":4}"#).unwrap();
        assert_eq!(journal.note_plan_attempt(&plans, 1).unwrap(), 0);
        journal.forget_attempts(&plans.canonical, &plans.digest);
        assert!(!file.exists());
        assert_eq!(journal.note_plan_attempt(&plans, 1).unwrap(), 0);
        // Forgetting a count that does not exist creates nothing.
        let (other, journal) = self::journal();
        journal.forget_attempts(&plans.canonical, &plans.digest);
        assert!(!other.path().join(ATTEMPTS).exists());
    }
}
