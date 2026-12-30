use super::*;

fn filler(from: usize, count: usize) -> String {
    let line = |n| format!("Absatz {n} erzählt etwas über das Wetter und nichts von Belang. ");
    (from..from + count).map(line).collect()
}

fn read(question: &str, text: &str) -> String {
    let usual = text.chars().take(300).collect();
    EvidenceWindows::new(question).document(FIRST_PLACE, text, usual)
}

/// Whole sentences of the text, word for word, and not more of them than allowed.
fn check(text: &str, part: &str) {
    assert!(utf16_len(part) <= MAX_UNITS, "{}", utf16_len(part));
    let at = text.find(part).unwrap();
    assert!(
        at == 0
            || text[..at].trim_end().ends_with(['.', '!', '?', '…', '\n'])
            || text[..at].ends_with('\n'),
        "{part}"
    );
    assert!(
        part.ends_with(['.', '!', '?', '…']) || at + part.len() == text.trim_end().len(),
        "{part}"
    );
}

#[test]
fn from_the_fourth_card_on_the_reranker_reads_the_part_the_question_is_about() {
    let text = format!(
        "{}Der Schlüssel zum Serverschrank liegt in der blauen Dose. Sie steht im Flur. {}",
        filler(0, 40),
        filler(40, 40)
    );
    let usual: String = text.chars().take(900).collect();
    let windows = EvidenceWindows::new("Wo liegt der Schlüssel für den Server?");
    for place in 0..FIRST_PLACE {
        assert_eq!(windows.document(place, &text, usual.clone()), usual);
    }
    let part = windows.document(FIRST_PLACE, &text, usual.clone());
    assert!(
        part.starts_with(
            "Der Schlüssel zum Serverschrank liegt in der blauen Dose. Sie steht im Flur."
        ),
        "{part}"
    );
    assert!(utf16_len(&part) > MAX_UNITS - 100, "{}", utf16_len(&part));
    check(&text, &part);
}

#[test]
fn a_short_card_and_one_shown_as_a_whole_stay_as_they_are() {
    let windows = EvidenceWindows::new("Wo liegt der Schlüssel?");
    let short = "Der Schlüssel liegt im Flur. ".repeat(10);
    assert_eq!(windows.document(5, &short, "Kurz.".into()), "Kurz.");
    let whole = "Der Schlüssel liegt im Flur. ".repeat(20);
    assert_eq!(
        windows.document(5, &whole, whole.trim().into()),
        whole.trim()
    );
    // Longer than its summary and short enough: all of it.
    assert_eq!(windows.document(5, &whole, "Kurz.".into()), whole.trim());
    // Nothing to read in the text.
    assert_eq!(windows.document(5, "", "Kurz.".into()), "Kurz.");
}

#[test]
fn a_summary_that_is_too_long_itself_is_cut_as_well() {
    let long = filler(0, 40);
    let part =
        EvidenceWindows::new("Wo liegt der Schlüssel?").document(3, "Kurz.", long.trim().into());
    check(&long, &part);
    assert!(part.starts_with("Absatz 0 "));
}

#[test]
fn without_an_answer_it_is_the_beginning_and_at_the_end_what_stands_before() {
    let text = filler(0, 60);
    let part = read("Wo liegt der Schlüssel?", &text);
    assert!(part.starts_with("Absatz 0 "));
    check(&text, &part);
    let text = format!("{}Der Schlüssel liegt im Flur.", filler(0, 60));
    let part = read("Wo liegt der Schlüssel?", &text);
    assert!(part.ends_with(" Der Schlüssel liegt im Flur."));
    assert!(utf16_len(&part) > MAX_UNITS - 100);
    check(&text, &part);
}

#[test]
fn the_run_with_most_of_the_question_wins_and_a_rare_word_counts_more() {
    let text = format!(
        "Der Drucker ist neu. {}Der Drucker ist laut. {}Der Drucker braucht Toner von Eva. {}",
        filler(0, 30),
        filler(30, 30),
        filler(60, 30)
    );
    let part = read("Welchen Toner braucht der Drucker?", &text);
    assert!(
        part.starts_with("Der Drucker braucht Toner von Eva."),
        "{part}"
    );
    check(&text, &part);
}

