//! The time windows a query names, in the days of the caller's time zone (Ü112).
//!
//! Each table gives one moment and one zone, and for every phrase the window as two instants in UTC.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a phrase without the expected window is a test failure"
)]

use chrono::{DateTime, Days, NaiveDate, SecondsFormat};
use chrono_tz::{
    Africa::Cairo,
    America::{Havana, Los_Angeles, Santiago},
    Asia::{Beirut, Kolkata},
    Australia::Lord_Howe,
    Europe::Berlin,
    Pacific::Apia,
    Tz, UTC,
};
use plur1bus_engine::recall::temporal::{parse_temporal, Temporal};

fn at(moment: &str) -> i64 {
    DateTime::parse_from_rfc3339(moment)
        .unwrap()
        .timestamp_millis()
}

fn shown(ms: i64) -> String {
    let moment = DateTime::from_timestamp_millis(ms).unwrap();
    moment
        .to_rfc3339_opts(SecondsFormat::Secs, true)
        .replace(":00Z", "Z")
}

fn window(query: &str, now: i64, zone: Tz) -> (i64, i64) {
    match parse_temporal(query, now, zone) {
        Some(Temporal::Range { from, to }) => (from, to),
        other => panic!("{query}: {other:?}"),
    }
}

/// `"now"` stands for the moment itself.
fn assert_windows(now: &str, zone: Tz, rows: &[(&[&str], &str, &str)]) {
    let now = at(now);
    for (phrases, from, to) in rows {
        for phrase in *phrases {
            let found = window(phrase, now, zone);
            let to = match *to {
                "now" => shown(now),
                to => to.to_owned(),
            };
            assert_eq!(
                (shown(found.0), shown(found.1)),
                ((*from).to_owned(), to),
                "{phrase}"
            );
        }
    }
}

/// Wednesday, 30 December 2026, 00:30 in Berlin. In UTC it is still Tuesday.
#[test]
fn half_an_hour_after_midnight_the_days_are_those_of_berlin() {
    assert_windows(
        "2026-12-29T23:30:00Z",
        Berlin,
        &[
            (
                &["Was gab es heute?", "What happened today?"],
                "2026-12-29T23:00Z",
                "now",
            ),
            (
                &[
                    "Was haben wir gestern besprochen?",
                    "what we said yesterday",
                ],
                "2026-12-28T23:00Z",
                "2026-12-29T23:00Z",
            ),
            (
                &[
                    "vorgestern",
                    "the day before yesterday",
                    "vor 2 Tagen",
                    "2 days ago",
                ],
                "2026-12-27T23:00Z",
                "2026-12-28T23:00Z",
            ),
            (
                &["am Dienstag", "on Tuesday"],
                "2026-12-28T23:00Z",
                "2026-12-29T23:00Z",
            ),
            // Today is a Wednesday, so this is the one a week ago.
            (
                &["am Mittwoch", "on Wednesday"],
                "2026-12-22T23:00Z",
                "2026-12-23T23:00Z",
            ),
            // The week before this one began on Monday, 21 December.
            (&["letzte Woche", "last week"], "2026-12-20T23:00Z", "now"),
            (&["letzten Monat", "last month"], "2026-10-31T23:00Z", "now"),
            (&["im Dezember", "in December"], "2026-11-30T23:00Z", "now"),
            (
                &["im November", "in November"],
                "2026-10-31T23:00Z",
                "2026-11-30T23:00Z",
            ),
            (
                &["im Januar", "in January"],
                "2025-12-31T23:00Z",
                "2026-01-31T23:00Z",
            ),
            (
                &["im März", "im Maerz", "in March"],
                "2026-02-28T23:00Z",
                "2026-03-31T22:00Z",
            ),
            (
                &["im Mai 2026", "in May 2026"],
                "2026-04-30T22:00Z",
                "2026-05-31T22:00Z",
            ),
            (
                &["Was war 2025?", "What was planned for 2025?"],
                "2024-12-31T23:00Z",
                "2025-12-31T23:00Z",
            ),
        ],
    );
}

/// Friday, 1 January 2027, 00:30 in Berlin. In UTC it is still 2026.
#[test]
fn the_new_year_begins_at_midnight_in_berlin() {
    assert_windows(
        "2026-12-31T23:30:00Z",
        Berlin,
        &[
            (&["heute", "today"], "2026-12-31T23:00Z", "now"),
            (
                &["gestern", "yesterday", "am Donnerstag", "on Thursday"],
                "2026-12-30T23:00Z",
                "2026-12-31T23:00Z",
            ),
            (
                &["im Dezember", "in December"],
                "2026-11-30T23:00Z",
                "2026-12-31T23:00Z",
            ),
            (&["im Januar", "in January"], "2026-12-31T23:00Z", "now"),
            // Monday, 21 December: the week of New Year began on the 28th.
            (&["letzte Woche", "last week"], "2026-12-20T23:00Z", "now"),
            (&["letzten Monat", "last month"], "2026-11-30T23:00Z", "now"),
            (
                &["Was war 2026?", "2026"],
                "2025-12-31T23:00Z",
                "2026-12-31T23:00Z",
            ),
            (&["Was war 2027?", "2027"], "2026-12-31T23:00Z", "now"),
        ],
    );
    // The same moment in UTC, as it was counted for everybody before.
    assert_windows(
        "2026-12-31T23:30:00Z",
        UTC,
        &[
            (&["gestern"], "2026-12-30T00:00Z", "2026-12-31T00:00Z"),
            (&["im Dezember"], "2026-12-01T00:00Z", "now"),
            (&["im Januar"], "2026-01-01T00:00Z", "2026-02-01T00:00Z"),
        ],
    );
}

