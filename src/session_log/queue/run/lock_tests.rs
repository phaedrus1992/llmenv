//! A job is sent from the checkpoint that the run reads under the job lock.

use std::collections::{HashSet, VecDeque};

use super::super::corrupt::CorruptJobs;
use super::super::tests::queue_at_with_id;
use super::{Drained, NotLocked, Run, Step, why_not_locked};
use crate::hook_run::checkpoint::{self, JobKind};
use crate::hook_run::job_lock;

/// A run over `dir` with the record call of a test.
fn new_run<'a>(
    dir: &'a std::path::Path,
    record: &'a mut dyn FnMut(
        &checkpoint::Checkpoint,
        crate::session_log::detached::RecordPayload,
    ) -> Result<(), crate::session_log::Failure>,
) -> Run<'a> {
    Run {
        state_dir: dir,
        record,
        exists: |path| path.try_exists(),
        queue: VecDeque::new(),
        seen: HashSet::new(),
        dropped: checkpoint::DroppedJobs::new(),
        corrupt: CorruptJobs::new(),
        done: Drained::default(),
    }
}

#[test]
fn a_job_file_that_cannot_be_checked_is_not_reported_as_held() {
    let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);

    assert!(matches!(why_not_locked(Ok(false)), NotLocked::Finished));
    assert!(matches!(why_not_locked(Ok(true)), NotLocked::Held));
    assert!(matches!(why_not_locked(Err(denied)), NotLocked::Unknown(_)));
}

#[test]
fn the_record_gets_the_attempts_that_a_record_child_wrote_before_the_lock() {
    let dir = tempfile::tempdir().unwrap();
    let job = queue_at_with_id(dir.path(), "2026-12-04T04:00:01Z", "id-1");
    let held = job_lock::take_unfinished(&job, JobKind::SessionLogRecord)
        .unwrap()
        .unwrap();
    // A record child of the same job failed after the listing, and counted an attempt.
    checkpoint::update(&job, |j| j.attempts = 2).unwrap();
    let mut sent = None;
    let mut record = |checkpoint: &checkpoint::Checkpoint, _payload| {
        sent = Some(checkpoint.attempts);
        Ok(())
    };
    let mut run = new_run(dir.path(), &mut record);

    assert!(run.send(&job, held).is_ok());

    assert_eq!(sent, Some(2));
}

#[test]
fn a_job_file_that_no_longer_reads_under_the_lock_is_settled_as_unreadable() {
    let dir = tempfile::tempdir().unwrap();
    let job = queue_at_with_id(dir.path(), "2026-12-04T04:00:01Z", "id-2");
    let held = job_lock::take_unfinished(&job, JobKind::SessionLogRecord)
        .unwrap()
        .unwrap();
    // The file changed after the first read of the run, and it does not parse now.
    std::fs::write(&job, "not json").unwrap();
    let mut recorded = false;
    let mut record = |_checkpoint: &checkpoint::Checkpoint, _payload| {
        recorded = true;
        Ok(())
    };
    let mut run = new_run(dir.path(), &mut record);

    assert!(run.send(&job, held).is_ok());

    assert_eq!(run.done.unreadable.removed, 1);
    assert!(!job.exists());
    assert!(!recorded);
    assert!(
        !job_lock::beside(&job).exists(),
        "the lock file goes with the job file"
    );
}

