//! Shorter texts that stand for copies of cards in the `KNOWLEDGE.md` of a person.
//!
//! The file itself stays what promotions and people wrote. `condensed.json` beside it holds texts a model
//! made of a few of its copies each (`jobs::knowledge_condense`), with the copies they stand for. Recall
//! shows such a text instead of these copies only while every one of them is in the file as it was written
//! and its card may be read where somebody asks. Otherwise it shows the copies. So the second file can be
//! missing, old or damaged, and nothing is lost.
//!
//! Once a card is forgotten the texts made of it go too ([`super::promoted_copy::take_out`]).
use super::{
    conflict_file as io,
    promoted_copy::{copies, read, there, Locks, Rest, DOCUMENT},
};
use crate::{
    contract::{Cancel, EngineError, StoreError},
    recall::knowledge::{KnowledgeSection, PRIVATE_MAX_BYTES, PRIVATE_ROOT},
    store::directory::TrustedDirectory,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    io::Read,
    path::Path,
};

pub(crate) const NAME: &str = "condensed.json";
const SCHEMA: u8 = 1;

/// One copy in the file: its card, and the marker, which also stands for the text.
#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Source {
    pub id: String,
    pub copy: String,
}

/// A text, and the copies it stands for.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Text {
    /// The day of the newest of these copies.
    pub date: String,
    pub text: String,
    pub sources: Vec<Source>,
}

/// How often no text for a copy was good enough.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Refused {
    pub copy: Source,
    pub times: u8,
}

/// What lies beside the file.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Condensed {
    schema: u8,
    /// The limit was reached, and the goal below it is not yet: the next run goes on.
    pub under_way: bool,
    /// No model is asked before that time.
    pub not_before: i64,
    pub texts: Vec<Text>,
    pub refused: Vec<Refused>,
}

impl Default for Condensed {
    fn default() -> Self {
        Self {
            schema: SCHEMA,
            under_way: false,
            not_before: 0,
            texts: Vec::new(),
            refused: Vec::new(),
        }
    }
}

impl Condensed {
    fn parse(text: &str) -> Option<Self> {
        let whole = |text: &Text| !text.sources.is_empty() && !text.text.trim().is_empty();
        serde_json::from_str::<Self>(text)
            .ok()
            .filter(|all| all.schema == SCHEMA && all.texts.iter().all(whole))
    }

    fn encode(&self) -> Result<String, StoreError> {
        serde_json::to_string(self).map_err(|_| StoreError::Corrupt)
    }
}

/// A copy that is as a promotion wrote it, with nothing written below.
#[derive(Clone, Debug)]
pub(crate) struct Whole {
    pub source: Source,
    pub date: String,
    pub text: String,
}

fn whole(document: &str, agent: &str) -> Vec<Whole> {
    let (copies, _) = copies(document);
    let whole = copies
        .into_iter()
        .filter(|copy| !copy.note && copy.is_as_written_for(agent));
    whole
        .map(|copy| Whole {
            source: Source {
                id: copy.id.to_owned(),
                copy: copy.digest.to_owned(),
            },
            date: copy.date.to_owned(),
            text: copy.quoted,
        })
        .collect()
}

/// What lies beside the file, for recall. Without it the copies are shown.
pub(crate) fn kept(directory: &TrustedDirectory) -> Option<String> {
    let file = directory.open_file(NAME).ok()?;
    let mut text = String::new();
    file.take(PRIVATE_MAX_BYTES as u64 + 1)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() <= PRIVATE_MAX_BYTES).then_some(text)
}

/// The file as recall reads it: what is left of it without the copies a text stands for, and these texts.
/// `readable` says whether a card may be read where somebody asks. `kept` is what lies beside the file.
pub(crate) fn shown(
    document: String,
    kept: Option<&str>,
    agent: &str,
    readable: &dyn Fn(&str) -> bool,
) -> (String, Vec<KnowledgeSection>) {
    let texts = kept.and_then(Condensed::parse);
    let texts = texts.map(|all| all.texts).unwrap_or_default();
    if texts.is_empty() {
        return (document, Vec::new());
    }
    let (copies, _) = copies(&document);
    let mut there = HashMap::new();
    for copy in &copies {
        if !copy.note && copy.is_as_written_for(agent) {
            there.insert((copy.id, copy.digest), copy.start);
        }
    }
    let mut stood_for = HashSet::new();
    let mut sections = Vec::new();
    for text in &texts {
        let place = |source: &Source| {
            let at = there.get(&(source.id.as_str(), source.copy.as_str()))?;
            (!stood_for.contains(at) && readable(&source.id)).then_some(*at)
        };
        let places: Option<Vec<usize>> = text.sources.iter().map(place).collect();
        if let Some(places) = places {
            stood_for.extend(places);
            sections.push(section(text));
        }
    }
    let mut rest = Rest::of(&document);
    for copy in copies.iter().filter(|copy| stood_for.contains(&copy.start)) {
        rest.leave_out(copy);
    }
    let rest = rest.changed();
    (rest.unwrap_or(document), sections)
}

