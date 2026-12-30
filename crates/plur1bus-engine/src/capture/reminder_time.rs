//! The time of a reminder as people say it, in German and English: "in zwei Stunden", "morgen früh",
//! "am 3. Januar um halb zehn", "next Tuesday at 3pm".
//!
//! A phrase is taken apart first and set against the moment of the message second, in the time zone of
//! the person. What can be meant in two ways is not chosen between: it comes back as a doubt, with the
//! likelier moment where there is one.

use chrono::{
    DateTime, Datelike, Days, Duration, LocalResult, Months, NaiveDate, NaiveDateTime, NaiveTime,
    TimeZone, Timelike, Weekday,
};
use chrono_tz::Tz;

use super::reminder_request::{goes_on, Why};
use super::reminder_words::{mark, word, Token};

const MINUTE: i64 = 60_000;
const DAY: u32 = 24 * 60;
/// Where a day is named without a time: the moment to suggest.
const NINE: u32 = 9 * 60;
/// A time of day that has passed means the next day, up to so many minutes ahead. "At 3pm" five
/// minutes after three is a slip.
const NEXT_DAY: i64 = 20 * 60;
/// Nobody asks for a reminder further ahead in one sentence.
const HORIZON_DAYS: i64 = 5 * 366;

/// A time as it was said: every part at most once.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Spoken {
    after: Option<Span>,
    day: Option<Day>,
    /// The weekday beside a date. They have to agree.
    weekday: Option<Weekday>,
    next_week: bool,
    part: Option<Part>,
    /// "Abends" by itself is a habit as much as this evening.
    habit: bool,
    clock: Option<Clock>,
    doubt: Option<Why>,
}

/// From now on. Hours are hours; days are days of the calendar, so three days from now is the same time
/// of day after the clocks have changed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Span {
    ms: i64,
    days: u64,
    months: u32,
}

#[derive(Clone, Copy, Debug)]
enum Day {
    /// Today, tomorrow, the day after.
    In(u32),
    /// "am Dienstag", "this Tuesday"
    Coming(Weekday),
    /// "nächsten Dienstag": the coming one, or the one of next week.
    Next(Weekday),
    /// Day, month and, if named, the year.
    Date(u32, u32, Option<i32>),
    /// "am 3."
    OfMonth(u32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Morning,
    Forenoon,
    Noon,
    Afternoon,
    Evening,
    Night,
}

#[derive(Clone, Copy, Debug)]
struct Clock {
    hour: u32,
    minute: u32,
    /// Only one time of day can be meant: "15 Uhr", "9pm", "07:30".
    sure: bool,
    /// Said without more, this hour is as likely one after noon.
    small: bool,
}

const PARTS: [(Part, &[&str]); 6] = [
    (Part::Morning, &["frueh", "morning"]),
    (Part::Forenoon, &["vormittag"]),
    (Part::Noon, &["mittag"]),
    (Part::Afternoon, &["nachmittag", "afternoon"]),
    (Part::Evening, &["abend", "evening"]),
    (Part::Night, &["nacht", "night"]),
];
/// From Monday on. Two letters are a day only after "am" or "nächsten".
const WEEKDAYS: [&str; 7] = [
    "montag monday mon mo",
    "dienstag tuesday tues tue di",
    "mittwoch wednesday wed mi",
    "donnerstag thursday thurs thu do",
    "freitag friday fri fr",
    "samstag saturday sonnabend sat sa",
    "sonntag sunday sun so",
];
const MONTHS: [&str; 12] = [
    "januar january jaenner jan",
    "februar february feb",
    "maerz march mrz mar",
    "april apr",
    "mai may",
    "juni june jun",
    "juli july jul",
    "august aug",
    "september sept sep",
    "oktober october okt oct",
    "november nov",
    "dezember december dez dec",
];
const SMALL: [&str; 20] = [
    "null zero",
    "eins ein eine einer einem einen one",
    "zwei zwo two",
    "drei three",
    "vier four",
    "fuenf five",
    "sechs six",
    "sieben seven",
    "acht eight",
    "neun nine",
    "zehn ten",
    "elf eleven",
    "zwoelf twelve",
    "dreizehn thirteen",
    "vierzehn fourteen",
    "fuenfzehn fifteen",
    "sechzehn sixteen",
    "siebzehn seventeen",
    "achtzehn eighteen",
    "neunzehn nineteen",
];
const TENS: [&str; 8] = [
    "zwanzig twenty",
    "dreissig thirty",
    "vierzig forty",
    "fuenfzig fifty",
    "sechzig sixty",
    "siebzig seventy",
    "achtzig eighty",
    "neunzig ninety",
];

fn index(names: &[&str], word: &str) -> Option<usize> {
    names
        .iter()
        .position(|names| names.split(' ').any(|name| name == word))
}

fn digits(word: &str) -> Option<u32> {
    word.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| word.parse().ok())?
}

/// A whole number in digits or in words below a hundred.
fn count(word: &str) -> Option<u32> {
    let tens = |word: &str| index(&TENS, word).map(|at| (at + 2) * 10);
    let named = index(&SMALL, word).or_else(|| tens(word)).or_else(|| {
        // "twenty-five", "fünfundzwanzig"
        let (unit, ten) = match word.split_once('-') {
            Some((ten, unit)) => (unit, ten),
            None => word.split_once("und")?,
        };
        let unit = index(&SMALL, unit).filter(|unit| (1..=9).contains(unit))?;
        Some(tens(ten)? + unit)
    });
    named.map_or_else(|| digits(word), |number| u32::try_from(number).ok())
}