#[test]
fn a_job_whose_lock_cannot_be_taken_stays_queued_and_the_jobs_behind_it_run() {
    let dir = tempfile::tempdir().unwrap();
    let broken = queue_at_with_id(dir.path(), "2026-12-04T04:00:01Z", "id-4");
    let good = queue_at_with_id(dir.path(), "2026-12-04T04:00:02Z", "id-5");
    // A folder in place of the lock file cannot be opened as a lock.
    std::fs::create_dir(job_lock::beside(&broken)).unwrap();
    let mut record = |_checkpoint: &checkpoint::Checkpoint, _payload| Ok(());

    let done = super::super::drain_reporting(
        dir.path(),
        super::super::MAX_DRAIN_PER_RUN,
        &mut record,
        &mut || {},
        &mut |_| {},
    )
    .map_err(|stopped| stopped.failure.error)
    .unwrap();

    assert_eq!(done.lock_faults, 1);
    let notices = crate::agent_notice::current().unwrap_or_default();
    assert!(notices.contains("lock file cannot be checked"), "{notices}");
    crate::agent_notice::forget_containing("lock file cannot be checked");
    assert_eq!(done.recorded, 1);
    assert!(broken.exists(), "the job with the broken lock stays queued");
    assert!(!good.exists(), "the job behind it is recorded");
}

/// A lock file that an earlier record child left beside a job.
fn lock_beside(job: &std::path::Path) -> std::path::PathBuf {
    let lock = job_lock::beside(job);
    std::fs::write(&lock, "").unwrap();
    lock
}

fn drain_all(dir: &std::path::Path) {
    let mut record = |_checkpoint: &checkpoint::Checkpoint, _payload| Ok(());
    super::super::drain_with(
        dir,
        super::super::MAX_DRAIN_PER_RUN,
        &mut record,
        &mut || {},
    )
    .unwrap();
}

#[test]
fn a_job_that_cannot_run_leaves_no_lock_file() {
    let dir = tempfile::tempdir().unwrap();
    let job = queue_at_with_id(dir.path(), "2026-12-04T04:00:01Z", "id-3");
    let lock = lock_beside(&job);
    checkpoint::update(&job, |j| {
        j.cwd = Some("/no/such/folder-for-the-drain".to_string())
    })
    .unwrap();

    drain_all(dir.path());

    assert!(!job.exists(), "the job that cannot run is removed");
    assert!(!lock.exists(), "its lock file goes with it");
}

#[test]
fn a_job_file_with_bad_content_leaves_no_lock_file() {
    let dir = tempfile::tempdir().unwrap();
    let job = queue_at_with_id(dir.path(), "2026-12-04T04:00:01Z", "id-4");
    let lock = lock_beside(&job);
    // The file read well at the listing, and it does not parse when the run reads it.
    std::fs::write(&job, "not json").unwrap();
    let mut record = |_checkpoint: &checkpoint::Checkpoint, _payload| Ok(());
    let mut run = new_run(dir.path(), &mut record);

    run.unreadable(&job);

    assert!(!job.exists(), "the bad job file is removed");
    assert!(!lock.exists(), "its lock file goes with it");
}

#[test]
fn the_listing_of_the_queue_removes_the_lock_file_of_a_bad_job_file() {
    let dir = tempfile::tempdir().unwrap();
    let job = queue_at_with_id(dir.path(), "2026-12-04T04:00:01Z", "id-5");
    let lock = lock_beside(&job);
    std::fs::write(&job, "not json").unwrap();

    let scan = super::super::pending::pending_counted(dir.path()).unwrap();

    assert_eq!(scan.files.removed, 1);
    assert!(!job.exists() && !lock.exists());
}

#[test]
fn the_log_gives_the_cause_of_the_read_that_decided() {
    let dir = tempfile::tempdir().unwrap();
    let job = queue_at_with_id(dir.path(), "2026-12-04T04:00:01Z", "id-6");
    std::fs::write(&job, "not json").unwrap();
    let mut record = |_checkpoint: &checkpoint::Checkpoint, _payload| Ok(());
    let mut run = new_run(dir.path(), &mut record);

    let cause = format!("{:#}", checkpoint::load(&job).unwrap_err());
    let logs = crate::test_log_capture::capture_logs(|| {
        run.unreadable(&job);
    });

    let removed = logs
        .lines()
        .find(|line| line.contains("bad content was removed"));
    assert!(
        removed.is_some_and(|line| line.contains(&cause)),
        "the error of the second read is the reason ({cause}): {logs}"
    );
}

