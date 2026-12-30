//! A time limit for reads nobody has to wait for.
//!
//! What recall adds to its own hits is worth a few hundred milliseconds and no more (Ü69). Everything such an addition
//! asks of a store, its search as well as the checks of what it found, runs inside [`within`]. The wait for other work
//! of the same store counts. A read outside of it takes as long as it takes, as before.

use crate::contract::StoreError;
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
struct Limit {
    until: Instant,
    reached: bool,
}

thread_local! {
    static LIMIT: Cell<Option<Limit>> = const { Cell::new(None) };
}

/// Puts back what was there before, also when a read panics.
struct Restore(Option<Limit>);

impl Drop for Restore {
    fn drop(&mut self) {
        LIMIT.set(self.0);
    }
}

/// Run these reads of this thread, but no longer than `left`. `None` once a read was cut off.
///
/// # Errors
///
/// What `reads` answers, unless the limit was the reason.
pub(crate) fn within<T>(
    left: Duration,
    reads: impl FnOnce() -> Result<T, StoreError>,
) -> Result<Option<T>, StoreError> {
    let outer = LIMIT.get();
    let mut until = Instant::now() + left;
    if let Some(outer) = outer {
        until = until.min(outer.until);
    }
    let restore = Restore(outer);
    LIMIT.set(Some(Limit {
        until,
        reached: false,
    }));
    let result = reads();
    let reached = LIMIT.get().is_some_and(|limit| limit.reached);
    drop(restore);
    if reached {
        return Ok(None);
    }
    result.map(Some)
}

/// When the reads of this thread have to end, if they do.
pub(super) fn until() -> Option<Instant> {
    LIMIT.get().map(|limit| limit.until)
}

/// A read was cut off.
pub(super) fn reached() {
    if let Some(limit) = LIMIT.get() {
        LIMIT.set(Some(Limit {
            reached: true,
            ..limit
        }));
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "a broken fixture stops the test")]
mod tests {
    use super::*;

    const LONG: Duration = Duration::from_secs(60);

    #[test]
    fn an_answer_and_an_error_come_through() {
        assert_eq!(within(LONG, || Ok(7)).unwrap(), Some(7));
        let failed = within(LONG, || Err::<(), _>(StoreError::Corrupt));
        assert!(matches!(failed, Err(StoreError::Corrupt)));
        assert!(until().is_none(), "nothing stays behind");
    }

    #[test]
    fn a_read_that_was_cut_off_leaves_nothing() {
        // The caller may have made something of the failure; it is still not complete.
        let cut = within(LONG, || {
            reached();
            Ok(7)
        });
        assert_eq!(cut.unwrap(), None);
        let cut = within(LONG, || {
            reached();
            Err::<(), _>(StoreError::Unavailable)
        });
        assert_eq!(cut.unwrap(), None);
    }

    #[test]
    fn a_limit_inside_another_never_reaches_further() {
        within(Duration::from_millis(5), || {
            let outer = until().unwrap();
            within(LONG, || {
                assert_eq!(until().unwrap(), outer);
                Ok(())
            })?;
            assert_eq!(until().unwrap(), outer, "the outer one is back");
            Ok(())
        })
        .unwrap();
    }
}
