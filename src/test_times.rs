//! Test-only helpers that set the modification time of a file.
//!
//! `std::fs::set_times` is newer than the `rust-version` of this workspace, so these use `rustix`.

use rustix::fs::{AtFlags, CWD, Timespec, Timestamps, UTIME_OMIT, utimensat};
use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Set the modification time of `path`. A symlink is followed.
pub(crate) fn set_mtime(path: impl AsRef<Path>, at: SystemTime) -> io::Result<()> {
    set(path.as_ref(), at, AtFlags::empty())
}

/// Set the modification time of the symlink at `path` itself, not of its target.
pub(crate) fn set_link_mtime(path: impl AsRef<Path>, at: SystemTime) -> io::Result<()> {
    set(path.as_ref(), at, AtFlags::SYMLINK_NOFOLLOW)
}

fn set(path: &Path, at: SystemTime, flags: AtFlags) -> io::Result<()> {
    let since = at.duration_since(UNIX_EPOCH).map_err(io::Error::other)?;
    let times = Timestamps {
        last_access: Timespec {
            tv_sec: 0,
            tv_nsec: UTIME_OMIT,
        },
        last_modification: Timespec {
            tv_sec: since.as_secs().try_into().map_err(io::Error::other)?,
            tv_nsec: since.subsec_nanos().into(),
        },
    };
    Ok(utimensat(CWD, path, &times, flags)?)
}
