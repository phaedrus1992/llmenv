pub(crate) mod bounded;
pub(crate) mod dirfd;

pub use llmenv_paths::{
    config_dir, config_path, create_dir_owner_only, create_dir_owner_only_refusing_unreadable,
    cwd_under_prefix, default_state_dir, expand_tilde, has_parent_component, is_executable,
    is_unsafe_join_target, is_valid_short_name, read_dir_optional, resolve_user_link, state_dir,
    write_owner_only, write_owner_only_atomic, write_owner_only_atomic_unsynced,
    write_owner_only_executable, write_owner_only_like, write_user_file_atomic,
};

/// Folders and files that a tool writes beside the files of a skill. A copy or a walk of a skill
/// folder leaves them out at every depth, so no adapter cache holds them, the owned set does not
/// count them, and the cache key does not change when a tool rewrites them (#4198).
const TOOL_OUTPUT_NAMES: [&str; 7] = [
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".hypothesis",
    ".coverage",
    ".tmp",
];

/// Whether `name` is the exact, case-sensitive name of a tool output entry. A name that is not
/// UTF-8 is not one.
pub(crate) fn is_tool_output_name(name: &std::ffi::OsStr) -> bool {
    name.to_str()
        .is_some_and(|name| TOOL_OUTPUT_NAMES.contains(&name))
}

/// Makes an open refuse a symlink at the final path component (#2599).
/// A name check before the open is not enough: a symlink swapped in after the check is followed,
/// and the write then lands on the symlink's target.
#[cfg(unix)]
pub(crate) fn refuse_symlink(opts: &mut std::fs::OpenOptions) -> &mut std::fs::OpenOptions {
    use std::os::unix::fs::OpenOptionsExt as _;
    opts.custom_flags(rustix::fs::OFlags::NOFOLLOW.bits().cast_signed())
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::refuse_symlink;

    #[test]
    fn refuse_symlink_refuses_a_symlink_and_opens_a_plain_file() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        std::fs::write(&target, b"").unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true);
        assert!(refuse_symlink(&mut opts).open(&link).is_err());
        assert!(refuse_symlink(&mut opts).open(&target).is_ok());
    }
}

/// Non-unix targets have no `O_NOFOLLOW`; the name check remains the only guard there.
#[cfg(not(unix))]
pub(crate) fn refuse_symlink(opts: &mut std::fs::OpenOptions) -> &mut std::fs::OpenOptions {
    opts
}

/// Create `path` for writing, truncating it, and refuse a symlink at `path` (#2686). A file at a
/// fixed name in a directory the user writes to would otherwise take its write through a link.
///
/// # Errors
/// `path` is a symlink, or the open fails.
pub(crate) fn create_refusing_symlink(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    refuse_symlink(
        std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true),
    )
    .open(path)
}

/// File name of the SessionEnd dedup snapshot of `hook_run`. `memory diff` keeps its own
/// snapshot, so it cannot overwrite this one (#3421).
pub(crate) const HOOK_STORE_CHUNK: &str = "hook_store_chunk";

/// Keeps a readable directory entry. An unreadable one is logged with its directory and
/// `purpose`, then skipped, so the loss is visible (#2718).
pub(crate) fn readable_entry(
    dir: &std::path::Path,
    purpose: &str,
    entry: std::io::Result<std::fs::DirEntry>,
) -> Option<std::fs::DirEntry> {
    entry
        .inspect_err(|e| {
            tracing::error!(
                error = %e,
                dir = %dir.display(),
                "cannot read a directory entry for {purpose}"
            );
        })
        .ok()
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::expect_fun_call)]
mod readable_entry_tests {
    use super::readable_entry;

    #[test]
    fn an_unreadable_entry_is_dropped_and_a_readable_one_is_kept() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir(dir.path().join("a")).expect("create entry");
        let entry = std::fs::read_dir(dir.path())
            .expect("read dir")
            .next()
            .expect("one entry");
        assert!(readable_entry(dir.path(), "test", entry).is_some());
        let err = Err(std::io::Error::other("boom"));
        assert!(readable_entry(dir.path(), "test", err).is_none());
    }
}
