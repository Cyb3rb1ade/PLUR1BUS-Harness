//! Whether a message asks for a reminder, for when and of what, in German and English.
//!
//! A reminder is set by itself only where the request leaves nothing open: someone asks to be reminded,
//! says when, and says of what. A request that leaves something open is a question for the person. A message
//! that asks for nothing is neither: what happened yesterday, what somebody else said, what is only supposed.

use std::ops::Range;

use chrono::{DateTime, TimeZone};
use chrono_tz::Tz;

use super::reminder_time::{length_end, phrase, Spoken};
use super::reminder_words::{mark, sentences, tokens, word, Token, Words, QUOTED};
use crate::text::js::JsString;

/// What a message asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reading {
    /// No reminder.
    Nothing,
    /// A reminder that is not clear enough to set.
    Ask {
        /// What is open.
        why: Why,
        /// The likelier moment in epoch milliseconds, where there is one to suggest.
        at: Option<i64>,
    },
    /// One reminder.
    Set {
        /// When it is due, in epoch milliseconds.
        at: i64,
        /// The words of the person, shortened.
        text: String,
    },
}

/// What is open in a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// No time, or none that means one moment.
    Time,
    /// The time has passed.
    Past,
    /// Nothing to be reminded of.
    Topic,
    /// It hangs on something else: "wenn ich zuhause bin", "vor dem Termin".
    Condition,
    /// More than once.
    Repeats,
    /// Several times or several requests in one message.
    Several,
    /// Not said plainly, or taken back.
    Unclear,
}

impl Why {
    /// The word for it on the wire.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Time => "time",
            Self::Past => "past",
            Self::Topic => "topic",
            Self::Condition => "condition",
            Self::Repeats => "repeats",
            Self::Several => "several",
            Self::Unclear => "unclear",
        }
    }
}

/// A message longer than this is a text that contains the words of a request.
const LONG: usize = 1500;
/// No more bytes of a message are read, and no more words of a sentence.
const READ: usize = 8 * 1024;
const WORDS: usize = 200;
/// The text of a reminder, in UTF-16 units.
const TEXT_UNITS: usize = 200;

