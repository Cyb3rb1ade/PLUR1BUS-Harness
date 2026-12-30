//! The words of a text as [`super`] compares them, and what each of them does to its sentence.
//!
//! The lists are no grammar. A word that is on none of them is an ordinary one, and that it is there, and in
//! its place, is asked in any case. They say which words make another statement of a sentence.

use std::{collections::HashMap, sync::OnceLock};

/// What a word does to its sentence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Kind {
    /// A number, a sign, a path, an address, a name out of code, a label or an abbreviation. Its case counts.
    Exact,
    /// "not", "without", "only", "always".
    Absolute,
    /// An "or", a time, use or liking, a person, a doubt.
    Mark,
    /// An article or an "and".
    Small,
    /// Every other word.
    Plain,
}

/// One word. Whether it begins with a capital is no difference to another one.
#[derive(Clone, Debug)]
pub(super) struct Word {
    pub(super) text: String,
    pub(super) kind: Kind,
    /// A name, or a German noun.
    pub(super) capital: bool,
    /// It means something that stood before it.
    pub(super) back: bool,
}

impl PartialEq for Word {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind && self.text == other.text
    }
}

/// The words up to a full stop, a question mark or an exclamation mark.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Sentence {
    pub(super) words: Vec<Word>,
    pub(super) question: bool,
}

/// Such a sentence says less with every word that is added.
const ABSOLUTE: &str = "\
    nicht nichts nie niemals niemand niemandem niemanden nirgends nirgendwo nimmer kein keine \
    keinem keinen keiner keines keinerlei keinesfalls keineswegs weder ohne außer ausser \
    ausgenommen kaum statt anstatt nein nur lediglich ausschließlich ausschliesslich einzig \
    einzige einzigen einziger immer stets jede jedem jeden jeder jedes alle allem allen aller \
    alles not no none nothing nobody nowhere never neither nor without except hardly barely \
    instead cannot only solely exclusively just always every everybody everyone everything \
    everywhere all any each aint arent cant couldnt didnt doesnt dont hadnt hasnt havent isnt \
    shouldnt wasnt werent wont wouldnt";
const OR: &str = "oder bzw beziehungsweise entweder or either respectively und/oder and/or";
const WAS: &str = "\
    war waren warst wart wurde wurden wurdest hatte hatten hattest hattet gewesen früher frühere \
    früherer damals gestern vorgestern ehemals ehemalig ehemalige ehemaligen ehemaliger einst \
    bisher zuvor vorher letzte letztem letzten letzter letztes vergangene vergangenen \
    vergangenheit was were had did been formerly former previously yesterday ago last once \
    earlier past";
const IS: &str = "\
    jetzt nun derzeit aktuell momentan zurzeit inzwischen mittlerweile noch heute bereits schon \
    now currently today still already anymore yet";
const WILL: &str = "\
    wird werden wirst werde werdet bald demnächst künftig zukünftig nächste nächstem nächsten \
    nächster nächstes übermorgen plant planen plane geplant zukunft will shall going soon \
    tomorrow next upcoming plan plans planned intends future";
/// From when to when.
const WHEN: &str = "\
    bis seit before after until till since montag montags dienstag dienstags mittwoch mittwochs \
    donnerstag donnerstags freitag freitags samstag samstags sonnabend sonntag sonntags morgens \
    vormittags mittags nachmittags abends nachts wochenende monday mondays tuesday tuesdays \
    wednesday wednesdays thursday thursdays friday fridays saturday saturdays sunday sundays \
    weekend weekends januar februar märz april mai juni juli august september oktober november \
    dezember january february march may june july october december";
const USE: &str = "\
    nutzt nutze nutzen nutzte nutzten benutzt benutze benutzen benutzte verwendet verwende \
    verwenden verwendete braucht brauche brauchen use uses used using need needs needed";
