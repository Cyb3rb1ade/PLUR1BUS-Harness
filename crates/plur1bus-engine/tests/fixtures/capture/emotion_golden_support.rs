// Shared by the capture integration suite and the unit tests that control the monotonic deadline.
#![allow(clippy::unwrap_used, clippy::panic)]

use super::engine::{
    capture::{
        emotion_engine::{AnalysisOptions, EmotionEngine},
        emotion_score,
    },
    contract::{self, Cancel, HostError, LlmParams, LlmPort, LlmResult},
    text::{
        js::JsString,
        json::{parse_json, write_json, TolerantJsonValue as Json},
    },
};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};

pub(super) const NOW: i64 = 1_710_000_000_000;

pub(super) fn fixture() -> Json {
    parse_json(include_str!("golden/emotion.json")).unwrap()
}
pub(super) fn get<'a>(value: &'a Json, key: &str) -> &'a Json {
    static NULL: Json = Json::Null;
    if let Json::Object(fields) = value {
        fields
            .iter()
            .rev()
            .find(|(name, _)| name == &JsString::from(key))
            .map_or(&NULL, |(_, value)| value)
    } else {
        &NULL
    }
}
pub(super) fn array(value: &Json) -> &[Json] {
    if let Json::Array(values) = value {
        values
    } else {
        &[]
    }
}
pub(super) fn string(value: &Json) -> String {
    if let Json::String(value) = value {
        value.to_utf8_lossy()
    } else {
        String::new()
    }
}
pub(super) fn js_string(value: &Json) -> JsString {
    if let Json::String(value) = value {
        value.clone()
    } else {
        JsString::from("")
    }
}

/// Tier 2 of the recorded engine gives every class a share. Since 7.29.5 one without a word in the
/// text has none, and a text without any such word is neutral. In the recording these are the
/// classes with the smallest share; what else it says stays as it is.
fn with_words_only(expected: &Json) -> Json {
    let zero = || parse_json("0").unwrap();
    let mut dict = parse_json(&string(get(expected, "dictLine"))).unwrap();
    if write_json(get(&dict, "tier_used")) != "2" {
        return expected.clone();
    }
    let shares: Vec<(JsString, f64)> = array(get(get(expected, "unrounded"), "labels"))
        .iter()
        .map(|pair| {
            let [label, share] = array(pair) else {
                panic!("a label and its share");
            };
            (js_string(label), write_json(share).parse().unwrap())
        })
        .collect();
    let least = shares.iter().map(|(_, share)| *share).fold(1., f64::min);
    let neutral = string(get(&dict, "primary_emotion")) == "neutral";
    let stays = |label: &JsString| match neutral {
        true => label == &JsString::from("neutral"),
        false => shares
            .iter()
            .any(|(of, share)| of == label && *share > least),
    };
    let share = |label: &JsString, share: &Json| match (stays(label), neutral) {
        (true, true) => parse_json("1").unwrap(),
        (true, false) => share.clone(),
        (false, _) => zero(),
    };
    let second = js_string(get(&dict, "secondary_emotion"));
    let Json::Object(fields) = &mut dict else {
        panic!("a score");
    };
    for (key, value) in fields {
        match (key.to_utf8_lossy().as_str(), value) {
            ("secondary_emotion", value) if !stays(&second) || neutral => *value = Json::Null,
            ("emotion_labels", Json::Object(labels)) => {
                for (label, value) in labels {
                    *value = share(label, value);
                }
            }
            _ => {}
        }
    }
    let mut adapted = expected.clone();
    let Json::Object(fields) = &mut adapted else {
        panic!("a recorded score");
    };
    for (key, value) in fields {
        match (key.to_utf8_lossy().as_str(), value) {
            ("dictLine", value) => *value = Json::String(write_json(&dict).as_str().into()),
            ("activeLine", value) => {
                let Json::Array(mut active) = parse_json(&string(value)).unwrap() else {
                    panic!("the active labels");
                };
                active.retain(|item| stays(&js_string(get(item, "label"))));
                for item in &mut active {
                    let label = js_string(get(item, "label"));
                    let Json::Object(fields) = item else {
                        panic!("an active label");
                    };
                    for (key, value) in fields {
                        if key == &JsString::from("intensity") {
                            *value = share(&label, value);
                        }
                    }
                }
                *value = Json::String(write_json(&Json::Array(active)).as_str().into());
            }
            ("unrounded", Json::Object(fields)) => {
                for (key, value) in fields {
                    if key != &JsString::from("labels") {
                        continue;
                    }
                    let labels = array(value).iter().map(|pair| {
                        let label = js_string(&array(pair)[0]);
                        let share = share(&label, &array(pair)[1]);
                        Json::Array(vec![Json::String(label), share])
                    });
                    *value = Json::Array(labels.collect());
                }
            }
            _ => {}
        }
    }
    adapted
}

