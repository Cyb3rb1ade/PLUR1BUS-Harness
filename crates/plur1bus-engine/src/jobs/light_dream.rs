//! Owner-bound Light Dream analysis, narrative, and idempotent diary publication.
//!
//! A run first finishes the dreams that an earlier one wrote and did not get into the diary and the
//! memory. Then it dreams of the messages that have no dream yet, conversation by conversation
//! (`neo/dream_sources.rs`). As long as no model answers they stay open.
use super::{
    content_guard, dream_diary, dream_memory,
    lance_scope::LanceScope,
    llm::{CompleteFor, JobCompletion, Purpose},
    prompts::{self, DreamMode, DreamMood},
    registry::{JobBody, JobContext, JobReport},
};
use crate::{
    capture::emotion_pool::EmotionalPool,
    contract::{
        Cancel, EngineError, HostServices, JobName, JobOutcome, JobTrigger, LlmPort, StoreError,
    },
    jobs::authority::JobAuthority,
    neo::{
        acl::Visibility,
        capture_journal::CaptureJournal,
        dream_sources::{self, LightSource},
    },
    text::{
        js::{js_trim, JsString},
        json::write_json,
    },
};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

/// What a run may take.
const BUDGET: Duration = Duration::from_secs(120);
/// How many dreams it makes at most.
const MAX_DREAMS: u32 = 8;

pub(crate) struct LightDream {
    pub scope: Arc<LanceScope>,
    pub root: PathBuf,
    pub mood: Arc<EmotionalPool>,
    pub completion: Option<Arc<CompleteFor>>,
    pub memory: dream_memory::DreamMemory,
}

impl JobBody for LightDream {
    fn name(&self) -> JobName {
        JobName::LightDream
    }

