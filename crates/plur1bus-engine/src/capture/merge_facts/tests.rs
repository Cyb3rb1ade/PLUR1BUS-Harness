//! The rules as tables. What they refuse passes the guards of the pin, so it would slip through without them.
use super::*;

fn same(one: &str, other: &str) -> bool {
    duplicate(one, other).unwrap()
}
fn holds(one: &str, other: &str, whole: &str) -> bool {
    merged(one, other, whole).unwrap()
}
fn pin_same(one: &str, other: &str) -> bool {
    merge_safety::safe_duplicate(&one.into(), &other.into()).unwrap()
}
fn pin_holds(one: &str, other: &str, whole: &str) -> bool {
    merge_safety::preserves_facts(&one.into(), &other.into(), &whole.into()).unwrap()
}

/// What was said, and what a merged text made of it. For the pin both have the same words.
#[rustfmt::skip]
const TURNED: &[(&str, &str, &str)] = &[
    ("number", "The pump runs at -5 degrees", "The pump runs at 5 degrees"),
    ("number", "Raum 3 hat 12 Plätze", "Raum 12 hat 3 Plätze"),
    ("unit", "Karl takes 5 mg iron and 10 g salt", "Karl takes 5 g iron and 10 mg salt"),
    ("unit", "Der Sender hat 5 mW", "Der Sender hat 5 MW"),
    ("sign", "The valve opens at x < 5", "The valve opens at x > 5"),
    ("sign", "Die Summe ist x + y", "Die Summe ist x - y"),
    ("path", "The log is in /var/app/log", "The log is in /var/log/app"),
    ("path", "Das Skript liegt in src/alt/neu.rs", "Das Skript liegt in src/neu/alt.rs"),
    ("address", "Mail goes to one.two@example.org", "Mail goes to two.one@example.org"),
    ("address", "Die Seite ist https://example.org/a1/b2", "Die Seite ist https://example.org/b2/a1"),
    ("negation", "Anna eats no fish and meat", "Anna eats fish and no meat"),
    ("negation", "Anna isst Fisch und nicht Fleisch", "Anna isst nicht Fisch und Fleisch"),
    ("or", "Karl drinks tea or coffee", "Karl drinks tea and coffee"),
    ("or", "Karl trinkt Tee oder Kaffee und Wasser", "Karl trinkt Tee und Kaffee oder Wasser"),
    ("tense", "Karl is in Berlin", "Karl was in Berlin"),
    ("tense", "Karl ist in Berlin", "Karl war in Berlin"),
    ("use", "Karl uses the red tractor", "Karl likes the red tractor"),
    ("use", "Karl nutzt den roten Traktor", "Karl mag den roten Traktor"),
    ("person", "Anna helps Karl", "Karl helps Anna"),
    ("person", "Er hilft Karl", "Sie hilft Karl"),
];

#[test]
fn a_turned_statement_is_not_what_was_said() {
    for (rule, said, turned) in TURNED {
        let more = |text: &str| format!("{text} near the harbour.");
        assert!(
            pin_holds(said, &more(said), &more(turned)),
            "{rule}: {turned}"
        );
        assert!(!holds(said, &more(said), &more(turned)), "{rule}: {turned}");
        // Nothing turned. What is denied is never put together.
        assert_eq!(
            holds(said, said, said),
            *rule != "negation",
            "{rule}: {said}"
        );
        assert!(!same(said, turned), "{rule}: {turned}");
        assert!(same(said, &format!("  {said}! ")), "{rule}: {said}");
    }
}

/// To the pin these are one statement: they differ in signs and small words only.
#[test]
#[rustfmt::skip]
fn what_differs_in_a_sign_or_a_small_word_is_no_duplicate() {
    for (rule, said, other) in [
        ("number", "The pump runs at -5 degrees", "The pump runs at 5 degrees"),
        ("unit", "Der Sender hat 5 mW", "Der Sender hat 5 MW"),
        ("sign", "The valve opens at x < 5", "The valve opens at x > 5"),
        ("path", "The log is in /var/app", "The log is in var-app"),
        ("address", "Mail goes to one.two@example.org", "Mail goes to one-two@example.org"),
        ("or", "Karl drinks tea or coffee", "Karl drinks tea and coffee"),
        ("tense", "Karl ist in Berlin", "Karl war in Berlin"),
        ("use", "Karl uses the red tractor", "Karl likes the red tractor"),
        ("person", "Er hilft Karl", "Sie hilft Karl"),
        ("person", "Ich helfe Ihnen", "Ich helfe ihnen"),
        ("question", "Karl comes to Bonn?", "Karl comes to Bonn."),
        ("feeling", "Karl comes to Bonn \u{1f600}", "Karl comes to Bonn \u{1f622}"),
    ] {
        assert!(pin_same(said, other), "{rule}: {other}");
        assert!(!same(said, other), "{rule}: {other}");
    }
    for (said, other) in [
        ("Das Tor ist grün, sagt Karl.", "das tor ist  grün sagt karl"),
        ("Karl isst Fisch. Anna isst Brot.", "Karl isst Fisch, Anna isst Brot!"),
        ("Anna\u{2019}s boat isn\u{2019}t new", "Anna's boat isn't new"),
        ("Karl knows the \"old\" way", "Karl knows the old way..."),
    ] {
        assert!(same(said, other), "{other}");
    }
    assert!(!same("", "") && !same("...", "?"));
}

