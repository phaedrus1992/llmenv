//! The lock of one job file. A change and a removal of a job file both take it, so a change that
//! started first cannot write a finished job back (#4646).

use std::fs::File;
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;

use anyhow::Context as _;

/// Run `action` while this process holds the lock of the job file at `path`. `action` must not
/// change or remove the same job file through this function again, which would wait for itself.
///
/// # Errors
/// The lock cannot be taken, or `action` fails.
pub(super) fn locked<T>(
    path: &Path,
    action: impl FnOnce() -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    loop {
        // Only a regular file that can be read has a writer to wait for.
        let regular = path.symlink_metadata().is_ok_and(|m| m.is_file());
        let Some(file) = regular.then(|| File::open(path).ok()).flatten() else {
            return action();
        };
        file.lock()
            .with_context(|| format!("cannot lock the job file {}", path.display()))?;
        // A writer replaces the file by a rename, so the lock can be on the old one.
        let (open, named) = (file.metadata()?, std::fs::symlink_metadata(path));
        if named.is_ok_and(|named| (named.dev(), named.ino()) == (open.dev(), open.ino())) {
            return action();
        }
    }
}