#[test]
fn an_abbreviation_does_not_end_a_sentence() {
    for (text, count) in [
        (
            "Am 3. Mai kommt Dr. Weber. Er bringt z. B. Tee mit. Gut!",
            3,
        ),
        ("Ask Mr. Smith on No. 123. He knows.", 2),
        ("Nr. 7 ist frei.\nSt. Pauli gewinnt.", 2),
    ] {
        let found = sentences(text, &[]);
        let shown: Vec<_> = found.iter().map(|s| &text[s.from..s.to]).collect();
        assert_eq!(shown.len(), count, "{shown:?}");
    }
}

#[test]
fn a_sentence_that_is_too_long_is_cut_between_words_and_characters() {
    let family = "👩‍👩‍👧‍👦";
    let text = format!("{}Schlüssel {}", "blau ".repeat(400), "grün ".repeat(400));
    let part = read("Wo liegt der Schlüssel?", &text);
    assert!(utf16_len(&part) <= MAX_UNITS && utf16_len(&part) > MAX_UNITS - 20);
    assert!(
        part.starts_with("blau blau ")
            && part.contains(" Schlüssel grün ")
            && part.ends_with(" grün"),
        "{part}"
    );
    assert!(part.find("Schlüssel").unwrap() <= LEAD_UNITS);
    // Eleven units each: the window ends with a whole one.
    let text = family.repeat(300);
    let part = read("Wo liegt der Schlüssel?", &text);
    assert_eq!(part, family.repeat(MAX_UNITS / 11));
    let apart = "a\u{308}".repeat(2_000);
    let part = read("Wo liegt der Schlüssel?", &apart);
    assert_eq!(utf16_len(&part), MAX_UNITS);
    assert!(part.ends_with('\u{308}'));
}

#[test]
fn whatever_the_text_is_the_window_is_a_piece_of_it_and_small_enough() {
    let pieces = [
        "Eva ",
        "mag 🎉 ",
        "Tee. ",
        "Grüße! ",
        "\n",
        "👩‍👩‍👧‍👦",
        "z. B. ",
        "Äpfel ",
        "1.5 ",
        "\r\n",
        "… ",
        "\u{a0}",
        "Wo? ",
        "Straße",
        "日本語。",
    ];
    let mut state = 7_u32;
    let mut next = |below: usize| {
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (state >> 16) as usize % below
    };
    for _ in 0..400 {
        let text: String = (0..next(900)).map(|_| pieces[next(pieces.len())]).collect();
        let part = read("Mag Eva Äpfel oder Tee in der Straße?", &text);
        assert!(utf16_len(&part) <= MAX_UNITS);
        assert!(text.contains(&part), "{part:?}");
    }
}