/// A sentence that goes on, once with a phrase that takes something from it or says more than it can hold,
/// once with an ordinary one. Only the second still says what stood there before.
#[rustfmt::skip]
const GOES_ON: &[(&str, &str, &str, &str)] = &[
    ("negation", "Karl eats fish", "and no bread", "and fresh bread"),
    ("negation", "Karl eats fish", "because Anna doesn't", "because Anna does"),
    ("negation", "Karl isst Fisch", "und kein Brot", "und frisches Brot"),
    ("or", "Karl drinks tea", "in Bonn or coffee in Rome", "in Bonn and coffee in Rome"),
    ("or", "Karl trinkt Tee", "in Bonn oder Kaffee in Rom", "in Bonn und Kaffee in Rom"),
    ("tense", "The shed is open", "for the former owner", "for the new owner"),
    ("tense", "Der Schuppen ist offen", "für die ehemalige Besitzerin", "für die neue Besitzerin"),
    ("tense", "The shed is open", "on the currently dry side", "on the dry side"),
    ("tense", "Der Schuppen ist offen", "auf der derzeit trockenen Seite", "auf der trockenen Seite"),
    ("tense", "The flat is free", "for the next guest", "for the quiet guest"),
    ("tense", "Die Wohnung ist frei", "für den nächsten Gast", "für den ruhigen Gast"),
    ("tense", "Die Wohnung ist frei", "für Karl morgen", "für Karl allein"),
    ("time", "The shed is open", "on Sundays", "on request"),
    ("time", "Der Schuppen ist offen", "am Wochenende", "am Hafen"),
    ("use", "Karl calls Anna", "because Karl needs help", "because Karl gets help"),
    ("use", "Karl ruft Anna", "weil Karl Hilfe braucht", "weil Karl Hilfe holt"),
    ("liking", "Karl calls Anna", "because Karl likes Anna", "because Karl sees Anna"),
    ("liking", "Karl ruft Anna", "weil Karl Anna mag", "weil Karl Anna sieht"),
    ("person", "The letter is from Anna", "and from me", "and from Bob"),
    ("person", "Der Brief ist von Anna", "und von mir", "und von Bernd"),
    ("person", "Karl paints the door", "with her brush", "with a brush"),
    ("person", "Karl streicht die Tür", "mit ihrem Pinsel", "mit einem Pinsel"),
    ("doubt", "Karl visits Anna", "in Rome perhaps", "in Rome alone"),
    ("doubt", "Karl besucht Anna", "in Rom vielleicht", "in Rom allein"),
    ("number", "Karl pays 5 euros", "for 3 weeks", "for bread"),
    ("number", "Karl zahlt 5 Euro", "für drei Wochen", "für Brot"),
    ("sign", "Karl pays 5 euros", "with x = y", "with a card"),
];

#[test]
fn a_sentence_that_goes_on_keeps_what_it_said() {
    for (rule, said, marked, ordinary) in GOES_ON {
        for (phrase, expected) in [(marked, false), (ordinary, true)] {
            let longer = format!("{said} {phrase}.");
            assert!(pin_holds(said, &longer, &longer), "{rule}: {longer}");
            assert_eq!(holds(said, &longer, &longer), expected, "{rule}: {longer}");
            assert_eq!(holds(&longer, said, &longer), expected, "{rule}: {longer}");
        }
    }
}