const ME: Words = Words("mich uns me us");
/// They change nothing about a request.
const FILLER: Words = Words(
    "bitte doch mal noch nochmal nochmals einmal dann also einfach unbedingt kurz auch gern gerne lieb \
     freundlicherweise ja so ungefaehr circa ca etwa puenktlich wieder schon direkt ruhig vielleicht please pls \
     plz just again kindly exactly maybe up",
);
/// What a message begins with before it comes to the point.
const OPENING: Words = Words(
    "hey hi hallo hello moin servus ok okay ach yes yep gut super prima perfekt perfect great cool alright well \
     danke thanks thx und and then uebrigens btw oh ah hm du na now jetzt",
);
const CLOSING: Words = Words(
    "danke dankeschoen vielen dank thanks thank you thx ty cheers ok okay gell ne oder or right merci lg x",
);
/// They name nothing to be reminded of.
const EMPTY: Words = Words(
    "der die das den dem des ein eine einen einem einer the a an ich er sie es wir ihr mich dich mir dir uns euch \
     i he she it we they me us him her them this that these those dies diese dieses dieser diesen ihn ihm zu to \
     ans am im in auf fuer for von of about mit with bei at on dass daran dran davon darauf damit ist sind war is \
     are was be sein werden hier there here da alles it's um nicht",
);
/// Somebody else would do it: "ich erinnere mich", "it will remind me".
const OTHERS: Words = Words(
    "i you he she it we they to will can could would should may might must shall do does did don't dont doesn't \
     didn't won't wouldn't can't not never this that who which i'll he'll she'll it'll they'll that'll ich er sie \
     es man wir ihr nicht nie niemals der die das was always often sometimes",
);
const DOER: Words = Words("ich er sie es man wir ihr i he she it we they you");
const CONDITION: Words = Words("wenn falls sobald sofern solange if when once unless whenever");
/// A time that hangs on something else. "Nach zwei Stunden" is one that does not.
const BOUND: Words = Words(
    "vor vorm nach nachdem bis ab seit waehrend beim bevor vorher davor rechtzeitig spaetestens binnen innerhalb \
     before beforehand after by until till during while since prior within",
);
/// Tied to one of these, a time belongs to something else: "a table for 8pm", "die Folien für morgen".
const TIED: Words = Words("for from the of about with fuer von vom zum der den");
const NOT: Words = Words("nicht nie niemals kein keine keinen not never no nein");
const ASKING: Words = Words(
    "was wie wer wen wem wo wann warum wieso weshalb welche welcher welches welchen what how who where why which \
     whose",
);
/// "Er sagte, erinner mich in zwei Stunden" is his request.
const SAYING: Words = Words(
    "sagte sagt sagen sage gesagt meinte meint schrieb schreibt schreibe schreiben geschrieben fragte fragt rief \
     tippe said says say told tell wrote writes write asked asks typed type called",
);
/// Talk about a request, or one that is only supposed.
const SUPPOSED: Words = Words(
    "beispiel beispielsweise zb angenommen hypothetisch theoretisch satz befehl waere example eg suppose supposing \
     imagine hypothetically theoretically phrase sentence command",
);
/// "Erinnere mich gut an den Sommer": the writer remembers.
const RECALL: Words = Words("gut genau kaum dunkel vage lebhaft schwach bestens");
/// These change a reminder there is already.
const CHANGE: Words = Words("statt anstatt stattdessen erst lieber eher frueher instead rather");
/// How the next sentence takes a request back or changes it.
const BACK: Words = Words(
    "nein ne nee noe doch quatsch vergiss stopp stop halt warte moment korrektur lieber besser beziehungsweise bzw \
     sorry ups oops sondern scherz spass no nope wait actually scratch nevermind never forget cancel correction \
     rather make just kidding joke",
);
const JOINS: Words = Words("und oder and or");
/// Things with an hour of their own: "to prepare for the meeting at 9".
const EVENT: Words = Words(
    "meeting appointment flight train party concert exam interview class lecture event deadline game match show \
     movie webinar conference wedding call",
);
const REMIND: Words = Words("erinner erinnere erinnre errinner errinnere errinere");
const MODAL: Words = Words("kannst koenntest wuerdest wuerdst magst willst moechtest");
const MODAL_YOU: Words = Words("kannste koennteste wuerdeste magste willste");
/// "Ich möchte, dass du mich … erinnerst"
const WISH: Words = Words("moechte will wuerde haette waere sorg sorge bitte schau");
const ORDER: Words = Words(
    "stell stelle setz setze mach mache erstell erstelle leg lege richte richt schick schicke schreib schreibe \
     sende gib trag trage starte start set create add make schedule send give put",
);
const ORDERED: Words = Words(
    "stellen setzen machen erstellen anlegen einrichten schicken senden geben eintragen einstellen an ein",
);
const ARTICLE: Words =
    Words("ein eine einen nen ne 'nen 'ne a an another den die das meinen the my");

/// Whether what follows "9 Uhr 30" goes on with the request, so that the 30 are minutes.
pub(super) fn goes_on(word: &str) -> bool {
    const ON: Words = Words(
        "an ans daran dran dass morgen heute frueh abends morgens am erinnern wecken to about of",
    );
    FILLER.has(word) || CLOSING.has(word) || ON.has(word)
}

/// What `message` asks for, read at the moment it was written and in the time zone of the person.
#[must_use]
pub fn read(message: &str, said_at: i64, zone: Tz) -> Reading {
    let Some(said) = zone.timestamp_millis_opt(said_at).single() else {
        return Reading::Nothing;
    };
    let mut end = message.len().min(READ);
    while !message.is_char_boundary(end) {
        end -= 1;
    }
    let tokens = tokens(&message[..end]);
    let sentences = sentences(&tokens);
    let talk = Talk {
        message,
        tokens: &tokens,
        said,
    };
    let mut found = Reading::Nothing;
    for (nth, sentence) in sentences.iter().enumerate() {
        let before = nth.checked_sub(1).and_then(|nth| sentences.get(nth));
        let reading = talk.sentence(
            &(sentence.start..sentence.end.min(sentence.start + WORDS)),
            before,
        );
        if reading == Reading::Nothing {
            continue;
        }
        if found != Reading::Nothing {
            return ask(Why::Several, None);
        }
        let long = message.len() > LONG || sentence.len() > WORDS;
        let changed = || {
            sentences
                .get(nth + 1)
                .is_some_and(|next| talk.changes(next))
        };
        found = match reading {
            Reading::Set { at, .. } if long || changed() => ask(Why::Unclear, Some(at)),
            reading => reading,
        };
    }
    found
}

/// The words of a message, shortened to the length of a reminder.
pub(super) fn shortened(message: &str) -> JsString {
    JsString::from(short(message).as_str())
}

