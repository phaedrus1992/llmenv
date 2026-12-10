#![expect(clippy::expect_used, reason = "test scaffolding")]
//! `llmenv doctor --replay-jobs` (#4266): the report for an empty and for a damaged checkpoint folder.

use std::fs;

use crate::support::isolated_llmenv_cmd;

#[test]
fn replay_jobs_says_that_no_job_gave_up_when_the_folder_is_empty() {
    let dir = tempfile::TempDir::new().expect("temp dir");

    let output = isolated_llmenv_cmd(dir.path())
        .args(["doctor", "--replay-jobs"])
        .output()
        .expect("run llmenv doctor --replay-jobs");

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(
        stderr.contains("No background job has given up"),
        "{stderr}"
    );
}

#[test]
fn replay_jobs_fails_and_names_a_checkpoint_that_it_cannot_read() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let folder = dir.path().join("checkpoints");
    fs::create_dir_all(&folder).expect("create the checkpoint folder");
    fs::write(folder.join("broken.json"), "{ not json").expect("write a damaged checkpoint");

    let output = isolated_llmenv_cmd(dir.path())
        .args(["doctor", "--replay-jobs"])
        .output()
        .expect("run llmenv doctor --replay-jobs");

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(stderr.contains("broken.json"), "{stderr}");
    assert!(
        stderr.contains("1 checkpoint(s) were not reset"),
        "{stderr}"
    );
}
