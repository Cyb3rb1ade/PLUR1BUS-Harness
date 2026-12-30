//! `recall.lexicalArm.germanVariants` as one more source of the hybrid search (`widen::german`).
//!
//! The index is asked for the variants alone and names cards that have any of them. It cannot tell a card with both parts
//! of a compound from one with only one part, so the text decides that before the first cards are taken. What is left is
//! read and checked like every other card the index names.

use super::*;
use crate::recall::{
    control::RecallControl,
    widen::{german::Variants, notes::Addition},
};
use std::{collections::HashMap, time::Duration};

/// Time for this source. The others are there without it.
const LIMIT: Duration = Duration::from_millis(300);
/// How many cards the index is asked for.
const LOOK: usize = 400;
/// What a rank in this list counts beside the same rank in another one.
pub(super) const WEIGHT: f64 = 1.0;

/// The cards with another form of the words of the question, in the order of the index.
pub(super) fn search(
    input: &StageInput<'_>,
    query: &str,
    arm: &LexicalArm<'_>,
    control: &mut RecallControl,
) -> Vec<MemoryRow> {
    let Some(variants) = Variants::of(query) else {
        return Vec::new();
    };
    let strict = control.strict(input.origin);
    control.addition(Addition::German, LIMIT, || {
        let fitting = fitting(arm, &variants)?;
        let read = |limit: usize| {
            let first = fitting.iter().take(limit).cloned().collect();
            Ok(Batch {
                exhausted: fitting.len() <= limit,
                ..arm.rows(first, limit)?
            })
        };
        let want = fetch_limit(input);
        let found = match strict.as_deref().or(input.origin) {
            Some(origin) => origin.fetch(
                input.store,
                want,
                &refused(input),
                read,
                |(_, row): &(String, Option<MemoryRow>)| row.as_ref(),
            )?,
            None => read(want)?.items,
        };
        Ok(found.into_iter().filter_map(|(_, row)| row).collect())
    })
}

/// The ids the index names for the variants, without the cards that only have a part of a compound.
fn fitting(arm: &LexicalArm<'_>, variants: &Variants) -> Result<Vec<String>, StoreError> {
    let mut ids = arm.store.lexical_ids_of(&variants.terms(), &["de"], LOOK)?;
    if let Some((own, _)) = &arm.own {
        ids.retain(|id| own.contains(id));
    }
    let asked = ids.iter().map(String::as_str).collect::<Vec<_>>();
    let mut fits = HashMap::new();
    for row in arm.store.versions(&asked)? {
        let text = |name: &str| row[name].as_str().unwrap_or_default();
        let whole = format!("{} {}", text("text"), text("summary"));
        let fit = variants.fit(&whole);
        fits.insert(text("id").to_owned(), fit);
    }
    ids.retain(|id| fits.get(id) == Some(&true));
    Ok(ids)
}
