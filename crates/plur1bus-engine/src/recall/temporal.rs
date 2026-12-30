//! `temporal-parser.js` and the safe createdAt filter.
//!
//! JavaScript `\b` is an ASCII boundary. Patterns use `(?-u:\b)` so a Unicode letter
//! does not count as a word character. `parse_temporal` takes the clock the pinned
//! pipeline actually reads: `Date.now()`, not the pipeline's `now` argument.
//!
//! The pin counts days, months and years in UTC. Here they are those of the caller's time zone (Ü112): at
//! half past midnight in Berlin, "yesterday" is the day that has just ended there. A day begins with its
//! first instant and ends with that of the next one, so it can have 23 or 25 hours.

use chrono::{DateTime, Datelike, Days, Duration, Months, NaiveDate, TimeZone};
use chrono_tz::Tz;
use regex::Regex;
use std::sync::OnceLock;

use super::lifecycle::epoch;
use crate::contract::MemoryRow;
use crate::text::js::js_to_lower_case;

const DAY_MS: i64 = 86_400_000;
const HOUR_MS: i64 = 3_600_000;

/// A parsed time hint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Temporal {
    /// Inclusive createdAt window, in milliseconds.
    Range {
        /// Inclusive lower bound.
        from: i64,
        /// Inclusive upper bound.
        to: i64,
    },
    /// A second search must resolve this phrase before the window exists.
    Anchor {
        /// Text after "nach dem" / "after the".
        reference_query: String,
    },
}

/// Result of [`apply_temporal_filter_safe`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemporalFilter {
    /// Rows that remain. When `dropped` is set this is the original list.
    pub kept: Vec<usize>,
    /// The window removed every row, so the caller keeps the unfiltered list.
    pub dropped: bool,
}

/// Parse `query` at `now_ms`, with the days of `zone`. `None` means the pipeline does not filter on
/// createdAt.
#[must_use]
pub fn parse_temporal(query: &str, now_ms: i64, zone: Tz) -> Option<Temporal> {
    if query.is_empty() {
        return None;
    }
    let lower = strip_duration_phrases(&js_to_lower_case(query));
    if let Some(reference) = anchor_reference(query) {
        return Some(Temporal::Anchor {
            reference_query: reference,
        });
    }
    let calendar = Calendar::at(now_ms, zone)?;
    if has(&lower, r"(?-u:\b)(?:heute|today)(?-u:\b)") {
        return calendar.since(calendar.today, now_ms);
    }
    // Before "yesterday", which the English phrase ends with.
    if has(
        &lower,
        r"(?-u:\b)(?:vorgestern|day\s+before\s+yesterday)(?-u:\b)",
    ) {
        return calendar.day(2);
    }
    if has(&lower, r"(?-u:\b)(?:gestern|yesterday)(?-u:\b)") {
        return calendar.day(1);
    }
    if let Some(days) = capture_u32(
        &lower,
        r"(?-u:\b)vor\s+(\d+)\s+tagen(?-u:\b)|(?-u:\b)(\d+)\s+days?\s+ago(?-u:\b)",
    ) {
        if (1..10_000).contains(&days) {
            return calendar.day(days);
        }
    }
    if let Some(hours) = capture_u32(
        &lower,
        r"(?-u:\b)vor\s+(\d+)\s+stunden(?-u:\b)|(?-u:\b)(\d+)\s+hours?\s+ago(?-u:\b)",
    ) {
        if (1..10_000).contains(&hours) {
            return Some(Temporal::Range {
                from: now_ms - i64::from(hours) * HOUR_MS,
                to: now_ms,
            });
        }
    }
    // People say both for the calendar week or month before this one and for the last seven or thirty
    // days. The window takes in either, so that it hides nothing they can have meant.
    if has(&lower, r"(?-u:\b)(?:letzte\s+woche|last\s+week)(?-u:\b)") {
        return calendar.since(calendar.last_week()?, now_ms - 7 * DAY_MS);
    }
    if has(&lower, r"(?-u:\b)(?:letzten?\s+monat|last\s+month)(?-u:\b)") {
        return calendar.since(calendar.last_month()?, now_ms - 30 * DAY_MS);
    }
    if let Some(range) = month_year(&lower, &calendar) {
        return Some(range);
    }
    if let Some(range) = month_only(&lower, &calendar) {
        return Some(range);
    }
    if let Some(range) = weekday(&lower, &calendar) {
        return Some(range);
    }
    first_year(&lower).and_then(|year| {
        let first = NaiveDate::from_ymd_opt(year, 1, 1)?;
        calendar.months(first, 12)
    })
}

/// The days of one person at one moment.
struct Calendar {
    now_ms: i64,
    today: NaiveDate,
    zone: Tz,
}

impl Calendar {
    fn at(now_ms: i64, zone: Tz) -> Option<Self> {
        let now = DateTime::from_timestamp_millis(now_ms)?;
        Some(Self {
            now_ms,
            today: now.with_timezone(&zone).date_naive(),
            zone,
        })
    }

