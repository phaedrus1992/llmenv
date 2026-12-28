//! A bundle names a host of the top-level `host:` table of config.yaml (#4746).
#![expect(clippy::unwrap_used, reason = "test scaffolding")]

use std::fs;

#[test]
fn a_bundle_memory_entry_can_use_a_host_of_the_top_level_table() {
    let dir = tempfile::tempdir().unwrap();
    let user = std::env::var("USER").unwrap_or_else(|_| "unknown".into());
    fs::write(
        dir.path().join("config.yaml"),
        format!(
            "scope:\n  user:\n    - id: me\n      match:\n        user: {user}\n      \
             tags: [test]\ntag:\n  test: \"\"\nbundle:\n  - name: b\n    when: [test]\n\
             host:\n  top:\n    addr: top.invalid\n"
        ),
    )
    .unwrap();
    let bundle = dir.path().join("bundles/b");
    fs::create_dir_all(&bundle).unwrap();
    fs::write(bundle.join("AGENTS.md"), "rules\n").unwrap();
    fs::write(
        bundle.join("bundle.yaml"),
        "features:\n  memory:\n    - server_host: top\n      port: 9092\n      when: [test]\n",
    )
    .unwrap();
    let mut cmd = crate::support::isolated_llmenv_cmd(dir.path());
    cmd.env("LLMENV_CONFIG", dir.path().join("config.yaml"))
        .current_dir(dir.path())
        .arg("export")
        .timeout(std::time::Duration::from_secs(60));
    let out = cmd.output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    assert!(!stderr.contains("no entry in"), "{stderr}");
}

#[test]
fn a_top_level_memory_entry_can_use_a_host_of_the_capabilities_table() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("config.yaml"),
        "capabilities:\n  host:\n    inner:\n      addr: inner.invalid\n\
         features:\n  memory:\n    - server_host: inner\n      port: 9092\n      when: [test]\n",
    )
    .unwrap();
    let mut cmd = crate::support::isolated_llmenv_cmd(dir.path());
    cmd.env("LLMENV_CONFIG", dir.path().join("config.yaml"))
        .current_dir(dir.path())
        .arg("export")
        .timeout(std::time::Duration::from_secs(60));
    let out = cmd.output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
}

#[test]
fn a_bad_address_in_the_capabilities_table_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("config.yaml"),
        "capabilities:\n  host:\n    inner:\n      addr: \"not a host!\"\n",
    )
    .unwrap();
    let mut cmd = crate::support::isolated_llmenv_cmd(dir.path());
    cmd.env("LLMENV_CONFIG", dir.path().join("config.yaml"))
        .current_dir(dir.path())
        .arg("export")
        .timeout(std::time::Duration::from_secs(60));
    let out = cmd.output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{stderr}");
}

/// With no bundle that fires, `mcp-ls` still knows a host of `capabilities.host`.
#[test]
fn mcp_ls_knows_a_host_of_the_capabilities_table_with_no_bundle() {
    let dir = tempfile::tempdir().unwrap();
    let user = std::env::var("USER").unwrap_or_else(|_| "unknown".into());
    fs::write(
        dir.path().join("config.yaml"),
        format!(
            "scope:\n  user:\n    - id: me\n      match:\n        user: {user}\n      \
             tags: [test]\ntag:\n  test: \"\"\ncapabilities:\n  host:\n    inner:\n      \
             addr: inner.invalid\nfeatures:\n  memory:\n    - server_host: inner\n      \
             port: 9092\n      when: [test]\n"
        ),
    )
    .unwrap();
    let mut cmd = crate::support::isolated_llmenv_cmd(dir.path());
    cmd.env("LLMENV_CONFIG", dir.path().join("config.yaml"))
        .current_dir(dir.path())
        .args(["mcp-ls"])
        .timeout(std::time::Duration::from_secs(60));
    let out = cmd.output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{text}");
    assert!(text.contains("icm (inner) (http client)"), "{text}");
}
