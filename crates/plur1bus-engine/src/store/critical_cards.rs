//! The critical cards of one table: which still need a type, which nobody has decided about, and how both
//! are written. What such a card is, [`critical_review`] says.
use super::Store;
use crate::{
    capture::critical_review,
    contract::{MemoryRow, StoreError},
    store::{
        filter::{sql_string, uuid},
        grown_columns::sql_number,
        RowFilter, RowPatch,
    },
};

/// The most cards one look at a table brings. Beyond that it is not certain that the newest are among them.
const MAX_CARDS: usize = 5_000;

/// What becomes of a card that waits for an answer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Answer {
    /// Its person said yes: it keeps its type and is recalled.
    Accepted,
    /// Its person said no, or nobody said anything in time: it is a plain note.
    Note,
}

impl Store {
    /// The cards in `scope` that still need a type, the newest first.
    pub(crate) fn classifiable_cards(
        &self,
        scope: &RowFilter,
        now: i64,
    ) -> Result<Vec<MemoryRow>, StoreError> {
        self.cards(scope, &critical_review::classifiable_sql(now), |row| {
            critical_review::is_classifiable(row, now)
        })
    }

    /// The critical cards in `scope` that nobody has decided about, the newest first. The time of some may
    /// have passed.
    pub(crate) fn undecided_cards(
        &self,
        scope: &RowFilter,
        now: i64,
    ) -> Result<Vec<MemoryRow>, StoreError> {
        self.cards(scope, &critical_review::undecided_sql(now), |row| {
            critical_review::is_undecided(row, now)
        })
    }

    fn cards(
        &self,
        scope: &RowFilter,
        sql: &str,
        is_one: impl Fn(&MemoryRow) -> bool,
    ) -> Result<Vec<MemoryRow>, StoreError> {
        let mut rows = self.scan_where(format!("{} AND {sql}", scope.to_sql()?), MAX_CARDS)?;
        rows.retain(is_one);
        let made = |row: &MemoryRow| row.created_at.as_f64().unwrap_or_default();
        rows.sort_by(|a, b| made(b).total_cmp(&made(a)).then_with(|| a.id.cmp(&b.id)));
        Ok(rows)
    }

    /// Give `rows`, a message and its parts, one type in one step. A row that has changed since it was read
    /// or has a type by now is left alone.
    pub(crate) fn classify_cards(
        &self,
        scope: &RowFilter,
        now: i64,
        rows: &[&MemoryRow],
        kind: &str,
    ) -> Result<usize, StoreError> {
        self.writable()?;
        let critical = critical_review::is_critical(kind);
        if !critical && !matches!(kind, "fakt" | "note") {
            return Err(StoreError::InvalidInput);
        }
        let predicate = format!(
            "{} AND {} AND {}",
            scope.to_sql()?,
            critical_review::classifiable_sql(now),
            as_read(rows)?
        );
        let patch = RowPatch {
            type_: Some(kind.into()),
            // Whatever a writer put there, no person has seen this type yet.
            confirmed: critical.then_some(false),
            ..RowPatch::default()
        };
        self.patch_where(predicate, &patch, None)
    }

    /// Write what becomes of `rows`, a message and its parts, in one step. A row that has changed since it was
    /// read, or that somebody has decided about, is left alone.
    pub(crate) fn settle_cards(
        &self,
        scope: &RowFilter,
        now: i64,
        rows: &[&MemoryRow],
        answer: Answer,
    ) -> Result<usize, StoreError> {
        self.writable()?;
        let predicate = format!(
            "{} AND {} AND {}",
            scope.to_sql()?,
            critical_review::undecided_sql(now),
            as_read(rows)?
        );
        let patch = RowPatch {
            type_: (answer == Answer::Note).then(|| "note".into()),
            confirmed: Some(true),
            ..RowPatch::default()
        };
        self.patch_where(predicate, &patch, None)
    }
}

/// SQL for these cards as they were read. A column without a value counts as what it reads as.
fn as_read(rows: &[&MemoryRow]) -> Result<String, StoreError> {
    if rows.is_empty() || !rows.iter().all(|row| uuid(&row.id)) {
        return Err(StoreError::InvalidInput);
    }
    let one = |row: &&MemoryRow| {
        let kind = match row.type_.as_str() {
            "" | "memory" => "(type IS NULL OR type IN ('', 'memory'))".to_owned(),
            kind => format!("type = {}", sql_string(kind)),
        };
        let texts = [
            ("agentId", &row.agent_id),
            ("storedBy", &row.stored_by),
            ("workspaceKey", &row.workspace_key),
            ("text", &row.text),
            ("summary", &row.summary),
            ("sourceMessageRole", &row.source_message_role),
        ]
        .map(|(column, value)| format!("COALESCE({column}, '') = {}", sql_string(value)))
        .join(" AND ");
        format!(
            "(id = {} AND {kind} AND {texts} AND COALESCE(versionNumber, 1) = {} AND COALESCE(updatedAt, 0) = {})",
            sql_string(&row.id),
            sql_number(&row.version_number),
            sql_number(&row.updated_at)
        )
    };
    Ok(format!(
        "({})",
        rows.iter().map(one).collect::<Vec<_>>().join(" OR ")
    ))
}

#[cfg(test)]
#[path = "critical_cards_tests.rs"]
mod tests;
