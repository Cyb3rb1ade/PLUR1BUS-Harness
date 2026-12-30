//! An ownership-checked daily decay advances both Lance dynamics columns in one commit.
use super::{super::grown_columns::sql_number, RowPatch, Store};
use crate::{
    context::RequestContext,
    contract::{MemoryRow, StoreError},
};

impl Store {
    pub(crate) fn daily_decay_candidates(
        &self,
        request: &RequestContext,
        now: i64,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<MemoryRow>, StoreError> {
        use super::super::filter::sql_string;
        let agent = sql_string(request.agent_id.as_str());
        let owner = sql_string(&request.owner_user_id);
        let workspace = sql_string(&request.workspace_key);
        self.scan_page(self.single(format!(
            "(scope IN ('agent-private', 'workspace', 'user', '') OR scope IS NULL) \
             AND agentId = {agent} AND storedBy = {agent} AND ownerUserId = {owner} \
             AND workspaceKey = {workspace} AND workspaceId = {workspace} \
             AND (status IS NULL OR status IN ('', 'active')) \
             AND (memoryClass IS NULL OR memoryClass <> 'core') AND COALESCE(neverForget, 0) = 0 \
             AND id LIKE '________-____-____-____-____________' AND COALESCE(lastDynamicsAt, 0) < {now} \
             AND COALESCE(lastStrengthenedAt, 0) <= {now} AND COALESCE(createdAt, 0) <= {now}"
        ))?, offset, limit)
    }

    pub(crate) fn write_daily_decay(
        &self,
        expected: &MemoryRow,
        strength: f64,
        now: i64,
    ) -> Result<usize, StoreError> {
        use super::super::filter::{sql_string, uuid};
        self.writable()?;
        if !uuid(&expected.id) || !strength.is_finite() || !(0.01..=1.).contains(&strength) {
            return Err(StoreError::InvalidInput);
        }
        self.refuse_doubled(&expected.id)?;
        let keys = [
            ("id", &expected.id),
            ("agentId", &expected.agent_id),
            ("storedBy", &expected.stored_by),
            ("ownerUserId", &expected.owner_user_id),
            ("workspaceKey", &expected.workspace_key),
            ("workspaceId", &expected.workspace_id),
        ];
        let bindings = keys
            .iter()
            .map(|(column, value)| format!("{column} = {}", sql_string(value)))
            .collect::<Vec<_>>()
            .join(" AND ");
        let scope = if expected.scope.is_empty() {
            "(scope IS NULL OR scope = '')".to_owned()
        } else {
            format!("scope = {}", sql_string(&expected.scope))
        };
        let filter = format!(
            "{bindings} AND {scope} AND (status IS NULL OR status = '' OR status = 'active') \
             AND (memoryClass IS NULL OR memoryClass <> 'core') AND COALESCE(neverForget, 0) = 0 \
             AND COALESCE(lastDynamicsAt, 0) = {} AND COALESCE(lastStrengthenedAt, 0) = {} \
             AND COALESCE(createdAt, 0) = {} AND COALESCE(memoryStrength, 1) = {} \
             AND COALESCE(halfLifeDays, 30) = {} AND versionNumber = {} AND updatedAt = {}",
            sql_number(&expected.last_dynamics_at),
            sql_number(&expected.last_strengthened_at),
            sql_number(&expected.created_at),
            expected.memory_strength,
            sql_number(&expected.half_life_days),
            sql_number(&expected.version_number),
            sql_number(&expected.updated_at),
        );
        // Lance evaluates SQL expressions against intermediate columns in map order.
        // Both replacements are constants derived from a row compared at the write.
        self.patch_where(
            filter,
            &RowPatch {
                memory_strength: Some(strength),
                last_dynamics_at: Some(now as f64),
                ..RowPatch::default()
            },
            Some(expected),
        )
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "fixture assertions")]
#[test]
fn d139_daily_consolidation_decay_keeps_plugin_columns() {
    use super::plugin_store::{copy_and_hash, make_fixture, physical_row, Form, ID};
    use super::OpenMode;
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    for form in [
        Form::Fresh,
        Form::Migrated,
        Form::Current,
        Form::UpgradedBase,
        Form::UpgradedPrevious,
    ] {
        let original = base.join(format!("{form:?}"));
        let copy = base.join(format!("copy-{form:?}"));
        rt.block_on(make_fixture(&original, form, false));
        let hash = copy_and_hash(&original, Some(&copy));
        let physical = rt.block_on(physical_row(&copy, ID));
        let store = Store::open(&copy, OpenMode::ReadWrite, None).unwrap();
        let row = store.get(ID).unwrap().unwrap();
        assert_eq!(
            store
                .write_daily_decay(&row, 0.5, 1_800_000_000_000)
                .unwrap(),
            1
        );
        let updated = store.get(ID).unwrap().unwrap();
        assert_eq!(updated.memory_strength.as_f64(), Some(0.5));
        assert_eq!(updated.last_dynamics_at.as_f64(), Some(1_800_000_000_000.0));
        assert_eq!(rt.block_on(physical_row(&copy, ID)), physical);
        assert_eq!(copy_and_hash(&original, None), hash);
    }
}