#[test]
fn in_january_a_month_without_a_year_is_the_one_just_past() {
    assert_windows(
        "2027-01-31T12:00:00Z",
        Berlin,
        &[
            (
                &["im Dezember", "in December"],
                "2026-11-30T23:00Z",
                "2026-12-31T23:00Z",
            ),
            (
                &["im Februar", "in February"],
                "2026-01-31T23:00Z",
                "2026-02-28T23:00Z",
            ),
            (&["im Januar", "in January"], "2026-12-31T23:00Z", "now"),
            // Thirty days would not reach a single day of December.
            (&["letzten Monat", "last month"], "2026-11-30T23:00Z", "now"),
        ],
    );
}

/// Wednesday, 1 March 2028, 00:30 in Berlin.
#[test]
fn a_leap_day_is_a_day_of_february() {
    assert_windows(
        "2028-02-29T23:30:00Z",
        Berlin,
        &[
            (
                &["gestern", "yesterday"],
                "2028-02-28T23:00Z",
                "2028-02-29T23:00Z",
            ),
            (
                &["im Februar", "in February", "im Februar 2028"],
                "2028-01-31T23:00Z",
                "2028-02-29T23:00Z",
            ),
            // February has 29 days, and the last thirty reach further back.
            (&["letzten Monat", "last month"], "2028-01-30T23:30Z", "now"),
        ],
    );
}

#[test]
fn a_day_on_which_the_clocks_change_has_23_or_25_hours() {
    assert_windows(
        "2027-03-29T10:00:00Z",
        Berlin,
        &[(
            &["gestern", "am Sonntag"],
            "2027-03-27T23:00Z",
            "2027-03-28T22:00Z",
        )],
    );
    assert_windows(
        "2026-10-26T10:00:00Z",
        Berlin,
        &[
            (
                &["gestern", "on Sunday"],
                "2026-10-24T22:00Z",
                "2026-10-25T23:00Z",
            ),
            (&["letzte Woche"], "2026-10-18T22:00Z", "now"),
        ],
    );
    // Half past two, once in summer time and once more an hour later. Hours stay what passed.
    for now in ["2026-10-25T00:30:00Z", "2026-10-25T01:30:00Z"] {
        assert_windows(
            now,
            Berlin,
            &[(&["heute", "today"], "2026-10-24T22:00Z", "now")],
        );
    }
    assert_windows(
        "2026-10-25T10:00:00Z",
        Berlin,
        &[(
            &["vor 10 Stunden", "10 hours ago"],
            "2026-10-25T00:00Z",
            "now",
        )],
    );
}

#[test]
fn midnight_can_be_left_out_or_come_twice() {
    // In Santiago the clocks go from 24:00 to 01:00 in September and from 24:00 to 23:00 in April.
    assert_windows(
        "2026-09-07T15:00:00Z",
        Santiago,
        &[(&["gestern"], "2026-09-06T04:00Z", "2026-09-07T03:00Z")],
    );
    assert_windows(
        "2026-04-05T15:00:00Z",
        Santiago,
        &[(&["gestern"], "2026-04-04T03:00Z", "2026-04-05T04:00Z")],
    );
    // In Havana they go from 01:00 to 00:00: the day begins with the first of the two midnights.
    assert_windows(
        "2026-11-02T15:00:00Z",
        Havana,
        &[(&["yesterday"], "2026-11-01T04:00Z", "2026-11-02T05:00Z")],
    );
    // Samoa crossed the date line and had no 30 December 2011. That day is empty and hides nothing.
    let now = at("2011-12-30T22:00:00Z");
    let (from, to) = window("yesterday", now, Apia);
    assert_eq!(from, to);
    assert_windows(
        "2011-12-30T22:00:00Z",
        Apia,
        &[(&["2 days ago"], "2011-12-29T10:00Z", "2011-12-30T10:00Z")],
    );
}

#[test]
fn days_begin_with_the_first_instant_of_their_date_everywhere() {
    let date = |ms: i64, zone: Tz| -> NaiveDate {
        let moment = DateTime::from_timestamp_millis(ms).unwrap();
        moment.with_timezone(&zone).date_naive()
    };
    let starts = |ms: i64, day: NaiveDate, zone: Tz| {
        assert_eq!(date(ms, zone), day, "{zone} {}", shown(ms));
        assert!(date(ms - 1, zone) < day, "{zone} {}", shown(ms));
    };
    for zone in [
        Berlin,
        UTC,
        Los_Angeles,
        Santiago,
        Havana,
        Beirut,
        Cairo,
        Kolkata,
        Lord_Howe,
    ] {
        let mut now = at("2026-01-01T00:00:00Z");
        while now < at("2028-01-01T00:00:00Z") {
            let today = date(now, zone);
            let (from, to) = window("heute", now, zone);
            starts(from, today, zone);
            assert_eq!(to, now);
            let (yesterday, end) = window("gestern", now, zone);
            starts(
                yesterday,
                today.checked_sub_days(Days::new(1)).unwrap(),
                zone,
            );
            assert_eq!(end, from);
            now += 11 * 3_600_000;
        }
    }
}

#[test]
fn what_names_no_time_opens_no_window() {
    let now = at("2026-12-30T12:00:00Z");
    for query in [
        "",
        "Wie heißt der Hund?",
        "Ich habe bis heute keine Antwort erhalten.",
        "nothing so far",
        "vor 0 Tagen",
        "vor 10000 Tagen",
        "im Projekt",
        "am Hafen",
        "on fire",
        "0815",
    ] {
        assert_eq!(parse_temporal(query, now, Berlin), None, "{query}");
    }
    assert_eq!(
        parse_temporal("Was kam nach dem Umzug?", now, Berlin),
        Some(Temporal::Anchor {
            reference_query: "Umzug?".into()
        })
    );
}
