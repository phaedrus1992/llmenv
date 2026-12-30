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

/// Run `command` on a config that has one active tag, no bundle, and `tail`.
fn run_with_no_bundle(command: &str, tail: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let user = std::env::var("USER").unwrap_or_else(|_| "unknown".into());
    fs::write(
        dir.path().join("config.yaml"),
        format!(
            "scope:\n  user:\n    - id: me\n      match:\n        user: {user}\n      \
             tags: [test]\ntag:\n  test: \"\"\n{tail}"
        ),
    )
    .unwrap();
    let mut cmd = crate::support::isolated_llmenv_cmd(dir.path());
    cmd.env("LLMENV_CONFIG", dir.path().join("config.yaml"))
        .current_dir(dir.path())
        .args(command.split(' '))
        .timeout(std::time::Duration::from_secs(60));
    let out = cmd.output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{text}");
    text.into_owned()
}

#[test]
fn mcp_ls_knows_a_host_of_the_capabilities_table_with_no_bundle() {
    let text = run_with_no_bundle(
        "mcp-ls",
        "capabilities:\n  host:\n    inner:\n      addr: inner.invalid\n\
         features:\n  memory:\n    - server_host: inner\n      port: 9092\n      when: [test]\n",
    );
    assert!(text.contains("icm (inner) (http client)"), "{text}");
}

#[test]
fn mcp_ls_lists_a_memory_entry_of_the_capabilities_table_with_no_bundle() {
    let text = run_with_no_bundle(
        "mcp-ls",
        "capabilities:\n  host:\n    inner:\n      addr: inner.invalid\n  \
         features:\n    memory:\n      - server_host: inner\n        port: 9092\n        \
         when: [test]\n",
    );
    assert!(text.contains("icm (inner) (http client)"), "{text}");
}

#[test]
fn doctor_checks_a_memory_entry_of_the_capabilities_table_with_no_bundle() {
    let text = run_with_no_bundle(
        "doctor --all",
        "capabilities:\n  host:\n    inner:\n      addr: inner.invalid\n  \
         features:\n    memory:\n      - server_host: inner\n        port: 9092\n        \
         when: [nobody]\n",
    );
    assert!(
        text.contains("orphan memory (server_host 'inner'): no scope emits"),
        "{text}"
    );
    assert!(!text.contains("bundle memory"), "{text}");
}

#[test]
fn doctor_counts_the_tag_of_a_capabilities_memory_entry_as_used() {
    let text = run_with_no_bundle(
        "doctor --all",
        "capabilities:\n  host:\n    inner:\n      addr: inner.invalid\n  \
         features:\n    memory:\n      - server_host: inner\n        port: 9092\n        \
         when: [test]\n",
    );
    assert!(!text.contains("orphan tag test"), "{text}");
}