/// Two texts and what they became. Where nothing stands there, it is the second one.
#[rustfmt::skip]
const LOST: &[(&str, &str, &str, &str)] = &[
    ("subject", "Karl lives in Bonn.", "The brother of Karl lives in Bonn.", ""),
    ("longer word", "Karl has a dog.", "Karl has a dog house.", ""),
    ("longer word", "Karl has a dog.", "Karl has a dog house in Bonn.", ""),
    ("verb in two parts", "Karl baut das Haus.", "Karl baut das Haus um.", ""),
    ("verb in two parts", "Karl baut das Haus.", "Karl baut das Haus um und zieht ein.", ""),
    ("verb in two parts", "Karl ruft Anna.", "Karl ruft Anna und Bernd an.", ""),
    ("word put in", "Karl has the key.", "Karl has lost the key.", ""),
    ("word put in", "Karl has cats.", "Karl has sold dogs and cats.", ""),
    ("word put in", "Karl verkauft Boote.", "Karl verkauft gestohlene Boote.", ""),
    ("last number", "Der Preis ist 5.", "Der Preis ist 5 im Monat.", ""),
    ("two people", "Karl bought a house.", "Anna and Karl bought a house.", ""),
    ("two people", "Karl drives a car.", "Anna drives a bus.", "Karl drives a bus and Anna drives a car."),
    ("two people", "Karl fährt ein Auto.", "Anna fährt einen Bus.", "Karl fährt einen Bus und Anna fährt ein Auto."),
    ("together", "Karl has a dog. It is black.", "Karl has a cat. It is white.", "Karl has a dog. It is white. Karl has a cat. It is black."),
    ("before it", "The lamp is on the desk.", "It is broken.", "The lamp is on the desk. It is broken."),
    ("before it", "The lamp is on the desk.", "That is broken.", "The lamp is on the desk. That is broken."),
    ("before it", "Die Lampe steht auf dem Tisch.", "Die ist kaputt.", "Die Lampe steht auf dem Tisch. Die ist kaputt."),
    ("before it", "Karl has a dog. It is black.", "Karl has a dog and a cat.", "Karl has a dog and a cat. It is black."),
    ("new name", "Karl has a boat.", "Karl has a boat in Rome.", "Karl has a boat in Rome with Bernd."),
    ("new number", "Karl has a boat.", "Karl has a boat in Rome.", "Karl has a boat in Rome with 2 sails."),
    ("new sentence", "Karl has a boat.", "Karl has a boat in Rome.", "Karl has a boat in Rome. The boat is red."),
    ("question", "Karl has a boat.", "Karl has a boat in Rome.", "Karl has a boat in Rome?"),
];
/// What two texts may become.
#[rustfmt::skip]
const KEPT: &[(&str, &str, &str)] = &[
    ("Karl has a dog.", "Karl has a cat.", "Karl has a dog and a cat."),
    ("Karl hat einen Hund.", "Karl hat eine Katze.", "Karl hat einen Hund und eine Katze."),
    ("Karl has a dog.", "Anna has a cat.", "Karl has a dog. Anna has a cat."),
    ("Karl has a dog. It is black.", "Anna has a cat.", "Anna has a cat. Karl has a dog. It is black."),
    ("Dr. Vogel kommt am 3. Mai.", "Dr. Vogel kommt am 3. Mai nach Bonn.", "Dr. Vogel kommt am 3. Mai nach Bonn."),
];

#[test]
fn a_merged_text_takes_sentences_as_they_are() {
    for (rule, one, other, whole) in LOST {
        let whole = if whole.is_empty() { other } else { whole };
        assert!(pin_holds(one, other, whole), "{rule}: {whole}");
        assert!(!holds(one, other, whole), "{rule}: {whole}");
    }
    for (one, other, whole) in KEPT {
        assert!(holds(one, other, whole), "{whole}");
    }
    assert!(!holds("", "", "") && !holds("Karl has a dog.", "", "Karl has a dog."));
}

/// A text of this length is not worth the comparison. It stays.
#[test]
fn a_very_long_text_stays() {
    let long = "word ".repeat(LONGEST / 5 + 1);
    assert!(!same(&long, &long) && !holds(&long, &long, &long));
    let nearly = "word ".repeat(LONGEST / 5);
    let started = std::time::Instant::now();
    assert!(same(&nearly, &nearly));
    holds(&nearly, &nearly, &nearly);
    assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
}

#[test]
fn a_settled_contradiction_keeps_every_number_and_no_other() {
    let (one, other) = ("The rent is 500 euros", "The rent is 600 euros from May");
    let settled = "The rent went from 500 to 600 euros in May";
    assert!(keeps_exact(one, other, settled));
    for lost in [
        "The rent is 600 euros from May",
        "The rent went from 500 to 600 euros on 1 May",
        "The rent went from 500 to 650 euros in May",
    ] {
        assert!(!keeps_exact(one, other, lost), "{lost}");
    }
}
