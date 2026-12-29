use proptest::prelude::{Just, Strategy, prop_oneof};
use serde_json::json;

use crate::hook_run::checkpoint::{self, JobKind, MAX_ATTEMPTS};
use crate::hook_run::job_lock;
use crate::session_log::Failure;

use super::super::corrupt::Tally;
use super::super::drain_reporting;
use super::super::pending::pending_counted;
use super::super::tests::failed;
use super::leftover::leftover;
use super::tests::{drain_all_ok, mode, queue_many, queued};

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
    /// The file is a damaged job of another kind, so the drain leaves it alone.
    Foreign,
    /// The file cannot be read now, so it stays queued and is counted.
    Kept,
}

fn fate() -> impl Strategy<Value = Fate> {
    prop_oneof![
        Just(Fate::Records),
        Just(Fate::Held),
        Just(Fate::Unrunnable),
        Just(Fate::LastAttempt),
        Just(Fate::Corrupt),
        Just(Fate::Foreign),
        Just(Fate::Kept),
    ]
}

fn folder_mode(dir: &std::path::Path, bits: u32) {
    let folder = checkpoint::dir_path(dir);
    // A queue with no job has no folder.
    if matches!(folder.try_exists(), Ok(true)) {
        mode(&folder, bits);
    }
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(24))]

    /// Every job that a drain meets lands in one count.
    #[test]
    fn every_job_is_counted_once(good in 0usize..5, no_payload in 0usize..3, held in 0usize..3) {
        let dir = tempfile::tempdir().unwrap();
        let jobs = queue_many(dir.path(), good + held);
        for i in 0..no_payload {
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
        proptest::prop_assert_eq!(done.removed, no_payload);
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
        breaker_at in proptest::option::of(0usize..7),
        lock_folder in proptest::bool::ANY,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let jobs = queue_many(dir.path(), fates.len());
        let mut locks = Vec::new();
        for (i, (job, fate)) in jobs.iter().zip(&fates).enumerate() {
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
                Fate::Foreign => {
                    let other = job.with_file_name(format!("consolidation-{i}.json"));
                    std::fs::rename(job, &other).unwrap();
                    std::fs::write(&other, r#"{"kind":"consolid"#).unwrap();
                }
                Fate::Kept => mode(job, 0o000),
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
                if breaker_at == Some(calls - 1) {
                    return Err(Failure {
                        notice: "n",
                        error: anyhow::Error::new(crate::hook_run::recall_breaker::Skipped),
                    });
                }
                accepted += 1;
                Ok(())
            },
            &mut || {},
            &mut |_recorded| {},
        );
        // The last read sees the folder as the drain left it, so a file that cannot be removed
        // is counted as stuck.
        let scan = pending_counted(dir.path()).unwrap();
        folder_mode(dir.path(), 0o700);
        // A job file that the drain removed takes its lock file along.
        for job in jobs.iter().filter(|job| !job.exists()) {
            proptest::prop_assert!(
                !job_lock::beside(job).exists(),
                "the lock file of {} stays",
                job.display()
            );
        }
        let completed = result.is_ok();
        let done = match result {
            Ok(done) => done,
            Err(stopped) => *stopped.done,
        };

        let left = scan.jobs.len();
        let lost = done.unreadable.removed + scan.files.removed;
        let foreign = fates.iter().filter(|f| matches!(f, Fate::Foreign)).count();
        proptest::prop_assert_eq!(
            fates.len(),
            done.recorded + done.removed + lost + left + foreign + scan.files.kept + scan.files.stuck
        );
        // Every record that the server accepted counts as recorded, or as stuck when its file stays.
        proptest::prop_assert_eq!(accepted, done.recorded + done.stuck);
        proptest::prop_assert!(done.held + done.stuck + done.unremovable <= left);
        // A drain that ends with no failure has an error exactly when a job file or a lost record
        // is left.
        if completed {
            let files = Tally { removed: lost, stuck: scan.files.stuck, kept: scan.files.kept };
            let work_left =
                left > 0 || lost > 0 || scan.files.stuck > 0 || scan.files.kept > 0 || done.removed > 0;
            let error = leftover(&done, files, left);
            proptest::prop_assert_eq!(error.is_some(), work_left);
            let text = error.map(|e| format!("{e:#}")).unwrap_or_default();
            // Each count that is not 0 is named in the error.
            proptest::prop_assert_eq!(text.contains("lost"), lost > 0, "{}", text);
            proptest::prop_assert_eq!(text.contains("cannot be read"), scan.files.kept > 0, "{}", text);
            let unremovable = super::leftover::unremovable(&done, files);
            proptest::prop_assert_eq!(text.contains("cannot be removed"), unremovable > 0, "{}", text);
            proptest::prop_assert_eq!(
                text.contains("removed with no write"),
                done.removed > 0,
                "{}",
                text
            );
            proptest::prop_assert_eq!(text.contains("paused"), done.paused, "{}", text);
        }
        // With no refused record and a folder that allows removals, each fate has one outcome.
        if refuse_at.is_none() && breaker_at.is_none() && !lock_folder {
            let count = |wanted: fn(&Fate) -> bool| fates.iter().filter(|f| wanted(f)).count();
            proptest::prop_assert_eq!(done.recorded, count(|f| matches!(f, Fate::Records)));
            proptest::prop_assert_eq!(
                done.removed,
                count(|f| matches!(f, Fate::Unrunnable | Fate::LastAttempt))
            );
            proptest::prop_assert_eq!(done.held, count(|f| matches!(f, Fate::Held)));
            proptest::prop_assert_eq!(lost, count(|f| matches!(f, Fate::Corrupt)));
            proptest::prop_assert_eq!(left, count(|f| matches!(f, Fate::Held)));
            proptest::prop_assert_eq!(scan.files.kept, count(|f| matches!(f, Fate::Kept)));
            proptest::prop_assert_eq!(scan.files.stuck, 0);
        }
    }

    /// A drain stops at the cap, and pauses after every record but the one that reaches the cap.
    #[test]
    fn the_cap_and_the_pauses_keep_their_bounds(
        count in 0usize..8,
        max in 1usize..10,
        lock_folder in proptest::bool::ANY,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let jobs = queue_many(dir.path(), count);
        // The lock file of a job is made at its first lock, and a folder that refuses removals
        // refuses new files too. Make them before the drain.
        for job in &jobs {
            drop(job_lock::take_unfinished(job, JobKind::SessionLogRecord).unwrap());
        }
        let mut pauses = 0;

        let done = drain_reporting(
            dir.path(),
            max,
            &mut |_checkpoint, _payload| {
                if lock_folder {
                    // A record whose job file cannot be removed is a write too.
                    folder_mode(dir.path(), 0o500);
                }
                Ok(())
            },
            &mut || pauses += 1,
            &mut |_recorded| {},
        )
        .map_err(|stopped| stopped.failure.error)
        .unwrap();

        let expected = count.min(max);
        proptest::prop_assert_eq!(done.written(), expected);
        proptest::prop_assert_eq!(queued(dir.path()), count - expected + done.stuck);
        folder_mode(dir.path(), 0o700);
        let reached_cap = expected == max;
        proptest::prop_assert_eq!(pauses, expected - usize::from(reached_cap));
    }

    /// The progress lines are the multiples of 25 up to the record count, and no other number.
    #[test]
    fn the_progress_lines_are_the_multiples_of_25(count in 0usize..130) {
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
fn a_queue_of_120_jobs_is_listed_twice() {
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
