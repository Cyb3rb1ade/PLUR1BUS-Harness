//! Test-only timings for the synthetic owner-isolation fixtures.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

struct Trace {
    start: Instant,
    events: Vec<String>,
    totals: Vec<Total>,
}

// An attempt excludes retry sleeps. Held includes the checks that run under
// both locks. Their totals overlap and must never be added together.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Phase {
    Attempt,
    Held,
    Check,
}

struct Total {
    thread: std::thread::ThreadId,
    phase: Phase,
    count: usize,
    total: Duration,
    max: Duration,
}

const MAX_TOTALS: usize = 48;

pub(crate) struct Span<'a> {
    path: &'a Path,
    phase: Phase,
    start: Instant,
}

impl<'a> Span<'a> {
    pub(crate) fn start(path: &'a Path, phase: Phase) -> Self {
        Self {
            path,
            phase,
            start: Instant::now(),
        }
    }
}

impl Drop for Span<'_> {
    fn drop(&mut self) {
        record(self.path, self.phase, self.start, self.start.elapsed());
    }
}

fn record(path: &Path, phase: Phase, start: Instant, elapsed: Duration) {
    let mut traces = TRACES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for (root, trace) in traces.iter_mut() {
        if !path.starts_with(root) || start < trace.start {
            continue;
        }
        let thread = std::thread::current().id();
        let totals = &mut trace.totals;
        if let Some(t) = totals
            .iter_mut()
            .find(|t| t.phase == phase && t.thread == thread)
        {
            t.count += 1;
            t.total += elapsed;
            t.max = t.max.max(elapsed);
        } else if totals.len() < MAX_TOTALS {
            totals.push(Total {
                thread,
                phase,
                count: 1,
                total: elapsed,
                max: elapsed,
            });
        }
    }
}

static TRACES: Mutex<BTreeMap<PathBuf, Trace>> = Mutex::new(BTreeMap::new());

pub(crate) struct Probe(PathBuf);

impl Probe {
    pub(crate) fn start(root: &Path) -> Self {
        let mut traces = TRACES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert!(traces
            .insert(
                root.to_path_buf(),
                Trace {
                    start: Instant::now(),
                    events: Vec::new(),
                    totals: Vec::new()
                }
            )
            .is_none());
        Self(root.to_path_buf())
    }

    pub(crate) fn report(&self) -> String {
        let traces = TRACES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        traces
            .get(&self.0)
            .map(|trace| {
                let mut lines = trace.events.clone();
                if !trace.totals.is_empty() {
                    lines.push("Neo Held includes Check. Attempts exclude retry sleep.".into());
                }
                for t in &trace.totals {
                    lines.push(format!(
                        "[{:?}] Neo {:?} count={} total_us={} max_us={}",
                        t.thread,
                        t.phase,
                        t.count,
                        t.total.as_micros(),
                        t.max.as_micros()
                    ));
                }
                lines.join("\n")
            })
            .unwrap_or_default()
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        TRACES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.0);
    }
}

pub(crate) fn event(path: &Path, step: &str, detail: impl std::fmt::Display) {
    let mut traces = TRACES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for (_, trace) in traces.iter_mut().filter(|(root, _)| path.starts_with(root)) {
        if trace.events.len() < 256 {
            trace.events.push(format!(
                "+{} ms [{:?}] {step} {detail}",
                trace.start.elapsed().as_millis(),
                std::thread::current().id()
            ));
        }
    }
}

pub(crate) fn budget(remaining: Option<Duration>) -> impl std::fmt::Display {
    remaining.map_or_else(
        || "unbounded".to_owned(),
        |time| format!("remaining={} ms", time.as_millis()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn aggregates_only_current_spans_by_phase_thread_and_directory() {
        let root = Path::new("trace-first");
        let group = root.join("workspace-a");
        let sibling = Path::new("trace-first-other");
        let a = Probe::start(root);
        let b = Probe::start(sibling);
        let start = Instant::now();
        record(&group, Phase::Held, start, Duration::from_micros(3));
        record(&group, Phase::Held, start, Duration::from_micros(2));
        record(&group, Phase::Check, start, Duration::from_micros(1));
        thread::scope(|scope| {
            scope.spawn(|| record(&group, Phase::Held, start, Duration::from_micros(7)));
        });
        let report = a.report();
        assert!(report.contains("Neo Held count=2 total_us=5 max_us=3"));
        assert!(report.contains("Neo Held count=1 total_us=7 max_us=7"));
        assert!(report.contains("Neo Check count=1 total_us=1 max_us=1"));
        assert!(!report.contains("trace-first"));
        assert!(!report.contains("workspace-a"));
        assert!(b.report().is_empty());

        // A late completion from an earlier sample cannot charge a replacement probe.
        drop(a);
        let next = Probe::start(root);
        let old = start.checked_sub(Duration::from_secs(1)).unwrap_or(start);
        record(&group, Phase::Held, old, Duration::from_micros(100));
        assert!(next.report().is_empty());
    }

    #[test]
    fn samples_are_bounded_separately_from_events() {
        let path = Path::new("trace-bounds");
        let probe = Probe::start(path);
        for _ in 0..300 {
            event(path, "prior event", "");
            record(
                path,
                Phase::Attempt,
                Instant::now(),
                Duration::from_micros(1),
            );
        }
        // Use distinct thread identities and keep the original bucket live even at capacity.
        for _ in 0..=MAX_TOTALS / 3 {
            thread::scope(|scope| {
                scope.spawn(|| {
                    for phase in [Phase::Attempt, Phase::Held, Phase::Check] {
                        record(path, phase, Instant::now(), Duration::from_micros(7));
                    }
                });
            });
        }
        record(
            path,
            Phase::Attempt,
            Instant::now(),
            Duration::from_micros(9),
        );
        let report = probe.report();
        assert_eq!(report.matches("prior event").count(), 256);
        assert_eq!(report.matches(" count=").count(), MAX_TOTALS);
        assert!(report.contains("Neo Attempt count=301 total_us=309 max_us=9"));
    }
}
