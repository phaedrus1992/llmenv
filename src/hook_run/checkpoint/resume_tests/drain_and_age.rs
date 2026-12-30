//! Tests of the transcript drain hand-off and the job age limit (#4338).

use super::*;

// #4338: the transcript drainer paces the record jobs and counts their failures. A resume that
// started one process for each job (up to 20) loaded a slow server, and its attempt count used up
// the jobs during an outage.
#[test]
fn stale_transcript_jobs_start_one_drainer_and_keep_their_attempts() {
    let dir = tempfile::tempdir().unwrap();
    for n in 0..5 {
        let mut c = cp(JobKind::SessionLogRecord, n);
        c.started_at = 1;
        write(dir.path(), &c).unwrap();
    }
    let now = 1 + JobKind::SessionLogRecord.deadline_secs() + 1;
    let mut starts = 0;
    let resumed = resume_pending(dir.path(), now, |c, _| {
        assert_eq!(c.kind, JobKind::SessionLogRecord);
        starts += 1;
        Ok(())
    });
    assert_eq!(starts, 1, "one start for the whole queue");
    assert_eq!(resumed, 1);
    let untouched = list(dir.path())
        .iter()
        .filter(|e| matches!(e, Entry::Ready(_, c) if c.attempts == 1 && c.started_at == 1))
        .count();
    assert_eq!(
        untouched, 5,
        "the drainer counts failures, so a resume changes nothing"
    );
}

#[test]
fn a_transcript_job_beyond_the_attempt_cap_still_reaches_the_drainer() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = cp(JobKind::SessionLogRecord, 1);
    c.started_at = 1;
    c.attempts = MAX_ATTEMPTS;
    write(dir.path(), &c).unwrap();
    let now = 1 + JobKind::SessionLogRecord.deadline_secs() + 1;
    let mut starts = 0;
    resume_pending(dir.path(), now, |_, _| {
        starts += 1;
        Ok(())
    });
    assert_eq!(starts, 1);
}

#[test]
fn a_fresh_transcript_job_does_not_start_a_drainer() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = cp(JobKind::SessionLogRecord, 1);
    c.started_at = 1000;
    write(dir.path(), &c).unwrap();
    assert_eq!(
        resume_pending(dir.path(), 1001, |_, _| panic!(
            "a fresh job has a live child"
        )),
        0
    );
}

// #4338: a job that gives its attempt back on a slow server never reaches the attempt cap, and each
// resume rewrites its file, so the age of the file does not end it. The creation time does.
#[test]
fn a_job_older_than_the_prune_age_is_dropped_by_age_not_resumed() {
    let dir = tempfile::tempdir().unwrap();
    let mut old = cp(JobKind::IcmStore, 1);
    old.started_at = 1;
    old.created_at = 1;
    let path = write(dir.path(), &old).unwrap().unwrap();
    let now = 1 + PRUNE_DAYS * 86_400 + 10;
    let resumed = resume_pending(dir.path(), now, |_, _| {
        panic!("an expired job must not run")
    });
    assert_eq!(resumed, 0);
    assert!(!path.exists(), "an expired job is removed");
}

#[test]
fn a_job_from_an_older_build_has_no_creation_time_and_does_not_expire() {
    let dir = tempfile::tempdir().unwrap();
    let mut legacy = cp(JobKind::IcmStore, 1);
    legacy.started_at = 1;
    legacy.created_at = 0;
    write(dir.path(), &legacy).unwrap().unwrap();
    let now = 1 + PRUNE_DAYS * 86_400 + 10;
    let mut starts = 0;
    resume_pending(dir.path(), now, |_, _| {
        starts += 1;
        Ok(())
    });
    assert_eq!(starts, 1);
}

// #4338: the expiry sits exactly at the prune age. A job from a build that wrote no creation time
// never expires.
#[test]
fn a_job_expires_after_the_prune_age_and_not_at_it() {
    let mut c = cp(JobKind::IcmStore, 1);
    c.created_at = 1_000;
    let age = PRUNE_DAYS * 86_400;
    assert!(
        !c.is_expired(1_000 + age),
        "at the prune age the job still runs"
    );
    assert!(c.is_expired(1_000 + age + 1));
    assert!(
        !c.is_expired(1_000 + 2 * 86_400),
        "two days is far from the prune age"
    );
    assert!(
        !c.is_expired(500),
        "a clock that stepped back does not expire a job"
    );
    c.created_at = 0;
    assert!(!c.is_expired(u64::MAX), "no creation time means no expiry");
}

#[test]
fn the_sender_runs_a_new_job_at_once_and_waits_an_hour_to_run_it_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut new_job = cp(JobKind::IcmStore, 1);
    (new_job.started_at, new_job.attempts) = (1000, 0);
    let mut ran = cp(JobKind::IcmStore, 2);
    (ran.started_at, ran.attempts) = (1000, 1);
    write(dir.path(), &new_job).unwrap();
    write(dir.path(), &ran).unwrap();
    let stale = 1000 + JobKind::IcmStore.deadline_secs() + 1;
    assert_eq!(resume_saved_stores(dir.path(), stale, |_, _| Ok(())), 1);
    assert_eq!(resume_saved_stores(dir.path(), 4600, |_, _| Ok(())), 1);
}
