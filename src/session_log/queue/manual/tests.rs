use std::path::{Path, PathBuf};

use serde_json::json;

use crate::hook_run::checkpoint::{self, JobKind};
use crate::hook_run::job_lock;
use crate::hook_run::session_state::try_lock_state_file;
use crate::session_log::Failure;

use super::super::pending::pending_records;
use super::super::tests::{failed, queue_at_with_id};
use super::super::{DRAIN_LOCK, MAX_DRAIN_PER_RUN};
use super::run_on_demand_with;

/// Queue `count` records, each with its own time and request id. Returns their job files.
pub(super) fn queue_many(dir: &Path, count: usize) -> Vec<PathBuf> {
    (0..count)
        .map(|i| {
            let ts = format!("2026-12-04T04:{:02}:{:02}Z", i / 60, i % 60);
            queue_at_with_id(dir, &ts, &format!("id-{i}"))
        })
        .collect()
}

pub(super) fn queued(dir: &Path) -> usize {
    pending_records(dir).unwrap().len()
}

pub(super) fn text(out: Vec<u8>) -> String {
    String::from_utf8(out).unwrap()
}

/// The counts in the `Recorded N so far.` lines, in order.
fn progress_counts(out: &str) -> Vec<usize> {
    out.lines()
        .filter_map(|line| line.strip_prefix("Recorded ")?.strip_suffix(" so far."))
        .map(|n| n.parse().unwrap())
        .collect()
}

/// Run a drain whose record call always succeeds. Returns the report.
pub(super) fn drain_all_ok(dir: &Path) -> String {
    let mut out = Vec::new();
    run_on_demand_with(
        dir,
        &mut out,
        &mut |_checkpoint, _payload| Ok(()),
        &mut || {},
    )
    .unwrap();
    text(out)
}

/// Run a drain whose record call always succeeds, and that ends with work left, so it exits with
/// an error. Returns the report.
pub(super) fn drain_unfinished(dir: &Path) -> String {
    let mut out = Vec::new();
    run_on_demand_with(
        dir,
        &mut out,
        &mut |_checkpoint, _payload| Ok(()),
        &mut || {},
    )
    .unwrap_err();
    text(out)
}

fn lock_is_free(dir: &Path) -> bool {
    try_lock_state_file(dir, DRAIN_LOCK, "test")
        .unwrap()
        .is_some()
}

/// A writer that fails on every write, as a closed pipe does.
struct ClosedPipe;