#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Unit {
    Second,
    Minute,
    Hour,
    Day,
    Week,
    Month,
    Year,
}

fn unit(word: &str) -> Option<Unit> {
    Some(match word {
        "sekunde" | "sekunden" | "sek" | "s" | "second" | "seconds" | "sec" | "secs" => {
            Unit::Second
        }
        "minute" | "minuten" | "min" | "mins" | "m" | "minutes" => Unit::Minute,
        "stunde" | "stunden" | "std" | "stdn" | "h" | "hour" | "hours" | "hr" | "hrs" => Unit::Hour,
        "tag" | "tage" | "tagen" | "d" | "day" | "days" => Unit::Day,
        "woche" | "wochen" | "week" | "weeks" => Unit::Week,
        "monat" | "monate" | "monaten" | "month" | "months" => Unit::Month,
        "jahr" | "jahre" | "jahren" | "year" | "years" => Unit::Year,
        _ => return None,
    })
}

/// Whether a word names a length of time or the device that measures it.
pub(super) fn measures(word: &str) -> bool {
    unit(word).is_some() || matches!(word, "timer" | "wecker" | "alarm")
}

pub(super) fn month(word: &str) -> Option<u32> {
    index(&MONTHS, word).and_then(|at| u32::try_from(at + 1).ok())
}

fn weekday(word: &str, led: bool) -> Option<Weekday> {
    let at = index(&WEEKDAYS, word).filter(|_| led || word.len() > 2)?;
    Weekday::try_from(u8::try_from(at).ok()?).ok()
}

/// The part of a day a word names, and whether as a habit: "abend", "abends".
fn part(word: &str) -> Option<(Part, bool)> {
    let named = |word: &str| {
        PARTS
            .iter()
            .find(|(_, names)| names.contains(&word))
            .map(|(part, _)| *part)
    };
    match word {
        "morgens" | "fruehmorgens" => Some((Part::Morning, true)),
        word => named(word).map(|part| (part, false)).or_else(|| {
            let habit = word.strip_suffix('s').and_then(named)?;
            (habit != Part::Morning).then_some((habit, true))
        }),
    }
}

impl Spoken {
    fn doubtful(why: Why) -> Self {
        Self {
            doubt: Some(why),
            ..Self::default()
        }
    }
    fn on(day: Day) -> Self {
        Self {
            day: Some(day),
            ..Self::default()
        }
    }
    fn at(clock: Clock) -> Self {
        Self {
            clock: Some(clock),
            ..Self::default()
        }
    }
    fn today(part: Part) -> Self {
        Self {
            part: Some(part),
            ..Self::on(Day::In(0))
        }
    }

    /// Whether it comes again and again.
    pub(super) fn repeats(&self) -> bool {
        self.doubt == Some(Why::Repeats)
    }
    /// Whether a moment is named, and not a day alone.
    pub(super) fn exact(&self) -> bool {
        self.after.is_some() || self.clock.is_some()
    }
    pub(super) fn dated(&self) -> bool {
        self.day.is_some() || self.next_week || self.after.is_some()
    }
    pub(super) fn day_alone(&self) -> bool {
        self.dated() && !self.exact() && self.part.is_none()
    }

    /// Take over another part of the same time. `false`: it is a second time, and nothing is taken.
    pub(super) fn absorb(&mut self, more: Self) -> bool {
        let clash = self.after.is_some() && more.after.is_some()
            || self.part.is_some() && more.part.is_some()
            || self.clock.is_some() && more.clock.is_some();
        let (day, weekday) = match (self.day, more.day) {
            (Some(Day::Coming(name)), Some(date @ (Day::Date(..) | Day::OfMonth(_))))
            | (Some(date @ (Day::Date(..) | Day::OfMonth(_))), Some(Day::Coming(name))) => {
                (Some(date), Some(name))
            }
            (Some(_), Some(_)) => return false,
            (known, other) => (known.or(other), self.weekday.or(more.weekday)),
        };
        if clash {
            return false;
        }
        *self = Self {
            after: self.after.or(more.after),
            day,
            weekday,
            next_week: self.next_week || more.next_week,
            part: self.part.or(more.part),
            habit: self.habit || more.habit,
            clock: self.clock.or(more.clock),
            doubt: self.doubt.or(more.doubt),
        };
        true
    }
}

/// The time that begins at this token, and the token after it. For an alarm or a timer (`order`) it may
/// follow "auf", "für" and "for" as well.
pub(super) fn phrase(t: &[Token], at: usize, order: bool) -> Option<(Spoken, usize)> {
    let (mut spoken, mut end) = piece(t, at, &Spoken::default(), order)?;
    loop {
        let mut from = end;
        while matches!(
            word(t, from),
            "," | "so"
                | "ca"
                | "circa"
                | "etwa"
                | "ungefaehr"
                | "genau"
                | "puenktlich"
                | "exactly"
                | "sharp"
        ) {
            from += 1;
        }
        match piece(t, from, &spoken, order) {
            Some((more, next)) if spoken.absorb(more) => end = next,
            _ => return Some((spoken, end)),
        }
    }
}

