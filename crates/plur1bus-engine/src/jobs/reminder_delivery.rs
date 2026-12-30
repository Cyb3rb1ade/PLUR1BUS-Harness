//! Reminders the host delivers (D142-3): which are due, where they go and what became of each.
//!
//! A reminder goes to the direct chat it was asked for in, and it goes there once. It is marked as being
//! delivered before it leaves the engine. From then on only a refusal the host reports opens it again. No
//! word about it, because a connection broke or a process died, means that it may have arrived: it is not
//! sent a second time, but comes up in the next conversation, which says so.
use super::{
    authority::JobAuthority,
    lance_scope::LanceScope,
    reminder_dispatch::{filter, owned, MAX_ATTEMPTS, RETRY_MS},
};
use crate::{
    capture::{reminder_request::Why, reminder_store::time_zone},
    context::RequestContext,
    contract::{Cancel, EngineError, MemoryRow, Principal, StoreError},
    recall::{
        locale::{detect_language, LocaleMessage},
        tombstone_mask::TombstoneMask,
    },
    store::RowPatch,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Mutex, MutexGuard, PoisonError},
};

/// Later than this a reminder disturbs nobody any more. The next conversation mentions it.
pub(crate) const MAX_LATE_MS: i64 = 120 * 60_000;
/// How long the host may take for one delivery. After that no answer means that it is unclear.
const ANSWER_MS: i64 = 2 * 60_000;
/// A host that has not asked for so long delivers nothing now.
const SILENT_MS: i64 = 5 * 60_000;
/// From here on a message says when the reminder was due.
const LATE_MS: i64 = 5 * 60_000;
/// An open request is asked about for half a day, and nobody more often than this in that time.
const QUESTION_MS: i64 = 12 * 60 * 60_000;
const QUESTIONS: usize = 5;
const ALL_QUESTIONS: usize = 500;

/// Whether the host delivers reminders, by asking for them, and not a webhook or the next conversation.
pub(crate) fn host_delivers(config: &Value) -> bool {
    config["reminders"]["deliveryMode"] == "host_callback"
}

/// A direct chat in the words of its channel, so that a message can be sent there. The session key does
/// not do for that, it is in lower case.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Address {
    channel: String,
    account: String,
    chat: String,
}

impl Address {
    /// The chat of a request, if it is a direct one. A group is never an address.
    pub(crate) fn of(principal: &Principal, context: &RequestContext) -> Option<Self> {
        if context.chat_kind() != "private" || !matches!(context.chat_kind_wire(), "direct" | "dm")
        {
            return None;
        }
        let principal = serde_json::to_value(principal).ok()?;
        let named = |value: &Value| value.as_str().map(str::to_owned);
        let some = |name: String| Some(name).filter(|name| !name.is_empty());
        Some(Self {
            channel: named(&principal["channel"]).and_then(some)?,
            account: named(&principal["accountId"]).unwrap_or_default(),
            chat: named(&principal["chat"]["id"]).and_then(some)?,
        })
    }

    /// As it is kept in `sourceUrl`.
    pub(crate) fn source(&self) -> String {
        format!("chat:{}", json!([self.channel, self.account, self.chat]))
    }

    fn parse(source: &str) -> Option<Self> {
        let [channel, account, chat] = serde_json::from_str(source.strip_prefix("chat:")?).ok()?;
        Some(Self {
            channel,
            account,
            chat,
        })
    }

    /// How the addresses on a channel begin.
    fn on(channel: &str) -> String {
        let name = json!([channel]).to_string();
        format!("chat:{},", name.trim_end_matches(']'))
    }

    fn to_json(&self) -> Value {
        json!({"channel":self.channel,"accountId":self.account,"chatId":self.chat})
    }
}

/// What the running engine knows of the host that delivers: when and for which channels it asked last, and
/// what it is to ask people about. Nothing of it outlives the process.
#[derive(Default)]
pub struct ReminderDesk(Mutex<Desk>);

