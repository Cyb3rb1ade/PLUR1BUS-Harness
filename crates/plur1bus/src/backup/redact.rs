//! Apply schema-owned disclosure policy only to the private backup copy of `config.json` (SH2).
//!
//! References are preserved without reading their targets. Declared literals become placeholders and endpoint URLs lose
//! only userinfo/query/fragment values. Restore keeps that copy, except for the existing Telegram webhook regeneration: the channel
//! registers the new random value with `setWebhook` when it starts. Unmodified configurations retain their original bytes.
use super::BackupError;
use crate::config_redaction::ConfigDisclosurePolicy;
use crate::paths::Layout;
use serde_json::Value;
use std::fs;
use std::io;
use std::path::Path;

/// Stands where a redacted value was. The Rust engine knows it too and does not start with it.
pub use plur1bus_config::BACKUP_PLACEHOLDER as PLACEHOLDER;

// This existing channel behavior is regeneration, not a disclosure-policy list (owner SH2 ruling).
const WEBHOOK_PATH: &[&str] = &["channels", "telegram", "webhook", "secret"];

fn slot<'a>(config: &'a mut Value, path: &[&str]) -> Option<&'a mut Value> {
    let mut cur = config;
    for key in path {
        cur = cur.get_mut(*key)?;
    }
    Some(cur)
}

/// The configuration text with every secret value replaced, or `None` when it held none (nothing is to be rewritten then).
fn redacted(layout: &Layout, text: &[u8]) -> Result<(Option<String>, Vec<String>), BackupError> {
    let config = super::config_json::parse(text).map_err(|_| {
        BackupError::new(
            "config-unreadable",
            "config.json must be valid JSON with unique object member names before it can be checked for secret values; repair it first (plur1bus 1staid repair)",
        )
    })?;
    let installed = ConfigDisclosurePolicy::load(layout, &config)
        .map_err(|error| BackupError::new("config-policy-invalid", error.to_string()))?;
    let schema: Value = serde_json::from_str(plur1bus_config::SCHEMA_JSON).map_err(|_| {
        BackupError::new(
            "config-policy-invalid",
            "the installed configuration schema is not valid JSON",
        )
    })?;
    let original = config;
    let mut config = installed.harness_config(&original);
    let (mut keys, _) = super::config_policy::redact(&mut config, &schema)?;
    keep_engine_texts(&original, &mut config, &mut keys)?;
    plur1bus_config::keep_known_texts(&original, &mut config, &mut keys);
    plur1bus_config::drop_refused_placeholders(&mut config);
    let mut changed = config != installed.harness_config(&original);
    for (name, schema) in installed.module_schemas() {
        let Some(original_module) = original
            .get("modules")
            .and_then(|modules| modules.get(name))
        else {
            continue;
        };
        let mut module = original_module.clone();
        let (module_keys, module_changed) = super::config_policy::redact(&mut module, schema)
            .map_err(|error| {
                BackupError::new(error.reason, format!("module {name}: {}", error.detail))
            })?;
        if let (Some(enabled), Some(object)) = (
            original_module
                .get("enabled")
                .filter(|value| value.is_boolean()),
            module.as_object_mut(),
        ) {
            object.insert("enabled".into(), enabled.clone());
        }
        if let Some(modules) = config.get_mut("modules").and_then(Value::as_object_mut) {
            modules.insert(name.to_owned(), module);
        }
        let prefix = format!("modules.{name}");
        keys.extend(module_keys.into_iter().map(|key| {
            if key.is_empty() {
                prefix.clone()
            } else {
                format!("{prefix}.{key}")
            }
        }));
        changed |= module_changed;
    }
    keys.sort_unstable();
    keys.dedup();
    if let Some(at) = plur1bus_config::broken_beside(&original, &config, &keys) {
        return Err(BackupError::new(
            "config-not-restorable",
            format!("the copy of config.json for the archive is not valid any more at {at}, and that is no setting which has to be replaced. This is a fault of this version: please report it with the name of the setting"),
        ));
    }
    Ok((changed.then(|| plur1bus_config::serialize(&config)), keys))
}