fn short(message: &str) -> String {
    let text = message.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.encode_utf16().count() <= TEXT_UNITS {
        return text;
    }
    let mut units = 0;
    let fits = |c: &char| {
        units += c.len_utf16();
        units < TEXT_UNITS
    };
    let kept = text.chars().take_while(fits).collect::<String>();
    let whole_words = kept
        .rsplit_once(' ')
        .map_or(kept.as_str(), |(kept, _)| kept);
    format!("{whole_words}…")
}

fn ask(why: Why, at: Option<i64>) -> Reading {
    Reading::Ask { why, at }
}

/// Take a part of a time over, unless it is a second time.
fn joined(time: &mut Option<Spoken>, more: Spoken) -> bool {
    match time {
        Some(time) => time.absorb(more),
        None => {
            *time = Some(more);
            true
        }
    }
}

struct Talk<'a> {
    message: &'a str,
    tokens: &'a [Token],
    said: DateTime<Tz>,
}

/// The words that make a request.
#[derive(Default)]
struct Request {
    /// Its first word.
    at: usize,
    /// Where time and topic may follow.
    from: usize,
    /// Words further on that belong to it, such as a verb at the end.
    own: Vec<usize>,
    /// To be woken or timed needs no topic.
    wake: bool,
    /// Said plainly enough to act on.
    plain: bool,
    /// Without any time it is still worth a question. "Create a timer" may be about software.
    open: bool,
    /// It counts only where every word is understood: "morgen um 9 an den Müll erinnern" asks for a
    /// reminder, with a "Peter" in it it does not.
    strict: bool,
    /// An alarm, a timer or a reminder that is ordered: "auf 7", "for 10 minutes".
    order: bool,
}

/// What stands in front of a request.
enum Lead {
    Clear,
    /// A thought of its own: "Ich muss noch die Wäsche aufhängen, …"
    Thought(Range<usize>),
    Doubt(Why),
    Nothing,
}