/// As a promotion writes a copy. The heading names one card, and how many more the text stands for.
fn section(text: &Text) -> KnowledgeSection {
    let more = match text.sources.len() {
        1 => String::new(),
        all => format!(" +{}", all - 1),
    };
    let heading = format!("{} · {}{more}", text.date, text.sources[0].id);
    let words = text.text.split_whitespace().collect::<Vec<_>>().join(" ");
    let quote = words
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    KnowledgeSection {
        text: format!("## {heading}\n\n> {quote}\n"),
        heading,
    }
}

/// What is left once these cards are forgotten; `None` if nothing told of them. What cannot be read goes as
/// a whole: nobody can say what it tells, and it can be made anew.
pub(super) fn without(kept: &str, cards: &HashSet<String>) -> Option<String> {
    let all = Condensed::parse(kept);
    let unread = all.is_none();
    let mut all = all.unwrap_or_default();
    let before = (all.texts.len(), all.refused.len());
    let told = |source: &Source| cards.contains(&source.id);
    all.texts.retain(|text| !text.sources.iter().any(told));
    all.refused.retain(|refused| !told(&refused.copy));
    let changed = unread || before != (all.texts.len(), all.refused.len());
    changed.then(|| all.encode().ok()).flatten()
}

/// The cards these texts were made of.
pub(super) fn named(kept: &str) -> Vec<String> {
    let texts = Condensed::parse(kept).unwrap_or_default().texts;
    let sources = texts.into_iter().flat_map(|text| text.sources);
    sources.map(|source| source.id).collect()
}

/// The directory of a person as it was read.
pub(crate) struct Place {
    directory: TrustedDirectory,
    /// The copies in the file, from the oldest to the newest.
    pub copies: Vec<Whole>,
    kept: Option<String>,
    pub condensed: Condensed,
}

impl Place {
    /// `None` where nothing was promoted for this person yet.
    ///
    /// # Errors
    ///
    /// One of the two files is there and cannot be read. Nothing is written over it.
    pub(crate) fn open(
        base: &Path,
        key: &str,
        agent: &str,
        cancel: &Cancel,
    ) -> Result<Option<Self>, EngineError> {
        let root = TrustedDirectory::open(base)?;
        let place = root.open_child(PRIVATE_ROOT);
        let Some(directory) = there(place.and_then(|root| root.open_child(key)))? else {
            return Ok(None);
        };
        let Some(document) = read(&directory, DOCUMENT, cancel)? else {
            return Ok(None);
        };
        let kept = read(&directory, NAME, cancel)?;
        let condensed = kept.as_deref().map_or_else(
            || Ok(Condensed::default()),
            |kept| Condensed::parse(kept).ok_or(StoreError::Corrupt),
        )?;
        Ok(Some(Self {
            directory,
            copies: whole(&document, agent),
            kept,
            condensed,
        }))
    }