/// The answer stands far down in a long card about something else. On which place does the real reranker put that
/// card, reading how each one begins, and reading the part the question is about?
#[cfg(feature = "real-models")]
#[test]
#[ignore = "needs the fixed reranker model and the verified ONNX Runtime"]
#[allow(clippy::print_stdout, reason = "the comparison is the output")]
fn the_right_long_card_rises_with_the_real_reranker() {
    use crate::embedding::{local_ort, local_rerank, Cancel};
    use crate::text::legacy::text_utils::generate_summary;
    let path = |name: &str| std::path::PathBuf::from(std::env::var_os(name).unwrap());
    local_ort::initialize_runtime(&path("ORT_DYLIB_PATH")).unwrap();
    let settings = serde_json::json!({});
    let models = path("PLUR1BUS_MODELS_CACHE");
    let reranker = local_rerank::build_local_reranker(&settings, &models, false).unwrap();
    let cards = [
        (
            [
                "Die Kisten für den Umzug sind beschriftet.",
                "Die Spedition kommt mit zwei Wagen.",
                "Im Keller stehen noch alte Regale.",
                "Das Sofa passt nicht durch die Tür.",
            ],
            "Der Code für die Garage ist Birnbaum.",
            "Wie ist der Code für die Garage?",
        ),
        (
            [
                "Die Tomaten stehen am Zaun.",
                "Der Rasen braucht Dünger.",
                "Zwei Beete sind noch leer.",
                "Der Kompost wird im Herbst umgesetzt.",
            ],
            "Das Backup der Fotos läuft jede Nacht um drei.",
            "Wann läuft das Backup der Fotos?",
        ),
        (
            [
                "In Lissabon wohnen wir am Fluss.",
                "Die Straßenbahn fährt bis zum Hügel.",
                "Am zweiten Tag wollen wir ans Meer.",
                "Das Restaurant am Hafen ist montags zu.",
            ],
            "Die Kopie des Reisepasses liegt in der grünen Mappe.",
            "Wo liegt die Kopie von meinem Pass?",
        ),
        (
            [
                "The team closed nine tickets this sprint.",
                "The demo went well.",
                "Two stories moved to the next sprint.",
                "The retro was short.",
            ],
            "The password of the staging database is rotated every ninety days.",
            "How often is the staging password rotated?",
        ),
        (
            [
                "The book club read a novel about the sea.",
                "Most of us liked the ending.",
                "The next book is a biography.",
                "We meet at the library.",
            ],
            "Nadia is allergic to hazelnuts.",
            "What is Nadia allergic to?",
        ),
        (
            [
                "Die Heizung wurde entlüftet.",
                "Der Installateur hat ein Ventil getauscht.",
                "Im Bad ist es wieder warm.",
                "Die Rechnung kommt per Post.",
            ],
            "Der Schornsteinfeger kommt am 14. Februar.",
            "Wann kommt der Schornsteinfeger?",
        ),
        (
            [
                "The band played the new song twice.",
                "The drummer was late.",
                "We need a better amplifier.",
                "The concert is sold out.",
            ],
            "The spare key for the studio is under the blue flowerpot.",
            "Where do we keep the spare key for the studio?",
        ),
        (
            [
                "Die Radtour führt am Kanal entlang.",
                "Die erste Etappe hat sechzig Kilometer.",
                "Unterwegs gibt es zwei Zeltplätze.",
                "Der Wind kommt meist von vorn.",
            ],
            "Für die Steuererklärung fehlt noch die Rechnung vom Optiker.",
            "Was fehlt noch für die Steuererklärung?",
        ),
    ];
    let long = cards.each_ref().map(|(about, answer, _)| {
        let about = |from: usize| (from..from + 45).map(|at| about[at % 4]);
        let sentences = about(0).chain([*answer]).chain(about(1));
        sentences.collect::<Vec<_>>().join(" ")
    });
    let near = [
        "Die Katze schläft.",
        "It rained all day.",
        "Tom kocht gern.",
    ];
    let mut sums = [0.0; 2];
    for (right, (_, answer, question)) in cards.iter().enumerate() {
        let windows = EvidenceWindows::new(question);
        let places = [false, true].map(|cut| {
            let long = long.iter().enumerate().map(|(at, text)| {
                let usual = generate_summary(text, 150);
                assert!(!usual.contains(answer));
                if cut {
                    windows.document(FIRST_PLACE + at, text, usual)
                } else {
                    usual
                }
            });
            let docs = near.map(str::to_owned).into_iter().chain(long);
            let docs = docs.collect::<Vec<_>>();
            assert!(!cut || docs[near.len() + right].contains(answer));
            let hits = reranker.rerank(question, &docs, docs.len(), &Cancel::never());
            let right = (near.len() + right) as u64;
            let place = hits
                .unwrap()
                .iter()
                .position(|hit| hit.index.as_u64() == Some(right));
            place.unwrap() + 1
        });
        println!("reranker: {} -> {}  {question}", places[0], places[1]);
        for (sum, place) in sums.iter_mut().zip(places) {
            *sum += 1.0 / place as f64 / cards.len() as f64;
        }
    }
    println!(
        "reranker: mean reciprocal rank {:.3} -> {:.3}",
        sums[0], sums[1]
    );
}