impl Talk<'_> {
    fn w(&self, at: usize) -> &str {
        word(self.tokens, at)
    }
    fn before(&self, at: usize) -> &str {
        at.checked_sub(1).map_or("", |at| self.w(at))
    }
    fn past_fillers(&self, mut at: usize) -> usize {
        while FILLER.has(self.w(at)) {
            at += 1;
        }
        at
    }
    /// The token after "mich", if that is who follows.
    fn me(&self, at: usize) -> Option<usize> {
        let at = self.past_fillers(at);
        ME.has(self.w(at)).then_some(at + 1)
    }
    fn find(&self, mut range: Range<usize>, words: &Words) -> Option<usize> {
        range.find(|at| words.has(self.w(*at)))
    }
    fn idle(&self, at: usize) -> bool {
        let word = self.w(at);
        mark(word) || FILLER.has(word) || CLOSING.has(word)
    }
    /// How many words say something of their own.
    fn says(&self, range: Range<usize>) -> usize {
        range
            .filter(|at| {
                let word = self.w(*at);
                word == QUOTED
                    || !self.idle(*at) && word.len() > 1 && !EMPTY.has(word) && !OPENING.has(word)
            })
            .count()
    }

    fn sentence(&self, sentence: &Range<usize>, before: Option<&Range<usize>>) -> Reading {
        let mut words = sentence.clone();
        let request = words
            .find_map(|at| self.request(at, sentence))
            .or_else(|| self.infinitive(sentence));
        let Some(request) = request else {
            return Reading::Nothing;
        };
        let mut time = None;
        let lead = self.lead(sentence.start..request.at, &mut time);
        if matches!(lead, Lead::Nothing) {
            return Reading::Nothing;
        }
        let topic = match self.topic(&request, sentence.end, &mut time) {
            Ok(topic) => topic.map(|from| from..sentence.end),
            Err(reading) => return reading,
        };
        let likelier = |time: Spoken| match time.moment(self.said, request.wake) {
            Ok(at) => Some(at),
            Err((_, at)) => at,
        };
        // Words that merely sound like a request are worth a question only where they name a time.
        let question = |why: Why, at: Option<i64>, open: bool| {
            if open || at.is_some() {
                ask(why, at)
            } else {
                Reading::Nothing
            }
        };
        let objection = topic
            .clone()
            .and_then(|topic| self.objection(topic, &request, time.is_some()));
        if let Some(why) = objection {
            return question(why, time.and_then(likelier), request.plain);
        }
        let open = request.open && (!request.order || topic.is_none());
        let time = match (time, topic.clone()) {
            (Some(mut time), Some(topic)) if time.day_alone() => {
                // "Remind me tomorrow to call mom at 5pm"
                if let Ok(more) = self.time_in(topic, &request) {
                    time.absorb(more);
                }
                time
            }
            (Some(time), _) => time,
            (None, Some(topic)) => match self.time_in(topic, &request) {
                Ok(time) => time,
                Err(time) => return question(Why::Time, time.and_then(likelier), open),
            },
            (None, None) => return question(Why::Time, None, open),
        };
        let at = match time.moment(self.said, request.wake) {
            Ok(at) => at,
            Err((why, at)) => return ask(why, at),
        };
        if !request.plain {
            return ask(Why::Unclear, Some(at));
        }
        if !time.dated() && topic.as_ref().is_some_and(|topic| self.names_day(topic)) {
            return ask(Why::Time, Some(at));
        }
        // What it is about: named in the request, or said just before it.
        let named = topic.is_some_and(|mut topic| {
            topic.any(|at| !request.own.contains(&at) && self.says(at..at + 1) > 0)
        });
        let start = match (lead, before) {
            (Lead::Doubt(why), _) => return ask(why, Some(at)),
            _ if named || request.wake => sentence.start,
            (Lead::Thought(thought), _) if self.says(thought.clone()) > 1 => sentence.start,
            (_, Some(before)) if self.says(before.clone()) > 1 && !self.asks(before) => {
                before.start
            }
            _ => return ask(Why::Topic, Some(at)),
        };
        Reading::Set {
            at,
            text: self.text(start, sentence.end),
        }
    }

    /// Between a request and its topic stand nothing but the time and words without weight. Where the topic
    /// begins, or the reading that something else there leads to.
    fn topic(
        &self,
        request: &Request,
        end: usize,
        time: &mut Option<Spoken>,
    ) -> Result<Option<usize>, Reading> {
        let tokens = &self.tokens[..end];
        let mut at = request.from;
        while at < end {
            let next = word(tokens, at + 1);
            let word = self.w(at);
            let hangs = |why: Why| {
                Err(if request.plain || time.is_some() {
                    ask(why, None)
                } else {
                    Reading::Nothing
                })
            };
            if request.own.contains(&at) || mark(word) || FILLER.has(word) {
                at += 1;
            } else if (word, next) == ("am", "besten") || JOINS.has(word) && next == "so" {
                at += 2;
            } else if let Some((spoken, end)) = phrase(tokens, at, request.order) {
                if !joined(time, spoken) {
                    return Err(ask(Why::Several, None));
                }
                at = end;
            } else if (word, next) == ("not", "to") {
                return Ok(Some(at));
            } else if NOT.has(word) {
                // "Nicht heute, sondern morgen" asks for something, "erinner mich nicht daran" does not.
                let instead = self
                    .find(at..end, &Words("sondern but nur until bis"))
                    .is_some();
                return if instead || self.before(at) == "," {
                    hangs(Why::Unclear)
                } else {
                    Err(Reading::Nothing)
                };
            } else if CONDITION.has(word) || BOUND.has(word) || (word, next) == ("as", "soon") {
                return hangs(Why::Condition);
            } else if ASKING.has(word) {
                // "Erinner mich, wie das hieß" asks for an answer now.
                return Err(if time.is_some() {
                    ask(Why::Unclear, None)
                } else {
                    Reading::Nothing
                });
            } else if RECALL.has(word) && time.is_none() {
                return Err(Reading::Nothing);
            } else if JOINS.has(word) {
                let second = phrase(tokens, at + 1, request.order).is_some();
                return hangs(if second { Why::Several } else { Why::Unclear });
            } else if CHANGE.has(word) {
                return hangs(Why::Unclear);
            } else if request.strict && !self.announces(at) && (time.is_none() || !request.order) {
                return Err(Reading::Nothing);
            } else {
                return Ok(Some(at));
            }
        }
        Ok(None)
    }

    /// A request whose words begin at this token.
    fn request(&self, at: usize, sentence: &Range<usize>) -> Option<Request> {
        let end = sentence.end;
        let w = |ahead: usize| {
            if at + ahead < end {
                self.w(at + ahead)
            } else {
                ""
            }
        };
        let verb = |from: usize| self.find(from..end, &Words("erinnern wecken"));
        let wakes = |word: &str| word.starts_with("we") || word == "wake";
        let polite = || {
            self.find(sentence.clone(), &Words("bitte please"))
                .is_some()
        };
        let made = |at: usize, from: usize, own: Vec<usize>, wake: bool, plain: bool| {
            Some(Request {
                at,
                from,
                own,
                wake,
                plain,
                open: plain,
                ..Request::default()
            })
        };
        match w(0) {
            word if REMIND.has(word) || matches!(word, "weck" | "wecke") => made(
                self.begin(at, sentence)?,
                self.me(at + 1)?,
                vec![],
                wakes(word),
                true,
            ),
            word @ ("erinnern" | "wecken") if w(1) == "sie" => {
                made(at, self.me(at + 2)?, vec![], wakes(word), true)
            }
            word @ ("remind" | "wake") if matches!(w(1), "me" | "us") => {
                made(self.begin(at, sentence)?, at + 2, vec![], wakes(word), true)
            }
            // "Erinnerst du mich …?", "du erinnerst mich …": with a "bitte" it is a request.
            "erinnerst" | "weckst" if w(1) == "du" => {
                made(at, self.me(at + 2)?, vec![], wakes(w(0)), polite())
            }
            "du" if matches!(w(1), "erinnerst" | "weckst") => {
                made(at, self.me(at + 2)?, vec![], wakes(w(1)), polite())
            }
            "du" if matches!(w(1), "sollst" | "musst" | "kannst" | "darfst") => {
                let from = self.me(at + 2)?;
                let verb = verb(from)?;
                made(at, from, vec![verb], wakes(self.w(verb)), false)
            }
            word if MODAL_YOU.has(word)
                || MODAL.has(word) && w(1) == "du"
                || matches!(word, "koennen" | "koennten" | "wuerden") && w(1) == "sie" =>
            {
                let from = at + if MODAL_YOU.has(word) { 1 } else { 2 };
                let Some(from) = self.me(from) else {
                    return self
                        .bescheid(at, from, end)
                        .or_else(|| self.order(at, from, end));
                };
                let verb = verb(from)?;
                made(at, from, vec![verb], wakes(self.w(verb)), true)
            }
            // "Ich möchte, dass du mich … erinnerst", "es wäre nett, wenn du mich … erinnern könntest"
            "dass" | "wenn" if w(1) == "du" => {
                let from = self.me(at + 2)?;
                let verb = self.find(from..end, &Words("erinnerst weckst erinnern wecken"))?;
                let front = sentence.start..at;
                (self.find(front.clone(), &WISH).is_some() && self.find(front, &NOT).is_none())
                    .then_some(())?;
                let modal = self.find(verb..end, &MODAL);
                made(
                    sentence.start,
                    from,
                    [verb].into_iter().chain(modal).collect(),
                    wakes(self.w(verb)),
                    true,
                )
            }
            // "Vergiss nicht, mich … zu erinnern", "denk bitte dran, mich … zu erinnern"
            "vergiss" | "nicht" | "denk" | "denke" => {
                let then = match (w(0), w(1)) {
                    ("vergiss", "nicht") | ("nicht", "vergessen") => at + 2,
                    ("denk" | "denke", _) => {
                        Some(self.past_fillers(at + 1))
                            .filter(|on| matches!(self.w(*on), "daran" | "dran"))?
                            + 1
                    }
                    _ => return None,
                };
                let from = self.me(then + usize::from(self.w(then) == ","))?;
                let verb = verb(from).filter(|verb| self.before(*verb) == "zu")?;
                made(at, from, vec![verb - 1, verb], wakes(self.w(verb)), true)
            }
            // A message is wanted, not in so many words a reminder.
            "ping" | "nudge" | "notify" | "alert" if matches!(w(1), "me" | "us") => {
                made(self.begin(at, sentence)?, at + 2, vec![], false, false)
            }
            "benachrichtige" | "benachrichtig" => made(at, self.me(at + 1)?, vec![], false, false),
            "don't" | "dont" if (w(1), w(3)) == ("let", "forget") => {
                made(at, at + 4, vec![], false, false)
            }
            "lass" if ME.has(w(1)) => {
                let verb = self
                    .find(at..end, &Words("vergessen"))
                    .filter(|verb| self.before(*verb) == "nicht")?;
                made(at, at + 2, vec![verb - 1, verb], false, false)
            }
            "ich" | "i" => {
                let own = match w(1) {
                    "moechte" | "will" | "muss" | "wuerde" => {
                        let verb = self.find(at..end, &Words("erinnert geweckt"))?;
                        (self.w(verb + 1) == "werden").then(|| vec![verb, verb + 1])?
                    }
                    "brauche" | "brauch" | "need" | "want" => self.order(at, at + 2, end)?.own,
                    _ => return None,
                };
                Some(Request {
                    order: true,
                    ..made(at, at + 2, own, false, false)?
                })
            }
            // "Erinnerung in zwei Stunden: …", "Timer 10 Minuten"
            word @ ("erinnerung" | "reminder" | "timer" | "wecker" | "alarm")
                if at == sentence.start =>
            {
                let next = at + 1 + usize::from(w(1) == ":");
                phrase(&self.tokens[..end], next, true)?;
                let wake = !matches!(word, "erinnerung" | "reminder");
                Some(Request {
                    order: true,
                    ..made(at, next, vec![], wake, false)?
                })
            }
            word if matches!(word, "sag" | "sage" | "gib")
                || ORDER.has(word) && !DOER.has(w(1)) =>
            {
                let begin = self.begin(at, sentence)?;
                let request = self
                    .bescheid(at, at + 1, end)
                    .or_else(|| self.order(at, at + 1, end))?;
                Some(Request {
                    at: begin,
                    ..request
                })
            }
            _ => None,
        }
    }

    /// "Sag mir in 10 Minuten Bescheid"
    fn bescheid(&self, at: usize, from: usize, end: usize) -> Option<Request> {
        let to = self.past_fillers(from);
        let verb = self
            .find(to..end, &Words("bescheid"))
            .filter(|_| matches!(self.w(to), "mir" | "uns"))?;
        let own = [verb]
            .into_iter()
            .chain(self.find(verb..end, &Words("sagen geben")))
            .collect();
        Some(Request {
            at,
            from: to + 1,
            own,
            ..Request::default()
        })
    }

    /// "Stell mir einen Wecker auf 7", "set a 10 minute timer", "mach eine Erinnerung für morgen 9 Uhr".
    fn order(&self, at: usize, from: usize, end: usize) -> Option<Request> {
        const NOUN: Words = Words("erinnerung reminder wecker alarm timer weckruf");
        let noun = self.find(from..end.min(from + 14), &NOUN)?;
        let article = (from..noun).rev().find(|at| ARTICLE.has(self.w(*at)))?;
        // What else stands before the noun is its time, or something else is ordered first.
        let mut next = from;
        while next < noun {
            let word = self.w(next);
            next = match phrase(&self.tokens[..noun], next, true) {
                Some((_, after)) => after,
                None if next == article || self.idle(next) || ME.has(word) => next + 1,
                None if matches!(
                    word,
                    "mir" | "quick" | "kurze" | "kurzen" | "neue" | "neuen" | "new"
                ) =>
                {
                    next + 1
                }
                None => return None,
            };
        }
        let wake = !matches!(self.w(noun), "erinnerung" | "reminder");
        let new = !matches!(
            self.w(article),
            "den" | "die" | "das" | "meinen" | "the" | "my"
        );
        let to = (from..article).filter(|at| ME.has(self.w(*at)) || self.w(*at) == "mir");
        let verb = (noun + 1..end)
            .rev()
            .find(|at| !self.idle(*at))
            .filter(|at| ORDERED.has(self.w(*at)));
        Some(Request {
            at,
            from,
            own: [article, noun].into_iter().chain(to).chain(verb).collect(),
            wake,
            // "Stell die Erinnerung auf 8" changes one there is.
            plain: wake || new,
            open: matches!(self.w(at), "set" | "stell" | "stelle") || MODAL.has(self.w(at)),
            strict: true,
            order: true,
        })
    }

    /// "Bitte morgen um 9 an den Müll erinnern."
    fn infinitive(&self, sentence: &Range<usize>) -> Option<Request> {
        let verb = sentence.clone().rev().find(|at| !self.idle(*at))?;
        matches!(self.w(verb), "erinnern" | "wecken").then_some(())?;
        let own = sentence
            .clone()
            .filter(|at| *at == verb || ME.has(self.w(*at)) || OPENING.has(self.w(*at)));
        Some(Request {
            at: sentence.start,
            from: sentence.start,
            own: own.collect(),
            wake: self.w(verb) == "wecken",
            plain: true,
            open: true,
            strict: true,
            order: false,
        })
    }

    /// Where the words around an imperative begin: "can you please remind me", "don't forget to remind me".
    /// `None` where somebody else does the reminding, or nobody is to.
    fn begin(&self, at: usize, sentence: &Range<usize>) -> Option<usize> {
        const ASKED: [&[&str]; 12] = [
            &["can", "you"],
            &["could", "you"],
            &["would", "you"],
            &["will", "you"],
            &["can", "u"],
            &["want", "you", "to"],
            &["need", "you", "to"],
            &["like", "you", "to"],
            &["forget", "to"],
            &["remember", "to"],
            &["sure", "to"],
            &["sure", "you"],
        ];
        const AROUND: Words = Words("i i'd would do don't dont not please make be really just");
        let back = |mut at: usize, words: &Words| {
            while at > sentence.start && words.has(self.before(at)) {
                at -= 1;
            }
            at
        };
        let begin = back(at, &FILLER);
        for words in ASKED {
            let from = begin
                .checked_sub(words.len())
                .filter(|from| *from >= sentence.start);
            if let Some(from) = from.filter(|from| {
                (*from..begin)
                    .zip(words)
                    .all(|(at, word)| self.w(at) == *word)
            }) {
                return Some(back(from, &AROUND));
            }
        }
        (begin == sentence.start || !OTHERS.has(self.before(begin))).then_some(begin)
    }

    /// What stands in front of a request. A time there is the time of the request, unless it belongs to a
    /// thought of its own.
    fn lead(&self, front: Range<usize>, time: &mut Option<Spoken>) -> Lead {
        let mut thought: Option<Range<usize>> = None;
        let mut at = front.start;
        while at < front.end {
            let word = self.w(at);
            if mark(word) || OPENING.has(word) || FILLER.has(word) {
                at += 1;
                continue;
            }
            if matches!(word, "guten" | "good") {
                at += 2;
                continue;
            }
            let from = at;
            let spoken = phrase(&self.tokens[..front.end], at, false);
            at = spoken.map_or(at + 1, |(_, next)| next);
            if thought.is_some() || !spoken.is_some_and(|(spoken, _)| joined(time, spoken)) {
                thought.get_or_insert(from..at).end = at;
            }
        }
        let Some(thought) = thought else {
            return Lead::Clear;
        };
        *time = None;
        let has = |words: &Words| self.find(front.clone(), words).is_some();
        let gap = |words: &Words| self.find(thought.end..front.end, words).is_some();
        let apart = gap(&Words(", - – — ) und and also so then dann")) && !gap(&Words(":"));
        // "Hey Claude erinner mich", "@claude erinner mich", "Claude erinner mich"
        let called = matches!(
            self.w(front.start),
            "hey" | "hi" | "hallo" | "hello" | "ok" | "okay" | "@"
        );
        if has(&SUPPOSED) || has(&SAYING) && has(&CONDITION) {
            Lead::Nothing
        } else if has(&SAYING) {
            let his = SAYING.has(self.before(thought.end)) || gap(&Words(":"));
            if his {
                Lead::Nothing
            } else {
                Lead::Doubt(Why::Unclear)
            }
        } else if has(&CONDITION) {
            Lead::Doubt(Why::Condition)
        } else if ASKING.has(self.w(thought.start)) && !apart {
            Lead::Nothing
        } else if called && thought.len() < 3 || front.len() == 1 {
            Lead::Clear
        } else if apart {
            Lead::Thought(thought)
        } else {
            Lead::Doubt(Why::Unclear)
        }
    }

    /// Whether the topic is announced here, and not merely begins.
    fn announces(&self, at: usize) -> bool {
        const MARKS: Words = Words("an ans daran dran dass wegen fuer to about of that for");
        MARKS.has(self.w(at)) || self.before(at) == ":"
    }

    /// What in the topic speaks against setting the reminder. `timed`: its time is known already.
    fn objection(&self, topic: Range<usize>, request: &Request, timed: bool) -> Option<Why> {
        const EARLIER: Words = Words("vor vorher davor before earlier prior ahead");
        let tokens = &self.tokens[..topic.end];
        for at in topic.clone() {
            let word = self.w(at);
            // "to ask Bob if he is coming" is no condition.
            let asked = || {
                self.find(
                    topic.start..at,
                    &Words("ask check see know verify test find wonder decide"),
                )
            };
            // "den Termin um 9, eine Stunde vor Beginn"
            let early = || {
                length_end(tokens, at)
                    .is_some_and(|next| next < topic.end && EARLIER.has(self.w(next)))
            };
            if CONDITION.has(word) && !(word == "if" && asked().is_some())
                || matches!(word, "vorher" | "davor" | "beforehand" | "rechtzeitig")
                || early()
            {
                return Some(Why::Condition);
            }
            if at > topic.start && self.request(at, &(at..topic.end)).is_some() {
                return Some(Why::Several);
            }
            // "… an den Müll und in zwei Stunden an die Wäsche"
            let joins = JOINS.has(word)
                || timed && word == "," && matches!(self.w(topic.start), "an" | "ans");
            if let Some((spoken, _)) = phrase(tokens, at + usize::from(joins), request.order) {
                if spoken.repeats() {
                    return Some(Why::Repeats);
                }
                if joins && spoken.exact() {
                    return Some(Why::Several);
                }
            }
            if matches!((word, self.w(at + 1)), ("doch" | "lieber", "nicht")) {
                return Some(Why::Unclear);
            }
        }
        None
    }

    /// Whether the topic names a day that may be the day of the reminder: "erinner mich um 18 Uhr an die
    /// Präsentation morgen". A day in a clause belongs to it.
    fn names_day(&self, topic: &Range<usize>) -> bool {
        const CLAUSE: Words = Words("daran dran dass that ,");
        let tokens = &self.tokens[..topic.end];
        topic
            .clone()
            .take_while(|at| !CLAUSE.has(self.w(*at)))
            .any(|at| {
                phrase(tokens, at, false).is_some_and(|(spoken, _)| spoken.dated())
                    && !self.tied(at)
            })
    }

    fn tied(&self, at: usize) -> bool {
        let before = self.before(at);
        BOUND.has(before) || TIED.has(before)
    }

    /// The time in a topic. "Remind me to call mom at 5pm" names that of the reminder. In "erinner mich an den
    /// Termin um 9" it may be that of the appointment: then it is only suggested.
    fn time_in(&self, topic: Range<usize>, request: &Request) -> Result<Spoken, Option<Spoken>> {
        const NO_VERB: Words = Words("the a an my our your this that be all");
        let does = match self.w(topic.start) {
            "to" => !NO_VERB.has(self.w(topic.start + 1)),
            first => first == "not",
        };
        let tokens = &self.tokens[..topic.end];
        let mut found = None;
        let mut at = topic.start;
        while at < topic.end {
            let Some((spoken, next)) = phrase(tokens, at, false) else {
                at += 1;
                continue;
            };
            if found.is_some() {
                return Err(None);
            }
            let last = (next..topic.end).all(|at| self.idle(at) || request.own.contains(&at));
            let event = self.find(topic.start + 2..at, &EVENT).is_some();
            found = Some((spoken, does && last && !event && !self.tied(at)));
            at = next;
        }
        match found {
            Some((spoken, true)) => Ok(spoken),
            found => Err(found.map(|(spoken, _)| spoken)),
        }
    }

    /// Whether a sentence is a question, which names no topic for the next one.
    fn asks(&self, sentence: &Range<usize>) -> bool {
        self.w(sentence.end) == "?" || ASKING.has(self.w(sentence.start))
    }

    /// Whether a sentence changes the request before it: "Nein, lieber in 3 Stunden.", "Vergiss es.", "Oder um
    /// neun?", "Und an die Wäsche."
    fn changes(&self, sentence: &Range<usize>) -> bool {
        let Some(first) = sentence.clone().find(|at| !mark(self.w(*at))) else {
            return false;
        };
        let more = JOINS.has(self.w(first));
        let from = first + usize::from(more || matches!(self.w(first), "ach" | "oh" | "ah"));
        let next = self.past_fillers(from);
        BACK.has(self.w(from))
            || (self.w(from), self.w(from + 1)) == ("war", "nur")
            || more && matches!(self.w(next), "an" | "ans" | "to" | "about" | "also")
            || phrase(&self.tokens[..sentence.end], next, false)
                .is_some_and(|(spoken, _)| spoken.exact())
    }

    /// The words of the person from one token to another, with the mark at the end.
    fn text(&self, from: usize, to: usize) -> String {
        let last = if matches!(self.w(to), "." | "!" | "?" | "…") {
            to
        } else {
            to - 1
        };
        let start = self.tokens.get(from).map_or(0, |token| token.span.start);
        let end = self
            .tokens
            .get(last)
            .map_or(self.message.len(), |token| token.span.end);
        short(&self.message[start..end])
    }
}
