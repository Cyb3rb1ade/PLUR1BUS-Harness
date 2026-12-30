//! What the Neo files from before the root had an ID become when it gets one, once per root.
//!
//! They named the directories by path, device and inode, so each copy of the root and each
//! move of the workspace began a new set beside the old one. The sets of one owner become one:
//!
//! * the checkpoint keeps the furthest state of each session,
//! * every open capture plan is kept. One lies where the journal looks, the others wait in
//!   [`WAITING`] and take its place one after the other; a replay writes no row twice,
//! * so is every open episode plan. It was made for one checkpoint; the one that fits goes on
//!   as it is, the others wait too and are carried over to the checkpoint they find,
//! * an open embedding plan was made for one state of the vector file, and only one that fits
//!   goes on. What another one would have embedded is still pending in the queue.
//!
//! An open revision (a decision about a card) goes on as it is. It and an open plan keep each
//! other waiting, and no store writes both; if two sets bring them together, the plans stay.
//!
//! New files are written before the old ones go, so this can be cut off and done again.
//! A file that cannot be read, or that does not belong where it lies, stays and is reported.
use super::{
    capture_journal::attempts_file,
    derived_fields::{field, object, set},
    embedding_vectors::{self, MANIFEST, SPACE},
    episode_plan::{array, strings},
    journal_io,
    merged::optional,
    merged_order,
    ownership::{marked, Owner},
    postprocessing::merge_episoded_ids,
    revision_io::STATE,
    watermark,
};
use crate::{
    contract::{Cancel, EngineError, StoreError},
    rpc::diagnostics::degraded,
    store::{
        directory::TrustedDirectory,
        root_id::{Files, Holds},
        state_file::StateFile,
    },
    text::{
        js::JsString,
        json::{parse_json, TolerantJsonValue as Json},
    },
};
use std::{collections::BTreeMap, time::SystemTime};

pub(super) const CAPTURE: &str = "native-capture-pending-";
pub(super) const EPISODE: &str = "native-episode-pending-";
pub(super) const EMBEDDING: &str = "native-embedding-pending-";
pub(super) const SESSIONS: &str = "native-hook-state-";
/// Beside a workspace's journals: the open capture plans that wait for their turn, as
/// `<digest of the binding>.<digest of the earlier file>.json`, and the open episode plans, as
/// `….episode.json`.
pub(super) const WAITING: &str = ".native-waiting-plans";
/// The endings of the two.
pub(super) const WAITING_CAPTURE: &str = ".json";
pub(super) const WAITING_EPISODE: &str = ".episode.json";
/// How many episoded turn IDs a session keeps, as when an episode is written.
const EPISODED: f64 = 2000.;

/// The files under a Neo root.
pub(super) struct NeoFiles;
impl Files for NeoFiles {
    fn holds(&self, root: &TrustedDirectory) -> Result<Holds, EngineError> {
        let mut holds = Holds::Nothing;
        for directory in workspaces(root)?.into_iter().flatten() {
            for name in names(&directory)? {
                if ![SPACE, STATE].contains(&name.as_str()) && split(&name).is_none() {
                    continue;
                }
                let found = match load(&directory, &name) {
                    Ok(value) if marked(owner_of(&name, &value)) => Holds::Marked,
                    // One that cannot be read is reported when the others are taken over.
                    Ok(_) | Err(EngineError::Store(StoreError::Corrupt)) => Holds::Unmarked,
                    Err(error) => return Err(error),
                };
                holds = holds.max(found);
            }
        }
        Ok(holds)
    }
    fn adopt(&self, root: &TrustedDirectory, id: &str) -> Result<(), EngineError> {
        let mut left = 0usize;
        for directory in workspaces(root)? {
            match directory {
                Some(directory) => left += workspace(root, &directory, id)?,
                None => left += 1,
            }
        }
        if left > 0 {
            degraded("neo-root", "earlier-file-left");
        }
        Ok(())
    }
}

