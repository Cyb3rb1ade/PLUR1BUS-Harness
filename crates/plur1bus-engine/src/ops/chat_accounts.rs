//! `plur1bus memory chat-account`: say which bot of the Harness an account name of a plugin stands for
//! (`control/chat-accounts.json`, RS2-12c). It runs without a Core; the CLI holds the locks of the home while
//! something is written. No card is changed, and without `apply` nothing is.
//!
//! The readable text and the document hold names, bot ids and numbers; no person, no chat and no text.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::{
    contract::StoreError,
    recall::origin::{
        accounts::{is_bot, is_name, ChatAccounts, CHANNEL},
        forecast::Accounts,
    },
    workspace_key::{store_base, Failure},
};

/// Schema id of the `--json` document.
pub const SCHEMA: &str = "memory.chat-account/1";

/// What to do.
#[derive(Debug)]
pub enum Action {
    /// Say which names the store has and what they stand for.
    Show,
    /// Let a name stand for a bot.
    Set {
        /// The name, as `show` gives it.
        name: String,
        /// The id of the bot.
        bot: String,
    },
    /// Take one name back, or the file as a whole.
    Clear {
        /// The one name.
        name: Option<String>,
    },
}

/// One call of the command.
#[derive(Debug)]
pub struct Request {
    /// The Harness home.
    pub home: PathBuf,
    /// What to do.
    pub action: Action,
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
        "chat-accounts-unusable",
        "control/chat-accounts.json in the store cannot be used, so no name stands for a bot; take it away with `plur1bus memory chat-account clear --apply`, then set the names again",
    )
}

fn not_written(_: StoreError) -> Failure {
    failure(
        "E_STORAGE",
        "chat-accounts-not-written",
        "the change could not be written; check space and rights, then run the same command again",
    )
}

/// Run the command.
///
/// # Errors
///
/// A store or a file that cannot be read or written, a name the store does not have, and something that
/// is not the id of a bot. What was given is not repeated: it could be a token.
pub fn run(request: &Request) -> Result<Outcome, Failure> {
    run_in(&store_base(&request.home)?, request)
}

/// The same for a store base that is known.
pub(crate) fn run_in(base: &Path, request: &Request) -> Result<Outcome, Failure> {
    let found = || match base.canonicalize() {
        Ok(base) => Accounts::read(&base, request.now_ms).map_err(unreadable),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Accounts::default()),
        Err(error) => Err(unreadable(error.into())),
    };
    match &request.action {
        Action::Show => Ok(show(&found()?, ChatAccounts::read(base))),
        Action::Set { name, bot } => {
            let (name, bot) = (name.trim().to_lowercase(), bot.trim());
            if !is_name(&name) {
                return Err(failure(
                    "E_INVALID_PARAMS",
                    "chat-account-invalid-name",
                    "that is no account name; `plur1bus memory chat-account show` lists those the store has",
                ));
            }
            if !is_bot(bot) {
                return Err(failure(
                    "E_INVALID_PARAMS",
                    "chat-account-invalid-bot",
                    "the id of a Telegram bot is a number: the part of its token before the colon. Never give the token itself",
                ));
            }
            set(request, base, &found()?, &name, bot)
        }
        Action::Clear { name: Some(name) } => {
            clear(request, base, &found()?, &name.trim().to_lowercase())
        }
        Action::Clear { name: None } => clear_all(request, base),
    }
}

fn show(found: &Accounts, file: Result<Option<ChatAccounts>, StoreError>) -> Outcome {
    let state = match &file {
        Ok(None) => "none",
        Ok(Some(_)) => "ok",
        Err(_) => "unusable",
    };
    let known = file.ok().flatten().unwrap_or_default();
    // One bot in the store is a hint and no more: the plugin may have had another.
    let only = (found.bots.len() == 1)
        .then(|| found.bots.first())
        .flatten();
    let mut names = found.names.keys().map(String::as_str).collect::<Vec<_>>();
    names.extend(
        known
            .names()
            .filter(|name| !found.names.contains_key(*name)),
    );
    let mut lines = Vec::new();
    let mut rows = Vec::new();
    for name in names {
        let (cards, chats) = found
            .names
            .get(name)
            .map_or((0, 0), |(cards, chats)| (*cards, chats.len()));
        let bot = known.bot(name);
        let suggested = only.filter(|_| bot.is_none());
        lines.push(format!(
            "{name}: {}, {}",
            amount(cards, chats),
            match (bot, suggested) {
                (Some(bot), _) => format!("stands for bot {bot}"),
                (None, Some(bot)) => format!(
                    "not assigned; the store has direct chats of one bot, {bot}: assign it only if you know that it is the one"
                ),
                (None, None) => "not assigned".to_owned(),
            }
        ));
        rows.push(
            json!({"channel":CHANNEL,"name":name,"cards":cards,"chats":chats,
            "botId":bot,"suggestedBotId":suggested}),
        );
    }
    if rows.is_empty() {
        lines.push("the store has no direct chat under an account name".into());
    }
    if state == "unusable" {
        lines.push("control/chat-accounts.json cannot be used, so no name stands for a bot".into());
    }
    Outcome {
        value: json!({"action":"show","file":state,"accounts":rows}),
        human: lines.join("\n"),
    }
}

