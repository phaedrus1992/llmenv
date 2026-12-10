#![expect(clippy::unwrap_used, reason = "test scaffolding")]
#![expect(clippy::expect_used, reason = "test scaffolding")]

use predicates::prelude::*;
use std::fs;
use std::path::Path;
use std::time::Duration;
use tempfile::TempDir;

use crate::support::isolated_llmenv_cmd as llmenv_cmd;

const TIMEOUT: Duration = Duration::from_secs(10);

/// Assert the standard set of files created by `llmenv setup --no-launch`.
///
/// Mirrors the assertions in `src/cli/setup.rs::test_setup_no_launch_creates_files`.
fn assert_setup_files(config_dir: &Path) {
    assert!(
        config_dir.join("config.yaml").is_file(),
        "config.yaml should exist"
    );
    assert!(
        config_dir.join("AGENTS.md").is_file(),
        "AGENTS.md should exist"
    );
    assert!(
        config_dir.join(".llmenv-setup-state.json").is_file(),
        ".llmenv-setup-state.json should exist"
    );
    assert!(
        config_dir
            .join("bundles/base/skills/setup-llmenv/SKILL.md")
            .is_file(),
        "SKILL.md should exist"
    );
}

/// Basic `llmenv setup --no-launch` in an empty temp dir.
#[test]
fn setup_no_launch_creates_config() {
    let dir = TempDir::new().unwrap();
    llmenv_cmd(dir.path())
        .arg("setup")
        .arg("--no-launch")
        .timeout(TIMEOUT)
        .assert()
        .success();
    assert_setup_files(dir.path());
}

// #1196 (found during review): `run_init`'s config dir got hardened but its
// twin in `run_setup` did not — same bare create_dir_all, same TOCTOU window
// before write_owner_only_atomic's later self-heal happens to close it.
#[cfg(unix)]
#[test]
fn setup_no_launch_creates_config_dir_owner_only() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new().unwrap();
    let config_dir = dir.path().join("fresh-config");
    llmenv_cmd(&config_dir)
        .arg("setup")
        .arg("--no-launch")
        .timeout(TIMEOUT)
        .assert()
        .success();

    let mode = fs::metadata(&config_dir)
        .expect("stat config dir")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o700, "config dir must be owner-only, got {mode:o}");
}

/// `[PATH]` positional arg overrides the config dir without needing `LLMENV_CONFIG_DIR`.
#[test]
fn setup_custom_path() {
    let dir = TempDir::new().unwrap();
    // Isolation anchored on a *different* dir than the positional target, so
    // the assertion still proves the positional arg wins over the env var.
    let elsewhere = TempDir::new().unwrap();
    llmenv_cmd(elsewhere.path())
        .arg("setup")
        .arg(dir.path().to_str().unwrap())
        .arg("--no-launch")
        .timeout(TIMEOUT)
        .assert()
        .success();
    assert_setup_files(dir.path());
}

/// `--repo` sets the marketplace without network access.
#[test]
fn setup_repo_flag_non_interactive() {
    let dir = TempDir::new().unwrap();
    let repo_url = "https://example.com/user/llmenv-config.git";
    llmenv_cmd(dir.path())
        .arg("setup")
        .arg("--repo")
        .arg(repo_url)
        .arg("--no-launch")
        .timeout(TIMEOUT)
        .assert()
        .success();
    assert_setup_files(dir.path());
    let config = fs::read_to_string(dir.path().join("config.yaml"))
        .expect("config.yaml should exist after setup");
    assert!(
        config.contains(repo_url),
        "repo URL should appear in generated config"
    );
}