    /// From the beginning of `first`, or from `at_the_latest` if that is earlier, until now.
    fn since(&self, first: NaiveDate, at_the_latest: i64) -> Option<Temporal> {
        Some(Temporal::Range {
            from: day_start(first, self.zone)?.min(at_the_latest),
            to: self.now_ms,
        })
    }

    /// The whole day so many days before today.
    fn day(&self, back: u32) -> Option<Temporal> {
        let day = self.today.checked_sub_days(Days::new(back.into()))?;
        self.between(day, day.succ_opt()?)
    }

    /// Whole months from `first` on.
    fn months(&self, first: NaiveDate, count: u32) -> Option<Temporal> {
        self.between(first, first.checked_add_months(Months::new(count))?)
    }

    /// From the beginning of `first` to that of `end`, but not beyond now.
    fn between(&self, first: NaiveDate, end: NaiveDate) -> Option<Temporal> {
        Some(Temporal::Range {
            from: day_start(first, self.zone)?,
            to: day_start(end, self.zone)?.min(self.now_ms),
        })
    }

    /// The Monday of the week before this one. A week begins on Monday, as for the weekly dream and the
    /// budgets of the Core.
    fn last_week(&self) -> Option<NaiveDate> {
        let days = u64::from(self.today.weekday().num_days_from_monday()) + 7;
        self.today.checked_sub_days(Days::new(days))
    }

    /// The first day of the month before this one.
    fn last_month(&self) -> Option<NaiveDate> {
        self.today.with_day(1)?.checked_sub_months(Months::new(1))
    }

    /// The first day of the latest month of that name that has begun: in January, "December" is the one
    /// just past.
    fn latest_month(&self, month: u32) -> Option<NaiveDate> {
        let year = self.today.year() - i32::from(month > self.today.month());
        NaiveDate::from_ymd_opt(year, month, 1)
    }

    /// The latest such day before today.
    fn latest_weekday(&self, target: u32) -> Option<Temporal> {
        let days = (self.today.weekday().num_days_from_sunday() + 7 - target) % 7;
        self.day(if days == 0 { 7 } else { days })
    }
}

/// The first instant of a local day. Where the clock skips midnight, the day begins with the first minute
/// there is; where midnight comes twice, with the first. Twenty-four hours are the most a clock skipped: a
/// place that crossed the date line.
fn day_start(day: NaiveDate, zone: Tz) -> Option<i64> {
    let midnight = day.and_hms_opt(0, 0, 0)?;
    (0..=24 * 60).find_map(|minutes| {
        let local = midnight.checked_add_signed(Duration::minutes(minutes))?;
        Some(
            zone.from_local_datetime(&local)
                .earliest()?
                .timestamp_millis(),
        )
    })
}

/// Keep indexes whose `createdAt` lies inside a range. An anchor is not applied here.
///
/// An empty result restores every index and sets `dropped`, which emits no rejection.
#[must_use]
pub fn apply_temporal_filter_safe(rows: &[&MemoryRow], temporal: &Temporal) -> TemporalFilter {
    let Temporal::Range { from, to } = *temporal else {
        return TemporalFilter {
            kept: (0..rows.len()).collect(),
            dropped: false,
        };
    };
    if rows.is_empty() {
        return TemporalFilter {
            kept: Vec::new(),
            dropped: false,
        };
    }
    let kept = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| {
            let created = epoch(&row.created_at);
            created >= from && created <= to
        })
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    if kept.is_empty() {
        TemporalFilter {
            kept: (0..rows.len()).collect(),
            dropped: true,
        }
    } else {
        TemporalFilter {
            kept,
            dropped: false,
        }
    }
}

/// Forty-eight hours from a resolved anchor row. `createdAt == 0` does not resolve.
#[must_use]
pub fn range_from_anchor(created_at: i64) -> Option<Temporal> {
    if created_at == 0 {
        return None;
    }
    Some(Temporal::Range {
        from: created_at,
        to: created_at + 48 * HOUR_MS,
    })
}

fn strip_duration_phrases(text: &str) -> String {
    // JavaScript rejects the phrase when whitespace and one of the excluded tails follow it.
    // The `regex` crate has no lookahead, so the tail is checked on the matched span.
    let phrases = pattern(
        r"(?-u:\b)(?:bis\s+(?:heute|jetzt|dato)|until\s+(?:today|now)|up\s+to\s+(?:today|now)|so\s+far|to\s+date)(?-u:\b)",
    );
    let mut rewritten = String::new();
    let mut last = 0;
    for found in phrases.find_iter(text) {
        if duration_tail_excluded(&text[found.end()..]) {
            continue;
        }
        rewritten.push_str(&text[last..found.start()]);
        rewritten.push(' ');
        last = found.end();
    }
    rewritten.push_str(&text[last..]);
    rewritten
}

fn duration_tail_excluded(rest: &str) -> bool {
    let trimmed = rest.trim_start_matches(js_whitespace);
    if trimmed.len() == rest.len() {
        return false;
    }
    const WORDS: &[&str] = &[
        "nachmittag",
        "vormittag",
        "afternoon",
        "morning",
        "evening",
        "mittag",
        "morgen",
        "abend",
        "nacht",
        "night",
        "frueh",
        "früh",
        "noon",
    ];
    if WORDS.iter().any(|word| trimmed.starts_with(word)) {
        return true;
    }
    if has_ascii_word(trimmed, "um") || has_ascii_word(trimmed, "at") {
        return true;
    }
    trimmed
        .chars()
        .next()
        .is_some_and(|character| character.is_ascii_digit())
}

