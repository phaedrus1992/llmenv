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
        // The tests can run inside an engine, which changes what `export` unsets.
        .env_remove("CLAUDECODE")
        .env_remove("OPENCODE_TERMINAL")
        .env_remove("LLMENV_ENGINE_TMP")
        .env_remove("LLMENV_TMPDIR")
        .env_remove("LLMENV_STATE_ROOT")
        .env("LLMENV_STATE_DIR", dir)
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
    let shared = env["LLMENV_TMPDIR"].as_str().unwrap();
    assert_eq!(env["MINE"], "kept");
    for name in ["TMPDIR", "TMP", "TEMP"] {
        assert_eq!(env[name], shared, "{env}");
    }
}

/// A dropped name of the config goes, and a name of the user stays.
#[test]
fn a_render_removes_the_env_name_that_the_config_dropped() {
    let out = tempfile::tempdir().unwrap();
    let mut manifest = llmenv::merge::MergedManifest::default();
    manifest.native.insert(
        "claude_code".into(),
        serde_yaml::from_str("env: { DROPPED: one }").unwrap(),
    );
    let path = out.path().join("settings.json");
    ClaudeCodeAdapter
        .materialize(&manifest, out.path())
        .unwrap();
    assert!(std::fs::read_to_string(&path).unwrap().contains("DROPPED"));

    manifest.native.clear();
    ClaudeCodeAdapter
        .materialize(&manifest, out.path())
        .unwrap();
    assert!(!std::fs::read_to_string(&path).unwrap().contains("DROPPED"));
}

/// #4260: `export` in a shell of an engine keeps the temp variables that the engine set.
#[test]
fn export_in_an_engine_shell_unsets_nothing() {
    for marker in ["CLAUDECODE", "OPENCODE_TERMINAL", "LLMENV_ENGINE_TMP"] {
        let dir = tempfile::tempdir().unwrap();
        let shared = dir.path().join("tmp");
        let out = llmenv(
            dir.path(),
            &["export"],
            &[(marker, "1"), ("TMPDIR", shared.to_str().unwrap())],
        );
        assert!(!out.contains("unset "), "{marker}: {out}");
    }
}

/// Runs `clean` on entries that are older than one second.
fn clean_old_entries(dir: &Path, env: &[(&str, &str)]) {
    // `clean` rejects a zero age.
    std::thread::sleep(Duration::from_secs(2));
    llmenv(dir, &["clean", "--tmp-older-than", "1s"], env);
}

/// An export in a shell of one engine names the shared folder, and `clean` sweeps that folder.
#[test]
fn the_state_folder_of_an_engine_does_not_move_the_shared_folder() {
    let dir = tempfile::tempdir().unwrap();
    let engine = dir.path().join(".cache/llmenv/claude-code/state");
    std::fs::create_dir_all(&engine).unwrap();
    let engine_var = [("LLMENV_STATE_DIR", engine.to_str().unwrap())];
    let out = llmenv(dir.path(), &["export"], &engine_var);
    let shared = dir.path().join(".local/state/llmenv/tmp");
    let line = format!("export LLMENV_TMPDIR='{}'", shared.display());
    assert!(out.lines().any(|l| l == line), "{out}");

    let entry = shared.join("scratch");
    std::fs::write(&entry, "x").unwrap();
    clean_old_entries(dir.path(), &engine_var);
    assert!(!entry.exists(), "clean did not sweep the shared folder");
}

/// `clean` deletes old files, so it does not take the folder to sweep from `LLMENV_TMPDIR` (#4667).
#[test]
fn clean_does_not_sweep_the_folder_that_the_shell_names() {
    let dir = tempfile::tempdir().unwrap();
    let engine = dir.path().join(".cache/llmenv/claude-code/state");
    std::fs::create_dir_all(&engine).unwrap();
    let mine = dir.path().join("mine");
    std::fs::create_dir_all(&mine).unwrap();
    let entry = mine.join("keep");
    std::fs::write(&entry, "x").unwrap();
    clean_old_entries(
        dir.path(),
        &[
            ("LLMENV_STATE_DIR", engine.to_str().unwrap()),
            ("LLMENV_TMPDIR", mine.to_str().unwrap()),
        ],
    );
    assert!(
        entry.exists(),
        "clean deleted a file that llmenv does not own"
    );
}

