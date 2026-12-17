//! Tests of the one-line description of a checkpoint that doctor shows.

use super::*;
use crate::hook_run::checkpoint::tests::cp;

#[test]
fn describe_names_kind_age_attempts_phase_and_log() {
    let mut c = cp(JobKind::Consolidation, 1);
    c.started_at = 100;
    c.attempts = 3;
    let text = describe(&c, 100 + 7300, Path::new("/s/detached-hook.log"));
    assert_eq!(
        text,
        "consolidation started 2h 1m 40s ago, 3/3 attempts (failed: all attempts used), phase started; log: /s/detached-hook.log"
    );
}

/// A queued record counts failed records from 1, so at the cap it still has its third try (#4467).
#[test]
fn a_queued_record_at_the_cap_still_has_a_try_and_is_not_shown_as_failed() {
    let mut queued = cp(JobKind::SessionLogRecord, 1);
    queued.attempts = MAX_ATTEMPTS;
    assert!(!queued.is_exhausted());
    let text = describe(
        &queued,
        queued.started_at,
        Path::new("/s/detached-hook.log"),
    );
    assert!(text.contains("3/3 attempts, phase"), "{text}");
    assert!(!text.contains("failed"), "{text}");

    queued.attempts = MAX_ATTEMPTS + 1;
    assert!(queued.is_exhausted());
    let text = describe(
        &queued,
        queued.started_at,
        Path::new("/s/detached-hook.log"),
    );
    assert!(
        text.contains("3/3 attempts (failed: all attempts used)"),
        "{text}"
    );

    let mut resumed = cp(JobKind::IcmStore, 1);
    resumed.attempts = MAX_ATTEMPTS;
    assert!(resumed.is_exhausted(), "a resumed job ends at the cap");
}

/// A start time later than now reads as clock skew, not as an age of zero, so a clock that stepped
/// back is visible in `llmenv doctor` (#4043).
#[test]
fn describe_names_a_start_time_in_the_future_as_clock_skew() {
    let mut c = cp(JobKind::Consolidation, 1);
    c.started_at = 200;
    let text = describe(&c, 100, Path::new("/s/detached-hook.log"));
    assert!(
        text.contains("started 1m 40s ahead of the current time (clock skew)"),
        "{text}"
    );
    assert!(!text.contains("started 0s ago"), "{text}");
}
