#![expect(clippy::unwrap_used, reason = "test scaffolding")]
//! A task added while another is in progress is its sub-task (#2902).

use tempfile::TempDir;

use crate::support::isolated_llmenv_cmd as llmenv;

fn run(dir: &std::path::Path, args: &[&str]) -> (bool, String) {
    let out = llmenv(dir).args(args).output().unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), text)
}

fn ok(dir: &std::path::Path, args: &[&str]) -> String {
    let (success, text) = run(dir, args);
    assert!(success, "{args:?}: {text}");
    text
}

#[test]
fn a_step_added_under_a_running_step_starts_at_once() {
    let dir = TempDir::new().unwrap();
    let path = dir.path();
    ok(
        path,
        &[
            "task", "session", "start", "work", "--task", "parent", "--task", "next",
        ],
    );
    ok(path, &["task", "start", "parent"]);

    let added = ok(path, &["task", "add", "analyzer"]);

    assert!(added.contains("sub-task of 'parent'"), "{added}");
    ok(path, &["task", "start", "analyzer"]);
    let beside = ok(path, &["task", "add", "beside", "--parallel"]);
    assert!(!beside.contains("sub-task"), "{beside}");
}

#[test]
fn finish_names_the_open_sub_tasks_of_a_done_task() {
    let dir = TempDir::new().unwrap();
    let path = dir.path();
    ok(
        path,
        &["task", "session", "start", "work", "--task", "parent"],
    );
    ok(path, &["task", "start", "parent"]);
    ok(path, &["task", "add", "left"]);
    ok(path, &["task", "done", "parent", "--force"]);

    let (success, text) = run(path, &["task", "session", "finish", "work"]);

    assert!(!success, "{text}");
    assert!(
        text.contains("open sub-tasks of done tasks: left"),
        "{text}"
    );
}
