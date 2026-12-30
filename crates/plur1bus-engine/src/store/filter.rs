//! Typed predicates for the persisted memory columns.
use crate::contract::{MemoryScope, StoreError};
use crate::text::js;
use std::sync::Arc;
/// The pinned capture duplicate predicate differs from ordinary active-row listing.
/// This fixed SQL is never constructed from caller text.
pub const CAPTURE_DUPLICATE_FILTER: &str =
    "(status = 'active' OR status IS NULL) AND epistemicStatus != 'invalidated'";
/// The most IDs one filter takes, as in the lists Node's SQL helper renders.
pub(crate) const MAX_IDS: usize = 100;
/// Optional predicates, combined with AND; an empty filter includes every row.
#[derive(Clone, Debug, Default)]
pub struct RowFilter {
    /// Owning agent.
    pub agent_id: Option<String>,
    /// Access scope.
    pub scope: Option<MemoryScope>,
    /// Persisted lifecycle status.
    pub status: Option<String>,
    /// Workspace principal.
    pub workspace_id: Option<String>,
    /// User principal.
    pub owner_user_id: Option<String>,
    /// Memory/reminder discriminator.
    pub memory_kind: Option<String>,
    /// Validity timestamp in milliseconds.
    pub valid_at: Option<i64>,
    /// Restrict to these memory IDs, at most [`MAX_IDS`]. Whoever has more asks in parts.
    pub ids: Option<Vec<String>>,
    /// Inclusive creation lower bound.
    pub since: Option<i64>,
    /// Inclusive creation upper bound.
    pub until: Option<i64>,
    /// Exact arbitrary category.
    pub category: Option<String>,
    /// Canonical source/origin.
    pub origin: Option<String>,
    /// Source alias kept independent from an explicit origin constraint, as in Node.
    pub source: Option<String>,
    /// Dominant emotion.
    pub emotion: Option<String>,
    /// Minimum persisted memory strength.
    pub min_importance: Option<f64>,
    /// Any of these persons.
    pub persons: Option<Vec<String>>,
    /// Only what one chat wrote.
    pub written_in: Option<Arc<WrittenIn>>,
    /// Only the private cards of an agent that name no person.
    pub ownerless: Option<Ownerless>,
}

/// The private cards of an agent that say of no person that they are theirs. The Node engine names the
/// agent in `storedBy` alone, the plugin in one of the two columns or in both, and either may leave the
/// workspace out. A card that names another agent or another workspace anywhere is none of them.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Ownerless {
    /// The agent whose table it is.
    pub agent_id: String,
    /// The workspace the agent works in.
    pub workspace_key: String,
}

impl Ownerless {
    fn to_sql(&self) -> String {
        let [agent, workspace] = [&self.agent_id, &self.workspace_key].map(|text| sql_string(text));
        format!(
            "(scope IS NULL OR scope IN ('', 'agent-private')) \
             AND (ownerUserId IS NULL OR ownerUserId = '') \
             AND (agentId = {agent} OR storedBy = {agent}) \
             AND (agentId IS NULL OR agentId IN ('', {agent})) \
             AND (storedBy IS NULL OR storedBy IN ('', {agent})) \
             AND (workspaceId IS NULL OR workspaceId IN ('', {workspace})) \
             AND (workspaceKey IS NULL OR workspaceKey IN ('', {workspace}))"
        )
    }
}

/// The rows of one chat, by what their origin columns hold. A chat is written in many ways, and no
/// predicate knows the rules for them, so whoever knows them names every text that occurs.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WrittenIn {
    /// The texts of `sessionKey`, exactly as they are stored.
    pub session_keys: Vec<String>,
    /// The texts of `origin` beside them.
    pub origins: Vec<String>,
    /// `origin` may be NULL beside them.
    pub without_origin: bool,
    /// Rows in which `sessionKey` is NULL as well, whatever their `origin`.
    pub unstamped: bool,
}

