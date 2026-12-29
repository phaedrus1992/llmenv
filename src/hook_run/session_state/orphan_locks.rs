//! The removal of old lock files that have no state file.

use std::path::Path;
use std::time::Duration;

use super::{
    AgeSource, entry_is_absent, file_age, is_stale, note_prune_failure, prune_failed_notice,
    read_dir_logged, removal_error_to_log,
};

/// Remove `.lock` files in `dir` older than `max_age_days` whose `.json` is gone. A session in its
/// first update holds a lock with no `.json` yet; removing that lock would let a second writer
/// lock a new file and lose an update, so only old locks go.
pub(crate) fn prune_orphan_locks(dir: &Path, max_age_days: u64) {
    prune_orphan_locks_with(dir, max_age_days, AgeSource::MtimeOrCtime);
}

/// [`prune_orphan_locks`] with the age source given (#3275).
pub(super) fn prune_orphan_locks_with(dir: &Path, max_age_days: u64, source: AgeSource) {
    let Some(entries) = read_dir_logged(dir, "stale lock pruning") else {
        return;
    };
    let max_age = Duration::from_secs(max_age_days.saturating_mul(86_400));
    // One notice for the pass, not one for each lock (#4226).
    let mut failures = crate::agent_notice::Batch::new(prune_failed_notice);
    for entry in entries {
        let path = match entry {
            Ok(entry) => entry.path(),
            Err(e) => {
                note_prune_failure(
                    &mut failures,
                    "cannot read an entry of the lock folder",
                    dir,
                    &e,
                );
                continue;
            }
        };
        if path.extension().and_then(|e| e.to_str()) != Some("lock") {
            continue;
        }
        // A lock whose age cannot be read is kept, and the cause is logged (#2858).
        let stale = match file_age(&path, source) {
            Ok(age) => age.is_some_and(|age| is_stale(age, max_age)),
            Err(e) => {
                note_prune_failure(&mut failures, "cannot read the age of the lock", &path, &e);
                false
            }
        };
        if stale && entry_is_absent(&path.with_extension("json"), &mut failures) {
            remove_unheld(&path, &mut failures);
        }
    }
}

/// Remove the lock file at `path` while this process holds its lock, so a holder keeps its file.
fn remove_unheld(path: &Path, failures: &mut crate::agent_notice::Batch) {
    // An entry that is not a file has no holder, and cannot be opened as a lock.
    let _held = if crate::hook_run::job_lock::no_holder(path) {
        None
    } else {
        let mut options = std::fs::OpenOptions::new();
        options.write(true);
        match crate::paths::refuse_symlink(&mut options).open(path) {
            Ok(file) => match file.try_lock() {
                Ok(()) => Some(file),
                Err(std::fs::TryLockError::WouldBlock) => return,
                Err(std::fs::TryLockError::Error(e)) => {
                    note_prune_failure(failures, "cannot lock the stale lock", path, &e);
                    return;
                }
            },
            Err(e) => {
                note_prune_failure(failures, "cannot open the stale lock", path, &e);
                return;
            }
        }
    };
    if let Some(e) = removal_error_to_log(std::fs::remove_file(path)) {
        note_prune_failure(failures, "cannot remove the stale lock", path, &e);
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;

    #[test]
    fn a_held_lock_survives_the_prune_however_old_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let lock = dir.path().join("session.lock");
        let held = std::fs::File::create(&lock).unwrap();
        held.lock().unwrap();
        held.set_modified(std::time::UNIX_EPOCH).unwrap();

        prune_orphan_locks_with(dir.path(), 1, AgeSource::MtimeOnly);
        assert!(lock.exists(), "the holder keeps its file");

        drop(held);
        prune_orphan_locks_with(dir.path(), 1, AgeSource::MtimeOnly);
        assert!(!lock.exists());
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod open_tests {
    use super::super::try_lock_after_open;

    #[test]
    fn a_state_lock_removed_before_the_lock_is_opened_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("drain.lock");
        let mut opens = 0;

        let held = try_lock_after_open(dir.path(), "drain", "test", || {
            opens += 1;
            if opens == 1 {
                std::fs::remove_file(&path).unwrap();
            }
        })
        .unwrap();

        assert!(held.is_some());
        assert_eq!(opens, 2);
        assert!(path.exists(), "the held file has the name that others open");
    }
}
