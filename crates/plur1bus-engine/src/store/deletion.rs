//! One deletion as the registry tells of it, and which cards go with it.
use super::{
    adopted, blocking, content_fingerprint, dreams, property, string, tombstone_blocks_capture,
    without_speaker, TombstoneContext,
};
use crate::text::json::TolerantJsonValue;
use std::collections::{BTreeSet, HashMap};

/// The cards that the deleted one replaced or was merged from. The plugin writes the same field.
const EARLIER: &str = "previousVersions";
/// The cards with the same words that were there when this one was forgotten, and stayed.
const KEPT: &str = "sameText";

fn ids<'a>(row: &'a TolerantJsonValue, key: &str) -> Option<impl Iterator<Item = String> + 'a> {
    match property(row, "refs").and_then(|refs| property(refs, key)) {
        Some(TolerantJsonValue::Array(ids)) => Some(ids.iter().filter_map(|id| match id {
            TolerantJsonValue::String(id) => Some(id.to_utf8_lossy()),
            _ => None,
        })),
        _ => None,
    }
}

fn earlier(row: &TolerantJsonValue) -> impl Iterator<Item = String> + '_ {
    let last = string(row, "previousVersion").filter(|id| !id.is_empty());
    last.into_iter()
        .chain(ids(row, EARLIER).into_iter().flatten())
}

/// The cards that nobody may read any more because of this record, apart from the deleted one: the dreams
/// that told of it, and the ones it replaced or was merged from.
pub(super) fn along(row: &TolerantJsonValue) -> impl Iterator<Item = String> + '_ {
    dreams(row).chain(earlier(row))
}

/// What a tombstone says of other cards, for its `refs`: the ones the deleted card replaced or was merged
/// from, and the ones with the same words that stay, if somebody looked for them.
pub(crate) fn refs(earlier: &[&str], kept: Option<Vec<String>>) -> serde_json::Value {
    let mut refs = serde_json::json!({});
    if !earlier.is_empty() {
        refs[EARLIER] = earlier.into();
    }
    if let Some(kept) = kept {
        refs[KEPT] = kept.into();
    }
    refs
}

/// A deletion that is done, or that was begun and not given up, with all its records say.
pub(crate) struct Deletion {
    record: TolerantJsonValue,
    /// The deleted card.
    pub(crate) cards: BTreeSet<String>,
    /// The cards it replaced or was merged from.
    pub(crate) earlier: BTreeSet<String>,
    /// `None` where no record says which cards with the same words stayed: older versions did not.
    kept: Option<BTreeSet<String>>,
}

impl Deletion {
    /// Every deletion of a registry.
    pub(crate) fn all(rows: &[TolerantJsonValue]) -> Vec<Self> {
        let mut places = HashMap::new();
        let mut all: Vec<Self> = Vec::new();
        for (deletion, row) in blocking(rows) {
            let place = *places.entry(deletion).or_insert(all.len());
            if place == all.len() {
                all.push(Self {
                    record: row.clone(),
                    cards: BTreeSet::new(),
                    earlier: BTreeSet::new(),
                    kept: None,
                });
            }
            let deletion = &mut all[place];
            let named = ["memoryId", "canonicalOriginId"].map(|key| string(row, key));
            let named = named.into_iter().flatten();
            deletion.cards.extend(named.filter(|id| !id.is_empty()));
            deletion.earlier.extend(earlier(row));
            if deletion.kept.is_none() {
                deletion.kept = ids(row, KEPT).map(Iterator::collect);
            }
        }
        all
    }

    /// When it was asked for, in milliseconds. `None` where the time cannot be read.
    pub(crate) fn at_ms(&self) -> Option<i64> {
        let at = string(&self.record, "deletedAt")?;
        let at = chrono::DateTime::parse_from_rfc3339(&at).ok()?;
        Some(at.timestamp_millis())
    }

    /// The words that were forgotten, as [`content_fingerprint`] has them.
    pub(crate) fn words(&self) -> Option<String> {
        string(&self.record, "contentFingerprint")
    }

    /// Whether a live card with the forgotten words is to be closed as well. It was written at
    /// `written_at`. One that was there and stayed when the other was forgotten stays. Where nobody wrote
    /// down which these were, `older` decides: whether the card comes from an older state of the store.
    pub(crate) fn takes_twin(
        &self,
        id: &str,
        written_at: i64,
        context: TombstoneContext<'_>,
        older: bool,
    ) -> bool {
        let stayed = match &self.kept {
            Some(kept) => kept.contains(id),
            None => !older,
        };
        // A text that was written after its deletion was let in on purpose.
        let before = self.at_ms().is_none_or(|at| written_at <= at);
        !stayed && before && tombstone_blocks_capture(&self.record, context)
    }

    /// Whether a shared copy of the card `source` goes with this deletion.
    pub(crate) fn takes_copy(&self, source: &str, scope: &str, owner: &str) -> bool {
        (self.cards.contains(source) || self.earlier.contains(source))
            && spares_no_copy(&self.record, scope, owner)
    }
}

/// Which shared copies go with a forgotten card: the one of a workspace, and the one that the person who
/// forgot the card shared with themselves. What another person shared stays. Where no person is known, or a
/// plugin named them its own way, none is spared.
fn spares_no_copy(row: &TolerantJsonValue, scope: &str, owner: &str) -> bool {
    let person =
        string(row, "actor").filter(|actor| !actor.is_empty() && !actor.starts_with("principal:"));
    scope != "user" || adopted(row) || person.is_none_or(|person| person == owner)
}

/// Whether these records take a shared copy of the card `source` away from its readers.
pub(super) fn hides_copy(
    rows: &[TolerantJsonValue],
    source: &str,
    scope: &str,
    owner: &str,
) -> bool {
    blocking(rows).iter().any(|(_, row)| {
        let named = ["memoryId", "canonicalOriginId"];
        let mut named = named.iter().filter_map(|key| string(row, key));
        (named.any(|id| id == source) || along(row).any(|id| id == source))
            && spares_no_copy(row, scope, owner)
    })
}

/// The fingerprints under which a card with this text may have been forgotten. A record that a plugin wrote
/// has a group message without its speaker.
pub(crate) fn fingerprints(text: &str) -> Vec<String> {
    let whole = (!text.is_empty()).then(|| content_fingerprint(text));
    let words = without_speaker(text).map(content_fingerprint);
    whole.into_iter().chain(words).collect()
}
