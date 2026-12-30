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
