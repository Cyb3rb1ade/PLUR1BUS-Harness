//! Capture projections narrowed by authenticated ownership before durable planning.
use super::{
    derived,
    derived_fields::{object, set, text},
    journal_io::{self, FILES},
    journal_memo::{self, Owned},
    merged_order::field,
    sources,
    turn_batch::{self, BatchOptions, Holder, PersonIds},
    turns::{self, TurnBuilder},
};
use crate::{
    context::RequestContext,
    contract::{Cancel, EngineError, StoreError, TurnRecord},
    recall::origin::CardOrigin,
    store::directory::TrustedDirectory,
    text::{js::JsString, json::TolerantJsonValue as Json},
};
use std::collections::{HashMap, HashSet};

pub(super) fn stamp(row: &mut Json, ctx: &RequestContext) -> Result<(), StoreError> {
    let authority = [
        ("agentId", ctx.agent_id.as_str()),
        ("ownerUserId", &ctx.owner_user_id),
        ("workspaceIdentity", &ctx.workspace_key),
        ("scope", "agent_private"),
    ];
    for (key, value) in authority {
        set(row, key, text(value))?;
    }
    set(row, "workspaceKey", text(&ctx.workspace_key))?;
    for name in ["visibility", "origin"] {
        let mut nested = field(row, name).cloned().unwrap_or_else(|| object(vec![]));
        for (key, value) in authority {
            set(&mut nested, key, text(value))?;
        }
        set(row, name, nested)?;
    }
    Ok(())
}
/// What a candidate is known by to say nothing new. The normalized statement ends at a limit, and two long
/// ones can differ behind it: there the whole statement tells, and a row without one is never known (Ü96).
fn statement(row: &Json) -> Option<JsString> {
    let of = |name: &str| match field(row, name) {
        Some(Json::String(value)) => Some(value.clone()),
        _ => None,
    };
    let short = of("normalizedStatement")?;
    match short.utf16_len() < turns::STATEMENT_UNITS {
        true => Some(short),
        false => of("statement").filter(|whole| !whole.is_empty()),
    }
}
/// What one journal holds already: the retained history followed by the live source, each with
/// the `(id, owned)` facts of its rows in order (RY-B4: neither is copied or re-derived).
pub(super) struct Known<'a> {
    ids: HashMap<JsString, (Holder, &'a Json)>,
    statements: HashSet<JsString>,
}
impl<'a> Known<'a> {
    /// R-CAP-7: the history is written only when a cap or retention removes rows, so every
    /// owned live row counts as evidence for content dedupe, including rows another writer
    /// appended since the previous capture (before, such rows counted from the next replay on,
    /// and only the newest `appendDedupeTailRecords` of them until then).
    pub(super) fn of(existing: [(&'a [Json], &'a [Owned]); 2], content_dedupe: bool) -> Self {
        let mut known = Self {
            ids: HashMap::new(),
            statements: HashSet::new(),
        };
        let existing = existing
            .iter()
            .flat_map(|(rows, facts)| rows.iter().zip(facts.iter()));
        for (row, (id, owned)) in existing {
            let holder = Holder::of(*owned);
            known
                .ids
                .entry(id.clone())
                .and_modify(|known| {
                    if !owned {
                        known.0 = Holder::Foreign;
                    }
                    // The live row knows more than what is left of it in the history.
                    known.1 = row;
                })
                .or_insert((holder, row));
            if *owned && content_dedupe {
                known.statements.extend(statement(row));
            }
        }
        known
    }

    pub(super) fn holder(&self, id: &JsString) -> Option<(Holder, &'a Json)> {
        self.ids.get(id).copied()
    }

    /// The rows of `input` that are not there yet, or `None` when somebody else's row has the
    /// ID of one.
    fn new_rows(
        &self,
        input: Vec<Json>,
        ctx: &RequestContext,
        content_dedupe: bool,
    ) -> Result<Option<Vec<Json>>, StoreError> {
        let (mut ids, mut statements) = (HashSet::new(), HashSet::new());
        let mut accepted = Vec::new();
        for mut row in input {
            stamp(&mut row, ctx)?;
            let id = journal_io::id(&row)?;
            match self.ids.get(&id) {
                Some((Holder::Foreign, _)) => return Ok(None),
                Some((Holder::Own, _)) => continue,
                None if ids.contains(&id) => continue,
                None => (),
            }
            if content_dedupe {
                if let Some(value) = statement(&row) {
                    if self.statements.contains(&value) || !statements.insert(value) {
                        continue;
                    }
                }
            }
            ids.insert(id);
            accepted.push(row);
        }
        Ok(Some(accepted))
    }
}

