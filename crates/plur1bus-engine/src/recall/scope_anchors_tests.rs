use super::*;

/// The anchors of a question, short: `old+server`, `eva`, `*waschmaschine` (in any case), `?eva` (a card has to show it).
fn named(question: &str) -> Vec<String> {
    let short = |anchor: Anchor| match anchor {
        Anchor::Term {
            parts,
            whole,
            exact,
        } => exact.or(whole).unwrap_or_else(|| parts.join("_")),
        Anchor::Kind { quality, noun } => format!("{quality}+{noun}"),
        Anchor::Word { word, case } => match case {
            Case::Any => format!("*{word}"),
            Case::Name => word,
            Case::Shown => format!("?{word}"),
        },
    };
    anchors(question).into_iter().map(short).collect()
}

#[test]
fn a_question_names_things_people_and_places() {
    for (question, expected) in [
        ("Wo steht der alte Server?", &["old+server"][..]),
        ("Where is the old server?", &["old+server"]),
        ("wo steht der alte server?", &["old+server", "?steht"]),
        (
            "Was ist mit dem alten und dem neuen Server?",
            &["old+server", "new+server"],
        ),
        (
            "Is the new or the old laptop faster?",
            &["new+laptop", "old+laptop", "?faster"],
        ),
        ("Wem gehört der alte kaputte Drucker?", &["old+drucker"]),
        ("Was kostet Server 2?", &["2+server", "server"]),
        ("Was steht im 2. Stock?", &["2+stock"]),
        (
            "Läuft bei uns Version 13.1?",
            &["13.1+version", "laeuft", "version"],
        ),
        ("Wann hat Eva Geburtstag?", &["eva", "*geburtstag"]),
        ("wann hat eva geburtstag?", &["?eva", "?geburtstag"]),
        ("Where does Eva live?", &["eva"]),
        ("Wie weit ist das Projekt Atlas?", &["atlas"]),
        ("Welche IP hat das NAS?", &["NAS"]),
        ("Wo ist GFH001?", &["gfh001"]),
        ("Welche ESXi-Hosts gibt es?", &["esxi_hosts"]),
        ("Wie viele VMs hat esx3?", &["vms", "esx3"]),
        ("Was ist mit Plan B?", &["b+plan", "plan"]),
        (
            "Hat das iPhone 15 USB-C?",
            &["iphone", "usb_c", "15+iphone"],
        ),
        (
            "Eva hat Geburtstag, was schenken wir ihr?",
            &["eva", "*geburtstag"],
        ),
        (
            "What port does the billing-api use?",
            &["billing_api", "?port", "?use"],
        ),
        ("Wer hat 10.0.0.5?", &["10.0.0.5"]),
        ("Was sagt „Haus am See“ dazu?", &["haus_am_see"]),
        ("Wo ist die Waschmaschine?", &["*waschmaschine"]),
        (
            "Where is the broken dishwasher?",
            &["?broken", "*dishwasher"],
        ),
    ] {
        assert_eq!(named(question), expected, "{question}");
    }
}

#[test]
fn a_question_without_a_name_has_no_anchor() {
    for question in [
        "",
        "Wo ist der Server?",
        "Wie spät ist es?",
        "Was habe ich letzte Woche zum ersten Mal gemacht?",
        "What did we decide about the server?",
        "Seid ihr am Montag um 14:30 oder am 30.12.2026 da?",
        "Was kostet das in Euro und/oder Dollar, z.B. 5GB?",
        "synthetic project archive",
        "WAS IST DAS?",
        "🎉",
    ] {
        // What a card would have to show first is none yet, and "Seid" is a word no card begins with.
        let sure = |anchor: &String| !anchor.starts_with('?') && anchor != "seid";
        let found: Vec<_> = named(question).into_iter().filter(sure).collect();
        let money = question.contains("Dollar").then(|| "dollar".to_owned());
        assert_eq!(found, Vec::from_iter(money), "{question}");
    }
}

fn table(cards: &[(&str, f64)]) -> NamespaceResult {
    NamespaceResult {
        memories: cards
            .iter()
            .map(|(text, score)| json!({"entry":{"text":text,"summary":text},"score":score}))
            .collect(),
        ..NamespaceResult::default()
    }
}

fn gains(question: &str, cards: &[&str]) -> Vec<f64> {
    let cards = cards.iter().map(|card| (*card, 0.5)).collect::<Vec<_>>();
    let mut tables = [table(&cards)];
    if let Some(anchors) = ScopeAnchors::configured(&Value::Null, question, ScoreScale::Legacy) {
        anchors.favour(&mut tables);
    }
    let gain = |hit: &Value| ((hit["score"].as_f64().unwrap() - 0.5) * 1000.0).round() / 1000.0;
    tables[0].memories.iter().map(gain).collect()
}