const LIKING: &str = "\
    mag magst mögen mochte möchte möchten möchtest liebt liebe lieben liebte lieber liebsten \
    bevorzugt bevorzuge bevorzugen bevorzugte gern gerne hasst hasse hassen wollen wollte \
    wünscht wünsche wünschen like likes liked love loves loved prefer prefers preferred hate \
    hates hated want wants wanted wish wishes wished enjoy enjoys enjoyed dislike dislikes \
    favorite favourite";
/// Who speaks and who is spoken to.
const PERSON: &str = "\
    ich mich mir mein meine meinem meinen meiner meines du dich dir dein deine deinem deinen \
    deiner deines wir uns unser unsere unserem unseren unserer unseres euch euer eure eurem \
    euren eurer man jemand i me my mine myself you your yours we us our ours himself herself \
    someone somebody";
/// These mean something that stood before them.
const BACK: &str = "\
    er ihn ihm sein seine seinem seinen seiner seines sie ihr ihre ihrem ihren ihrer ihres ihnen \
    denen es dies diese diesem diesen dieser dieses jene jenem jenen jener jenes dort dabei \
    dadurch dafür daher damit danach dann darauf daraus darin davon dazu deshalb deswegen he him \
    his she her hers it its they them their theirs this these those there then therefore such";
/// What is thought, said, possible, on a condition or not exact.
const DOUBT: &str = "\
    vielleicht möglicherweise eventuell wahrscheinlich vermutlich angeblich wohl könnte könnten \
    kann können dürfen dürfte dürften sollte sollten soll sollen würde würden müsste muss müssen \
    falls fall falle wenn sofern sobald ob glaubt glaube glauben meint sagt sagte laut behauptet \
    denkt denke vermutet hofft ungefähr etwa circa rund fast mindestens höchstens maximal \
    minimal selten manchmal oft öfter häufig meist meistens gelegentlich normalerweise \
    eigentlich weniger mehr theorie träume träumen maybe perhaps possibly probably likely might \
    could can would should must if unless whether when while case says said claims claimed \
    thinks think thought believes believe according allegedly supposedly reportedly hopes hope \
    about around roughly approximately almost nearly rarely seldom sometimes often usually \
    mostly occasionally normally less more fewer theory dream dreams";
const NUMBERS: &str = "\
    eins zwei drei vier fünf sechs sieben acht neun zehn elf zwölf hundert tausend million \
    millionen dutzend halb halbe halben doppelt zweimal dreimal viertel one two three four five \
    six seven eight nine ten eleven twelve hundred thousand billion half double twice";
const SMALL: &str = "\
    und sowie der die das den dem des ein eine einem einen einer eines and the a an";
/// What begins a further phrase.
const CONNECTS: &str = "\
    und sowie in im ins an am auf aus bei beim mit für von vom vor zu zum zur nach über unter um \
    neben zwischen hinter durch während weil denn da and at on near with for from to by of over \
    under via inside outside between through during because which who whose where";

/// Signs that belong to the sentence and not to the word beside them.
const STOPS: &str = "()[]{}\"„“”‚'«»‹›…,;:.!?¿¡`";
/// "Die ist neu": the article stands for something that was named before.
const VERBS: &str = "\
    ist sind war waren hat haben hatte hatten wird werden kann muss soll kommt geht steht liegt \
    gehört";
/// These are written with a capital when they mean the person spoken to.
const POLITE: &str = "sie ihnen ihr ihre ihrem ihren ihrer ihres";

fn is(word: &str, list: &str) -> bool {
    list.split(' ').any(|other| other == word)
}

fn listed(word: &str) -> Option<Kind> {
    static KINDS: OnceLock<HashMap<&str, Kind>> = OnceLock::new();
    let kinds = KINDS.get_or_init(|| {
        let marks = [OR, WAS, IS, WILL, WHEN, USE, LIKING, PERSON, BACK, DOUBT];
        [
            (ABSOLUTE, Kind::Absolute),
            (NUMBERS, Kind::Exact),
            (SMALL, Kind::Small),
        ]
        .into_iter()
        .chain(marks.map(|list| (list, Kind::Mark)))
        .flat_map(|(list, kind)| list.split(' ').map(move |word| (word, kind)))
        .collect()
    });
    kinds.get(word).copied()
}

