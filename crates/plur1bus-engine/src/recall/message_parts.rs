//! A message that is shown whole stands for its parts (Ü114).
//!
//! Capture stores a long message as a whole and in parts, so that a question also finds a single passage of
//! it. Side by side in one answer the parts only repeat what the whole says.

use crate::contract::MemoryRow;
use serde_json::{json, Value};

/// Private field of a hit: the turn its card is from, and the message it is a part of.
const MARK: &str = "_message";

/// Note on a hit which message its card is from.
pub(super) fn mark(row: &MemoryRow, hit: &mut Value) {
    if !row.source_turn_id.is_empty() {
        hit[MARK] = json!([row.source_turn_id, row.chunk_group_id]);
    }
}

/// Whether `part` was cut from the message in `whole`. A turn has several messages under one id, so the
/// text has to be in it as well.
pub(super) fn is_whole_of(whole: &Value, part: &Value) -> bool {
    let turn = |hit: &Value| hit[MARK][0].as_str().map(str::to_owned);
    let cut = |hit: &Value| hit[MARK][1].as_str().is_some_and(|group| !group.is_empty());
    let text = |hit: &Value| hit["entry"]["text"].as_str().unwrap_or_default().to_owned();
    cut(part)
        && !cut(whole)
        && turn(whole).is_some_and(|whole| turn(part) == Some(whole))
        && says(&text(whole), &text(part))
}

/// The whole message takes the place of its part, and with it what the search found out about the part.
pub(super) fn take_over(whole: &mut Value, part: &Value) {
    for score in ["score", "rerankScore"] {
        if part[score].is_number() {
            whole[score] = part[score].clone();
        }
    }
    if whole["source"] == "graph" {
        whole["source"] = part["source"].clone();
    }
}

/// Whether `text` stands in `shown` already, word for word. Capture joins the lines of a part and takes the
/// marks of a list away, so neither counts.
pub(super) fn says(shown: &str, text: &str) -> bool {
    let words = |text: &str| {
        let words = text.split('\n').map(without_mark);
        let words = words.flat_map(str::split_whitespace).collect::<Vec<_>>();
        format!(" {} ", words.join(" "))
    };
    let text = words(text);
    !text.trim().is_empty() && words(shown).contains(&text)
}

/// A line without the `-`, `*`, `•`, `1.` or `1)` that makes it an item of a list.
fn without_mark(line: &str) -> &str {
    let line = line.trim_start();
    let number = line.trim_start_matches(|c: char| c.is_ascii_digit());
    let rest = if number.len() < line.len() {
        number.strip_prefix(['.', ')'])
    } else {
        line.strip_prefix(['-', '*', '•'])
    };
    rest.filter(|rest| rest.starts_with(char::is_whitespace))
        .unwrap_or(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(turn: &str, group: &str, text: &str) -> Value {
        json!({"entry":{"text":text},"_message":[turn, group]})
    }

    #[test]
    fn only_the_message_a_part_was_cut_from_covers_it() {
        let whole = hit("t1", "", "The pump leaks.\n\nThe valve is new.");
        let part = hit("t1", "g1", "The valve is new.");
        assert!(is_whole_of(&whole, &part));
        for (whole, part) in [
            // The question of the same turn, another turn, two parts, and the other way round.
            (&hit("t1", "", "What about the valve?"), &part),
            (&hit("t2", "", "The pump leaks. The valve is new."), &part),
            (&hit("t1", "g1", "The valve is new."), &part),
            (&part, &whole),
            // Cards nobody knows the turn of.
            (&json!({"entry":{"text":"The valve is new."}}), &part),
            (&whole, &json!({"entry":{"text":"The valve is new."}})),
        ] {
            assert!(!is_whole_of(whole, part), "{whole} / {part}");
        }
        assert!(!says("The pumpkin", "pump") && !says("The pump", " "));
    }

    /// Whatever way capture cuts a message, the whole covers each of the parts.
    #[test]
    fn a_whole_message_covers_what_capture_cuts_from_it() {
        let many = (1..60).map(|n| format!("{n}. Punkt {n}\n"));
        for message in [
            "Einkauf:\n- Milch\n- Brot und Butter\n  * zwei Eier\n- Tee\n\nBis Freitag.",
            "# Pumpe\nSie leckt.\nSeit Montag.\n\n## Ventil\nEs ist neu. Und dicht.",
            "Der erste Absatz.\n\nDer zweite  Absatz. Er hat zwei Sätze.\n\nEnde. Gut.",
            "Eins ist da. Zwei auch. Drei fehlt. Am 3. Mai kam vier. Fünf! Sechs? Sieben… Acht.",
            &many.collect::<String>(),
        ] {
            let limits = crate::capture::chunking::ChunkLimits::default();
            let plan = crate::capture::chunking::plan_chunks(&message.into(), limits);
            assert!(plan.parts.len() > 1, "{message}");
            for part in plan.parts {
                let part = part.to_utf8_lossy();
                assert!(says(message, &part), "{part:?} of {message:?}");
            }
        }
    }
}
