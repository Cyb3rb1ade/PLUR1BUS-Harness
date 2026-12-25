//! The files of a version that named the directories instead of the ID of the root.
//! Only the ownership is replaced, in the text: the order of the fields counts, and a message
//! may hold half a surrogate pair, which `serde_json` does not read.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// The ownership of a file from before the root had an ID, and the digest in its name.
pub(super) fn former_ownership(own: &Value, workspace: &str, neo: &str) -> (Value, String) {
    let head = format!(
        r#"{{"version":1,"agentId":{},"ownerUserId":{},"workspaceIdentity":{},"workspaceDirectory":{},"neoRoot":{}}}"#,
        own["agentId"],
        own["ownerUserId"],
        own["workspaceIdentity"],
        json!(workspace),
        json!(neo)
    );
    let mut ownership: Value = serde_json::from_str(&head).unwrap();
    ownership["workspaceFileIdentity"] = json!("1:2");
    ownership["neoRootFileIdentity"] = json!("1:3");
    (ownership, format!("{:x}", Sha256::digest(head.as_bytes())))
}

/// `file` with an ownership from before the root had an ID, and the digest in its name.
pub(super) fn former_file(file: &str, workspace: &str, neo: &str) -> (String, String) {
    let start = file.find(r#""ownership":{"#).unwrap() + r#""ownership":"#.len();
    let end = start + file[start..].find('}').unwrap() + 1;
    let own: Value = serde_json::from_str(&file[start..end]).unwrap();
    let (ownership, digest) = former_ownership(&own, workspace, neo);
    let file = format!("{}{ownership}{}", &file[..start], &file[end..]);
    (file, digest)
}