impl Word {
    /// `first`: it begins a sentence, and `next` is what follows.
    fn read(core: &str, first: bool, next: Option<&str>) -> Self {
        let lower = core.to_lowercase();
        let mut chars = core.chars();
        let capital = chars.next().is_some_and(char::is_uppercase);
        let alone = chars.as_str().is_empty();
        let ordinary = core
            .chars()
            .all(|c| c.is_alphabetic() || matches!(c, '-' | '\''))
            && !chars.any(char::is_uppercase);
        let known = listed(&lower);
        let next = next.unwrap_or_default();
        // "Plan A" has a label and "A dog" an article.
        let label = capital
            && alone
            && core != "I"
            && !(first && core == "A" && next.starts_with(char::is_lowercase));
        let word = |text: &str, kind| Self {
            text: text.to_owned(),
            kind,
            capital,
            back: false,
        };
        if known == Some(Kind::Mark) && core.contains('/') {
            word(&lower, Kind::Mark)
        } else if !ordinary || label {
            word(core, Kind::Exact)
        } else if lower.ends_with("n't") {
            word(&lower, Kind::Absolute)
        } else if core == "morgen" {
            // "Morgen" is the morning.
            word(&lower, Kind::Mark)
        } else if capital && is(&lower, POLITE) {
            // At the beginning nobody can tell, so it stands for both.
            Self {
                back: first,
                ..word(core, Kind::Mark)
            }
        } else {
            let article = first && known == Some(Kind::Small) && is(next, VERBS);
            let back = is(&lower, BACK) || (first && lower == "that") || article;
            Self {
                back,
                ..word(&lower, known.unwrap_or(Kind::Plain))
            }
        }
    }

    pub(super) fn is_and(&self) -> bool {
        matches!(self.text.as_str(), "and" | "und" | "sowie")
    }

    /// Whether it begins a further phrase.
    pub(super) fn connects(&self) -> bool {
        matches!(self.kind, Kind::Plain | Kind::Small) && is(&self.text, CONNECTS)
    }
}

/// One spelling for signs that are written in several ways.
fn plain_signs(text: &str) -> String {
    let sign = |c: char| match c {
        '\u{2010}'..='\u{2015}' | '\u{2212}' => '-',
        '\u{2018}' | '\u{2019}' | '\u{02bc}' | '\u{00b4}' => '\'',
        _ => c,
    };
    text.chars().map(sign).collect()
}

/// The word in a piece of text between two spaces, without the stops around it.
fn core(piece: &str) -> &str {
    let stop = |c: char| STOPS.contains(c);
    // A dot in front belongs to a path or a name. "..." does not.
    let open = piece.trim_start_matches(|c| stop(c) && c != '.');
    let open = if open.starts_with("..") && !open.contains('/') {
        open.trim_start_matches('.')
    } else {
        open
    };
    open.trim_end_matches(stop)
}

/// The sentences of a text. The end of a line ends none: a heading belongs to what stands below it. "Dr."
/// and "3." do, and as the sentences of a text stay together nothing gets lost by that.
pub(super) fn sentences(text: &str) -> Vec<Sentence> {
    let text = plain_signs(text);
    let mut all = Vec::new();
    let mut open = Sentence::default();
    for line in text.lines() {
        let mut pieces = line.split_whitespace().peekable();
        // The sign in front of an item of a list.
        pieces.next_if(|piece| matches!(*piece, "-" | "*" | "•" | "+"));
        while let Some(piece) = pieces.next() {
            let core = core(piece);
            if !core.is_empty() {
                let next = pieces.peek().copied();
                let first = open.words.is_empty();
                open.words.push(Word::read(core, first, next));
            }
            let behind = piece.trim_end_matches(|c| "\"“”'»«)]".contains(c));
            if behind.ends_with(['.', '!', '?', '…']) {
                open.question = piece.contains('?');
                all.push(std::mem::take(&mut open));
            }
        }
    }
    all.push(open);
    all.retain(|sentence| !sentence.words.is_empty());
    all
}