/// One part of a time. What was said before it decides what "morgen" and "früh" are.
fn piece(t: &[Token], at: usize, known: &Spoken, order: bool) -> Option<(Spoken, usize)> {
    let w = |ahead: usize| word(t, at + ahead);
    let doubt = |why: Why, length: usize| Some((Spoken::doubtful(why), at + length));
    let names_day =
        |name: &str| weekday(name, false).is_some() || part(name).is_some() || name == "morgen";
    match w(0) {
        "jeden" | "jede" | "jedes" | "jeder" | "every" | "each" => {
            return doubt(
                Why::Repeats,
                1 + usize::from(names_day(w(1)) || unit(w(1)).is_some()),
            );
        }
        "taeglich" | "woechentlich" | "monatlich" | "jaehrlich" | "stuendlich" | "werktags"
        | "daily" | "weekly" | "monthly" | "yearly" | "hourly" => return doubt(Why::Repeats, 1),
        "alle" if count(w(1)).is_some() || unit(w(1)).is_some() || w(1) == "paar" => {
            return doubt(Why::Repeats, 2);
        }
        "zwischen" | "between" if count(w(1)).is_some() => return doubt(Why::Time, 2),
        "irgendwann" | "demnaechst" | "sometime" | "eventually" | "wochenende" | "weekend" => {
            return doubt(Why::Time, 1);
        }
        "am" | "on" if matches!(w(1), "wochenende" | "weekend") => return doubt(Why::Time, 2),
        "ende" | "anfang" | "mitte" | "end" | "beginning" | "start" | "middle"
            if month(w(1)).is_some()
                || matches!(
                    w(1),
                    "der" | "des" | "of" | "naechster" | "naechsten" | "dieser"
                ) =>
        {
            return doubt(Why::Time, 1);
        }
        // No time, and nothing against one beside it: "nachher um 15 Uhr".
        "spaeter" | "nachher" | "gleich" | "bald" | "later" | "soon" => {
            return Some((Spoken::default(), at + 1))
        }
        _ => {}
    }
    span(t, at, order)
        .or_else(|| day(t, at, known, order))
        .or_else(|| part_of_day(t, at, known))
        .or_else(|| clock(t, at, order))
}

/// "in zwei Stunden", "in half an hour", "10 minutes from now", "auf 10 Minuten".
fn span(t: &[Token], at: usize, order: bool) -> Option<(Spoken, usize)> {
    let w = |at: usize| word(t, at);
    let led = matches!(w(at), "in" | "nach" | "after")
        || order && matches!(w(at), "auf" | "fuer" | "for" | "von" | "of" | "ueber");
    let from = at + usize::from(led);
    let numeral = |at: usize| w(at).starts_with(|c: char| c.is_ascii_digit());
    if led {
        // "in ein paar Minuten", "in den nächsten Stunden", "in 2 bis 3 Stunden", "in 2-3 Stunden"
        let vague = match (w(from), w(from + 1)) {
            (
                "ein" | "a" | "the",
                "paar" | "few" | "couple" | "bit" | "while" | "moment" | "next",
            )
            | ("den" | "der", "naechsten" | "naechster") => 2,
            ("paar" | "einigen" | "einige" | "mehreren" | "wenigen" | "kuerze" | "baelde", _)
            | ("several" | "some" | "few", _) => 1,
            (amount, _) if numeral(from) && amount.contains('-') => 1,
            (amount, "bis" | "oder" | "to" | "or" | "-" | "–") if count(amount).is_some() => 3,
            _ => 0,
        };
        if vague > 0 {
            let mut end = from + vague;
            while w(end) == "of" || unit(w(end)).is_some() || count(w(end)).is_some() {
                end += 1;
            }
            return Some((Spoken::doubtful(Why::Time), end));
        }
    }
    let (span, end) = lengths(t, from)?;
    // "in 2 Stunden 30 an …": half an hour more, or thirty of something.
    if unit(w(end - 1)) == Some(Unit::Hour) && numeral(end) {
        return Some((Spoken::doubtful(Why::Time), end + 1));
    }
    let now = matches!(
        (w(end), w(end + 1)),
        ("from", "now") | ("ab" | "von", "jetzt")
    );
    (led || order || now).then_some(())?;
    let spoken = Spoken {
        after: Some(span),
        doubt: (span == Span::default()).then_some(Why::Time),
        ..Spoken::default()
    };
    Some((spoken, end + if now { 2 } else { 0 }))
}

/// The token after a length of time that begins here.
pub(super) fn length_end(t: &[Token], at: usize) -> Option<usize> {
    lengths(t, at).map(|(_, end)| end)
}

/// "zwei Stunden (und) 15 Minuten", "1h30", "an hour and a half".
fn lengths(t: &[Token], at: usize) -> Option<(Span, usize)> {
    let mut span = Span::default();
    let mut end = at;
    let mut above: Option<Unit> = None;
    loop {
        let from =
            end + usize::from(above.is_some() && matches!(word(t, end), "und" | "and" | ","));
        let next = length(t, from).filter(|(_, unit, _)| above.is_none_or(|above| *unit < above));
        let Some((amount, unit, next)) = next else {
            return above.map(|_| (span, end));
        };
        let whole = amount.fract() == 0.;
        match unit {
            Unit::Month | Unit::Year => {
                let months = if unit == Unit::Year {
                    amount * 12.
                } else {
                    amount
                };
                (months.fract() == 0. && months <= 1200.).then_some(())?;
                span.months += months as u32;
            }
            Unit::Day | Unit::Week if whole => {
                span.days += (amount.min(1e6) * if unit == Unit::Week { 7. } else { 1. }) as u64;
            }
            _ => {
                let minutes = match unit {
                    Unit::Second => 1. / 60.,
                    Unit::Minute => 1.,
                    Unit::Hour => 60.,
                    Unit::Day => f64::from(DAY),
                    _ => f64::from(7 * DAY),
                };
                span.ms += (amount * minutes * MINUTE as f64).round() as i64;
            }
        }
        above = Some(unit);
        end = next;
        // "1h30"
        if unit == Unit::Hour && t.get(end).is_some_and(|token| token.joined) {
            let minutes =
                digits(word(t, end)).filter(|m| *m < 60 && self::unit(word(t, end + 1)).is_none());
            if let Some(minutes) = minutes {
                span.ms += i64::from(minutes) * MINUTE;
                return Some((span, end + 1));
            }
        }
    }
}

