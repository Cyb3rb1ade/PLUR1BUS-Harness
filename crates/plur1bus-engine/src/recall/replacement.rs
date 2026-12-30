//! Which of two shown cards replaced the other (Ü48, Ü70, `recall.relativeFreshness`).
//!
//! The newer one says `newer-than`, the older one `superseded-by`, each with the ID of the other. That takes a
//! relation somebody wrote down: the predecessor a version names, or the successor a card names. A later
//! date alone is none, and a relation the dates speak against is not told.

use super::memory_context::PromptItem;
use super::render_value::{number, text, truthy};
use serde_json::{json, Value};

/// The fields the renderer reads. No card brings them along.
pub(super) const NEWER_THAN: &str = "newerThan";
pub(super) const REPLACED_BY: &str = "replacedBy";

pub(super) fn mark(items: &mut [PromptItem]) {
    let find = |items: &[PromptItem], id: &Value| {
        let known = truthy(id).then(|| items.iter().position(|item| item.fields["id"] == *id));
        known.flatten()
    };
    let mut pairs = Vec::new();
    for at in 0..items.len() {
        let fields = &items[at].fields;
        // A successor may have been chosen among two that contradict each other, so it has to be the later one.
        // A predecessor is one, unless it is later.
        for (older, newer, equal) in [
            (find(items, &fields["previousVersion"]), Some(at), true),
            (Some(at), find(items, &fields["supersededBy"]), false),
        ] {
            let (Some(older), Some(newer)) = (older, newer) else {
                continue;
            };
            let (before, after) = (written(&items[older].fields), written(&items[newer].fields));
            if older != newer && (before < after || equal && before == after) {
                pairs.push((older, newer));
            }
        }
    }
    for (older, newer) in pairs {
        items[newer].fields[NEWER_THAN] = json!(text(&items[older].fields["id"]));
        // A card that is stored as replaced says so already.
        if !matches!(
            items[older].fields["status"].as_str(),
            Some("superseded" | "superseded-in-context")
        ) {
            items[older].fields[REPLACED_BY] = json!(text(&items[newer].fields["id"]));
        }
    }
}

/// When this version was written. Zero where nobody knows.
fn written(fields: &Value) -> f64 {
    [&fields["versionCreatedAt"], &fields["createdAt"]]
        .into_iter()
        .map(number)
        .find(|at| at.is_finite() && *at > 0.0)
        .unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marks(cards: &[Value]) -> Vec<(Value, Value)> {
        let mut items = cards.iter().map(PromptItem::from_value).collect::<Vec<_>>();
        mark(&mut items);
        let of = |item: &PromptItem| {
            (
                item.fields[NEWER_THAN].clone(),
                item.fields[REPLACED_BY].clone(),
            )
        };
        items.iter().map(of).collect()
    }

    #[test]
    fn both_ends_of_a_relation_say_so() {
        let old = json!({"id":"old","createdAt":10});
        let new = json!({"id":"new","createdAt":20,"previousVersion":"old"});
        assert_eq!(
            marks(&[new.clone(), old.clone()]),
            [(json!("old"), Value::Null), (Value::Null, json!("new"))]
        );
        let old = json!({"id":"old","createdAt":10,"supersededBy":"new"});
        let new = json!({"id":"new","createdAt":20});
        assert_eq!(
            marks(&[old, new.clone()]),
            [(Value::Null, json!("new")), (json!("old"), Value::Null)]
        );
        let old = json!({"id":"old","createdAt":10,"supersededBy":"new","status":"superseded"});
        assert_eq!(
            marks(&[old, new]),
            [(Value::Null, Value::Null), (json!("old"), Value::Null)]
        );
    }

    #[test]
    fn a_date_alone_or_against_the_relation_marks_nothing() {
        let none = |cards: &[Value]| {
            let marks = marks(cards);
            assert!(
                marks.iter().all(|(a, b)| a.is_null() && b.is_null()),
                "{marks:?}"
            );
        };
        // The same chat, one day later.
        none(&[
            json!({"id":"a","createdAt":10}),
            json!({"id":"b","createdAt":86_400_010}),
        ]);
        // The other one is not shown.
        none(&[json!({"id":"a","createdAt":10,"supersededBy":"gone","previousVersion":"lost"})]);
        // The winner of a contradiction can be the older one.
        none(&[
            json!({"id":"a","createdAt":20,"supersededBy":"b"}),
            json!({"id":"b","createdAt":10}),
        ]);
        none(&[
            json!({"id":"a","createdAt":10,"previousVersion":"b"}),
            json!({"id":"b","createdAt":20}),
        ]);
        none(&[json!({"id":"a","createdAt":10,"supersededBy":"a","previousVersion":"a"})]);
        none(&[
            json!({"createdAt":10,"supersededBy":""}),
            json!({"id":"","createdAt":20}),
        ]);
    }

    #[test]
    fn a_version_counts_from_when_it_was_written() {
        let old = json!({"id":"old","createdAt":10,"versionCreatedAt":10});
        let new = json!({"id":"new","createdAt":10,"versionCreatedAt":30,"previousVersion":"old"});
        assert_eq!(marks(&[old, new])[1].0, "old");
    }
}