pub(super) fn compare_score(score: &emotion_score::EmotionScore, expected: &Json, context: &str) {
    let expected = &with_words_only(expected);
    assert_eq!(
        score.to_dict_json().unwrap(),
        string(get(expected, "dictLine")),
        "{context}"
    );
    assert_eq!(
        score.vector_json(),
        string(get(expected, "vectorLine")),
        "{context}"
    );
    assert_eq!(
        Json::Bool(score.is_high_intensity()),
        *get(expected, "highIntensity"),
        "{context}"
    );
    assert_eq!(
        Json::Bool(score.is_ambivalent()),
        *get(expected, "ambivalent"),
        "{context}"
    );
    assert_eq!(
        score.effective_label(),
        string(get(expected, "effectiveLabel")),
        "{context}"
    );
    assert_eq!(
        score.active_emotions_json(),
        string(get(expected, "activeLine")),
        "{context}"
    );
    assert_eq!(
        write_json(&score.unrounded()),
        write_json(get(expected, "unrounded")),
        "{context}"
    );
}

struct RecordedEmotionCompletion {
    behavior: String,
    answers: serde_json::Value,
    calls: Arc<Mutex<Vec<(String, String)>>>,
    timing: Option<fn(&Cancel)>,
}
impl LlmPort for RecordedEmotionCompletion {
    fn complete(&self, params: LlmParams, cancel: &Cancel) -> Result<LlmResult, HostError> {
        #[derive(serde::Serialize)]
        struct Message<'a> {
            role: &'a contract::MessageRole,
            content: &'a str,
        }
        let messages = params
            .messages
            .iter()
            .map(|m| Message {
                role: &m.role,
                content: &m.content,
            })
            .collect::<Vec<_>>();
        let line = serde_json::to_string(&messages).unwrap();
        let hash = format!("{:x}", Sha256::digest(line.as_bytes()));
        self.calls
            .lock()
            .unwrap()
            .push((hash.clone(), line.clone()));
        assert!(
            params.model.is_none() && params.max_tokens.is_none() && params.temperature.is_none()
        );
        if self.behavior == "reject" {
            return Err(HostError::Failed);
        }
        if self.behavior == "cancel" {
            cancel.cancel();
            return Err(HostError::Failed);
        }
        let fixture = &self.answers[&hash];
        assert_eq!(fixture["promptLine"], line);
        if let Some(timing) = self.timing {
            timing(cancel);
        }
        Ok(LlmResult {
            text: fixture["answer"].as_str().unwrap().into(),
            model: None,
            usage: None,
        })
    }
}
pub(super) fn completion(
    behavior: &str,
    calls: Arc<Mutex<Vec<(String, String)>>>,
    timing: Option<fn(&Cancel)>,
) -> Arc<dyn LlmPort> {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("llm/emotion.json")).unwrap();
    Arc::new(RecordedEmotionCompletion {
        behavior: behavior.into(),
        answers: fixture["answers"].clone(),
        calls,
        timing,
    })
}

pub(super) const TIMED_CASES: [&str; 2] = ["timeout", "timeout-zero-immediate"];

pub(super) fn run_recorded_case(case: &Json, timing: Option<fn(&Cancel)>) {
    let name = string(get(case, "name"));
    assert_eq!(
        timing.is_some(),
        TIMED_CASES.contains(&name.as_str()),
        "{name}"
    );
    let calls = Arc::new(Mutex::new(Vec::new()));
    let provider = string(get(case, "provider"));
    let port = (!provider.is_empty()).then(|| completion(&provider, calls.clone(), timing));
    let mut engine = EmotionEngine::new(get(case, "config"), port, Arc::new(|| NOW)).unwrap();
    let force = if let Json::Number(n) = get(case, "forceTier") {
        n.parse().ok()
    } else {
        None
    };
    let caller = Cancel::never();
    let result = engine.analyze(
        &js_string(get(case, "text")),
        "user",
        AnalysisOptions {
            force_tier: force,
            skip_tier3: get(case, "skipTier3") == &Json::Bool(true),
        },
        &caller,
    );
    if timing.is_some() {
        assert!(
            caller.check().is_ok(),
            "{name}: child deadline must leave the caller active"
        );
    }
    if get(case, "rejected") == &Json::Bool(true) {
        assert!(result.is_err(), "{name}");
    } else {
        assert!(result.is_ok(), "{name}: {:?}", result.as_ref().err());
        let score = result.unwrap();
        compare_score(&score, get(case, "result"), &name);
        assert_eq!(
            engine.stats_json(),
            string(get(case, "statsLine")),
            "{name}"
        );
    }
    let expected = array(get(case, "calls"))
        .iter()
        .map(|c| (string(get(c, "hash")), string(get(c, "promptLine"))))
        .collect::<Vec<_>>();
    assert_eq!(*calls.lock().unwrap(), expected, "{name}");
}