/// Every workspace directory; `None` for one that is none, such as a link.
fn workspaces(root: &TrustedDirectory) -> Result<Vec<Option<TrustedDirectory>>, EngineError> {
    let Some(parent) = optional(root.open_child("workspaces"))? else {
        return Ok(Vec::new());
    };
    let mut found = Vec::new();
    for entry in std::fs::read_dir(parent.path()).map_err(StoreError::from)? {
        let entry = entry.map_err(StoreError::from)?;
        let kind = entry.file_type().map_err(StoreError::from)?;
        let name = entry.file_name();
        match name.to_str() {
            Some(name) if kind.is_dir() => found.push(parent.open_child(name).ok()),
            _ if kind.is_dir() || kind.is_symlink() => found.push(None),
            _ => {}
        }
    }
    Ok(found)
}
fn names(directory: &TrustedDirectory) -> Result<Vec<String>, StoreError> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(directory.path())? {
        if let Ok(name) = entry?.file_name().into_string() {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}
/// The kind and the digest of a binding's own file.
fn split(name: &str) -> Option<(&'static str, &str)> {
    let (kind, digest) = [CAPTURE, EPISODE, EMBEDDING, SESSIONS]
        .into_iter()
        .find_map(|kind| Some((kind, name.strip_prefix(kind)?.strip_suffix(".json")?)))?;
    let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
    (digest.len() == 64 && digest.bytes().all(hex)).then_some((kind, digest))
}
/// A file that is there; `Corrupt` if it is no JSON object, or a link.
fn load(directory: &TrustedDirectory, name: &str) -> Result<Json, EngineError> {
    let read = || -> Result<Json, EngineError> {
        let bytes =
            journal_io::bytes(directory, name, &Cancel::never())?.ok_or(StoreError::Corrupt)?;
        let value = parse_json(std::str::from_utf8(&bytes).map_err(|_| StoreError::Corrupt)?)
            .map_err(|_| StoreError::Corrupt)?;
        super::derived_fields::validate_object(&value)?;
        Ok(value)
    };
    read().map_err(|error| match error {
        EngineError::Store(StoreError::InvalidInput | StoreError::UntrustedPath) => {
            StoreError::Corrupt.into()
        }
        error => error,
    })
}
/// The vector space names its owner itself, the others in `ownership`.
fn owner_of<'a>(name: &str, value: &'a Json) -> &'a Json {
    if name == SPACE {
        return value;
    }
    field(value, "ownership").unwrap_or(&Json::Null)
}

/// A binding's file from before.
struct Earlier {
    name: String,
    digest: String,
    value: Json,
    written: Option<SystemTime>,
}
/// All of one owner's files from before in one workspace directory.
struct Set {
    owner: Owner,
    files: BTreeMap<&'static str, Vec<Earlier>>,
}
impl Set {
    fn of(&self, kind: &str) -> &[Earlier] {
        self.files.get(kind).map_or(&[], Vec::as_slice)
    }
    /// Whether a plan of it is still to be done.
    fn is_open(&self) -> bool {
        self.of(CAPTURE).iter().any(|file| has_rows(&file.value))
            || [EPISODE, EMBEDDING]
                .iter()
                .flat_map(|kind| self.of(kind))
                .any(|file| matches!(field(&file.value, "plan"), Ok(Json::Object(_))))
    }
}

/// Take over one workspace directory; how many files stay as they are.
fn workspace(
    root: &TrustedDirectory,
    directory: &TrustedDirectory,
    id: &str,
) -> Result<usize, EngineError> {
    let canonical = directory
        .path()
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or(StoreError::UntrustedPath)?
        .to_owned();
    let mut left = 0;
    let mut revision = false;
    let mut sets: BTreeMap<String, Set> = BTreeMap::new();
    for name in names(directory)? {
        if name == SPACE {
            left += usize::from(!space(directory, &canonical, id)?);
            continue;
        }
        if name == STATE {
            revision = true;
            continue;
        }
        let Some((kind, digest)) = split(&name) else {
            // A receipt of something that does not run yet ([`super::ownership`]). The seal of
            // the derived files names no owner.
            let receipt = name.starts_with("native-") && name.ends_with(".json");
            left += usize::from(receipt && name != super::derived_seal::NAME);
            continue;
        };
        let value = match load(directory, &name) {
            Ok(value) => value,
            Err(EngineError::Store(StoreError::Corrupt)) => {
                left += 1;
                continue;
            }
            Err(error) => return Err(error),
        };
        if marked(owner_of(&name, &value)) {
            continue;
        }
        let owner = Owner::former(owner_of(&name, &value), &canonical);
        let Some((owner, _)) = owner.filter(|(_, own)| own == digest && whole(kind, &value)) else {
            left += 1;
            continue;
        };
        let earlier = Earlier {
            written: std::fs::symlink_metadata(directory.path().join(&name))
                .and_then(|meta| meta.modified())
                .ok(),
            digest: digest.to_owned(),
            name,
            value,
        };
        sets.entry(owner.digest())
            .or_insert_with(|| Set {
                owner,
                files: BTreeMap::new(),
            })
            .files
            .entry(kind)
            .or_default()
            .push(earlier);
    }
    if revision {
        let plans = sets.values().any(Set::is_open);
        left += usize::from(!revised(directory, &canonical, id, plans)?);
    }
    for (digest, set) in &sets {
        let target = Target {
            directory,
            ownership: set.owner.kept(Some(id)),
            digest,
        };
        let state = target.sessions(set.of(SESSIONS))?;
        target.captures(set.of(CAPTURE))?;
        target.episodes(set.of(EPISODE), &state)?;
        target.embeddings(set.of(EMBEDDING), &canonical, id)?;
        for earlier in set.files.values().flatten() {
            directory.remove_file_unsynced(&earlier.name)?;
            if let Some(attempts) = optional(root.open_child(super::capture_journal::ATTEMPTS))? {
                let _ = attempts.remove_file_unsynced(&attempts_file(&canonical, &earlier.digest));
            }
        }
        directory.sync_entries()?;
    }
    Ok(left)
}
/// Whether a file holds what its kind has to hold.
fn whole(kind: &str, value: &Json) -> bool {
    match kind {
        SESSIONS => {
            field(value, "agentEnd").is_ok_and(|state| watermark::validate_state(state).is_ok())
        }
        CAPTURE => array(value, "records").is_ok_and(|groups| {
            groups.len() == journal_io::FILES.len()
                && groups.iter().all(|group| matches!(group, Json::Array(_)))
        }),
        _ => field(value, "plan").is_ok_and(|plan| matches!(plan, Json::Null | Json::Object(_))),
    }
}

