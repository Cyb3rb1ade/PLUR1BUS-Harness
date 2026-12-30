//! Foreground recall over the process pools and the RE-04 T6 runtime (RE-D150).
//! Node assembler behavior the library does not provide stays absent; see the RX takeover report.

use super::{composition_invalid, engine_stores::CheckedPrivate, engine_warm, ProcessEngine};
use crate::{
    capture::{
        classify::{forced_tier, Binding, EmotionEngines},
        drain_lane,
        emotion_engine::AnalysisOptions,
        emotion_legacy,
        emotion_pool::EmotionalPool,
        emotion_state::EmotionalState,
        emotion_store::PendingMood,
        tier1::Tier1Classifier,
    },
    context::RequestContext,
    contract::{
        Cancel, EngineError, HostServices, MemoryRow, Message, RecallOptions,
        RecallOptionsReranker, RecallQuery, RecallResult, StoreError,
    },
    jobs::reminder_dispatch,
    recall::namespaces::NamespaceStores,
    recall::{
        acl::{AclSubject, DenialSink},
        budget::{resolve_runtime_recall_budget, RecallBudget},
        control::RecallControl,
        finalise::FinaliseLimits,
        graph_source::BoundGraphSource,
        locale::{resolve_locale, LocaleMessage},
        namespace_pipeline::Pipeline,
        neo_prelude::{NeoPrelude, NeoRequest},
        origin::{OriginFilter, RequestTables, Surface},
        pattern_source::BoundPatternSource,
        render::{RenderError, RenderRequest},
        runtime::{self, DiagnosticSelection, RuntimeRequest},
        score::{EmotionalRecallState, ScoreScale},
        stages::{StageClocks, StageFlags, StageLimits},
        tombstone_mask::TombstoneMask,
    },
    store::{directory::TrustedDirectory, recall_stats::RecallStats, StoreRoutes},
    text::{
        js::{js_trim, JsString},
        json::{parse_json, write_json, TolerantJsonValue as Json},
    },
};
use serde_json::{json, Value};
use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Instant,
};

/// Per-table hard cap the pin's namespace recall passes to every child pipeline.
const CANDIDATE_HARD_LIMIT: usize = 100;

/// What a successful post-admission path asks the outer boundary to announce.
enum Served {
    /// The pin returns these before its scheduler: no events.
    Silent(RecallResult),
    /// Every scheduled exit announces deferrals, degradation and completion.
    Announced(RecallResult),
}

/// One admitted foreground request and the values resolved before admission.
struct Foreground<'a> {
    engine: &'a ProcessEngine,
    base: &'a Path,
    query: &'a RecallQuery,
    options: &'a RecallOptions,
    raw: Value,
    overrides: Value,
    embedder: Arc<dyn crate::embedding::EmbeddingProvider>,
    score_scale: ScoreScale,
    reranker: Option<Arc<dyn crate::embedding::Reranker>>,
    missing_reranker: bool,
    started: Instant,
    caller: &'a Cancel,
    /// RS1c (R-CAP-9): how long the request waited for capture drains, and whether its
    /// patience ended the wait. The runtime keeps its own clock, so the note is added to it.
    drain_wait: Option<(f64, bool)>,
}

enum RecallAccess<'a> {
    /// The process pools and the reminder store, as the read lock looked at them
    /// with this recall's request context (R-Ü9-5d).
    Foreground {
        pools: Result<Arc<NamespaceStores>, EngineError>,
        reminders: CheckedPrivate,
        sources: RequestTables,
        /// The very check the read lock asked (RS2-11a).
        origin: Box<OriginFilter>,
    },
    Diagnostic {
        routes: &'a dyn StoreRoutes,
        sources: &'a RequestTables,
        candidate_pool: usize,
        selection: &'a mut DiagnosticSelection,
    },
}

#[derive(serde::Serialize)]
pub(in crate::rpc) struct RecallComparison {
    cases: Vec<ComparisonCase>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ComparisonCase {
    candidate_pool: usize,
    candidate_count: usize,
    canonical_count: usize,
    elapsed_ms: f64,
    ordered_ids: Vec<String>,
    difference: &'static str,
    degradation: Option<String>,
}

impl ComparisonCase {
    fn empty(candidate_pool: usize, difference: &'static str) -> Self {
        Self {
            candidate_pool,
            candidate_count: 0,
            canonical_count: 0,
            elapsed_ms: 0.0,
            ordered_ids: Vec::new(),
            difference,
            degradation: None,
        }
    }

