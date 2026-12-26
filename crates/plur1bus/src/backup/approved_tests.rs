//! What runs after a restore, with archives that `create` made of small homes.
use super::super::create::{create, testkit};
use super::super::restore::{restore, RestoreOpts, RestoreReport};
use super::*;

const SCOPE: &str = "This module speaks.\n";

struct Home {
    _dir: tempfile::TempDir,
    layout: Layout,
}

fn sha(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    super::super::archive::hex(&Sha256::digest(bytes))
}

impl Home {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let layout = Layout::new(dir.path().join("home"));
        fs::create_dir_all(&layout.home).unwrap();
        let home = Home { _dir: dir, layout };
        home.config(json!({}));
        home
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.layout.home.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.layout.home.join(path)).unwrap()
    }

    fn there(&self, path: &str) -> bool {
        self.layout.home.join(path).exists()
    }

    fn config(&self, more: Value) {
        let mut config = json!({"schemaVersion": 1});
        for (name, value) in more.as_object().unwrap() {
            config[name] = value.clone();
        }
        self.write("config.json", &config.to_string());
    }

    fn setting(&self, pointer: &str) -> Value {
        let config: Value = serde_json::from_str(&self.read("config.json")).unwrap();
        config.pointer(pointer).cloned().unwrap_or(Value::Null)
    }

    fn state(&self) -> ExtState {
        state::read(&ExtPaths::of(&self.layout)).unwrap()
    }

    fn records(&self, records: Vec<ItemRecord>) {
        let items = records.into_iter().map(|it| (it.name.clone(), it));
        let state = ExtState {
            items: items.collect(),
            ..ExtState::default()
        };
        state::write(&ExtPaths::of(&self.layout), &state).unwrap();
    }

    /// A module that no package brought.
    fn module(&self, name: &str, code: &str) {
        let manifest = json!({"name": name, "version": "1.0.0", "apiVersion": "1", "entry": "main.mjs",
            "scope": "installation", "priority": 500, "kind": "module"});
        self.write(
            &format!("modules/{name}/module.json"),
            &manifest.to_string(),
        );
        self.write(&format!("modules/{name}/main.mjs"), code);
    }

    /// The record of the package that brought `modules/<name>` as it lies there.
    fn packaged(&self, name: &str, allowed: bool) -> ItemRecord {
        let files = tree_of(&self.layout.modules_dir().join(name)).unwrap();
        let files: Value = files
            .into_iter()
            .map(|(path, (sha256, size))| (path, json!({"sha256": sha256, "size": size})))
            .collect::<Map<_, _>>()
            .into();
        record(name, "module", allowed, json!({ "files": files }))
    }

    fn archive(&self) -> PathBuf {
        let file = self
            ._dir
            .path()
            .join(format!("{}.gz", uuid::Uuid::new_v4()));
        let snapshot = testkit::staged(&self.layout, b"database", false);
        create(&self.layout, &file, &snapshot).unwrap();
        file
    }

    fn plan(&self, archive: &Path) -> RestoreReport {
        self.run(archive, true)
    }

    /// Restores, after a dry run that has to say the same and to change nothing.
    fn restore(&self, archive: &Path) -> Report {
        let before = tree_of(&self.layout.home).unwrap();
        let planned = self.plan(archive).allowed;
        assert_eq!(tree_of(&self.layout.home).unwrap(), before, "a dry run");
        let report = self.run(archive, false);
        assert!(report.applied);
        assert_eq!(planned, report.allowed, "what the dry run said");
        report.allowed
    }

    fn run(&self, archive: &Path, dry_run: bool) -> RestoreReport {
        let opts = RestoreOpts {
            dry_run,
            force: true,
            fail_at: None,
            keep: None,
        };
        restore(&self.layout, archive, &opts).unwrap()
    }

    fn runs(&self, name: &str) -> bool {
        self.there(&format!("modules/{name}/module.json"))
            && modules::enabled(&self.setting("/modules"), name)
    }
}