    fn run(&self, context: &JobContext, cancel: &Cancel) -> Result<JobReport, EngineError> {
        let started = Instant::now();
        let cancel = &cancel.limited_to(started + BUDGET);
        if !matches!(context.trigger, JobTrigger::Harness | JobTrigger::Manual) {
            return Ok(report(JobOutcome::Skipped, "unsupported_trigger"));
        }
        let authority = context.authority()?;
        let (principal, agent) = authority.caller();
        let _operation = self.scope.operations.enter(principal, agent)?;
        let host = self.scope.operations.host_handle();
        let raw = serde_json::to_value(host.config()).map_err(|_| StoreError::Corrupt)?;
        if raw["neo"]["enabled"] == false {
            return Ok(report(JobOutcome::Skipped, "neo_disabled"));
        }
        if raw["merging"]["enabled"] == false {
            return Ok(report(JobOutcome::Skipped, "no_llm_config"));
        }
        if let Some(skip) = self.scope.check_publishing(authority, cancel)? {
            return Ok(skip);
        }
        let check = || {
            if self.scope.check(authority, cancel)?.is_some()
                || serde_json::to_value(host.config()).map_err(|_| StoreError::Corrupt)? != raw
            {
                return Err(StoreError::Unavailable.into());
            }
            Ok(())
        };
        let journal =
            match CaptureJournal::open(&self.root, host.clone(), self.scope.policy.clone()) {
                Ok(journal) => journal,
                Err(StoreError::Io {
                    kind: std::io::ErrorKind::NotFound,
                }) => return Ok(report(JobOutcome::Skipped, "no_turns")),
                Err(error) => return Err(error.into()),
            };
        let settled = |key: &str| -> Result<bool, EngineError> {
            Ok(context.has_completed_key(key)? || context.is_abandoned_key(key)?)
        };
        let work = dream_sources::light(
            &journal,
            authority,
            context.now_ms,
            cancel,
            &check,
            &settled,
        )?;
        for record in &work.lost {
            dream_diary::take_out(host.as_ref(), &told(record), cancel)?;
        }
        if work.written.is_empty() && work.open.is_empty() {
            let reason = match (work.given_up, work.told) {
                (true, _) => "already_abandoned",
                (false, true) => "already_completed",
                (false, false) => "no_turns",
            };
            return Ok(report(JobOutcome::Skipped, reason));
        }
        context.disable_diary()?;
        if raw["dreaming"]["narrative"]["enabled"] == false {
            return Ok(report(JobOutcome::Skipped, "narrative_disabled"));
        }
        let request = authority.request();
        let run = Run {
            job: self,
            context,
            authority,
            journal: &journal,
            host: host.as_ref(),
            config: &raw,
            timezone: raw["timezone"]
                .as_str()
                .and_then(|name| name.parse().ok())
                .or_else(|| crate::rpc::engine::host_timezone().parse().ok())
                .unwrap_or(chrono_tz::UTC),
            visibility: Visibility {
                scope: "agent_private".into(),
                agent_id: request.agent_id.to_string(),
                workspace_identity: request.workspace_key.clone(),
                owner_user_id: request.owner_user_id.clone(),
            },
            cancel,
            check: &check,
        };
        let mut counts = Counts::default();
        for record in &work.written {
            run.finish(record, false, &mut counts)?;
        }
        if work.open.is_empty() {
            return Ok(JobReport::completed());
        }
        let no_feature_settings = Value::Null;
        let route = |feature| {
            JobCompletion::resolve(
                authority,
                self.completion.as_deref(),
                host.clone(),
                &raw,
                feature,
                &no_feature_settings,
            )
        };
        let (Some(insights), Some(narrative)) =
            (route("conversation-insights"), route("dream-narrative"))
        else {
            return Ok(report(JobOutcome::Skipped, "no_llm_config"));
        };
        let mut waiting: VecDeque<_> = work.open.iter().collect();
        let (mut dreams, mut tries) = (0, 0);
        let (mut silent, mut refused, mut away) = (None, None, None);
        while let Some(source) = waiting.pop_front() {
            // Enough time for two more as long as those before.
            let enough = tries == 0 || started.elapsed() * (tries + 2) <= BUDGET * tries;
            if dreams == MAX_DREAMS || !enough {
                waiting.push_front(source);
                break;
            }
            tries += 1;
            match run.dream(source, &insights, &narrative, &mut counts)? {
                Dreamt::Told => dreams += 1,
                // Twice, and it is the model and not what was said.
                Dreamt::Rejected if refused.is_some() => break,
                Dreamt::Rejected => refused = Some((source, "dream_content_rejected")),
                Dreamt::Unanswered(reason) => match silent {
                    // Once more after the others: the first call may have woken the model.
                    None if !waiting.is_empty() => {
                        silent = Some((source, reason));
                        waiting.push_back(source);
                    }
                    Some((first, _))
                        if dreams > 0 && refused.is_none() && std::ptr::eq(first, source) =>
                    {
                        refused = Some((source, "dream_unanswered"));
                    }
                    _ => {
                        away = Some(reason);
                        break;
                    }
                },
            }
        }
        let reason = if let Some((source, reason)) = refused {
            // Only this one counts as an attempt. The registry gives it up after the third.
            context.note_pending_key(&source.key)?;
            reason
        } else if let Some(reason) = away {
            reason
        } else if waiting.is_empty() {
            return Ok(JobReport::completed());
        } else {
            silent.map_or("more_to_dream", |(_, reason)| reason)
        };
        Ok(report(JobOutcome::Incomplete, reason))
    }
}

/// What became of the messages of one dream.
enum Dreamt {
    Told,
    /// The model wrote nothing that may stay.
    Rejected,
    /// It did not answer.
    Unanswered(&'static str),
}

/// Over all dreams of a run.
#[derive(Default)]
struct Counts {
    dreams: usize,
    turns: usize,
    insights: usize,
    stored: usize,
}

/// What the dreams of a run have in common.
struct Run<'a> {
    job: &'a LightDream,
    context: &'a JobContext,
    authority: &'a JobAuthority,
    journal: &'a CaptureJournal,
    host: &'a dyn HostServices,
    config: &'a Value,
    timezone: chrono_tz::Tz,
    visibility: Visibility,
    cancel: &'a Cancel,
    check: &'a dyn Fn() -> Result<(), EngineError>,
}

