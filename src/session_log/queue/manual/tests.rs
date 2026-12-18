use std::path::Path;

use crate::hook_run::session_state::try_lock_state_file;

use super::super::tests::{failed, queue_at_with_id};
use super::super::{DRAIN_LOCK, MAX_DRAIN_PER_RUN, pending_records};
use super::{PROGRESS_EVERY, run_on_demand_with};

/// Queue `count` records, each with its own time and request id.
fn queue_many(dir: &Path, count: usize) {
    for i in 0..count {
        let ts = format!("2026-12-04T04:{:02}:{:02}Z", i / 60, i % 60);
        queue_at_with_id(dir, &ts, &format!("id-{i}"));
    }
}

fn queued(dir: &Path) -> usize {
    pending_records(dir).unwrap().len()
}

fn text(out: Vec<u8>) -> String {
    String::from_utf8(out).unwrap()
}

#[test]
fn a_drain_on_demand_empties_a_queue_larger_than_the_cap_of_one_run() {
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
fn a_drain_on_demand_reports_progress_every_few_records() {
    let dir = tempfile::tempdir().unwrap();
    queue_many(dir.path(), 120);
    let mut out = Vec::new();

    run_on_demand_with(
        dir.path(),
        &mut out,
        &mut |_checkpoint, _payload| Ok(()),
        &mut || {},
    )
    .unwrap();

    let out = text(out);
    assert_eq!(PROGRESS_EVERY, 25);
    assert!(out.contains("Recorded 25 of 120."), "{out}");
    assert!(out.contains("Recorded 100 of 120."), "{out}");
    assert!(!out.contains("Recorded 24 of"), "{out}");
    assert!(!out.contains("Recorded 26 of"), "{out}");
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
        out.contains("Stopped on a failed record. Records still queued: 100."),
        "{out}"
    );
}

#[test]
fn a_paused_memory_write_ends_the_drain_and_keeps_the_queue() {
    let dir = tempfile::tempdir().unwrap();
    queue_many(dir.path(), 5);
    let mut out = Vec::new();

    run_on_demand_with(
        dir.path(),
        &mut out,
        &mut |_checkpoint, _payload| {
            Err(crate::session_log::Failure {
                notice: "n",
                error: anyhow::Error::new(crate::hook_run::recall_breaker::Skipped),
            })
        },
        &mut || {},
    )
    .unwrap();

    assert_eq!(queued(dir.path()), 5);
    let out = text(out);
    assert!(
        out.contains("Stopped because memory writes are paused. Records still queued: 5."),
        "{out}"
    );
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
    assert!(
        out.contains("Another drain holds the lock, so this one exits."),
        "{out}"
    );
}

#[test]
fn a_drain_pauses_after_each_record_so_writes_keep_the_pace() {
    let dir = tempfile::tempdir().unwrap();
    queue_many(dir.path(), 30);
    let mut pauses = 0;
    let mut out = Vec::new();

    run_on_demand_with(
        dir.path(),
        &mut out,
        &mut |_checkpoint, _payload| Ok(()),
        &mut || pauses += 1,
    )
    .unwrap();

    assert_eq!(pauses, 30);
}

#[test]
fn a_drain_holds_the_lock_while_it_runs_and_frees_it_after() {
    let dir = tempfile::tempdir().unwrap();
    queue_many(dir.path(), 1);
    let state = dir.path().to_path_buf();
    let mut out = Vec::new();

    run_on_demand_with(
        dir.path(),
        &mut out,
        &mut |_checkpoint, _payload| {
            let second = try_lock_state_file(&state, DRAIN_LOCK, "test").unwrap();
            assert!(second.is_none(), "the lock must be held during the drain");
            Ok(())
        },
        &mut || {},
    )
    .unwrap();

    let after = try_lock_state_file(dir.path(), DRAIN_LOCK, "test").unwrap();
    assert!(after.is_some(), "the lock must be free after the drain");
}