#[test]
fn a_recorded_job_leaves_neither_its_job_file_nor_its_lock_file() {
    let dir = tempfile::tempdir().unwrap();
    let job = queue_at_with_id(dir.path(), "2026-12-04T04:00:01Z", "id-7");
    let held = job_lock::take_unfinished(&job, JobKind::SessionLogRecord)
        .unwrap()
        .unwrap();
    let lock = job_lock::beside(&job);
    assert!(lock.exists(), "the held lock has a file");
    let mut record = |_checkpoint: &checkpoint::Checkpoint, _payload| Ok(());
    let mut run = new_run(dir.path(), &mut record);

    assert!(run.send(&job, held).is_ok());

    assert_eq!(run.done.recorded, 1);
    assert!(!job.exists() && !lock.exists());
}

#[test]
fn a_job_that_cannot_run_stays_while_a_record_child_holds_it() {
    let dir = tempfile::tempdir().unwrap();
    let job = queue_at_with_id(dir.path(), "2026-12-04T04:00:01Z", "id-6");
    checkpoint::update(&job, |j| j.cwd = Some("/llmenv-4641-gone".into())).unwrap();
    let _child = job_lock::take_unfinished(&job, JobKind::SessionLogRecord)
        .unwrap()
        .unwrap();
    let mut record = |_checkpoint: &checkpoint::Checkpoint, _payload| Ok(());
    let mut run = new_run(dir.path(), &mut record);

    assert!(run.step().is_ok());

    assert!(job.exists(), "the record child keeps its job file");
    assert_eq!((run.done.held, run.done.removed), (1, 0));
}

#[test]
fn a_link_to_no_file_is_removed_from_the_queue() {
    let dir = tempfile::tempdir().unwrap();
    let job = queue_at_with_id(dir.path(), "2026-12-04T04:00:01Z", "id-7");
    let link = job.with_file_name(format!("{}-gone.json", JobKind::SessionLogRecord.as_str()));
    std::os::unix::fs::symlink(dir.path().join("absent"), &link).unwrap();

    let scan = super::super::pending_counted(dir.path()).unwrap();

    assert_eq!(scan.files.removed, 1);
    assert!(!link.is_symlink());
    assert_eq!(scan.jobs.len(), 1);
}

#[test]
fn a_resume_keeps_a_job_that_cannot_run_while_a_child_holds_it() {
    let dir = tempfile::tempdir().unwrap();
    let job = queue_at_with_id(dir.path(), "2026-12-04T04:00:01Z", "id-8");
    checkpoint::update(&job, |j| j.cwd = Some("/llmenv-4641-gone".into())).unwrap();
    let held = job_lock::take_unfinished(&job, JobKind::SessionLogRecord)
        .unwrap()
        .unwrap();
    let mut dropped = checkpoint::DroppedJobs::new();
    let listed = checkpoint::load(&job).unwrap();

    dropped.drop_unless_held(&job, &listed, "gone");
    assert!(job.exists(), "the record child keeps its job file");

    drop(held);
    dropped.drop_unless_held(&job, &listed, "gone");
    assert!(!job.exists());
}

#[test]
fn a_link_that_cannot_be_checked_stays_in_the_queue() {
    use crate::session_log::queue::test_support::mode;
    let dir = tempfile::tempdir().unwrap();
    let job = queue_at_with_id(dir.path(), "2026-12-04T04:00:01Z", "id-9");
    let locked = dir.path().join("locked");
    std::fs::create_dir(&locked).unwrap();
    std::fs::write(locked.join("target"), "{}").unwrap();
    let link = job.with_file_name(format!("{}-held.json", JobKind::SessionLogRecord.as_str()));
    std::os::unix::fs::symlink(locked.join("target"), &link).unwrap();
    mode(&locked, 0o000);

    let scan = super::super::pending_counted(dir.path());
    mode(&locked, 0o700);

    assert_eq!(scan.unwrap().files.kept, 1);
    assert!(
        link.is_symlink(),
        "a failed stat does not prove that the target is gone"
    );
}

