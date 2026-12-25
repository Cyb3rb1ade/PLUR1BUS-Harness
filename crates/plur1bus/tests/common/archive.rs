//! An archive as `backup create` writes one, made without a core: of the configuration and some folders of a home.
use serde_json::json;
use sha2::{Digest, Sha256};
use std::path::Path;

fn walk(home: &Path, rel: &str, dirs: &mut Vec<String>, files: &mut Vec<(String, Vec<u8>)>) {
    for entry in std::fs::read_dir(home.join(rel)).unwrap() {
        let entry = entry.unwrap();
        let rel = format!("{rel}/{}", entry.file_name().into_string().unwrap());
        if entry.file_type().unwrap().is_dir() {
            dirs.push(rel.clone());
            walk(home, &rel, dirs, files);
        } else {
            files.push((rel, std::fs::read(entry.path()).unwrap()));
        }
    }
}

/// Writes the archive of `home` with these folders to `archive`.
pub fn of(home: &Path, folders: &[&str], archive: &Path) {
    let mut dirs = Vec::new();
    let config = std::fs::read(home.join("config.json")).unwrap();
    let mut files = vec![
        ("store/table.lance".to_owned(), b"store".to_vec()),
        ("config.json".to_owned(), config),
    ];
    let mut units = vec![
        json!({"archive": "store", "target": "state/lancedb", "kind": "dir"}),
        json!({"archive": "config.json", "target": "config.json", "kind": "file"}),
    ];
    for folder in folders {
        units.push(json!({"archive": folder, "target": folder, "kind": "dir"}));
        walk(home, folder, &mut dirs, &mut files);
    }
    let listed = files.iter().map(|(path, bytes)| {
        let digest = Sha256::digest(bytes);
        let sha256: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        json!({"path": path, "bytes": bytes.len(), "sha256": sha256})
    });
    let manifest = json!({
        "schema": "plur1bus.backup/1", "createdAtMs": 1, "harness": {"version": "0.1.0"},
        "platform": {"os": "linux", "arch": "x86_64"}, "engine": {"contract": "1.12.0", "storeSchema": "1"},
        "storeTarget": "state/lancedb", "absent": [], "dirs": dirs, "skipped": [], "units": units,
        "files": listed.collect::<Vec<_>>(), "secrets": {"included": false, "note": "none"}
    });
    let mut entries = vec![(
        "manifest.json".to_owned(),
        serde_json::to_vec(&manifest).unwrap(),
    )];
    let data = files.into_iter();
    entries.extend(data.map(|(path, bytes)| (format!("data/{path}"), bytes)));
    let gz = flate2::write::GzEncoder::new(
        std::fs::File::create(archive).unwrap(),
        flate2::Compression::default(),
    );
    let mut tar = tar::Builder::new(gz);
    for (path, bytes) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o600);
        tar.append_data(&mut header, path, bytes.as_slice())
            .unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap();
}