pub(super) fn build(
    turn: &TurnRecord,
    metadata: Option<&[turn_batch::MessageMetadata]>,
    ctx: &RequestContext,
    dir: &TrustedDirectory,
    time: &JsString,
    cancel: &Cancel,
) -> Result<Vec<Vec<Json>>, EngineError> {
    // RY-B4: the retained history and each live source come with the ownership facts of
    // their rows, carried forward from the verified offsets of the previous capture.
    let (history, history_owned) = super::append_history::read_owned(dir, ctx, cancel)?;
    let mut live = Vec::new();
    for name in FILES {
        let bytes = journal_io::bytes(dir, name, cancel)?.unwrap_or_default();
        live.push(journal_memo::owned(
            &dir.path().join(name),
            &bytes,
            ctx,
            cancel,
        )?);
    }
    let known: Vec<_> = live
        .iter()
        .enumerate()
        .map(|(index, (rows, owned))| {
            let history = (&history[index][..], &history_owned[index][..]);
            Known::of([history, (&rows[..], &owned[..])], index == 1)
        })
        .collect();
    // Everything derived from a turn has the turn's ID in its own. So a row of somebody else
    // can stand in the way although their turn is gone: then the turns that are new here get
    // the person's own IDs, and with them all that is derived.
    for separate in [false, true] {
        if let Some(plan) = plan(turn, metadata, ctx, &known, separate, time, cancel)? {
            return Ok(plan);
        }
    }
    Err(StoreError::InvalidInput.into())
}

/// What is derived from a turn names the message too ([`sources::trace`]): a card can be
/// forgotten before its turn is in the journal, and a behavior card does not name the turn.
fn trace(turns: &[Json], run: &str, derived: &mut derived::Derived) {
    let mut traces = HashMap::new();
    for turn in turns {
        if let Some(Json::String(id)) = field(turn, "id") {
            traces.insert(id.clone(), sources::trace(turn, run));
        }
    }
    let first = |row: &Json, key: &str| match field(row, key) {
        Some(Json::Array(ids)) => ids.first().map(super::merged_order::string),
        other => other.map(super::merged_order::string),
    };
    let groups = [
        ("sourceTurnIds", &mut derived.candidates),
        ("turnId", &mut derived.reactions),
        ("sourceSignals", &mut derived.behavior),
    ];
    for (key, rows) in groups {
        for row in rows {
            let trace = first(row, key).and_then(|from| traces.get(&from)).cloned();
            let Some(trace) = trace else { continue };
            if let Json::Object(fields) = row {
                fields.push((JsString::from("captureContext"), trace.clone()));
            }
            // A behavior card names the reaction.
            if key == "turnId" {
                if let Some(id) = first(row, "id") {
                    traces.insert(id, trace);
                }
            }
        }
    }
}

