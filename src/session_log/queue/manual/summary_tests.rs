use std::path::Path;

use serde_json::json;

use crate::hook_run::checkpoint::{self, Checkpoint, JobKind, MAX_ATTEMPTS};
use crate::hook_run::job_lock;

use super::super::corrupt::Tally;
use super::super::pending::Scan;
use super::super::tests::failed;
use super::super::{Drained, Stopped, drain_reporting};
use super::leftover::Files;
use super::tests::{drain_unfinished, mode, queue_many, queued, text, with_report};
use super::{conclude, run_on_demand_with, summarize};

/// A read of the queue with `jobs` records and the given counts of unreadable job files.
fn scan(jobs: usize, removed: usize, stuck: usize) -> Scan {
    let job = Checkpoint::new(JobKind::SessionLogRecord, json!({}), None);
    Scan {
        jobs: (0..jobs)
            .map(|i| (format!("job-{i}.json").into(), job.clone()))
            .collect(),
        files: Tally {
            removed,
            stuck,
            kept: 0,
        },
    }
}

/// Make the queue folder read-only, so a job file in it cannot be removed.
fn lock_folder(dir: &Path) {
    mode(&checkpoint::dir_path(dir), 0o500);
}

fn unlock_folder(dir: &Path) {
    mode(&checkpoint::dir_path(dir), 0o700);
}

#[test]
fn a_job_whose_file_cannot_be_removed_counts_as_written_and_not_as_queued() {
    let dir = tempfile::tempdir().unwrap();
    queue_many(dir.path(), 1);
    let mut out = Vec::new();

    let error = run_on_demand_with(
        dir.path(),
        &mut out,
        &mut |_checkpoint, _payload| {
            lock_folder(dir.path());
            Ok(())
        },
        &mut || {},
    )
    .unwrap_err();
    unlock_folder(dir.path());

    let out = text(out);
    assert!(out.contains("Records written: 1."), "{out}");
    assert!(
        out.contains("Job files that cannot be removed: 1."),
        "{out}"
    );
    assert!(!out.contains("Records still queued"), "{out}");
    let error = format!("{error:#}");
    assert!(error.contains("1 job file cannot be removed"), "{error}");
    assert!(!error.contains("stay queued"), "{error}");
}

#[test]
fn a_paused_drain_counts_the_queued_records_as_the_report_does() {
    // One job is recorded and its file stays, so it is a stuck file and not a queued record.
    let done = Drained {
        paused: true,
        stuck: 1,
        ..Drained::default()
    };
    let mut result = Ok(());
    let out = with_report(|report| {
        result = conclude(report, Ok(done), Ok(scan(1, 0, 0)), Files::default());
    });

    let error = format!("{:#}", result.unwrap_err());
    assert!(error.contains("1 job file cannot be removed"), "{error}");
    assert!(!error.contains("stay queued"), "{error}");
    assert!(!out.contains("Records still queued"), "{out}");
}

#[test]
fn an_unreadable_file_that_the_run_could_not_remove_is_counted_when_the_final_read_fails() {
    let done = Drained {
        unreadable: Tally {
            stuck: 1,
            ..Tally::default()
        },
        ..Drained::default()
    };
    let out = with_report(|report| {
        let _ = conclude(
            report,
            Ok(done),
            Err(anyhow::anyhow!("no folder")),
            Files::default(),
        );
    });

    assert!(
        out.contains("Job files that cannot be removed: 1."),
        "{out}"
    );
}

#[test]
fn a_job_that_cannot_run_and_cannot_be_removed_is_not_counted_as_removed() {
    let dir = tempfile::tempdir().unwrap();
    let jobs = queue_many(dir.path(), 1);
    // A job whose working folder is gone cannot run, so the drain removes it.
    checkpoint::update(&jobs[0], |job| job.cwd = Some("/llmenv-4495-gone".into())).unwrap();
    lock_folder(dir.path());
    let mut out = Vec::new();

    run_on_demand_with(
        dir.path(),
        &mut out,
        &mut |_checkpoint, _payload| Ok(()),
        &mut || {},
    )
    .unwrap_err();
    unlock_folder(dir.path());

    let out = text(out);
    assert!(!out.contains("Records removed with no write"), "{out}");
    assert!(
        out.contains("Job files that cannot be removed: 1."),
        "{out}"
    );
}

#[test]
fn an_unreadable_job_file_is_removed_and_reported() {
    let dir = tempfile::tempdir().unwrap();
    queue_many(dir.path(), 2);
    let folder = checkpoint::dir_path(dir.path());
    std::fs::write(folder.join("session-log-record-broken.json"), "not json").unwrap();

    let out = drain_unfinished(dir.path());

    assert!(out.contains("Queue empty. Records written: 2."), "{out}");
    assert!(
        out.contains("Job files removed because they cannot be read: 1. The records are lost."),
        "{out}"
    );
}

