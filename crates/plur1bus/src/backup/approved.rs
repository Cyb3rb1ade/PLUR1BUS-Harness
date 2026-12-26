//! Which code of an archive may run in this home.
//!
//! An archive has the code of modules, what was allowed about them and the switches. Nobody signs it, so what it says
//! about permissions counts for nothing here. The rule is in [`Place::allows`] and nowhere else: a module or channel
//! runs after a restore as before if this home let exactly this code run, now or before an earlier restore, or if it
//! ships with this version. Everything else comes back switched off. The code of MCP servers is in no archive, so their
//! records are always those of this home. Skills are texts, and their scripts have their own approval. What the
//! configuration of an archive wants to start counts only as far as this home has it too ([`servers_by_hand`],
//! [`programs`]).
//!
//! The same decision is made from the archive alone (`--dry-run`) and from the unpacked files, right before the swap.
use super::manifest::{Kind, Manifest, Unit};
use super::BackupError;
use crate::ext::commit::capabilities_hash;
use crate::ext::paths::ExtPaths;
use crate::ext::state::{self, ExtState, ItemRecord};
use crate::modules;
use crate::paths::Layout;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// What MCP servers that somebody entered by hand may start.
pub const COMMAND_LISTS: [&str; 2] = [
    "providers.mcp.allowedCommands",
    "providers.mcp.inlineCodeCommands",
];

/// The regular files of a module: path, digest, size.
type Tree = BTreeMap<String, (String, u64)>;

fn module_kind(record: &ItemRecord) -> bool {
    matches!(record.kind.as_str(), "module" | "channel")
}

/// Left by an install that did not end. The next start would move such a copy into place.
fn unfinished(name: &str) -> bool {
    name.starts_with('.') || name.contains(".tmp-")
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

fn tree_of(dir: &Path) -> io::Result<Tree> {
    fn walk(dir: &Path, below: &str, tree: &mut Tree) -> io::Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let path = format!("{below}{}", entry.file_name().to_string_lossy());
            let kind = entry.file_type()?;
            if kind.is_dir() {
                walk(&entry.path(), &format!("{path}/"), tree)?;
            } else if kind.is_file() {
                tree.insert(path, super::archive::hash_file(&entry.path())?);
            }
        }
        Ok(())
    }
    let mut tree = Tree::new();
    walk(dir, "", &mut tree)?;
    Ok(tree)
}

/// What an archive brings: from its list of files, or as it lies unpacked.
pub struct Incoming {
    modules: BTreeMap<String, Tree>,
    /// `None`: there is one, and it cannot be read.
    state: Option<ExtState>,
    config: Option<Value>,
    packages: BTreeSet<String>,
}

impl Incoming {
    /// `state` is the content of `extensions/state.json` in the archive.
    pub fn listed(manifest: &Manifest, state: Option<&[u8]>, config: Option<Value>) -> Self {
        let mut trees: BTreeMap<String, Tree> = BTreeMap::new();
        for dir in &manifest.dirs {
            if let Some(name) = dir.strip_prefix("modules/") {
                if !name.contains('/') {
                    trees.entry(name.to_owned()).or_default();
                }
            }
        }
        let mut packages = BTreeSet::new();
        for file in &manifest.files {
            if let Some((name, path)) = file
                .path
                .strip_prefix("modules/")
                .and_then(|rest| rest.split_once('/'))
            {
                let tree = trees.entry(name.to_owned()).or_default();
                tree.insert(path.to_owned(), (file.sha256.clone(), file.bytes));
            } else if let Some(name) = file.path.strip_prefix("extensions/cache/") {
                packages.insert(name.to_owned());
            }
        }
        trees.retain(|name, _| !unfinished(name));
        let state = match state {
            None => Some(ExtState::default()),
            Some(bytes) => serde_json::from_slice(bytes).ok(),
        };
        Incoming {
            modules: trees,
            state,
            config: config.filter(Value::is_object),
            packages,
        }
    }