impl Run<'_> {
    fn settings(&self) -> &Value {
        &self.config["dreaming"]["narrative"]
    }

    fn write_diary(&self, record: &Value) -> Result<(), EngineError> {
        let enabled = self.settings()["diary"] != false;
        if enabled {
            let result = dream_diary::append(
                self.authority,
                self.host,
                self.job.scope.policy.as_ref(),
                &dream_diary::Entry {
                    run_key: record["id"].as_str().ok_or(StoreError::Corrupt)?,
                    narrative: record["narrative"].as_str().ok_or(StoreError::Corrupt)?,
                    at_ms: record["atMs"].as_i64().ok_or(StoreError::Corrupt)?,
                    timezone: self.timezone,
                    sources: &self.visibility,
                },
                self.cancel,
            )?;
            if result == dream_diary::Publication::Written {
                self.host.emit(
                    "dream.completed",
                    json!({"agentId":self.context.agent,"mode":"light"}),
                );
            }
        }
        self.context
            .note_diary(enabled, (!enabled).then_some("diary_disabled"))
    }

    /// Into the journal, the diary and the memory. Each of them knows what it has already, so a
    /// dream that was left in between is finished without being there twice.
    fn finish(&self, record: &Value, new: bool, counts: &mut Counts) -> Result<(), EngineError> {
        let key = record["id"].as_str().ok_or(StoreError::Corrupt)?;
        dream_sources::with_light(
            self.journal,
            self.authority,
            record,
            new,
            self.cancel,
            self.check,
            || self.write_diary(record),
        )?;
        let stands = || {
            dream_sources::light_stands(
                self.journal,
                self.authority,
                record,
                self.cancel,
                self.check,
            )
        };
        let stored = (self.settings()["storeAsMemory"] != false).then(|| {
            self.job.memory.publish(
                &self.job.scope,
                self.authority,
                &self.visibility,
                record,
                self.cancel,
                &|| {
                    (self.check)()?;
                    if stands()? {
                        Ok(())
                    } else {
                        Err(StoreError::Unavailable.into())
                    }
                },
            )
        });
        // The entry in the diary was written first. A message that was forgotten since did
        // not know this dream: there is no card of it then, and there must be no entry.
        if !stands()? {
            dream_diary::take_out(self.host, &told(record), self.cancel)?;
        }
        if let Some(stored) = stored.transpose()? {
            counts.stored += usize::from(stored);
            self.context
                .note_count("dreamMemoriesStored", counts.stored)?;
        }
        let length = |name: &str| record[name].as_array().map(Vec::len);
        counts.dreams += 1;
        counts.turns += length("sourceTurnIds").ok_or(StoreError::Corrupt)?;
        counts.insights += length("insights").ok_or(StoreError::Corrupt)?;
        self.context.note_count("dreams", counts.dreams)?;
        self.context.note_count("turns", counts.turns)?;
        self.context.note_count("insights", counts.insights)?;
        self.context.mark_completed_key(key)
    }

    fn dream(
        &self,
        source: &LightSource,
        insights_route: &JobCompletion<'_>,
        narrative_route: &JobCompletion<'_>,
        counts: &mut Counts,
    ) -> Result<Dreamt, EngineError> {
        let (cancel, context, settings) = (self.cancel, self.context, self.settings());
        let (principal, agent) = self.authority.caller();
        (self.check)()?;
        let prompt = prompts::conversation_insights(&source.turns);
        let params = Purpose::ConversationInsights.params(&prompt.text, None);
        let answer = insights_route.complete(params, cancel);
        cancel.check()?;
        let Ok(answer) = answer else {
            return Ok(Dreamt::Unanswered("insights_unavailable"));
        };
        let insights = insights(&answer.text);
        let (mood, mood_intensity) = self
            .job
            .mood
            .read(principal, agent, cancel, |state, now| {
                let mood = state.describe(now)?;
                Ok((mood, state.dream_intensity()))
            })
            .ok()
            .and_then(|(mood, intensity)| {
                serde_json::from_str::<Value>(&write_json(&mood))
                    .ok()
                    .map(|mood| (mood, intensity))
            })
            .unwrap_or_default();
        let nuances: Vec<_> = mood["nuances"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .take(5)
            .collect();
        let mood_fields = mood.is_object().then(|| DreamMood {
            label: mood["label"].as_str().unwrap_or("ausgeglichen"),
            dominant: mood["dominant"].as_str().unwrap_or("neutral"),
            intensity: mood["intensity"].as_str().unwrap_or("niedrig"),
            trend: mood["trend"].as_str().unwrap_or("stabil"),
            nuances: &nuances,
        });
        let mut material: Vec<_> = insights
            .iter()
            .map(|value| JsString::from(value.as_str()))
            .collect();
        material.extend(
            source
                .turns
                .iter()
                .skip(source.turns.len().saturating_sub(4))
                .map(|(_, text)| text.utf16_slice(0, 200)),
        );
        let prompt = prompts::dream_narrative(
            DreamMode::Light,
            mood_fields.as_ref(),
            self.config["emotion"]["temperaments"][context.agent.as_str()]["preset"].as_str(),
            &material,
            None,
        );
        let mut params = Purpose::LightNarrative.params(&prompt.text, None);
        if let Some(temperature) = settings["temperature"].as_number() {
            params.temperature = Some(temperature.clone());
        }
        (self.check)()?;
        let result = narrative_route.complete(params, cancel);
        cancel.check()?;
        let Ok(result) = result else {
            return Ok(Dreamt::Unanswered("narrative_unavailable"));
        };
        let narrative = clean(&result.text);
        if content_guard::dream_text(&narrative, 40, 1200).is_err() {
            return Ok(Dreamt::Rejected);
        }
        let created = chrono::DateTime::from_timestamp_millis(context.now_ms)
            .ok_or(StoreError::InvalidInput)?
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let (dream_intensity, dream_importance) =
            dream_memory::weight(mood_intensity, None, settings["importanceMax"].as_f64());
        let record = json!({
            "id":source.key, "type":"light_dream", "scope":self.visibility.scope,
            "agentId":self.visibility.agent_id,"workspaceKey":self.visibility.workspace_identity,
            "ownerUserId":self.visibility.owner_user_id,"visibility":self.visibility,
            "createdAt":created,"atMs":context.now_ms,"turnCount":source.turns.len(),
            "sourceTurnIds":source.turn_ids,"sourceFromMs":source.from_ms,
            "insights":insights,"narrative":narrative,"moodLabel":mood["label"],
            "moodEmoji":mood["emoji"],"moodDominant":mood["dominant"],
            "dreamIntensity":dream_intensity,"dreamImportance":dream_importance,
        });
        self.finish(&record, true, counts)?;
        Ok(Dreamt::Told)
    }
}

