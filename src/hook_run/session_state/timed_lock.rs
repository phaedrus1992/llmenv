//! The lock that polls for a short time.

use std::fs::File;
use std::path::Path;

use super::{
    LOCK_POLL, LOCK_WAIT, LockTiming, OPEN_TRIES, not_taken, open_lock_file, refresh_lock_age,
    was_replaced,
};
use crate::util::bounded_lock::{LockWaitError, lock_exclusive_within};

/// [`lock_state_file_why`] with the poll count and wait time, whether or not the lock was taken.
///
/// # Errors
/// As [`lock_state_file_why`].
pub(crate) fn lock_state_file_timed(
    dir: &Path,
    key: &str,
    label: &str,
) -> (Result<File, String>, LockTiming) {
    lock_after_open(dir, key, label, |_| {})
}

/// [`lock_state_file_timed`] with a step after the lock, so a test can remove the file there.
fn lock_after_open(
    dir: &Path,
    key: &str,
    label: &str,
    mut after_open: impl FnMut(&Path),
) -> (Result<File, String>, LockTiming) {
    let mut timing = LockTiming::default();
    let start = std::time::Instant::now();
    let mut tries = 0;
    let (file, path, outcome) = loop {
        let (file, path) = match open_lock_file(dir, key, label) {
            Ok(opened) => opened,
            Err(why) => {
                // A later try follows a poll, so the trace keeps its wait time.
                if tries > 0 {
                    timing.wait_us = micros_since(start);
                }
                return not_taken(why, timing);
            }
        };
        let (polls, outcome) = lock_exclusive_within(&file, LOCK_WAIT, LOCK_POLL);
        timing.attempts = timing.attempts.saturating_add(polls);
        tries += 1;
        if outcome.is_ok() {
            after_open(&path);
            if was_replaced(&file, &path) {
                if tries < OPEN_TRIES {
                    continue;
                }
                let why = format!(
                    "llmenv: the {label} lock {} is removed as fast as it is taken. Fix: run \
                     `llmenv doctor` to check the state folder.",
                    path.display()
                );
                timing.wait_us = micros_since(start);
                return not_taken(why, timing);
            }
        }
        break (file, path, outcome);
    };
    timing.wait_us = micros_since(start);
    match outcome {
        Ok(()) => {
            // Without a fresh age, the orphan prune can remove this live lock.
            if let Err(why) = refresh_lock_age(&file, &path) {
                return not_taken(why, timing);
            }
            (Ok(file), timing)
        }
        Err(LockWaitError::Io(e)) => {
            let why = format!(
                "cannot lock {}: {e}. Fix: check the permissions of that file and its folder.",
                path.display()
            );
            not_taken(why, timing)
        }
        Err(LockWaitError::StillHeld) => {
            let why = format!(
                "llmenv: the {label} lock {} stays held by another hook of this session, so this \
                 hook used its fallback. Fix: wait for that hook to finish, or end the session \
                 that holds it.",
                path.display()
            );
            not_taken(why, timing)
        }
    }
}

fn micros_since(start: std::time::Instant) -> u64 {
    u64::try_from(start.elapsed().as_micros()).unwrap_or(u64::MAX)
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;

    #[test]
    fn a_lock_file_removed_on_each_try_is_not_taken() {
        let dir = tempfile::tempdir().unwrap();
        let mut opens = 0;

        let (lock, timing) = lock_after_open(dir.path(), "key", "test", |path| {
            opens += 1;
            std::thread::sleep(std::time::Duration::from_millis(1));
            std::fs::remove_file(path).unwrap();
        });

        assert!(lock.is_err());
        assert!(timing.wait_us >= 1000, "{timing:?}");
        assert_eq!(opens, OPEN_TRIES);
    }

    #[test]
    fn a_first_open_that_fails_reports_no_wait_time() {
        let file = tempfile::NamedTempFile::new().unwrap();

        let (lock, timing) = lock_after_open(file.path(), "key", "test", |_| {});

        assert!(lock.is_err());
        assert_eq!(timing, LockTiming::default());
    }

    #[test]
    fn a_later_open_that_fails_keeps_the_wait_time() {
        let dir = tempfile::tempdir().unwrap();

        let (lock, timing) = lock_after_open(dir.path(), "key", "test", |path| {
            std::thread::sleep(std::time::Duration::from_millis(1));
            std::fs::remove_file(path).unwrap();
            // A folder at the lock path makes the next open fail.
            std::fs::create_dir(path).unwrap();
        });

        assert!(lock.is_err());
        assert!(timing.wait_us >= 1000, "{timing:?}");
    }
}