/// One amount with its unit.
fn length(t: &[Token], at: usize) -> Option<(f64, Unit, usize)> {
    let w = |at: usize| word(t, at);
    let article = |at: usize| {
        matches!(
            w(at),
            "a" | "an" | "einer" | "eine" | "einem" | "einen" | "ein" | "ner" | "'ner"
        )
    };
    // "einer halben Stunde", "half an hour", "three quarters of an hour", "einer Viertelstunde"
    let from = at + usize::from(article(at));
    let (part, next) = match (w(from), w(from + 1)) {
        ("viertelstunde", _) => return Some((0.25, Unit::Hour, from + 1)),
        ("dreiviertelstunde", _) => return Some((0.75, Unit::Hour, from + 1)),
        ("three", "quarters") => (0.75, from + 2),
        ("halbe" | "halben" | "halbes" | "half", _) => (0.5, from + 1),
        ("viertel" | "quarter", _) => (0.25, from + 1),
        ("dreiviertel", _) => (0.75, from + 1),
        _ => (0., from),
    };
    if part > 0. {
        let next = next + usize::from(w(next) == "of");
        let next = next + usize::from(article(next));
        return unit(w(next)).map(|unit| (part, unit, next + 1));
    }
    let mut next = at + 1;
    let mut amount = match w(at) {
        "anderthalb" => 1.5,
        _ if article(at) => 1.,
        word => match word.strip_suffix("einhalb") {
            Some(whole) => f64::from(count(whole.strip_suffix("und").unwrap_or(whole))?) + 0.5,
            None => match (count(word), word.split_once(':')) {
                (Some(whole), _) => f64::from(whole),
                // "1:30 Stunden"
                (_, Some((hours, minutes))) if unit(w(next)) == Some(Unit::Hour) => {
                    f64::from(digits(hours)?)
                        + f64::from(digits(minutes).filter(|m| *m < 60)?) / 60.
                }
                _ => decimal(word)?,
            },
        },
    };
    let half = |at: usize| w(at) == "and" && w(at + 1) == "a" && w(at + 2) == "half";
    if half(next) {
        (amount, next) = (amount + 0.5, next + 3);
    }
    next += usize::from(w(next) == "-");
    let unit = unit(w(next))?;
    next += 1;
    // "10 Min."
    next += usize::from(w(next) == "." && next + 1 < t.len());
    if half(next) {
        (amount, next) = (amount + 0.5, next + 3);
    }
    Some((amount, unit, next))
}

/// "1,5", "2.75"
fn decimal(word: &str) -> Option<f64> {
    let (whole, part) = word.split_once([',', '.'])?;
    let few = |word: &str| (1..7).contains(&word.len()) && word.bytes().all(|b| b.is_ascii_digit());
    (few(whole) && few(part)).then(|| format!("{whole}.{part}").parse().ok())?
}

/// "heute", "am Dienstag", "nächste Woche", "am 3. Januar 2027", "on the 3rd".
fn day(t: &[Token], at: usize, known: &Spoken, order: bool) -> Option<(Spoken, usize)> {
    let w = |at: usize| word(t, at);
    let lead = matches!(w(at), "am" | "on")
        || order && matches!(w(at), "fuer" | "for" | "auf" | "zu" | "zum");
    let mut from = at + usize::from(lead);
    let named = match w(from) {
        "heute" | "heut" | "today" => Some(Spoken::on(Day::In(0))),
        "tonight" => Some(Spoken::today(Part::Evening)),
        "tomorrow" | "tmrw" | "tmr" => Some(Spoken::on(Day::In(1))),
        // "Dienstag morgen", "am Morgen"
        "morgen" if known.day.is_none() && w(at) != "am" => Some(Spoken::on(Day::In(1))),
        "uebermorgen" => Some(Spoken::on(Day::In(2))),
        _ => None,
    };
    if let Some(spoken) = named {
        return Some((spoken, from + 1));
    }
    let the = usize::from(w(from) == "the");
    if (w(from + the), w(from + the + 1), w(from + the + 2)) == ("day", "after", "tomorrow") {
        return Some((Spoken::on(Day::In(2)), from + the + 3));
    }
    let article = matches!(w(from), "den" | "dem" | "der" | "the");
    from += usize::from(article);
    let next = matches!(
        w(from),
        "naechsten" | "naechster" | "naechstem" | "naechste" | "naechstes" | "next"
    );
    let coming = matches!(w(from), "kommenden" | "kommender" | "kommende" | "coming");
    let this = matches!(w(from), "diesen" | "dieser" | "diese" | "diesem" | "this");
    if !(next || coming || this) {
        return on_weekday(t, from, Day::Coming, lead || article)
            .or_else(|| date(t, from, lead || article));
    }
    from += 1 + usize::from(this && w(from + 1) == "coming");
    match w(from) {
        "woche" | "week" if !this => Some((
            Spoken {
                next_week: true,
                ..Spoken::default()
            },
            from + 1,
        )),
        "woche" | "week" | "monat" | "month" | "jahr" | "year" | "wochenende" | "weekend" => {
            Some((Spoken::doubtful(Why::Time), from + 1))
        }
        // "this morning"
        name if this && part(name).is_some() => Some((Spoken::today(part(name)?.0), from + 1)),
        _ => on_weekday(t, from, if next { Day::Next } else { Day::Coming }, true),
    }
}