    /// Write what lies beside the file. The locks of a promotion are taken first. Then what was there is
    /// compared, and every copy in `used` is looked for in the file once more: somebody may have written to
    /// it by hand. `check` says whether the cards are as they were.
    pub(crate) fn write(
        &mut self,
        next: Condensed,
        used: &[Source],
        (workspace, agent): (&Path, &str),
        cancel: &Cancel,
        check: &dyn Fn() -> Result<(), EngineError>,
    ) -> Result<(), EngineError> {
        let adaptive = TrustedDirectory::open(workspace)?.create_child(".adaptive-learning")?;
        let locks = Locks::take(&adaptive)?.ok_or(StoreError::Busy)?;
        let unchanged = || {
            locks.held()?;
            check()?;
            let document = read(&self.directory, DOCUMENT, cancel)?.unwrap_or_default();
            let there = whole(&document, agent);
            let there: HashSet<_> = there.into_iter().map(|copy| copy.source).collect();
            if used.iter().all(|source| there.contains(source)) {
                Ok(())
            } else {
                Err(StoreError::Unavailable.into())
            }
        };
        let text = next.encode()?;
        if text.len() > PRIVATE_MAX_BYTES {
            return Err(StoreError::Unavailable.into());
        }
        let old = self.kept.as_deref().map(str::as_bytes);
        let new = text.as_bytes();
        io::replace(&self.directory, NAME, old, new, cancel, &unchanged)?;
        if read(&self.directory, NAME, cancel)?.as_deref() != Some(text.as_str()) {
            return Err(StoreError::Corrupt.into());
        }
        self.kept = Some(text);
        self.condensed = next;
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "synthetic fixture failures are fatal")]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    const IDS: [&str; 3] = [
        "11111111-1111-4111-8111-111111111111",
        "22222222-2222-4222-8222-222222222222",
        "33333333-3333-4333-8333-333333333333",
    ];
    const TEXTS: [&str; 3] = [
        "The larch by the gate is from 1987.",
        "The gate squeaks <loudly>.",
        "The bench is red.",
    ];

    fn source(card: usize) -> Source {
        let digest = Sha256::digest(format!("agent\0{}\0{}", IDS[card], TEXTS[card]));
        Source {
            id: IDS[card].into(),
            copy: format!("{digest:x}"),
        }
    }

    /// The section as a promotion writes it (`promotion_plan`).
    fn copy(card: usize) -> String {
        let quote = TEXTS[card].replace('<', "&lt;").replace('>', "&gt;");
        format!(
            "\n<!-- plur1bus-promotion:{} -->\n## 2026-01-13 · {}\n\n> {quote}\n",
            source(card).copy,
            IDS[card]
        )
    }

    fn document() -> String {
        format!("# Knowledge\n{}{}{}", copy(0), copy(1), copy(2))
    }

    fn of_two() -> String {
        let text = Text {
            date: "2026-01-14".into(),
            text: "Larch by the <gate>\nfrom 1987, the gate squeaks loudly.".into(),
            sources: vec![source(0), source(1)],
        };
        let refused = Refused {
            copy: source(2),
            times: 1,
        };
        Condensed {
            texts: vec![text],
            refused: vec![refused],
            ..Condensed::default()
        }
        .encode()
        .unwrap()
    }

    #[test]
    fn a_text_stands_for_its_copies_and_the_rest_of_the_file_stays() {
        let kept = of_two();
        let (rest, sections) = shown(document(), Some(&kept), "agent", &|_| true);
        assert_eq!(rest, format!("# Knowledge\n{}", copy(2)));
        let heading = format!("2026-01-14 · {} +1", IDS[0]);
        let quote = "> Larch by the &lt;gate&gt; from 1987, the gate squeaks loudly.";
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].heading, heading);
        assert_eq!(sections[0].text, format!("## {heading}\n\n{quote}\n"));
    }

    /// A copy that is gone, was changed, has something below it or may not be read here: then every copy
    /// speaks for itself, and so it does where nothing usable lies beside the file.
    #[test]
    fn a_text_is_not_shown_once_one_of_its_copies_is_not() {
        let kept = of_two();
        let all = document();
        let noted = format!("{}mine\n", copy(1));
        for changed in [
            all.replace(&copy(1), ""),
            all.replace("squeaks", "sings"),
            all.replace(&copy(1), &noted),
        ] {
            assert_ne!(changed, all);
            let read = shown(changed.clone(), Some(&kept), "agent", &|_| true);
            assert_eq!(read, (changed, Vec::new()));
        }
        let unread = |id: &str| id != IDS[1];
        let read = shown(all.clone(), Some(&kept), "agent", &unread);
        assert_eq!(read, (all.clone(), Vec::new()));
        let read = shown(all.clone(), Some(&kept), "other", &|_| true);
        assert_eq!(read, (all.clone(), Vec::new()));
        let newer = kept.replace("\"schema\":1", "\"schema\":2");
        assert_ne!(newer, kept);
        for beside in [None, Some(""), Some("{"), Some("{}"), Some(newer.as_str())] {
            let read = shown(all.clone(), beside, "agent", &|_| true);
            assert_eq!(read, (all.clone(), Vec::new()), "{beside:?}");
        }
    }

    #[test]
    fn a_forgotten_card_takes_every_text_along_that_was_made_of_it() {
        let kept = of_two();
        assert_eq!(named(&kept), [IDS[0], IDS[1]]);
        let cards = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect();
        for gone in [IDS[0], IDS[1]] {
            let rest = without(&kept, &cards(&[gone])).unwrap();
            assert!(!rest.contains("Larch") && rest.contains(IDS[2]), "{rest}");
            assert_eq!(without(&rest, &cards(&[gone])), None);
        }
        let rest = without(&kept, &cards(&[IDS[2]])).unwrap();
        assert!(rest.contains("Larch") && !rest.contains(IDS[2]), "{rest}");
        let other = cards(&["44444444-4444-4444-8444-444444444444"]);
        assert_eq!(without(&kept, &other), None);
        // Nobody can say what this tells of.
        let rest = without("{\"texts\":\"Larch", &other).unwrap();
        assert_eq!(rest, Condensed::default().encode().unwrap());
    }
}
