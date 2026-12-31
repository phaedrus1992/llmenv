//! Tests of the drop of a queued record that failed too often (#4217, #4467).

use super::super::state_failure;
use super::*;

#[test]
fn a_job_that_fails_three_times_is_dropped_and_the_next_job_records() {
    let dir = tempfile::tempdir().unwrap();
    let poison = queue_at(dir.path(), "2026-12-04T04:00:01Z");
    queue_at(dir.path(), "2026-12-04T04:00:02Z");
    let mut times = Vec::new();
    let mut record = |_checkpoint: &Checkpoint, payload: RecordPayload| {
        if payload.event.ts == "2026-12-04T04:00:01Z" {
            return Err(failed("the project has no memory backend"));
        }
        times.push(payload.event.ts.clone());
        Ok(())
    };

    // The first two failures wait for another try; the third uses the last attempt and drops the
    // job (#4467).
    for failed in 1..checkpoint::MAX_ATTEMPTS {
        assert!(drain_with(dir.path(), MAX_DRAIN_PER_RUN, &mut record, &mut || {}).is_err());
        assert!(poison.exists(), "the job survives failed record {failed}");
    }
    let recorded = drain_with(dir.path(), MAX_DRAIN_PER_RUN, &mut record, &mut || {}).unwrap();

    assert_eq!(recorded, 1);
    assert_eq!(times, ["2026-12-04T04:00:02Z"]);
    assert!(!poison.exists(), "a job at its attempt cap must be dropped");
}

/// #4217: a queued record that failed three times is removed, its work is lost, and the notice
/// names a fix and holds no part of the error.
#[test]
fn a_record_that_failed_three_times_gives_a_lost_work_notice_with_a_fix() {
    let dir = tempfile::tempdir().unwrap();
    let job = queue_at(dir.path(), "2026-12-04T04:00:09Z");
    for _ in 0..3 {
        let _ = drain_with(
            dir.path(),
            MAX_DRAIN_PER_RUN,
            &mut |_checkpoint, _payload| Err(failed("cause-4217-backend-text")),
            &mut || {},
        );
    }
    assert!(!job.exists(), "the third failure removes the job");
    let notices = crate::agent_notice::current().unwrap_or_default();
    let found = notices
        .lines()
        .find(|line| line.contains("could not finish"));
    assert!(found.is_some(), "no lost-work notice: {notices}");
    let line = found.unwrap();
    assert!(line.contains("work is lost"), "{line}");
    assert!(line.contains("check the memory server"), "{line}");
    assert!(!line.contains("cause-4217"), "no part of the error: {line}");
}

/// A job that is dropped after three failures leaves no lock file.
#[test]
fn a_job_dropped_after_three_failures_leaves_no_lock_file() {
    let dir = tempfile::tempdir().unwrap();
    let job = queue_at(dir.path(), "2026-12-04T06:00:02Z");
    for _ in 0..3 {
        let _ = drain_with(
            dir.path(),
            MAX_DRAIN_PER_RUN,
            &mut |_checkpoint, _payload| Err(failed("cause-4231")),
            &mut || {},
        );
    }
    assert!(!job.exists());
    assert!(!crate::hook_run::job_lock::beside(&job).exists());
}

// A fault of the state folder or the config is not a failed record, so a job that meets it three
// times keeps its file and its attempts.
#[test]
fn a_local_fault_never_uses_up_the_attempts_of_a_job() {
    let dir = tempfile::tempdir().unwrap();
    let path = queue_at(dir.path(), "2026-12-04T04:00:01Z");

    for _ in 0..4 {
        let result = drain_with(
            dir.path(),
            MAX_DRAIN_PER_RUN,
            &mut |_checkpoint, _payload| {
                Err(state_failure(anyhow::anyhow!(
                    "cannot enter the project folder"
                )))
            },
            &mut || {},
        );
        assert_eq!(result.unwrap_err().notice, DRAIN_STATE_NOTICE);
    }

    assert!(path.exists(), "the job stays queued");
    // A new job starts at one attempt.
    assert_eq!(pending_counted(dir.path()).unwrap().jobs[0].1.attempts, 1);
}