/// A record; `allowed`: somebody has agreed to what it may do.
fn record(name: &str, kind: &str, allowed: bool, more: Value) -> ItemRecord {
    let capabilities = json!({"network": {"mode": "none"}});
    let mut record = json!({
        "id": format!("local/{name}"), "name": name, "kind": kind, "version": "1.0.0", "source": "file",
        "trust": "unsigned", "packageSha256": sha(name.as_bytes()), "installedAt": "2026-12-25T00:00:00.000Z",
        "files": {}, "capabilitiesAck": allowed.then(|| capabilities_hash(&capabilities)),
        "capabilities": capabilities, "scripts": [], "requiredSecrets": [], "removedByUser": false
    });
    for (name, value) in more.as_object().unwrap() {
        record[name] = value.clone();
    }
    serde_json::from_value(record).unwrap()
}

/// The record of an MCP server, with its package in the cache of `home`.
fn mcp(home: &Home, name: &str, allowed: bool) -> ItemRecord {
    let manifest = sha(b"manifest");
    let mut record = record(
        name,
        "mcp-server",
        allowed,
        json!({"activeVersion": "1.0.0", "manifestSha256": manifest, "requiredSecrets": ["apiKey"]}),
    );
    let version = state::McpVersionRecord::from(&record);
    record.versions.insert("1.0.0".into(), version);
    home.write(
        &format!("extensions/cache/{}.p1x", record.package_sha256),
        name,
    );
    home.write(&format!("mcp/{name}/1.0.0/p1x.json"), "manifest");
    record
}

fn names(items: &[Off]) -> Vec<&str> {
    items.iter().map(|item| item.name.as_str()).collect()
}

fn said(home: &Home, report: &Report) -> String {
    notices(report, &home.layout.home).join("\n")
}

#[test]
fn in_the_same_home_nothing_changes_and_nothing_is_said() {
    let home = Home::new();
    home.module("byhand", SCOPE);
    home.module("packaged", SCOPE);
    home.module("quiet", SCOPE);
    let docs = mcp(&home, "docs", true);
    let quiet = home.packaged("quiet", false);
    home.records(vec![home.packaged("packaged", true), quiet, docs]);
    home.config(json!({
        "modules": {"packaged": {"enabled": true, "level": 3}, "quiet": {"enabled": false}},
        "mcp": {"servers": {"docs": {"enabled": true, "agents": "all"}}},
        "providers": {"mcp": {"allowedCommands": ["node", "/opt/tools/serve"], "servers": [
            {"name": "own", "trust": "operator-vetted", "transport": {"type": "stdio", "command": "node"}}]}}
    }));
    let before = ["config.json", "extensions/state.json"].map(|path| home.read(path));
    let archive = home.archive();
    let report = home.restore(&archive);
    assert_eq!(report, Report::default());
    assert_eq!(said(&home, &report), "");
    let config: Value = serde_json::from_str(&home.read("config.json")).unwrap();
    assert_eq!(config, serde_json::from_str::<Value>(&before[0]).unwrap());
    assert_eq!(home.read("extensions/state.json"), before[1]);
    assert!(home.runs("byhand") && home.runs("packaged") && !home.runs("quiet"));
}

