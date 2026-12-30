//! The git calls of a pin sync.

use std::path::Path;

use anyhow::Result;

use crate::plugins::cache;

/// The two git calls of a pin sync, so that a test can replace them.
pub(crate) trait PinGit {
    /// The output of `git ls-remote --tags` for `url`.
    fn tags(&self, url: &str) -> Result<String>;
    /// Puts the files of `commit` of `url` into the empty folder `dest`.
    fn fetch(&self, url: &str, commit: &str, dest: &Path) -> Result<()>;
}

pub(super) struct SystemPinGit;

impl PinGit for SystemPinGit {
    fn tags(&self, url: &str) -> Result<String> {
        cache::ls_remote_tags(url)
    }
    fn fetch(&self, url: &str, commit: &str, dest: &Path) -> Result<()> {
        cache::git_clone_commit(url, commit, dest, url)
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    #[test]
    fn the_system_git_lists_the_tags_and_fetches_one_commit() {
        let origin = tempfile::tempdir().unwrap();
        git(origin.path(), &["init", "--quiet"]);
        std::fs::write(origin.path().join("plugin.json"), "{}").unwrap();
        git(origin.path(), &["add", "."]);
        git(origin.path(), &["commit", "--quiet", "-m", "one"]);
        git(origin.path(), &["tag", "tool--v1.0.0"]);
        let commit = git(origin.path(), &["rev-parse", "HEAD"]);
        let url = format!("file://{}", origin.path().display());

        let tags = SystemPinGit.tags(&url).unwrap();
        assert!(tags.contains("refs/tags/tool--v1.0.0"), "{tags}");
        let dest = tempfile::tempdir().unwrap();
        SystemPinGit.fetch(&url, &commit, dest.path()).unwrap();
        assert!(dest.path().join("plugin.json").is_file());
    }
}
