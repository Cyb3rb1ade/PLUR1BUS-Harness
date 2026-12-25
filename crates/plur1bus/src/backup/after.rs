//! What there is to do after a restore. Every hint about it comes from here, in the order in which it is done: what is
//! gone, what to set again, and what another computer does not have. For stderr only.
use super::restore::{RestoreReport, NOTHING_ON_RECORD};
use crate::config_redaction::ConfigDisclosurePolicy;
use crate::paths::Layout;
use plur1bus_config::{EngineSetting, BACKUP_PLACEHOLDER};
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use std::path::Path;

const APPROVALS: &str = "state/approvals.sqlite";

/// The command that sets this setting again.
pub fn command(setting: &EngineSetting) -> String {
    let value = if setting.list {
        "'<the whole list as JSON>'".to_owned()
    } else if setting.values.is_empty() {
        "<value>".to_owned()
    } else {
        format!("<{}>", setting.values.join("|"))
    };
    format!("plur1bus config set {} {value} --yes", setting.key)
}

/// What to do about the settings that are not in an archive and are no secrets, with the command for each.
pub fn settings(keys: &[String]) -> Vec<String> {
    let mut found: Vec<_> = keys
        .iter()
        .filter_map(|key| plur1bus_config::archive_setting(key))
        .collect();
    found.sort_by(|one, other| one.key.cmp(&other.key));
    found.dedup_by(|one, other| one.key == other.key);
    let (engine, harness): (Vec<_>, Vec<_>) = found
        .into_iter()
        .partition(|setting| setting.key.starts_with("engine."));
    let commands = |settings: &[EngineSetting]| {
        let lines = settings.iter().map(|it| format!("  {}", command(it)));
        lines.collect::<Vec<_>>().join("\n")
    };
    let mut notices = Vec::new();
    if !harness.is_empty() {
        let mut text = format!(
            "These settings are not in the archive and have to be set again after a restore. They are no secrets:\n{}",
            commands(&harness)
        );
        if harness
            .iter()
            .any(|setting| setting.key.ends_with("llowlist"))
        {
            text.push_str("\nThe list of who may write to the bot is not complete until then: whoever is missing gets no answer");
        }
        notices.push(text);
    }
    if !engine.is_empty() {
        let mut text = format!(
            "These engine settings are not in the archive and have to be set again after a restore. They are no secrets:\n{}\nThe Rust engine does not start until then. The Node engine starts all the same and takes {BACKUP_PLACEHOLDER:?} for their value",
            commands(&engine)
        );
        if engine.iter().any(|setting| setting.place) {
            text.push_str(". DO NOT START IT BEFORE: one of them says where cards are kept, so it would not find the ones that are there and put new ones elsewhere");
        }
        notices.push(text);
    }
    notices
}

/// Every name in the secret store that the configuration uses, with the setting it is in. What is switched off needs none.
pub fn secret_names(layout: &Layout, config: &Value) -> Vec<(String, String)> {
    let mut config = config.clone();
    plur1bus_config::apply_defaults(&mut config);
    let paths: Vec<String> = match ConfigDisclosurePolicy::load(layout, &config) {
        Ok(policy) => policy.reference_paths(&config).into_iter().collect(),
        Err(_) => {
            let schema: Value =
                serde_json::from_str(plur1bus_config::SCHEMA_JSON).expect("embedded schema");
            plur1bus_config::reference_paths_with_schema(&config, &schema)
        }
    };
    let mut names: Vec<(String, String)> = Vec::new();
    for path in paths {
        // The others name an environment variable or a file.
        if !["Secret", "Ref", "_ref"]
            .iter()
            .any(|end| path.ends_with(end))
        {
            continue;
        }
        let ends = path.match_indices('/').map(|(at, _)| &path[..at]);
        if ends
            .filter_map(|above| config.pointer(above))
            .any(|above| above.get("enabled") == Some(&json!(false)))
        {
            continue;
        }
        let Some(name) = config.pointer(&path).and_then(Value::as_str) else {
            continue;
        };
        if !names.iter().any(|(known, _)| known == name) {
            let key = path[1..].replace('/', ".");
            names.push((name.to_owned(), key.replace("~1", "/").replace("~0", "~")));
        }
    }
    names
}

/// Whether somebody was ever asked for an approval or gave a permission. Only then is there something to prove.
pub fn has_approvals(home: &Path) -> bool {
    let read = || -> rusqlite::Result<bool> {
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        Connection::open_with_flags(home.join(APPROVALS), flags)?.query_row(
            "SELECT EXISTS (SELECT 1 FROM approval_chain)",
            [],
            |row| row.get(0),
        )
    };
    read().unwrap_or(true)
}

