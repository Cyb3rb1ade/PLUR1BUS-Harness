//! C5 owner-bound delivery. The Lance pending transition reserves a single POST.
use super::{
    lance_scope::LanceScope,
    registry::{JobBody, JobContext, JobReport},
};
use crate::{
    context::{resolve_canonical, RequestContext},
    contract::{Cancel, EngineError, JobName, JobOutcome, MemoryRow, MemoryScope, StoreError},
    ops::{context::OperationContext, write::MutationStores},
    recall::{
        acl,
        origin::{relation, CardOrigin, Relation, RequestChat, RowOrigin},
        tombstone_mask::TombstoneMask,
    },
    store::{OpenMode, RowFilter, RowPatch, Store},
    transport::{DeliveryFailure, GuardedClient, HttpRequest},
};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

const RETRY_MS: i64 = 300_000;
const MAX_ATTEMPTS: f64 = 5.;
/// Longer in the tests: what they do before the webhook answers takes more than ten seconds on a
/// slow machine.
const WEBHOOK_TIMEOUT: Duration = Duration::from_secs(if cfg!(test) { 120 } else { 10 });

pub(crate) struct ReminderDispatch {
    pub scope: Arc<LanceScope>,
    pub base: PathBuf,
}

fn filter(request: &RequestContext) -> RowFilter {
    RowFilter {
        agent_id: Some(request.agent_id.to_string()),
        scope: Some(MemoryScope::AgentPrivate),
        status: Some("active".into()),
        workspace_id: Some(request.workspace_key.clone()),
        owner_user_id: Some(request.owner_user_id.clone()),
        memory_kind: Some("reminder".into()),
        ..RowFilter::default()
    }
}

/// The reminders a plugin or the Node engine made for the person who asks. They name the agent in
/// `storedBy` alone and the bare directory, so [`owned`] has to look at those.
fn made_before(request: &RequestContext) -> RowFilter {
    let person = std::iter::once(&request.owner_user_id);
    RowFilter {
        status: Some("active".into()),
        persons: Some(person.chain(request.former_persons()).cloned().collect()),
        memory_kind: Some("reminder".into()),
        ..RowFilter::default()
    }
}

/// Whether `row` is a reminder of the person who asks. One from before reminders named their person was
/// looked up by its direct chat. A bare directory has to be the workspace.
fn owned(row: &MemoryRow, request: &RequestContext) -> bool {
    let whose = row.owner_user_id.is_empty() || request.is_person(&row.owner_user_id);
    let here = || {
        row.workspace_key == request.workspace_key
            || resolve_canonical(None, None, Some(&row.workspace_key), request.aliases())
                .is_ok_and(|workspace| workspace == request.workspace_key)
    };
    whose
        && row.stored_by == request.agent_id.as_str()
        && here()
        && acl::allowed(row, request).is_ok()
}

/// The open reminders that name neither a person nor the direct chat they were made in. Whose they are
/// cannot be told, so they are shown to nobody.
fn stranded(store: &Store) -> Result<BTreeSet<String>, StoreError> {
    let unnamed = store.unnamed_reminders()?;
    let stranded = unnamed
        .iter()
        .filter(|row| !RowOrigin::from_json_row(row).certainly_direct())
        .filter_map(|row| row["id"].as_str().map(str::to_owned));
    Ok(stranded.collect())
}

/// The open reminders without a person that were made in this chat.
fn made_in(store: &Store, chat: &RequestChat) -> Result<BTreeSet<String>, StoreError> {
    let unnamed = store.unnamed_reminders()?;
    let here =
        |row: &&Value| relation(&RowOrigin::from_json_row(row), chat, None) == Relation::SameChat;
    let ids = unnamed.iter().filter(here);
    Ok(ids
        .filter_map(|row| row["id"].as_str().map(str::to_owned))
        .collect())
}

/// How many such reminders the agents' tables below `root` hold. A table that was embedded anew has a
/// copy of each, which counts once.
pub fn stranded_reminders(root: &Path) -> Result<usize, StoreError> {
    let root = root.canonicalize().map_err(|_| StoreError::Unavailable)?;
    let mut found = BTreeSet::new();
    for table in crate::verify::inventory::agent_tables(&root) {
        found.extend(stranded(&Store::open(&table, OpenMode::ReadOnly, None)?)?);
    }
    Ok(found.len())
}

/// The reminders of one recall, and the table they lie in.
#[derive(Default)]
pub(crate) struct Reminders {
    pub due: Vec<Value>,
    pub pending: Vec<Value>,
    found: Option<(Arc<Store>, Vec<MemoryRow>)>,
}
impl Reminders {
    /// Note that the ones with these ids were shown, so that each comes up once. If that fails, or
    /// something else is being changed now, it comes up again: better twice than never.
    pub fn note_shown(&self, ids: &[String], operations: &OperationContext, now: i64) {
        let Some((store, rows)) = &self.found else {
            return;
        };
        let shown = rows.iter().filter(|row| ids.contains(&row.id));
        let shown = shown.collect::<Vec<_>>();
        if shown.is_empty() {
            return;
        }
        let noted = operations
            .try_mutation()
            .and_then(|_mutation| store.present_reminders(&shown, now).ok());
        if noted != Some(shown.len()) {
            crate::rpc::diagnostics::degraded("reminders", "not-noted-as-shown");
        }
    }
}

