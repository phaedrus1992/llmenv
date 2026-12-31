//! The report when the read of the queue after a drain fails: the counts of the run stand.

use super::super::Drained;
use super::super::corrupt::Tally;
use super::super::pending::Scan;
use super::conclude;
use super::tests::with_report;
use crate::hook_run::checkpoint::{Checkpoint, JobKind};

fn report_after_a_failed_read(done: Drained, first: Tally) -> String {
    with_report(|report| {
        let _ = conclude(report, Ok(done), Err(anyhow::anyhow!("no folder")), first);
    })
}

#[test]
fn a_file_that_the_run_could_not_read_is_counted_when_the_final_read_fails() {
    let done = Drained {
        unreadable: Tally {
            kept: 1,
            ..Tally::default()
        },
        ..Drained::default()
    };

    let out = report_after_a_failed_read(done, Tally::default());

    assert!(
        out.contains("Job files that cannot be read now and stay queued: 1."),
        "{out}"
    );
}

#[test]
fn the_files_of_the_first_read_and_of_the_run_add_up_when_the_final_read_fails() {
    let done = Drained {
        unreadable: Tally {
            removed: 1,
            kept: 1,
            ..Tally::default()
        },
        ..Drained::default()
    };
    let first = Tally {
        removed: 2,
        stuck: 0,
        kept: 1,
    };

    let out = report_after_a_failed_read(done, first);

    assert!(
        out.contains("Job files removed because they cannot be read: 3."),
        "{out}"
    );
    assert!(
        out.contains("Job files that cannot be read now and stay queued: 2."),
        "{out}"
    );
}

#[test]
fn the_files_that_a_listing_of_the_run_met_count_when_the_final_read_fails() {
    let done = Drained {
        listed: Tally {
            stuck: 2,
            kept: 1,
            ..Tally::default()
        },
        ..Drained::default()
    };

    let out = report_after_a_failed_read(done, Tally::default());

    assert!(
        out.contains("Job files that cannot be removed: 2."),
        "{out}"
    );
    assert!(
        out.contains("Job files that cannot be read now and stay queued: 1."),
        "{out}"
    );
}

#[test]
fn the_same_files_in_the_first_read_and_a_listing_count_once() {
    let done = Drained {
        listed: Tally {
            stuck: 2,
            kept: 1,
            ..Tally::default()
        },
        ..Drained::default()
    };
    let first = Tally {
        removed: 0,
        stuck: 3,
        kept: 1,
    };

    let out = report_after_a_failed_read(done, first);

    assert!(
        out.contains("Job files that cannot be removed: 3."),
        "{out}"
    );
    assert!(
        out.contains("Job files that cannot be read now and stay queued: 1."),
        "{out}"
    );
}

/// #4655: a job that cannot be checked is named, so a second drain is not the only advice.
#[test]
fn a_job_that_cannot_be_checked_names_doctor() {
    let done = Drained {
        unchecked: 2,
        ..Drained::default()
    };

    let text = super::waiting(&done);

    assert!(text.contains("cannot be checked: 2"), "{text}");
    assert!(text.contains("llmenv doctor"), "{text}");
}

/// #4640: a file that stayed and that another process removed later is not taken off the queue.
#[test]
fn a_stuck_file_that_is_gone_does_not_hide_a_queued_record() {
    let queued = Checkpoint::new(JobKind::SessionLogRecord, serde_json::json!({}), None);
    let done = Drained {
        recorded: 0,
        stuck: 1,
        left_behind: vec!["gone.json".into()],
        ..Drained::default()
    };
    let last = Scan {
        jobs: vec![("other.json".into(), queued)],
        files: Tally::default(),
    };

    let out = with_report(|report| {
        let _ = conclude(report, Ok(done), Ok(last), Tally::default());
    });

    assert!(out.contains("Records still queued: 1."), "{out}");
}
