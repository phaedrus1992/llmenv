//! The lock of one job file. A change and a removal of a job file both take it, so a change that
//! started first cannot write a finished job back (#4646).

use std::fs::{File, TryLockError};
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::Context as _;

/// A change of a job file takes milliseconds, so a holder this old is suspended. A hook must not
/// wait for it.
const LOCK_LIMIT: Duration = Duration::from_secs(5);

fn lock_within(file: &File, limit: Duration) -> anyhow::Result<()> {
    let start = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(()),
            Err(TryLockError::WouldBlock) if start.elapsed() < limit => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(TryLockError::WouldBlock) => anyhow::bail!(
                "another process holds it for more than {} s. Fix: end that process.",
                limit.as_secs()
            ),
            Err(TryLockError::Error(e)) => return Err(e.into()),
        }
    }
}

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
        lock_within(&file, LOCK_LIMIT)
            .with_context(|| format!("cannot lock the job file {}", path.display()))?;
        // A writer replaces the file by a rename, so the lock can be on the old one.
        let (open, named) = (file.metadata()?, std::fs::symlink_metadata(path));
        if named.is_ok_and(|named| (named.dev(), named.ino()) == (open.dev(), open.ino())) {
            return action();
        }
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;

    #[test]
    fn a_lock_that_stays_held_is_an_error_after_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("job.json");
        let held = File::create(&path).unwrap();
        held.lock().unwrap();
        let waiter = File::open(&path).unwrap();

        let err = lock_within(&waiter, Duration::from_millis(30)).unwrap_err();

        assert!(err.to_string().contains("Fix:"), "{err}");
        drop(held);
        lock_within(&waiter, Duration::from_millis(30)).unwrap();
    }
}