fn amount(cards: usize, chats: usize) -> String {
    let some = |count: usize, one: &str| match count {
        1 => format!("1 {one}"),
        count => format!("{count} {one}s"),
    };
    format!("{} in {}", some(cards, "card"), some(chats, "direct chat"))
}

fn set(
    request: &Request,
    base: &Path,
    found: &Accounts,
    name: &str,
    bot: &str,
) -> Result<Outcome, Failure> {
    let mut accounts = ChatAccounts::read(base)
        .map_err(unusable)?
        .unwrap_or_default();
    let Some((cards, chats)) = found.names.get(name) else {
        return Err(failure(
            "E_NOT_FOUND",
            "chat-account-not-found",
            "no direct chat in the store is under that account name; `plur1bus memory chat-account show` lists the names",
        ));
    };
    let before = accounts.bot(name).map(str::to_owned);
    let changes = before.as_deref() != Some(bot);
    let applied = changes && request.apply;
    if applied {
        accounts.set(name, bot, u64::try_from(request.now_ms).unwrap_or(0));
        accounts.write(base).map_err(not_written)?;
    }
    let from = before
        .as_deref()
        .map_or_else(|| "no bot".to_owned(), |before| format!("bot {before}"));
    let what = amount(*cards, chats.len());
    let human = if changes {
        format!(
            "{name}: from {from} to bot {bot}\n{what} can come up in the direct chats of that bot, each with its own person only{}",
            ending(applied)
        )
    } else {
        format!("{name} stands for bot {bot} already ({what})")
    };
    Ok(outcome(
        "set",
        &json!({"name":name,"from":before,"to":bot,"cards":cards,"chats":chats.len()}),
        changes,
        applied,
        human,
    ))
}

fn clear(request: &Request, base: &Path, found: &Accounts, name: &str) -> Result<Outcome, Failure> {
    let mut accounts = ChatAccounts::read(base)
        .map_err(unusable)?
        .unwrap_or_default();
    let before = accounts.bot(name).map(str::to_owned);
    let changes = before.is_some();
    let applied = changes && request.apply;
    if applied {
        accounts.clear(name);
        accounts.write(base).map_err(not_written)?;
    }
    let (cards, chats) = found
        .names
        .get(name)
        .map_or((0, 0), |(cards, chats)| (*cards, chats.len()));
    let human = before.as_deref().map_or_else(
        || "that name stands for no bot".to_owned(),
        |before| {
            format!(
                "{name}: from bot {before} to no bot\n{} no longer come up{}",
                amount(cards, chats),
                ending(applied)
            )
        },
    );
    let name = before.is_some().then_some(name);
    Ok(outcome(
        "clear",
        &json!({"name":name,"from":before,"to":null,"cards":cards,"chats":chats}),
        changes,
        applied,
        human,
    ))
}

/// The way back from every state, also from a file that cannot be read.
fn clear_all(request: &Request, base: &Path) -> Result<Outcome, Failure> {
    let file = ChatAccounts::read(base);
    let changes = !matches!(file, Ok(None));
    let names = file.ok().flatten().map(|known| known.names().count());
    let applied = changes && request.apply;
    if applied {
        ChatAccounts::default().write(base).map_err(not_written)?;
    }
    let human = match names {
        _ if !changes => "no name stands for a bot".to_owned(),
        Some(names) => format!(
            "{names} assigned, all taken back; no card is changed{}",
            ending(applied)
        ),
        None => format!(
            "control/chat-accounts.json cannot be used and is taken away{}",
            ending(applied)
        ),
    };
    Ok(outcome(
        "clear",
        &json!({"name":null,"names":names}),
        changes,
        applied,
        human,
    ))
}

fn ending(applied: bool) -> &'static str {
    if applied {
        "\ndone"
    } else {
        "\nnothing was written; run it again with --apply, with the core stopped"
    }
}

fn outcome(action: &str, more: &Value, changes: bool, applied: bool, human: String) -> Outcome {
    let mut value = json!({"action":action,"changes":changes,"applied":applied});
    if let (Some(value), Some(more)) = (value.as_object_mut(), more.as_object()) {
        value.extend(more.clone());
    }
    Outcome { value, human }
}