fn has_ascii_word(text: &str, word: &str) -> bool {
    let Some(rest) = text.strip_prefix(word) else {
        return false;
    };
    match rest.as_bytes().first() {
        None => true,
        Some(byte) => !byte.is_ascii_alphanumeric() && *byte != b'_',
    }
}

fn js_whitespace(character: char) -> bool {
    matches!(
        character,
        ' ' | '\t'
            | '\n'
            | '\r'
            | '\u{000c}'
            | '\u{000b}'
            | '\u{00a0}'
            | '\u{feff}'
            | '\u{1680}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
            | '\u{2000}'..='\u{200a}'
    )
}

fn anchor_reference(query: &str) -> Option<String> {
    let found = pattern(r"(?i)nach\s+dem\s+(.+)$")
        .captures(query)
        .or_else(|| pattern(r"(?i)after\s+the\s+(.+)$").captures(query))?;
    let reference = found.get(1)?.as_str().trim();
    if reference.is_empty() {
        None
    } else {
        Some(reference.to_owned())
    }
}

fn month_year(lower: &str, calendar: &Calendar) -> Option<Temporal> {
    let found = pattern(r"(?-u:\b)im\s+([a-zäöüß]+)\s+(\d{4})(?-u:\b)")
        .captures(lower)
        .or_else(|| pattern(r"(?-u:\b)in\s+([a-z]+)\s+(\d{4})(?-u:\b)").captures(lower))?;
    let month = month_number(found.get(1)?.as_str())?;
    let year = found.get(2)?.as_str().parse::<i32>().ok()?;
    if !(1970..3000).contains(&year) {
        return None;
    }
    calendar.months(NaiveDate::from_ymd_opt(year, month, 1)?, 1)
}

fn month_only(lower: &str, calendar: &Calendar) -> Option<Temporal> {
    let found = pattern(r"(?-u:\b)im\s+([a-zäöüß]+)(?-u:\b)")
        .captures(lower)
        .or_else(|| pattern(r"(?-u:\b)in\s+([a-z]+)(?-u:\b)").captures(lower))?;
    let month = month_number(found.get(1)?.as_str())?;
    calendar.months(calendar.latest_month(month)?, 1)
}

fn weekday(lower: &str, calendar: &Calendar) -> Option<Temporal> {
    let found = pattern(r"(?-u:\b)am\s+([a-z]+)(?-u:\b)")
        .captures(lower)
        .or_else(|| pattern(r"(?-u:\b)on\s+([a-z]+)(?-u:\b)").captures(lower))?;
    calendar.latest_weekday(weekday_index(found.get(1)?.as_str())?)
}

fn first_year(lower: &str) -> Option<i32> {
    let found = pattern(r"(?-u:\b)(\d{4})(?-u:\b)").captures(lower)?;
    let year = found.get(1)?.as_str().parse::<i32>().ok()?;
    (1970..3000).contains(&year).then_some(year)
}

fn month_number(name: &str) -> Option<u32> {
    Some(match name {
        "januar" | "january" => 1,
        "februar" | "february" => 2,
        "märz" | "maerz" | "march" => 3,
        "april" => 4,
        "mai" | "may" => 5,
        "juni" | "june" => 6,
        "juli" | "july" => 7,
        "august" => 8,
        "september" => 9,
        "oktober" | "october" => 10,
        "november" => 11,
        "dezember" | "december" => 12,
        _ => return None,
    })
}

fn weekday_index(name: &str) -> Option<u32> {
    Some(match name {
        "sunday" | "sonntag" => 0,
        "monday" | "montag" => 1,
        "tuesday" | "dienstag" => 2,
        "wednesday" | "mittwoch" => 3,
        "thursday" | "donnerstag" => 4,
        "friday" | "freitag" => 5,
        "saturday" | "samstag" => 6,
        _ => return None,
    })
}

fn capture_u32(text: &str, source: &'static str) -> Option<u32> {
    let found = pattern(source).captures(text)?;
    found
        .iter()
        .skip(1)
        .flatten()
        .find_map(|group| group.as_str().parse().ok())
}

fn has(text: &str, source: &'static str) -> bool {
    pattern(source).is_match(text)
}

fn pattern(source: &'static str) -> Regex {
    static PATTERNS: OnceLock<std::sync::Mutex<std::collections::HashMap<&'static str, Regex>>> =
        OnceLock::new();
    let cache = PATTERNS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()));
    let mut guard = cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(found) = guard.get(source) {
        return found.clone();
    }
    let compiled = compile_pattern(source);
    guard.insert(source, compiled.clone());
    compiled
}

#[allow(
    clippy::expect_used,
    reason = "temporal patterns are fixed literals; a bad pattern is a porting bug"
)]
fn compile_pattern(source: &str) -> Regex {
    Regex::new(source).expect("temporal pattern")
}
