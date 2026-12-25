//! Whose files these are: what a plan or a checkpoint says about its owner.
//!
//! A file says it with the agent, the person, the workspace key and the ID of the Neo root
//! ([`crate::store::root_id`]). That goes with a copy of the whole root. The directories of
//! this moment, by path and by device and inode, are compared too, but only in memory: within
//! a process a directory that was replaced under it is refused as before.
use super::{
    derived_fields::{field, object, str_field, text},
    merged::Layout,
};
use crate::{
    context::RequestContext,
    contract::{EngineError, HostServices, Principal, StoreError},
    store::directory::TrustedDirectory,
    text::json::{write_json, TolerantJsonValue as Json},
};
use sha2::{Digest, Sha256};

/// The proof of one caller's binding. Two are equal only in the same directories.
#[derive(Clone, PartialEq)]
pub(crate) struct Ownership {
    kept: Json,
    digest: String,
    workspace_directory: String,
    neo_root: String,
    identities: [String; 2],
}
impl Ownership {
    /// `root_id` is `None` only for a reader of a root that has no file with one.
    pub(super) fn of(
        ctx: &RequestContext,
        workspace: &TrustedDirectory,
        root: &TrustedDirectory,
        root_id: Option<&str>,
    ) -> Result<Self, StoreError> {
        let path = |dir: &TrustedDirectory| {
            let path = dir.path().to_str().ok_or(StoreError::InvalidInput)?;
            Ok::<_, StoreError>(path.to_owned())
        };
        let owner = Owner {
            agent: ctx.agent_id.to_string(),
            person: ctx.owner_user_id.clone(),
            workspace: ctx.workspace_key.clone(),
        };
        Ok(Self {
            kept: owner.kept(root_id),
            digest: owner.digest(),
            workspace_directory: path(workspace)?,
            neo_root: path(root)?,
            identities: [workspace, root].map(|dir| {
                let (volume, inode) = dir.identity_parts();
                format!("{volume:x}:{inode:x}")
            }),
        })
    }
    /// What the files say.
    pub(crate) fn kept(&self) -> &Json {
        &self.kept
    }
    /// [`Self::kept`] for a receipt.
    pub(crate) fn receipt(&self) -> Result<serde_json::Value, StoreError> {
        serde_json::from_str(&write_json(&self.kept)).map_err(|_| StoreError::Corrupt)
    }
    /// Everything, also the directories: only for a comparison within this process.
    pub(crate) fn here(&self) -> String {
        let [workspace, root] = &self.identities;
        write_json(&object(vec![
            ("kept", self.kept.clone()),
            ("workspaceDirectory", text(&self.workspace_directory)),
            ("neoRoot", text(&self.neo_root)),
            ("workspaceFileIdentity", text(workspace)),
            ("neoRootFileIdentity", text(root)),
        ]))
    }
    pub(super) fn workspace_directory(&self) -> &str {
        &self.workspace_directory
    }
    pub(super) fn neo_root(&self) -> &str {
        &self.neo_root
    }
    /// The binding's file of this kind. The ID of the root is no part of the name: a file of
    /// another root is found and refused, not overlooked.
    pub(super) fn file(&self, prefix: &str) -> String {
        format!("{prefix}{}.json", self.digest)
    }
    /// The name this file had before the root had an ID.
    pub(super) fn former_file(&self, prefix: &str) -> Result<String, StoreError> {
        let owner = Owner::read(&self.kept)?;
        let digest = owner.former_digest(&self.workspace_directory, &self.neo_root);
        Ok(format!("{prefix}{digest}.json"))
    }
}

/// Whether what says this about its owner waits for a decision about the workspace key
/// ([`crate::context::workspace_keys::undecided`]).
pub(super) fn undecided(
    host: &dyn HostServices,
    principal: &Principal,
    ownership: &Json,
) -> Result<bool, EngineError> {
    let Ok(key) = str_field(ownership, "workspaceIdentity") else {
        return Ok(false);
    };
    crate::context::workspace_keys::undecided(host, &principal.agent_id, &key.to_utf8_lossy())
}