/// "Dienstag", "Dienstagabend", "Di.". "Dienstags" is every one of them.
fn on_weekday(
    t: &[Token],
    at: usize,
    on: fn(Weekday) -> Day,
    led: bool,
) -> Option<(Spoken, usize)> {
    let name = word(t, at);
    if let Some(day) = weekday(name, led) {
        let short = name.len() < 4 && word(t, at + 1) == ".";
        return Some((Spoken::on(on(day)), at + 1 + usize::from(short)));
    }
    let (day, rest) = WEEKDAYS.iter().find_map(|names| {
        let mut names = names.split(' ').take(2);
        names.find_map(|day| Some((weekday(day, true)?, name.strip_prefix(day)?)))
    })?;
    let spoken = match rest {
        "s" => Spoken::doubtful(Why::Repeats),
        "morgen" => Spoken {
            part: Some(Part::Morning),
            ..Spoken::on(on(day))
        },
        rest => Spoken {
            part: Some(part(rest)?.0),
            ..Spoken::on(on(day))
        },
    };
    Some((spoken, at + 1))
}

fn date(t: &[Token], at: usize, led: bool) -> Option<(Spoken, usize)> {
    let w = |at: usize| word(t, at);
    let of_month = |at: usize| digits(w(at)).filter(|day| (1..=31).contains(day));
    let stop = |at: usize| usize::from(w(at) == "." && t.get(at).is_some_and(|token| token.joined));
    let ordinal = |at: usize| stop(at).max(usize::from(matches!(w(at), "st" | "nd" | "rd" | "th")));
    let found = |day: u32, month: u32, year: Option<i32>, end: usize| {
        Some((Spoken::on(Day::Date(day, month, year)), end))
    };
    // The year, if one follows, and the token after it.
    let year = |at: usize| {
        let from = at + usize::from(w(at) == ",");
        let year = digits(w(from)).filter(|year| (2000..2200).contains(year));
        (
            year.and_then(|year| i32::try_from(year).ok()),
            if year.is_some() { from + 1 } else { at },
        )
    };
    // "3. Januar 2027", "3rd of January", "am 3."
    if let Some(day) = of_month(at) {
        let next = at + 1 + ordinal(at + 1);
        let named = next + usize::from(w(next) == "of");
        if let Some(month) = month(w(named)) {
            let (year, end) = year(named + 1 + stop(named + 1));
            return found(day, month, year, end);
        }
        return (led && next > at + 1).then_some((Spoken::on(Day::OfMonth(day)), next));
    }
    // "January 3rd, 2027"
    if let Some((month, day)) = month(w(at)).zip(of_month(at + 1)) {
        let (year, end) = year(at + 2 + ordinal(at + 2));
        return found(day, month, year, end);
    }
    // "3.1.", "3.1.2027", "2027-01-03", "12/31"
    let written = w(at);
    let mark = written.chars().find(|c| matches!(c, '.' | '-' | '/'))?;
    let numbers = written
        .split(mark)
        .map(digits)
        .collect::<Option<Vec<_>>>()?;
    let full = |year: u32| i32::try_from(if year < 100 { year + 2000 } else { year }).ok();
    match (mark, numbers.as_slice()) {
        ('.', [day, month]) if (led || stop(at + 1) == 1) && w(at + 1) != "uhr" => {
            found(*day, *month, None, at + 1 + stop(at + 1))
        }
        ('.', [day, month, year]) => found(*day, *month, full(*year), at + 1),
        ('-', [year, month, day]) if *year >= 2000 => found(*day, *month, full(*year), at + 1),
        ('/', [first, second, rest @ ..]) if rest.len() < 2 => {
            let year = rest.first().and_then(|year| full(*year));
            match (first, second) {
                (1..=12, 13..=31) => found(*second, *first, year, at + 1),
                (13..=31, 1..=12) => found(*first, *second, year, at + 1),
                // The third of January or the first of March.
                _ => Some((Spoken::doubtful(Why::Time), at + 1)),
            }
        }
        _ => None,
    }
}

/// "früh" after a day, "am Abend", "in the morning", "morgens".
fn part_of_day(t: &[Token], at: usize, known: &Spoken) -> Option<(Spoken, usize)> {
    let w = |ahead: usize| word(t, at + ahead);
    let (name, length) = match (w(0), w(1)) {
        ("am" | "gegen" | "at", name) => (name, 2),
        ("in", "der" | "the") => (w(2), 3),
        (name, _) => (name, 1),
    };
    let (part, habit) = if name == "morgen" {
        (Part::Morning, false)
    } else {
        part(name)?
    };
    let beside = known.day.is_some() || known.clock.is_some();
    // By itself "Abend" is what the reminder is about, and "früh genug" is no time.
    if length == 1 && !habit && !beside || name == "frueh" && w(length) == "genug" {
        return None;
    }
    let spoken = Spoken {
        part: Some(part),
        habit: habit && !beside,
        ..Spoken::default()
    };
    Some((spoken, at + length))
}

