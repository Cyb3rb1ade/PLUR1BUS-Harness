//! Genuine T3 composition: authenticated mood, local/host emotion, dynamics and reminders.
//! No background refinement or provider fallback is invented when a route is unavailable.
use super::{
    categorize, dynamics,
    emotion_engine::{AnalysisOptions, EmotionEngine},
    emotion_json::{get, numeric, text},
    emotion_legacy,
    emotion_pool::EmotionalPool,
    pipeline::{CaptureClassification, CaptureClassifier, CaptureDynamics, ClassificationRequest},
    reminder_store::ReminderStore,
    tier1::Tier1Classifier,
};
use crate::{
    context::RequestContext,
    contract::{
        Cancel, EngineError, HostError, HostServices, LlmParams, LlmPort, LlmResult, MemoryRow,
        MessageRole, StoreError, TurnRecord,
    },
    store::directory::TrustedDirectory,
    text::{
        js::JsString,
        json::{parse_json, TolerantJsonValue as Json},
    },
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

/// Native host composition binds the actual feature route to this caller's authority and lease.
/// The host owns model selection and must observe cancellation. The native capture
/// wrapper supplies the 450-token T3 cap and omits temperature. The current host
/// contract has no per-call thinking field. None means the route is unavailable.
pub trait CaptureEmotionRoutes: Send + Sync {
    /// Resolve a new caller-owned route. It is released after this one classification call.
    fn bind(
        &self,
        turn: &TurnRecord,
        cancel: &Cancel,
    ) -> Result<Option<Arc<dyn LlmPort>>, EngineError>;
}
struct EmotionCompletion(Arc<dyn LlmPort>);
impl LlmPort for EmotionCompletion {
    fn complete(&self, mut params: LlmParams, cancel: &Cancel) -> Result<LlmResult, HostError> {
        params.max_tokens = Some(crate::jobs::llm::Purpose::EmotionRefine.max_tokens().into());
        params.temperature = None;
        self.0.complete(params, cancel)
    }
}
/// One owner's emotion routing context: agent, owner, logical workspace and canonical directory.
#[derive(Clone, Hash, PartialEq, Eq)]
pub(crate) struct Binding {
    pub(crate) agent: String,
    pub(crate) owner: String,
    pub(crate) workspace: String,
    pub(crate) directory: Option<std::path::PathBuf>,
}
/// Retained per-owner emotion routers; the least recently used binding is evicted first.
const MAX_EMOTION_ENGINES: usize = 256;
#[derive(Default)]
struct EngineMap {
    by_key: HashMap<Binding, Arc<Mutex<EmotionEngine>>>,
    order: std::collections::VecDeque<Binding>,
}
/// The pin's one emotion engine per owner, shared by capture and recall (RE-D154).
/// Bounded; construction performs no I/O.
pub struct EmotionEngines {
    emotion: Value,
    clock: Arc<dyn Fn() -> i64 + Send + Sync>,
    engines: Mutex<EngineMap>,
}
impl EmotionEngines {
    /// Bind the effective `emotion` block and the host clock.
    pub fn new(emotion: Value, clock: Arc<dyn Fn() -> i64 + Send + Sync>) -> Self {
        Self {
            emotion,
            clock,
            engines: Mutex::default(),
        }
    }
    pub(crate) fn engine(
        &self,
        binding: Binding,
    ) -> Result<Arc<Mutex<EmotionEngine>>, EngineError> {
        let mut engines = self.engines.lock().map_err(|_| StoreError::Corrupt)?;
        if let Some(engine) = engines.by_key.get(&binding).cloned() {
            // Least recently used order: a binding in use is never the next eviction.
            if let Some(position) = engines.order.iter().position(|key| *key == binding) {
                engines.order.remove(position);
            }
            engines.order.push_back(binding);
            return Ok(engine);
        }
        let engine = Arc::new(Mutex::new(emotion_engine(
            &self.emotion,
            self.clock.clone(),
        )?));
        while engines.order.len() >= MAX_EMOTION_ENGINES {
            if let Some(oldest) = engines.order.pop_front() {
                engines.by_key.remove(&oldest);
            }
        }
        engines.order.push_back(binding.clone());
        engines.by_key.insert(binding, engine.clone());
        Ok(engine)
    }
}
/// Caller-local emotion history, with the same MoodPool shared with native recall.
pub struct NativeCaptureClassifier {
    host: Arc<dyn HostServices>,
    config: Value,
    routes: Arc<dyn CaptureEmotionRoutes>,
    mood: Arc<EmotionalPool>,
    reminders: Arc<ReminderStore>,
    engines: Arc<EmotionEngines>,
}
impl NativeCaptureClassifier {
    /// Compose actual providers; no store writes or LLM calls occur during construction.
    pub fn new(
        host: Arc<dyn HostServices>,
        routes: Arc<dyn CaptureEmotionRoutes>,
        mood: Arc<EmotionalPool>,
        reminders: Arc<ReminderStore>,
    ) -> Result<Self, EngineError> {
        let raw = serde_json::to_value(host.config()).map_err(|_| StoreError::InvalidInput)?;
        let config = crate::config::effective_config(&raw).map_err(|_| StoreError::InvalidInput)?;
        let clock = host.clone();
        let engines = Arc::new(EmotionEngines::new(
            config["emotion"].clone(),
            Arc::new(move || clock.now_ms()),
        ));
        Ok(Self {
            host,
            config,
            routes,
            mood,
            reminders,
            engines,
        })
    }
    /// Use the process's per-owner emotion engines, so recall and capture share one context.
    #[must_use]
    pub fn with_engines(mut self, engines: Arc<EmotionEngines>) -> Self {
        self.engines = engines;
        self
    }
    fn binding(&self, turn: &TurnRecord, context: &RequestContext) -> Result<Binding, EngineError> {
        let before = self.host.workspace_dir(&turn.principal.agent_id)?;
        let checked = RequestContext::build(&turn.principal, &turn.agent, self.host.as_ref())?;
        if checked != *context
            || turn.agent_id != checked.agent_id
            || before != self.host.workspace_dir(&turn.principal.agent_id)?
        {
            return Err(StoreError::InvalidInput.into());
        }
        let directory = before
            .map(|path| TrustedDirectory::open(&path).map(|dir| dir.path().to_path_buf()))
            .transpose()?;
        Ok(Binding {
            agent: checked.agent_id.to_string(),
            owner: checked.owner_user_id,
            workspace: checked.workspace_key,
            directory,
        })
    }
    fn engine(&self, binding: Binding) -> Result<Arc<Mutex<EmotionEngine>>, EngineError> {
        self.engines.engine(binding)
    }
}
/// The pin's single `setEmotionConfig` routing, shared by capture and recall.
pub(crate) fn emotion_engine(
    emotion: &Value,
    clock: Arc<dyn Fn() -> i64 + Send + Sync>,
) -> Result<EmotionEngine, EngineError> {
    let config = json!({"tier2":{"enabled":emotion["t2"]["enabled"]!=false},"tier3":{"enabled":emotion["t3"]["enabled"]!=false,"timeoutMs":emotion["t3"]["timeoutMs"].as_f64().unwrap_or(4000.)},"escalationConfidence":emotion["t3"]["escalationConfidence"].as_f64().unwrap_or(0.85)});
    EmotionEngine::new(&to_json(&config)?, None, clock)
}
/// `resolveForceTier`: an explicit tier, or automatic routing.
pub(crate) fn forced_tier(emotion: &Value) -> Option<u8> {
    match emotion["tier"].as_str().unwrap_or("auto") {
        "t1" => Some(1),
        "t2" => Some(2),
        "t3" => Some(3),
        _ => None,
    }
}
impl CaptureClassifier for NativeCaptureClassifier {
    fn classify(
        &self,
        request: ClassificationRequest<'_>,
    ) -> Result<CaptureClassification, EngineError> {
        let ClassificationRequest {
            text: input,
            turn,
            context,
            now,
            cancel,
            ..
        } = request;
        cancel.check()?;
        let binding = self.binding(turn, context)?;
        // Read mood before a provider hop; foreign persisted state never authorizes an LLM call.
        let mood = self
            .mood
            .read(&turn.principal, &turn.agent, cancel, |state, now| {
                state.snapshot(now)
            })?;
        let emotion_config = &self.config["emotion"];
        let route = self
            .routes
            .bind(turn, cancel)?
            .map(|port| Arc::new(EmotionCompletion(port)) as Arc<dyn LlmPort>);
        let enabled = emotion_config["t3"]["enabled"] != false
            && (route.is_some() || emotion_config["t3"]["onlyWhenProviderAvailable"] == false);
        let tier = emotion_config["tier"].as_str().unwrap_or("auto");
        let deferred = emotion_config["t3"]["captureMode"] != "inline" && enabled && tier == "auto";
        let engine = self.engine(binding)?;
        let options = AnalysisOptions {
            force_tier: forced_tier(emotion_config),
            skip_tier3: deferred,
        };
        // The owner's engine (shared with recall) stays locked through analysis: its
        // previous-emotion context must advance in turn order. With the opt-in inline tier 3
        // (`emotion.t3.captureMode: "inline"`) this includes the bounded completion call, so
        // that owner's recall waits at most the tier-3 timeout; other owners are unaffected.
        let result = engine
            .lock()
            .map_err(|_| StoreError::Corrupt)?
            .analyze_with_completion(input, "user", options, cancel, route);
        cancel.check()?;
        let emotion = match result {
            Ok(score) => emotion_legacy::from_score(&score),
            Err(_) => emotion_legacy::infer_sync(&Tier1Classifier::new(&Json::Null)?, input, now)?,
        };
        self.binding(turn, context)?;
        let confident = numeric(get(&emotion, "confidence")).is_some_and(|n| {
            n.is_finite()
                && n >= emotion_config["t3"]["escalationConfidence"]
                    .as_f64()
                    .unwrap_or(0.85)
        });
        let minimum = emotion_config["t3"]
            .get("refineImportanceMin")
            .map(|v| dynamics::number(Some(&to_json(v).unwrap_or(Json::Null))))
            .filter(|n| n.is_finite() && *n >= 0.)
            .unwrap_or(0.9);
        let status = if deferred && (!confident || 0.5 >= minimum) {
            "pending_t3"
        } else {
            "final"
        };
        let category = categorize::categorize_memory_with_reason(input)?.category;
        let base = json!({"importance":0.5,"category":category,"emotionalIntensity":numeric(get(&emotion,"emotionalIntensity")).unwrap_or(0.),"emotionalDominant":text(get(&emotion,"emotionalDominant")).unwrap_or_else(||"neutral".into())});
        let options = json!({"intensityHalfLifeFactor":emotion_config["intensityHalfLifeFactor"].as_f64().unwrap_or(1.),"flashbulbEncodingEnabled":self.config["memoryDynamics"]["flashbulbEncoding"]==true});
        let encoded = dynamics::apply_dynamics_defaults(
            &to_json(&base)?,
            now as f64,
            &to_json(&self.config["recall"]["halfLifeDaysMap"])?,
            &to_json(&options)?,
        );
        Ok(CaptureClassification {
            category: category.into(),
            emotional_valence: emotion_legacy::serialize(&emotion),
            emotional_intensity: number(&encoded, "emotionalIntensity")?,
            emotional_dominant: text(get(&encoded, "emotionalDominant"))
                .ok_or(StoreError::InvalidInput)?,
            mood_context_at_capture: emotion_legacy::serialize(&mood),
            emotion_status: status.into(),
            dynamics: CaptureDynamics {
                memory_strength: number(&encoded, "memoryStrength")?,
                half_life_days: number(&encoded, "halfLifeDays")?,
                last_strengthened_at: number(&encoded, "lastStrengthenedAt")?,
                last_dynamics_at: number(&encoded, "lastDynamicsAt")?,
                memory_class: text(get(&encoded, "memoryClass")).ok_or(StoreError::InvalidInput)?,
                never_forget: number(&encoded, "neverForget")?,
                core_memory_score: number(&encoded, "coreMemoryScore")?,
                core_memory_reason: text(get(&encoded, "coreMemoryReason"))
                    .ok_or(StoreError::InvalidInput)?,
            },
        })
    }
    fn post_store(
        &self,
        turn: &TurnRecord,
        context: &RequestContext,
        _rows: &[MemoryRow],
        cancel: &Cancel,
    ) -> Result<(), EngineError> {
        self.post_store_inner(turn, context, None, cancel)
    }

    fn post_store_recoverable(
        &self,
        turn: &TurnRecord,
        context: &RequestContext,
        _rows: &[MemoryRow],
        journal: &mut dyn super::pipeline::CapturePostStore,
        _resuming: bool,
        cancel: &Cancel,
    ) -> Result<(), EngineError> {
        self.post_store_inner(turn, context, Some(journal), cancel)
    }
}
impl NativeCaptureClassifier {
    fn post_store_inner(
        &self,
        turn: &TurnRecord,
        context: &RequestContext,
        mut journal: Option<&mut dyn super::pipeline::CapturePostStore>,
        cancel: &Cancel,
    ) -> Result<(), EngineError> {
        cancel.check()?;
        self.binding(turn, context)?;
        let mut failure = None;
        for message in &turn.messages {
            if !matches!(message.role, MessageRole::User | MessageRole::Assistant)
                || message.content.encode_utf16().count() <= 20
            {
                continue;
            }
            if !super::speaker::media_ids(&JsString::from(message.content.as_str()))?.is_empty() {
                failure = Some(EngineError::NotAvailable {
                    reason: "speaker-media-authority-unavailable".into(),
                });
            }
        }
        // Original messages, not expanded rows: one reminder per source message.
        for (position, (message, text)) in super::pipeline::prepare::person_messages(turn)?
            .into_iter()
            .enumerate()
        {
            cancel.check()?;
            let result = if let Some(journal) = journal.as_deref_mut() {
                self.reminders.capture_recoverable(
                    super::reminder_store::ReminderInput {
                        text: &text,
                        role: "user",
                        enabled: self.config["reminders"]["autoExtract"] != false,
                        said_at: journal.said_at(message),
                        principal: &turn.principal,
                        agent: &turn.agent,
                    },
                    position,
                    journal,
                    cancel,
                )
            } else {
                self.reminders.capture(
                    &text,
                    "user",
                    self.config["reminders"]["autoExtract"] != false,
                    &turn.principal,
                    &turn.agent,
                    cancel,
                )
            };
            if let Err(error) = result {
                // RE-D156: a reminder refused for its content (out-of-range time, empty text,
                // an invalidated or foreign key match, a tombstone) drops only this reminder.
                if let super::failure::FailureClass::Terminal(_) = super::failure::classify(&error)
                {
                    crate::rpc::diagnostics::degraded("capture", "reminder-refused");
                    continue;
                }
                if journal.is_some() {
                    return Err(error);
                }
                failure.get_or_insert(error);
            }
        }
        cancel.check()?;
        failure.map_or(Ok(()), Err)
    }
}

fn to_json(value: &Value) -> Result<Json, EngineError> {
    parse_json(&value.to_string()).map_err(|_| StoreError::InvalidInput.into())
}
fn number(value: &Json, key: &str) -> Result<f64, EngineError> {
    numeric(get(value, key))
        .filter(|v| v.is_finite())
        .ok_or_else(|| StoreError::InvalidInput.into())
}
