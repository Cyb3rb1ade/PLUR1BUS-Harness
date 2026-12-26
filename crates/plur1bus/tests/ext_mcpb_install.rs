//! Disabled MCPB installation through the compatibility alias exercises the MCP lifecycle (M-A2 acceptance).
#[path = "common/archive.rs"]
mod archive;
mod mcpb_support;
use mcpb_support::{document, fixture, run};

#[test]
fn mcp_import_install_uses_the_plugin_document_and_keeps_the_package_disabled() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let source = temp.path().join("demo.dxt");
    fixture(&source);
    let value = document(
        run(
            &home,
            &[
                "--json",
                "mcp",
                "import",
                source.to_str().unwrap(),
                "--allow-unsigned",
                "--yes",
            ],
        ),
        "plugin.install/1",
    );
    assert_eq!(value["name"], "demo-server");
    let listed = document(run(&home, &["--json", "plugin", "list"]), "plugin.list/1");
    assert_eq!(listed["items"].as_array().unwrap().len(), 1);
    assert_eq!(listed["items"][0]["enabled"], false);
    assert!(home
        .join("mcp/demo-server/1.0.0/payload/manifest.json")
        .is_file());
}

/// The way of an MCP server to another home: its code is not in the archive, and the command that the restore prints
/// installs it from the package that is.
#[test]
fn a_restored_home_installs_the_server_from_the_package_in_the_archive() {
    let temp = tempfile::tempdir().unwrap();
    let (old, new) = (temp.path().join("old"), temp.path().join("new"));
    let source = temp.path().join("demo.dxt");
    fixture(&source);
    let source = source.to_str().unwrap();
    let install = |home: &std::path::Path, file: &str| {
        let args = [
            "--json",
            "plugin",
            "install",
            file,
            "--allow-unsigned",
            "--yes",
        ];
        document(run(home, &args), "plugin.install/1")
    };
    install(&old, source);
    let enable = ["plugin", "enable", "demo-server", "--yes"];
    assert!(run(&old, &enable).status.success());
    let file = temp.path().join("archive.tar.gz");
    archive::of(&old, &["extensions"], &file);

    let restore = ["backup", "restore", "--yes", file.to_str().unwrap()];
    let out = run(&new, &restore);
    let told = String::from_utf8(out.stderr).unwrap();
    assert!(out.status.success(), "{told}");
    let command = told
        .lines()
        .find_map(|line| line.trim().strip_prefix("plur1bus plugin install '"))
        .unwrap_or_else(|| panic!("no command: {told}"));
    let package = command.split('\'').next().unwrap();
    assert!(!new.join("mcp").exists());
    assert_eq!(install(&new, package)["name"], "demo-server");
    assert!(new
        .join("mcp/demo-server/1.0.0/payload/server/main.js")
        .is_file());
    let list = |home: &std::path::Path| {
        let listed = document(run(home, &["--json", "plugin", "list"]), "plugin.list/1");
        listed["items"][0].clone()
    };
    assert_eq!(list(&new)["enabled"], false, "nobody has allowed it here");
    assert!(run(&new, &enable).status.success());
    assert_eq!(list(&new)["enabled"], true);

    // In the home it comes from it stays as it is.
    let before = list(&old);
    let out = run(&old, &restore);
    let told = String::from_utf8(out.stderr).unwrap();
    assert!(out.status.success() && !told.contains("plugin"), "{told}");
    assert_eq!(list(&old), before);
}