impl WrittenIn {
    fn to_sql(&self) -> String {
        let one_of = |column: &str, texts: &[String]| {
            if texts.is_empty() {
                return "false".to_owned();
            }
            let texts = texts.iter().map(|text| sql_string(text));
            format!("{column} IN ({})", texts.collect::<Vec<_>>().join(", "))
        };
        let mut origin = one_of("origin", &self.origins);
        if self.without_origin {
            origin.push_str(" OR origin IS NULL");
        }
        let mut sql = format!(
            "({} AND ({origin}))",
            one_of("sessionKey", &self.session_keys)
        );
        if self.unstamped {
            sql = format!("({sql} OR sessionKey IS NULL)");
        }
        sql
    }
}

/// Quote a Lance SQL string literal. In this dialect only the quote is an escape.
pub fn sql_string(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}
pub(super) fn uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}
impl RowFilter {
    /// Render only fixed column names and safely quoted values.
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidInput`] for more than [`MAX_IDS`] IDs: leaving some out would read as "these
    /// rows are not there".
    pub fn to_sql(&self) -> Result<String, StoreError> {
        let mut clauses = Vec::new();
        for (column, value) in [
            ("agentId", &self.agent_id),
            ("status", &self.status),
            ("workspaceId", &self.workspace_id),
            ("ownerUserId", &self.owner_user_id),
            ("memoryKind", &self.memory_kind),
            ("category", &self.category),
            ("origin", &self.origin),
            ("origin", &self.source),
            ("emotionalDominant", &self.emotion),
        ] {
            if let Some(value) = value {
                clauses.push(match (column, value.as_str()) {
                    // Node's scans count NULL and empty values as these defaults, which is also
                    // what a NULL column decodes to.
                    ("status", "active") => {
                        "(status IS NULL OR status = 'active' OR status = '')".into()
                    }
                    ("memoryKind", "memory") => {
                        "(memoryKind = 'memory' OR memoryKind IS NULL OR memoryKind = '')".into()
                    }
                    _ => format!("{column} = {}", sql_string(value)),
                });
            }
        }
        if let Some(scope) = &self.scope {
            if let Ok(serde_json::Value::String(value)) = serde_json::to_value(scope) {
                clauses.push(format!("scope = {}", sql_string(&value)));
            }
        }
        if let Some(t) = self.valid_at {
            clauses.push(format!(
                "validFrom <= {t} AND (validUntil = 0 OR validUntil > {t})"
            ));
        }
        if let Some(t) = self.since {
            clauses.push(format!("createdAt >= {t}"));
        }
        if let Some(t) = self.until {
            clauses.push(format!("createdAt <= {t}"));
        }
        if let Some(value) = self.min_importance {
            clauses.push(format!("memoryStrength >= {value}"));
        }
        if let Some(ids) = &self.ids {
            if ids.len() > MAX_IDS {
                return Err(StoreError::InvalidInput);
            }
            let values = ids
                .iter()
                .filter(|id| uuid(id))
                .map(|id| sql_string(id))
                .collect::<Vec<_>>();
            clauses.push(if values.is_empty() {
                "false".into()
            } else {
                format!("id IN ({})", values.join(","))
            });
        }
        if let Some(persons) = &self.persons {
            let persons: Vec<_> = persons.iter().map(|person| sql_string(person)).collect();
            clauses.push(if persons.is_empty() {
                "false".into()
            } else {
                format!("ownerUserId IN ({})", persons.join(", "))
            });
        }
        if let Some(chat) = &self.written_in {
            clauses.push(chat.to_sql());
        }
        if let Some(ownerless) = &self.ownerless {
            clauses.push(ownerless.to_sql());
        }
        Ok(if clauses.is_empty() {
            "true".into()
        } else {
            clauses.join(" AND ")
        })
    }
    /// Parse the Node list-filter suffix grammar, retaining an unknown prefix in the topic.
    pub fn parse(input: &str) -> ParsedFilter {
        let tokens = input
            .split(js::is_js_whitespace)
            .filter(|token| !token.is_empty())
            .collect::<Vec<_>>();
        let mut result = ParsedFilter {
            topic: String::new(),
            filter: Self::default(),
            errors: Vec::new(),
        };
        let mut end = tokens.len();
        let number_prefix =
            regex::Regex::new(r"^[+-]?(?:[0-9]+\.?[0-9]*|\.[0-9]+)(?:[eE][+-]?[0-9]+)?").ok();
        for (index, token) in tokens.iter().enumerate().rev() {
            let Some((key, value)) = token.split_once(':').filter(|(key, _)| !key.is_empty())
            else {
                break;
            };
            let key = js::js_to_lower_case(key);
            let value = js::js_to_lower_case(js::js_trim(value));
            match key.as_str() {
                "über" | "about" | "cat" | "category" => result.filter.category = Some(value),
                "aus" | "source" | "src" | "origin" => {
                    let normalized = Some(
                        match value.as_str() {
                            "chat" | "konversation" | "conversation" | "direct" => "dm",
                            "gruppe" | "channel" => "group",
                            "sprachnotiz" | "audio" | "sprache" => "voice",
                            "notiz" | "notes" | "notizen" => "note",
                            "scheduled" | "automatisch" => "cron",
                            "intern" => "internal",
                            "git" => "github",
                            _ => &value,
                        }
                        .to_owned(),
                    );
                    if key == "origin" {
                        result.filter.origin = normalized;
                    } else {
                        result.filter.source = normalized;
                    }
                }
                "gefühl" | "emotion" | "mood" => result.filter.emotion = Some(value),
                "wichtig" | "min" | "important" | "minimportance" => {
                    let parsed = number_prefix.as_ref().and_then(|re| {
                        re.find(&value)
                            .and_then(|matched| matched.as_str().parse::<f64>().ok())
                    });
                    match parsed {
                        Some(number) if (0.0..=1.0).contains(&number) => {
                            result.filter.min_importance = Some(number)
                        }
                        _ => result
                            .errors
                            .push("Wichtigkeit muss zwischen 0.0 und 1.0 liegen".into()),
                    }
                }
                "seit" | "after" | "von" | "bis" | "before" | "to" => {
                    if let Some(timestamp) = date(&value) {
                        if matches!(key.as_str(), "bis" | "before" | "to") {
                            result.filter.until = Some(timestamp + 86_399_999)
                        } else {
                            result.filter.since = Some(timestamp)
                        }
                    } else {
                        result
                            .errors
                            .push("Ungültiges Datum. Verwende YYYY-MM-DD".into())
                    }
                }
                "from" => {
                    result
                        .errors
                        .push("from: ist nicht eindeutig; aus: oder seit: verwenden".into());
                    break;
                }
                _ => break,
            }
            end = index;
        }
        result.topic = tokens[..end].join(" ");
        result
    }
}
/// Parsed topic, optional predicates and validation failures.
#[derive(Debug)]
pub struct ParsedFilter {
    /// The non-filter portion of the query.
    pub topic: String,
    /// Valid parsed predicates.
    pub filter: RowFilter,
    /// Validation failures without executing a query.
    pub errors: Vec<String>,
}
fn date(value: &str) -> Option<i64> {
    if value.len() != 10
        || value.as_bytes().iter().enumerate().any(|(index, byte)| {
            if index == 4 || index == 7 {
                *byte != b'-'
            } else {
                !byte.is_ascii_digit()
            }
        })
    {
        return None;
    }
    let year = value.get(..4)?.parse().ok()?;
    let month = value.get(5..7)?.parse().ok()?;
    let day = value.get(8..)?.parse::<u32>().ok()?;
    if !(1..=31).contains(&day) {
        return None;
    }
    let first = chrono::NaiveDate::from_ymd_opt(year, month, 1)?;
    Some(
        (first + chrono::Duration::days(i64::from(day) - 1))
            .and_hms_opt(0, 0, 0)?
            .and_utc()
            .timestamp_millis(),
    )
}