fn elsewhere(report: &RestoreReport, home: &Path) -> Vec<String> {
    let mut lines = vec![
        "On another computer than the old one the secrets are missing, which no backup of this kind has. Start the daemon there, then:".to_owned(),
    ];
    for (name, key) in &report.secret_names {
        lines.push(format!(
            "  printf %s \"$SECRET\" | plur1bus secret set {name}      # {key}"
        ));
    }
    if report.agents {
        lines.push(
            "  plur1bus login <provider>      # once for every provider you were signed in with"
                .to_owned(),
        );
    }
    let mut notices = Vec::new();
    if lines.len() > 1 {
        notices.push(lines.join("\n"));
    }
    if report.approvals && report.units.iter().any(|unit| unit.target == APPROVALS) {
        let file = home.join(APPROVALS);
        notices.push(format!(
            "The permissions and approvals in this archive count on another computer only with the two keys that prove them. Without them every permission is suspended, and nothing new can be approved. Either pass the keys on, and then run plur1bus daemon restart:\n  old computer: plur1bus secret get approvals.chain-key.v1 --reveal\n  new computer: printf %s \"$SECRET\" | plur1bus secret set approvals.chain-key.v1\n  and the same with approvals.signing-key.v1\nOr begin anew: with the daemon stopped, move {} away. Permissions then have to be given again",
            file.display()
        ));
    }
    notices
}

/// All of it. `workspace_key` is what there is to say about the keys agents keep, and `home_flag` what every command
/// needs in this home, ` --home …` or nothing.
pub fn notices(
    report: &RestoreReport,
    home: &Path,
    workspace_key: Option<String>,
    home_flag: &str,
) -> Vec<String> {
    let mut notices = report.notices.clone();
    if report.nothing_on_record {
        notices.push(format!("WARNING: {NOTHING_ON_RECORD}"));
    }
    let secrets: Vec<_> = report
        .redacted_config_keys
        .iter()
        .filter(|key| plur1bus_config::archive_setting(key).is_none())
        .collect();
    if !secrets.is_empty() {
        notices.push(format!(
            "Re-enter secret for config keys: {} (Telegram webhook secrets are regenerated automatically)",
            json!(secrets)
        ));
    }
    let mut commands = settings(&report.redacted_config_keys);
    commands.extend(super::approved::notices(&report.allowed, home));
    // It belongs before the first start, and the secrets after it.
    let elsewhere = elsewhere(report, home);
    let some = !commands.is_empty() || !elsewhere.is_empty();
    commands.extend(workspace_key);
    commands.extend(elsewhere);
    if some && !home_flag.is_empty() {
        commands.push(format!(
            "This is not the usual home: every plur1bus command for it needs{home_flag}"
        ));
    }
    notices.extend(commands);
    notices
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_is_named_once_and_only_where_it_is_used() {
        let home = tempfile::tempdir().unwrap();
        let layout = Layout::new(home.path().to_path_buf());
        let config = json!({"schemaVersion": 1,
            "channels": {
                "telegram": {"enabled": true},
                "discord": {"enabled": false, "tokenSecret": "discord.off"},
                "email": {"enabled": true, "imap": {"passwordSecret": "mail"}, "smtp": {"passwordSecret": "mail"}}
            },
            "engine": {"embedding": {"apiKeyRef": "models.key", "apiKeyEnv": "MODELS_KEY"}},
            "providers": {"mine": {"apiKeyRef": "mine.key"}}
        });
        let named = secret_names(&layout, &config);
        let names: Vec<_> = named.iter().map(|(name, _)| name.as_str()).collect();
        for name in [
            "channels.telegram.botToken",
            "mail",
            "models.key",
            "mine.key",
        ] {
            let count = names.iter().filter(|known| **known == name).count();
            assert_eq!(count, 1, "{name}: {names:?}");
        }
        for name in ["discord.off", "MODELS_KEY"] {
            assert!(!names.contains(&name), "{names:?}");
        }
        let telegram = "channels.telegram.tokenSecret".to_owned();
        assert!(named.contains(&("channels.telegram.botToken".to_owned(), telegram)));
    }

    #[test]
    fn a_setting_is_named_once_with_its_command() {
        let keys = [
            "channels.telegram.allowlist.0",
            "channels.telegram.allowlist.10",
            "channels.telegram.webhook.secret",
            "engine.recall.contextWeighting.mode",
        ];
        let said = settings(&keys.map(str::to_owned));
        assert_eq!(said.len(), 2, "{said:?}");
        let command =
            "plur1bus config set channels.telegram.allowlist '<the whole list as JSON>' --yes";
        assert_eq!(said[0].matches(command).count(), 1, "{}", said[0]);
        assert!(!said[0].contains("engine") && !said.concat().contains("webhook"));
        assert!(said[1].contains("engine.recall.contextWeighting.mode <shadow|active>"));
        assert!(settings(&[]).is_empty());
    }
}
