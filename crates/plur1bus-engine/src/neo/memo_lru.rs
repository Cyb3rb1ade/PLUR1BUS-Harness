//! RY-B4: the bounded maps behind the journal memo and the three projection memos.
//!
//! Every entry carries a cautious estimate of the heap it holds (source bytes, parsed rows,
//! projection state). A map keeps its total estimate under a named limit and at most
//! [`SLOTS`] entries; on overflow the least recently used entries go, never the one just
//! stored and never all at once. An entry larger than the limit is not stored at all.
use std::{collections::HashMap, path::PathBuf};

/// Entries per map (workspaces or source files).
pub(super) const SLOTS: usize = 64;
/// Estimated heap of a parsed JSON row per source byte (UTF-16 strings, object vectors).
pub(super) const PARSED_PER_BYTE: usize = 6;
/// Estimated heap held by the journal memo: parsed rows, their bytes and ownership facts.
pub(super) const JOURNAL_HELD: usize = 192 * 1024 * 1024;
/// Estimated heap held by each of the three projection memos.
pub(super) const PROJECTION_HELD: usize = 64 * 1024 * 1024;

pub(super) struct Lru<V> {
    entries: HashMap<PathBuf, (V, usize, u64)>,
    clock: u64,
    held: usize,
    limit: usize,
    slots: usize,
}

impl<V> Lru<V> {
    pub(super) fn new(limit: usize) -> Self {
        Self {
            entries: HashMap::new(),
            clock: 0,
            held: 0,
            limit,
            slots: SLOTS,
        }
    }

    /// The map one projection shares across the process. The test binary runs hundreds of
    /// workspaces side by side, where a process has a few: with [`SLOTS`] entries they would
    /// push each other out in the middle of a test that counts what is parsed again.
    pub(super) fn shared(limit: usize) -> Self {
        Self {
            slots: if cfg!(test) { SLOTS * 64 } else { SLOTS },
            ..Self::new(limit)
        }
    }

    /// Remove and return the entry for `key`.
    pub(super) fn take(&mut self, key: &std::path::Path) -> Option<V> {
        let (value, weight, _) = self.entries.remove(key)?;
        self.held -= weight;
        Some(value)
    }

    /// Store `value` with its estimated `weight`, evicting the least recently used others.
    pub(super) fn put(&mut self, key: PathBuf, value: V, weight: usize) {
        if let Some((_, old, _)) = self.entries.remove(&key) {
            self.held -= old;
        }
        if weight > self.limit {
            return;
        }
        self.clock += 1;
        let newest = self.clock;
        self.held += weight;
        self.entries.insert(key, (value, weight, newest));
        while self.held > self.limit || self.entries.len() > self.slots {
            let Some(oldest) = self
                .entries
                .iter()
                .filter(|(_, (_, _, used))| *used != newest)
                .min_by_key(|(_, (_, _, used))| *used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some((_, weight, _)) = self.entries.remove(&oldest) {
                self.held -= weight;
            }
        }
    }

    /// The total estimate held now.
    #[cfg(test)]
    pub(super) fn held(&self) -> usize {
        self.held
    }

    /// Forget every entry below `dir`, as a restarted process has nothing (tests). Only that
    /// directory: tests run in parallel and share the process-wide memos.
    #[cfg(test)]
    pub(super) fn forget_under(&mut self, dir: &std::path::Path) {
        let held = &mut self.held;
        self.entries.retain(|key, (_, weight, _)| {
            let keep = !key.starts_with(dir);
            if !keep {
                *held = held.saturating_sub(*weight);
            }
            keep
        });
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }
}

#[cfg(test)]
thread_local! {
    static FAIL: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}
/// Tests (review W4): make the next advance of `projection` on this thread fail, so the
/// full path must decide.
#[cfg(test)]
pub(super) fn fail_next(projection: &'static str) {
    FAIL.with(|fail| fail.set(Some(projection)));
}
/// Whether an injected failure is due for `projection`; consumes it. Always false outside
/// tests.
pub(super) fn injected(projection: &str) -> bool {
    #[cfg(test)]
    return FAIL.with(|fail| {
        let due = fail.get() == Some(projection);
        if due {
            fail.set(None);
        }
        due
    });
    #[cfg(not(test))]
    {
        let _ = projection;
        false
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "test assertions")]
    use super::*;

    #[test]
    fn the_oldest_entries_go_first_and_the_estimate_stays_under_the_limit() {
        let mut lru = Lru::new(100);
        for i in 0..5 {
            lru.put(PathBuf::from(format!("/{i}")), i, 30);
            assert!(lru.held() <= 100);
        }
        // 3 × 30 fit; 0 and 1 were the least recently used.
        assert_eq!(lru.len(), 3);
        assert!(lru.take(std::path::Path::new("/0")).is_none());
        assert!(lru.take(std::path::Path::new("/1")).is_none());
        // Taking and storing again makes an entry the most recent one.
        let two = lru.take(std::path::Path::new("/2")).unwrap();
        lru.put(PathBuf::from("/2"), two, 30);
        lru.put(PathBuf::from("/5"), 5, 30);
        assert!(lru.take(std::path::Path::new("/3")).is_none());
        assert_eq!(lru.take(std::path::Path::new("/2")), Some(2));
        assert_eq!(lru.held(), 60);
    }

    #[test]
    fn an_entry_above_the_limit_is_not_kept_and_evicts_nothing() {
        let mut lru = Lru::new(100);
        lru.put(PathBuf::from("/kept"), 1, 50);
        lru.put(PathBuf::from("/huge"), 2, 101);
        assert_eq!(lru.len(), 1);
        assert_eq!(lru.held(), 50);
    }

    #[test]
    fn at_most_slots_entries_are_kept() {
        let mut lru = Lru::new(usize::MAX);
        for i in 0..SLOTS + 10 {
            lru.put(PathBuf::from(format!("/{i}")), i, 1);
        }
        assert_eq!(lru.len(), SLOTS);
        assert!(lru.take(std::path::Path::new("/0")).is_none());
        assert!(lru
            .take(std::path::Path::new(&format!("/{}", SLOTS + 9)))
            .is_some());
    }
}
