//! The jobs that `run_locked` stops, and what it leaves behind.

#![expect(clippy::unwrap_used, reason = "test code")]

use super::*;

fn lock_of(dir: &Path, name: &str) -> PathBuf {
    beside(&dir.join(name))
}

/// A job that gets the lock after the first job finished the checkpoint does not run again.
#[test]
fn a_job_stops_when_its_checkpoint_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let checkpoint = dir.path().join("icm-store-2.json");
    let ran = std::cell::Cell::new(false);
    let result = run_locked(
        &beside(&checkpoint),
        JobKind::IcmStore,
        Some(&checkpoint),
        || {
            ran.set(true);
        },
    );
    assert!(result.unwrap().is_none());
    assert!(!ran.get());
}

/// A job with no checkpoint runs, because the lock alone decides.
#[test]
fn a_job_with_no_checkpoint_runs_under_the_lock() {
    let dir = tempfile::tempdir().unwrap();
    let lock = lock_of(dir.path(), "icm-store-3.json");
    let result = run_locked(&lock, JobKind::IcmStore, None, || 7);
    assert_eq!(result.unwrap(), Some(7));
}

/// A resume counts an attempt before it starts the job, and a job that stops on a held lock
/// gives it back, so a busy lock never makes a job give up.
#[test]
fn a_stopped_job_gives_back_its_resume_attempt() {
    use crate::hook_run::checkpoint::{self, Checkpoint};
    let dir = tempfile::tempdir().unwrap();
    let mut cp = Checkpoint::new(JobKind::IcmStore, serde_json::json!({}), None);
    cp.attempts = 2;
    let file = checkpoint::write(dir.path(), &cp).unwrap().unwrap();
    let _holder = take(&beside(&file), JobKind::IcmStore).unwrap().unwrap();

    run_locked(&beside(&file), JobKind::IcmStore, Some(&file), || ()).unwrap();

    assert_eq!(checkpoint::load(&file).unwrap().attempts, 1);
}

#[test]
fn a_first_run_that_stops_does_not_go_below_zero_attempts() {
    use crate::hook_run::checkpoint::{self, Checkpoint};
    let dir = tempfile::tempdir().unwrap();
    let cp = Checkpoint::new(JobKind::IcmStore, serde_json::json!({}), None);
    let file = checkpoint::write(dir.path(), &cp).unwrap().unwrap();
    let _holder = take(&beside(&file), JobKind::IcmStore).unwrap().unwrap();
    run_locked(&beside(&file), JobKind::IcmStore, Some(&file), || ()).unwrap();
    assert_eq!(checkpoint::load(&file).unwrap().attempts, 0);
}

/// A job that finds its checkpoint gone removes the lock file that its own `take` made again.
#[test]
fn a_job_that_stops_on_a_gone_checkpoint_removes_its_own_lock_file() {
    let dir = tempfile::tempdir().unwrap();
    let checkpoint = dir.path().join("icm-store-4.json");
    let lock = beside(&checkpoint);

    let result = run_locked(&lock, JobKind::IcmStore, Some(&checkpoint), || ());

    assert!(result.unwrap().is_none());
    assert!(!lock.exists(), "the lock file of the gone job stays");
}

/// A shared project lock is not the lock file beside the checkpoint, so the job leaves it, and
/// it touches no file beside the checkpoint.
#[test]
fn a_shared_lock_stays_when_the_checkpoint_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let checkpoint = dir.path().join("consolidation-5.json");
    let other = beside(&checkpoint);
    std::fs::write(&other, "").unwrap();
    let shared = dir.path().join("consolidation-project.lock");

    let result = run_locked(&shared, JobKind::Consolidation, Some(&checkpoint), || ());

    assert!(result.unwrap().is_none());
    assert!(shared.exists(), "the shared lock file stays");
    assert!(
        other.exists(),
        "the file beside the checkpoint is not this job's lock"
    );
}
