//! The reminders recall puts into a prompt, taken out again before a message is read for a request.
use crate::{
    contract::EngineError,
    text::js::{self, JsString},
};

/// Remove injected reminder nudges before a message is read.
pub fn strip_nudge(input: &JsString) -> Result<JsString, EngineError> {
    let nudge = js::js_ascii_regex(r"<reminder-nudge>[\s\S]*?</reminder-nudge>", "gi");
    let nudge = nudge.map_err(|_| EngineError::Invalid {
        field: "reminder".into(),
        message: "invalid reminder projection".into(),
    })?;
    let value = input.to_utf8_lossy();
    let mut result = Vec::new();
    let mut end = 0;
    for found in nudge.find_iter(&value) {
        let start = js::utf16_len(&value[..found.start()]);
        result.extend_from_slice(&input.as_utf16_units()[end..start]);
        result.push(u16::from(b' '));
        end = js::utf16_len(&value[..found.end()]);
    }
    result.extend_from_slice(&input.as_utf16_units()[end..]);
    Ok(JsString::from_utf16_units(result))
}
