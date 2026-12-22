//! The report when the read of the queue after a drain fails: the counts of the run stand.

use super::super::Drained;
use super::conclude;
use super::leftover::Files;
use super::tests::with_report;

fn report_after_a_failed_read(done: Drained, first: Files) -> String {
    with_report(|report| {
        let _ = conclude(report, Ok(done), Err(anyhow::anyhow!("no folder")), first);
    })
}

#[test]
fn a_file_that_the_run_could_not_read_is_counted_when_the_final_read_fails() {
    let done = Drained {
        unreadable_kept: 1,
        ..Drained::default()
    };

    let out = report_after_a_failed_read(done, Files::default());

    assert!(
        out.contains("Job files that cannot be read now and stay queued: 1."),
        "{out}"
    );
}

#[test]
fn the_files_of_the_first_read_and_of_the_run_add_up_when_the_final_read_fails() {
    let done = Drained {
        unreadable: 1,
        unreadable_kept: 1,
        ..Drained::default()
    };
    let first = Files {
        lost: 2,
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
