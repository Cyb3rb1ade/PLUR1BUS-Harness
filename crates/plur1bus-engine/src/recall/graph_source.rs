//! Request-bound Neo graph metadata checked against each actual namespace table.
use super::{
    acl::AclSubject,
    graph::{GraphEdge, GRAPH_ACL_MAX_ENDPOINT_IDS, GRAPH_ACL_MAX_INSPECTED_EDGES},
    lifecycle, namespace_entry, reactivation_acl,
    stages::StageError,
};
use crate::{
    context::RequestContext,
    contract::{Cancel, StoreError},
    embedding::EmbedError,
    neo::merged::{MetadataReader, RecordKind},
    store::Store,
};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

/// Original request and physical Neo root; no cross-request or cross-table row cache.
/// Opening and reading are read-only. Absence of a configured source is a separate
/// composition decision, never a fallback after this source fails.
pub struct BoundGraphSource {
    reader: MetadataReader,
    context: RequestContext,
}
impl BoundGraphSource {
    /// Bind an existing trusted Neo root to the same canonical request as recall.
    pub fn open(root: &Path, context: &RequestContext) -> Result<Self, StoreError> {
        Ok(Self {
            reader: MetadataReader::open_links(root, &context.workspace_key)?,
            context: context.clone(),
        })
    }
    /// Load after query/provider work, immediately before graph traversal. The normal
    /// stage still checks lifecycle/ACL when hydrating selected endpoints afterward.
    pub fn read_for(
        &self,
        store: &Store,
        context: &RequestContext,
        now_ms: i64,
        valid_at: Option<i64>,
        cancel: &Cancel,
    ) -> Result<Vec<GraphEdge>, StageError> {
        check(cancel)?;
        if context != &self.context {
            return Err(StageError::Store(StoreError::InvalidInput));
        }
        let subject = AclSubject::from_context(context);
        let records = self
            .reader
            .read_metadata(RecordKind::Graph, 5000, context)
            .map_err(StageError::Store)?;
        // First pass: the edges that pass every check needing no row, and the endpoint
        // identifiers in first-seen order under the endpoint bound.
        let mut wanted: Vec<&str> = Vec::new();
        let mut asked: HashSet<&str> = HashSet::new();
        let mut edges = Vec::new();
        for metadata in records.iter().take(GRAPH_ACL_MAX_INSPECTED_EDGES) {
            check(cancel)?;
            let Some(edge) = super::source_record::project(metadata) else {
                continue;
            };
            // D130: an agent-private claim cannot route another user's row just
            // because the old general private ACL accepts a matching agent.
            if ["sourceOwnership", "targetOwnership"].iter().any(|key| {
                let tuple = &edge[*key];
                tuple["scope"] == "agent-private"
                    && (context.owner_user_id.is_empty()
                        || context.workspace_key.is_empty()
                        || tuple["ownerUserId"] != context.owner_user_id
                        || tuple["workspaceIdentity"] != context.workspace_key)
            }) {
                continue;
            }
            if reactivation_acl::safe_edges(std::slice::from_ref(&edge), Some(&subject)).is_empty()
            {
                continue;
            }
            let (Some(_), Some(_), Some(_), Some(_), Some(strength)) = (
                edge["source"].as_str(),
                edge["target"].as_str(),
                edge["type"].as_str(),
                edge["directed"].as_bool(),
                edge["strength"].as_f64(),
            ) else {
                continue;
            };
            if !strength.is_finite() || !(0.0..=1.0).contains(&strength) {
                continue;
            }
            edges.push(edge);
        }
        for edge in &edges {
            for id in [edge["source"].as_str(), edge["target"].as_str()]
                .into_iter()
                .flatten()
            {
                if !asked.contains(id) && asked.len() < GRAPH_ACL_MAX_ENDPOINT_IDS {
                    asked.insert(id);
                    wanted.push(id);
                }
            }
        }
        check(cancel)?;
        // RE-D231: one table read for all endpoints; an endpoint beyond the bound stays unread and
        // authorizes no edge, as when each endpoint was read on first sight.
        let found = store.get_many(&wanted).map_err(StageError::Store)?;
        let rows: HashMap<&str, Option<serde_json::Value>> = wanted
            .iter()
            .map(|id| {
                let row = found
                    .get(*id)
                    .filter(|row| lifecycle::is_recall_entry_live(row, now_ms, valid_at))
                    .map(namespace_entry::project_entry);
                (*id, row)
            })
            .collect();
        let mut output = Vec::new();
        for edge in &edges {
            let (Some(source), Some(target), Some(kind), Some(directed), Some(strength)) = (
                edge["source"].as_str(),
                edge["target"].as_str(),
                edge["type"].as_str(),
                edge["directed"].as_bool(),
                edge["strength"].as_f64(),
            ) else {
                continue;
            };
            if [(source, "sourceOwnership"), (target, "targetOwnership")]
                .iter()
                .all(|(id, key)| {
                    rows.get(*id).and_then(Option::as_ref).is_some_and(|row| {
                        reactivation_acl::authorized(
                            row,
                            Some(&subject),
                            Some(&edge[*key]),
                            now_ms as f64,
                        )
                    })
                })
            {
                output.push(GraphEdge {
                    source: source.into(),
                    target: target.into(),
                    strength,
                    directed,
                    kind: kind.into(),
                });
            }
        }
        check(cancel)?;
        // Recheck the held root after all physical row reads; this is not an atomic
        // snapshot across Neo and Lance or an external-writer CAS claim.
        self.reader
            .read_metadata(RecordKind::Graph, 0, context)
            .map_err(StageError::Store)?;
        Ok(output)
    }
}
fn check(cancel: &Cancel) -> Result<(), StageError> {
    cancel
        .check()
        .map_err(|error| StageError::Embed(EmbedError::Cancelled(error)))
}