fn insights(raw: &str) -> Vec<String> {
    if let Ok(value) = serde_json::from_str::<Value>(raw) {
        return value
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|line| line.encode_utf16().count() > 10)
            .take(3)
            .map(str::to_owned)
            .collect();
    }
    static MARKER: OnceLock<Option<regex::Regex>> = OnceLock::new();
    let marker = MARKER.get_or_init(|| regex::Regex::new(r"^\s*[-*•0-9]+[.)]?\s*").ok());
    raw.lines()
        .filter_map(|line| {
            let line = marker
                .as_ref()
                .map_or_else(|| line.into(), |marker| marker.replace(line, ""));
            let line = js_trim(&line);
            (11..300)
                .contains(&line.encode_utf16().count())
                .then(|| line.to_owned())
        })
        .take(3)
        .collect()
}

pub(super) fn clean(raw: &str) -> String {
    let mut raw = js_trim(raw);
    if let Some(fence) = raw.strip_prefix("```") {
        raw = fence
            .trim_start_matches(|c: char| c.is_ascii_lowercase())
            .trim_start();
    }
    raw = js_trim(raw.strip_suffix("```").unwrap_or(raw));
    let raw = raw.strip_prefix(['"', '„']).unwrap_or(raw);
    let raw = raw.strip_suffix(['"', '“']).unwrap_or(raw);
    js_trim(raw).to_owned()
}

/// What the record of a light dream says that its entry does.
fn told(record: &Value) -> Vec<dream_diary::Told> {
    let text = |name: &str| record[name].as_str().unwrap_or_default().to_owned();
    vec![dream_diary::Told {
        light: true,
        run_key: text("id"),
        narrative: text("narrative"),
        at_ms: record["atMs"].as_i64().unwrap_or_default(),
        agent: text("agentId"),
        owner: text("ownerUserId"),
    }]
}

fn report(outcome: JobOutcome, reason: &str) -> JobReport {
    JobReport {
        outcome,
        reason: Some(reason.into()),
    }
}