/// Whether a capture plan has anything to write.
fn has_rows(plan: &Json) -> bool {
    let empty = |group: &Json| matches!(group, Json::Array(rows) if rows.is_empty());
    array(plan, "records").is_ok_and(|groups| !groups.iter().all(empty))
}
/// The state of the last revision; false if it stays as it is.
fn revised(
    directory: &TrustedDirectory,
    canonical: &str,
    id: &str,
    plans: bool,
) -> Result<bool, EngineError> {
    let mut value = match load(directory, STATE) {
        Ok(value) => value,
        Err(EngineError::Store(StoreError::Corrupt)) => return Ok(false),
        Err(error) => return Err(error),
    };
    if marked(owner_of(STATE, &value)) {
        return Ok(true);
    }
    let Some((owner, _)) = Owner::former(owner_of(STATE, &value), canonical) else {
        return Ok(false);
    };
    if plans && field(&value, "complete") != Ok(&Json::Bool(true)) {
        degraded("neo-root", "earlier-plan-superseded");
        directory.remove_file(STATE)?;
        return Ok(true);
    }
    set(&mut value, "ownership", owner.kept(Some(id)))?;
    directory.assert_unchanged()?;
    StateFile::store(&directory.path().join(STATE), &value)?;
    Ok(true)
}