impl std::io::Write for ClosedPipe {
    fn write(&mut self, _buf: &[u8]) -> std::io::Result<usize> {
        Err(std::io::Error::other("the pipe is closed"))
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_queue_larger_than_the_cap_of_the_detached_drain_is_emptied_in_one_run() {
    let dir = tempfile::tempdir().unwrap();
    let count = MAX_DRAIN_PER_RUN * 2 + 20;
    queue_many(dir.path(), count);
    let mut recorded = 0;
    let mut out = Vec::new();

    run_on_demand_with(
        dir.path(),
        &mut out,
        &mut |_checkpoint, _payload| {
            recorded += 1;
            Ok(())
        },
        &mut || {},
    )
    .unwrap();

    assert_eq!(recorded, count);
    assert_eq!(queued(dir.path()), 0);
    let out = text(out);
    assert!(out.contains("Queued records: 120."), "{out}");
    assert!(out.contains("Queue empty. Records written: 120."), "{out}");
}

#[test]
fn a_drain_records_the_events_in_the_order_that_they_happened() {
    let dir = tempfile::tempdir().unwrap();
    queue_at_with_id(dir.path(), "2026-12-04T04:00:03Z", "third");
    queue_at_with_id(dir.path(), "2026-12-04T04:00:01Z", "first");
    queue_at_with_id(dir.path(), "2026-12-04T04:00:02Z", "second");
    let mut times = Vec::new();

    run_on_demand_with(
        dir.path(),
        &mut Vec::new(),
        &mut |_checkpoint, payload| {
            times.push(payload.event.ts);
            Ok(())
        },
        &mut || {},
    )
    .unwrap();

    assert_eq!(
        times,
        [
            "2026-12-04T04:00:01Z",
            "2026-12-04T04:00:02Z",
            "2026-12-04T04:00:03Z"
        ]
    );
}

#[test]
fn progress_lines_come_every_25_records_and_not_at_the_end() {
    let dir = tempfile::tempdir().unwrap();
    queue_many(dir.path(), 120);
    assert_eq!(
        progress_counts(&drain_all_ok(dir.path())),
        [25, 50, 75, 100]
    );

    let dir = tempfile::tempdir().unwrap();
    queue_many(dir.path(), 25);
    assert_eq!(progress_counts(&drain_all_ok(dir.path())), [25]);

    let dir = tempfile::tempdir().unwrap();
    queue_many(dir.path(), 24);
    assert!(progress_counts(&drain_all_ok(dir.path())).is_empty());
}

#[test]
fn a_failed_first_write_stops_the_drain_and_leaves_the_queue() {
    let dir = tempfile::tempdir().unwrap();
    queue_many(dir.path(), 100);
    let mut calls = 0;
    let mut out = Vec::new();

    let error = run_on_demand_with(
        dir.path(),
        &mut out,
        &mut |_checkpoint, _payload| {
            calls += 1;
            Err(failed("the server refused the write"))
        },
        &mut || {},
    )
    .unwrap_err();

    assert_eq!(calls, 1, "the drain must stop on the first failure");
    assert_eq!(queued(dir.path()), 100, "no job may leave the queue");
    assert!(format!("{error:#}").contains("the server refused the write"));
    let out = text(out);
    assert!(
        out.contains("Stopped on an error. Records still queued: 100."),
        "{out}"
    );
    assert!(
        lock_is_free(dir.path()),
        "the lock must be free after an error"
    );
}

#[test]
fn a_paused_memory_write_ends_the_drain_and_keeps_the_queue() {
    let dir = tempfile::tempdir().unwrap();
    queue_many(dir.path(), 5);
    let mut out = Vec::new();

    let error = run_on_demand_with(
        dir.path(),
        &mut out,
        &mut |_checkpoint, _payload| {
            Err(Failure {
                notice: "n",
                error: anyhow::Error::new(crate::hook_run::recall_breaker::Skipped),
            })
        },
        &mut || {},
    )
    .unwrap_err();

    // A script that runs `llmenv drain && next` must see that the queue is not empty.
    assert!(
        format!("{error:#}").contains("memory writes are paused, so 5 records stay queued"),
        "{error:#}"
    );
    assert_eq!(queued(dir.path()), 5);
    let out = text(out);
    assert!(out.contains("Records written: 0."), "{out}");
    assert!(
        out.contains("Stopped because memory writes are paused. Records still queued: 5."),
        "{out}"
    );
    assert!(
        lock_is_free(dir.path()),
        "the lock must be free after a pause"
    );
}

#[test]
fn a_job_held_by_a_record_process_is_left_and_not_called_a_pause() {
    let dir = tempfile::tempdir().unwrap();
    let jobs = queue_many(dir.path(), 3);
    let _held = job_lock::take_unfinished(&jobs[1], JobKind::SessionLogRecord)
        .unwrap()
        .unwrap();
    let mut calls = 0;
    let mut out = Vec::new();

    run_on_demand_with(
        dir.path(),
        &mut out,
        &mut |_checkpoint, _payload| {
            calls += 1;
            Ok(())
        },
        &mut || {},
    )
    .unwrap_err();

    assert_eq!(calls, 2, "the held job is left to its record process");
    assert_eq!(queued(dir.path()), 1);
    let out = text(out);
    assert!(out.contains("Records written: 2."), "{out}");
    assert!(
        out.contains("Records still queued: 1. Held by a running record process: 1."),
        "{out}"
    );
    assert!(!out.contains("paused"), "{out}");
}

#[test]
fn a_job_removed_with_no_write_is_not_counted_as_written() {
    let dir = tempfile::tempdir().unwrap();
    queue_many(dir.path(), 3);
    // A payload that cannot be read is removed. It must not count as a written record.
    checkpoint::begin(
        Some(dir.path()),
        JobKind::SessionLogRecord,
        &json!({ "bogus": 1 }),
        Some("session-1"),
    )
    .unwrap();
    let mut calls = 0;
    let mut out = Vec::new();

    run_on_demand_with(
        dir.path(),
        &mut out,
        &mut |_checkpoint, _payload| {
            calls += 1;
            Ok(())
        },
        &mut || {},
    )
    .unwrap();

    assert_eq!(calls, 3);
    assert_eq!(queued(dir.path()), 0);
    let out = text(out);
    assert!(out.contains("Queue empty. Records written: 3."), "{out}");
    assert!(out.contains("Records removed with no write: 1."), "{out}");
}

#[test]
fn a_second_drain_exits_and_says_that_another_drain_runs() {
    let dir = tempfile::tempdir().unwrap();
    queue_many(dir.path(), 3);
    let _held = try_lock_state_file(dir.path(), DRAIN_LOCK, "test")
        .unwrap()
        .unwrap();
    let mut calls = 0;
    let mut out = Vec::new();

    run_on_demand_with(
        dir.path(),
        &mut out,
        &mut |_checkpoint, _payload| {
            calls += 1;
            Ok(())
        },
        &mut || {},
    )
    .unwrap();

    assert_eq!(calls, 0, "the second drain must record nothing");
    assert_eq!(queued(dir.path()), 3);
    let out = text(out);
    assert!(out.contains("Another drain holds the lock"), "{out}");
}

#[test]
fn a_drain_holds_the_lock_while_it_runs_and_frees_it_after() {
    let dir = tempfile::tempdir().unwrap();
    queue_many(dir.path(), 1);
    let state = dir.path().to_path_buf();

    run_on_demand_with(
        dir.path(),
        &mut Vec::new(),
        &mut |_checkpoint, _payload| {
            let second = try_lock_state_file(&state, DRAIN_LOCK, "test").unwrap();
            assert!(second.is_none(), "the lock must be held during the drain");
            Ok(())
        },
        &mut || {},
    )
    .unwrap();

    assert!(
        lock_is_free(dir.path()),
        "the lock must be free after the drain"
    );
}

#[test]
fn a_closed_stdout_does_not_stop_the_records_and_is_reported_at_the_end() {
    let dir = tempfile::tempdir().unwrap();
    queue_many(dir.path(), 3);
    let mut calls = 0;

    let error = run_on_demand_with(
        dir.path(),
        &mut ClosedPipe,
        &mut |_checkpoint, _payload| {
            calls += 1;
            Ok(())
        },
        &mut || {},
    )
    .unwrap_err();

    assert_eq!(calls, 3, "a closed pipe must not stop the writes");
    assert_eq!(queued(dir.path()), 0);
    assert!(
        format!("{error:#}").contains("cannot write the drain report to stdout"),
        "{error:#}"
    );
}

#[test]
fn a_closed_stdout_does_not_hide_a_failed_record() {
    let dir = tempfile::tempdir().unwrap();
    queue_many(dir.path(), 2);

    let error = run_on_demand_with(
        dir.path(),
        &mut ClosedPipe,
        &mut |_checkpoint, _payload| Err(failed("the server refused the write")),
        &mut || {},
    )
    .unwrap_err();

    assert!(
        format!("{error:#}").contains("the server refused the write"),
        "{error:#}"
    );
    assert!(
        format!("{error:#}").contains("cannot write the drain report to stdout"),
        "the failed report is part of the error: {error:#}"
    );
    assert_eq!(queued(dir.path()), 2);
}
