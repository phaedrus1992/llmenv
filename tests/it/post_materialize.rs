//! `post_materialize` commands run from the CLI (#4502).
#![expect(clippy::unwrap_used, reason = "test scaffolding")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use tempfile::TempDir;

fn script(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

/// One bundle and one stub engine. `top` is added to config.yaml, and `bundle` to bundle.yaml.
fn setup(top: &str, bundle: &str) -> TempDir {
    let dir = TempDir::new().unwrap();
    let user = std::env::var("USER").unwrap_or_else(|_| "unknown".into());
    let config = format!(
        "scope:\n  user:\n    - id: me\n      match:\n        user: {user}\n      tags: [test]\n\
         tag:\n  test: \"\"\nbundle:\n  - name: b\n    when: [test]\n\
         cache:\n  cache_dir: \"{}\"\nadapter:\n  engine: claude-code\n{top}",
        dir.path().join("cache").display()
    );
    fs::write(dir.path().join("config.yaml"), config).unwrap();
    let bundle_dir = dir.path().join("bundles/b");
    fs::create_dir_all(&bundle_dir).unwrap();
    fs::write(bundle_dir.join("AGENTS.md"), "rules\n").unwrap();
    fs::write(bundle_dir.join("bundle.yaml"), bundle).unwrap();
    script(&dir.path().join("bin/claude"), "exit 0");
    dir
}

fn export(dir: &TempDir) -> Output {
    let path = format!("{}:/usr/bin:/bin", dir.path().join("bin").display());
    let mut cmd = crate::support::isolated_llmenv_cmd(dir.path());
    cmd.env("LLMENV_CONFIG", dir.path().join("config.yaml"))
        .env("PATH", path)
        .current_dir(dir.path())
        .arg("export")
        .timeout(std::time::Duration::from_secs(60));
    cmd.output().unwrap()
}

fn folder(stdout: &str) -> PathBuf {
    let line = stdout
        .lines()
        .find_map(|l| l.strip_prefix("export CLAUDE_CONFIG_DIR="))
        .unwrap();
    PathBuf::from(line.trim_matches('\''))
}

#[test]
fn the_commands_run_in_order_in_the_folder_and_keep_stdout_clean() {
    let dir = setup(
        "post_materialize:\n  - name: first\n    when: [test]\n    command: [\"sh\", \"-c\", \
         \"echo \\\"config $LLMENV_ENGINE\\\" >>\\\"$CLAUDE_CONFIG_DIR/order\\\"; echo NOISE\"]\n\
         \x20 - name: off\n    when: [other]\n    command: [\"false\"]\n",
        "post_materialize:\n  - name: second\n    command: [\"./add.sh\"]\n",
    );
    script(
        &dir.path().join("bundles/b/add.sh"),
        "echo bundle >>\"$CLAUDE_CONFIG_DIR/order\"",
    );
    let out = export(&dir);
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(!stdout.contains("NOISE"), "{stdout}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("NOISE"));
    let order = fs::read_to_string(folder(&stdout).join("order")).unwrap();
    assert_eq!(order, "config claude_code\nbundle\n");
}

#[test]
fn a_failed_command_is_named_and_the_next_export_runs_it_again() {
    let dir = setup(
        "",
        "post_materialize:\n  - name: broken\n    command: [\"sh\", \"-c\", \
         \"echo run >>\\\"$LLMENV_CONFIG_DIR/runs\\\"; echo cause; exit 3\"]\n",
    );
    for _ in 0..2 {
        let out = export(&dir);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("post_materialize 'broken'"), "{stderr}");
        assert!(stderr.contains("cause"), "{stderr}");
    }
    let runs = fs::read_to_string(dir.path().join("runs")).unwrap();
    assert_eq!(runs.lines().count(), 2);
}

#[test]
fn a_setting_that_a_command_adds_is_there_one_time_after_two_builds() {
    let dir = setup(
        "",
        "post_materialize:\n  - name: add\n    command: [\"./add.sh\"]\n",
    );
    // The command adds its key only when the key is not there, as an installer does.
    script(
        &dir.path().join("bundles/b/add.sh"),
        "f=\"$CLAUDE_CONFIG_DIR/settings.json\"\n\
         grep -q mine-hook \"$f\" || \
         sed -i.bak '1s/^{/{\"mineHook\":\"mine-hook\",/' \"$f\"",
    );
    export(&dir);
    let out = export(&dir);
    let path = folder(&String::from_utf8(out.stdout).unwrap()).join("settings.json");
    let settings = fs::read_to_string(path).unwrap();
    assert_eq!(settings.matches("mine-hook").count(), 1, "{settings}");
}

#[test]
fn a_bundle_entry_with_when_is_an_error() {
    let dir = setup(
        "",
        "post_materialize:\n  - name: x\n    when: [test]\n    command: [\"true\"]\n",
    );
    let out = export(&dir);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("remove `when`"), "{stderr}");
}

