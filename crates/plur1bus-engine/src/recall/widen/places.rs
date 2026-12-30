//! The cut of a ranked list where some cards have a place of their own (`recall.scopeArm`).
//!
//! Cards of the scope arm stand behind everything the search found itself, so a plain cut would never let one through.
//! Up to [`RESERVED`] of them take the last places: in front of a reranker, which then decides, or in the answer where
//! there is none (`namespaces::recall`, which does not use this function: its cut goes by kinds of cards).

/// Most cards of the scope arm that a cut lets through because of it.
pub(crate) const RESERVED: usize = 3;
/// The `source` of these cards.
pub(crate) const SCOPE_ARM: &str = "scope-arm";

/// The places in a list of `len` cards that a cut to `most` keeps, in order. `reserved` says which cards are of the scope
/// arm. Without any this is the plain cut, and the list never gets longer because of them.
pub(crate) fn kept(len: usize, most: usize, reserved: impl Fn(usize) -> bool) -> Vec<usize> {
    let mut kept = (0..len.min(most)).collect::<Vec<_>>();
    let there = kept.iter().filter(|&&at| reserved(at)).count();
    let waiting = (kept.len()..len)
        .filter(|&at| reserved(at))
        .take(RESERVED.saturating_sub(there))
        .collect::<Vec<_>>();
    // From the end: the weakest cards of the search make room.
    let mut leave = waiting.len();
    for at in (0..kept.len()).rev() {
        if leave > 0 && !reserved(kept[at]) {
            kept.remove(at);
            leave -= 1;
        }
    }
    kept.extend(waiting.iter().take(most.saturating_sub(kept.len())));
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cut(cards: &str, most: usize) -> String {
        let cards = cards.chars().collect::<Vec<_>>();
        kept(cards.len(), most, |at| cards[at].is_uppercase())
            .into_iter()
            .map(|at| cards[at])
            .collect()
    }

    #[test]
    fn three_places_at_most_and_never_a_longer_list() {
        assert_eq!(cut("abcdefgh", 5), "abcde", "the plain cut");
        assert_eq!(cut("abcdefXYZW", 5), "abXYZ");
        assert_eq!(cut("abcdefX", 5), "abcdX");
        assert_eq!(cut("aXbcYdefZW", 5), "aXbYZ", "two are there already");
        assert_eq!(cut("XYZabcdW", 4), "XYZa", "three are there already");
        assert_eq!(cut("abX", 5), "abX", "room for all");
        assert_eq!(cut("abXYZW", 2), "XY");
        assert_eq!(cut("abX", 0), "");
        assert_eq!(cut("", 3), "");
    }
}