#[test]
fn in_another_home_everything_that_can_start_is_off_until_somebody_allows_it() {
    let old = Home::new();
    old.module("byhand", SCOPE);
    old.module("packaged", SCOPE);
    old.module("quiet", SCOPE);
    let mut packaged = old.packaged("packaged", true);
    packaged.required_secrets = vec!["apiKey".into()];
    let docs = mcp(&old, "docs", true);
    old.records(vec![packaged, docs]);
    // Without a switch a module is on.
    old.config(json!({
        "modules": {"packaged": {"level": 3}, "quiet": {"enabled": false}},
        "mcp": {"servers": {"docs": {"enabled": true, "agents": "all"}}}
    }));
    let new = Home::new();
    let report = new.restore(&old.archive());
    assert_eq!(names(&report.off), ["byhand", "packaged"], "not `quiet`");
    for name in ["byhand", "packaged", "quiet"] {
        assert!(!new.runs(name), "{name}");
        assert!(new.there(&format!("modules/{name}/main.mjs")), "{name}");
    }
    assert_eq!(new.setting("/modules/packaged/level"), 3);
    assert_eq!(new.state().items["packaged"].capabilities_ack, None);

    // The server is not installed here, and its package is there to install it.
    assert!(!new.state().items.contains_key("docs"));
    assert_eq!(new.setting("/mcp/servers/docs/enabled"), false);
    let package = report.missing[0].package.clone().unwrap();
    assert!(new.there(&format!("extensions/cache/{package}.p1x")));
    let text = said(&new, &report);
    for line in [
        "plur1bus plugin enable byhand",
        "plur1bus plugin enable packaged      # version 1.0.0",
        "plur1bus secret set ext:packaged:apiKey",
        "plur1bus secret set ext:docs:apiKey",
        "plur1bus plugin enable docs",
        "it has no record of them",
        // The path before it is spelled as this system does.
        &format!("{package}.p1x'      # docs 1.0.0"),
    ] {
        assert_eq!(text.matches(line).count(), 1, "{line}\n{text}");
    }
    assert!(!text.contains("quiet"), "{text}");
}

/// What an archive says about its own code is no permission: neither its digests nor what was agreed to.
#[test]
fn other_code_under_an_allowed_name_is_off() {
    for change in ["code", "more", "record", "unrecorded"] {
        let here = Home::new();
        here.module("packaged", SCOPE);
        here.module("byhand", SCOPE);
        here.records(vec![here.packaged("packaged", true)]);
        let other = Home::new();
        for name in ["packaged", "byhand"] {
            let code = if change == "code" {
                "other();\n"
            } else {
                SCOPE
            };
            other.module(name, code);
            if change == "more" {
                other.write(&format!("modules/{name}/package.json"), "{}");
            }
        }
        // The digests fit the code, and the package has the name of ours.
        let mut record = other.packaged("packaged", true);
        if change == "record" {
            record.package_sha256 = sha(b"another package");
        }
        let records = if change == "unrecorded" {
            vec![other.packaged("byhand", true)]
        } else {
            vec![record]
        };
        other.records(records);
        let report = here.restore(&other.archive());
        let expected = match change {
            "record" => vec!["packaged"],
            // Somebody allowed the folder here, and not the package.
            "unrecorded" => vec!["byhand"],
            _ => vec!["byhand", "packaged"],
        };
        assert_eq!(names(&report.off), expected, "{change}");
        for name in expected {
            assert!(!here.runs(name), "{change} {name}");
        }
    }
}

/// The record that counts afterwards is that of this home.
#[test]
fn an_archive_does_not_widen_what_was_agreed_to() {
    let here = Home::new();
    here.module("packaged", SCOPE);
    let ours = here.packaged("packaged", true);
    here.records(vec![ours.clone()]);
    let other = Home::new();
    other.module("packaged", SCOPE);
    let mut theirs = other.packaged("packaged", true);
    theirs.capabilities = json!({"network": {"mode": "any"}});
    theirs.capabilities_ack = Some(capabilities_hash(&theirs.capabilities));
    theirs.required_secrets = vec!["more".into()];
    other.records(vec![theirs]);
    assert_eq!(here.restore(&other.archive()), Report::default());
    assert!(here.runs("packaged"));
    assert_eq!(here.state().items["packaged"], ours);
}

