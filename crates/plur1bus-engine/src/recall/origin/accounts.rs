//! Which bot of the Harness an account name of a plugin stands for (RS2-12c).
//!
//! The host of a plugin writes a direct chat with the name somebody gave the account of its bot,
//! `telegram:<name>:direct:<user>`; the Harness writes the id of the bot there. Nothing in a store says
//! which name is which bot, so a person says it, with `plur1bus memory chat-account`, and the answer stands
//! in `<store base>/control/chat-accounts.json`:
//!
//! ```json
//! {"schemaVersion":1,"accounts":[{"channel":"telegram","name":"default","botId":"123456","recordedAt":1796083200000}]}
//! ```
//!
//! No card is changed. The request of a direct chat gets the names of its bot beside its own key, and only
//! where recall reads a plugin's table (`imported`). Who the chat is with is still told by the id of the
//! person alone, which Telegram gives once for all bots (<https://core.telegram.org/api/bots/ids>): a wrong
//! name can join two bots of one person, never two persons.
//!
//! Nothing is guessed. Without the file, or with one that cannot be used, no name stands for anything, and
//! the cards stay back. One name has one bot; one bot may have had several names.

use super::channels;
use crate::{
    contract::StoreError,
    store::{control_file, state_file::StateFile},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

/// The one channel. Elsewhere a direct chat of the two sides differs in more than its account.
pub(crate) const CHANNEL: &str = "telegram";
const NAME: &str = "chat-accounts.json";
const MAX_BYTES: u64 = 256 * 1024;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Document {
    schema_version: u32,
    accounts: Vec<Entry>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Entry {
    channel: String,
    name: String,
    bot_id: String,
    recorded_at: u64,
}

/// The bot and the time of each name.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ChatAccounts(BTreeMap<String, (String, u64)>);

impl ChatAccounts {
    /// `None` without a file. One that is damaged, of another version, names an account twice or could
    /// have been written by somebody else is an error as a whole.
    pub(crate) fn read(base: &Path) -> Result<Option<Self>, StoreError> {
        let Some(content) = control_file::read(base, NAME, MAX_BYTES)? else {
            return Ok(None);
        };
        let document: Document = serde_json::from_str(&content).map_err(|_| StoreError::Corrupt)?;
        if document.schema_version != 1 {
            return Err(StoreError::Corrupt);
        }
        let mut accounts = Self::default();
        for entry in document.accounts {
            let usable = entry.channel == CHANNEL && is_name(&entry.name) && is_bot(&entry.bot_id);
            let said = (entry.bot_id, entry.recorded_at);
            if !usable || accounts.0.insert(entry.name, said).is_some() {
                return Err(StoreError::Corrupt);
            }
        }
        Ok(Some(accounts))
    }

    /// Replace the file as a whole. Without a name it goes, whatever it held.
    pub(crate) fn write(&self, base: &Path) -> Result<(), StoreError> {
        let path = base.join("control").join(NAME);
        if self.0.is_empty() {
            return match std::fs::remove_file(path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
                _ => Ok(()),
            };
        }
        let entry = |(name, (bot_id, recorded_at)): (&String, &(String, u64))| Entry {
            channel: CHANNEL.to_owned(),
            name: name.clone(),
            bot_id: bot_id.clone(),
            recorded_at: *recorded_at,
        };
        let document = Document {
            schema_version: 1,
            accounts: self.0.iter().map(entry).collect(),
        };
        StateFile::store(&path, &document)
    }

    /// The bot `name` stands for.
    pub(crate) fn bot(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(|(bot, _)| bot.as_str())
    }

    pub(crate) fn names(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }

    /// The names that stand for `bot`.
    pub(super) fn names_of(&self, bot: &str) -> BTreeSet<String> {
        let names = self.0.iter().filter(|(_, (id, _))| id == bot);
        names.map(|(name, _)| name.clone()).collect()
    }

    /// Say that `name` stands for `bot`, instead of what it stood for.
    pub(crate) fn set(&mut self, name: &str, bot: &str, now_ms: u64) {
        self.0.insert(name.to_owned(), (bot.to_owned(), now_ms));
    }

    pub(crate) fn clear(&mut self, name: &str) {
        self.0.remove(name);
    }
}

/// A name as the host writes it into a key. One that looks like the id of a bot is that id.
pub(crate) fn is_name(text: &str) -> bool {
    let letter = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    text.len() <= 64
        && text.bytes().next().is_some_and(letter)
        && text
            .bytes()
            .all(|byte| letter(byte) || b"-_".contains(&byte))
        && channels::is_account_name(CHANNEL, text)
}

/// The id of a bot, as in front of the colon of its token.
pub(crate) fn is_bot(text: &str) -> bool {
    !text.is_empty() && !text.starts_with('0') && !channels::is_account_name(CHANNEL, text)
}