/// "um 9", "9:30", "halb zehn", "9 Uhr 30", "at 9pm", "half past nine", "noon".
fn clock(t: &[Token], at: usize, order: bool) -> Option<(Spoken, usize)> {
    let lead = word(t, at);
    let german = matches!(lead, "um" | "gegen") || order && matches!(lead, "auf" | "fuer");
    let led = german || lead == "at" || order && lead == "for";
    let mut from = at + usize::from(led);
    from += usize::from(
        led && matches!(
            word(t, from),
            "ca" | "circa" | "etwa" | "ungefaehr" | "genau" | "around" | "about" | "exactly"
        ),
    );
    let w = |ahead: usize| word(t, from + ahead);
    let doubt = |length: usize| Some((Spoken::doubtful(Why::Time), from + length));
    if let Some((clock, length)) = Some(()).filter(|()| led).and_then(|()| face(t, from)) {
        return Some((
            clock.map_or(Spoken::doubtful(Why::Time), Spoken::at),
            from + length,
        ));
    }
    let written = w(0);
    if led && written.contains('-') && written.starts_with(|c: char| c.is_ascii_digit()) {
        return doubt(1);
    }
    let dotted = led || w(1) == "uhr";
    let (mut hour, mut minute, full) = match written
        .split_once(':')
        .or_else(|| written.split_once('.').filter(|_| dotted))
    {
        Some((hour, minute)) if minute.len() == 2 => (digits(hour)?, digits(minute)?, true),
        Some(_) => return None,
        // "um eine Sache"
        None if matches!(written, "ein" | "eine" | "einen" | "einem" | "einer")
            && w(1) != "uhr" =>
        {
            return None
        }
        None => (count(written)?, 0, false),
    };
    let joined = t.get(from + 1).is_some_and(|token| token.joined);
    let mut half = None;
    let mut german = german;
    let mut length = 2;
    match w(1) {
        "pm" => half = Some(12),
        // "um 9 am Dienstag"
        "am" if joined || !german && day(t, from + 1, &Spoken::default(), false).is_none() => {
            half = Some(0)
        }
        "uhr" => german = true,
        "o'clock" | "oclock" => {}
        "h" if joined => german = true,
        _ if led || full && written.contains(':') => length = 1,
        _ => return None,
    }
    if w(1) == "uhr" && !full {
        // "9 Uhr 30". In "9 Uhr 30 Eier kaufen" the number may as well be one of eggs, and in "9 Uhr 10
        // Minuten vorher" it is none of the hour.
        let after = w(3);
        let minutes = count(w(2)).filter(|m| (5..60).contains(m) && w(2).len() > 1);
        if let Some(minutes) = minutes.filter(|_| unit(after).is_none() && month(after).is_none()) {
            if !(after.is_empty() || mark(after) || goes_on(after)) {
                return doubt(3);
            }
            (minute, length) = (minutes, 3);
        }
    }
    if hour > 24
        || minute > 59
        || hour == 24 && minute > 0
        || half.is_some() && !(1..=12).contains(&hour)
    {
        return led.then(|| doubt(length))?;
    }
    if let Some(half) = half {
        hour = hour % 12 + half;
    }
    // "um 9 oder 10", "at 9 EST"
    let range = matches!(w(length), "oder" | "or" | "bis" | "-" | "–" | "to" | "/")
        && count(w(length + 1)).is_some();
    let elsewhere = matches!(
        w(length),
        "est"
            | "edt"
            | "pst"
            | "pdt"
            | "cst"
            | "cdt"
            | "mst"
            | "mdt"
            | "gmt"
            | "utc"
            | "bst"
            | "cet"
            | "cest"
            | "mez"
            | "mesz"
            | "ortszeit"
    );
    if range || elsewhere {
        return doubt(length + 1);
    }
    let clock = Clock {
        hour,
        minute,
        sure: half.is_some() || hour == 0 || hour > 12 || full && written.starts_with('0'),
        small: hour <= if german { 5 } else { 6 },
    };
    Some((Spoken::at(clock), from + length))
}

/// The time on the face of a clock: "halb zehn", "Viertel nach neun", "half past nine", "noon". `None` in
/// place of a time: it is said, but not clear.
fn face(t: &[Token], at: usize) -> Option<(Option<Clock>, usize)> {
    let w = |ahead: usize| word(t, at + ahead);
    let hour = |ahead: usize| count(w(ahead)).filter(|hour| (1..=12).contains(hour));
    let told = |hour: u32, minute: u32, length: usize| {
        Some((
            Some(Clock {
                hour,
                minute,
                sure: false,
                small: hour <= 5,
            }),
            length,
        ))
    };
    let sure = |hour: u32| {
        Some((
            Some(Clock {
                hour,
                minute: 0,
                sure: true,
                small: false,
            }),
            1,
        ))
    };
    // "halb zehn" is before ten.
    let before = |hour: u32| if hour == 1 { 12 } else { hour - 1 };
    let quarter = usize::from(w(0) == "a");
    match (w(0), w(1)) {
        ("mitternacht" | "midnight", _) => sure(24),
        ("noon" | "midday" | "mittag", _) => sure(12),
        ("halb", _) => told(before(hour(1)?), 30, 2),
        ("dreiviertel", _) => told(before(hour(1)?), 45, 2),
        ("viertel", "nach") => told(hour(2)?, 15, 3),
        ("viertel", "vor") => told(before(hour(2)?), 45, 3),
        ("half", "past") => told(hour(2)?, 30, 3),
        // "Viertel zehn" is a quarter past nine, where it is said at all.
        ("viertel" | "half", _) if hour(1).is_some() => Some((None, 2)),
        ("kurz" | "shortly" | "just", _) => Some((None, 1)),
        _ if w(quarter) == "quarter" => match w(quarter + 1) {
            "past" | "after" => told(hour(quarter + 2)?, 15, quarter + 3),
            "to" | "before" => told(before(hour(quarter + 2)?), 45, quarter + 3),
            _ => None,
        },
        _ => None,
    }
}

