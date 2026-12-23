//! The rule tables of plugin 7.29.3 `lib/sensitivity.js` (`CONFIDENTIAL_PATTERNS`, `PERSONAL_PATTERNS`), in the
//! plugin's order and with its flags. `tests.rs` compares every entry with the table recorded from the installed
//! plugin (`tests/fixtures/recall/sensitivity-rules.json`), so a drifting copy fails a test.

/// A pattern source and its flags: `iu` for case-insensitive Unicode, `u` for case-sensitive Unicode.
pub(super) type Pattern = (&'static str, &'static str);

/// Confidential categories in the plugin's order. Any match makes a text confidential.
pub(super) const CONFIDENTIAL: [(&str, &[Pattern]); 7] = [
    (
        "health",
        &[
            (
                r#"\b(?:krankheit\w*|krankenhaus\w*|krankschreibung\w*|krankgeschrieben|diagnose\w*|diagnostiziert|therapie\w*|therapeut\w*|psychiat\w*|psycholog\w*|depression\w*|depressiv\w*|angststörung\w*|panikattacke\w*|burn-?out|medikament\w*|antidepressiv\w*|arzttermin\w*|ärztin|hausarzt|hausärzt\w*|facharzt|op-termin|krebs|tumor\w*|chemo\w*|schwanger\w*|fehlgeburt|abtreibung|suchtkrank\w*|abhängigkeit|alkoholiker\w*|entzugsklinik|blutdruck|diabetes|diabetiker\w*|schmerzmittel|befund\w*|reha-?klinik|psychose|suizid\w*|selbstmord\w*)\b"#,
                "iu",
            ),
            (
                r#"\b(?:illness|diagnos(?:is|ed)|therapist|therapy|psychiatr\w*|depression|depressed|anxiety disorder|panic attack|medication|prescription|hospitali[sz]ed|surgery|cancer|tumou?r|chemotherapy|pregnan\w*|miscarriage|abortion|addiction|rehab|suicid\w*|self-harm)\b"#,
                "iu",
            ),
        ],
    ),
    (
        "finance",
        &[
            (
                r#"\b(?:gehalt|einkommen|kontostand|schulden|kredit|kredite|darlehen|hypothek|insolvenz|pleite|steuererklärung|steuernachzahlung|steuerschulden|steuerbescheid|finanzamt|mahnung\w*|inkasso|pfändung\w*|bafög|bürgergeld|hartz|unterhalt|unterhaltszahlung\w*|erbschaft|kontonummer)\b"#,
                "iu",
            ),
            (
                r#"\b(?:salary|bank balance|debts?|loan|mortgage|bankrupt\w*|tax return|tax debt|collection agency|alimony|inheritance|account number)\b"#,
                "iu",
            ),
            (r#"\b[A-Z]{2}\d{2}(?:\s?[A-Z0-9]{4}){3,7}\b"#, "u"),
            (r#"\b\d{4}[ -]\d{4}[ -]\d{4}[ -]\d{4}\b"#, "u"),
        ],
    ),
    (
        "relationship",
        &[
            (
                r#"\b(?:affäre|fremdgegangen|fremdgehen|betrogen|trennung|scheidung|geschieden|liebeskummer|sex|sexuell\w*|intim\w*|beziehungskrise|eifersucht|eifersüchtig|ehekrise|seitensprung|schluss gemacht)\b"#,
                "iu",
            ),
            (
                r#"\b(?:affair|cheated|cheating|breakup|break-up|divorce[ds]?|sexual\w*|sex life|intimate|jealous\w*|marriage crisis)\b"#,
                "iu",
            ),
        ],
    ),
    (
        "family",
        &[
            (
                r#"\bstreit mit (?:meine[mnr]?|der|dem|den) (?:mutter|vater|eltern|bruder|schwester|sohn|tochter|familie|mann|frau|ex)\b"#,
                "iu",
            ),
            (
                r#"\b(?:familienstreit|kontaktabbruch|sorgerecht|jugendamt|enterbt|häusliche gewalt|misshandl\w*|missbrauch\w*)\b"#,
                "iu",
            ),
            (
                r#"\b(?:custody battle|child protective|domestic violence|abused|estranged from)\b"#,
                "iu",
            ),
        ],
    ),
    (
        "credentials",
        &[
            (
                r#"\b(?:passwort|kennwort|password|passcode|pin|geheimzahl|zugangsdaten|login|api[- ]?key|token|secret)\s*(?:ist|lautet|is|:|=)\s*\S{4,}"#,
                "iu",
            ),
            (r#"\b(?:sk|pk|ghp|gho|xox[bp])[-_][A-Za-z0-9]{16,}\b"#, "u"),
            (r#"-----BEGIN [A-Z ]*PRIVATE KEY-----"#, "u"),
            (
                r#"\b(?:seed phrase|recovery code|wiederherstellungscode)\b"#,
                "iu",
            ),
        ],
    ),
    (
        "address",
        &[
            (
                r#"\b[\p{Lu}][\p{L}.-]+(?:straße|strasse|str\.|weg|gasse|allee|platz|ring|damm)\s+\d+[a-z]?\b"#,
                "u",
            ),
            (
                r#"\b(?:wohnadresse|meine adresse|ich wohne in der|home address)\b"#,
                "iu",
            ),
            (
                r#"\b(?:geburtsdatum|ausweisnummer|personalausweisnummer|reisepassnummer|sozialversicherungsnummer|steuer-?id|social security number|passport number)\b"#,
                "iu",
            ),
        ],
    ),
    (
        "legal",
        &[
            (
                r#"\b(?:anwalt|anwältin|rechtsanwalt|rechtsanwältin|klage|klagen|verklagt|verklagen|vor gericht|gerichtstermin|amtsgericht|landgericht|arbeitsgericht|familiengericht|strafanzeige|anzeige erstattet|vorstrafe\w*|bewährung|staatsanwalt\w*|abmahnung\w*|kündigungsschutz\w*|aufhebungsvertrag)\b"#,
                "iu",
            ),
            (
                r#"\b(?:lawyer|attorney|lawsuit|sued|court hearing|criminal record|probation|prosecutor|police report)\b"#,
                "iu",
            ),
        ],
    ),
];

/// Personal patterns. Two distinct matches make a text personal.
pub(super) const PERSONAL: [Pattern; 4] = [
    (
        r#"\b(?:ich|mein(?:e[mnrs]?)?|mir|mich|wir|unser(?:e[mnrs]?)?)\b"#,
        "iu",
    ),
    (r#"\b(?:i|my|me|we|our)\b"#, "iu"),
    (
        r#"\b(?:mama|papa|mutter|vater|bruder|schwester|kinder?|sohn|tochter|freundin|freund|frau|mann|oma|opa|familie|mother|father|brother|sister|kids?|son|daughter|girlfriend|boyfriend|wife|husband|family)\b"#,
        "iu",
    ),
    (
        r#"\b(?:gefühl\w*|müde|traurig|glücklich|gestresst|urlaub|abendessen|frühstück|geburtstag|hobby|zuhause|wohnung|feeling|tired|sad|happy|stressed|vacation|dinner|breakfast|birthday|at home)\b"#,
        "iu",
    ),
];
