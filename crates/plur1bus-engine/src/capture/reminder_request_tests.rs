//! Which messages set a reminder, which are asked about and which mean something else.
#![allow(clippy::unwrap_used, reason = "fixed moments and zones")]
use chrono::{NaiveDateTime, TimeZone};
use chrono_tz::Tz;

use super::reminder_request::{read, Reading};

const FORM: &str = "%Y-%m-%d %H:%M";

/// The reading of a message in one line: a moment, `?` with what is open and a suggestion, or `-`.
fn reading(message: &str, said: &str, zone: Tz) -> String {
    let said = NaiveDateTime::parse_from_str(said, FORM).unwrap();
    let said = zone.from_local_datetime(&said).earliest().unwrap();
    let shown = |at: i64| {
        zone.timestamp_millis_opt(at)
            .unwrap()
            .format(FORM)
            .to_string()
    };
    match read(message, said.timestamp_millis(), zone) {
        Reading::Nothing => "-".to_owned(),
        Reading::Set { at, .. } => shown(at),
        Reading::Ask { why, at } => {
            let at = at.map(|at| format!(" {}", shown(at))).unwrap_or_default();
            format!("?{}{at}", why.as_str())
        }
    }
}

/// One case a line: the expected reading, a bar, the message. `#` begins a remark.
fn check(said: &str, zone: &str, table: &str) {
    let zone: Tz = zone.parse().unwrap();
    let mut read = 0;
    let mut wrong = Vec::new();
    for case in table
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
    {
        let (expected, message) = case.split_once(" | ").unwrap();
        let found = reading(&message.replace("\\n", "\n"), said, zone);
        read += 1;
        if found != expected {
            wrong.push(format!("{message}\n    expected {expected}, found {found}"));
        }
    }
    assert!(
        read > 0 && wrong.is_empty(),
        "{} of {read}:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// A Wednesday afternoon two days before the new year.
const WEDNESDAY: &str = "2026-12-30 14:00";
const ZURICH: &str = "Europe/Zurich";

#[test]
fn a_plain_request_with_time_and_topic_is_set() {
    check(
        WEDNESDAY,
        ZURICH,
        r#"
# Lengths of time
2026-12-30 16:00 | Erinner mich in zwei Stunden an den Müll.
2026-12-30 16:00 | Erinner mich in 2 Stunden an den Müll
2026-12-30 16:00 | erinnere mich bitte in 2 std an den müll
2026-12-30 14:20 | Bitte erinnere mich in 20 Minuten an die Pizza im Ofen!
2026-12-30 15:00 | Erinner mich in einer Stunde an den Anruf bei Peter.
2026-12-30 14:30 | Erinner mich in einer halben Stunde an die Wäsche
2026-12-30 14:15 | Erinner mich in einer Viertelstunde an die Wäsche
2026-12-30 15:30 | Erinner mich in anderthalb Stunden an die Wäsche
2026-12-30 15:30 | Erinner mich in 1,5 Stunden an die Wäsche
2026-12-30 16:30 | Erinner mich in zweieinhalb Stunden an die Wäsche
2026-12-30 15:30 | Erinner mich in 1h30 an die Wäsche
2026-12-30 15:15 | Erinner mich in 1 Stunde und 15 Minuten an die Wäsche
2026-12-30 14:25 | Erinner mich in fünfundzwanzig Minuten an die Wäsche
2026-12-30 14:10 | Erinner mich in 10 Min. an die Wäsche. Danke!
2027-01-02 14:00 | Erinner mich in drei Tagen an die Rechnung
2027-01-02 09:00 | Erinner mich in 3 Tagen um 9 Uhr an die Rechnung
2027-01-06 14:00 | Erinner mich heute in einer Woche an die Rechnung
2027-01-13 14:00 | Erinner mich in zwei Wochen an die Rechnung
2027-01-30 14:00 | Erinner mich in einem Monat an die Rechnung
# The request in its other forms
2026-12-30 16:00 | Kannst du mich in zwei Stunden an den Müll erinnern?
2026-12-31 09:00 | Könntest du mich bitte morgen um 9 an den Müll erinnern?
2026-12-30 14:10 | kannste mich in 10 minuten an den müll erinnern
2026-12-31 09:00 | Können Sie mich morgen um 9 Uhr an den Termin erinnern?
2026-12-31 09:00 | Erinnern Sie mich bitte morgen um 9 Uhr an den Termin.
2026-12-30 16:00 | Vergiss nicht, mich in zwei Stunden an den Müll zu erinnern.
2026-12-31 09:00 | Denk bitte dran, mich morgen um 9 an den Müll zu erinnern
2026-12-30 16:00 | Ich möchte, dass du mich in zwei Stunden an den Müll erinnerst.
2026-12-30 16:00 | Es wäre nett, wenn du mich in zwei Stunden an den Müll erinnern könntest.
2026-12-31 09:00 | Bitte morgen um 9 an den Müll erinnern
2026-12-30 16:00 | Erinnerst du mich bitte in zwei Stunden an den Müll?
2026-12-30 16:00 | In zwei Stunden erinnere mich bitte an den Müll.
2026-12-30 16:00 | Erinner uns in zwei Stunden an den Müll
2026-12-30 16:00 | Hey Claude, erinner mich in zwei Stunden an den Müll
2026-12-30 16:00 | hey claude erinner mich in zwei stunden an den müll
2026-12-30 16:00 | Guten Morgen! Erinner mich in zwei Stunden an den Müll
# The topic in its other forms
2026-12-30 16:00 | Erinner mich in zwei Stunden daran, den Müll rauszubringen.
2026-12-30 16:00 | Erinner mich in zwei Stunden, dass ich den Müll rausbringe
2026-12-30 14:10 | Erinner mich in 10 Minuten: Pizza rausholen
2026-12-30 14:10 | erinner mich in 10 min pizza
2026-12-30 16:00 | Erinner mich in 2 Stunden an:\n- Müll\n- Wäsche
2026-12-30 16:00 | Erinner mich in zwei Stunden an „Blumen um 18 Uhr abholen“
2026-12-30 15:00 | Ich muss noch die Wäsche aufhängen, erinner mich in einer Stunde dran.
2026-12-30 15:00 | Ich muss noch die Wäsche aufhängen. Erinner mich in einer Stunde daran.
2026-12-30 16:00 | Muss gleich los, erinner mich in zwei Stunden an den Müll
# A time in the topic changes nothing once the reminder has its own.
2026-12-31 09:00 | Erinner mich morgen um 9 daran, dass ich um 10 zum Arzt muss.
2026-12-30 19:00 | Erinner mich heute Abend an das Meeting morgen um 9.
2026-12-30 17:00 | Remind me at 5pm to ask Bob if he is coming at 6
2026-12-30 17:00 | Kannst du mich um 17 Uhr daran erinnern, dass ich um 18 Uhr zum Arzt muss?
2026-12-30 18:00 | Erinner mich um 18 Uhr daran, die Folien für morgen zu machen
# English
2026-12-30 16:00 | Remind me in two hours to take out the trash.
2026-12-30 14:05 | Remind me in 5 minutes to check the public fixture release checklist.
2026-12-30 14:30 | remind me in half an hour to call mom
2026-12-30 15:30 | Remind me in an hour and a half to call mom
2026-12-30 14:15 | Remind me in a quarter of an hour to call mom
2026-12-30 16:00 | remind me to call mom in 2 hours
2026-12-30 17:00 | Remind me to call mom at 5pm.
2026-12-31 09:00 | Remind me to call mom tomorrow at 9am, please
2026-12-31 09:00 | Can you remind me tomorrow at 9 to call mom?
2026-12-30 21:00 | Could you please remind me at 9 pm to call mom?
2026-12-31 08:00 | Please remind me tomorrow morning to call mom
2026-12-30 16:00 | Don't forget to remind me in two hours to call mom
2026-12-30 16:00 | I want you to remind me in two hours to call mom
2026-12-30 16:00 | I'd like you to remind me in two hours about the report
2026-12-30 14:10 | Remind me 10 minutes from now to call mom
2026-12-31 17:00 | Remind me tomorrow to call mom at 5pm
2026-12-30 15:00 | remind me to call mom in an hour or so
2026-12-31 12:00 | Remind me at noon tomorrow to call mom
2026-12-31 09:30 | Remind me at half past nine tomorrow to call mom
2026-12-30 16:00 | Remind me in 2 hours not to eat anything
2026-12-30 16:00 | I have to call mom, so remind me in two hours.
# Alarms and timers need no topic.
2026-12-31 07:00 | Weck mich morgen um 7
2026-12-31 07:00 | Weck mich um 7
2026-12-30 14:20 | Weck mich in 20 Minuten
2026-12-31 06:30 | Stell mir bitte einen Wecker auf 6:30 Uhr
2026-12-31 07:00 | Stell den Wecker auf 7
2026-12-31 07:00 | Mach das Licht an und stell den Wecker auf 7
2026-12-31 07:00 | Kannst du mir einen Wecker auf 7 stellen?
2026-12-30 14:10 | Mach mir einen Timer auf 10 Minuten
2026-12-30 14:05 | Stell einen 5-Minuten-Timer
2026-12-31 09:00 | Mach mir eine Erinnerung für morgen 9 Uhr an den Zahnarzt
2026-12-31 09:00 | Leg mir eine Erinnerung für morgen 9 Uhr an: Zahnarzt
2026-12-31 07:00 | Wake me up at 7
2026-12-30 14:10 | Set a timer for 10 minutes
2026-12-30 14:10 | set a 10 minute timer
2026-12-31 07:00 | Set an alarm for 7am
2026-12-30 17:00 | Set a reminder for 5pm to call mom
2026-12-30 17:00 | Set a reminder to call mom at 5pm
2026-12-31 09:00 | Can you set a reminder tomorrow at 9 to call mom?
"#,
    );
}

#[test]
fn days_and_times_of_day_are_those_of_the_person() {
    check(
        WEDNESDAY,
        ZURICH,
        "
2026-12-31 09:00 | Erinner mich morgen um 9 an den Müll
2026-12-31 08:00 | Erinner mich morgen früh an den Müll
2026-12-31 07:00 | Erinner mich morgen früh um 7 an den Müll
2026-12-31 08:00 | Erinner mich morgen um 8 Uhr früh an den Müll
2026-12-31 10:00 | Erinner mich morgen Vormittag an den Müll
2026-12-31 12:00 | Erinner mich morgen Mittag an den Müll
2026-12-31 15:00 | Erinner mich morgen Nachmittag um 3 an den Müll
2026-12-31 19:00 | Erinner mich morgen Abend an den Müll
2026-12-31 20:30 | Erinner mich morgen Abend um halb neun an den Müll
2026-12-30 20:00 | Erinner mich heute Abend um 8 an den Müll
2026-12-30 19:00 | Erinner mich heute Abend an den Müll
2026-12-30 15:00 | Erinner mich heute um 3 an den Müll
2026-12-31 02:00 | Erinner mich heute Nacht um 2 an den Müll
2027-01-01 10:15 | Erinner mich übermorgen um 10:15 Uhr an den Müll
2026-12-30 15:00 | Erinner mich um 15 Uhr an den Müll
2026-12-31 09:30 | Erinner mich um 9 Uhr 30 morgen an den Müll
2026-12-31 09:30 | Erinner mich morgen um halb zehn an den Müll
2026-12-31 09:15 | Erinner mich morgen um viertel nach neun an den Müll
2026-12-31 09:45 | Erinner mich morgen um Viertel vor 10 an den Müll
2026-12-31 09:45 | Erinner mich morgen um dreiviertel zehn an den Müll
2026-12-31 09:30 | Erinner mich morgen um 9.30 Uhr an den Müll
2026-12-31 09:00 | Erinner mich morgen gegen 9 an den Müll
2026-12-30 20:00 | Erinner mich um 20 Uhr heute an den Müll
# Weekdays: Wednesday is today.
2027-01-01 09:00 | Erinner mich am Freitag um 9 an den Müll
2027-01-01 09:00 | Erinner mich Freitag um 9 an den Müll
2027-01-01 19:00 | Erinner mich am Freitagabend an den Müll
2027-01-05 09:00 | Erinner mich nächsten Dienstag um 9 an den Müll
2027-01-06 09:00 | Erinner mich nächsten Mittwoch um 9 an den Müll
2027-01-05 09:00 | Erinner mich kommenden Dienstag um 9 an den Müll
2027-01-08 09:00 | Erinner mich nächste Woche Freitag um 9 an den Müll
2027-01-08 09:00 | Erinner mich am Freitag nächste Woche um 9 an den Müll
2027-01-05 15:00 | Remind me next Tuesday at 3pm to call mom
2027-01-01 09:00 | Remind me on Friday at 9 to call mom
2027-01-01 09:00 | Remind me to call mom on Friday at 9.
2026-12-30 20:00 | Remind me tonight at 8 to call mom
2026-12-30 19:00 | Remind me this evening to call mom
2026-12-31 09:00 | Remind me at 9 in the morning to call mom
2027-01-01 09:00 | Remind me the day after tomorrow at 9 to call mom
# Dates, across the new year
2027-01-03 09:00 | Erinner mich am 3. Januar um 9 an die Rechnung
2027-01-03 09:00 | Erinner mich am 3.1. um 9 an die Rechnung
2027-01-03 09:00 | Erinner mich am 03.01.2027 um 9:00 Uhr an die Rechnung
2027-01-03 09:00 | Erinner mich am 3. um 9 an die Rechnung
2026-12-31 23:30 | Erinner mich am 31. Dezember um 23:30 an das Feuerwerk
2027-01-05 09:00 | Erinner mich am Dienstag, den 5. Januar, um 9 an die Rechnung
2027-09-24 09:00 | Erinner mich am 24. September um 9 an den Geburtstag
2027-01-03 09:00 | Remind me on January 3rd at 9am to pay the bill
2027-01-03 09:00 | Remind me on the 3rd of January at 9am to pay the bill
2027-01-03 09:00 | Remind me on 2027-01-03 at 09:00 to pay the bill
2027-01-31 09:00 | Remind me on 1/31 at 9am to pay the bill
",
    );
}

#[test]
fn what_is_left_open_is_asked_about() {
    check(
        WEDNESDAY,
        ZURICH,
        "
# No time, or none that means one moment
?time | Erinner mich an den Müll.
?time | Erinner mich!
?time | Kannst du mich an den Müll erinnern?
?time | Remind me to call mom.
?time | Remind me later to call mom
?time | Erinner mich später an den Müll
?time | Erinner mich nachher nochmal an den Müll
?time | Erinner mich irgendwann an den Müll
?time | Erinner mich in ein paar Stunden an den Müll
?time | Erinner mich in 2-3 Stunden an den Müll
?time | Erinner mich in zwei bis drei Stunden an den Müll
?time | Remind me in a few minutes to call mom
?time | Erinner mich heute an den Müll
?time 2026-12-31 09:00 | Erinner mich morgen an den Müll
?time 2027-01-01 09:00 | Erinner mich am Freitag an den Müll
?time 2026-12-31 09:00 | Remind me tomorrow to call mom
?time | Erinner mich nächste Woche an den Müll
?time | Erinner mich am Wochenende an den Müll
?time | Erinner mich Ende Januar an den Müll
?time | Erinner mich um 9 oder 10 an den Müll
?time | Erinner mich in 2 Stunden 30 an den Müll
?time | Erinner mich in 0 Minuten an den Müll
?time | Erinner mich in 4000000000 Stunden an den Müll
?time | Stell mir einen Wecker
# Before or after noon
?time 2026-12-30 15:00 | Erinner mich um 3 an den Müll
?time 2026-12-31 15:00 | Erinner mich morgen um 3 an den Müll
?time 2026-12-30 21:00 | Erinner mich um 9 an den Müll
?time 2026-12-31 18:00 | Remind me tomorrow at 6 to call mom
?time | Remind me at 9am EST to call mom
?time | Remind me on 1/3 at 9am to call mom
# The time may be that of the appointment.
?time 2026-12-31 09:00 | Erinner mich an den Termin morgen um 9.
?time 2026-12-30 16:00 | Erinner mich an das Meeting in 2 Stunden
?time 2026-12-30 16:00 | Kannst du mich an das Meeting um 16 Uhr erinnern?
?time 2026-12-30 17:00 | Remind me about the meeting at 5pm
?time 2026-12-30 20:00 | Remind me to book a table for 8pm
?time 2026-12-31 09:00 | Remind me to prepare for the meeting tomorrow at 9am
?time 2026-12-30 18:00 | Erinner mich um 18 Uhr an die Präsentation morgen
?time 2026-12-30 17:00 | Remind me to be at the airport at 5pm
?time 2026-12-30 16:00 | Erinner mich daran, in zwei Stunden den Müll rauszubringen
# Past
?past | Erinner mich heute um 13 Uhr an den Müll
?past 2026-12-31 13:55 | Erinner mich um 13:55 Uhr an den Müll
?past | Erinner mich heute früh an den Müll
?past | Erinner mich am 3.1.2020 um 9 an den Müll
?time | Erinner mich am 31. Februar um 9 an den Müll
?time | Erinner mich am Montag, den 5. Januar, um 9 an den Müll
?time 2027-12-29 09:00 | Erinner mich am 29. Dezember um 9 an den Müll
# No topic
?topic 2026-12-30 16:00 | Erinner mich in zwei Stunden.
?topic 2026-12-30 16:00 | Erinner mich in zwei Stunden daran.
?topic 2026-12-30 16:00 | Remind me in two hours
?time 2026-12-30 16:00 | Remind me about it in two hours please
?topic 2026-12-30 17:00 | Set a reminder for 5pm
?topic 2026-12-30 16:00 | Kannst du mir in 2 Stunden eine Erinnerung schicken?
?topic 2026-12-30 16:00 | Wie spät ist es gerade eigentlich? Erinner mich in zwei Stunden daran.
# It hangs on something else
?condition | Erinner mich an den Müll, wenn ich zuhause bin
?condition | Erinner mich, wenn ich zuhause bin, an den Müll
?condition 2026-12-30 16:00 | Erinner mich in zwei Stunden an den Müll, falls es nicht regnet
?condition 2026-12-30 16:00 | Wenn es regnet, erinner mich in zwei Stunden an den Schirm
?condition | Erinner mich vor dem Termin an die Unterlagen
?condition | Erinner mich rechtzeitig an den Termin
?condition 2026-12-31 09:00 | Erinner mich morgen um 9 an den Termin, am besten eine Stunde vorher
?condition | Remind me to call mom when I get home
?condition 2026-12-30 17:00 | Remind me at 5pm to call Bob if it rains
?condition | Remind me an hour before the meeting
# Again and again
?repeats | Erinner mich jeden Morgen um 8 an die Tabletten
?repeats | Erinner mich täglich um 8 an die Tabletten
?repeats | Erinner mich alle 2 Stunden ans Trinken
?repeats | Erinner mich montags um 8 an die Tonne
?repeats 2026-12-30 20:00 | Erinner mich um 20 Uhr an die Tabletten, jeden Tag
?repeats | Remind me every day at 8am to take my pills
?repeats 2026-12-30 20:00 | Remind me at 8pm to take my pills every day
# Several
?several 2026-12-30 15:00 | Erinner mich in einer Stunde an den Müll und in zwei Stunden an die Wäsche
?several | Erinner mich um 15 Uhr und um 16 Uhr an den Müll
?several 2026-12-31 09:00 | Erinner mich morgen um 9 an den Müll, Freitag um 10 an die Rechnung
?several | Erinner mich in 1 Stunde an den Müll. Erinner mich in 2 Stunden an die Wäsche.
# Taken back, or not said plainly
?unclear 2026-12-30 16:00 | Erinner mich in zwei Stunden an den Müll. Nein, lieber in drei.
?unclear 2026-12-30 16:00 | Erinner mich in zwei Stunden an den Müll. Oder um 18 Uhr?
?unclear 2026-12-30 16:00 | Erinner mich in zwei Stunden an den Müll. Und an die Wäsche.
?unclear | Weck mich morgen um 7, nicht um 6
?unclear | Erinner mich lieber erst in 3 Stunden an den Müll
?unclear | Erinner mich um 15 statt 16 Uhr an den Müll
?unclear 2026-12-30 16:00 | Remind me in two hours to call mom. Actually, never mind.
?unclear 2026-12-30 16:00 | Erinnerst du mich in zwei Stunden an den Müll?
?unclear 2026-12-30 16:00 | Du sollst mich in zwei Stunden an den Müll erinnern
?unclear 2026-12-30 16:00 | Ich möchte in zwei Stunden an den Müll erinnert werden
?unclear 2026-12-30 14:10 | Sag mir in 10 Minuten Bescheid
?unclear 2026-12-30 14:10 | Kannst du mir in 10 Minuten Bescheid geben?
?unclear 2026-12-30 14:10 | Ping me in 10 minutes
?unclear 2026-12-30 17:00 | Don't let me forget at 5pm to call mom
?unclear 2026-12-31 09:00 | Ich brauche morgen um 9 eine Erinnerung an den Zahnarzt
?unclear 2026-12-30 18:00 | Stell die Erinnerung auf 18 Uhr
?unclear 2026-12-30 14:10 | Timer 10 Minuten
?unclear 2026-12-30 16:00 | Schreib einen Test für diesen Fall: erinner mich in zwei Stunden an den Müll
?unclear 2026-12-30 16:00 | Mama hat gesagt, der Müll muss raus, erinner mich in zwei Stunden daran
",
    );
}

#[test]
fn what_is_no_request_is_left_alone() {
    check(
        WEDNESDAY,
        ZURICH,
        r#"
# What happened
- | Ich hab dich gestern erinnert.
- | Du hast mich gestern um 9 nicht an den Müll erinnert!
- | Hast du mich vor zwei Stunden an den Müll erinnert?
- | Du solltest mich doch in zwei Stunden an den Müll erinnern
- | You were supposed to remind me at 5pm to call mom
- | You didn't remind me at 5pm to call mom
# To remember
- | Ich erinnere mich an den Sommer in zwei Wochen am Meer
- | Daran erinnere ich mich gut, morgen um 9 geht's los
- | Erinnere mich gut an den Urlaub vor zwei Jahren
- | Erinnerst du dich an morgen um 9?
- | Das erinnert mich an den Film, der in 2 Stunden läuft
- | You remind me of my brother in 2 years
- | This song reminds me of last summer at 5pm
# What somebody else said, quotations, code
- | Er schrieb: „Erinner mich in zwei Stunden an den Müll.“
- | Er sagte, erinner mich in zwei Stunden an den Müll
- | Peter meinte: erinner mich in zwei Stunden an den Müll
- | > Erinner mich in zwei Stunden an den Müll\nWas meinst du dazu?
- | She said "remind me in two hours to call mom" and left
- | She said remind me in two hours to call mom
- | Was macht `remind me in 2 hours to call mom` genau?
- | ```\nremind me in 2 hours to call mom\n```
- | Er sagt 'erinner mich in zwei Stunden an den Müll'
# Refused, cancelled
- | Erinner mich nicht in zwei Stunden an den Müll
- | Erinner mich bitte nie wieder an den Müll
- | Don't remind me in two hours to call mom
- | You don't need to remind me at 5pm
- | Du brauchst mich morgen um 9 nicht zu erinnern
- | Lösch die Erinnerung morgen um 9
- | Cancel the reminder at 5pm
- | Stell den Wecker aus
- | Ich will nicht, dass du mich in 2 Stunden erinnerst
- | Keinen Wecker stellen
- | Nicht wecken!
# Supposed
- | Wenn ich sage, erinner mich in zwei Stunden, was machst du dann?
- | Angenommen, ich sage: erinner mich in zwei Stunden an den Müll
- | Zum Beispiel: erinner mich in zwei Stunden an den Müll
- | What happens if I say remind me in two hours to call mom?
- | For example, remind me in two hours to call mom
- | Was passiert bei erinner mich in zwei Stunden an den Müll?
- | Wie kann ich mich in zwei Stunden erinnern lassen?
- | Wenn du mich in 2 Stunden erinnerst, kriegst du einen Keks
# An answer is wanted now
- | Erinner mich, was wir gestern besprochen haben
- | Remind me what we decided yesterday at 5pm
- | Remind me again why we do this at 9
- | Remind me: what is the capital of France?
# Somebody else reminds or is reminded
- | Erinner Peter morgen um 9 an den Termin
- | Remind him at 5pm to call mom
- | Peter soll mich morgen um 9 an den Termin erinnern
- | Ich muss Peter morgen um 9 an den Termin erinnern
- | Meine Uhr kann mich in zwei Stunden an den Müll erinnern
- | The app will remind me in two hours to call mom
- | Ich stell mir einen Wecker auf 7
- | Bitte Peter morgen um 9 an den Termin erinnern
# About software
- | Add a reminder feature to the app by tomorrow at 9
- | Create a timer component
- | Der Timer auf 10 Minuten läuft
- | Bau eine Funktion, die mich in zwei Stunden erinnert
# A time without a request
- | Bitte Testbericht in 2 Minuten prüfen.
- | In zwei Stunden muss ich los.
- | Der Zug fährt morgen um 9.
- | Treffen wir uns in einer Stunde?
- | The meeting is in 2 hours
- | 👍
"#,
    );
    assert_eq!(reading("", WEDNESDAY, chrono_tz::UTC), "-");
}

#[test]
fn the_time_of_the_message_decides() {
    // In the evening "um 7" is the next morning, and "um 9" may be tonight.
    check(
        "2026-12-30 20:15",
        ZURICH,
        "
2026-12-31 07:00 | Erinner mich um 7 an den Müll
?time 2026-12-30 21:00 | Erinner mich um 9 an den Müll
2026-12-31 09:00 | Erinner mich um 9 Uhr morgens an den Müll
2026-12-31 08:00 | Erinner mich um 8 an den Müll
2026-12-31 08:00 | Remind me at 8am to call mom
2026-12-31 08:00 | Remind me in the morning to call mom
?past | Erinner mich heute Abend an den Müll
2026-12-30 21:00 | Erinner mich heute um 9 an den Müll
2026-12-31 00:00 | Erinner mich um Mitternacht an das Feuerwerk
",
    );
    check(
        "2026-12-30 08:10",
        ZURICH,
        "
2026-12-30 09:00 | Erinner mich um 9 an den Müll
2026-12-30 12:00 | Erinner mich um 12 an den Müll
?time 2026-12-30 20:00 | Erinner mich um 8 an den Müll
2026-12-30 09:00 | Erinner mich heute Morgen um 9 an den Müll
2026-12-30 15:00 | Remind me at 3pm to call mom
",
    );
    // After midnight "morgen" is the day that has begun, or the next.
    check(
        "2026-12-30 01:30",
        ZURICH,
        "
?time 2026-12-30 09:00 | Erinner mich morgen um 9 an den Müll
2026-12-30 09:00 | Erinner mich um 9 an den Müll
2026-12-30 09:00 | Erinner mich heute um 9 an den Müll
2026-12-30 03:30 | Erinner mich in zwei Stunden an den Müll
",
    );
    // The last evening of the year
    check(
        "2026-12-31 23:30",
        ZURICH,
        "
2027-01-01 00:30 | Erinner mich in einer Stunde an die Neujahrsgrüsse
2027-01-01 10:00 | Erinner mich morgen um 10 an die Neujahrsgrüsse
2027-01-02 10:00 | Erinner mich am 2. Januar um 10 an die Neujahrsgrüsse
",
    );
}

#[test]
fn next_tuesday_is_set_only_where_it_means_one_day() {
    // On a Monday it is tomorrow or in eight days.
    check(
        "2026-12-28 10:00",
        ZURICH,
        "
?time 2027-01-05 09:00 | Erinner mich nächsten Dienstag um 9 an den Müll
?time 2027-01-05 09:00 | Remind me next Tuesday at 9 to call mom
2026-12-29 09:00 | Erinner mich am Dienstag um 9 an den Müll
2026-12-29 09:00 | Erinner mich diesen Dienstag um 9 an den Müll
2027-01-05 09:00 | Erinner mich nächste Woche Dienstag um 9 an den Müll
2027-01-04 09:00 | Erinner mich nächsten Montag um 9 an den Müll
",
    );
    // On a Tuesday it is in a week, and "am Dienstag" may be today.
    check(
        "2026-12-29 10:00",
        ZURICH,
        "
2027-01-05 09:00 | Erinner mich nächsten Dienstag um 9 an den Müll
?time 2027-01-05 09:00 | Erinner mich am Dienstag um 9 an den Müll
",
    );
    check(
        "2027-01-01 10:00",
        ZURICH,
        "
2027-01-05 09:00 | Erinner mich nächsten Dienstag um 9 an den Müll
?time 2027-01-10 09:00 | Erinner mich nächsten Sonntag um 9 an den Müll
",
    );
}

#[test]
fn a_change_of_clocks_moves_no_reminder() {
    // The clocks go forward at two on 28 March 2027: there is no half past two that night.
    check(
        "2027-03-27 20:00",
        ZURICH,
        "
2027-03-28 09:00 | Erinner mich morgen um 9 an den Müll
2027-03-28 20:00 | Erinner mich in einem Tag an den Müll
2027-03-28 21:00 | Erinner mich in 24 Stunden an den Müll
2027-03-28 04:00 | Erinner mich in 7 Stunden an den Müll
?time 2027-03-28 03:30 | Erinner mich morgen um 02:30 an den Müll
",
    );
    // They go back at three on 31 October 2027: half past two comes twice, and the first is meant.
    check(
        "2027-10-30 20:00",
        ZURICH,
        "
2027-10-31 09:00 | Erinner mich morgen um 9 an den Müll
2027-10-31 19:00 | Erinner mich in 24 Stunden an den Müll
2027-10-31 02:30 | Erinner mich morgen um 02:30 an den Müll
",
    );
}

#[test]
fn the_zone_of_the_person_counts() {
    check(
        WEDNESDAY,
        "America/New_York",
        "
2026-12-31 09:00 | Remind me tomorrow at 9am to call mom
2026-12-30 17:00 | Remind me at 5pm to call mom
",
    );
    check(
        "2026-12-30 23:30",
        "Asia/Tokyo",
        "
2026-12-31 09:00 | Remind me tomorrow at 9am to call mom
2026-12-31 00:30 | Remind me in one hour to call mom
",
    );
    // One moment, two zones: nine in the morning comes eight hours earlier in Tokyo.
    let at = |zone: Tz| match read(
        "Erinner mich morgen um 9 an den Müll",
        1_798_639_200_000,
        zone,
    ) {
        Reading::Set { at, .. } => at,
        _ => 0,
    };
    assert_eq!(
        at(chrono_tz::Europe::Zurich) - at(chrono_tz::Asia::Tokyo),
        8 * 3_600_000
    );
}

/// What a reminder set by this message says.
fn text(message: &str) -> String {
    match read(message, 1_798_617_600_000, chrono_tz::Europe::Zurich) {
        Reading::Set { text, .. } => text,
        reading => format!("{reading:?}"),
    }
}

#[test]
fn the_text_is_what_the_person_wrote() {
    assert_eq!(
        text("Hallo!  Erinner mich in   zwei Stunden\tan den Müll. Und wie wird das Wetter?"),
        "Erinner mich in zwei Stunden an den Müll."
    );
    assert_eq!(
        text("Ich muss die Wäsche aufhängen! Erinner mich in einer Stunde daran."),
        "Ich muss die Wäsche aufhängen! Erinner mich in einer Stunde daran."
    );
    assert_eq!(
        text("Erinner mich in 2 Stunden an:\n- Müll\n- Wäsche"),
        "Erinner mich in 2 Stunden an: - Müll - Wäsche"
    );
    let long = text(&format!(
        "Erinner mich in zwei Stunden an {}",
        "Müll 😀 ".repeat(60)
    ));
    assert!(long.encode_utf16().count() <= 200, "{long}");
    assert!(long.starts_with("Erinner mich in zwei Stunden an Müll 😀") && long.ends_with('…'));
}

#[test]
fn a_long_text_is_never_read_as_an_order() {
    let more = "Noch ein Satz aus dem Text. ";
    let zone = chrono_tz::Europe::Zurich;
    let reading = |more: String| {
        let message = format!("Erinner mich in zwei Stunden an den Müll. {more}");
        read(&message, 1_798_617_600_000, zone)
    };
    assert!(matches!(reading(more.into()), Reading::Set { .. }));
    assert!(matches!(reading(more.repeat(80)), Reading::Ask { .. }));
    // Marks without an end cost no more than the first part of a message.
    assert_eq!(
        read(&"„".repeat(200_000), 1_798_617_600_000, zone),
        Reading::Nothing
    );
}