    fn compare(&mut self, baseline: &Self) {
        self.difference = if self.degradation.is_some() || baseline.degradation.is_some() {
            "incomplete-comparison"
        } else if self.ordered_ids == baseline.ordered_ids {
            "same-order"
        } else if self.ordered_ids.len() == baseline.ordered_ids.len()
            && self
                .ordered_ids
                .iter()
                .all(|id| baseline.ordered_ids.contains(id))
        {
            "rank-order-changed"
        } else {
            "selected-ids-changed"
        };
    }
}

pub(super) fn compare(
    engine: &ProcessEngine,
    base: &Path,
    query: &RecallQuery,
    options: &RecallOptions,
    caller: &Cancel,
) -> Result<RecallComparison, EngineError> {
    const POOLS: [usize; 3] = [40, 50, 100];
    caller.check()?;
    let admitted = engine.operations.look(&query.principal, &query.agent)?;
    let context = &admitted.context;
    if query.warm_only == Some(true)
        || context.origin_wire() != "user"
        || context.background()
        || JsString::from(query.query.as_str()).utf16_len() < 5
    {
        return Err(EngineError::Invalid {
            field: "query".into(),
            message: "recall comparison requires a foreground user query".into(),
        });
    }
    let host = engine.operations.host();
    let (binding, workspace) =
        RequestContext::build_with_host_path(&query.principal, &query.agent, host)?;
    if &binding != context || (workspace.is_none() && !context.workspace_key.is_empty()) {
        return Err(StoreError::UntrustedPath.into());
    }
    let workspace = workspace
        .as_deref()
        .map(TrustedDirectory::open)
        .transpose()?;
    let empty_cases = |reason| RecallComparison {
        cases: POOLS
            .into_iter()
            .map(|pool| ComparisonCase::empty(pool, reason))
            .collect(),
    };
    if !engine_warm::automatic_allowed(base, context) {
        return Ok(empty_cases("memory-disabled"));
    }
    let Some(routes) = engine.live_stores.diagnostic_routes()? else {
        return Ok(empty_cases("no-store"));
    };
    // R-Ü9-5d: the read lock looks at exactly these routes, with this context.
    let routes = Arc::new(routes);
    let sources = engine.live_stores.admit_private(&routes, context)?;
    let raw = serde_json::to_value(host.config()).map_err(|_| composition_invalid())?;
    let overrides = serde_json::to_value(&query.budget).map_err(|_| composition_invalid())?;
    let reranker = if options.reranker == Some(RecallOptionsReranker::Off) {
        None
    } else {
        engine.embedding.pipeline_reranker()
    };
    let missing_reranker =
        options.reranker == Some(RecallOptionsReranker::On) && reranker.is_none();
    let embedder = engine.embedding.diagnostic_embedder();
    let score_scale = ScoreScale::configured(&raw["recall"], embedder.identity())?;
    let now = host.now_ms();
    let mood = engine.mood.snapshot(query, caller).ok();
    // RS1c (R-CAP-9): all three cases read after the agent's pending capture drains. The
    // comparison has no timing of its own; a drain that outlasts the budget is logged.
    let mut waiting = RecallControl::new(
        Instant::now(),
        RecallBudget::resolve(&overrides, &raw),
        caller,
    );
    await_drains(&raw, base, context, &mut waiting);
    let mut cases = Vec::with_capacity(POOLS.len());
    for candidate_pool in POOLS {
        caller.check()?;
        if let Some(workspace) = &workspace {
            workspace.assert_unchanged()?;
        }
        let started = Instant::now();
        let mut control =
            RecallControl::new(started, RecallBudget::resolve(&overrides, &raw), caller);
        let request = Foreground {
            engine,
            base,
            query,
            options,
            raw: raw.clone(),
            overrides: overrides.clone(),
            embedder: embedder.clone(),
            score_scale,
            reranker: reranker.clone(),
            missing_reranker,
            started,
            caller,
            drain_wait: None,
        };
        let mut selection = DiagnosticSelection::default();
        let served = retrieve(
            &request,
            context,
            &mut control,
            workspace.as_ref().map(TrustedDirectory::path),
            now,
            mood.as_ref(),
            RecallAccess::Diagnostic {
                routes: routes.as_ref(),
                sources: &sources,
                candidate_pool,
                selection: &mut selection,
            },
        )?;
        let (Served::Silent(result) | Served::Announced(result)) = served;
        let degradation = result
            .degraded
            .map(|degraded| degraded.reason)
            .or_else(|| selection.soft_limited.then(|| "soft-budget".to_owned()))
            .or_else(|| missing_reranker.then(|| "reranker-not-configured".to_owned()));
        let mut case = ComparisonCase {
            candidate_pool,
            candidate_count: selection.candidate_count,
            canonical_count: selection.canonical_count,
            elapsed_ms: started.elapsed().as_secs_f64() * 1_000.0,
            ordered_ids: selection.ordered_ids,
            difference: if degradation.is_some() {
                "incomplete-comparison"
            } else {
                "baseline"
            },
            degradation,
        };
        if let Some(baseline) = cases.first() {
            case.compare(baseline);
        }
        cases.push(case);
    }
    caller.check()?;
    if let Some(workspace) = &workspace {
        workspace.assert_unchanged()?;
    }
    let (verified, _) = RequestContext::build_with_host_path(&query.principal, &query.agent, host)?;
    if &verified != context {
        return Err(StoreError::UntrustedPath.into());
    }
    Ok(RecallComparison { cases })
}

/// The timing phase of a reader's wait for capture drains (RS1c).
const DRAIN_WAIT: &str = "neo-drain-wait";

/// How long a reader waits for drains at most, whatever its budget is.
const DRAIN_PATIENCE_MS: f64 = 100.0;

/// How long a reader with this soft budget waits for drains: a quarter of it, never more
/// than [`DRAIN_PATIENCE_MS`].
pub(super) fn drain_patience(soft_ms: f64) -> std::time::Duration {
    let patience = (soft_ms / 4.0).clamp(0.0, DRAIN_PATIENCE_MS);
    std::time::Duration::from_secs_f64(patience / 1000.0)
}

/// RS1c (R-CAP-9): a capture answers before its Neo embedding drain. A reader first waits a
/// moment for the drains of its own agent and person that are still pending
/// ([`drain_patience`] of its soft budget). What was captured last is then
/// usually embedded. The wait is not taken from the soft budget, so it costs no stage; the
/// caller's hard limit stays. A drain that outlasts it is noted in the timing (a failed
/// `neo-drain-wait` phase) and in the log, and the reader goes on without it.
pub(super) fn await_drains(
    raw: &Value,
    base: &Path,
    context: &RequestContext,
    control: &mut RecallControl,
) -> Option<(f64, bool)> {
    if raw["neo"]["enabled"] == false {
        return None;
    }
    let mut patience = drain_patience(control.timer.soft_budget_ms());
    #[cfg(test)]
    if let Some(chosen) = drain_lane::patience(base) {
        patience = chosen;
    }
    if let Some(hard) = control.cancel.remaining() {
        patience = patience.min(hard);
    }
    let end = Instant::now() + patience;
    let (agent, person) = (context.agent_id.as_str(), &context.owner_user_id);
    let (waited, expired) = match drain_lane::wait(base, agent, person, end) {
        drain_lane::Waited::Idle => return None,
        drain_lane::Waited::Drained(waited) => (waited, false),
        drain_lane::Waited::Expired(waited) => (waited, true),
    };
    let ms = waited.as_secs_f64() * 1000.0;
    control.timer.record(DRAIN_WAIT, ms);
    control.timer.delay_soft_budget(ms);
    if expired {
        control.timer.fail(DRAIN_WAIT);
        log::info!("recall: a capture's embedding drain is still pending after {ms:.0} ms; recall goes on without it");
    }
    Some((ms, expired))
}

/// Add the drain wait to the runtime's own timing, as the first completed phase and, when
/// the patience ended it, as a failed phase. The soft budget is reported as it was asked
/// for, without the time by which the wait delayed it.
fn note_drain_wait(timing: &mut Value, wait: Option<(f64, bool)>) {
    let Some((ms, expired)) = wait else {
        return;
    };
    let phases = &mut timing["phases"];
    if let Some(soft) = phases["softBudgetMs"].as_f64() {
        phases["softBudgetMs"] = json!(((soft - ms) * 1000.0).round() / 1000.0);
    }
    if let Some(completed) = phases["completed"].as_array_mut() {
        completed.insert(0, json!({"phase":DRAIN_WAIT,"ms":ms}));
    }
    if expired {
        if let Some(errors) = phases["errors"].as_array_mut() {
            let at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            errors.insert(
                0,
                json!({"phase":DRAIN_WAIT,"error":"phase failed","at":at}),
            );
        }
    }
}

pub(super) fn run(
    engine: &ProcessEngine,
    base: &Path,
    query: &RecallQuery,
    options: &RecallOptions,
    caller: &Cancel,
) -> Result<RecallResult, EngineError> {
    let started = Instant::now();
    let host = engine.operations.host();
    let raw = serde_json::to_value(host.config()).map_err(|_| composition_invalid())?;
    let overrides = serde_json::to_value(&query.budget).map_err(|_| composition_invalid())?;
    let mut control = RecallControl::new(started, RecallBudget::resolve(&overrides, &raw), caller);
    let reranker = if options.reranker == Some(RecallOptionsReranker::Off) {
        None
    } else {
        engine.embedding.pipeline_reranker()
    };
    let missing_reranker =
        options.reranker == Some(RecallOptionsReranker::On) && reranker.is_none();
    let agent = query.principal.agent_id.to_string();
    if !control.checkpoint(false) {
        // The pin's entry abort announces only the degradation.
        let result = engine_warm::result(&control, Value::Null, missing_reranker)?;
        let wire = serde_json::to_value(&result).map_err(|_| composition_invalid())?;
        host.emit(
            "recall.degraded",
            json!({"agentId":agent,"degraded":wire["degraded"]}),
        );
        return Ok(result);
    }
    // An admission failure is the pin's `Engine.recall` catch: invalid-query, no events.
    let admitted = match engine.operations.look(&query.principal, &query.agent) {
        Ok(admitted) => admitted,
        // An operator has to act; an empty answer would hide that (Z1).
        Err(error) if crate::context::workspace_keys::refusal(&error).is_some() => {
            return Err(error);
        }
        Err(_) => {
            control.checkpoint(false);
            let degraded = json!({"reason":"invalid-query","capability":"recall"});
            return engine_warm::result(&control, degraded, missing_reranker);
        }
    };
    control.timer.record("entry", control.timer.elapsed_ms());
    let drain_wait = await_drains(&raw, base, &admitted.context, &mut control);
    let mut overrides = overrides;
    if let Some((ms, _)) = drain_wait {
        // The runtime runs on clocks of its own, anchored at the request's entry.
        overrides["softMs"] = json!(control.timer.soft_budget_ms() + ms);
    }
    let embedder = engine.embedding.pipeline_embedder();
    let score_scale = ScoreScale::configured(&raw["recall"], embedder.identity())?;
    let request = Foreground {
        engine,
        base,
        query,
        options,
        raw,
        overrides,
        embedder,
        score_scale,
        reranker,
        missing_reranker,
        started,
        caller,
        drain_wait,
    };
    match serve(&request, &admitted.context, &mut control) {
        Ok(Served::Silent(result)) => Ok(result),
        Ok(Served::Announced(result)) => announce(host, &agent, result),
        // Typed capability, cancellation and input failures stay errors.
        Err(
            error @ (EngineError::Cancelled(_)
            | EngineError::NotAvailable { .. }
            | EngineError::Invalid { .. }),
        ) => Err(error),
        // Every other failure after admission is the pin's store-section catch: no memory
        // content, no other source, a bounded `error` degradation with the usual events.
        Err(_) => {
            control.checkpoint(false);
            let degraded = json!({"reason":"error","capability":"recall","detail":"recall failed"});
            announce(
                host,
                &agent,
                engine_warm::result(&control, degraded, missing_reranker)?,
            )
        }
    }
}

fn serve(
    request: &Foreground<'_>,
    context: &RequestContext,
    control: &mut RecallControl,
) -> Result<Served, EngineError> {
    let Foreground {
        engine,
        base,
        query,
        missing_reranker,
        ..
    } = *request;
    let host = engine.operations.host();
    let empty = |control: &RecallControl, degraded: Value| {
        engine_warm::result(control, degraded, missing_reranker)
    };
    // A workspace whose automatic policy disables memory answers an empty success, before any work.
    if !engine_warm::automatic_allowed(base, context) {
        return empty(control, Value::Null).map(Served::Silent);
    }
    let origin = serde_json::to_value(&query.agent).map_err(|_| composition_invalid())?;
    // Internal turns and prompts under five UTF-16 units get no recall injection.
    if origin["origin"] != "user" || JsString::from(query.query.as_str()).utf16_len() < 5 {
        return empty(control, Value::Null).map(Served::Announced);
    }
    let Ok(workspace) = host.workspace_dir(&query.principal.agent_id) else {
        let degraded = json!({"reason":"invalid-query","capability":"recall"});
        return empty(control, degraded).map(Served::Silent);
    };
    let workspace = workspace.filter(|path| !path.as_os_str().is_empty());
    // R-Ü9-5d: the read lock looks, with this request context and before any
    // turn state is written, at the pools retrieval then reads. Pools that do
    // not open fail inside retrieval as before, which then reads nothing. A
    // stopped call does no store work; retrieval returns before the pools.
    let mut origin = Box::new(OriginFilter::new(
        context,
        Surface::Recall,
        &request.raw,
        base,
    ));
    let access = if control.checkpoint(false) {
        let pools = engine.live_stores.recall_pools();
        let (reminders, sources) = match &pools {
            Ok(pools) => {
                let stores = &engine.live_stores;
                stores.admit_recall(pools, context, &mut origin)?
            }
            Err(_) => (CheckedPrivate::none(), None),
        };
        RecallAccess::Foreground {
            pools,
            reminders,
            sources,
            origin,
        }
    } else {
        RecallAccess::Foreground {
            pools: Err(StoreError::Unavailable.into()),
            reminders: CheckedPrivate::none(),
            sources: None,
            origin,
        }
    };
    let now = host.now_ms();
    // The pin catches mood failures; a foreign or corrupt mood file is not used as authority.
    let (mood, pending) =
        match engine
            .mood
            .turn(query, context, workspace.as_deref(), &control.cancel)
        {
            Ok((mood, pending)) => (Some(mood), pending),
            Err(EngineError::Cancelled(_)) => (None, None),
            Err(_) => {
                crate::rpc::diagnostics::degraded("recall", "mood-unavailable");
                (None, None)
            }
        };
    let Some(pending) = pending else {
        return retrieve(
            request,
            context,
            control,
            workspace.as_deref(),
            now,
            mood.as_ref(),
            access,
        );
    };
    // RE-D230: the turn's mood is computed and held under its writer lease; its durable
    // commit runs beside retrieval and is joined before the reply. Every exit of the scope
    // waits for it, so a served recall still means a settled mood write.
    let cancel = control.cancel.clone();
    let pending = Mutex::new(Some(pending));
    let keys = engine.keys.as_ref().map(|keys| keys.gate());
    let commit = || match pending.lock().ok().and_then(|mut slot| slot.take()) {
        Some(pending) => {
            // The file of the mood carries the workspace key.
            if let Some(keys) = &keys {
                keys.before_write(&query.principal.agent_id, &cancel);
            }
            pending.commit(&cancel).map(|_| ())
        }
        None => Ok(()),
    };
    std::thread::scope(|scope| {
        let worker = std::thread::Builder::new()
            .name("recall-mood-commit".into())
            .spawn_scoped(scope, commit);
        let served = retrieve(
            request,
            context,
            control,
            workspace.as_deref(),
            now,
            mood.as_ref(),
            access,
        );
        let committed = match worker {
            Ok(worker) => worker
                .join()
                .unwrap_or_else(|_| Err(StoreError::Unavailable.into())),
            // No worker thread: commit here, after retrieval, as the same request.
            Err(_) => commit(),
        };
        // As the pin's `catch` around its mood files: the reply keeps the mood it was scored
        // with, the next turn starts from the last committed state. A request cancelled
        // before the first write commits nothing, as before, and is not a storage failure.
        if !matches!(committed, Ok(()) | Err(EngineError::Cancelled(_))) {
            crate::rpc::diagnostics::degraded("recall", "mood-not-persisted");
        }
        served
    })
}

/// Everything after the turn's mood: sources, the namespace pipeline, render and statistics.
fn retrieve(
    request: &Foreground<'_>,
    context: &RequestContext,
    control: &mut RecallControl,
    workspace: Option<&Path>,
    now: i64,
    mood: Option<&Mood>,
    access: RecallAccess<'_>,
) -> Result<Served, EngineError> {
    let Foreground {
        engine,
        base,
        query,
        options,
        ref raw,
        ref overrides,
        ref reranker,
        ref embedder,
        score_scale,
        missing_reranker,
        started,
        caller,
        drain_wait,
    } = *request;
    let host = engine.operations.host();
    let empty = |control: &RecallControl, degraded: Value| {
        engine_warm::result(control, degraded, missing_reranker)
    };
    if !control.checkpoint(false) {
        return empty(control, Value::Null).map(Served::Announced);
    }
    let pools;
    // RS2-3: one check for the block, the private knowledge and the comparison. A person's own reminders
    // are not asked about.
    let (origin, routes, reminders, diagnostic): (_, &dyn StoreRoutes, _, _) = match access {
        RecallAccess::Foreground {
            pools: checked,
            reminders,
            sources,
            origin,
        } => {
            pools = checked?;
            origin.attach(sources);
            (origin, pools.as_ref(), Some(reminders), None)
        }
        RecallAccess::Diagnostic {
            routes,
            sources,
            candidate_pool,
            selection,
        } => {
            let origin = Box::new(OriginFilter::new(context, Surface::Recall, raw, base));
            origin.attach(sources.clone());
            (origin, routes, None, Some((candidate_pool, selection)))
        }
    };
    let neo = engine_warm::neo_root(&raw["neo"], base);
    let graph = optional(BoundGraphSource::open(&neo, context))?;
    let patterns = optional(BoundPatternSource::open(&neo, context))?;
    // The same registry the memory readers consult (RE-D153).
    let tombstones = TombstoneMask::new(base);
    let recall = &raw["recall"];
    let zone = time_zone(raw);
    let continuity = raw["continuityEngine"]["enabled"] != false;
    let top_n = engine_warm::bounded(&recall["maxPromptMemories"], 12, 1, 100);
    let top_k = match &diagnostic {
        None => engine_warm::bounded(&recall["candidateTopK"], 40, 1, 100),
        Some((candidate_pool, _)) => *candidate_pool,
    };
    let pipeline = Pipeline {
        emotion: mood.map(|mood| &mood.boost as &dyn EmotionalRecallState),
        identity_providers: &[],
        context,
        denials: &Denials,
        embedder: embedder.as_ref(),
        reranker: reranker.as_deref(),
        workspace_dir: workspace,
        edges: &[],
        bound_graph: graph.as_ref(),
        tombstones: Some(&tombstones),
        origin: Some(&origin),
        cancel: caller,
        limits: StageLimits {
            score_scale,
            top_n,
            candidate_top_k: top_k,
            candidate_hard_limit: CANDIDATE_HARD_LIMIT,
            recall_min_score: raw["autoRecallMinScore"].as_f64().unwrap_or(0.2),
            canonical_min_score: recall["canonicalMinScore"].as_f64().unwrap_or(0.3),
            canonical_max_items: recall["canonicalMaxItems"]
                .as_f64()
                .map_or(5, |n| n as usize),
        },
        flags: StageFlags {
            hybrid: recall["hybridEnabled"] == true,
            canonical: recall["canonicalFirst"] != false,
            associative: continuity
                && raw["continuityEngine"]["associativeRecall"]["enabled"] != false,
            defer_final_cap: true,
            query_refiner: recall["queryRefinement"]["enabled"] != false,
            persist_knowledge: true,
        },
        clocks: StageClocks {
            now_ms: now,
            temporal_now_ms: now,
            valid_at: None,
            time_zone: zone,
        },
        finalise_limits: FinaliseLimits {
            top_n: top_n as f64,
            budget: resolve_runtime_recall_budget(
                &query.query,
                top_n as f64,
                &recall["adaptiveBudget"],
            ) as f64,
            rerank_candidates: raw["reranker"]["candidates"]
                .as_f64()
                .unwrap_or(top_k as f64),
            defer_final_cap: true,
            dedup_enabled: recall["dedup"] != false,
            dedup_jaccard: recall["dedupJaccard"].as_f64().unwrap_or(0.78),
            candidate_hard_limit: CANDIDATE_HARD_LIMIT as f64,
            summary_max_words: raw["summaryMaxWords"].as_f64().unwrap_or(150.0),
            reranker_fallback_on_error: raw["reranker"]["fallbackOnError"] != false,
            canonical_count: 0.0,
        },
    };
    let trace = recall["decisionTrace"]["enabled"] != false;
    let mut render = RenderRequest::new(AclSubject::from_context(context), now as f64);
    render.config = raw.clone();
    render.prompt = query.query.clone();
    // `resolveCommandLocaleRecall` over the event's single user message.
    render.language = resolve_locale(
        None,
        None,
        &[LocaleMessage {
            role: Some("user"),
            content: Some(&query.query),
        }],
        "en",
    );
    render.timezone = zone.name().into();
    render.has_workspace = workspace.is_some();
    let checked = origin.is_active();
    render.additions.persona = crate::jobs::persona_evolve::persona(
        base,
        workspace,
        context,
        raw,
        checked,
        &control.cancel,
    );
    let mut reminded = reminder_dispatch::Reminders::default();
    if let Some(reminders) = &reminders {
        let cancel = &control.cancel;
        match reminder_dispatch::recall_rows(reminders, context, &tombstones, now, cancel) {
            Ok(found) => reminded = found,
            Err(_) => log::debug!("recall: scoped reminders unavailable"),
        }
        render.due_reminders = std::mem::take(&mut reminded.due);
        render.pending_reminders = std::mem::take(&mut reminded.pending);
    }
    render.temporal_enabled = raw["temporalContext"]["enabled"] != false;
    render.trace_enabled = trace;
    render.trace_in_prompt = trace && recall["decisionTrace"]["includeInPrompt"] == true;
    render.mood = mood.map_or(Value::Null, |mood| mood.describe.clone());
    let runtime_request = RuntimeRequest {
        pipeline,
        routes,
        render,
        filter: None,
        started,
        budget_overrides: overrides.clone(),
        known_secrets: &[],
        ledger: None,
        neo: &NoNeo,
        pattern_source: patterns.as_ref(),
        reranker_requested: match options.reranker {
            Some(RecallOptionsReranker::Off) => false,
            Some(RecallOptionsReranker::On) => true,
            None => reranker.is_some(),
        },
    };
    if let Some((_, selection)) = diagnostic {
        return runtime::run_diagnostic(runtime_request, selection)?
            .to_contract()
            .map(Served::Silent);
    }
    let mut outcome = match RecallStats::new(base) {
        Ok(stats) => {
            let counted = runtime::run_with_stats(runtime_request, &stats, host)?;
            if counted.statistics_error.is_some() {
                crate::rpc::diagnostics::degraded("recall", "statistics-unavailable");
            }
            counted.outcome
        }
        Err(_) => {
            log::debug!("recall: statistics base unavailable");
            runtime::run(runtime_request)?
        }
    };
    // The renderer names what it put into the block, and nothing after a stop.
    let effects = &outcome.rendered.effects;
    let shown = [effects.reminder_ids.as_slice(), &effects.pending_keys].concat();
    if !shown.is_empty() && caller.check().is_ok() {
        reminded.note_shown(&shown, &engine.operations, now);
    }
    // The pin's RecallResult never carries the internal decision trace.
    outcome.trace = None;
    note_drain_wait(&mut outcome.timing, drain_wait);
    outcome.to_contract().map(Served::Announced)
}

/// Emit the pin's per-deferral, degraded and completion events for a scheduled exit.
fn announce(
    host: &dyn HostServices,
    agent: &str,
    result: RecallResult,
) -> Result<RecallResult, EngineError> {
    let wire = serde_json::to_value(&result).map_err(|_| composition_invalid())?;
    for deferral in wire["deferrals"].as_array().into_iter().flatten() {
        let mut payload = json!({"agentId":agent});
        if let (Some(fields), Some(target)) = (deferral.as_object(), payload.as_object_mut()) {
            target.extend(fields.clone());
        }
        let kind = deferral["kind"].as_str().unwrap_or_default();
        host.emit(&format!("recall.block-{kind}"), payload);
    }
    if !wire["degraded"].is_null() {
        host.emit(
            "recall.degraded",
            json!({"agentId":agent,"degraded":wire["degraded"]}),
        );
    }
    host.emit(
        "recall.completed",
        json!({"agentId":agent,"timing":wire["timing"],"degraded":wire["degraded"]}),
    );
    Ok(result)
}

/// Absent Neo metadata is no source; any other open failure fails the recall closed.
fn optional<T>(source: Result<T, StoreError>) -> Result<Option<T>, EngineError> {
    match source {
        Ok(source) => Ok(Some(source)),
        Err(StoreError::Io {
            kind: std::io::ErrorKind::NotFound,
        }) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// `Intl.DateTimeFormat().resolvedOptions().timeZone`: ICU honors `TZ`, then the system zone link.
pub(crate) fn host_timezone() -> String {
    let valid = |name: &str| {
        name.parse::<chrono_tz::Tz>()
            .is_ok()
            .then(|| name.to_owned())
    };
    if let Some(zone) = std::env::var("TZ")
        .ok()
        .and_then(|zone| valid(zone.trim_start_matches(':')))
    {
        return zone;
    }
    std::fs::read_link("/etc/localtime")
        .ok()
        .and_then(|target| {
            let target = target.to_string_lossy().into_owned();
            target
                .find("zoneinfo/")
                .and_then(|index| valid(&target[index + "zoneinfo/".len()..]))
        })
        .unwrap_or_else(|| "UTC".into())
}

/// Whose days recall counts: the configured `timezone`, else the time zone of this computer, else UTC. The
/// configuration takes names in any case. What it takes beside the names of the database, an offset or an
/// old abbreviation, has no days of its own here.
fn time_zone(config: &Value) -> chrono_tz::Tz {
    let named = |name: &str| {
        let zones = chrono_tz::TZ_VARIANTS.iter().copied();
        let any_case = || {
            zones
                .clone()
                .find(|zone| zone.name().eq_ignore_ascii_case(name))
        };
        name.parse().ok().or_else(any_case)
    };
    config["timezone"]
        .as_str()
        .and_then(named)
        .or_else(|| host_timezone().parse().ok())
        .unwrap_or(chrono_tz::UTC)
}

/// The ACL sink always receives denials; the process records only the rule at debug level.
struct Denials;
impl DenialSink for Denials {
    fn denied(&self, _row_id: &str, rule: &'static str, _ctx: &RequestContext) {
        log::debug!("recall: row denied by {rule}");
    }
}

/// The library has no recall injection mark or hook record, so foreground recall injects no Neo prelude.
struct NoNeo;
impl NeoPrelude for NoNeo {
    fn read(&self, _request: &NeoRequest<'_>) -> Result<JsString, RenderError> {
        Err(RenderError::Unavailable("neo prelude not composed".into()))
    }
}

/// The turn's mood: its description for the style directive and its state for scoring.
struct Mood {
    describe: Value,
    boost: MoodBoost,
}

/// `computeRecallBoost` over a stored row's legacy valence, at the request clock.
struct MoodBoost {
    state: Mutex<EmotionalState>,
    now: i64,
}
impl EmotionalRecallState for MoodBoost {
    fn recall_boost(&self, row: &MemoryRow) -> f64 {
        let Ok(row) = serde_json::to_value(row) else {
            return 1.0;
        };
        let mut valence = match &row["emotionalValence"] {
            Value::String(value) => emotion_legacy::deserialize(value),
            _ => Json::Object(Vec::new()),
        };
        let intensity = row["emotionalIntensity"]
            .as_f64()
            .filter(|n| n.is_finite())
            .unwrap_or(0.0);
        if let (Json::Object(fields), Ok(number)) =
            (&mut valence, parse_json(&json!(intensity).to_string()))
        {
            if !fields
                .iter()
                .any(|(key, _)| key == &JsString::from("emotionalIntensity"))
            {
                fields.push((JsString::from("emotionalIntensity"), number));
            }
        }
        let importance = row["importance"].as_f64().unwrap_or(f64::NAN);
        self.state
            .lock()
            .ok()
            .and_then(|mut state| state.recall_boost(&valence, importance, self.now).ok())
            .unwrap_or(1.0)
    }
}

/// One authenticated mood pool and the per-owner emotion engines, both shared with capture.
pub(super) struct RecallMood {
    host: Arc<dyn HostServices>,
    pool: Arc<EmotionalPool>,
    emotion: Value,
    engines: Arc<EmotionEngines>,
}
impl RecallMood {
    /// Capture the configured `emotion` block; construction performs no I/O.
    /// The engines use the effective block, as the pin's single `setEmotionConfig`.
    pub(super) fn new(host: Arc<dyn HostServices>, emotion: Value, effective: Value) -> Self {
        let clock = host.clone();
        Self {
            pool: Arc::new(EmotionalPool::new(host.clone(), emotion.clone())),
            engines: Arc::new(EmotionEngines::new(
                effective,
                Arc::new(move || clock.now_ms()),
            )),
            host,
            emotion,
        }
    }

    /// The mood pool capture classifies against (RE-D51 ownership binding unchanged).
    pub(super) fn pool(&self) -> Arc<EmotionalPool> {
        self.pool.clone()
    }

    /// The per-owner emotion engines capture routes through.
    pub(super) fn engines(&self) -> Arc<EmotionEngines> {
        self.engines.clone()
    }

    /// Score a diagnostic against a read-only copy of the current state.
    fn snapshot(&self, query: &RecallQuery, cancel: &Cancel) -> Result<Mood, EngineError> {
        let (describe, state, now) =
            self.pool
                .read(&query.principal, &query.agent, cancel, |state, now| {
                    Ok((state.describe(now)?, state.clone(), now))
                })?;
        Ok(Mood {
            describe: serde_json::from_str(&write_json(&describe)).unwrap_or(Value::Null),
            boost: MoodBoost {
                state: Mutex::new(state),
                now,
            },
        })
    }

    /// Classify the prompt (tier 1/2; no tier-3 route is composed) and apply it to the bound mood.
    /// A workspace-bound mood comes back with its durable commit still to run (RE-D230).
    fn turn(
        &self,
        query: &RecallQuery,
        context: &RequestContext,
        workspace: Option<&Path>,
        cancel: &Cancel,
    ) -> Result<(Mood, Option<PendingMood>), EngineError> {
        cancel.check()?;
        let text = JsString::from(js_trim(&query.query));
        let legacy = if text.utf16_len() >= 3 {
            let input = text.utf16_slice(0, 2000);
            // The same canonical binding capture's classifier resolves.
            let directory = workspace
                .map(|path| TrustedDirectory::open(path).map(|dir| dir.path().to_path_buf()))
                .transpose()?;
            let engine = self.engines.engine(Binding {
                agent: context.agent_id.to_string(),
                owner: context.owner_user_id.clone(),
                workspace: context.workspace_key.clone(),
                directory,
            })?;
            let result = engine
                .lock()
                .map_err(|_| StoreError::Corrupt)?
                .analyze_with_completion(
                    &input,
                    "user",
                    AnalysisOptions {
                        force_tier: forced_tier(&self.emotion),
                        skip_tier3: false,
                    },
                    cancel,
                    None,
                );
            cancel.check()?;
            Some(match result {
                Ok(score) => emotion_legacy::from_score(&score),
                Err(_) => emotion_legacy::infer_sync(
                    &Tier1Classifier::new(&Json::Null)?,
                    &input,
                    self.host.now_ms(),
                )?,
            })
        } else {
            None
        };
        let messages: Vec<Message> =
            serde_json::from_value(json!([{"role":"user","content":query.query}]))
                .map_err(|_| composition_invalid())?;
        let ((describe, state, now), pending) =
            self.pool
                .update_deferred(&query.principal, &query.agent, cancel, |state, now| {
                    match &legacy {
                        Some(emotion) => state.apply_emotion(emotion, now)?,
                        None => state.update_messages(&messages, now)?,
                    }
                    Ok((state.describe(now)?, state.clone(), now))
                })?;
        Ok((
            Mood {
                describe: serde_json::from_str(&write_json(&describe)).unwrap_or(Value::Null),
                boost: MoodBoost {
                    state: Mutex::new(state),
                    now,
                },
            },
            pending,
        ))
    }
}