/// What is due for the person who asks, in a direct chat only. The legacy workspace queue lacks an owner
/// field and is ineligible for native recall.
///
/// The chat a reminder was made in is not asked, also where the origin check is applied: it is made for
/// its person, who is the only one to see it here. One made in a group comes up here too, never there.
pub(crate) fn recall_rows(
    stores: &dyn MutationStores,
    request: &RequestContext,
    tombstones: &TombstoneMask,
    now: i64,
    cancel: &Cancel,
) -> Result<Reminders, EngineError> {
    cancel.check()?;
    let mut reminders = Reminders::default();
    // Only a proved request names a person.
    if request.owner_user_id.is_empty()
        || request.workspace_key.is_empty()
        || request.chat_kind() != "private"
    {
        return Ok(reminders);
    }
    let Some(store) = stores.existing_private(request)? else {
        return Ok(reminders);
    };
    let chat = CardOrigin::of(request);
    let mut rows =
        store.reminders_for_recall(&filter(request), chat.whole_chat().as_deref(), now)?;
    for row in store.reminders_for_recall(&made_before(request), None, now)? {
        if rows.iter().all(|known| known.id != row.id) {
            rows.push(row);
        }
    }
    let unnamed = rows.iter().any(|row| row.owner_user_id.is_empty());
    let said_here = if unnamed {
        made_in(&store, &RequestChat::from_request(request))?
    } else {
        BTreeSet::new()
    };
    let mut found = vec![];
    for row in rows {
        cancel.check()?;
        let here = !row.owner_user_id.is_empty() || said_here.contains(&row.id);
        if here && owned(&row, request) && !tombstones.masks(&row)? {
            let value = json!({"id":row.id,"text":row.text,"remindAt":row.remind_at});
            if row.reminder_status == "pending" {
                reminders.pending.push(value);
            } else {
                reminders.due.push(value);
            }
            found.push(row);
        }
    }
    reminders.found = Some((store, found));
    Ok(reminders)
}

impl JobBody for ReminderDispatch {
    fn name(&self) -> JobName {
        JobName::ReminderDispatch
    }