/// Put back what the engine's own schema tells to be no secret. The harness schema does not know these settings and
/// takes every text there for one.
fn keep_engine_texts(
    original: &Value,
    config: &mut Value,
    keys: &mut Vec<String>,
) -> Result<(), BackupError> {
    let (Some(before), Some(after)) = (original.get("engine"), config.get_mut("engine")) else {
        return Ok(());
    };
    let texts = plur1bus_config::engine_texts(before);
    if let Some(text) = texts.iter().find(|text| text.place && !text.kept) {
        return Err(BackupError::new(
            "config-not-restorable",
            format!("{} says where the engine puts cards, and its value cannot be archived: it is no valid name or looks like a key. With another name in its place, a restore would lose sight of the cards. Set it right and repeat the backup", text.key),
        ));
    }
    for text in texts.iter().filter(|text| text.kept) {
        if let Some(value) = text.of(before) {
            text.put(after, value);
        }
    }
    keys.retain(|key| {
        let mut same = texts.iter().filter(|text| text.key == *key).peekable();
        same.peek().is_none() || same.any(|text| !text.kept)
    });
    Ok(())
}

#[cfg(test)]
fn redact(text: &[u8]) -> Result<Option<String>, BackupError> {
    let directory = tempfile::tempdir().unwrap();
    redacted(&Layout::new(directory.path().to_path_buf()), text).map(|(text, _)| text)
}

/// Lets the owner write the file again (a staged copy of a read-only source is read-only).
#[cfg(unix)]
fn owner_writable(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
}
#[cfg(not(unix))]
fn owner_writable(path: &Path) -> io::Result<()> {
    let mut permissions = fs::metadata(path)?.permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    fs::set_permissions(path, permissions)
}

/// Replaces the file's content, keeping the permission bits it had (`create_private` would reset them to 0600).
pub(super) fn rewrite(path: &Path, text: &str) -> io::Result<()> {
    use std::io::Write;
    let permissions = fs::metadata(path)?.permissions();
    owner_writable(path)?;
    let mut w = crate::audit::create_private(path, true)?;
    w.write_all(text.as_bytes())?;
    w.sync_all()?;
    drop(w);
    fs::set_permissions(path, permissions)
}

/// Redact the staged copy using its real home's installed module policies; return only affected key names.
/// Invalid JSON or unavailable/unsupported configured installed module metadata fails closed.
pub fn redact_staged_config(layout: &Layout, staged: &Path) -> Result<Vec<String>, BackupError> {
    let bytes = fs::read(staged)?;
    let (redacted, keys) = redacted(layout, &bytes)?;
    if let Some(text) = redacted {
        rewrite(staged, &text)?;
    }
    Ok(keys)
}

/// 32 random bytes as 64 lower-case hex characters: matches the webhook secret's pattern.
fn fresh_secret() -> io::Result<String> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|e| io::Error::other(e.to_string()))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// The staged configuration, if a [`PLACEHOLDER`] is in it and it is JSON.
fn staged_with_placeholder(path: &Path) -> io::Result<Option<Value>> {
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let marker = PLACEHOLDER.as_bytes();
    if !bytes.windows(marker.len()).any(|w| w == marker) {
        return Ok(None);
    }
    Ok(serde_json::from_slice(&bytes).ok())
}

/// `restore`: takes the placeholders out with which nothing would start. An earlier version put them where the ids of
/// chats were. Returns the names of the settings that are to be set again.
pub fn open_staged_config(staging: &Path) -> io::Result<Vec<String>> {
    let path = staging.join("config.json");
    let Some(mut config) = staged_with_placeholder(&path)? else {
        return Ok(Vec::new());
    };
    let dropped = plur1bus_config::drop_refused_placeholders(&mut config);
    if !dropped.is_empty() {
        rewrite(&path, &plur1bus_config::serialize(&config))?;
    }
    Ok(dropped)
}

