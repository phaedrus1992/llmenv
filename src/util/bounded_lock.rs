//! One bounded wait for an exclusive file lock. The task store, the session state, and the log
//! rotation each give up after a short time, because a hook must not stall the agent.

use std::fs::{File, TryLockError};
use std::time::{Duration, Instant};

/// Why a bounded lock wait did not take the lock.
#[derive(Debug)]
pub(crate) enum LockWaitError {
    /// Another holder kept the lock for the whole wait.
    StillHeld,
    /// The lock call itself failed.
    Io(std::io::Error),
}

/// Try to take the exclusive lock on `file` every `poll` until `wait` has passed. Returns the
/// number of tries together with the result, so a caller can report how long it polled.
pub(crate) fn lock_exclusive_within(
    file: &File,
    wait: Duration,
    poll: Duration,
) -> (u32, Result<(), LockWaitError>) {
    let deadline = Instant::now() + wait;
    let mut tries = 0u32;
    loop {
        tries = tries.saturating_add(1);
        match file.try_lock() {
            Ok(()) => return (tries, Ok(())),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(poll);
            }
            Err(TryLockError::WouldBlock) => return (tries, Err(LockWaitError::StillHeld)),
            Err(TryLockError::Error(e)) => return (tries, Err(LockWaitError::Io(e))),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn lock_file() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.lock");
        (dir, path)
    }

    fn open(path: &std::path::Path) -> File {
        File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)
            .unwrap()
    }

    #[test]
    fn a_free_lock_is_taken_on_the_first_try() {
        let (_dir, path) = lock_file();
        let (tries, result) = lock_exclusive_within(
            &open(&path),
            Duration::from_millis(50),
            Duration::from_millis(5),
        );
        assert!(result.is_ok());
        assert_eq!(tries, 1);
    }

    #[test]
    fn a_held_lock_gives_up_after_the_wait_and_counts_its_tries() {
        let (_dir, path) = lock_file();
        let holder = open(&path);
        holder.lock().unwrap();
        let (tries, result) = lock_exclusive_within(
            &open(&path),
            Duration::from_millis(60),
            Duration::from_millis(10),
        );
        assert!(
            matches!(result, Err(LockWaitError::StillHeld)),
            "{result:?}"
        );
        assert!(tries > 1, "polled only {tries} time(s)");
    }

    #[test]
    fn a_lock_freed_during_the_wait_is_taken() {
        let (_dir, path) = lock_file();
        let holder = open(&path);
        holder.lock().unwrap();
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(40));
            drop(holder);
        });
        let (tries, result) = lock_exclusive_within(
            &open(&path),
            Duration::from_secs(5),
            Duration::from_millis(5),
        );
        release.join().unwrap();
        assert!(result.is_ok(), "{result:?}");
        assert!(tries > 1);
    }
}