/// Where one owner's files go.
struct Target<'a> {
    directory: &'a TrustedDirectory,
    ownership: Json,
    digest: &'a str,
}
impl Target<'_> {
    fn name(&self, kind: &str) -> String {
        format!("{kind}{}.json", self.digest)
    }
    /// What an earlier, interrupted run already wrote.
    fn there(&self, name: &str) -> Result<Option<Json>, EngineError> {
        if optional(self.directory.open_file(name))?.is_none() {
            return Ok(None);
        }
        load(self.directory, name).map(Some)
    }
    /// Write under the new owner. A plan keeps its age: the bound for retained text counts on.
    fn write(
        &self,
        directory: &TrustedDirectory,
        name: &str,
        value: &Json,
        written: Option<SystemTime>,
    ) -> Result<(), EngineError> {
        let mut value = value.clone();
        set(&mut value, "ownership", self.ownership.clone())?;
        directory.assert_unchanged()?;
        let path = directory.path().join(name);
        StateFile::store(&path, &value)?;
        if let Some(written) = written {
            std::fs::File::options()
                .write(true)
                .open(&path)
                .and_then(|file| file.set_modified(written))
                .map_err(StoreError::from)?;
        }
        Ok(directory.assert_unchanged()?)
    }
    /// The checkpoint of all of them; the state it holds afterwards.
    fn sessions(&self, earlier: &[Earlier]) -> Result<Json, EngineError> {
        let name = self.name(SESSIONS);
        let mut all: Vec<Json> = self.there(&name)?.into_iter().collect();
        all.extend(earlier.iter().map(|file| file.value.clone()));
        let mut states = Vec::new();
        for file in &all {
            states.push(field(file, "agentEnd")?);
        }
        let state = furthest(&states)?;
        if !earlier.is_empty() {
            let value = object(vec![("ownership", Json::Null), ("agentEnd", state.clone())]);
            self.write(self.directory, &name, &value, None)?;
        }
        Ok(state)
    }
    fn captures(&self, earlier: &[Earlier]) -> Result<(), EngineError> {
        let name = self.name(CAPTURE);
        let mut first = self.there(&name)?.filter(has_rows);
        for file in earlier.iter().filter(|file| has_rows(&file.value)) {
            match &first {
                None => {
                    self.write(self.directory, &name, &file.value, file.written)?;
                    first = Some(file.value.clone());
                }
                // This very plan, from the run that was cut off.
                Some(first)
                    if merged_order::field(first, "records")
                        == merged_order::field(&file.value, "records") => {}
                Some(_) => self.wait(file, WAITING_CAPTURE)?,
            }
        }
        Ok(())
    }
    fn episodes(&self, earlier: &[Earlier], state: &Json) -> Result<(), EngineError> {
        let name = self.name(EPISODE);
        let mut taken = self.there(&name)?.as_ref().and_then(open_plan);
        for file in earlier {
            let Some(plan) = open_plan(&file.value) else {
                continue;
            };
            // Its publication demands exactly the state before it or the one after it.
            let fits = ["previous", "next"]
                .iter()
                .any(|key| merged_order::field(&plan, key) == Some(state));
            if taken.as_ref() == Some(&plan) {
                continue;
            }
            if taken.is_none() && fits {
                self.write(self.directory, &name, &file.value, file.written)?;
                taken = Some(plan);
            } else {
                self.wait(file, WAITING_EPISODE)?;
            }
        }
        Ok(())
    }
    fn wait(&self, file: &Earlier, ending: &str) -> Result<(), EngineError> {
        let waiting = self.directory.create_child(WAITING)?;
        let name = format!("{}.{}{ending}", self.digest, file.digest);
        self.write(&waiting, &name, &file.value, file.written)
    }
    fn embeddings(
        &self,
        earlier: &[Earlier],
        canonical: &str,
        id: &str,
    ) -> Result<(), EngineError> {
        let mut own = Vec::new();
        for file in earlier {
            let mut value = file.value.clone();
            if let Ok(vectors @ Json::Object(_)) =
                field(&value, "plan").and_then(|plan| field(plan, "vectors"))
            {
                let mut vectors = vectors.clone();
                for key in ["oldSpace", "space"] {
                    let space = field(&vectors, key)?;
                    if let Some(space) = embedding_vectors::adopted_space(space, canonical, id) {
                        set(&mut vectors, key, space)?;
                    }
                }
                let mut plan = field(&value, "plan")?.clone();
                set(&mut plan, "vectors", vectors)?;
                set(&mut value, "plan", plan)?;
            }
            own.push(Earlier {
                name: file.name.clone(),
                digest: file.digest.clone(),
                written: file.written,
                value,
            });
        }
        let manifest = match self.there(MANIFEST) {
            Err(EngineError::Store(StoreError::Corrupt)) => None,
            manifest => Some(manifest?.unwrap_or(Json::Null)),
        };
        let several = own.len() > 1;
        self.only(EMBEDDING, &own, &|plan| {
            // A plan without vectors only changes the queue.
            let vectors = merged_order::field(plan, "vectors").unwrap_or(&Json::Null);
            !several
                || vectors == &Json::Null
                || ["oldManifest", "manifest"]
                    .iter()
                    .any(|key| merged_order::field(vectors, key) == manifest.as_ref())
        })
    }
    /// The first open plan that `fits`, under the new name.
    fn only(
        &self,
        kind: &str,
        earlier: &[Earlier],
        fits: &dyn Fn(&Json) -> bool,
    ) -> Result<(), EngineError> {
        let name = self.name(kind);
        let mut taken = self.there(&name)?.as_ref().and_then(open_plan);
        for file in earlier {
            let Some(plan) = open_plan(&file.value) else {
                continue;
            };
            if taken.as_ref() == Some(&plan) {
                continue;
            }
            if taken.is_none() && fits(&plan) {
                self.write(self.directory, &name, &file.value, file.written)?;
                taken = Some(plan);
            } else {
                degraded("neo-root", "earlier-plan-superseded");
            }
        }
        Ok(())
    }
}

fn open_plan(file: &Json) -> Option<Json> {
    match merged_order::field(file, "plan") {
        Some(plan @ Json::Object(_)) => Some(plan.clone()),
        _ => None,
    }
}