/// `restore`: replaces a [`PLACEHOLDER`] in the staged `<staging>/config.json` by a fresh random value. Nothing happens when
/// there is no such file, no placeholder in it, or it is not JSON (the swap then puts it in place unchanged, as before).
pub fn refill_staged_config(staging: &Path) -> io::Result<bool> {
    let path = staging.join("config.json");
    let Some(mut config) = staged_with_placeholder(&path)? else {
        return Ok(false);
    };
    let mut changed = false;
    if let Some(value) = slot(&mut config, WEBHOOK_PATH) {
        if value.as_str() == Some(PLACEHOLDER) {
            *value = Value::String(fresh_secret()?);
            changed = true;
        }
    }
    if changed {
        rewrite(&path, &plur1bus_config::serialize(&config))?;
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const MARKER: &str = "redact-probe-unit-secret";

    fn pattern_ok(s: &str) -> bool {
        (1..=256).contains(&s.len())
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    }

    fn webhook_config(secret: &str) -> String {
        json!({
            "schemaVersion": 1,
            "channels": { "telegram": {
                "enabled": true, "tokenSecret": "telegram.bot", "mode": "webhook",
                "webhook": { "url": "https://example.test/hook", "secret": secret, "maxBodyBytes": 2048 }
            } },
            "privacy": { "localOnly": false }
        })
        .to_string()
    }

    fn secret_of(text: &str) -> String {
        let v: Value = serde_json::from_str(text).unwrap();
        v["channels"]["telegram"]["webhook"]["secret"]
            .as_str()
            .unwrap()
            .to_string()
    }

    #[test]
    fn the_placeholder_satisfies_the_webhook_secret_pattern() {
        assert!(pattern_ok(PLACEHOLDER), "{PLACEHOLDER}");
        assert!(pattern_ok(&fresh_secret().unwrap()));
    }

    #[test]
    fn a_webhook_secret_is_replaced_and_everything_else_in_the_config_stays() {
        let out = redact(webhook_config(MARKER).as_bytes())
            .unwrap()
            .expect("a value was redacted");
        assert!(!out.contains(MARKER), "{out}");
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(secret_of(&out), PLACEHOLDER);
        assert_eq!(v["schemaVersion"], 1);
        assert_eq!(v["channels"]["telegram"]["tokenSecret"], "telegram.bot");
        assert_eq!(v["channels"]["telegram"]["mode"], "webhook");
        assert_eq!(
            v["channels"]["telegram"]["webhook"]["url"],
            "https://example.test/hook"
        );
        assert_eq!(v["channels"]["telegram"]["webhook"]["maxBodyBytes"], 2048);
        assert_eq!(v["privacy"], json!({ "localOnly": false }));
        // The redacted configuration is still one the schema accepts: a restore does not break the webhook configuration.
        plur1bus_config::parse(&out).expect("the redacted config validates");
    }

    #[test]
    fn a_config_without_a_secret_value_is_left_alone() {
        for text in [
            "{\"schemaVersion\":1}\n".to_string(),
            "{\"restored\":true}".to_string(),
            json!({ "channels": { "telegram": { "tokenSecret": "telegram.bot", "mode": "polling" } } })
                .to_string(),
            // nothing there to hide: absent, null, empty and already redacted
            json!({ "channels": { "telegram": { "webhook": { "secret": null } } } }).to_string(),
            json!({ "channels": { "telegram": { "webhook": { "secret": "" } } } }).to_string(),
            webhook_config(PLACEHOLDER),
        ] {
            assert_eq!(redact(text.as_bytes()).unwrap(), None, "{text}");
        }
    }

    #[test]
    fn a_secret_that_is_not_a_string_is_replaced_too() {
        let text = json!({ "channels": { "telegram": { "webhook": { "secret": { "nested": MARKER } } } } })
            .to_string();
        let out = redact(text.as_bytes()).unwrap().unwrap();
        assert!(!out.contains(MARKER), "{out}");
        assert_eq!(secret_of(&out), PLACEHOLDER);
    }

    #[test]
    fn the_staged_copy_is_rewritten_in_place_and_keeps_its_mode() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.json");
        fs::write(&p, webhook_config(MARKER)).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&p, fs::Permissions::from_mode(0o640)).unwrap();
        }
        assert_eq!(
            redact_staged_config(&Layout::new(d.path().to_path_buf()), &p).unwrap(),
            ["channels.telegram.webhook.secret"]
        );
        let text = fs::read_to_string(&p).unwrap();
        assert!(!text.contains(MARKER) && text.ends_with('\n'), "{text}");
        assert_eq!(secret_of(&text), PLACEHOLDER);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&p).unwrap().permissions().mode() & 0o777,
                0o640
            );
        }
        // Run again: keep the restore guidance without rewriting the file.
        assert_eq!(
            redact_staged_config(&Layout::new(d.path().to_path_buf()), &p).unwrap(),
            ["channels.telegram.webhook.secret"]
        );
        assert_eq!(fs::read_to_string(&p).unwrap(), text);
    }

    #[test]
    fn a_staged_config_without_a_secret_is_not_rewritten() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.json");
        let original = b"{ \"schemaVersion\": 1,   \"restored\": true }";
        fs::write(&p, original).unwrap();
        assert!(
            redact_staged_config(&Layout::new(d.path().to_path_buf()), &p)
                .unwrap()
                .is_empty()
        );
        assert_eq!(fs::read(&p).unwrap(), original, "byte for byte");
    }

    #[test]
    fn a_config_that_is_not_json_fails_the_backup_closed() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.json");
        fs::write(&p, format!("not json, but it names {MARKER}")).unwrap();
        let e = redact_staged_config(&Layout::new(d.path().to_path_buf()), &p).unwrap_err();
        assert_eq!(e.reason, "config-unreadable");
        assert!(!e.detail.contains(MARKER), "{}", e.detail);
    }

    #[test]
    fn a_restore_replaces_the_placeholder_by_a_fresh_secret_each_time() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.json");
        let mut seen = std::collections::HashSet::new();
        for _ in 0..3 {
            fs::write(&p, webhook_config(PLACEHOLDER)).unwrap();
            assert!(refill_staged_config(d.path()).unwrap());
            let text = fs::read_to_string(&p).unwrap();
            let secret = secret_of(&text);
            assert_ne!(secret, PLACEHOLDER);
            assert!(pattern_ok(&secret), "{secret}");
            assert!(seen.insert(secret), "a secret was used twice");
            plur1bus_config::parse(&text).expect("the refilled config validates");
        }
    }

    /// The lists of who may write stay in the archive: no id of a chat is a secret, and nothing starts without them.
    #[test]
    fn the_ids_of_chats_and_people_stay() {
        let config = json!({"schemaVersion": 1,
            "channels": {"telegram": {"enabled": true, "tokenSecret": "telegram.bot",
                "allowlist": ["7001", 7002, "-1001234567890"], "userAllowlist": ["7001"]}},
            "engine": {"security": {"allowedChatIds": ["7001"], "allowedUserIds": ["7001"]}}
        });
        assert_eq!(redact(config.to_string().as_bytes()).unwrap(), None);
    }

    #[test]
    fn a_restore_takes_old_placeholders_out_with_which_nothing_starts() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.json");
        let mut old: Value = serde_json::from_str(&webhook_config(PLACEHOLDER)).unwrap();
        old["channels"]["telegram"]["allowlist"] = json!([PLACEHOLDER, 7002, PLACEHOLDER]);
        old["engine"] = json!({"timezone": PLACEHOLDER});
        assert!(plur1bus_config::parse(&old.to_string()).is_err());
        fs::write(&p, old.to_string()).unwrap();
        assert_eq!(
            open_staged_config(d.path()).unwrap(),
            [
                "channels.telegram.allowlist.0",
                "channels.telegram.allowlist.2"
            ]
        );
        let text = fs::read_to_string(&p).unwrap();
        let now = plur1bus_config::parse(&text).expect("it starts");
        assert_eq!(now["channels"]["telegram"]["allowlist"], json!([7002]));
        // The rest is not in the way, and the Rust engine names its own.
        assert_eq!(secret_of(&text), PLACEHOLDER);
        assert_eq!(now["engine"]["timezone"], PLACEHOLDER);
        assert!(open_staged_config(d.path()).unwrap().is_empty());
    }

    #[test]
    fn a_restore_leaves_every_other_config_alone() {
        let d = tempfile::tempdir().unwrap();
        // no file at all
        assert!(!refill_staged_config(d.path()).unwrap());
        let p = d.path().join("config.json");
        for original in [
            "{\"restored\":true}".to_string(),
            "{ \"schemaVersion\": 1 }".to_string(),
            // a real value is never touched, only the placeholder
            webhook_config(MARKER),
            // not JSON, with the placeholder in it: put in place as it is
            format!("not json {PLACEHOLDER}"),
            // the placeholder somewhere that is not a secret slot
            json!({ "note": PLACEHOLDER }).to_string(),
        ] {
            fs::write(&p, &original).unwrap();
            assert!(!refill_staged_config(d.path()).unwrap(), "{original}");
            assert!(open_staged_config(d.path()).unwrap().is_empty());
            assert_eq!(fs::read_to_string(&p).unwrap(), original);
        }
    }
}
