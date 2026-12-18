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