/// The next plan of the binding `digest` that waits, by the ending of its kind.
pub(super) fn next_waiting(
    directory: &TrustedDirectory,
    digest: &str,
    ending: &str,
) -> Result<Option<(TrustedDirectory, String)>, EngineError> {
    let Some(waiting) = optional(directory.open_child(WAITING))? else {
        return Ok(None);
    };
    let next = names(&waiting)?.into_iter().find(|name| {
        name.strip_prefix(digest)
            .and_then(|rest| rest.strip_prefix('.')?.strip_suffix(ending))
            .is_some_and(|earlier| earlier.len() == digest.len())
    });
    let Some(next) = next else {
        // Only an empty directory goes.
        waiting.assert_unchanged()?;
        let _ = std::fs::remove_dir(waiting.path());
        return Ok(None);
    };
    Ok(Some((waiting, next)))
}

/// The mark of the vector space; false if it stays as it is.
fn space(directory: &TrustedDirectory, canonical: &str, id: &str) -> Result<bool, EngineError> {
    let value = match load(directory, SPACE) {
        Ok(value) => value,
        Err(EngineError::Store(StoreError::Corrupt)) => return Ok(false),
        Err(error) => return Err(error),
    };
    if marked(&value) {
        return Ok(true);
    }
    let Some(space) = embedding_vectors::adopted_space(&value, canonical, id) else {
        return Ok(false);
    };
    directory.assert_unchanged()?;
    StateFile::store(&directory.path().join(SPACE), &space)?;
    Ok(true)
}

/// One state of several: of each session the one with the higher count.
pub(super) fn furthest(states: &[&Json]) -> Result<Json, StoreError> {
    let Some((first, rest)) = states.split_first() else {
        return Ok(Json::Object(Vec::new()));
    };
    let mut result = (*first).clone();
    for other in rest {
        // The counters without a session are of the time before there were sessions.
        if watermark::total(other) > watermark::total(&result) {
            for key in ["lastProcessedMessageCount", "postProcessingFailures"] {
                if let Some(value) = merged_order::field(other, key) {
                    set(&mut result, key, value.clone())?;
                }
            }
        }
        let mut marks = map(&result, "sessionWatermarks");
        let mut episodes = map(&result, "episodeSessions");
        for (session, mark) in map(other, "sessionWatermarks") {
            let further = watermark::reached(marks.get(&session)) < watermark::reached(Some(&mark));
            if let Some(theirs) = map(other, "episodeSessions").remove(&session) {
                let one = match episodes.get(&session).cloned() {
                    None => theirs,
                    Some(ours) if further => joined(&ours, theirs)?,
                    Some(ours) => joined(&theirs, ours)?,
                };
                episodes.insert(session.clone(), one);
            }
            if further {
                marks.insert(session, mark);
            }
        }
        for (key, entries) in [("sessionWatermarks", marks), ("episodeSessions", episodes)] {
            if !entries.is_empty() {
                set(&mut result, key, Json::Object(entries.into_entries()))?;
            }
        }
    }
    watermark::validate_state(&result)?;
    Ok(result)
}
/// The entry of a session that is further, with the episoded turns of both.
fn joined(behind: &Json, mut further: Json) -> Result<Json, StoreError> {
    let known = |entry: &Json| match merged_order::field(entry, "episodedTurnIds") {
        Some(Json::Array(ids)) => strings(ids),
        _ => Ok(Vec::new()),
    };
    let ids = merge_episoded_ids(&known(behind)?, &[known(&further)?], EPISODED);
    let ids = ids.into_iter().map(Json::String).collect();
    set(&mut further, "episodedTurnIds", Json::Array(ids))?;
    Ok(further)
}
/// The entries of a map in a state, in their order.
#[derive(Default)]
struct Entries(Vec<(JsString, Json)>);
fn map(state: &Json, key: &str) -> Entries {
    match merged_order::field(state, key) {
        Some(Json::Object(entries)) => Entries(entries.clone()),
        _ => Entries::default(),
    }
}
impl Entries {
    fn get(&self, key: &JsString) -> Option<&Json> {
        self.0.iter().find(|(name, _)| name == key).map(|(_, v)| v)
    }
    fn remove(&mut self, key: &JsString) -> Option<Json> {
        let at = self.0.iter().position(|(name, _)| name == key)?;
        Some(self.0.remove(at).1)
    }
    fn insert(&mut self, key: JsString, value: Json) {
        match self.0.iter_mut().find(|(name, _)| name == &key) {
            Some((_, old)) => *old = value,
            None => self.0.push((key, value)),
        }
    }
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    fn into_entries(self) -> Vec<(JsString, Json)> {
        self.0
    }
}
impl IntoIterator for Entries {
    type Item = (JsString, Json);
    type IntoIter = std::vec::IntoIter<Self::Item>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}