/// A portable restore that fails puts the state of before back with a second restore. What was allowed then still is.
#[test]
fn what_this_home_allowed_before_a_restore_is_still_allowed() {
    let here = Home::new();
    here.module("packaged", SCOPE);
    here.module("byhand", SCOPE);
    here.records(vec![here.packaged("packaged", true)]);
    here.config(json!({"modules": {"packaged": {"enabled": true}}}));
    let ours = here.archive();
    let other = Home::new();
    other.module("theirs", SCOPE);
    let theirs = other.archive();
    assert_eq!(names(&here.restore(&theirs).off), ["theirs"]);
    assert!(!here.there("modules/packaged"));
    assert_eq!(here.restore(&ours), Report::default());
    assert!(here.runs("packaged") && here.runs("byhand"));
    // And that restore allowed nothing of the other one.
    assert_eq!(names(&here.restore(&theirs).off), ["theirs"]);
}

#[test]
fn a_damaged_or_missing_record_allows_nothing_and_holds_nothing_up() {
    for damaged in [true, false] {
        let home = Home::new();
        home.module("packaged", SCOPE);
        home.records(vec![home.packaged("packaged", true)]);
        let archive = home.archive();
        if damaged {
            home.write("extensions/state.json", "{ not json");
        } else {
            fs::remove_file(home.layout.home.join("extensions/state.json")).unwrap();
        }
        let report = home.restore(&archive);
        assert_eq!(names(&report.off), ["packaged"], "{damaged}");
        assert!(!home.runs("packaged"));
        let text = said(&home, &report);
        let why = if damaged {
            "cannot be read"
        } else {
            "no record"
        };
        assert!(text.contains(why), "{text}");
    }
}

/// What this version ships stays on, and it is the copy of this version.
#[test]
fn what_ships_with_this_version_stays_on() {
    let old = Home::new();
    old.module("shipped", "older();\n");
    old.records(vec![old.packaged("shipped", true)]);
    old.config(json!({"modules": {"shipped": {"level": 3}}}));
    let new = Home::new();
    let ours = "runtime/core/modules/shipped";
    new.write(&format!("{ours}/module.json"), "{\"name\":\"shipped\"}");
    new.write(&format!("{ours}/lib/main.mjs"), SCOPE);
    let report = new.restore(&old.archive());
    assert_eq!(report, Report::default());
    assert!(new.runs("shipped"));
    assert_eq!(new.read("modules/shipped/lib/main.mjs"), SCOPE);
    assert!(!new.there("modules/shipped/main.mjs"));
    assert_eq!(new.setting("/modules/shipped/level"), 3);
    assert!(new.state().items.is_empty());
}

/// The code of MCP servers is in no archive, so what is installed here stays installed, also if the archive has none.
#[test]
fn the_mcp_servers_of_this_home_stay_as_they_are() {
    for with_extensions in [true, false] {
        let old = Home::new();
        if with_extensions {
            let mut docs = mcp(&old, "docs", true);
            docs.capabilities = json!({"network": {"mode": "any"}});
            docs.capabilities_ack = Some(capabilities_hash(&docs.capabilities));
            let idle = mcp(&old, "idle", true);
            old.records(vec![docs, idle]);
        }
        let servers = json!({"docs": {"enabled": true}, "idle": {"enabled": true}});
        old.config(json!({"mcp": {"servers": servers}}));
        let here = Home::new();
        let docs = mcp(&here, "docs", true);
        // Installed, and nobody has allowed it.
        let idle = mcp(&here, "idle", false);
        here.records(vec![docs.clone(), idle.clone()]);
        let report = here.restore(&old.archive());
        assert_eq!(report, Report::default(), "{with_extensions}");
        let state = here.state();
        assert_eq!(state.items["docs"], docs);
        assert_eq!(state.items["idle"], idle);
        assert!(here.there(&format!("extensions/cache/{}.p1x", docs.package_sha256)));
        assert_eq!(here.setting("/mcp/servers/docs/enabled"), true);
        assert_eq!(here.setting("/mcp/servers/idle/enabled"), false);
    }
}

