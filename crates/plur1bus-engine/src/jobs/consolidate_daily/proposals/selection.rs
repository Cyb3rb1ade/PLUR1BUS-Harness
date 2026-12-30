//! Deterministic proposals within one proved owner partition.
use super::origins::Origins;
use crate::{
    capture::merge_policy::{line_feeds, one_type, protected, same_expiry, MergePolicy},
    contract::{Cancel, EngineError, MemoryRow},
    recall::score::normalize_epistemic_status,
    text::js::js_trim,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

const BATCH: usize = 50;
const SIMILARITY: f64 = 0.88;
/// The reason of the only hint a model is asked about: two statements of the person in one chat, of which one
/// is part of the other.
pub(super) const MERGE_CANDIDATE: &str = "compatible_but_not_merged";

pub(super) fn hash(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

/// By which cards are put together: the text without its case, the space around it and the kind of its line
/// ends.
pub(super) fn normalized(row: &MemoryRow) -> String {
    js_trim(&line_feeds(&row.text)).to_lowercase()
}

fn binding_key(row: &MemoryRow) -> (&str, &str, &str, &str) {
    (
        &row.scope,
        &row.agent_id,
        &row.workspace_key,
        &row.owner_user_id,
    )
}

pub(super) fn bindings(row: &MemoryRow) -> Value {
    json!({
        "scope":row.scope,"agentId":row.agent_id,
        "workspaceIdentity":row.workspace_key,"ownerUserId":row.owner_user_id
    })
}

pub(super) fn snapshot(row: &MemoryRow) -> Value {
    json!({
        "id":row.id,"textHash":hash(&row.text),"status":row.status,
        "epistemicStatus":normalize_epistemic_status(&row.epistemic_status),
        "epistemicStatusActor":row.epistemic_status_actor,
        "epistemicStatusReason":row.epistemic_status_reason,
        "previousEpistemicStatus":row.previous_epistemic_status,
        "epistemicStatusUpdatedAt":row.epistemic_status_updated_at,
        "validFrom":row.valid_from,"validUntil":row.valid_until,"aclBindings":bindings(row)
    })
}

fn disjoint(left: &MemoryRow, right: &MemoryRow) -> bool {
    let bound = |n: &serde_json::Number| n.as_f64().filter(|n| *n > 0.0);
    let different = |end, start| matches!((end,start), (Some(end),Some(start)) if end <= start);
    different(bound(&left.valid_until), bound(&right.valid_from))
        || different(bound(&right.valid_until), bound(&left.valid_from))
}

fn same_evidence(a: &MemoryRow, b: &MemoryRow) -> bool {
    a.epistemic_status == b.epistemic_status
        && a.epistemic_status_actor == b.epistemic_status_actor
        && a.epistemic_status_reason == b.epistemic_status_reason
        && a.previous_epistemic_status == b.previous_epistemic_status
        && a.epistemic_status_updated_at == b.epistemic_status_updated_at
}

/// What to propose about two cards that are near each other. Nothing about cards of two chats: none of them
/// is to say anything about the other (Ü57).
///
/// One can only go if it is the same card a second time: the same text, said in the same role in one chat,
/// and nothing it says is missing in the other ([`MergePolicy::Exact`]). A nearness of vectors is a hint and
/// no more.
fn action(
    keep: &MemoryRow,
    other: &MemoryRow,
    texts: [&str; 2],
    origins: &Origins,
) -> Result<Option<Value>, EngineError> {
    if origins.apart(keep, other) {
        return Ok(None);
    }
    let disjoint = disjoint(keep, other);
    let role = keep.source_message_role.as_str();
    let one_voice = role == other.source_message_role && origins.same(keep, other);
    let same = one_voice
        && matches!(role, "user" | "assistant")
        && !disjoint
        && same_evidence(keep, other)
        && origins.covers(keep, other)
        && MergePolicy::Exact.stands_for(keep, other)?;
    let (kind, reason) = if same {
        ("delete", "identical_duplicate")
    } else if !texts[0].contains(texts[1]) && !texts[1].contains(texts[0]) {
        ("mark_conflict", "contradictory_content")
    } else if disjoint {
        ("mark_redundant", "compatible_text_disjoint_validity_window")
    } else if !one_type(keep, other) {
        ("mark_redundant", "conflicting_critical_types")
    } else if protected(keep) || protected(other) {
        ("mark_redundant", "protection_mismatch")
    } else if !same_expiry(keep, other) {
        ("mark_redundant", "independent_lifetime")
    } else if !one_voice || role != "user" {
        ("mark_redundant", "compatible_text_unproved_origin")
    } else {
        ("mark_redundant", MERGE_CANDIDATE)
    };
    let mut value = json!({"type":kind,"id":other.id,"targetId":keep.id,"reason":reason,
        "aclBindings":bindings(keep),"expectedRows":[snapshot(other),snapshot(keep)]});
    if kind == "delete" {
        value["similarity"] = json!(1);
    }
    Ok(Some(value))
}

fn root(parents: &mut [usize], mut node: usize) -> usize {
    while node != parents[node] {
        parents[node] = parents[parents[node]];
        node = parents[node];
    }
    node
}

pub(super) fn cosine(a: &[f32], b: &[f32]) -> f64 {
    if a.len() != b.len() {
        return 0.0;
    }
    let (dot, aa, bb) = a
        .iter()
        .zip(b)
        .fold((0.0, 0.0, 0.0), |(dot, aa, bb), (&a, &b)| {
            let (a, b) = (f64::from(a), f64::from(b));
            (dot + a * b, aa + a * a, bb + b * b)
        });
    if aa > 0.0 && bb > 0.0 {
        dot / (aa * bb).sqrt()
    } else {
        0.0
    }
}

pub(super) fn actions(
    rows: &[MemoryRow],
    origins: &Origins,
    verified_vectors: bool,
    cancel: &Cancel,
) -> Result<Vec<Value>, EngineError> {
    let mut ordered: Vec<_> = rows.iter().collect();
    ordered.sort_by(|a, b| {
        b.created_at
            .as_f64()
            .unwrap_or_default()
            .total_cmp(&a.created_at.as_f64().unwrap_or_default())
            .then(a.id.cmp(&b.id))
    });
    let texts: Vec<_> = ordered.iter().map(|row| normalized(row)).collect();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut first = HashMap::new();
    for (index, (row, text)) in ordered.iter().zip(&texts).enumerate() {
        cancel.check()?;
        let key = (binding_key(row), text.as_str());
        let group = *first.entry(key).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[group].push(index);
    }
    let mut exact = vec![false; ordered.len()];
    let mut result = Vec::new();
    let propose = |keep: usize, other: usize, result: &mut Vec<Value>| {
        let texts = [texts[keep].as_str(), texts[other].as_str()];
        result.extend(action(ordered[keep], ordered[other], texts, origins)?);
        Ok::<_, EngineError>(())
    };
    for group in groups.iter().filter(|group| group.len() > 1) {
        // The newest card of each chat, which the others of its chat are held against. One of an unknown
        // chat is shown beside the first there is.
        let mut newest: Vec<usize> = Vec::new();
        for &index in group {
            exact[index] = true;
            let card = ordered[index];
            let mut known = newest.iter().copied();
            if let Some(keep) = known.find(|keep| origins.same(ordered[*keep], card)) {
                propose(keep, index, &mut result)?;
                continue;
            }
            let mut known = newest.iter().copied();
            if let Some(keep) = known.find(|keep| !origins.apart(ordered[*keep], card)) {
                propose(keep, index, &mut result)?;
            }
            if newest.is_empty() || origins.knows(card) {
                newest.push(index);
            }
        }
    }
    if verified_vectors {
        for start in (0..ordered.len()).step_by(BATCH) {
            cancel.check()?;
            let batch: Vec<_> = (start..(start + BATCH).min(ordered.len()))
                .filter(|&i| !exact[i])
                .collect();
            let mut parents: Vec<_> = (0..batch.len()).collect();
            for (i, &a) in batch.iter().enumerate() {
                for (j, &b) in batch.iter().enumerate().skip(i + 1) {
                    if binding_key(ordered[a]) == binding_key(ordered[b])
                        && !origins.apart(ordered[a], ordered[b])
                        && cosine(&ordered[a].vector, &ordered[b].vector) >= SIMILARITY
                    {
                        let (x, y) = (root(&mut parents, i), root(&mut parents, j));
                        parents[y] = x;
                    }
                }
            }
            let mut clusters = vec![Vec::new(); batch.len()];
            for (i, index) in batch.into_iter().enumerate() {
                clusters[root(&mut parents, i)].push(index);
            }
            let mut clusters: Vec<_> = clusters.into_iter().filter(|c| c.len() > 1).collect();
            clusters.sort_by_key(|c| c[0]);
            for cluster in &clusters {
                for &other in &cluster[1..] {
                    propose(cluster[0], other, &mut result)?;
                }
            }
        }
    }
    Ok(result)
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    reason = "synthetic fixture setup and custody assertions"
)]
mod tests {
    use super::*;
    use crate::capture::row_defaults::schema_defaults;

    #[test]
    fn exact_groups_cross_batches_and_preserve_temporal_and_owner_partitions() {
        let mut rows: Vec<_> = (0..=51)
            .map(|i| {
                let mut row = schema_defaults(vec![i as f32, 1.0]);
                row.id = uuid::Uuid::from_u128(i as u128 + 1).to_string();
                row.created_at = i.into();
                row.scope = "agent-private".into();
                row.text = format!("synthetic {i}");
                row.source_message_role = "user".into();
                row
            })
            .collect();
        rows[0].text = "Equivalent\r\ntext".into();
        rows[51].text = "Equivalent\ntext".into();
        let mut other = rows[51].clone();
        other.id = uuid::Uuid::from_u128(60).to_string();
        other.scope = "workspace".into();
        rows.push(other);
        let approved = actions(&rows, &Origins::default(), false, &Cancel::never()).unwrap();
        assert_eq!(approved.len(), 1);
        assert_eq!(approved[0]["type"], "delete");
        assert_eq!(approved[0]["id"], rows[0].id);
        // Written in another way it is no longer the same text, only a hint.
        rows[51].text = "  EQUIVALENT\ntext  ".into();
        rows[0].text = "Equivalent\ntext".into();
        let approved = actions(&rows, &Origins::default(), false, &Cancel::never()).unwrap();
        assert_eq!(approved.len(), 1);
        assert_eq!(approved[0]["type"], "mark_redundant");
        assert_eq!(approved[0]["reason"], MERGE_CANDIDATE);
        rows[0].valid_until = 50.into();
        rows[51].valid_from = 50.into();
        let approved = actions(&rows, &Origins::default(), false, &Cancel::never()).unwrap();
        assert_eq!(
            approved[0]["reason"],
            "compatible_text_disjoint_validity_window"
        );
    }

    #[test]
    fn similarity_needs_a_verified_space_and_recommends_review() {
        let mut a = schema_defaults(vec![1., 0.]);
        a.scope = "agent-private".into();
        a.id = "a".into();
        a.text = "The team works until nine".into();
        let mut b = a.clone();
        b.id = "b".into();
        b.text = "The team works until ten".into();
        let rows = [a, b];
        assert!(actions(&rows, &Origins::default(), false, &Cancel::never())
            .unwrap()
            .is_empty());
        let result = actions(&rows, &Origins::default(), true, &Cancel::never()).unwrap();
        assert_eq!(result[0]["type"], "mark_conflict");
        assert_eq!(result[0]["id"], "b");
    }

    #[test]
    fn vector_actions_respect_the_similarity_threshold_and_batch_boundary() {
        let direction = |cosine: f32| vec![cosine, (1.0 - cosine * cosine).sqrt()];
        let mut rows: Vec<_> = (0..=50)
            .map(|i| {
                let mut row = schema_defaults(vec![0.0, 0.0]);
                row.scope = "agent-private".into();
                row.id = format!("synthetic-{i}");
                row.created_at = i.into();
                row.text = format!("Synthetic observation {i}");
                row
            })
            .collect();
        rows[0].vector = vec![1.0, 0.0];
        rows[1].vector = direction(0.879);
        let cancel = Cancel::never();
        assert!(actions(&rows[..2], &Origins::default(), true, &cancel)
            .unwrap()
            .is_empty());
        rows[1].vector = direction(0.881);
        assert_eq!(
            actions(&rows[..2], &Origins::default(), true, &cancel)
                .unwrap()
                .len(),
            1
        );

        // The same pair is split across two 50-row batches after ordering.
        assert!(actions(&rows, &Origins::default(), true, &cancel)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn matching_text_with_different_evidence_stays_a_review_proposal() {
        let mut older = schema_defaults(vec![1.0]);
        older.id = "older".into();
        older.text = "Synthetic observation".into();
        older.source_message_role = "user".into();
        let mut newer = older.clone();
        newer.id = "newer".into();
        newer.created_at = 1.into();
        newer.epistemic_status_reason = "independent verification".into();

        let proposals = actions(
            &[older, newer],
            &Origins::default(),
            false,
            &Cancel::never(),
        )
        .unwrap();
        assert_eq!(proposals.len(), 1);
        assert_eq!(proposals[0]["type"], "mark_redundant");
        assert_eq!(proposals[0]["reason"], "compatible_but_not_merged");
        assert_eq!(proposals[0]["id"], "older");
        assert_eq!(proposals[0]["targetId"], "newer");
    }

    /// Two cards with one text, the newer one first.
    fn twins(edit: impl FnOnce(&mut MemoryRow)) -> [MemoryRow; 2] {
        let mut newer = schema_defaults(vec![1.0, 0.0]);
        newer.id = "newer".into();
        newer.scope = "agent-private".into();
        newer.created_at = 2.into();
        newer.text = "Synthetic observation".into();
        newer.source_message_role = "user".into();
        let mut older = newer.clone();
        older.id = "older".into();
        older.created_at = 1.into();
        edit(&mut older);
        [newer, older]
    }
    fn proposed(rows: &[MemoryRow], origins: &Origins) -> Vec<(String, String)> {
        let proposals = actions(rows, origins, true, &Cancel::never()).unwrap();
        let text = |value: &Value| value.as_str().unwrap().to_owned();
        let pair = |value: &Value| (text(&value["type"]), text(&value["reason"]));
        proposals.iter().map(pair).collect()
    }
    fn hint(reason: &str) -> Vec<(String, String)> {
        vec![("mark_redundant".into(), reason.into())]
    }

    #[test]
    fn only_the_same_card_a_second_time_may_go() {
        let origins = Origins::default();
        let same = vec![("delete".into(), "identical_duplicate".into())];
        assert_eq!(proposed(&twins(|_| {}), &origins), same);
        let mut said = twins(|_| {});
        for row in &mut said {
            row.source_message_role = "assistant".into();
        }
        assert_eq!(proposed(&said, &origins), same);
        type Edit = fn(&mut MemoryRow);
        let unproved = "compatible_text_unproved_origin";
        let cases: [(&str, Edit); 9] = [
            (unproved, |row| row.source_message_role = "assistant".into()),
            (unproved, |row| row.source_message_role = String::new()),
            (MERGE_CANDIDATE, |row| {
                row.source_url = "https://example.org/a".into()
            }),
            (MERGE_CANDIDATE, |row| {
                row.evidence_quote = "Somebody said so".into()
            }),
            (MERGE_CANDIDATE, |row| row.origin = "group".into()),
            (MERGE_CANDIDATE, |row| row.type_ = "person".into()),
            ("protection_mismatch", |row| {
                row.importance = serde_json::Number::from_f64(0.97).unwrap();
            }),
            ("independent_lifetime", |row| row.expires_at = 9_000.into()),
            ("compatible_text_disjoint_validity_window", |row| {
                row.valid_until = 5.into();
            }),
        ];
        for (reason, edit) in cases {
            let mut rows = twins(edit);
            rows[0].valid_from = rows[1].valid_until.clone();
            assert_eq!(proposed(&rows, &origins), hint(reason), "{reason}");
        }
        let mut rows = twins(|row| row.type_ = "person".into());
        rows[0].type_ = "gesundheit".into();
        assert_eq!(
            proposed(&rows, &origins),
            hint("conflicting_critical_types")
        );
        // The card that stays has all of it.
        let mut rows = twins(|_| {});
        rows[0].type_ = "person".into();
        rows[0].confirmed = true;
        assert_eq!(proposed(&rows, &origins), same);
        // A dictated type is not enough for a word a person gave.
        let mut rows = twins(|row| {
            row.type_ = "person".into();
            row.confirmed = true;
        });
        rows[0].type_ = "person".into();
        assert_eq!(proposed(&rows, &origins), hint(MERGE_CANDIDATE));
    }

    /// The cards of one chat are held against each other, and no card says anything about one of another chat.
    #[test]
    fn a_card_is_no_hint_about_one_of_another_chat() {
        const HERE: &str = "agent:agent:telegram:default:group:-1";
        const THERE: &str = "agent:agent:telegram:default:group:-2";
        let card = |id: &str, at: i64| {
            let mut row = twins(|_| {})[0].clone();
            row.id = id.into();
            row.created_at = at.into();
            row
        };
        let ids = |origins: &[(&str, &str)]| {
            let at = (1..).zip(origins);
            let rows = at.map(|(at, (id, _))| card(id, at)).collect::<Vec<_>>();
            let proposals = actions(&rows, &Origins::of(origins), true, &Cancel::never()).unwrap();
            let text = |value: &Value| value.as_str().unwrap().to_owned();
            let all = proposals.iter();
            all.map(|value| {
                format!(
                    "{} {} {}",
                    text(&value["type"]),
                    text(&value["id"]),
                    text(&value["targetId"])
                )
            })
            .collect::<Vec<_>>()
        };
        assert!(ids(&[("a", HERE), ("b", THERE)]).is_empty());
        let both = [("a", HERE), ("b", THERE), ("c", HERE), ("d", THERE)];
        assert_eq!(ids(&both), ["delete b d", "delete a c"]);
        // Nobody knows the chat of one: a hint beside the newest, and the others keep theirs.
        let one = [("a", HERE), ("b", HERE), ("c", "")];
        assert_eq!(ids(&one), ["mark_redundant b c", "delete a b"]);
        assert_eq!(ids(&[("a", ""), ("b", "")]), ["mark_redundant a b"]);
        // Near texts are no hint either.
        let mut rows = [card("a", 1), card("b", 2)];
        rows[0].text = "Synthetic observation at noon".into();
        let near = |chats: [&str; 2]| {
            let origins = Origins::of(&[("a", chats[0]), ("b", chats[1])]);
            proposed(&rows, &origins)
        };
        assert!(near([HERE, THERE]).is_empty());
        assert_eq!(near([HERE, HERE]), hint(MERGE_CANDIDATE));
        assert_eq!(near([HERE, ""]), hint("compatible_text_unproved_origin"));
    }
}
