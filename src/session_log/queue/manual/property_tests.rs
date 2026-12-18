use serde_json::json;

use crate::hook_run::checkpoint::{self, JobKind};
use crate::hook_run::job_lock;

use super::super::drain_reporting;
use super::tests::{drain_all_ok, queue_many, queued};

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(24))]

    /// Every job that a drain meets lands in one count.
    #[test]
    fn every_job_is_counted_once(good in 0usize..5, unreadable in 0usize..3, held in 0usize..3) {
        let dir = tempfile::tempdir().unwrap();
        let jobs = queue_many(dir.path(), good + held);
        for i in 0..unreadable {
            // A payload that cannot be read is removed with no write.
            checkpoint::begin(
                Some(dir.path()),
                JobKind::SessionLogRecord,
                &json!({ "bogus": i }),
                Some("session-1"),
            )
            .unwrap();
        }
        // A record process holds these jobs, so the drain leaves them.
        let _locks: Vec<_> = jobs[..held]
            .iter()
            .map(|job| {
                job_lock::take_unfinished(job, JobKind::SessionLogRecord).unwrap().unwrap()
            })
            .collect();
        let mut calls = 0;

        let done = drain_reporting(
            dir.path(),
            usize::MAX,
            &mut |_checkpoint, _payload| {
                calls += 1;
                Ok(())
            },
            &mut || {},
            &mut |_recorded| {},
        )
        .map_err(|stopped| stopped.failure.error)
        .unwrap();

        proptest::prop_assert_eq!(done.recorded, good);
        proptest::prop_assert_eq!(calls, good);
        proptest::prop_assert_eq!(done.removed, unreadable);
        proptest::prop_assert_eq!(done.held, held);
        proptest::prop_assert_eq!(done.stuck, 0);
        proptest::prop_assert_eq!(queued(dir.path()), held);
    }

    /// A drain stops at the cap, and pauses after every record but the one that reaches the cap.
    #[test]
    fn the_cap_and_the_pauses_keep_their_bounds(count in 0usize..8, max in 1usize..10) {
        let dir = tempfile::tempdir().unwrap();
        queue_many(dir.path(), count);
        let mut pauses = 0;

        let done = drain_reporting(
            dir.path(),
            max,
            &mut |_checkpoint, _payload| Ok(()),
            &mut || pauses += 1,
            &mut |_recorded| {},
        )
        .map_err(|stopped| stopped.failure.error)
        .unwrap();

        let expected = count.min(max);
        proptest::prop_assert_eq!(done.recorded, expected);
        proptest::prop_assert_eq!(queued(dir.path()), count - expected);
        let reached_cap = expected == max;
        proptest::prop_assert_eq!(pauses, expected - usize::from(reached_cap));
    }

    /// The progress lines are the multiples of 25 up to the record count, and no other number.
    #[test]
    fn the_progress_lines_are_the_multiples_of_25(count in 0usize..80) {
        let dir = tempfile::tempdir().unwrap();
        queue_many(dir.path(), count);

        let out = drain_all_ok(dir.path());

        let expected: Vec<usize> = (1..=count / 25).map(|step| step * 25).collect();
        let lines: Vec<usize> = out
            .lines()
            .filter_map(|line| line.strip_prefix("Recorded ")?.strip_suffix(" so far."))
            .map(|n| n.parse().unwrap())
            .collect();
        proptest::prop_assert_eq!(lines, expected);
    }
}

#[test]
fn a_queue_is_listed_a_few_times_and_not_once_for_each_job() {
    let dir = tempfile::tempdir().unwrap();
    queue_many(dir.path(), 120);

    let done = drain_reporting(
        dir.path(),
        usize::MAX,
        &mut |_checkpoint, _payload| Ok(()),
        &mut || {},
        &mut |_recorded| {},
    )
    .map_err(|stopped| stopped.failure.error)
    .unwrap();

    // One listing finds the jobs, and one more finds that no job is left.
    assert_eq!(done.recorded, 120);
    assert_eq!(done.listings, 2);
}