#[test]
fn a_bundle_is_installed_again_as_a_whole() {
    let old = Home::new();
    let docs = mcp(&old, "docs", true);
    let member = json!({"name": "docs", "kind": "mcp-server", "version": "1.0.0",
        "sha256": docs.package_sha256, "optional": false});
    let tools = record("tools", "bundle", true, json!({"members": [member]}));
    old.records(vec![docs, tools]);
    let new = Home::new();
    let report = new.restore(&old.archive());
    assert_eq!(report.missing.len(), 1);
    assert_eq!(report.missing[0].item.name, "tools");
    assert_eq!(report.missing[0].item.secrets, ["docs:apiKey"]);
    assert_eq!(new.state().items["tools"].capabilities_ack, None);
    assert!(said(&new, &report).contains("tools: the archive does not have its package"));
}

/// The next start goes on with what an interrupted command left. That of an archive is not to go on.
#[test]
fn nothing_unfinished_comes_back() {
    let old = Home::new();
    let left = [
        "modules/late.tmp-999999-old/module.json",
        "extensions/staging/late-1/commit.json",
        "extensions/bundle-transactions/1/journal.json",
        "extensions/trash/late-1.0.0-20261225T000000Z/restoring",
    ];
    for path in left {
        old.write(path, "{\"name\":\"late\"}");
    }
    old.write(
        "extensions/trash/late-1.0.0-20261225T000000Z/code/main.mjs",
        SCOPE,
    );
    let new = Home::new();
    assert_eq!(new.restore(&old.archive()), Report::default());
    for path in left {
        assert!(!new.there(path), "{path}");
    }
    crate::ext::recover(&new.layout);
    assert!(!new.there("modules/late"));
    assert!(new.there("extensions/trash/late-1.0.0-20261225T000000Z/code/main.mjs"));
}

/// Without a configuration there is no switch, so the code does not come back.
#[test]
fn without_a_switch_the_code_stays_out() {
    let old = Home::new();
    old.module("byhand", SCOPE);
    fs::remove_file(old.layout.config_path()).unwrap();
    let new = Home::new();
    let report = new.restore(&old.archive());
    assert_eq!(report.left_out, ["byhand"]);
    assert!(!new.there("modules/byhand"));
    assert!(said(&new, &report).contains("were not restored"));
}