#[derive(Default)]
struct Desk {
    asked: HashMap<String, (i64, Vec<String>)>,
    questions: Vec<Question>,
}

/// A request for a reminder that was not clear enough to set one.
pub(crate) struct Question {
    pub agent: String,
    pub owner: String,
    pub since: i64,
    pub address: Address,
    pub text: String,
    pub why: Why,
    /// The likelier moment, where there is one to suggest.
    pub at: Option<i64>,
}

impl ReminderDesk {
    fn lock(&self) -> MutexGuard<'_, Desk> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The host asks for the reminders of `agent` on these channels.
    pub(crate) fn note_asked(&self, agent: &str, channels: &[String], now: i64) {
        let asked = (now, channels.to_vec());
        self.lock().asked.insert(agent.to_owned(), asked);
    }

    /// Whether the host has this reminder in hand or is about to: then no conversation takes it away.
    pub(crate) fn holds(&self, row: &MemoryRow, now: i64) -> bool {
        if row.reminder_status == "dispatching" {
            return now - whole(&row.last_dispatch_attempt_at) < ANSWER_MS;
        }
        let given_up = row.reminder_status == "failed" && whole(&row.next_dispatch_attempt_at) == 0;
        let late = now - whole(&row.remind_at) > MAX_LATE_MS;
        let Some(address) = Address::parse(&row.source_url).filter(|_| !given_up && !late) else {
            return false;
        };
        self.lock()
            .asked
            .get(&row.stored_by)
            .is_some_and(|(at, channels)| {
                now - at < SILENT_MS && channels.contains(&address.channel)
            })
    }

    /// Keep a request for the host to ask about, once.
    pub(crate) fn ask(&self, question: Question) {
        let mut desk = self.lock();
        let now = question.since;
        desk.questions
            .retain(|known| (0..QUESTION_MS).contains(&(now - known.since)));
        let of_person =
            |known: &&Question| known.agent == question.agent && known.owner == question.owner;
        let known = desk.questions.iter().filter(of_person);
        let again = known.clone().any(|known| known.text == question.text);
        if !again && known.count() < QUESTIONS && desk.questions.len() < ALL_QUESTIONS {
            desk.questions.push(question);
        }
    }

    /// The open questions for a person on these channels. Each is handed over once; its text goes with it, and
    /// what stays only counts.
    pub(crate) fn questions(
        &self,
        request: &RequestContext,
        channels: &[String],
        now: i64,
    ) -> Vec<Value> {
        let mut desk = self.lock();
        let open = desk.questions.iter_mut().filter(|question| {
            question.agent == request.agent_id.as_str()
                && question.owner == request.owner_user_id
                && now - question.since < QUESTION_MS
                && !question.text.is_empty()
                && channels.contains(&question.address.channel)
        });
        open.map(|question| {
            let mut asked = question.address.to_json();
            asked["reason"] = question.why.as_str().into();
            asked["text"] = std::mem::take(&mut question.text).into();
            if let Some(at) = question.at {
                asked["suggestedAt"] = at.into();
            }
            asked
        })
        .collect()
    }
}

/// What the host says about a delivery.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Outcome {
    /// The channel took the message.
    Delivered,
    /// The channel said no, or nothing was sent: it did not arrive.
    Refused,
    /// Neither: it may have arrived.
    Unknown,
}

/// The reminders of an engine with a store, for the host that delivers them.
pub(crate) struct ReminderDelivery {
    pub scope: LanceScope,
    pub base: PathBuf,
}