#[test]
fn a_listing_replaces_the_kept_count_of_the_steps() {
    use crate::session_log::queue::test_support::mode;
    let dir = tempfile::tempdir().unwrap();
    let job = queue_at_with_id(dir.path(), "2026-12-04T04:00:01Z", "id-10");
    mode(&job, 0o000);
    let mut record = |_checkpoint: &checkpoint::Checkpoint, _payload| Ok(());
    let mut run = new_run(dir.path(), &mut record);
    run.unreadable(&job);
    assert_eq!(run.done.unreadable.kept, 1);

    assert!(run.next_path().is_ok());
    mode(&job, 0o600);

    assert_eq!((run.done.unreadable.kept, run.done.listed.kept), (0, 1));
}

#[test]
fn a_session_start_leaves_a_held_job_that_cannot_run() {
    let dir = tempfile::tempdir().unwrap();
    let job = queue_at_with_id(dir.path(), "2026-12-04T04:00:01Z", "id-11");
    checkpoint::update(&job, |j| j.cwd = Some("/llmenv-4641-gone".into())).unwrap();
    let held = job_lock::take_unfinished(&job, JobKind::SessionLogRecord)
        .unwrap()
        .unwrap();
    let later = checkpoint::load(&job).unwrap().created_at + 3600;

    checkpoint::resume_pending(dir.path(), later, |_, _| Ok(()));
    assert!(job.exists(), "the record child keeps its job file");

    drop(held);
    checkpoint::resume_pending(dir.path(), later, |_, _| Ok(()));
    assert!(!job.exists());
}

#[test]
fn a_link_that_loops_is_removed_from_the_queue() {
    let dir = tempfile::tempdir().unwrap();
    let job = queue_at_with_id(dir.path(), "2026-12-04T04:00:01Z", "id-12");
    let link = job.with_file_name(format!("{}-loop.json", JobKind::SessionLogRecord.as_str()));
    std::os::unix::fs::symlink(&link, &link).unwrap();

    let scan = super::super::pending_counted(dir.path()).unwrap();

    assert_eq!(scan.files.removed, 1);
    assert!(!link.is_symlink());
}

#[test]
fn a_job_that_a_child_finished_is_not_reported_as_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let job = queue_at_with_id(dir.path(), "2026-12-04T04:00:01Z", "id-13");
    let listed = checkpoint::load(&job).unwrap();
    std::fs::remove_file(&job).unwrap();
    let mut dropped = checkpoint::DroppedJobs::new();

    dropped.drop_unless_held(&job, &listed, "llmenv-4699-reason");
    drop(dropped);

    let notices = crate::agent_notice::current().unwrap_or_default();
    assert!(!notices.contains("llmenv-4699-reason"), "{notices}");
    assert!(
        !job_lock::beside(&job).exists(),
        "the lock goes with the job"
    );
}

/// #4642: a held job whose file cannot be checked stays queued, and is counted as unchecked.
#[test]
fn a_held_job_that_cannot_be_checked_is_counted_as_unchecked() {
    let state = tempfile::tempdir().unwrap();
    let job = checkpoint::begin(
        Some(state.path()),
        JobKind::SessionLogRecord,
        &serde_json::json!({ "queued": true }),
        Some("session-1"),
    )
    .unwrap();
    let _held = job_lock::take(&job_lock::beside(&job), JobKind::SessionLogRecord)
        .unwrap()
        .unwrap();
    let mut record = |_: &checkpoint::Checkpoint, _| Ok(());
    let mut run = new_run(state.path(), &mut record);
    run.exists = |_| Err(std::io::ErrorKind::PermissionDenied.into());

    assert!(matches!(run.step(), Ok(Step::Next)));

    assert_eq!((run.done.unchecked, run.done.held), (1, 0));
    assert!(job.exists());
}