/// A moment in epoch milliseconds, or why there is none and the likelier one.
pub(super) type Moment = Result<i64, (Why, Option<i64>)>;

/// Minutes after midnight: one time of day, or one of two of which the second is after noon.
#[derive(Clone, Copy)]
enum Hours {
    One(u32),
    Either(u32, u32, bool),
}

impl Spoken {
    /// The moment this names in a message written at `said`. Who wants to be woken means the morning.
    pub(super) fn moment(&self, said: DateTime<Tz>, wake: bool) -> Moment {
        if let Some(why) = self.doubt {
            return Err((why, None));
        }
        let hours = self.hours(wake)?;
        let local = said.naive_local();
        let today = local.date();
        if let Some(span) = self.after {
            let whole = span.days == 0 && span.months == 0;
            if self.next_week
                || !matches!(self.day, None | Some(Day::In(0)))
                || whole && hours.is_some()
            {
                return Err((Why::Several, None));
            }
            let rest = Duration::milliseconds(span.ms);
            if whole {
                return within(said, said.checked_add_signed(rest));
            }
            let day = today
                .checked_add_months(Months::new(span.months))
                .and_then(|day| day.checked_add_days(Days::new(span.days)))
                .ok_or((Why::Time, None))?;
            return match hours {
                None => settle(said, day.and_time(local.time()).checked_add_signed(rest)),
                Some(Hours::One(minutes) | Hours::Either(minutes, _, false)) => {
                    settle(said, minute_of(day, minutes))
                }
                Some(Hours::Either(_, later, true)) => {
                    Err((Why::Time, settle(said, minute_of(day, later)).ok()))
                }
            };
        }
        let Some(day) = self.named_day(said)? else {
            return self.next(said, hours);
        };
        let suggest = |minutes: u32| settle(said, minute_of(day, minutes)).ok();
        let minutes = match hours {
            None => return Err((Why::Time, suggest(NINE))),
            Some(Hours::One(minutes)) => minutes,
            // Today only what is still to come can be meant.
            Some(Hours::Either(first, later, small)) if day == today => {
                match (suggest(first), suggest(later)) {
                    (Some(_), Some(later)) if small => return Err((Why::Time, Some(later))),
                    (Some(_), _) => first,
                    (None, _) => later,
                }
            }
            Some(Hours::Either(_, later, true)) => return Err((Why::Time, suggest(later))),
            Some(Hours::Either(first, _, false)) => first,
        };
        // After midnight "morgen" is the day that has begun, or the one after it.
        if matches!(self.day, Some(Day::In(1..))) && local.hour() < 4 {
            let nearer = day
                .pred_opt()
                .and_then(|day| settle(said, minute_of(day, minutes)).ok());
            return Err((Why::Time, nearer));
        }
        settle(said, minute_of(day, minutes))
    }

    /// A time of day without a day: the next one there is.
    fn next(&self, said: DateTime<Tz>, hours: Option<Hours>) -> Moment {
        let today = said.date_naive();
        let coming = |minutes: u32| {
            settle(said, minute_of(today, minutes))
                .or_else(|_| settle(said, minute_of(today, minutes + DAY)))
        };
        match hours {
            None => Err((Why::Time, None)),
            Some(_) if self.habit => Err((Why::Repeats, None)),
            Some(Hours::One(minutes)) => {
                let at = coming(minutes)?;
                if at - said.timestamp_millis() > NEXT_DAY * MINUTE {
                    return Err((Why::Past, Some(at)));
                }
                Ok(at)
            }
            Some(Hours::Either(first, later, small)) => {
                let (first, later) = (coming(first)?, coming(later)?);
                if small || later < first {
                    return Err((Why::Time, Some(first.min(later))));
                }
                Ok(first)
            }
        }
    }

