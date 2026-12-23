//! What `CorruptJobs::settle` does with a file that fails its first read.

use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;

use super::{CorruptJobs, FileFate};
use crate::hook_run::checkpoint::{self, JobKind};

fn mode(path: &Path, bits: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(bits)).unwrap();
}

fn no_counts(jobs: &CorruptJobs) -> bool {
    jobs.files_removed == 0 && jobs.files_stuck == 0 && jobs.files_kept == 0
}

#[test]
fn a_file_that_reads_now_is_left_alone_and_not_counted() {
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

    assert_eq!(jobs.settle(&job), FileFate::Untouched);

    assert!(job.exists(), "a file that reads now stays");
    assert!(no_counts(&jobs));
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
    assert!(no_counts(&jobs), "this drain does not own the file");
}