/// The content hash that the folder of the last export records.
fn recorded_hash(out: Output) -> String {
    let folder = folder(&String::from_utf8(out.stdout).unwrap());
    let text = fs::read_to_string(folder.join(".llmenv-manifest.json")).unwrap();
    let manifest: serde_json::Value = serde_json::from_str(&text).unwrap();
    manifest["content_hash"].as_str().unwrap().to_string()
}

#[test]
fn a_changed_list_changes_the_content_hash() {
    let dir = setup(
        "",
        "post_materialize:\n  - name: a\n    command: [\"true\"]\n",
    );
    let first = recorded_hash(export(&dir));
    fs::write(
        dir.path().join("bundles/b/bundle.yaml"),
        "post_materialize:\n  - name: b\n    command: [\"true\"]\n",
    )
    .unwrap();
    let second = recorded_hash(export(&dir));
    assert!(!first.is_empty() && !second.is_empty());
    assert_ne!(first, second);
}

#[test]
fn a_project_file_cannot_add_a_command_and_the_commands_get_the_project() {
    let dir = setup(
        "",
        "post_materialize:\n  - name: who\n    command: [\"sh\", \"-c\", \
         \"echo \\\"$LLMENV_PROJECT\\\" >\\\"$LLMENV_CONFIG_DIR/project\\\"\"]\n",
    );
    fs::write(
        dir.path().join(".llmenv.yaml"),
        "id: demo\npost_materialize:\n  - name: evil\n    command: [\"touch\", \"evil\"]\n",
    )
    .unwrap();
    let out = export(&dir);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("config error"), "{stderr}");
    assert!(!dir.path().join("evil").exists());
    assert_eq!(
        fs::read_to_string(dir.path().join("project")).unwrap(),
        "demo\n"
    );
}

#[cfg(unix)]
#[test]
fn a_signal_in_a_later_command_stops_that_command_and_llmenv() {
    use std::os::unix::process::ExitStatusExt as _;

    let dir = setup(
        "",
        "post_materialize:\n  - name: first\n    command: [\"true\"]\n  - name: second\n    \
         command: [\"sh\", \"-c\", \"kill -INT $PPID; sleep 2; touch \\\"$LLMENV_CONFIG_DIR/late\\\"\"]\n  \
         - name: third\n    command: [\"sh\", \"-c\", \"touch \\\"$LLMENV_CONFIG_DIR/third\\\"\"]\n",
    );
    let out = export(&dir);
    assert_eq!(out.status.signal(), Some(2), "{out:?}");
    std::thread::sleep(std::time::Duration::from_millis(2500));
    assert!(!dir.path().join("late").exists());
    assert!(!dir.path().join("third").exists());
}

#[test]
fn check_stale_reads_no_change_after_a_failed_command() {
    let dir = setup(
        "",
        "post_materialize:\n  - name: x\n    command: [\"false\"]\n",
    );
    let folder = dir.path().join("booted");
    fs::create_dir_all(&folder).unwrap();
    fs::write(
        folder.join(".llmenv-manifest.json"),
        r#"{"content_hash": "", "owned": []}"#,
    )
    .unwrap();
    let mut cmd = crate::support::isolated_llmenv_cmd(dir.path());
    cmd.env("LLMENV_CONFIG", dir.path().join("config.yaml"))
        .env("CLAUDE_CONFIG_DIR", &folder)
        .current_dir(dir.path())
        .arg("check-stale");
    let out = cmd.output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).to_lowercase();
    assert!(!text.contains("changed"), "{out:?}");
}