#[test]
fn only_the_card_about_the_same_thing_gains() {
    for (question, cards, expected) in [
        (
            "Wo steht der alte Server?",
            &[
                "Der neue Server steht im Rack.",
                "Der alte Server steht im Keller.",
            ][..],
            &[0.0, 0.06][..],
        ),
        (
            "Where is the old server?",
            &[
                "Der neue Server steht im Rack.",
                "Unser bisheriger Server steht im Keller.",
            ],
            &[0.0, 0.06],
        ),
        (
            "Wo steht der alte Server?",
            &[
                "The new server is in the rack.",
                "The old server is in the basement.",
            ],
            &[0.0, 0.06],
        ),
        (
            "Was kann Server 2?",
            &[
                "Server 1 ist die Datenbank.",
                "Server 2 ist das Backup.",
                "Der zweite Server steht im Keller.",
            ],
            &[0.03, 0.06, 0.06],
        ),
        (
            "Welche IP hat das NAS?",
            &[
                "Der Drucker hat die IP 10.0.0.7.",
                "Das NAS hat die IP 10.0.0.5.",
                "Das ist nas.",
            ],
            &[0.0, 0.06, 0.0],
        ),
        (
            "Was trinkt Eva gern?",
            &[
                "Tom trinkt gern Kaffee.",
                "Eva trinkt gern Tee.",
                "Evas Tee ist alle.",
                "Evan mag Saft.",
            ],
            &[0.0, 0.06, 0.06, 0.0],
        ),
        (
            "was trinkt eva gern?",
            &[
                "Tom trinkt gern Kaffee.",
                "Eva trinkt gern Tee.",
                "eva trinkt gern tee.",
            ],
            &[0.0, 0.06, 0.0],
        ),
        (
            "Wann hat Eva Geburtstag?",
            &[
                "Eva mag Sushi.",
                "Eva hat am 3. Mai Geburtstag.",
                "Es regnet.",
            ],
            &[0.03, 0.06, 0.0],
        ),
        (
            "What port does billing-api use?",
            &[
                "The ingest-worker uses port 9090.",
                "billing api: port 8080",
                "billingApi listens on 8080.",
            ],
            &[0.0, 0.06, 0.06],
        ),
        (
            "Wer hat 10.0.0.5?",
            &[
                "10.0.0.50 ist der Drucker.",
                "100.0.5 gibt es nicht.",
                "Das NAS hat 10.0.0.5.",
            ],
            &[0.0, 0.0, 0.06],
        ),
        (
            "Was macht Müller?",
            &[
                "Mu\u{308}ller baut um.",
                "Mueller baut um.",
                "Meier baut um.",
            ],
            &[0.06, 0.06, 0.0],
        ),
    ] {
        assert_eq!(gains(question, cards), expected, "{question}");
    }
}

#[test]
fn nothing_changes_where_no_card_or_every_card_has_the_anchor() {
    assert_eq!(
        gains("Wo wohnt Eva?", &["Es regnet.", "Tom wohnt in Bonn."]),
        [0.0, 0.0]
    );
    assert_eq!(
        gains("Wo wohnt Eva?", &["Eva wohnt in Bonn.", "Eva mag Tee."]),
        [0.0, 0.0]
    );
    assert_eq!(
        gains("Wo wohnt sie?", &["Eva wohnt in Bonn.", "Tom mag Tee."]),
        [0.0, 0.0]
    );
}

#[test]
fn the_bonus_follows_the_setting_and_the_scale_of_each_score() {
    let gain = |recall: Value, scale| {
        let mut tables = [table(&[("Tom", 0.5), ("Eva", 0.5)])];
        tables[0].memories[1]["rerankScore"] = json!(0.7);
        if let Some(anchors) = ScopeAnchors::configured(&recall, "Wo wohnt Eva?", scale) {
            anchors.favour(&mut tables);
        }
        assert_eq!(tables[0].memories[0]["score"], 0.5);
        let hit = &tables[0].memories[1];
        ["score", "rerankScore"].map(|field| hit[field].as_f64().unwrap())
    };
    let near = |found: [f64; 2], wanted: [f64; 2]| {
        assert!(
            found.iter().zip(wanted).all(|(a, b)| (a - b).abs() < 1e-9),
            "{found:?} {wanted:?}"
        );
    };
    near(gain(json!({}), ScoreScale::Legacy), [0.56, 0.76]);
    near(
        gain(
            json!({"scopeDisambiguation":{"boost":0.1}}),
            ScoreScale::Legacy,
        ),
        [0.6, 0.8],
    );
    near(
        gain(
            json!({"scopeDisambiguation":{"boost":7}}),
            ScoreScale::Legacy,
        ),
        [0.56, 0.76],
    );
    near(
        gain(
            json!({"scopeDisambiguation":{"boost":0}}),
            ScoreScale::Legacy,
        ),
        [0.5, 0.7],
    );
    near(
        gain(
            json!({"scopeDisambiguation":{"enabled":false}}),
            ScoreScale::Legacy,
        ),
        [0.5, 0.7],
    );
    let cosine = ScoreScale::Cosine { min_score: 0.5 };
    near(gain(json!({}), cosine), [0.5 + 0.06 * 2.0, 0.76]);
}

#[test]
fn the_best_hit_of_all_tables_is_the_measure() {
    let mut tables = [
        table(&[("Eva mag Tee.", 0.5)]),
        table(&[("Eva hat Geburtstag.", 0.5), ("Es regnet.", 0.5)]),
    ];
    let anchors =
        ScopeAnchors::configured(&Value::Null, "Wann hat Eva Geburtstag?", ScoreScale::Legacy)
            .unwrap();
    anchors.favour(&mut tables);
    let scores = |table: &NamespaceResult| {
        table
            .memories
            .iter()
            .map(|hit| hit["score"].as_f64().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        (scores(&tables[0]), scores(&tables[1])),
        (vec![0.53], vec![0.56, 0.5])
    );
}
