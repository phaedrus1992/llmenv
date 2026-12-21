use std::os::unix::fs::PermissionsExt as _;

use proptest::prelude::{Just, Strategy, prop_oneof};
use serde_json::json;

use crate::hook_run::checkpoint::{self, JobKind, MAX_ATTEMPTS};
use crate::hook_run::job_lock;

use super::super::drain_reporting;
use super::super::pending::pending_counted;
use super::super::tests::failed;
use super::leftover::{Files, leftover};
use super::tests::{drain_all_ok, queue_many, queued};

/// How a queued job meets the drain.
#[derive(Clone, Copy, Debug)]
enum Fate {
    /// The record works.
    Records,
    /// A record process holds the job.
    Held,
    /// The job cannot run, so the drain removes it.
    Unrunnable,
    /// The record fails, and it was the last attempt, so the drain removes the job.
    LastAttempt,
    /// The job file holds bad content, so the drain removes it and the record is lost.
    Corrupt,
}

fn fate() -> impl Strategy<Value = Fate> {
    prop_oneof![
        Just(Fate::Records),
        Just(Fate::Held),
        Just(Fate::Unrunnable),
        Just(Fate::LastAttempt),
        Just(Fate::Corrupt),
    ]
}

fn folder_mode(dir: &std::path::Path, bits: u32) {
    let folder = checkpoint::dir_path(dir);
    // A queue with no job has no folder.
    if let Err(e) = std::fs::set_permissions(folder, std::fs::Permissions::from_mode(bits)) {
        assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
    }
}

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

    /// A queue that mixes records that work, held jobs, jobs that cannot run, jobs on their last
    /// attempt, a failure that stops the run, and a folder that refuses removals: every job file
    /// is either gone and counted once, or still in the queue.
    #[test]
    fn a_mixed_queue_is_counted_without_a_gap(
        fates in proptest::collection::vec(fate(), 0..7),
        refuse_at in proptest::option::of(0usize..7),
        lock_folder in proptest::bool::ANY,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let jobs = queue_many(dir.path(), fates.len());
        let mut locks = Vec::new();
        for (job, fate) in jobs.iter().zip(&fates) {
            match fate {
                Fate::Records => {}
                Fate::Held => locks.push(
                    job_lock::take_unfinished(job, JobKind::SessionLogRecord).unwrap().unwrap(),
                ),
                Fate::Unrunnable => {
                    checkpoint::update(job, |j| j.cwd = Some("/llmenv-4559-gone".into())).unwrap();
                }
                Fate::LastAttempt => {
                    checkpoint::update(job, |j| j.attempts = MAX_ATTEMPTS).unwrap();
                }
                Fate::Corrupt => std::fs::write(job, "not json").unwrap(),
            }
        }
        let mut calls = 0;
        let mut accepted = 0;

        let result = drain_reporting(
            dir.path(),
            usize::MAX,
            &mut |checkpoint, _payload| {
                if checkpoint.attempts >= MAX_ATTEMPTS {
                    return Err(failed("the payload is refused"));
                }
                if lock_folder && calls == 0 {
                    folder_mode(dir.path(), 0o500);
                }
                calls += 1;
                if refuse_at == Some(calls - 1) {
                    return Err(failed("the server is down"));
                }
                accepted += 1;
                Ok(())
            },
            &mut || {},
            &mut |_recorded| {},
        );
        folder_mode(dir.path(), 0o700);
        let completed = result.is_ok();
        let done = match result {
            Ok(done) => done,
            Err(stopped) => stopped.done,
        };

        // The last read also removes an unreadable file that the locked folder kept.
        let scan = pending_counted(dir.path()).unwrap();
        let left = scan.jobs.len();
        let lost = done.unreadable + scan.removed;
        proptest::prop_assert_eq!(fates.len(), done.recorded + done.removed + lost + left);
        // Every record that the server accepted counts as recorded, or as stuck when its file stays.
        proptest::prop_assert_eq!(accepted, done.recorded + done.stuck);
        proptest::prop_assert!(done.held + done.stuck + done.unremovable <= left);
        // A drain that ends with no failure has an error exactly when a job file or a lost record
        // is left.
        if completed {
            let files = Files { lost, stuck: scan.stuck, kept: scan.kept };
            let work_left = left > 0 || lost > 0 || scan.stuck > 0 || scan.kept > 0;
            proptest::prop_assert_eq!(leftover(&done, files, left).is_some(), work_left);
        }
        // With no refused record and a folder that allows removals, each fate has one outcome.
        if refuse_at.is_none() && !lock_folder {
            let count = |wanted: fn(&Fate) -> bool| fates.iter().filter(|f| wanted(f)).count();
            proptest::prop_assert_eq!(done.recorded, count(|f| matches!(f, Fate::Records)));
            proptest::prop_assert_eq!(
                done.removed,
                count(|f| matches!(f, Fate::Unrunnable | Fate::LastAttempt))
            );
            proptest::prop_assert_eq!(done.held, count(|f| matches!(f, Fate::Held)));
            proptest::prop_assert_eq!(lost, count(|f| matches!(f, Fate::Corrupt)));
            proptest::prop_assert_eq!(left, count(|f| matches!(f, Fate::Held)));
        }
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
