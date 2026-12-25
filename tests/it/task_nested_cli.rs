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

#[test]
fn planned_steps_and_successors_stay_in_the_queue() {
    let dir = TempDir::new().unwrap();
    let path = dir.path();
    ok(
        path,
        &["task", "session", "start", "work", "--task", "parent"],
    );
    ok(path, &["task", "start", "parent"]);

    let after = ok(path, &["task", "add", "verify", "--after", "parent"]);
    assert!(!after.contains("sub-task"), "{after}");
    ok(
        path,
        &[
            "task", "session", "start", "--resume", "work", "--task", "planned",
        ],
    );
    let (early, text) = run(path, &["task", "start", "planned"]);
    assert!(!early, "{text}");
    ok(path, &["task", "done", "parent"]);
}

#[test]
fn a_cleared_parent_and_a_dropped_link_leave_tasks_that_start() {
    let dir = TempDir::new().unwrap();
    let path = dir.path();
    ok(
        path,
        &["task", "session", "start", "work", "--task", "parent"],
    );
    ok(path, &["task", "start", "parent"]);
    ok(path, &["task", "add", "kept"]);
    ok(path, &["task", "add", "moved"]);

    ok(path, &["task", "edit", "moved", "--no-parent"]);
    ok(path, &["task", "clear", "parent"]);

    ok(path, &["task", "start", "kept"]);
    ok(path, &["task", "done", "kept"]);
    ok(path, &["task", "start", "moved"]);
}

#[test]
fn an_unreadable_task_file_does_not_stop_an_add() {
    let dir = TempDir::new().unwrap();
    let path = dir.path();
    ok(
        path,
        &["task", "session", "start", "work", "--task", "parent"],
    );
    let store = walk_for(path, "parent.json").unwrap();
    std::fs::write(store.with_file_name("broken.json"), "{").unwrap();

    ok(path, &["task", "add", "more"]);
}

#[test]
fn clearing_an_open_parent_releases_its_sub_task() {
    let dir = TempDir::new().unwrap();
    let path = dir.path();
    ok(
        path,
        &["task", "session", "start", "work", "--task", "parent"],
    );
    ok(path, &["task", "add", "part", "--child-of", "parent"]);

    ok(path, &["task", "clear", "parent"]);

    ok(path, &["task", "start", "part"]);
}

fn walk_for(dir: &std::path::Path, name: &str) -> Option<std::path::PathBuf> {
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = walk_for(&path, name) {
                return Some(found);
            }
        } else if path.file_name().is_some_and(|n| n == name) {
            return Some(path);
        }
    }
    None
}
