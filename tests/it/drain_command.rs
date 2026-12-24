#![expect(clippy::expect_used, reason = "test scaffolding")]
//! `llmenv drain` on an empty queue (#4495). The cases with queued records need a memory
//! backend, so the unit tests of `session_log::queue::manual` cover them with a fake record call.

use crate::support::isolated_llmenv_cmd;

#[test]
fn an_empty_queue_drains_with_a_report_and_exit_zero() {
    let dir = tempfile::TempDir::new().expect("temp dir");

    let output = isolated_llmenv_cmd(dir.path())
        .arg("drain")
        .output()
        .expect("run llmenv drain");

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "stderr: {output:?}");
    assert!(stdout.contains("Queued records: 0."), "{stdout}");
    assert!(
        stdout.contains("Queue empty. Records written: 0."),
        "{stdout}"
    );
}

#[test]
fn a_drain_exits_with_zero_and_says_so_when_another_drain_holds_the_lock() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    // The detached drainer holds this lock file while it runs.
    let lock = std::fs::File::create(dir.path().join("transcript-drain.lock")).expect("lock file");
    lock.lock().expect("take the lock");

    let output = isolated_llmenv_cmd(dir.path())
        .arg("drain")
        .output()
        .expect("run llmenv drain");

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{output:?}");
    assert!(
        stdout.contains("Another drain holds the lock, so this one exits."),
        "{stdout}"
    );
}

#[test]
fn a_drain_that_loses_a_record_exits_with_an_error_after_its_report() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let queue = dir.path().join("checkpoints");
    std::fs::create_dir_all(&queue).expect("queue folder");
    std::fs::write(queue.join("session-log-record-broken.json"), "not json").expect("job file");

    let output = isolated_llmenv_cmd(dir.path())
        .arg("drain")
        .output()
        .expect("run llmenv drain");

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{output:?}");
    assert!(
        stdout.contains("Job files removed because they cannot be read: 1."),
        "{stdout}"
    );
    assert!(stderr.contains("1 record is lost"), "{stderr}");
}

#[test]
fn a_relative_state_folder_is_refused_with_the_fix() {
    let dir = tempfile::TempDir::new().expect("temp dir");

    // The drain moves into the project of each job, so a relative folder would name another one.
    let output = isolated_llmenv_cmd(dir.path())
        .env("LLMENV_STATE_DIR", "relative-state")
        .current_dir(dir.path())
        .arg("drain")
        .output()
        .expect("run llmenv drain");

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{output:?}");
    assert!(stderr.contains("relative-state"), "{stderr}");
    assert!(
        stderr.contains("set LLMENV_STATE_DIR to an absolute path"),
        "{stderr}"
    );
}