impl ReminderDelivery {
    /// Reserve what is due for this person on these channels. What comes back is in the hands of the host.
    pub fn claim(
        &self,
        authority: &JobAuthority,
        channels: &[String],
        cancel: &Cancel,
    ) -> Result<Vec<Value>, EngineError> {
        let scope = &self.scope;
        let (principal, agent) = authority.caller();
        let _operation = scope.operations.enter(principal, agent)?;
        let mut claimed = Vec::new();
        if scope.check(authority, cancel)?.is_some() {
            return Ok(claimed);
        }
        let request = authority.request();
        let Some(store) = scope.stores.existing_private(request)? else {
            return Ok(claimed);
        };
        let host = scope.operations.host();
        let now = host.now_ms();
        let zone = time_zone(&serde_json::to_value(host.config()).unwrap_or_default());
        let user = serde_json::to_value(&principal.user).map_err(|_| StoreError::Corrupt)?;
        let tombstones = TombstoneMask::new(&self.base);
        let on = channels.iter().map(|channel| Address::on(channel));
        let due = store.reminders_to_deliver(
            &filter(request),
            &on.collect::<Vec<_>>(),
            now - MAX_LATE_MS,
            now,
        )?;
        for row in due {
            let Some(address) = Address::parse(&row.source_url).filter(|_| owned(&row, request))
            else {
                continue;
            };
            let attempt = whole(&row.dispatch_count) + 1;
            let reservation = RowPatch {
                reminder_status: Some("dispatching".into()),
                dispatch_count: Some(attempt as f64),
                last_dispatch_attempt_at: Some(now as f64),
                next_dispatch_attempt_at: Some(0.),
                ..RowPatch::default()
            };
            let reserve = || -> Result<bool, EngineError> {
                let _mutation = scope.operations.mutation()?;
                if scope.check(authority, cancel)?.is_some()
                    || tombstones.refreshed().masks(&row)?
                {
                    return Ok(false);
                }
                let reserved =
                    store.dispatch_reminder(&filter(request), &row, &reservation, Some(now))?;
                Ok(reserved == 1)
            };
            match reserve() {
                Ok(true) => {}
                Ok(false) => continue,
                // What is reserved goes out, whatever becomes of the ones after it.
                Err(error) if claimed.is_empty() => return Err(error),
                Err(_) => {
                    crate::rpc::diagnostics::degraded("reminders", "claim-cut-short");
                    break;
                }
            }
            let due = whole(&row.remind_at);
            let mut delivery = address.to_json();
            for (name, value) in [
                ("id", json!(row.id)),
                ("attempt", attempt.into()),
                ("user", user.clone()),
                ("remindAt", due.into()),
                ("notAfter", (due + MAX_LATE_MS).min(now + ANSWER_MS).into()),
                ("text", json!(row.text)),
                ("message", message(&row.text, due, now, zone).into()),
            ] {
                delivery[name] = value;
            }
            claimed.push(delivery);
        }
        Ok(claimed)
    }

    /// Note what became of a delivery. An answer to another attempt, or about a reminder that was shown,
    /// moved or forgotten meanwhile, changes nothing: `stale`.
    pub fn settle(
        &self,
        authority: &JobAuthority,
        id: &str,
        attempt: i64,
        outcome: Outcome,
        cancel: &Cancel,
    ) -> Result<Value, EngineError> {
        let scope = &self.scope;
        let (principal, agent) = authority.caller();
        let _operation = scope.operations.enter(principal, agent)?;
        let state = |state: &str, next: i64| {
            let mut settled = json!({"state":state});
            if next > 0 {
                settled["nextAt"] = next.into();
            }
            Ok(settled)
        };
        let request = authority.request();
        let Some(store) = scope.stores.existing_private(request)? else {
            return state("stale", 0);
        };
        let _mutation = scope.operations.mutation()?;
        if scope.check(authority, cancel)?.is_some() {
            return Err(StoreError::Unavailable.into());
        }
        let row = store
            .get(id)?
            .filter(|row| row.memory_kind == "reminder" && owned(row, request))
            .filter(|row| whole(&row.dispatch_count) == attempt);
        let Some(row) = row else {
            return state("stale", 0);
        };
        let now = scope.operations.host().now_ms();
        let retry = now + RETRY_MS;
        let last = attempt as f64 >= MAX_ATTEMPTS || retry - whole(&row.remind_at) > MAX_LATE_MS;
        let next = if last { 0 } else { retry };
        let patch = match (row.reminder_status.as_str(), outcome) {
            ("dispatching", Outcome::Delivered) => RowPatch {
                reminder_status: Some("dispatched".into()),
                dispatched_at: Some(now as f64),
                ..RowPatch::default()
            },
            ("dispatching", Outcome::Refused) => RowPatch {
                reminder_status: Some("failed".into()),
                next_dispatch_attempt_at: Some(next as f64),
                ..RowPatch::default()
            },
            // It stays as it is: not sent again, and mentioned in the next conversation.
            ("dispatching", Outcome::Unknown) => return state("unconfirmed", 0),
            // The same answer a second time
            ("dispatched", Outcome::Delivered) => return state("dispatched", 0),
            ("failed", Outcome::Refused) => {
                return state("failed", whole(&row.next_dispatch_attempt_at))
            }
            _ => return state("stale", 0),
        };
        if store.dispatch_reminder(&filter(request), &row, &patch, None)? != 1 {
            return state("stale", 0);
        }
        match outcome {
            Outcome::Refused => state("failed", next),
            _ => state("dispatched", 0),
        }
    }
}