    fn unpacked(staging: &Path) -> io::Result<Self> {
        let layout = Layout::new(staging.to_path_buf());
        let list = |dir: &Path| match fs::read_dir(dir) {
            Ok(entries) => entries.collect::<Result<Vec<_>, _>>(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e),
        };
        let mut modules = BTreeMap::new();
        for entry in list(&layout.modules_dir())? {
            if entry.file_type()?.is_dir() {
                let name = entry.file_name().to_string_lossy().into_owned();
                modules.insert(name, tree_of(&entry.path())?);
            }
        }
        let paths = ExtPaths::of(&layout);
        let names = list(&paths.cache)?.into_iter();
        Ok(Incoming {
            modules,
            state: state::read_metadata(&paths).ok(),
            config: read_json(&layout.config_path()).filter(Value::is_object),
            packages: names
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect(),
        })
    }
}

/// A state of this home in which somebody decided what may run: the one it is in, or one that a restore put aside.
struct Place {
    modules: PathBuf,
    state: Result<ExtState, String>,
    /// `None`: there is none, or it cannot be read. Then nothing counts as switched on.
    config: Option<Value>,
}

impl Place {
    fn at(root: &Path) -> Self {
        let layout = Layout::new(root.to_path_buf());
        Place {
            modules: layout.modules_dir(),
            state: state::read(&ExtPaths::of(&layout)),
            config: read_json(&layout.config_path()).filter(Value::is_object),
        }
    }

    fn record(&self, name: &str) -> Option<&ItemRecord> {
        let items = &self.state.as_ref().ok()?.items;
        items.get(name).filter(|record| !record.removed_by_user)
    }

    /// Whether what `record` stands for may run here.
    fn runs(&self, name: &str, record: Option<&ItemRecord>) -> bool {
        let acknowledged = record.is_some_and(|record| {
            record.capabilities_ack.as_deref() == Some(&capabilities_hash(&record.capabilities))
        });
        let on = |config: &Value| match record {
            Some(record) if !module_kind(record) => {
                config["mcp"]["servers"][name]["enabled"] == true
            }
            _ => modules::enabled(&config["modules"], name),
        };
        acknowledged || self.config.as_ref().is_some_and(on)
    }

    /// **The rule.** `tree` may run after a restore if it may run here and is the same code: that of the package on
    /// record here, or, without a package, that of the folder. Files that no package names have to lie here as well.
    /// Returns the record of this place, which counts from now on, and not that of the archive.
    fn allows(
        &self,
        name: &str,
        tree: &Tree,
        archived: Option<&ItemRecord>,
    ) -> Option<Option<ItemRecord>> {
        self.state.as_ref().ok()?;
        let record = self.record(name);
        if !self.runs(name, record) {
            return None;
        }
        let here = tree_of(&self.modules.join(name)).unwrap_or_default();
        match (record, archived) {
            (Some(record), archived) => {
                let same_package = archived.is_none_or(|archived| {
                    archived.package_sha256 == record.package_sha256 && archived.kind == record.kind
                });
                let whole = record
                    .files
                    .iter()
                    .all(|(path, file)| tree.get(path) == Some(&(file.sha256.clone(), file.size)));
                let known = tree.iter().all(|(path, file)| {
                    record.files.contains_key(path) || here.get(path) == Some(file)
                });
                (module_kind(record) && same_package && whole && known)
                    .then(|| Some(record.clone()))
            }
            (None, None) => (!here.is_empty() && here == *tree).then_some(None),
            (None, Some(_)) => None,
        }
    }
}

/// Something that was switched on in the archive and is not after the restore.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Off {
    pub name: String,
    pub version: String,
    /// The slots of its secrets.
    pub secrets: Vec<String>,
}

impl Off {
    fn of(name: &str, record: Option<&ItemRecord>) -> Self {
        Off {
            name: name.to_owned(),
            version: record.map_or_else(String::new, |record| record.version.clone()),
            secrets: record.map_or_else(Vec::new, |record| record.required_secrets.clone()),
        }
    }
}

/// An MCP server of the archive that is not installed here, or the bundle it belongs to.
#[derive(Debug, Clone, PartialEq)]
pub struct Missing {
    pub item: Off,
    /// The digest of its package, if the archive has it.
    pub package: Option<String>,
}