/// Rescan on an existing setup exits 0 and does not overwrite files.
#[test]
fn setup_rescan_on_existing() {
    let dir = TempDir::new().unwrap();

    // First run a full setup
    llmenv_cmd(dir.path())
        .arg("setup")
        .arg("--no-launch")
        .timeout(TIMEOUT)
        .assert()
        .success();

    let config_original =
        fs::read_to_string(dir.path().join("config.yaml")).expect("config.yaml should exist");
    let agents_original =
        fs::read_to_string(dir.path().join("AGENTS.md")).expect("AGENTS.md should exist");

    // Now run rescan
    llmenv_cmd(dir.path())
        .arg("setup")
        .arg("--rescan")
        .arg("--no-launch")
        .timeout(TIMEOUT)
        .assert()
        .success();

    // Files should be unchanged
    let config_after =
        fs::read_to_string(dir.path().join("config.yaml")).expect("config.yaml should still exist");
    let agents_after =
        fs::read_to_string(dir.path().join("AGENTS.md")).expect("AGENTS.md should still exist");
    assert_eq!(
        config_after, config_original,
        "config.yaml should not be modified by rescan"
    );
    assert_eq!(
        agents_after, agents_original,
        "AGENTS.md should not be modified by rescan"
    );
}

/// Rescan on an empty dir fails with a clear error message.
#[test]
fn setup_rescan_on_empty_dir() {
    let dir = TempDir::new().unwrap();
    llmenv_cmd(dir.path())
        .arg("setup")
        .arg("--rescan")
        .arg("--no-launch")
        .timeout(TIMEOUT)
        .assert()
        .failure()
        .stderr(predicate::str::contains("Run `llmenv setup` first"));
}

/// A missing `LLMENV_CONFIG_DIR` must fail with an error and must not panic.
#[test]
fn setup_missing_config_dir() {
    let missing = Path::new("/nonexistent-llmenv-test-path-12345-test");

    let assert = llmenv_cmd(missing)
        .arg("setup")
        .arg("--no-launch")
        .timeout(TIMEOUT)
        .assert()
        .failure();
    let output = assert.get_output();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("panicked"),
        "setup should not panic when config dir is missing (status={:?}): {stderr}",
        output.status.code()
    );
}

/// Running `llmenv setup` without `--no-launch` and without a TTY
/// should not hang and should not panic.
#[test]
fn setup_non_interactive_no_flags() {
    let dir = TempDir::new().unwrap();

    let mut cmd = llmenv_cmd(dir.path());
    cmd.arg("setup").write_stdin("").timeout(TIMEOUT);

    let assert = cmd.assert();
    let output = assert.get_output();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("panicked"),
        "setup should not panic in non-interactive mode (status={:?}): {stderr}",
        output.status.code()
    );
    // The wizard stops before it writes anything, and names the fix.
    assert!(
        stderr.contains("needs a terminal") && stderr.contains("--no-launch"),
        "{stderr}"
    );
    assert!(
        !dir.path().join("config.yaml").exists(),
        "nothing is written"
    );
}

/// `--apply` asks the user for each gated entry, so it refuses to run with no terminal, which
/// is the state of an agent's shell (#2788).
#[test]
fn setup_apply_refuses_without_a_terminal() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("config.yaml"), "bundle: []\n").unwrap();
    let plan = dir.path().join("plan.yaml");
    fs::write(&plan, "bundles: [{name: x, when: [t]}]\n").unwrap();
    llmenv_cmd(dir.path())
        .arg("setup")
        .arg("--apply")
        .arg(&plan)
        .timeout(TIMEOUT)
        .assert()
        .failure()
        .stderr(predicate::str::contains("needs a terminal"))
        .stderr(predicate::str::contains("yourself in a terminal"));
    assert!(!dir.path().join("bundles/x").exists());
}

/// A second `--no-launch` run cannot ask, so it takes the merge: it keeps config.yaml and
/// refreshes the skill (#2789).
#[test]
fn setup_no_launch_on_an_existing_config_merges_and_keeps_it() {
    let dir = TempDir::new().unwrap();
    llmenv_cmd(dir.path())
        .arg("setup")
        .arg("--no-launch")
        .timeout(TIMEOUT)
        .assert()
        .success();
    let path = dir.path().join("config.yaml");
    fs::write(
        &path,
        format!("# my edit\n{}", fs::read_to_string(&path).unwrap()),
    )
    .unwrap();
    let edited = fs::read_to_string(&path).unwrap();
    llmenv_cmd(dir.path())
        .arg("setup")
        .arg("--no-launch")
        .timeout(TIMEOUT)
        .assert()
        .success()
        .stderr(predicate::str::contains("Config files were not modified"));
    assert_eq!(fs::read_to_string(&path).unwrap(), edited);
}
