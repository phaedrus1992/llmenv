//! What `CorruptJobs::settle` does with a file that fails its first read.

use super::{CorruptJobs, FileFate};
use crate::hook_run::checkpoint::{self, JobKind};
use crate::session_log::queue::test_support::mode;

#[test]
fn a_file_that_reads_now_stays_and_counts_as_kept() {
    let dir = tempfile::tempdir().unwrap();
    // The first read failed, and a writer replaced the file with a valid job after that.
    let job = checkpoint::begin(
        Some(dir.path()),
        JobKind::SessionLogRecord,
        &serde_json::json!({}),
        Some("session-1"),
    )
    .unwrap();
    let mut jobs = CorruptJobs::new();

    assert_eq!(jobs.settle(&job), FileFate::Kept);

    assert!(job.exists(), "a file that reads now stays");
}

#[test]
fn an_unreadable_file_of_another_kind_is_not_counted_as_kept() {
    let dir = tempfile::tempdir().unwrap();
    let job = dir.path().join("consolidation-1.json");
    std::fs::write(&job, "{}").unwrap();
    mode(&job, 0o000);
    let mut jobs = CorruptJobs::new();

    let fate = jobs.settle(&job);

    mode(&job, 0o600);
    assert_eq!(fate, FileFate::Untouched);
    assert!(job.exists(), "a file of another kind stays");
}

/// #4642: the file stays, and the drain still says that work is left.
#[test]
fn a_bad_file_with_the_record_prefix_and_another_key_counts_as_kept() {
    let dir = tempfile::tempdir().unwrap();
    let job = dir.path().join("session-log-record-a-b.json");
    std::fs::write(&job, "not json").unwrap();
    let mut jobs = CorruptJobs::new();

    assert_eq!(jobs.settle(&job), FileFate::Kept);

    assert!(job.exists());
}

/// The notice names the file, because a check of the folder permissions does not fix it.
#[test]
fn a_damaged_record_with_another_key_is_named_in_a_notice() {
    let dir = tempfile::tempdir().unwrap();
    let job = dir.path().join("session-log-record-c-d.json");
    std::fs::write(&job, "not json").unwrap();

    let mut jobs = CorruptJobs::new();
    jobs.settle(&job);
    drop(jobs);

    crate::agent_notice::assert_noticed(&["session-log-record-c-d.json", "inspect the file"]);
}
