use std::path::Path;

use serde_json::json;

use crate::hook_run::checkpoint::{self, JobKind};
use crate::hook_run::job_lock;

use super::super::tests::failed;
use super::super::{Drained, Stopped, drain_reporting};
use super::tests::{drain_all_ok, queue_many, queued, text};
use super::{Report, absolute_dir, conclude, run_on_demand_with, summarize};

/// A report over a buffer, and the text it holds when the closure ends.
fn with_report(act: impl FnOnce(&mut Report<'_>)) -> String {
    let mut out = Vec::new();
    let mut report = Report {
        out: &mut out,
        error: None,
    };
    act(&mut report);
    text(out)
}

#[test]
fn a_job_whose_file_cannot_be_removed_counts_as_written_and_not_as_queued() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    queue_many(dir.path(), 1);
    let folder = checkpoint::dir_path(dir.path());
    let mut out = Vec::new();

    run_on_demand_with(
        dir.path(),
        &mut out,
        &mut |_checkpoint, _payload| {
            // A folder that is not writable makes the removal of the job file fail.
            std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o500)).unwrap();
            Ok(())
        },
        &mut || {},
    )
    .unwrap();
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();

    let out = text(out);
    assert!(out.contains("Records written: 1."), "{out}");
    assert!(
        out.contains("Records still queued: 0. Held by a running record process: 0."),
        "{out}"
    );
    assert!(
        out.contains("Recorded, but the job file cannot be removed: 1."),
        "{out}"
    );
}

#[test]
fn an_unreadable_job_file_is_removed_and_reported() {
    let dir = tempfile::tempdir().unwrap();
    queue_many(dir.path(), 2);
    let folder = checkpoint::dir_path(dir.path());
    std::fs::write(folder.join("session-log-record-broken.json"), "not json").unwrap();

    let out = drain_all_ok(dir.path());

    assert!(out.contains("Queue empty. Records written: 2."), "{out}");
    assert!(
        out.contains("Job files removed because they cannot be read: 1. The records are lost."),
        "{out}"
    );
}

#[test]
fn a_pause_with_an_empty_queue_is_not_reported_as_a_pause() {
    let done = Drained {
        paused: true,
        ..Drained::default()
    };
    let out = with_report(|report| summarize(report, &done, 0, Some(0)));
    assert!(out.contains("Queue empty. Records written: 0."), "{out}");
    assert!(!out.contains("paused"), "{out}");
}

#[test]
fn a_failed_count_after_a_drain_still_reports_what_the_drain_did() {
    let done = Drained {
        recorded: 4,
        removed: 1,
        ..Drained::default()
    };
    let mut result = Ok(());
    let out = with_report(|report| {
        result = conclude(report, Ok(done), Err(anyhow::anyhow!("no folder")), 0);
    });

    assert!(out.contains("Records written: 4."), "{out}");
    assert!(out.contains("Records removed with no write: 1."), "{out}");
    assert!(out.contains("The queue count is not available."), "{out}");
    let error = result.unwrap_err();
    assert!(
        format!("{error:#}").contains("the queue cannot be counted after the drain"),
        "{error:#}"
    );
}

#[test]
fn a_failed_count_after_a_failed_drain_keeps_the_error_of_the_drain() {
    let stopped = Stopped {
        done: Drained {
            recorded: 7,
            ..Drained::default()
        },
        failure: failed("the server refused the write"),
    };
    let mut result = Ok(());
    let out = with_report(|report| {
        result = conclude(report, Err(stopped), Err(anyhow::anyhow!("no folder")), 0);
    });

    assert!(out.contains("Records written: 7."), "{out}");
    assert!(
        out.contains("Stopped on an error. The queue count is not available."),
        "{out}"
    );
    let error = result.unwrap_err();
    assert!(
        format!("{error:#}").contains("the server refused the write"),
        "{error:#}"
    );
}

#[test]
fn a_failed_drain_reports_the_records_that_it_wrote_before_it_failed() {
    let dir = tempfile::tempdir().unwrap();
    queue_many(dir.path(), 5);
    let mut calls = 0;
    let mut out = Vec::new();

    run_on_demand_with(
        dir.path(),
        &mut out,
        &mut |_checkpoint, _payload| {
            calls += 1;
            if calls <= 3 {
                Ok(())
            } else {
                Err(failed("the server refused the write"))
            }
        },
        &mut || {},
    )
    .unwrap_err();

    let out = text(out);
    assert!(out.contains("Records written: 3."), "{out}");
    assert!(
        out.contains("Stopped on an error. Records still queued: 2."),
        "{out}"
    );
}

#[test]
fn a_relative_state_folder_becomes_absolute() {
    let relative = absolute_dir(Path::new("state")).unwrap();
    assert!(relative.is_absolute());
    assert!(relative.ends_with("state"));
    let absolute = absolute_dir(Path::new("/var/state")).unwrap();
    assert_eq!(absolute, Path::new("/var/state"));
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
}
