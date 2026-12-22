//! Test-only helpers that set the modification time of a file.

use std::fs::{FileTimes, set_times, set_times_nofollow};
use std::io;
use std::path::Path;
use std::time::SystemTime;

/// Set the modification time of `path`. A symlink is followed.
pub(crate) fn set_mtime(path: impl AsRef<Path>, at: SystemTime) -> io::Result<()> {
    set_times(path, FileTimes::new().set_modified(at))
}

/// Set the modification time of the symlink at `path` itself, not of its target.
pub(crate) fn set_link_mtime(path: impl AsRef<Path>, at: SystemTime) -> io::Result<()> {
    set_times_nofollow(path, FileTimes::new().set_modified(at))
}