/// #4667: `export` sets `LLMENV_STATE_DIR` to the folder of an engine, so it records the state
/// folder of the user. A later run in that shell keeps the temp folder there.
#[test]
fn a_custom_state_folder_stays_after_an_export() {
    let dir = tempfile::tempdir().unwrap();
    let custom = dir.path().join("custom");
    let custom_var = [("LLMENV_STATE_DIR", custom.to_str().unwrap())];
    let first = llmenv(dir.path(), &["export"], &custom_var);
    let root = format!("export LLMENV_STATE_ROOT='{}'", custom.display());
    assert!(first.lines().any(|l| l == root), "{first}");

    let engine = dir.path().join(".cache/llmenv/claude-code/state");
    let later = llmenv(
        dir.path(),
        &["export"],
        &[
            ("LLMENV_STATE_DIR", engine.to_str().unwrap()),
            ("LLMENV_STATE_ROOT", custom.to_str().unwrap()),
        ],
    );
    let tmp = format!("export LLMENV_TMPDIR='{}'", custom.join("tmp").display());
    assert!(later.lines().any(|l| l == tmp), "{later}");
    assert!(later.lines().any(|l| l == root), "{later}");
}

/// #4667: a temp folder that cannot be made does not move the state folder of the user.
#[test]
fn a_custom_state_folder_stays_when_its_temp_folder_fails() {
    let dir = tempfile::tempdir().unwrap();
    let custom = dir.path().join("custom");
    std::fs::create_dir_all(&custom).unwrap();
    std::fs::write(custom.join("tmp"), "a file where the folder goes").unwrap();
    let out = llmenv(
        dir.path(),
        &["export"],
        &[("LLMENV_STATE_DIR", custom.to_str().unwrap())],
    );
    assert!(out.contains("export LLMENV_TMPDIR=''"), "{out}");
    let root = format!("export LLMENV_STATE_ROOT='{}'", custom.display());
    assert!(out.lines().any(|l| l == root), "{out}");
}

/// `clean` deletes old files, so a recorded state folder counts only when llmenv marked it (#4667).
#[test]
fn clean_does_not_sweep_a_recorded_folder_that_llmenv_did_not_mark() {
    let dir = tempfile::tempdir().unwrap();
    let engine = dir.path().join(".cache/llmenv/claude-code/state");
    std::fs::create_dir_all(&engine).unwrap();
    let mine = dir.path().join("mine");
    std::fs::create_dir_all(mine.join("tmp")).unwrap();
    let entry = mine.join("tmp/keep");
    std::fs::write(&entry, "x").unwrap();
    clean_old_entries(
        dir.path(),
        &[
            ("LLMENV_STATE_DIR", engine.to_str().unwrap()),
            ("LLMENV_STATE_ROOT", mine.to_str().unwrap()),
        ],
    );
    assert!(
        entry.exists(),
        "clean deleted a file that llmenv does not own"
    );
}

/// A temp folder that cannot be used costs the shell only that variable.
#[test]
fn export_prints_the_other_variables_when_the_temp_folder_is_not_usable() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("tmp"), "a file where the folder goes").unwrap();
    let out = llmenv(dir.path(), &["export"], &[]);
    assert!(out.contains("export LLMENV_TMPDIR=''"), "{out}");
    assert!(out.contains("export LLMENV_ACTIVE_TAGS="), "{out}");
}

/// #1379: a render creates the folder that it writes into `settings.json`.
#[test]
fn a_render_writes_the_folder_into_settings_and_creates_it() {
    let out = tempfile::tempdir().unwrap();
    ClaudeCodeAdapter
        .materialize(&llmenv::merge::MergedManifest::default(), out.path())
        .unwrap();
    let raw = std::fs::read_to_string(out.path().join("settings.json")).unwrap();
    let settings: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert!(Path::new(settings["env"]["TMPDIR"].as_str().unwrap()).is_dir());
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
    let out = llmenv(dir.path(), &["export"], &[]);
    let tmp = out
        .lines()
        .find_map(|l| l.strip_prefix("export LLMENV_TMPDIR='")?.strip_suffix('\''))
        .map(std::path::PathBuf::from)
        .unwrap();
    assert_eq!(tmp, dir.path().join("tmp"));
    std::fs::write(
        dir.path().join("config.yaml"),
        "scope: {}\ntag:\n  extra: \"\"\ncache:\n  tmp_retention_hours: 0\n",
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