/// What to tell about it after a restore. Empty if everything runs as before.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report {
    pub off: Vec<Off>,
    pub missing: Vec<Missing>,
    /// Modules that did not come back, because the archive has no configuration to switch them off in.
    pub left_out: Vec<String>,
    /// MCP servers in the configuration that were trusted in the archive and are not here.
    pub untrusted: Vec<String>,
    /// Commands the archive allows and this home does not. `None` stands for one the archive does not have.
    pub commands: Vec<(&'static str, Vec<Option<String>>)>,
    /// Settings that name a program, which this home does not have: they did not come back. With the program.
    pub programs: Vec<(&'static str, Option<String>)>,
    /// MCP servers entered by hand that did not come back, because what they start could run here.
    pub unknown: Vec<String>,
    /// MCP servers at an address that this home does not know, and the secret that is no longer sent there.
    pub secrets: Vec<(String, Option<String>)>,
    /// Settings that are now as they were here, or gone. What the archive did not have of them is of no interest.
    settled: Vec<&'static str>,
    /// What became of the MCP servers entered by hand, in the order of the archive.
    by_hand: Vec<Entered>,
    /// Why nothing counted as allowed.
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Entered {
    fate: ByHand,
    /// Its `authSecret` is not that of the archive.
    secret: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ByHand {
    /// As in the archive, apart from the trust.
    Theirs,
    /// It starts what it starts here.
    Ours,
    Gone,
}

/// What becomes of the unpacked files.
pub struct Decision {
    pub report: Report,
    /// Modules that are taken from this version instead of the archive.
    shipped: BTreeSet<String>,
    /// Modules that cannot be switched off, because the archive has no configuration.
    removed: BTreeSet<String>,
    state: Option<ExtState>,
    /// The configuration, if it is not that of the archive.
    pub config: Option<Value>,
}

fn commands_in(config: Option<&Value>, key: &str) -> Vec<String> {
    let pointer = format!("/{}", key.replace('.', "/"));
    let list = config.and_then(|config| config.pointer(&pointer));
    let list = list.and_then(Value::as_array).into_iter().flatten();
    list.filter_map(|command| command.as_str().map(str::to_owned))
        .collect()
}

/// `value` under these names, with the objects on the way. `false` if something else is in the way.
fn put(config: &mut Value, names: &[&str], value: Value) -> bool {
    let Some((last, above)) = names.split_last() else {
        return false;
    };
    let mut at = config;
    for name in above {
        let Some(map) = at.as_object_mut() else {
            return false;
        };
        at = map
            .entry((*name).to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
    }
    let Some(map) = at.as_object_mut() else {
        return false;
    };
    map.insert((*last).to_owned(), value);
    true
}

/// The states of this home that count, the present one first.
fn places(layout: &Layout) -> Vec<Place> {
    let mut places = vec![Place::at(&layout.home)];
    let backups = super::create::backups_dir(layout);
    let real = fs::symlink_metadata(&backups).is_ok_and(|meta| meta.is_dir());
    let entries = real.then(|| fs::read_dir(&backups).ok()).flatten();
    let mut aside: Vec<_> = entries
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter(|entry| super::retention::is_pre_restore_name(&entry.file_name().to_string_lossy()))
        .map(|entry| entry.path())
        .collect();
    aside.sort();
    places.extend(aside.iter().rev().map(|root| Place::at(root)));
    places
}

/// Decides about everything in `incoming` that could start. Nothing is written.
pub fn decide(layout: &Layout, incoming: Incoming) -> Decision {
    let places = places(layout);
    let here = &places[0];
    let Incoming {
        modules: trees,
        state: archived,
        config,
        packages,
    } = incoming;
    let mut next = archived.clone();
    if let Some(next) = &mut next {
        next.items.retain(|name, record| *name == record.name);
    }
    let mut after = config.clone();
    let mut report = Report::default();
    let (mut shipped, mut removed) = (BTreeSet::new(), BTreeSet::new());
    let records = next.clone().unwrap_or_default().items;

    let recorded = records.values().filter(|record| module_kind(record));
    let names: BTreeSet<String> = recorded
        .map(|record| record.name.clone())
        .chain(trees.keys().cloned())
        .collect();
    for name in names {
        let record = records.get(&name).filter(|record| module_kind(record));
        let tree = trees.get(&name);
        let allowed = tree.and_then(|tree| {
            let mut places = places.iter();
            places.find_map(|place| place.allows(&name, tree, record))
        });
        let ours = shipped_dir(layout, &name);
        if let Some(record) = allowed {
            if let (Some(next), Some(record)) = (&mut next, record) {
                // What the last look at its files said is no permission.
                let integrity = records.get(&name).and_then(|it| it.integrity.clone());
                next.items.insert(
                    name,
                    ItemRecord {
                        integrity,
                        ..record
                    },
                );
            }
            continue;
        }
        if let Some(ours) = ours {
            if tree_of(&ours).ok().as_ref() != tree {
                shipped.insert(name.clone());
            }
            if let Some(next) = next.as_mut().filter(|_| record.is_some()) {
                next.items.remove(&name);
            }
            continue;
        }
        let on = |config: &Value| modules::enabled(&config["modules"], &name);
        let was_on = tree.is_some() && config.as_ref().is_none_or(on);
        let switch = ["modules", name.as_str(), "enabled"];
        let off = |config: &mut Value| put(config, &switch, json!(false));
        if after.as_mut().is_some_and(off) {
            if was_on {
                report.off.push(Off::of(&name, record));
            }
        } else if tree.is_some() {
            report.left_out.push(name.clone());
            removed.insert(name.clone());
        }
        if let Some(item) = next.as_mut().and_then(|next| next.items.get_mut(&name)) {
            if module_kind(item) && item.capabilities_ack.is_some() {
                item.capabilities_ack = None;
                item.integrity = None;
            }
        }
    }

    // MCP servers: their code is here or nowhere, and so are their records.
    let installed: BTreeMap<String, ItemRecord> = here.state.as_ref().map_or_else(
        |_| BTreeMap::new(),
        |state| {
            let items = state.items.iter();
            items
                .filter(|(_, record)| record.kind == "mcp-server")
                .map(|(name, record)| (name.clone(), record.clone()))
                .collect()
        },
    );
    if let Some(next) = &mut next {
        next.items.retain(|_, record| record.kind != "mcp-server");
        for (name, record) in &installed {
            next.items
                .entry(name.clone())
                .or_insert_with(|| record.clone());
        }
        for bundle in next.items.values_mut().filter(|it| it.kind == "bundle") {
            let consent = places.iter().find_map(|place| {
                let known = place.record(&bundle.name)?;
                let same = known.package_sha256 == bundle.package_sha256
                    && known.members == bundle.members;
                same.then(|| known.capabilities_ack.clone())
            });
            bundle.capabilities_ack = consent.flatten();
        }
    }
    let mut named = BTreeSet::new();
    for record in records.values().filter(|it| it.kind == "mcp-server") {
        if installed.contains_key(&record.name) {
            continue;
        }
        let bundle = records.values().find(|parent| {
            let mut members = parent.members.iter();
            parent.kind == "bundle" && members.any(|member| member.name == record.name)
        });
        let whole = bundle.unwrap_or(record);
        if named.insert(whole.name.clone()) {
            let sha256 = &whole.package_sha256;
            let there = packages.contains(&format!("{sha256}.p1x"));
            let mut item = Off::of(&whole.name, Some(whole));
            item.secrets = Vec::new();
            report.missing.push(Missing {
                item,
                package: there.then(|| sha256.clone()),
            });
        }
        let mut all = report.missing.iter_mut();
        if let Some(missing) = all.find(|it| it.item.name == whole.name) {
            let slots = record.required_secrets.iter();
            let slots = slots.map(|slot| format!("{}:{slot}", record.name));
            missing.item.secrets.extend(slots);
        }
    }
    if let Some(after) = &mut after {
        let servers = after.pointer_mut("/mcp/servers");
        for (name, server) in servers.and_then(Value::as_object_mut).into_iter().flatten() {
            let runs = installed
                .get(name)
                .is_some_and(|record| here.runs(name, Some(record)));
            if server["enabled"] == true && !runs {
                server["enabled"] = json!(false);
            }
        }
        servers_by_hand(after, here.config.as_ref(), &mut report);
        programs(after, here.config.as_ref(), &mut report);
    }

    if !report.off.is_empty() || !report.missing.is_empty() || !report.left_out.is_empty() {
        let record = ExtPaths::of(layout).state;
        report.reason = match &here.state {
            Err(error) => Some(format!("its record of them cannot be read: {error}")),
            Ok(_) if record.exists() => None,
            Ok(_) => Some(format!("it has no record of them ({})", record.display())),
        };
    }
    Decision {
        report,
        shipped,
        removed,
        state: (next != archived).then_some(next).flatten(),
        config: (after != config).then_some(after).flatten(),
    }
}

/// MCP servers that somebody entered into the configuration. What they may start is decided on each computer, and so is
/// whether one of them is trusted.
fn servers_by_hand(config: &mut Value, here: Option<&Value>, report: &mut Report) {
    for key in COMMAND_LISTS {
        let ours = commands_in(here, key);
        let theirs = commands_in(Some(&*config), key);
        let names: Vec<_> = key.split('.').collect();
        let pointer = format!("/{}", names.join("/"));
        let there = config.pointer(&pointer).cloned();
        if there.is_none() && ours.is_empty() || there == Some(json!(ours)) {
            continue;
        }
        // Whatever stands there, it is the list of this home that counts.
        put(config, &names, json!(ours));
        let mut more: Vec<_> = theirs
            .iter()
            .filter(|command| !ours.contains(command))
            .map(|command| Some(command.clone()))
            .map(|command| command.filter(|it| it != plur1bus_config::BACKUP_PLACEHOLDER))
            // Which one it was nobody knows. If there are some here, it was probably one of them.
            .filter(|command| command.is_some() || ours.is_empty())
            .collect();
        let list = there.as_ref().and_then(Value::as_array);
        if there.is_some() && list.is_none_or(|list| list.len() != theirs.len()) {
            more.push(None);
        }
        if !more.is_empty() {
            report.commands.push((key, more));
        }
    }
    let known = here.and_then(|here| here.pointer("/providers/mcp/servers"));
    let known = known.and_then(Value::as_array).cloned().unwrap_or_default();
    let servers = config.pointer_mut("/providers/mcp/servers");
    let Some(servers) = servers.and_then(Value::as_array_mut) else {
        return;
    };
    let allowed = commands_in(here, COMMAND_LISTS[0]);
    servers.retain_mut(|server| {
        let fate = what_it_starts(server, &known, &allowed);
        let secret = where_its_secret_goes(server, &known, report);
        report.by_hand.push(Entered { fate, secret });
        if fate == ByHand::Gone {
            let name = server["name"].as_str().unwrap_or_default();
            report.unknown.push(name.to_owned());
        }
        fate != ByHand::Gone
    });
    let mut entered = report.by_hand.iter();
    if entered.all(|it| it.fate == ByHand::Theirs && !it.secret) {
        report.by_hand.clear();
    }
    for server in servers {
        if !matches!(server.get("trust"), None | Some(Value::Null))
            && server["trust"] != "untrusted"
        {
            if known.iter().any(|known| same_server(known, server)) {
                continue;
            }
            let name = server["name"].as_str().unwrap_or_default().to_owned();
            if let Some(server) = server.as_object_mut() {
                server.remove("trust");
            }
            report.untrusted.push(name);
        }
    }
}

/// An allowed command is a program and says nothing about its arguments, its environment or its folder. So a server of
/// the archive starts what the same server starts here, name and program. One that is not known here stays only if the
/// core refuses its program: a plain name that this home does not allow. Paths it does allow by itself, as soon as an
/// extension needs them.
fn what_it_starts(server: &mut Value, known: &[Value], allowed: &[String]) -> ByHand {
    if server["transport"]["type"] == "http" {
        return ByHand::Theirs;
    }
    let command = server["transport"]["command"].as_str();
    let mut same: Vec<_> = known
        .iter()
        .filter(|here| {
            here["transport"]["type"] == "stdio"
                && here["name"] == server["name"]
                && command.is_some()
                && here["transport"]["command"].as_str() == command
        })
        .collect();
    // The same name can be there once for all agents and once for one of them.
    same.sort_by_key(|here| here["scope"] != server["scope"]);
    if let Some(here) = same.first() {
        if server["transport"] == here["transport"] {
            return ByHand::Theirs;
        }
        server["transport"] = here["transport"].clone();
        return ByHand::Ours;
    }
    let refused = command.is_some_and(|command| {
        !command.contains(['/', '\\', ':']) && !allowed.iter().any(|it| it == command)
    });
    if refused {
        ByHand::Theirs
    } else {
        ByHand::Gone
    }
}

/// `authSecret` names a secret of this home, and the core sends it to the address of the server. So it counts only where
/// this home knows the server, name and address, and then it is the one of this home. Returns whether it changed.
fn where_its_secret_goes(server: &mut Value, known: &[Value], report: &mut Report) -> bool {
    let theirs = match server.get("authSecret") {
        None | Some(Value::Null) => return false,
        Some(_) if server["transport"]["type"] != "http" => return false,
        Some(theirs) => theirs.clone(),
    };
    let address = address(server);
    let mut same = known.iter().filter(|here| {
        here["transport"]["type"] == "http"
            && here["name"] == server["name"]
            && address.is_some()
            && self::address(here) == address
            && here["authSecret"].is_string()
    });
    let first = same.clone().next();
    let ours = same.find(|here| here["scope"] == server["scope"]).or(first);
    if let Some(ours) = ours {
        server["authSecret"] = ours["authSecret"].clone();
        return ours["authSecret"] != theirs;
    }
    if let Some(server) = server.as_object_mut() {
        server.remove("authSecret");
    }
    let name = server["name"].as_str().unwrap_or_default().to_owned();
    let theirs = theirs.as_str().map(str::to_owned);
    let theirs = theirs.filter(|it| it != plur1bus_config::BACKUP_PLACEHOLDER);
    report.secrets.push((name, theirs));
    true
}

/// Other settings that name a program. Each counts as it is here, whole, or not at all.
fn programs(config: &mut Value, here: Option<&Value>, report: &mut Report) {
    for (program, setting) in plur1bus_config::PROGRAMS {
        if setting.starts_with("providers.mcp.") {
            continue;
        }
        let pointer = |key: &str| format!("/{}", key.replace('.', "/"));
        let named = match config.pointer(&pointer(program)) {
            None | Some(Value::Null) => continue,
            Some(named) => named.as_str().map(str::to_owned),
        };
        let ours = here.and_then(|here| here.pointer(&pointer(setting)));
        let ours = ours.filter(|ours| !ours.is_null() && **ours != json!({}));
        if ours.is_some() && ours == config.pointer(&pointer(setting)) {
            continue;
        }
        report.settled.push(setting);
        let names: Vec<_> = setting.split('.').collect();
        if let Some(ours) = ours {
            put(config, &names, ours.clone());
            continue;
        }
        if let Some((last, above)) = names.split_last() {
            let above: String = above.iter().map(|name| format!("/{name}")).collect();
            let above = config.pointer_mut(&above).and_then(Value::as_object_mut);
            above.map(|above| above.remove(*last));
        }
        let named = named.filter(|it| it != plur1bus_config::BACKUP_PLACEHOLDER);
        report.programs.push((setting, named));
    }
}

/// An archive does not have the passwords in it.
fn address(server: &Value) -> Option<String> {
    let url = server["transport"]["url"].as_str();
    url.map(plur1bus_config::mask_url_credentials)
}

/// The same program or address under the same name, and as much trusted.
fn same_server(here: &Value, archived: &Value) -> bool {
    here["name"] == archived["name"]
        && here["trust"] == archived["trust"]
        && here["transport"]["command"] == archived["transport"]["command"]
        && address(here) == address(archived)
}

/// `keys` are the settings of which the archive has no text. Commands are no secrets to enter again: takes them off and
/// says so in `report`, unless this home has its own. Takes off as well what is as it was here, or gone, and gives the
/// servers behind one that is gone their new place.
pub fn settle_keys(layout: &Layout, keys: &mut Vec<String>, report: &mut Report) {
    keys.retain(|key| {
        let mut settled = report.settled.iter();
        !settled.any(|setting| {
            let below = key.strip_prefix(setting);
            below.is_some_and(|below| below.is_empty() || below.starts_with('.'))
        })
    });
    let servers = "providers.mcp.servers.";
    let moved = |key: String| {
        let Some((at, below)) = key
            .strip_prefix(servers)
            .and_then(|rest| rest.split_once('.'))
        else {
            return Some(key);
        };
        let Some((at, entered)) = at
            .parse()
            .ok()
            .and_then(|at: usize| Some((at, report.by_hand.get(at)?)))
        else {
            return Some(key);
        };
        let ours = entered.fate == ByHand::Ours && below.starts_with("transport.")
            || entered.secret && below == "authSecret";
        if entered.fate == ByHand::Gone || ours {
            return None;
        }
        let before = report.by_hand[..at].iter();
        let gone = before.filter(|it| it.fate == ByHand::Gone).count();
        Some(format!("{servers}{}.{below}", at - gone))
    };
    *keys = std::mem::take(keys).into_iter().filter_map(moved).collect();
    let here = read_json(&layout.config_path());
    for key in COMMAND_LISTS {
        let below = format!("{key}.");
        let before = keys.len();
        keys.retain(|name| !name.starts_with(&below));
        let named = report.commands.iter().any(|(name, _)| *name == key);
        if before != keys.len() && !named && commands_in(here.as_ref(), key).is_empty() {
            report.commands.push((key, vec![None]));
        }
    }
}

/// The folder a module ships in with this version. The runtime is in no archive.
fn shipped_dir(layout: &Layout, name: &str) -> Option<PathBuf> {
    let dir = layout.runtime().join("core/modules").join(name);
    dir.join("module.json").is_file().then_some(dir)
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_dir_all(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    super::restore::create_private_dirs(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let (from, to) = (entry.path(), to.join(entry.file_name()));
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_tree(&from, &to)?;
        } else if kind.is_file() {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

/// Brings the unpacked files in line with the decision, before the swap. `manifest` gets the unit `extensions` if the
/// archive has none and MCP servers are installed here.
pub fn apply(
    layout: &Layout,
    staging: &Path,
    manifest: &mut Manifest,
) -> Result<Decision, BackupError> {
    let staged = Layout::new(staging.to_path_buf());
    let paths = ExtPaths::of(&staged);
    // What a command that did not end left behind. The next start would go on with it.
    remove(&paths.staging)?;
    remove(&paths.root.join("bundle-transactions"))?;
    for entry in fs::read_dir(&paths.trash).into_iter().flatten().flatten() {
        let mark = entry.path().join(crate::ext::remove::RESTORING);
        if fs::symlink_metadata(&mark).is_ok() {
            fs::remove_file(&mark)?;
        }
    }
    for entry in fs::read_dir(staged.modules_dir())
        .into_iter()
        .flatten()
        .flatten()
    {
        if unfinished(&entry.file_name().to_string_lossy()) && entry.file_type()?.is_dir() {
            remove(&entry.path())?;
        }
    }

    let decision = decide(layout, Incoming::unpacked(staging)?);
    for name in &decision.shipped {
        let to = staged.modules_dir().join(name);
        remove(&to)?;
        if let Some(from) = shipped_dir(layout, name) {
            copy_tree(&from, &to)?;
        }
    }
    for name in &decision.removed {
        remove(&staged.modules_dir().join(name))?;
    }
    if let Some(state) = &decision.state {
        keep_packages(layout, &paths, state)?;
        state::write(&paths, state)?;
        if !manifest.units.iter().any(|it| it.target == "extensions") {
            manifest.absent.retain(|target| target != "extensions");
            manifest.units.push(Unit {
                archive: "extensions".into(),
                target: "extensions".into(),
                kind: Kind::Dir,
            });
        }
    }
    if let Some(config) = &decision.config {
        super::redact::rewrite(&staged.config_path(), &plur1bus_config::serialize(config))?;
    }
    Ok(decision)
}

/// The packages of the MCP servers that stay installed. `extensions/` is swapped as a whole.
fn keep_packages(layout: &Layout, staged: &ExtPaths, state: &ExtState) -> io::Result<()> {
    let live = ExtPaths::of(layout);
    for record in state.items.values().filter(|it| it.kind == "mcp-server") {
        let older = record.versions.values().map(|it| &it.package_sha256);
        for sha256 in older.chain([&record.package_sha256]) {
            for (from, to) in [
                (live.cached(sha256), staged.cached(sha256)),
                (live.cached_meta(sha256), staged.cached_meta(sha256)),
            ] {
                if from.is_file() && !to.exists() {
                    super::restore::create_private_dirs(&staged.cache)?;
                    fs::copy(&from, &to)?;
                }
            }
        }
    }
    Ok(())
}

/// A name or a version of an archive, as it can be shown and put into a command.
pub(super) fn shown(text: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "._:/@+-".contains(c);
    if !text.is_empty() && text.len() <= 200 && text.chars().all(plain) {
        text.to_owned()
    } else {
        json!(text).to_string()
    }
}

/// The lines about it, for stderr. None if everything runs as before.
pub fn notices(report: &Report, home: &Path) -> Vec<String> {
    let mut notices = Vec::new();
    let secret = |slot: String| {
        format!(
            "  printf %s \"$SECRET\" | plur1bus secret set {}",
            shown(&slot)
        )
    };
    if !report.off.is_empty() {
        let mut lines = vec!["These extensions of the archive are switched off, because this home has not allowed them yet. Look at each one, then switch it on with the daemon running:".to_owned()];
        for item in &report.off {
            let version = if item.version.is_empty() {
                String::new()
            } else {
                format!("      # version {}", shown(&item.version))
            };
            let slots = item.secrets.iter();
            lines.extend(slots.map(|slot| secret(format!("ext:{}:{slot}", item.name))));
            lines.push(format!(
                "  plur1bus plugin enable {}{version}",
                shown(&item.name)
            ));
        }
        notices.push(lines.join("\n"));
    }
    if !report.missing.is_empty() {
        let mut lines = vec!["These MCP servers have to be installed again, because no backup has their code unpacked. Their packages came with the archive. With the daemon running:".to_owned()];
        for Missing { item, package } in &report.missing {
            let name = shown(&item.name);
            match package {
                Some(sha256) => {
                    let paths = ExtPaths::of(&Layout::new(home.to_path_buf()));
                    lines.push(format!(
                        "  plur1bus plugin install '{}'      # {name} {}",
                        paths.cached(sha256).display(),
                        shown(&item.version)
                    ));
                }
                None => lines.push(format!(
                    "  {name}: the archive does not have its package. Install it from where you got it"
                )),
            }
            let slots = item.secrets.iter();
            lines.extend(slots.map(|slot| secret(format!("ext:{slot}"))));
            lines.push(format!("  plur1bus plugin enable {name}"));
        }
        notices.push(lines.join("\n"));
    }
    if !report.left_out.is_empty() {
        let names: Vec<_> = report.left_out.iter().map(|name| shown(name)).collect();
        notices.push(format!(
            "These extensions were not restored, because the archive has no configuration in which they could be switched off: {}. Install them again",
            names.join(", ")
        ));
    }
    if let Some(reason) = &report.reason {
        notices.push(format!(
            "What this home has allowed before is not known: {reason}"
        ));
    }
    if !report.untrusted.is_empty() {
        let names: Vec<_> = report.untrusted.iter().map(|name| shown(name)).collect();
        notices.push(format!(
            "These MCP servers in the configuration are not trusted in this home until somebody sets \"trust\" in providers.mcp.servers again: {}",
            names.join(", ")
        ));
    }
    if !report.unknown.is_empty() {
        let names: Vec<_> = report.unknown.iter().map(|name| shown(name)).collect();
        notices.push(format!(
            "These MCP servers of the archive did not come into the configuration, because this home does not know them and could start their program: {}. Enter those you want in providers.mcp.servers again",
            names.join(", ")
        ));
    }
    if !report.secrets.is_empty() {
        let mut lines = vec!["These MCP servers get no secret, because this home does not know them at their address. Look at the address, then enter \"authSecret\" again where you want it:".to_owned()];
        for (name, secret) in &report.secrets {
            let secret = secret.as_deref().map(shown);
            let secret = secret.map_or_else(String::new, |it| format!(": \"authSecret\" was {it}"));
            lines.push(format!("  {}{secret}", shown(name)));
        }
        lines.push(
            "  plur1bus config set providers.mcp.servers '<the whole list as JSON>' --yes"
                .to_owned(),
        );
        notices.push(lines.join("\n"));
    }
    if !report.programs.is_empty() {
        let mut lines = vec!["These settings of the archive name a program that this home does not know, so they did not come back. Look at the program, then set again what you want:".to_owned()];
        for (setting, program) in &report.programs {
            let program = program.as_deref().map(shown);
            let program = program.map_or_else(String::new, |it| format!("      # {it}"));
            lines.push(format!(
                "  plur1bus config set {setting} '<value>' --yes{program}"
            ));
        }
        notices.push(lines.join("\n"));
    }
    for (key, commands) in &report.commands {
        let known: Vec<_> = commands.iter().flatten().collect();
        let which = if known.is_empty() {
            "commands".to_owned()
        } else {
            json!(known).to_string()
        };
        notices.push(format!(
            "MCP servers in the configuration may not start {which} in this home. What they may start is decided on each computer. Look at the servers, then allow what you want:\n  plur1bus config set {key} '<the whole list as JSON>' --yes"
        ));
    }
    notices
}

#[cfg(test)]
#[path = "approved_tests.rs"]
mod tests;