fn whole(number: &serde_json::Number) -> i64 {
    number.as_f64().unwrap_or(0.) as i64
}

/// What the person reads in the chat, in the language they asked in.
fn message(text: &str, due: i64, now: i64, zone: chrono_tz::Tz) -> String {
    let asked = LocaleMessage {
        role: Some("user"),
        content: Some(text),
    };
    let clock = chrono::DateTime::from_timestamp_millis(due)
        .filter(|_| now - due >= LATE_MS)
        .map(|at| at.with_timezone(&zone).format("%H:%M").to_string());
    match (detect_language(&[asked]), clock) {
        ("de", None) => format!("⏰ Du wolltest erinnert werden: „{text}“"),
        ("de", Some(at)) => format!("⏰ Du wolltest um {at} Uhr erinnert werden: „{text}“"),
        (_, None) => format!("⏰ You asked to be reminded: “{text}”"),
        (_, Some(at)) => format!("⏰ You asked to be reminded at {at}: “{text}”"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_survives_the_way_through_the_table() {
        for chat in ["12345", "!Room:Example.org", "a,b]\"c\\", "Ü/%2F'"] {
            let address = Address {
                channel: "matrix".into(),
                account: "Main".into(),
                chat: chat.into(),
            };
            let source = address.source();
            assert!(source.starts_with(&Address::on("matrix")), "{source}");
            assert!(!source.starts_with(&Address::on("mat")), "{source}");
            assert_eq!(Address::parse(&source), Some(address));
        }
        for other in ["", "https://example.org", "chat:", "chat:[\"telegram\"]"] {
            assert_eq!(Address::parse(other), None, "{other}");
        }
    }

    #[test]
    fn a_message_is_in_the_language_of_the_request_and_names_the_time_once_it_is_late() {
        let zone = chrono_tz::Europe::Zurich;
        // 2026-12-30 16:00 in Zurich
        let due = 1_798_642_800_000;
        let german = "Erinner mich in zwei Stunden an den Müll.";
        assert_eq!(
            message(german, due, due + 20_000, zone),
            format!("⏰ Du wolltest erinnert werden: „{german}“")
        );
        assert_eq!(
            message(german, due, due + LATE_MS, zone),
            format!("⏰ Du wolltest um 16:00 Uhr erinnert werden: „{german}“")
        );
        let english = "Remind me in two hours to call mom";
        assert_eq!(
            message(english, due, due, zone),
            format!("⏰ You asked to be reminded: “{english}”")
        );
        assert_eq!(
            message(english, due, due + LATE_MS, zone),
            format!("⏰ You asked to be reminded at 16:00: “{english}”")
        );
    }
}