    /// The time of day from the clock and the part of the day.
    fn hours(&self, wake: bool) -> Result<Option<Hours>, (Why, Option<i64>)> {
        let unclear = Err((Why::Time, None));
        let one = |hour: u32, minute: u32| Ok(Some(Hours::One(hour * 60 + minute)));
        let Some(Clock {
            hour,
            minute,
            sure,
            small,
        }) = self.clock
        else {
            return match self.part {
                None => Ok(None),
                Some(Part::Morning) => one(8, 0),
                Some(Part::Forenoon) => one(10, 0),
                Some(Part::Noon) => one(12, 0),
                Some(Part::Afternoon) => one(15, 0),
                Some(Part::Evening) => one(19, 0),
                Some(Part::Night) => unclear,
            };
        };
        let Some(part) = self.part else {
            if sure || wake && (4..12).contains(&hour) {
                return one(hour, minute);
            }
            let first = hour * 60 + minute;
            return Ok(Some(Hours::Either(first, first + DAY / 2, small)));
        };
        let late = if sure || hour == 12 { hour } else { hour + 12 };
        match (part, hour) {
            (Part::Morning, 3..=11) | (Part::Forenoon, 6..=12) | (Part::Noon, 11..=15) => {
                one(hour, minute)
            }
            (Part::Noon, 1..=2) => one(late, minute),
            (Part::Afternoon, _) if (12..=18).contains(&late) => one(late, minute),
            (Part::Evening, _) if (16..=23).contains(&late) => one(late, minute),
            (Part::Night, _) if (20..=23).contains(&late) => one(late, minute),
            // "heute Nacht um 2" is the night to come.
            (Part::Night, 1..=5) if matches!(self.day, None | Some(Day::In(0))) => {
                one(hour, minute)
            }
            _ => unclear,
        }
    }

    /// The day that is named, if one is.
    fn named_day(&self, said: DateTime<Tz>) -> Result<Option<NaiveDate>, (Why, Option<i64>)> {
        let today = said.date_naive();
        let unclear = (Why::Time, None);
        let ahead = |days: u32| {
            today
                .checked_add_days(Days::new(days.into()))
                .ok_or(unclear)
        };
        // A day that may be meant, to ask about.
        let ask = |day: Result<NaiveDate, _>| {
            let minutes = match self.hours(false) {
                Ok(Some(
                    Hours::One(minutes)
                    | Hours::Either(minutes, _, false)
                    | Hours::Either(_, minutes, true),
                )) => minutes,
                _ => NINE,
            };
            (
                Why::Time,
                day.ok()
                    .and_then(|day| settle(said, minute_of(day, minutes)).ok()),
            )
        };
        let since_monday = today.weekday().num_days_from_monday();
        let until = |day: Weekday| (day.num_days_from_monday() + 7 - since_monday) % 7;
        let date = match self.day {
            None if self.next_week => return Err(unclear),
            None => return Ok(None),
            Some(Day::In(0)) if self.part == Some(Part::Night) => return Ok(None),
            Some(Day::In(days)) => ahead(days)?,
            Some(Day::Coming(day) | Day::Next(day)) if self.next_week => {
                ahead(7 - since_monday + day.num_days_from_monday())?
            }
            // On a Tuesday "am Dienstag" is today or in a week.
            Some(Day::Coming(day)) if until(day) == 0 => return Err(ask(ahead(7))),
            Some(Day::Coming(day)) => ahead(until(day))?,
            Some(Day::Next(day)) if until(day) == 0 => ahead(7)?,
            // On a Monday "nächsten Dienstag" is tomorrow or in eight days.
            Some(Day::Next(day)) if since_monday + until(day) < 7 => {
                return Err(ask(ahead(until(day) + 7)))
            }
            Some(Day::Next(day)) => ahead(until(day))?,
            Some(Day::OfMonth(day)) => {
                let next = || {
                    today
                        .checked_add_months(Months::new(1))?
                        .with_day(1)?
                        .with_day(day)
                };
                today
                    .with_day(day)
                    .filter(|date| *date >= today)
                    .or_else(next)
                    .ok_or(unclear)?
            }
            Some(Day::Date(day, month, Some(year))) => {
                NaiveDate::from_ymd_opt(year, month, day).ok_or(unclear)?
            }
            Some(Day::Date(day, month, None)) => {
                let of = |year: i32| NaiveDate::from_ymd_opt(year, month, day);
                let this = of(today.year()).filter(|date| *date >= today);
                let date = this.or_else(|| of(today.year() + 1)).ok_or(unclear)?;
                // "am 3. Januar" said on the tenth: a slip, or next year.
                if (date - today).num_days() > 330 {
                    return Err(ask(Ok(date)));
                }
                date
            }
        };
        if self.weekday.is_some_and(|name| name != date.weekday()) {
            return Err(unclear);
        }
        Ok(Some(date))
    }
}

/// Minutes after midnight on a day. 24 hours and more run into the next one.
fn minute_of(day: NaiveDate, minutes: u32) -> Option<NaiveDateTime> {
    day.and_time(NaiveTime::MIN)
        .checked_add_signed(Duration::minutes(i64::from(minutes)))
}

/// A local time as a moment. An hour the clocks skip is none; of an hour they repeat it is the first that is
/// still to come.
fn settle(said: DateTime<Tz>, local: Option<NaiveDateTime>) -> Moment {
    let local = local.ok_or((Why::Time, None))?;
    let zone = said.timezone();
    match zone.from_local_datetime(&local) {
        LocalResult::Single(at) => within(said, Some(at)),
        LocalResult::Ambiguous(first, second) => {
            within(said, Some(if first > said { first } else { second }))
        }
        LocalResult::None => {
            let later = local.checked_add_signed(Duration::hours(1));
            let later = later.and_then(|local| zone.from_local_datetime(&local).earliest());
            Err((Why::Time, within(said, later).ok()))
        }
    }
}

fn within(said: DateTime<Tz>, at: Option<DateTime<Tz>>) -> Moment {
    match at {
        Some(at) if at <= said => Err((Why::Past, None)),
        Some(at) if (at - said).num_days() <= HORIZON_DAYS => Ok(at.timestamp_millis()),
        _ => Err((Why::Time, None)),
    }
}