/// The new rows of every journal, or `None` when one of them has the ID of somebody else's.
fn plan(
    turn: &TurnRecord,
    metadata: Option<&[turn_batch::MessageMetadata]>,
    ctx: &RequestContext,
    known: &[Known<'_>],
    separate: bool,
    time: &JsString,
    cancel: &Cancel,
) -> Result<Option<Vec<Vec<Json>>>, EngineError> {
    let workspace = JsString::from(ctx.workspace_key.as_str());
    let agent = JsString::from(ctx.agent_id.as_str());
    let session = JsString::from(turn.session_key.as_deref().unwrap_or(""));
    let run = JsString::from(
        turn.session_key
            .as_deref()
            .filter(|s| !s.is_empty())
            .or(turn.run_id.as_deref())
            .unwrap_or(""),
    );
    let holder = |id: &JsString| known[0].holder(id);
    let mut turns = turn_batch::for_person(
        &TurnBuilder::new()?,
        &turn.messages,
        metadata,
        &BatchOptions {
            workspace_key: &workspace,
            agent_id: &agent,
            session_key: &session,
            session_id: &run,
            start_turn_index: 0.,
            created_at: time,
        },
        0,
        Some(&PersonIds {
            owner: &ctx.owner_user_id,
            run: turn.run_id.as_deref(),
            holder: &holder,
            separate,
        }),
        cancel,
    )?;
    let mut context = vec![
        ("origin", text(ctx.origin_wire())),
        ("background", Json::Bool(ctx.background())),
    ];
    // RS2-7e: the chat as the host proved it. A session key a caller sends is free text, so a
    // chat that is not proved leaves no field, and no field means unknown.
    let chat = CardOrigin::of(ctx);
    if let Some(kind) = chat.chat_kind() {
        context.push(("chatKind", text(kind)));
    }
    if !chat.session_key().is_empty() {
        context.push(("chatKey", text(chat.session_key())));
    }
    // The card of a message names its run too: whoever forgets it finds this turn.
    if let Some(run) = turn.run_id.as_deref().filter(|run| !run.is_empty()) {
        context.push(("runId", text(run)));
    }
    for row in &mut turns {
        set(row, "captureContext", object(context.clone()))?;
    }
    let mut derived = derived::from_turns(&turns, time, cancel)?;
    if let Some(run) = turn.run_id.as_deref().filter(|run| !run.is_empty()) {
        trace(&turns, run, &mut derived);
    }
    let mut groups = Vec::new();
    for (index, input) in [
        turns,
        derived.candidates,
        derived.reactions,
        derived.behavior,
    ]
    .into_iter()
    .enumerate()
    {
        cancel.check()?;
        let Some(rows) = known[index].new_rows(input, ctx, index == 1)? else {
            return Ok(None);
        };
        groups.push(rows);
    }
    let mut queue = Vec::new();
    for (index, kind) in [(0, "turn"), (1, "memory"), (3, "behavior")] {
        for row in &groups[index] {
            let target = journal_io::id(row)?;
            let impact = ["impact", "risk", "priority"]
                .iter()
                .filter_map(|key| field(row, key))
                .find(|v| super::merged_order::truthy(v))
                .map(super::merged_order::string)
                .unwrap_or_default()
                .to_utf8_lossy()
                .to_lowercase();
            let impact = if matches!(impact.as_str(), "critical" | "high" | "medium" | "low") {
                impact.as_str()
            } else {
                "low"
            };
            let id = turns::stable_id(
                "embq",
                vec![text(kind), Json::String(target.clone()), text(impact)],
            );
            let status = field(row, "embeddingStatus")
                .filter(|v| super::merged_order::truthy(v))
                .cloned()
                .unwrap_or_else(|| text("pending"));
            let mut item = object(vec![
                ("id", Json::String(id)),
                ("targetId", Json::String(target)),
                ("targetType", text(kind)),
                ("workspaceKey", text(&ctx.workspace_key)),
                ("agentId", text(ctx.agent_id.as_str())),
                ("impact", text(impact)),
                ("status", status),
                ("queuedAt", Json::String(time.clone())),
            ]);
            stamp(&mut item, ctx)?;
            queue.push(item);
        }
    }
    let Some(rows) = known[4].new_rows(queue, ctx, false)? else {
        return Ok(None);
    };
    groups.push(rows);
    Ok(Some(groups))
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "a broken fixture stops the test")]
mod tests {
    use super::*;

    /// Ü96: two long statements that begin alike are two, and one that cannot be told apart is kept.
    #[test]
    fn a_long_statement_is_known_by_all_of_it() {
        let row = |text_of: &str| {
            let whole = JsString::from(text_of);
            let short = turns::normalize_statement(&whole);
            object(vec![
                ("normalizedStatement", Json::String(short)),
                ("statement", Json::String(whole)),
            ])
        };
        let begin = "word ".repeat(turns::STATEMENT_UNITS / 5);
        let [one, other] = ["one", "other"].map(|end| row(&format!("{begin}{end}")));
        assert_eq!(
            field(&one, "normalizedStatement"),
            field(&other, "normalizedStatement")
        );
        assert_ne!(statement(&one), statement(&other));
        assert_eq!(statement(&one), statement(&one.clone()));
        // Below the limit spaces are no difference, as before.
        assert_eq!(statement(&row("a  b\nc")), statement(&row("a b c")));
        let mut cut = one;
        set(&mut cut, "statement", Json::Null).unwrap();
        assert_eq!(statement(&cut), None);
    }
}