/// [`crate::context::workspace_keys::unrecorded`] for what says this about its owner.
pub(super) fn unrecorded(host: &dyn HostServices, principal: &Principal, ownership: &Json) -> bool {
    str_field(ownership, "workspaceIdentity").is_ok_and(|key| {
        crate::context::workspace_keys::unrecorded(host, &principal.agent_id, &key.to_utf8_lossy())
    })
}

/// Who a binding belongs to, without any directory.
pub(super) struct Owner {
    agent: String,
    person: String,
    workspace: String,
}
impl Owner {
    fn read(ownership: &Json) -> Result<Self, StoreError> {
        let field = |key| Ok::<_, StoreError>(str_field(ownership, key)?.to_utf8_lossy());
        Ok(Self {
            agent: field("agentId")?,
            person: field("ownerUserId")?,
            workspace: field("workspaceIdentity")?,
        })
    }
    /// The owner of a file from before the root had an ID, and the digest in its name. `None`
    /// unless it is whole and belongs into the directory `canonical` of its workspace key.
    pub(super) fn former(ownership: &Json, canonical: &str) -> Option<(Self, String)> {
        const FIELDS: [&str; 8] = [
            "version",
            "agentId",
            "ownerUserId",
            "workspaceIdentity",
            "workspaceDirectory",
            "neoRoot",
            "workspaceFileIdentity",
            "neoRootFileIdentity",
        ];
        super::derived_fields::validate_object(ownership).ok()?;
        let Json::Object(fields) = ownership else {
            return None;
        };
        let whole = fields.len() == FIELDS.len()
            && field(ownership, "version") == Ok(&Json::Number("1".into()))
            && FIELDS[1..]
                .iter()
                .all(|name| str_field(ownership, name).is_ok());
        let owner = Self::read(ownership).ok()?;
        if !whole || Layout::for_key(&owner.workspace).canonical != canonical {
            return None;
        }
        let path = |key| Some(str_field(ownership, key).ok()?.to_utf8_lossy());
        let digest = owner.former_digest(&path("workspaceDirectory")?, &path("neoRoot")?);
        Some((owner, digest))
    }
    fn fields(&self, version: &str) -> Vec<(&'static str, Json)> {
        vec![
            ("version", Json::Number(version.into())),
            ("agentId", text(&self.agent)),
            ("ownerUserId", text(&self.person)),
            ("workspaceIdentity", text(&self.workspace)),
        ]
    }
    pub(super) fn kept(&self, root_id: Option<&str>) -> Json {
        let mut fields = self.fields("2");
        fields.push(("neoRootId", root_id.map_or(Json::Null, text)));
        object(fields)
    }
    pub(super) fn digest(&self) -> String {
        digest(self.fields("2"))
    }
    fn former_digest(&self, workspace_directory: &str, neo_root: &str) -> String {
        let mut fields = self.fields("1");
        fields.push(("workspaceDirectory", text(workspace_directory)));
        fields.push(("neoRoot", text(neo_root)));
        digest(fields)
    }
}
fn digest(fields: Vec<(&str, Json)>) -> String {
    format!(
        "{:x}",
        Sha256::digest(write_json(&object(fields)).as_bytes())
    )
}
/// Whether a receipt is from before the roots had an ID. Nothing that runs today writes one,
/// so none is taken over. It is no work of this store and keeps nobody waiting.
pub(crate) fn receipt_from_before(receipt: &[u8]) -> bool {
    #[derive(serde::Deserialize)]
    struct Receipt {
        proof: serde_json::Map<String, serde_json::Value>,
    }
    serde_json::from_slice::<Receipt>(receipt)
        .is_ok_and(|receipt| !receipt.proof.contains_key("neoRootId"))
}
/// Whether a file names the ID of a root.
pub(super) fn marked(ownership: &Json) -> bool {
    field(ownership, "neoRootId").is_ok()
}