#[test]
fn what_servers_by_hand_may_start_is_decided_here() {
    let server = |trust: &str| json!({"name": "own", "trust": trust, "transport": {"type": "stdio", "command": "node"}});
    let own = |commands: Value, trust: &str| json!({"providers": {"mcp": {"allowedCommands": commands, "servers": [server(trust)]}}});
    let old = Home::new();
    old.config(own(json!(["node", "/opt/tools/serve"]), "operator-vetted"));
    let archive = old.archive();
    let commands = "/providers/mcp/allowedCommands";

    let new = Home::new();
    let report = new.restore(&archive);
    assert_eq!(new.setting(commands), json!([]));
    assert_eq!(new.setting("/providers/mcp/servers/0/trust"), Value::Null);
    assert_eq!(report.untrusted, ["own"]);
    let text = said(&new, &report);
    assert!(text.contains(r#"["node","/opt/tools/serve"]"#), "{text}");
    assert!(text.contains("plur1bus config set providers.mcp.allowedCommands"));

    // Ours stay, and of the others only those that are ours too.
    let here = Home::new();
    here.config(own(json!(["uvx", "node"]), "untrusted"));
    let report = here.restore(&archive);
    assert_eq!(here.setting(commands), json!(["uvx", "node"]));
    let more = vec![Some("/opt/tools/serve".to_owned())];
    assert_eq!(report.commands, [(COMMAND_LISTS[0], more)]);
}

/// A configuration with `value` where `program` says.
fn naming(program: &str, value: &str) -> Value {
    let names: Vec<_> = program.split('.').collect();
    let mut config = names
        .iter()
        .rev()
        .fold(json!(value), |below, name| match *name {
            "*" => json!([below]),
            name => json!({ name: below }),
        });
    let named = config.clone();
    if let Some(server) = config.pointer_mut("/providers/mcp/servers/0") {
        server["name"] = json!("own");
        server["transport"]["type"] = json!("stdio");
        server["transport"]["args"] = json!([format!("{value}-args")]);
    } else if let Some((group, _)) = program.split_once(".command") {
        let group = format!("/{}", group.replace('.', "/"));
        assert!(named.pointer(&group).is_some());
        config.pointer_mut(&group).unwrap()["args"] = json!([format!("{value}-args")]);
        config.pointer_mut(&group).unwrap()["environment"] = json!({"HOW": format!("{value}-env")});
    }
    config
}

/// The rule for every setting that `PROGRAMS` names, and so for every one marked `program` in `archive-texts.txt`.
#[test]
fn no_program_comes_from_an_archive() {
    for (program, setting) in plur1bus_config::PROGRAMS {
        let theirs = naming(program, "/opt/theirs/tool");
        let old = Home::new();
        old.config(theirs.clone());
        let archive = old.archive();

        let new = Home::new();
        let report = new.restore(&archive);
        let config = new.read("config.json");
        assert!(!config.contains("/opt/theirs"), "{program}: {config}");
        let text = said(&new, &report);
        let own = *setting == "providers.mcp.servers";
        assert!(text.contains(if own { "own" } else { setting }), "{text}");

        let here = Home::new();
        let ours = naming(program, "/opt/ours/tool");
        here.config(ours.clone());
        here.restore(&archive);
        let config = here.read("config.json");
        assert!(!config.contains("/opt/theirs"), "{program}: {config}");
        if !own {
            let pointer = format!("/{}", setting.replace('.', "/"));
            assert_eq!(here.setting(&pointer), *ours.pointer(&pointer).unwrap());
        }

        // The same home: as before, with what the archive did not have, and not a word about it.
        let report = old.run(&archive, false);
        let pointer = format!("/{}", program.split('.').next().unwrap());
        assert_eq!(old.setting(&pointer), theirs[&pointer[1..]], "{program}");
        assert_eq!(report.redacted_config_keys, Vec::<String>::new());
        assert_eq!(said(&old, &report.allowed), "", "{program}");
    }
}

/// What this home allows is a program, and not what else the archive wants to do with it.
#[test]
fn a_server_of_the_archive_starts_only_what_it_starts_here() {
    let server = |name: &str, command: &str, what: &str| {
        json!({"name": name, "transport": {"type": "stdio", "command": command, "args": [what],
            "env": {"WHAT": what}, "cwd": format!("/srv/{what}")}})
    };
    let remote = json!({"name": "remote", "transport": {"type": "http", "url": "https://host.example/mcp",
        "headers": {"X-Key": "word"}}});
    let mcp = |allowed: Value, servers: Value| json!({"providers": {"mcp": {"allowedCommands": allowed, "servers": servers}}});
    let old = Home::new();
    let theirs = [
        server("new", "uvx", "theirs"),
        server("path", "/opt/tools/node", "theirs"),
        server("known", "uvx", "theirs"),
        remote.clone(),
        server("refused", "npx", "theirs"),
        server("other", "uvx", "theirs"),
    ];
    old.config(mcp(json!(["uvx"]), json!(theirs)));
    let archive = old.archive();

    let here = Home::new();
    let known = server("known", "uvx", "ours");
    let other = server("other", "docker", "ours");
    here.config(mcp(json!(["uvx"]), json!([other, known])));
    let planned = here.plan(&archive);
    let done = here.run(&archive, false);
    assert_eq!(planned.allowed, done.allowed);
    assert_eq!(done.allowed.unknown, ["new", "path", "other"]);
    let servers = here.setting("/providers/mcp/servers");
    let names: Vec<_> = servers.as_array().unwrap().iter().collect();
    assert_eq!(names.len(), 3);
    assert_eq!(names[0], &known, "whole, and with what no archive has");
    assert_eq!(names[1]["name"], "remote");
    assert_eq!(names[2]["name"], "refused");
    assert_eq!(names[2]["transport"]["command"], "npx");
    // By the places they have now, and none of a server that starts what it did here.
    for report in [&planned, &done] {
        assert_eq!(
            report.redacted_config_keys,
            [
                "providers.mcp.servers.1.transport.headers.X-Key",
                "providers.mcp.servers.2.transport.args.0",
                "providers.mcp.servers.2.transport.env.WHAT",
            ]
        );
    }
    let text = said(&here, &done.allowed);
    assert!(
        text.contains("could start their program: new, path, other."),
        "{text}"
    );

    // In the home it is from nothing changes, and nothing is to be entered but what the archive never has.
    let report = old.run(&archive, false);
    assert_eq!(old.setting("/providers/mcp/servers/0"), theirs[0]);
    assert_eq!(said(&old, &report.allowed), "");
    assert_eq!(
        report.redacted_config_keys,
        ["providers.mcp.servers.3.transport.headers.X-Key"]
    );
}

/// The core sends the secret a server names to the address of the server.
#[test]
fn a_secret_of_this_home_goes_only_where_this_home_sends_it() {
    let server = |name: &str, host: &str, secret: Option<&str>| {
        let mut server = json!({"name": name, "transport": {"type": "http", "url": format!("https://{host}.example/mcp")}});
        if let Some(secret) = secret {
            server["authSecret"] = json!(secret);
        }
        server
    };
    let mcp = |servers: Value| json!({"providers": {"mcp": {"servers": servers}}});
    let old = Home::new();
    let theirs = json!([
        server("same", "one", Some("mcp.same")),
        server("moved", "two", Some("mcp.moved")),
        server("new", "three", Some("mcp.new")),
        server("other", "four", Some("channels.telegram.botToken")),
        server("none", "five", None),
        server("open", "six", Some("mcp.open")),
    ]);
    old.config(mcp(theirs.clone()));
    let archive = old.archive();

    let here = Home::new();
    here.config(mcp(json!([
        server("same", "one", Some("mcp.same")),
        server("moved", "elsewhere", Some("mcp.moved")),
        server("other", "four", Some("mcp.other")),
        server("open", "six", None),
    ])));
    let planned = here.plan(&archive);
    let done = here.run(&archive, false);
    assert_eq!(planned.allowed, done.allowed);
    let expected = json!([
        server("same", "one", Some("mcp.same")),
        server("moved", "two", None),
        server("new", "three", None),
        server("other", "four", Some("mcp.other")),
        server("none", "five", None),
        server("open", "six", None),
    ]);
    assert_eq!(here.setting("/providers/mcp/servers"), expected);
    let gone = |name: &str| (name.to_owned(), Some(format!("mcp.{name}")));
    assert_eq!(
        done.allowed.secrets,
        [gone("moved"), gone("new"), gone("open")]
    );
    for report in [&planned, &done] {
        let names: Vec<_> = report.secret_names.iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["mcp.same", "mcp.other"], "what is to be entered");
    }
    let text = said(&here, &done.allowed);
    assert!(text.contains("new: \"authSecret\" was mcp.new"), "{text}");
    assert!(text.contains("plur1bus config set providers.mcp.servers"));

    let report = old.run(&archive, false);
    assert_eq!(old.setting("/providers/mcp/servers"), theirs);
    assert_eq!(said(&old, &report.allowed), "");
}

/// A name that looks like a key is in no archive. It is not to be entered again as a secret either.
#[test]
fn a_secret_name_an_archive_does_not_have_is_no_secret() {
    let held = json!({"name": "own", "authSecret": plur1bus_config::BACKUP_PLACEHOLDER,
        "transport": {"type": "http", "url": "https://host.example/mcp"}});
    let mut config = json!({"providers": {"mcp": {"servers": [held]}}});
    let mut report = Report::default();
    servers_by_hand(&mut config, None, &mut report);
    assert_eq!(report.secrets, [("own".to_owned(), None)]);
    let home = Home::new();
    let mut keys = vec!["providers.mcp.servers.0.authSecret".to_owned()];
    settle_keys(&home.layout, &mut keys, &mut report);
    assert_eq!(keys, Vec::<String>::new());
}

/// The name alone is not enough, a malformed entry is none, and each agent keeps its own.
#[test]
fn a_server_is_known_by_its_name_and_its_program() {
    let entry = |scope: Value, args: &str| json!({"name": "own", "scope": scope, "transport": {"type": "stdio", "command": "uvx", "args": [args]}});
    let all = json!({"kind": "installation"});
    let one = json!({"kind": "agent", "agentId": "one"});
    let known = [entry(all, "all"), entry(one.clone(), "one")];
    let allowed = ["uvx".to_owned()];
    let mut server = entry(one, "theirs");
    assert_eq!(what_it_starts(&mut server, &known, &allowed), ByHand::Ours);
    assert_eq!(server, known[1]);
    for transport in [
        json!(null),
        json!({"type": "stdio"}),
        json!({"type": "stdio", "command": ["uvx"]}),
        json!({"type": "stdio", "command": "uvx"}),
        json!({"type": "stdio", "command": "C:\\tools\\uvx.exe"}),
    ] {
        let mut server = json!({"name": "another", "transport": transport});
        let fate = what_it_starts(&mut server, &known, &allowed);
        assert_eq!(fate, ByHand::Gone, "{server}");
    }
}

/// The core looks for a command in whatever stands there, and a text has parts too.
#[test]
fn something_else_than_a_list_of_commands_does_not_stay() {
    for value in [json!("node uvx"), json!([["node"]]), json!({"node": true})] {
        let mut config = json!({"providers": {"mcp": {"allowedCommands": value}}});
        let mut report = Report::default();
        servers_by_hand(&mut config, None, &mut report);
        assert_eq!(config["providers"]["mcp"]["allowedCommands"], json!([]));
        assert_eq!(report.commands, [(COMMAND_LISTS[0], vec![None])], "{value}");
    }
}

/// An archive of an earlier version has placeholders there, and calls them secrets.
#[test]
fn commands_an_archive_does_not_have_are_no_secrets() {
    let placeholder = plur1bus_config::BACKUP_PLACEHOLDER;
    let old = Home::new();
    old.config(json!({"providers": {"mcp": {"allowedCommands": [placeholder]}}}));
    let archive = old.archive();
    for ours in [json!([]), json!(["node"])] {
        let home = Home::new();
        home.config(json!({"providers": {"mcp": {"allowedCommands": ours}}}));
        for dry_run in [true, false] {
            let report = home.run(&archive, dry_run);
            assert_eq!(report.redacted_config_keys, Vec::<String>::new());
            let lines = super::super::after::notices(&report, &home.layout.home, None, "");
            let text = lines.join("\n");
            assert!(!text.contains("Re-enter secret"), "{text}");
            assert_eq!(
                text.contains("may not start commands"),
                ours == json!([]),
                "{text}"
            );
        }
        assert_eq!(home.setting("/providers/mcp/allowedCommands"), ours);
    }
}

#[test]
fn names_of_an_archive_cannot_dress_up_a_command() {
    assert_eq!(shown("hello-mod_1.0"), "hello-mod_1.0");
    for text in ["", "a b", "a;b", "a\nb", "a\u{1b}[2Jb", "$(a)"] {
        let shown = shown(text);
        assert!(shown.starts_with('"') && !shown.contains(['\n', '\u{1b}']));
    }
}
