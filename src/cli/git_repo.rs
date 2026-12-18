//! Whether a directory is inside a git repository.

use std::path::Path;

use anyhow::Context;

use crate::git;

/// Whether `dir` is inside a git repository.
///
/// # Errors
/// git cannot start, or `git rev-parse` fails for a reason other than "not a git repository",
/// such as dubious ownership. That failure must not read as "no repo" (#2710).
pub(super) fn is_git_repo(dir: &Path) -> anyhow::Result<bool> {
    let output = git::local_query(dir, &["rev-parse", "--git-dir"])
        .with_context(|| format!("failed to run git in {}", dir.display()))?;
    if output.status.success() {
        return Ok(true);
    }
    if git::is_outside_repo(
        output.status.code(),
        &String::from_utf8_lossy(&output.stderr),
    ) {
        return Ok(false);
    }
    anyhow::bail!(
        "git could not check {}: {}",
        dir.display(),
        git::git_failure_detail(&output.stderr, &output.stdout, output.status)
    )
}

/// The URL of `remote.origin` in the repository at `dir`.
///
/// # Errors
/// git cannot start, no remote is set, or git fails for another reason.
pub(super) fn check_git_remote(dir: &Path) -> anyhow::Result<String> {
    let output = git::secure_git()
        .args(["config", "--get", "remote.origin.url"])
        .current_dir(dir)
        .output()
        .context("failed to get git remote")?;

    if !output.status.success() {
        // `git config --get` exits 1 when the key is unset. Any other exit is a git failure, and
        // it must not read as "no remote" (#2710).
        if output.status.code() == Some(1) {
            anyhow::bail!("no remote configured");
        }
        anyhow::bail!(
            "git could not read the remote: {}",
            git::git_failure_detail(&output.stderr, &output.stdout, output.status)
        );
    }

    let remote = String::from_utf8(output.stdout)?.trim().to_string();
    Ok(remote)
}