#[test]
fn an_unreadable_job_file_that_appears_during_the_drain_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    queue_many(dir.path(), 2);
    let folder = checkpoint::dir_path(dir.path());
    let mut calls = 0;
    let mut out = Vec::new();

    run_on_demand_with(
        dir.path(),
        &mut out,
        &mut |_checkpoint, _payload| {
            calls += 1;
            if calls == 1 {
                std::fs::write(folder.join("session-log-record-late.json"), "not json").unwrap();
            }
            Ok(())
        },
        &mut || {},
    )
    .unwrap_err();

    let out = text(out);
    assert!(out.contains("Queue empty. Records written: 2."), "{out}");
    assert!(
        out.contains("Job files removed because they cannot be read: 1."),
        "{out}"
    );
}

#[test]
fn an_unreadable_job_file_that_cannot_be_removed_is_not_an_empty_queue() {
    let dir = tempfile::tempdir().unwrap();
    queue_many(dir.path(), 0);
    let folder = checkpoint::dir_path(dir.path());
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("session-log-record-broken.json"), "not json").unwrap();
    lock_folder(dir.path());
    let mut out = Vec::new();

    run_on_demand_with(
        dir.path(),
        &mut out,
        &mut |_checkpoint, _payload| Ok(()),
        &mut || {},
    )
    .unwrap_err();
    unlock_folder(dir.path());

    let out = text(out);
    assert!(!out.contains("Queue empty"), "{out}");
    assert!(
        out.contains("Job files that cannot be removed: 1."),
        "{out}"
    );
}

#[test]
fn a_pause_with_an_empty_queue_is_not_reported_as_a_pause() {
    let done = Drained {
        paused: true,
        ..Drained::default()
    };
    let out = with_report(|report| summarize(report, &done, Files::default(), Some(0)));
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
        result = conclude(
            report,
            Ok(done),
            Err(anyhow::anyhow!("no folder")),
            Files::default(),
        );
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
        done: Box::new(Drained {
            recorded: 7,
            ..Drained::default()
        }),
        failure: failed("the server refused the write"),
    };
    let mut result = Ok(());
    let out = with_report(|report| {
        result = conclude(
            report,
            Err(stopped),
            Err(anyhow::anyhow!("no folder")),
            Files::default(),
        );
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
    // The failed count is part of the error too.
    assert!(format!("{error:#}").contains("no folder"), "{error:#}");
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
fn a_failed_drain_names_the_jobs_that_a_record_process_holds() {
    let dir = tempfile::tempdir().unwrap();
    let jobs = queue_many(dir.path(), 3);
    let _held = job_lock::take_unfinished(&jobs[0], JobKind::SessionLogRecord)
        .unwrap()
        .unwrap();
    let mut calls = 0;
    let mut out = Vec::new();

    run_on_demand_with(
        dir.path(),
        &mut out,
        &mut |_checkpoint, _payload| {
            calls += 1;
            if calls == 1 {
                Ok(())
            } else {
                Err(failed("the server refused the write"))
            }
        },
        &mut || {},
    )
    .unwrap_err();

    let out = text(out);
    assert!(
        out.contains(
            "Stopped on an error. Records still queued: 2. Held by a running record process: 1."
        ),
        "{out}"
    );
}

#[test]
fn a_job_that_fails_for_the_third_time_is_removed_and_the_drain_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let jobs = queue_many(dir.path(), 2);
    checkpoint::update(&jobs[0], |job| job.attempts = MAX_ATTEMPTS).unwrap();
    let mut calls = 0;
    let mut out = Vec::new();

    let error = run_on_demand_with(
        dir.path(),
        &mut out,
        &mut |_checkpoint, _payload| {
            calls += 1;
            if calls == 1 {
                Err(failed("the payload is refused"))
            } else {
                Ok(())
            }
        },
        &mut || {},
    )
    .unwrap_err();

    let out = text(out);
    assert!(out.contains("Queue empty. Records written: 1."), "{out}");
    assert!(out.contains("Records removed with no write: 1."), "{out}");
    let error = format!("{error:#}");
    assert!(
        error.contains("1 record is removed with no write"),
        "{error}"
    );
}

#[test]
fn a_job_that_another_process_finished_is_not_counted_as_held() {
    let dir = tempfile::tempdir().unwrap();
    let jobs = queue_many(dir.path(), 2);
    let second = jobs[1].clone();

    let done = drain_reporting(
        dir.path(),
        usize::MAX,
        &mut |_checkpoint, _payload| {
            // A record process finishes the second job while the drain records the first.
            std::fs::remove_file(&second).unwrap();
            Ok(())
        },
        &mut || {},
        &mut |_recorded| {},
    )
    .map_err(|stopped| stopped.failure.error)
    .unwrap();

    assert_eq!(done.recorded, 1);
    assert_eq!(done.held, 0);
    assert_eq!(queued(dir.path()), 0);
}

#[test]
fn the_report_names_the_unreadable_files_of_both_reads_and_of_the_run() {
    let done = Drained {
        unreadable: Tally {
            removed: 2,
            ..Tally::default()
        },
        ..Drained::default()
    };
    let mut result = Ok(());
    let out = with_report(|report| {
        // One file from the read before the drain, 2 from the run, and 4 from the read after it.
        let first = Files {
            lost: 1,
            ..Files::default()
        };
        result = conclude(report, Ok(done), Ok(scan(0, 4, 0)), first);
    });
    result.unwrap_err();
    assert!(
        out.contains("Job files removed because they cannot be read: 7."),
        "{out}"
    );
}