    fn run(&self, context: &JobContext, cancel: &Cancel) -> Result<JobReport, EngineError> {
        let cancel = &cancel.limited_to(Instant::now() + Duration::from_secs(120));
        let scope = &self.scope;
        let authority = context.authority()?;
        let (principal, agent) = authority.caller();
        let _operation = scope.operations.enter(principal, agent)?;
        let host = scope.operations.host();
        let config = serde_json::to_value(host.config()).map_err(|_| StoreError::Corrupt)?;
        let settings = &config["reminders"];
        let endpoint = match settings["deliveryMode"].as_str().unwrap_or("pending_only") {
            "pending_only" => None,
            "webhook" => {
                let Some(url) = settings["webhookUrl"]
                    .as_str()
                    .map(str::trim)
                    .filter(|url| !url.is_empty())
                else {
                    return Ok(skipped("no_reminder_webhook"));
                };
                let (_, target) = crate::transport::target::parse_url(url)
                    .map_err(|_| StoreError::InvalidInput)?;
                if target.scheme == crate::contract::Scheme::Http
                    && !crate::transport::target::loopback_host(&target.host)
                {
                    return Ok(skipped("reminder_webhook_scheme"));
                }
                Some(url)
            }
            _ => return Ok(skipped("no_reminder_delivery_route")),
        };
        if let Some(skip) = scope.check(authority, cancel)? {
            return Ok(skip);
        }
        // R-Ü9-8: a webhook delivers the card text; pending-only mode moves
        // state only and stays free.
        if endpoint.is_some() {
            if let Some(skip) = scope.origin_skip(authority)? {
                return Ok(skip);
            }
        }
        let request = authority.request();
        let Some(store) = scope.stores.existing_private(request)? else {
            return Ok(JobReport::completed());
        };
        context.note_count("withoutPerson", stranded(&store)?.len())?;
        let filters = [filter(request), made_before(request)];
        let now = context.now_ms;
        let tombstones = TombstoneMask::new(&self.base);
        let mut reserved = 0;
        let mut delivered = 0;
        let mut failed = 0;
        let mut unsettled = 0;
        let mut unconfirmed = 0;
        let mut due = Vec::<(&RowFilter, MemoryRow)>::new();
        for filter in &filters {
            for row in store.reminders_for_dispatch(filter, now)? {
                if due.iter().all(|(_, known)| known.id != row.id) {
                    due.push((filter, row));
                }
            }
        }
        for (filter, row) in due {
            if !owned(&row, request) {
                continue;
            }
            let attempt = row.dispatch_count.as_f64().unwrap_or(0.) + 1.;
            let reservation = RowPatch {
                reminder_status: Some("pending".into()),
                dispatch_count: Some(attempt),
                dispatched_at: Some(now as f64),
                last_dispatch_attempt_at: Some(now as f64),
                next_dispatch_attempt_at: Some(0.),
                ..RowPatch::default()
            };
            {
                let _mutation = scope.operations.mutation()?;
                if let Some(skip) = scope.check(authority, cancel)? {
                    return Ok(skip);
                }
                let live = serde_json::to_value(host.config()).map_err(|_| StoreError::Corrupt)?;
                if &live["reminders"] != settings {
                    return Err(StoreError::Unavailable.into());
                }
                if tombstones.refreshed().masks(&row)? {
                    continue;
                }
                if store.dispatch_reminder(filter, &row, &reservation, Some(now))? != 1 {
                    continue;
                }
            }
            reserved += 1;
            let Some(endpoint) = endpoint else {
                continue;
            };
            let ok = match deliver(scope, request, &row, endpoint, now, cancel) {
                Ok(status) => (200..300).contains(&status),
                // A connection may have received the POST before the client
                // lost its response. Preserve pending and the local recall path.
                Err(DeliveryFailure::BeforeSend) => false,
                Err(DeliveryFailure::MayHaveSent) => {
                    unconfirmed += usize::from(!shown(&store, &row.id));
                    continue;
                }
            };
            delivered += usize::from(ok);
            failed += usize::from(!ok);
            let mut expected = row;
            expected.reminder_status = "pending".into();
            expected.dispatch_count =
                serde_json::Number::from_f64(attempt).ok_or(StoreError::Corrupt)?;
            let final_status = RowPatch {
                reminder_status: Some(if ok { "dispatched" } else { "failed" }.into()),
                next_dispatch_attempt_at: Some(if ok || attempt >= MAX_ATTEMPTS {
                    0.
                } else {
                    now.saturating_add(RETRY_MS) as f64
                }),
                ..RowPatch::default()
            };
            let mut saved = false;
            for _ in 0..2 {
                let _mutation = scope.operations.mutation()?;
                if let Some(skip) = scope.check(authority, cancel)? {
                    return Ok(skip);
                }
                match store.dispatch_reminder(filter, &expected, &final_status, None) {
                    Ok(count) => {
                        saved = count == 1;
                        break;
                    }
                    Err(_) => crate::rpc::diagnostics::degraded("reminders", "status-write-failed"),
                }
            }
            unsettled += usize::from(!saved && !shown(&store, &expected.id));
        }
        for (name, count) in [
            ("dispatched", reserved),
            ("delivered", delivered),
            ("failed", failed),
            ("unsettled", unsettled),
            ("unconfirmed", unconfirmed),
        ] {
            context.note_count(name, count)?;
        }
        let reason = match (unsettled, unconfirmed) {
            (0, 0) => return Ok(JobReport::completed()),
            // The webhook may have delivered it; nothing is wrong with the store.
            (0, _) => "reminder_delivery_unconfirmed",
            _ => "reminder_status_write_failed",
        };
        Ok(JobReport {
            outcome: JobOutcome::Incomplete,
            reason: Some(reason.into()),
        })
    }
}

/// Whether a recall has shown the reminder meanwhile: that is noted, and nothing is left to do.
fn shown(store: &Store, id: &str) -> bool {
    matches!(store.get(id), Ok(Some(row)) if row.reminder_status == "presented")
}

fn skipped(reason: &str) -> JobReport {
    JobReport {
        outcome: JobOutcome::Skipped,
        reason: Some(reason.into()),
    }
}

fn deliver(
    scope: &LanceScope,
    request: &RequestContext,
    row: &MemoryRow,
    endpoint: &str,
    now: i64,
    cancel: &Cancel,
) -> Result<u16, DeliveryFailure> {
    let timestamp = chrono::DateTime::from_timestamp_millis(now)
        .ok_or(DeliveryFailure::BeforeSend)?
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let body = json!({
        "agentId": request.agent_id, "workspaceKey": request.workspace_key,
        "reminder":{"id":row.id,"text":row.text,"remindAt":row.remind_at},
        "timestamp":timestamp,
    });
    let request = HttpRequest {
        method: "POST".into(),
        url: endpoint.into(),
        headers: vec![
            ("Content-Type".into(), "application/json".into()),
            ("Idempotency-Key".into(), row.id.clone()),
        ],
        body: serde_json::to_vec(&body).map_err(|_| DeliveryFailure::BeforeSend)?,
        max_response_bytes: 0,
        max_error_response_bytes: 0,
        auth_rejection_counter: None,
    };
    GuardedClient::for_host(scope.operations.host_handle()).delivery_status(
        request,
        Instant::now() + WEBHOOK_TIMEOUT,
        cancel,
    )
}
