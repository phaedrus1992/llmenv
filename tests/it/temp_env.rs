#![expect(clippy::unwrap_used, reason = "test scaffolding")]
//! The temp folder variables (#4260). The shell of the user gets `LLMENV_TMPDIR` and keeps its own
//! `TMPDIR`. Only an engine and what it starts use the llmenv folder.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use llmenv::adapter::AgentAdapter as _;
use llmenv::adapter::claude_code::ClaudeCodeAdapter;

/// Run `llmenv <args>` with every llmenv folder in `dir`, and give the stdout.
fn llmenv(dir: &Path, args: &[&str], temp_vars: &[(&str, &str)]) -> String {
    std::fs::write(dir.join("config.yaml"), "scope: {}\n").unwrap();
    let mut cmd = crate::support::isolated_llmenv_cmd(dir);
    cmd.env("LLMENV_CONFIG", dir.join("config.yaml"))
        .env_remove("TMPDIR")
        .env_remove("TMP")
        .env_remove("TEMP")
        .envs(temp_vars.iter().copied())
        .current_dir(dir)
        .args(args)
        .timeout(Duration::from_secs(60));
    let out = cmd.output().unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn export_names_the_folder_and_leaves_the_temp_variables_of_the_user() {
    let dir = tempfile::tempdir().unwrap();
    let out = llmenv(dir.path(), &["export"], &[("TMPDIR", "/mine")]);
    let shared = dir.path().join("tmp");
    let line = format!("export LLMENV_TMPDIR='{}'", shared.display());
    assert!(out.lines().any(|l| l == line), "{out}");
    assert!(shared.is_dir());
    for name in ["TMPDIR", "TMP", "TEMP"] {
        assert!(!out.contains(&format!("export {name}=")), "{out}");
        assert!(!out.contains(&format!("unset {name}")), "{out}");
    }
}

#[test]
fn export_unsets_the_values_that_an_earlier_llmenv_left_in_the_shell() {
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().join("tmp");
    let per_engine = dir.path().join(".cache/llmenv/opencode/state/tmp");
    let out = llmenv(
        dir.path(),
        &["export"],
        &[
            ("TMPDIR", shared.to_str().unwrap()),
            ("TMP", "/mine"),
            ("TEMP", per_engine.to_str().unwrap()),
        ],
    );
    assert!(out.lines().any(|l| l == "unset TMPDIR"), "{out}");
    assert!(out.lines().any(|l| l == "unset TEMP"), "{out}");
    assert!(!out.contains("unset TMP\n"), "{out}");
}

#[test]
fn a_render_keeps_the_env_entries_that_llmenv_does_not_own() {
    let out = tempfile::tempdir().unwrap();
    let manifest = llmenv::merge::MergedManifest::default();
    ClaudeCodeAdapter
        .materialize(&manifest, out.path())
        .unwrap();
    let path = out.path().join("settings.json");
    let read = || -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
    };
    let mut on_disk = read();
    on_disk["env"]["MINE"] = "kept".into();
    on_disk["env"]["TMPDIR"] = "old".into();
    std::fs::write(&path, on_disk.to_string()).unwrap();

    ClaudeCodeAdapter
        .materialize(&manifest, out.path())
        .unwrap();

    let env = &read()["env"];
    let shared = llmenv::paths::state_dir().unwrap().join("tmp");
    assert_eq!(env["MINE"], "kept");
    for name in ["TMPDIR", "TMP", "TEMP"] {
        assert_eq!(env[name], shared.to_str().unwrap(), "{env}");
    }
}

fn run(dir: &Path, tmp: &Path, program: &str, args: &[&str]) {
    let out = Command::new(program)
        .args(args)
        .current_dir(dir)
        .env("TMPDIR", tmp)
        .env("HOME", dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("SSH_AUTH_SOCK")
        .output()
        .unwrap();
    assert!(out.status.success(), "{program} {args:?}: {out:?}");
}

/// #1379: git writes the data to sign to a file in `TMPDIR`. A folder that a config change or a
/// clean removes makes every signed commit of a running session fail.
#[cfg(unix)]
#[test]
fn a_signed_commit_works_after_a_config_edit_and_a_clean() {
    let dir = tempfile::tempdir().unwrap();
    llmenv(dir.path(), &["export"], &[]);
    let tmp = dir.path().join("tmp");
    std::fs::write(
        dir.path().join("config.yaml"),
        "scope: {}\ntag:\n  extra: \"\"\n",
    )
    .unwrap();
    llmenv(dir.path(), &["clean"], &[]);
    assert!(tmp.is_dir(), "the folder of a running session is gone");

    let key = dir.path().join("key");
    let key = key.to_str().unwrap();
    run(
        dir.path(),
        &tmp,
        "ssh-keygen",
        &["-q", "-t", "ed25519", "-N", "", "-f", key],
    );
    run(dir.path(), &tmp, "git", &["init", "-q"]);
    let signing_key = format!("user.signingkey={key}");
    run(
        dir.path(),
        &tmp,
        "git",
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "gpg.format=ssh",
            "-c",
            &signing_key,
            "commit",
            "-q",
            "--allow-empty",
            "-S",
            "-m",
            "signed",
        ],
    );
}
