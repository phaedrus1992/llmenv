#![expect(clippy::unwrap_used, clippy::expect_used, reason = "test scaffolding")]
//! Integration/smoke tests for `llmenv task` (#231, reworked for mandatory
//! sessions — docs/superpowers/specs/2026-07-21-task-project-scoping-design.md).
//!
//! Drives the compiled binary end to end via `assert_cmd`, covering the full
//! CLI surface (add/start/done/ls/show/note/wait/block/clear + session
//! start/finish/show/ls), nesting via `--parent`, prefix addressing, the
//! mandatory-session enforcement, and the resume/replace/new checkpoint.
//! Unit-level coverage (slug generation, state transitions, session store
//! logic, proptest invariants) lives in `src/task/`'s own test modules.
//!
//! Every test runs with cwd = the repo root (assert_cmd's default), so the
//! resolved project tag is the same for all `llmenv task` calls within a
//! test; sessions are isolated per test via a temp `LLMENV_STATE_DIR`.

use predicates::prelude::PredicateBooleanExt;
use tempfile::TempDir;

use crate::support::isolated_llmenv_cmd as llmenv;

/// Start a session so subsequent `task add` calls auto-resolve to it.
fn start_session(dir: &std::path::Path, name: &str) {
    llmenv(dir)
        .args(["task", "session", "start", name])
        .assert()
        .success();
}

#[test]
fn full_lifecycle_add_start_note_done() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");

    llmenv(dir.path())
        .args(["task", "add", "Ship the release"])
        .assert()
        .success()
        .stdout(predicates::str::contains("Added task"));

    let ls_json = llmenv(dir.path())
        .args(["task", "ls", "--format", "json", "--all"])
        .output()
        .unwrap();
    assert!(ls_json.status.success());
    let tasks: serde_json::Value = serde_json::from_slice(&ls_json.stdout).unwrap();
    assert_eq!(tasks.as_array().unwrap().len(), 1);
    assert_eq!(tasks[0]["state"], "open");

    llmenv(dir.path())
        .args(["task", "start", "ship-the-release"])
        .assert()
        .success()
        .stdout(predicates::str::contains("Started"));

    llmenv(dir.path())
        .args(["task", "note", "ship-the-release", "halfway there"])
        .assert()
        .success()
        .stdout(predicates::str::contains("Noted"));

    let show_json = llmenv(dir.path())
        .args(["task", "show", "ship-the-release"])
        .output()
        .unwrap();
    assert!(show_json.status.success());
    let task: serde_json::Value = serde_json::from_slice(&show_json.stdout).unwrap();
    assert_eq!(task["state"], "wip");
    assert_eq!(task["notes"][0]["text"], "halfway there");

    llmenv(dir.path())
        .args(["task", "done", "ship-the-release"])
        .assert()
        .success()
        .stdout(predicates::str::contains("Completed"));

    let final_ls = llmenv(dir.path())
        .args(["task", "ls", "--format", "json", "--all"])
        .output()
        .unwrap();
    let tasks: serde_json::Value = serde_json::from_slice(&final_ls.stdout).unwrap();
    assert_eq!(tasks[0]["state"], "done");
}

#[test]
fn note_reads_from_stdin_when_text_omitted() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Piped note task"])
        .assert()
        .success();

    llmenv(dir.path())
        .args(["task", "note", "piped-note-task"])
        .write_stdin("note via stdin")
        .assert()
        .success();

    let show = llmenv(dir.path())
        .args(["task", "show", "piped-note-task"])
        .output()
        .unwrap();
    let task: serde_json::Value = serde_json::from_slice(&show.stdout).unwrap();
    assert_eq!(task["notes"][0]["text"], "note via stdin");
}

#[test]
fn prefix_addressing_resolves_unambiguous_prefix() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Distinctive title here"])
        .assert()
        .success();

    llmenv(dir.path())
        .args(["task", "start", "distinctive"])
        .assert()
        .success();
}

#[test]
fn ambiguous_prefix_fails_with_candidate_list() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Fix login timeout"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Fix logout crash"])
        .assert()
        .success();

    llmenv(dir.path())
        .args(["task", "start", "fix-log"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("fix-login-timeout"))
        .stderr(predicates::str::contains("fix-logout-crash"));
}

#[test]
fn start_on_unknown_task_fails() {
    let dir = TempDir::new().unwrap();
    llmenv(dir.path())
        .args(["task", "start", "no-such-task"])
        .assert()
        .failure();
}

#[test]
fn add_with_unknown_parent_fails() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Orphan", "--parent", "no-such-parent"])
        .assert()
        .failure();
}

#[test]
fn block_on_unknown_target_fails() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Lonely task"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "block", "lonely-task", "--on", "ghost"])
        .assert()
        .failure();
}

// --- Edit (#930) ---

#[test]
fn edit_retitles_a_task() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Original title", "--no-parent"])
        .assert()
        .success();

    llmenv(dir.path())
        .args(["task", "edit", "original-title", "--title", "New title"])
        .assert()
        .success()
        .stdout(predicates::str::contains("Updated"));

    let show = llmenv(dir.path())
        .args(["task", "show", "original-title"])
        .output()
        .unwrap();
    let task: serde_json::Value = serde_json::from_slice(&show.stdout).unwrap();
    assert_eq!(task["title"], "New title");
}

#[test]
fn edit_sets_and_clears_parent() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Parent", "--no-parent"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Child", "--no-parent"])
        .assert()
        .success();

    llmenv(dir.path())
        .args(["task", "edit", "child", "--parent", "parent"])
        .assert()
        .success();
    let show = llmenv(dir.path())
        .args(["task", "show", "child"])
        .output()
        .unwrap();
    let task: serde_json::Value = serde_json::from_slice(&show.stdout).unwrap();
    assert_eq!(task["parent"], "parent");

    llmenv(dir.path())
        .args(["task", "edit", "child", "--no-parent"])
        .assert()
        .success();
    let show = llmenv(dir.path())
        .args(["task", "show", "child"])
        .output()
        .unwrap();
    let task: serde_json::Value = serde_json::from_slice(&show.stdout).unwrap();
    assert_eq!(task["parent"], serde_json::Value::Null);
}

#[test]
fn edit_parent_and_no_parent_flags_conflict() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Solo", "--no-parent"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "edit", "solo", "--parent", "solo", "--no-parent"])
        .assert()
        .failure();
}

#[test]
fn edit_parent_to_unknown_id_fails() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Solo", "--no-parent"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "edit", "solo", "--parent", "no-such-task"])
        .assert()
        .failure();
}

#[test]
fn edit_parent_creating_a_cycle_fails() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "A", "--no-parent"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "B", "--parent", "a"])
        .assert()
        .success();

    // A -> B already; making A's parent B would make A its own ancestor.
    llmenv(dir.path())
        .args(["task", "edit", "a", "--parent", "b"])
        .assert()
        .failure();
}

#[test]
fn edit_adds_and_removes_blocked_on() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Blocker", "--no-parent"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Blocked", "--no-parent"])
        .assert()
        .success();

    llmenv(dir.path())
        .args(["task", "edit", "blocked", "--block-on", "blocker"])
        .assert()
        .success();
    let show = llmenv(dir.path())
        .args(["task", "show", "blocked"])
        .output()
        .unwrap();
    let task: serde_json::Value = serde_json::from_slice(&show.stdout).unwrap();
    assert_eq!(task["blocked_on"][0], "blocker");

    llmenv(dir.path())
        .args(["task", "edit", "blocked", "--unblock", "blocker"])
        .assert()
        .success();
    let show = llmenv(dir.path())
        .args(["task", "show", "blocked"])
        .output()
        .unwrap();
    let task: serde_json::Value = serde_json::from_slice(&show.stdout).unwrap();
    assert!(task["blocked_on"].as_array().unwrap().is_empty());
}

#[test]
fn edit_block_on_self_fails() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Solo", "--no-parent"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "edit", "solo", "--block-on", "solo"])
        .assert()
        .failure();
}

#[test]
fn edit_add_note_appends_and_delete_note_removes_by_index() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Task", "--no-parent"])
        .assert()
        .success();

    llmenv(dir.path())
        .args(["task", "edit", "task", "--add-note", "first note"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "edit", "task", "--add-note", "second note"])
        .assert()
        .success();

    let show = llmenv(dir.path())
        .args(["task", "show", "task"])
        .output()
        .unwrap();
    let task: serde_json::Value = serde_json::from_slice(&show.stdout).unwrap();
    assert_eq!(task["notes"][0]["text"], "first note");
    assert_eq!(task["notes"][1]["text"], "second note");

    llmenv(dir.path())
        .args(["task", "edit", "task", "--delete-note", "0"])
        .assert()
        .success();
    let show = llmenv(dir.path())
        .args(["task", "show", "task"])
        .output()
        .unwrap();
    let task: serde_json::Value = serde_json::from_slice(&show.stdout).unwrap();
    assert_eq!(task["notes"].as_array().unwrap().len(), 1);
    assert_eq!(task["notes"][0]["text"], "second note");
}

#[test]
fn edit_add_note_reads_from_stdin_when_given_empty() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Task", "--no-parent"])
        .assert()
        .success();

    llmenv(dir.path())
        .args(["task", "edit", "task", "--add-note", ""])
        .write_stdin("note via stdin")
        .assert()
        .success();

    let show = llmenv(dir.path())
        .args(["task", "show", "task"])
        .output()
        .unwrap();
    let task: serde_json::Value = serde_json::from_slice(&show.stdout).unwrap();
    assert_eq!(task["notes"][0]["text"], "note via stdin");
}

#[test]
fn edit_delete_note_by_timestamp() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Task", "--no-parent"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "note", "task", "only note"])
        .assert()
        .success();

    let show = llmenv(dir.path())
        .args(["task", "show", "task"])
        .output()
        .unwrap();
    let task: serde_json::Value = serde_json::from_slice(&show.stdout).unwrap();
    let at = task["notes"][0]["at"].as_str().unwrap().to_string();

    llmenv(dir.path())
        .args(["task", "edit", "task", "--delete-note", &at])
        .assert()
        .success();
    let show = llmenv(dir.path())
        .args(["task", "show", "task"])
        .output()
        .unwrap();
    let task: serde_json::Value = serde_json::from_slice(&show.stdout).unwrap();
    assert!(task["notes"].as_array().unwrap().is_empty());
}

#[test]
fn edit_delete_note_out_of_range_fails() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Task", "--no-parent"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "edit", "task", "--delete-note", "0"])
        .assert()
        .failure();
}

#[test]
fn edit_with_no_flags_is_a_noop_that_succeeds() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Task", "--no-parent"])
        .assert()
        .success();

    llmenv(dir.path())
        .args(["task", "edit", "task"])
        .assert()
        .success();

    let show = llmenv(dir.path())
        .args(["task", "show", "task"])
        .output()
        .unwrap();
    let task: serde_json::Value = serde_json::from_slice(&show.stdout).unwrap();
    assert_eq!(task["title"], "Task");
    assert_eq!(task["parent"], serde_json::Value::Null);
}

#[test]
fn edit_on_unknown_task_fails() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "edit", "no-such-task", "--title", "New"])
        .assert()
        .failure();
}

// --- Nesting scenarios ---

#[test]
fn add_with_parent_links_child_via_cli() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Umbrella project"])
        .assert()
        .success();

    llmenv(dir.path())
        .args([
            "task",
            "add",
            "First subtask",
            "--parent",
            "umbrella-project",
        ])
        .assert()
        .success();

    let show = llmenv(dir.path())
        .args(["task", "show", "first-subtask"])
        .output()
        .unwrap();
    let task: serde_json::Value = serde_json::from_slice(&show.stdout).unwrap();
    assert_eq!(task["parent"], "umbrella-project");
}

#[test]
fn three_level_nesting_chain_via_cli() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Grandparent epic"])
        .assert()
        .success();
    llmenv(dir.path())
        .args([
            "task",
            "add",
            "Parent story",
            "--parent",
            "grandparent-epic",
        ])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Child subtask", "--parent", "parent-story"])
        .assert()
        .success();

    let ls = llmenv(dir.path())
        .args(["task", "ls", "--format", "json", "--all"])
        .output()
        .unwrap();
    let tasks: serde_json::Value = serde_json::from_slice(&ls.stdout).unwrap();
    let by_slug = |slug: &str| -> &serde_json::Value {
        tasks
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["slug"] == slug)
            .expect("task must be present")
    };
    assert_eq!(
        by_slug("grandparent-epic")["parent"],
        serde_json::Value::Null
    );
    assert_eq!(by_slug("parent-story")["parent"], "grandparent-epic");
    assert_eq!(by_slug("child-subtask")["parent"], "parent-story");
}

// --- No implicit parent chain (#2455) ---

#[test]
fn bare_add_no_longer_chains_onto_the_previous_task() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    for title in ["First", "Second", "Third"] {
        llmenv(dir.path())
            .args(["task", "add", title])
            .assert()
            .success();
    }

    let ls = llmenv(dir.path())
        .args(["task", "ls", "--format", "json", "--all"])
        .output()
        .unwrap();
    let tasks: serde_json::Value = serde_json::from_slice(&ls.stdout).unwrap();
    let by_slug = |slug: &str| -> &serde_json::Value {
        tasks
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["slug"] == slug)
            .expect("task must be present")
    };
    assert_eq!(by_slug("first")["parent"], serde_json::Value::Null);
    assert_eq!(by_slug("second")["parent"], serde_json::Value::Null);
    assert_eq!(by_slug("third")["parent"], serde_json::Value::Null);
}

#[test]
fn explicit_parent_overrides_the_implicit_chain() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "First"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Second"])
        .assert()
        .success();
    // Bypass the implicit chain and nest explicitly under "First" instead.
    llmenv(dir.path())
        .args(["task", "add", "Third", "--parent", "first"])
        .assert()
        .success();

    let show = llmenv(dir.path())
        .args(["task", "show", "third"])
        .output()
        .unwrap();
    let task: serde_json::Value = serde_json::from_slice(&show.stdout).unwrap();
    assert_eq!(task["parent"], "first");
}

#[test]
fn no_parent_flag_forces_a_top_level_task() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "First"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Deliberately unrelated", "--no-parent"])
        .assert()
        .success();

    let show = llmenv(dir.path())
        .args(["task", "show", "deliberately-unrelated"])
        .output()
        .unwrap();
    let task: serde_json::Value = serde_json::from_slice(&show.stdout).unwrap();
    assert_eq!(task["parent"], serde_json::Value::Null);
}

#[test]
fn parent_and_no_parent_flags_conflict() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "First"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Second", "--parent", "first", "--no-parent"])
        .assert()
        .failure();
}

#[test]
fn first_task_in_a_new_session_has_no_implicit_parent() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Very first task"])
        .assert()
        .success();

    let show = llmenv(dir.path())
        .args(["task", "show", "very-first-task"])
        .output()
        .unwrap();
    let task: serde_json::Value = serde_json::from_slice(&show.stdout).unwrap();
    assert_eq!(task["parent"], serde_json::Value::Null);
}

#[test]
fn implicit_chaining_never_crosses_sessions() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint-1");
    llmenv(dir.path())
        .args(["task", "add", "In sprint one"])
        .assert()
        .success();
    for verb in ["start", "done"] {
        llmenv(dir.path())
            .args(["task", verb, "in-sprint-one"])
            .assert()
            .success();
    }
    llmenv(dir.path())
        .args(["task", "session", "finish"])
        .assert()
        .success();

    start_session(dir.path(), "sprint-2");
    llmenv(dir.path())
        .args(["task", "add", "In sprint two"])
        .assert()
        .success();

    let show = llmenv(dir.path())
        .args(["task", "show", "in-sprint-two"])
        .output()
        .unwrap();
    let task: serde_json::Value = serde_json::from_slice(&show.stdout).unwrap();
    assert_eq!(
        task["parent"],
        serde_json::Value::Null,
        "a new session's first task must not chain onto a prior session's last task"
    );
}

#[test]
fn multiple_children_under_one_parent_via_cli() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Shared parent"])
        .assert()
        .success();
    for child_title in ["Child one", "Child two", "Child three"] {
        llmenv(dir.path())
            .args(["task", "add", child_title, "--parent", "shared-parent"])
            .assert()
            .success();
    }

    let ls = llmenv(dir.path())
        .args(["task", "ls", "--format", "json", "--all"])
        .output()
        .unwrap();
    let tasks: serde_json::Value = serde_json::from_slice(&ls.stdout).unwrap();
    let children: Vec<&serde_json::Value> = tasks
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["parent"] == "shared-parent")
        .collect();
    assert_eq!(children.len(), 3);
}

#[test]
fn completing_a_child_leaves_the_parent_in_progress_via_cli() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Parent task"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Child task", "--child-of", "parent-task"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "start", "child-task"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "done", "child-task"])
        .assert()
        .success();

    let show = llmenv(dir.path())
        .args(["task", "show", "parent-task"])
        .output()
        .unwrap();
    let task: serde_json::Value = serde_json::from_slice(&show.stdout).unwrap();
    assert_eq!(task["state"], "wip");
}

// --- New-project guard (Phase 3 CLI-side check) ---

// --- Mandatory sessions (2026-07-21 rework) ---

#[test]
fn task_add_without_a_session_errors() {
    let dir = TempDir::new().unwrap();
    llmenv(dir.path())
        .args(["task", "add", "Orphan task"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("session start"));
}

#[test]
fn session_start_then_task_add_auto_resolves() {
    let dir = TempDir::new().unwrap();
    llmenv(dir.path())
        .args([
            "task",
            "session",
            "start",
            "sprint",
            "--description",
            "issue 493",
        ])
        .assert()
        .success()
        .stdout(predicates::str::contains("Started session"));
    llmenv(dir.path())
        .args(["task", "add", "Ship it"])
        .assert()
        .success();
    let ls = llmenv(dir.path())
        .args(["task", "ls", "--format", "json", "--all"])
        .output()
        .unwrap();
    let tasks: serde_json::Value = serde_json::from_slice(&ls.stdout).unwrap();
    assert!(tasks[0]["session"].is_string());
}

#[test]
fn session_start_twice_without_a_flag_errors_listing_the_existing_one() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "first");
    llmenv(dir.path())
        .args(["task", "session", "start", "second"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("first"))
        .stderr(predicates::str::contains("--resume"));
}

#[test]
fn session_start_resume_adopts_the_existing_session() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "first");
    llmenv(dir.path())
        .args(["task", "session", "start", "--resume", "first"])
        .assert()
        .success()
        .stdout(predicates::str::contains("Resumed session"));
    // Still exactly one open session (no new id created).
    let ls = llmenv(dir.path())
        .args(["task", "session", "ls"])
        .output()
        .unwrap();
    let stdout = String::from_utf8(ls.stdout).unwrap();
    assert_eq!(stdout.lines().filter(|l| l.starts_with("first")).count(), 1);
}

#[test]
fn session_start_replace_abandons_and_creates_fresh() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "first");
    llmenv(dir.path())
        .args(["task", "add", "Never finished"])
        .assert()
        .success();

    llmenv(dir.path())
        .args(["task", "session", "start", "second", "--replace"])
        .assert()
        .success()
        .stdout(predicates::str::contains("Abandoned session"))
        .stdout(predicates::str::contains("Started session"));

    // The abandoned task keeps its session, is stamped, and notes what happened (#4253).
    let show = llmenv(dir.path())
        .args(["task", "show", "never-finished"])
        .output()
        .unwrap();
    let task: serde_json::Value = serde_json::from_slice(&show.stdout).unwrap();
    assert_eq!(task["session"], "first");
    assert!(task["abandoned_at"].is_string(), "{task}");
    assert!(
        task["notes"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Orphaned")
    );
}

#[test]
fn session_start_new_allows_concurrent_sessions_in_the_same_project() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "first");
    llmenv(dir.path())
        .args(["task", "session", "start", "second", "--new"])
        .assert()
        .success();
    let ls = llmenv(dir.path())
        .args(["task", "session", "ls"])
        .output()
        .unwrap();
    let stdout = String::from_utf8(ls.stdout).unwrap();
    assert!(stdout.contains("first"));
    assert!(stdout.contains("second"));
    // §5: `session ls` shows an idle duration per session.
    assert!(
        stdout.contains("idle "),
        "session ls must show idle duration: {stdout}"
    );
}

#[test]
fn task_add_with_two_open_sessions_requires_explicit_session_flag() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "first");
    llmenv(dir.path())
        .args(["task", "session", "start", "second", "--new"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Ambiguous"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("--session"));

    // Explicit --session resolves the ambiguity.
    llmenv(dir.path())
        .args(["task", "add", "Explicit", "--session", "second"])
        .assert()
        .success();
}

#[test]
fn session_finish_by_id_closes_it_out() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "session", "finish", "sprint"])
        .assert()
        .success()
        .stdout(predicates::str::contains("Finished session"));
    llmenv(dir.path())
        .args(["task", "session", "ls"])
        .assert()
        .success()
        .stdout(predicates::str::contains("No open sessions"));
}

#[test]
fn session_finish_auto_resolves_when_exactly_one_open() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "only");
    llmenv(dir.path())
        .args(["task", "session", "finish"])
        .assert()
        .success()
        .stdout(predicates::str::contains("Finished session"));
}

#[test]
fn session_show_unknown_id_fails() {
    let dir = TempDir::new().unwrap();
    llmenv(dir.path())
        .args(["task", "session", "show", "no-such-session"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("no session"));
}

#[test]
fn session_finish_with_no_open_session_fails() {
    let dir = TempDir::new().unwrap();
    llmenv(dir.path())
        .args(["task", "session", "finish"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("no open session"));
}

#[test]
fn session_show_reports_progress() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Ship the release"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "session", "show"])
        .assert()
        .success()
        .stdout(predicates::str::contains("0/1 done"));
    llmenv(dir.path())
        .args(["task", "done", "ship-the-release", "--force"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "session", "show"])
        .assert()
        .success()
        .stdout(predicates::str::contains("1/1 done"));
}

// --- Session summary (#931) ---

#[test]
fn session_summary_json_includes_tasks_and_notes() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Ship the release", "--no-parent"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "note", "ship-the-release", "made progress"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "done", "ship-the-release", "--force"])
        .assert()
        .success();

    let out = llmenv(dir.path())
        .args(["task", "session", "summary", "--format", "json"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let summary: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(summary["name"], "sprint");
    assert_eq!(summary["done"], 1);
    assert_eq!(summary["total"], 1);
    assert_eq!(summary["tasks"][0]["slug"], "ship-the-release");
    assert_eq!(summary["tasks"][0]["state"], "done");
    assert_eq!(summary["tasks"][0]["notes"][0]["text"], "made progress");
}

#[test]
fn session_summary_human_format_lists_tasks_and_notes() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Ship the release", "--no-parent"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "note", "ship-the-release", "made progress"])
        .assert()
        .success();

    let out = llmenv(dir.path())
        .args(["task", "session", "summary"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains("sprint"));
    assert!(stdout.contains("0/1 done"));
    assert!(stdout.contains("ship-the-release"));
    assert!(stdout.contains("made progress"));
}

#[test]
fn session_summary_by_explicit_id_works_with_no_open_session() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Ship the release", "--no-parent"])
        .assert()
        .success();
    for verb in ["start", "done"] {
        llmenv(dir.path())
            .args(["task", verb, "ship-the-release"])
            .assert()
            .success();
    }
    llmenv(dir.path())
        .args(["task", "session", "finish", "sprint"])
        .assert()
        .success();

    let out = llmenv(dir.path())
        .args(["task", "session", "summary", "sprint", "--format", "json"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let summary: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(summary["total"], 1);
}

#[test]
fn session_summary_orders_tasks_parent_before_children() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Parent", "--no-parent"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Child", "--parent", "parent"])
        .assert()
        .success();

    let out = llmenv(dir.path())
        .args(["task", "session", "summary", "--format", "json"])
        .output()
        .unwrap();
    let summary: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(summary["tasks"][0]["slug"], "parent");
    assert_eq!(summary["tasks"][1]["slug"], "child");
}

#[test]
fn session_summary_on_empty_session_has_no_tasks() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");

    let out = llmenv(dir.path())
        .args(["task", "session", "summary", "--format", "json"])
        .output()
        .unwrap();
    let summary: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(summary["total"], 0);
    assert!(summary["tasks"].as_array().unwrap().is_empty());
}

#[test]
fn session_summary_unknown_id_fails() {
    let dir = TempDir::new().unwrap();
    llmenv(dir.path())
        .args(["task", "session", "summary", "no-such-session"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("no session"));
}

#[test]
fn session_summary_with_no_open_session_and_no_id_fails() {
    let dir = TempDir::new().unwrap();
    llmenv(dir.path())
        .args(["task", "session", "summary"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("no open session"));
}

#[test]
fn tasks_added_during_a_session_are_tagged_and_survive_it_finishing() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "In the session"])
        .assert()
        .success();
    for verb in ["start", "done"] {
        llmenv(dir.path())
            .args(["task", verb, "in-the-session"])
            .assert()
            .success();
    }
    llmenv(dir.path())
        .args(["task", "session", "finish", "sprint"])
        .assert()
        .success();

    // The task keeps its session tag as a historical record.
    let show = llmenv(dir.path())
        .args(["task", "show", "in-the-session"])
        .output()
        .unwrap();
    let task: serde_json::Value = serde_json::from_slice(&show.stdout).unwrap();
    assert!(task["session"].is_string());

    // No session is open now, so a bare `task add` errors.
    llmenv(dir.path())
        .args(["task", "add", "After the session"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("session start"));
}

// --- task clear (#905) ---

#[test]
fn clear_by_id_deletes_the_task() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Throwaway task"])
        .assert()
        .success();

    llmenv(dir.path())
        .args(["task", "clear", "throwaway-task"])
        .assert()
        .success()
        .stdout(predicates::str::contains("Cleared task"));

    llmenv(dir.path())
        .args(["task", "show", "throwaway-task"])
        .assert()
        .failure();
}

#[test]
fn clear_by_session_deletes_only_that_sessions_tasks() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "doomed sprint");
    llmenv(dir.path())
        .args(["task", "add", "In the doomed sprint"])
        .assert()
        .success();
    // A second, concurrent session holds the survivor.
    llmenv(dir.path())
        .args(["task", "session", "start", "survivor sprint", "--new"])
        .assert()
        .success();
    llmenv(dir.path())
        .args([
            "task",
            "add",
            "Unrelated survivor",
            "--session",
            "survivor-sprint",
        ])
        .assert()
        .success();

    llmenv(dir.path())
        .args([
            "task",
            "clear",
            "--session",
            "doomed-sprint",
            "--other-session",
            "doomed-sprint",
        ])
        .assert()
        .success()
        .stdout(predicates::str::contains("Cleared 1 task(s)"));

    llmenv(dir.path())
        .args(["task", "show", "in-the-doomed-sprint"])
        .assert()
        .failure();
    llmenv(dir.path())
        .args(["task", "show", "unrelated-survivor"])
        .assert()
        .success();
}

#[test]
fn clear_with_neither_ids_nor_session_fails() {
    let dir = TempDir::new().unwrap();
    llmenv(dir.path())
        .args(["task", "clear"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("specify one or more task ids"));
}

#[test]
fn clear_with_both_ids_and_session_is_rejected_by_clap() {
    let dir = TempDir::new().unwrap();
    llmenv(dir.path())
        .args(["task", "clear", "some-id", "--session", "some-session"])
        .assert()
        .failure();
}

#[test]
fn wait_marks_task_waiting_and_notes_reason() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Ship the release"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "start", "ship-the-release"])
        .assert()
        .success();

    llmenv(dir.path())
        .args(["task", "wait", "ship-the-release", "waiting on spec review"])
        .assert()
        .success()
        .stdout(predicates::str::contains("Marked"));

    let show = llmenv(dir.path())
        .args(["task", "show", "ship-the-release"])
        .output()
        .unwrap();
    let task: serde_json::Value = serde_json::from_slice(&show.stdout).unwrap();
    assert_eq!(task["state"], "waiting");
    assert!(
        task["notes"][0]["text"]
            .as_str()
            .unwrap()
            .contains("waiting on spec review")
    );
}

#[test]
fn wait_on_done_task_fails() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Ship the release"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "done", "ship-the-release", "--force"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "wait", "ship-the-release", "too late"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("already done"));
}

#[test]
fn start_resumes_a_waiting_task() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Ship the release"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "wait", "ship-the-release", "blocked"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "start", "ship-the-release"])
        .assert()
        .success();

    let show = llmenv(dir.path())
        .args(["task", "show", "ship-the-release"])
        .output()
        .unwrap();
    let task: serde_json::Value = serde_json::from_slice(&show.stdout).unwrap();
    assert_eq!(task["state"], "wip");
}

// #1164: CLI-level coverage for --force and the parent soft-block warning
// (the underlying behavior is covered at the module level in src/task/mod.rs
// -- this exercises that the CLI flag actually reaches start_task, and that
// the warning text actually reaches the user).

#[test]
fn start_on_blocked_task_fails_without_force() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Blocker"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Blocked"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "block", "blocked", "--on", "blocker"])
        .assert()
        .success();

    llmenv(dir.path())
        .args(["task", "start", "blocked"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("blocker"))
        .stderr(predicates::str::contains("--force"));
}

#[test]
fn start_on_blocked_task_with_force_succeeds() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Blocker"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Blocked"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "block", "blocked", "--on", "blocker"])
        .assert()
        .success();

    llmenv(dir.path())
        .args(["task", "start", "blocked", "--force"])
        .assert()
        .success()
        .stdout(predicates::str::contains("Started"));
}

#[test]
fn ls_filters_by_session() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint 1");
    llmenv(dir.path())
        .args(["task", "add", "In the session"])
        .assert()
        .success();
    // A second concurrent session holds the other task.
    llmenv(dir.path())
        .args(["task", "session", "start", "sprint 2", "--new"])
        .assert()
        .success();
    llmenv(dir.path())
        .args([
            "task",
            "add",
            "In the other session",
            "--session",
            "sprint-2",
        ])
        .assert()
        .success();

    let ls_json = llmenv(dir.path())
        .args(["task", "ls", "--format", "json", "--session", "sprint-1"])
        .output()
        .unwrap();
    let tasks: serde_json::Value = serde_json::from_slice(&ls_json.stdout).unwrap();
    let tasks = tasks.as_array().unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0]["title"], "In the session");
}

#[test]
fn ls_all_shows_tasks_across_sessions() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint 1");
    llmenv(dir.path())
        .args(["task", "add", "In the session"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "session", "start", "sprint 2", "--new"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "In the other", "--session", "sprint-2"])
        .assert()
        .success();

    let ls_json = llmenv(dir.path())
        .args(["task", "ls", "--format", "json", "--all"])
        .output()
        .unwrap();
    let tasks: serde_json::Value = serde_json::from_slice(&ls_json.stdout).unwrap();
    assert_eq!(tasks.as_array().unwrap().len(), 2);
}

// --- task ls: human output, grouping, glyphs, filtering (#926) ---

/// Run `task ls` (+ extra args) with color forced off; return stdout as a String.
/// Adds `--all` unless `extra` already passes `--session` (they conflict).
fn ls(dir: &std::path::Path, extra: &[&str]) -> String {
    let mut args = vec!["task", "ls"];
    if !extra.contains(&"--session") {
        args.push("--all");
    }
    args.extend_from_slice(extra);
    let out = llmenv(dir)
        .env("NO_COLOR", "1")
        .args(&args)
        .output()
        .unwrap();
    assert!(out.status.success());
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn ls_human_groups_by_session_with_glyphs_labels_and_indented_subtasks() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Parent epic"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Child step", "--parent", "parent-epic"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "start", "parent-epic"])
        .assert()
        .success();

    let out = ls(dir.path(), &[]);
    // Session header present.
    assert!(out.contains("sprint"), "expected session header:\n{out}");
    // State labels rendered.
    assert!(out.contains("wip"), "expected wip label:\n{out}");
    assert!(out.contains("open"), "expected open label:\n{out}");
    // Subtask indented deeper than its parent.
    let parent_line = out.lines().find(|l| l.contains("parent-epic")).unwrap();
    let child_line = out.lines().find(|l| l.contains("child-step")).unwrap();
    let indent = |l: &str| l.len() - l.trim_start().len();
    assert!(
        indent(child_line) > indent(parent_line),
        "child not indented under parent:\n{out}"
    );
}

#[test]
fn ls_marks_blocked_tasks_with_their_refs() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Upstream"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Downstream"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "block", "downstream", "--on", "upstream"])
        .assert()
        .success();

    let out = ls(dir.path(), &[]);
    assert!(
        out.contains("blocked on: upstream"),
        "expected blocked annotation:\n{out}"
    );
}

#[test]
fn ls_hide_done_and_active_alias_hide_completed() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Keep me"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Finish me"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "done", "finish-me", "--force"])
        .assert()
        .success();

    for flag in ["--hide-done", "--active"] {
        let out = ls(dir.path(), &[flag]);
        assert!(
            out.contains("keep-me"),
            "{flag} dropped active task:\n{out}"
        );
        assert!(
            !out.contains("finish-me"),
            "{flag} did not hide done task:\n{out}"
        );
    }
}

#[test]
fn ls_state_filter_is_repeatable() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "An open one"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "A wip one", "--parallel"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "start", "a-wip-one"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "A waiting one"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "wait", "a-waiting-one", "blocked"])
        .assert()
        .success();

    let out = ls(dir.path(), &["--state", "wip", "--state", "waiting"]);
    assert!(out.contains("a-wip-one"), "{out}");
    assert!(out.contains("a-waiting-one"), "{out}");
    assert!(
        !out.contains("an-open-one"),
        "open task leaked past filter:\n{out}"
    );
}

#[test]
fn ls_state_filter_composes_with_session() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "alpha");
    llmenv(dir.path())
        .args(["task", "add", "Alpha wip"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "start", "alpha-wip"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Alpha open"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "session", "start", "beta", "--new"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Beta wip", "--session", "beta"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "start", "beta-wip", "--other-session", "beta"])
        .assert()
        .success();

    // Only alpha's wip task: session narrows to alpha, state filter to wip.
    let out = ls(dir.path(), &["--session", "alpha", "--state", "wip"]);
    assert!(out.contains("alpha-wip"), "{out}");
    assert!(
        !out.contains("alpha-open"),
        "state filter failed within session:\n{out}"
    );
    assert!(!out.contains("beta-wip"), "session filter failed:\n{out}");
}

#[test]
fn ls_empty_prints_no_tasks() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    assert_eq!(ls(dir.path(), &[]).trim(), "No tasks.");
    // A filter that matches nothing also yields the empty message.
    llmenv(dir.path())
        .args(["task", "add", "Only open"])
        .assert()
        .success();
    assert_eq!(ls(dir.path(), &["--state", "done"]).trim(), "No tasks.");
}

#[test]
fn ls_human_output_has_no_ansi_escapes_when_color_disabled() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Plain task"])
        .assert()
        .success();
    let out = ls(dir.path(), &[]);
    assert!(
        !out.contains('\u{1b}'),
        "unexpected ANSI escape in no-color output:\n{out:?}"
    );
}

#[test]
fn ls_json_applies_filters_only_when_passed() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Open one"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Wip one", "--parallel"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "start", "wip-one"])
        .assert()
        .success();

    // No filter: both tasks in the stable machine format.
    let all = llmenv(dir.path())
        .args(["task", "ls", "--format", "json", "--all"])
        .output()
        .unwrap();
    let all: serde_json::Value = serde_json::from_slice(&all.stdout).unwrap();
    assert_eq!(all.as_array().unwrap().len(), 2);

    // Filter passed: applies to JSON too.
    let filtered = llmenv(dir.path())
        .args(["task", "ls", "--format", "json", "--state", "wip", "--all"])
        .output()
        .unwrap();
    let filtered: serde_json::Value = serde_json::from_slice(&filtered.stdout).unwrap();
    let arr = filtered.as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["slug"], "wip-one");
}

#[test]
fn ls_respects_color_flag_over_tty_detection() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Colored task"])
        .assert()
        .success();

    // --color always forces ANSI even though stdout is piped (not a TTY).
    let always = llmenv(dir.path())
        .args(["--color", "always", "task", "ls", "--all"])
        .output()
        .unwrap();
    let always = String::from_utf8(always.stdout).unwrap();
    assert!(
        always.contains('\u{1b}'),
        "expected ANSI with --color always:\n{always:?}"
    );

    // --color never suppresses ANSI regardless of environment.
    let never = llmenv(dir.path())
        .args(["--color", "never", "task", "ls", "--all"])
        .output()
        .unwrap();
    let never = String::from_utf8(never.stdout).unwrap();
    assert!(
        !never.contains('\u{1b}'),
        "unexpected ANSI with --color never:\n{never:?}"
    );
}

// --- task ls --current-project (#1117, #927) ---

fn ls_json(dir: &std::path::Path, extra: &[&str]) -> Vec<serde_json::Value> {
    let mut args = vec!["task", "ls", "--format", "json"];
    if !extra.contains(&"--session") {
        args.push("--all");
    }
    args.extend_from_slice(extra);
    let out = llmenv(dir).args(&args).output().unwrap();
    assert!(out.status.success());
    serde_json::from_slice::<serde_json::Value>(&out.stdout)
        .unwrap()
        .as_array()
        .unwrap()
        .clone()
}

#[test]
fn ls_current_project_matches_a_task_in_the_current_projects_session() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "in this project");
    llmenv(dir.path())
        .args(["task", "add", "My task"])
        .assert()
        .success();

    let tasks = ls_json(dir.path(), &["--current-project"]);
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0]["title"], "My task");
}

#[test]
fn ls_current_project_excludes_a_task_from_a_different_project() {
    let dir = TempDir::new().unwrap();
    let other_project = TempDir::new().unwrap();
    start_session(dir.path(), "in this project");
    llmenv(dir.path())
        .args(["task", "add", "My task"])
        .assert()
        .success();

    // A session (and task) started from a different cwd resolves to a
    // different project tag, even against the same LLMENV_STATE_DIR.
    llmenv(dir.path())
        .current_dir(other_project.path())
        .args(["task", "session", "start", "elsewhere"])
        .assert()
        .success();
    llmenv(dir.path())
        .current_dir(other_project.path())
        .args(["task", "add", "Someone else's task"])
        .assert()
        .success();

    let tasks = ls_json(dir.path(), &["--current-project"]);
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0]["title"], "My task");
}

#[test]
fn ls_current_project_excludes_a_task_with_no_session() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Tagged"])
        .assert()
        .success();

    // Simulate a legacy task predating mandatory sessions (`session: null`).
    let legacy_path = dir.path().join("tasks").join("legacy-task.json");
    std::fs::write(
        &legacy_path,
        r#"{"slug":"legacy-task","title":"Legacy","state":"open",
            "created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:00:00Z"}"#,
    )
    .unwrap();

    let tasks = ls_json(dir.path(), &["--current-project"]);
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0]["title"], "Tagged");
}

#[test]
fn ls_current_project_includes_a_task_from_a_finished_session() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "old sprint");
    llmenv(dir.path())
        .args(["task", "add", "Old task"])
        .assert()
        .success();
    for verb in ["start", "done"] {
        llmenv(dir.path())
            .args(["task", verb, "old-task"])
            .assert()
            .success();
    }
    llmenv(dir.path())
        .args(["task", "session", "finish", "old-sprint"])
        .assert()
        .success();

    // No open session for this project at all — --current-project must
    // still surface a finished session's task, not require an open one.
    let tasks = ls_json(dir.path(), &["--current-project"]);
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0]["title"], "Old task");
}

#[test]
fn ls_current_project_with_no_sessions_at_all_is_empty_not_an_error() {
    let dir = TempDir::new().unwrap();
    let tasks = ls_json(dir.path(), &["--current-project"]);
    assert_eq!(tasks.len(), 0);
}

#[test]
fn ls_current_project_composes_with_session_and_state_filters() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint 1");
    llmenv(dir.path())
        .args(["task", "add", "Task one"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "start", "task-one"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Task two"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "session", "start", "sprint 2", "--new"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Task three", "--session", "sprint-2"])
        .assert()
        .success();

    let tasks = ls_json(
        dir.path(),
        &[
            "--current-project",
            "--session",
            "sprint-1",
            "--state",
            "wip",
        ],
    );
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0]["title"], "Task one");
}

// --- task show --current / --next (#1117, #928) ---

#[test]
fn show_current_resolves_the_wip_task() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Task one"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Task two"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "start", "task-one"])
        .assert()
        .success();

    let out = llmenv(dir.path())
        .args(["task", "show", "--current"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let task: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(task["slug"], "task-one");
}

#[test]
fn show_current_falls_back_to_most_recently_updated_non_done_task_without_a_wip_task() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Task one"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Task two"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "note", "task-two", "a note"])
        .assert()
        .success();

    let out = llmenv(dir.path())
        .args(["task", "show", "--current"])
        .output()
        .unwrap();
    let task: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(task["slug"], "task-two");
}

#[test]
fn show_current_with_no_open_session_fails() {
    let dir = TempDir::new().unwrap();
    llmenv(dir.path())
        .args(["task", "show", "--current"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("no open session"));
}

#[test]
fn show_current_and_next_are_mutually_exclusive() {
    let dir = TempDir::new().unwrap();
    llmenv(dir.path())
        .args(["task", "show", "--current", "--next"])
        .assert()
        .failure();
}

#[test]
fn show_current_conflicts_with_a_positional_id() {
    let dir = TempDir::new().unwrap();
    llmenv(dir.path())
        .args(["task", "show", "some-id", "--current"])
        .assert()
        .failure();
}

#[test]
fn show_neither_id_nor_current_nor_next_errors() {
    let dir = TempDir::new().unwrap();
    llmenv(dir.path())
        .args(["task", "show"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("--current"));
}

#[test]
fn show_next_skips_blocked_and_done_tasks() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    // Slugs are numbered so their alphabetical order matches creation order
    // even if two tasks land in the same second-precision `created_at`.
    llmenv(dir.path())
        .args(["task", "add", "Task 1 current"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "start", "task-1-current"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Task 2 blocked"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "block", "task-2-blocked", "--on", "task-1-current"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Task 3 finished"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "done", "task-3-finished", "--force"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Task 4 actionable"])
        .assert()
        .success();

    let out = llmenv(dir.path())
        .args(["task", "show", "--next"])
        .output()
        .unwrap();
    let task: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(task["slug"], "task-4-actionable");
}

#[test]
fn show_next_prefers_child_over_next_sibling() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Parent epic"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "start", "parent-epic"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Child step", "--parent", "parent-epic"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Sibling task"])
        .assert()
        .success();

    let out = llmenv(dir.path())
        .args(["task", "show", "--next"])
        .output()
        .unwrap();
    let task: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(task["slug"], "child-step");
}

#[test]
fn show_next_skips_a_waiting_task() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Task 1 current"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "start", "task-1-current"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Task 2 waiting", "--parallel"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "start", "task-2-waiting"])
        .assert()
        .success();
    llmenv(dir.path())
        .args([
            "task",
            "wait",
            "task-2-waiting",
            "blocked on a human review",
        ])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Task 3 actionable"])
        .assert()
        .success();

    let out = llmenv(dir.path())
        .args(["task", "show", "--next"])
        .output()
        .unwrap();
    let task: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        task["slug"], "task-3-actionable",
        "a waiting task must not be handed back as the next actionable step"
    );
}

#[test]
fn show_current_sanitizes_a_control_character_in_the_session_name() {
    let dir = TempDir::new().unwrap();
    // A session name containing a control character (here, a raw escape)
    // must not reach the terminal unsanitized in the multi-session header.
    llmenv(dir.path())
        .args(["task", "session", "start", "evil\u{1b}[31mred"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Task one"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "start", "task-one"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "session", "start", "second session", "--new"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Task two", "--session", "second-session"])
        .assert()
        .success();
    llmenv(dir.path())
        .args([
            "task",
            "start",
            "task-two",
            "--other-session",
            "second-session",
        ])
        .assert()
        .success();

    let out = llmenv(dir.path())
        .args(["task", "show", "--current"])
        .output()
        .unwrap();
    assert!(
        !out.stdout.contains(&0x1b),
        "raw control byte leaked into the session header:\n{}",
        String::from_utf8_lossy(&out.stdout)
    );
}

#[test]
fn show_current_with_no_qualifying_task_reports_none_without_erroring() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Only task"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "done", "only-task", "--force"])
        .assert()
        .success();

    llmenv(dir.path())
        .args(["task", "show", "--current"])
        .assert()
        .success()
        .stdout(predicates::str::contains("No current task."));
}

#[test]
fn show_current_shows_a_separate_block_per_open_session_for_the_project() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint 1");
    llmenv(dir.path())
        .args(["task", "add", "First"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "start", "first"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "session", "start", "sprint 2", "--new"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "add", "Second", "--session", "sprint-2"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "start", "second", "--other-session", "sprint-2"])
        .assert()
        .success();

    let out = llmenv(dir.path())
        .args(["task", "show", "--current"])
        .output()
        .unwrap();
    let out = String::from_utf8(out.stdout).unwrap();
    assert!(out.contains("sprint 1"), "expected sprint 1 header:\n{out}");
    assert!(out.contains("sprint 2"), "expected sprint 2 header:\n{out}");
    assert!(
        out.contains("\"slug\": \"first\""),
        "expected first task:\n{out}"
    );
    assert!(
        out.contains("\"slug\": \"second\""),
        "expected second task:\n{out}"
    );
    assert!(
        out.contains("---"),
        "expected a separator between session blocks:\n{out}"
    );
}

// --- #2365: id-less commands resolve to the caller's own session ---

#[test]
fn task_add_after_session_start_new_joins_the_callers_session() {
    let dir = TempDir::new().unwrap();
    llmenv(dir.path())
        .env("CLAUDE_CODE_SESSION_ID", "conv-old")
        .args(["task", "session", "start", "first"])
        .assert()
        .success();
    llmenv(dir.path())
        .env("CLAUDE_CODE_SESSION_ID", "conv-new")
        .args(["task", "session", "start", "second", "--new"])
        .assert()
        .success();

    llmenv(dir.path())
        .env("CLAUDE_CODE_SESSION_ID", "conv-new")
        .args(["task", "add", "x"])
        .assert()
        .success();
    let ls = llmenv(dir.path())
        .args(["task", "ls", "--format", "json", "--all"])
        .output()
        .unwrap();
    let tasks: serde_json::Value = serde_json::from_slice(&ls.stdout).unwrap();
    assert_eq!(tasks[0]["session"], "second", "{tasks}");

    // A third conversation owns neither session, so it still has to choose.
    llmenv(dir.path())
        .env("CLAUDE_CODE_SESSION_ID", "conv-other")
        .args(["task", "add", "y"])
        .assert()
        .failure()
        .stderr(predicates::str::contains(
            "none of them is owned by this conversation",
        ));
}

// --- #2338: done without start, and reopen ---

#[test]
fn done_without_start_closes_the_head_and_refuses_a_task_behind_it() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    for title in ["Step one", "Step two"] {
        llmenv(dir.path())
            .args(["task", "add", title])
            .assert()
            .success();
    }
    // A task behind another cannot start, so its close is refused, and the refusal names the way on.
    llmenv(dir.path())
        .args(["task", "done", "step-two"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("step-one"))
        .stderr(predicates::str::contains("llmenv task done step-two"))
        .stderr(predicates::str::contains("--force"));
    // The head of the queue closes without a start or `--force` (#4253).
    llmenv(dir.path())
        .args(["task", "done", "step-one"])
        .assert()
        .success()
        .stdout(predicates::str::contains("never started"));
    llmenv(dir.path())
        .args(["task", "start", "step-one"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("--reopen"));
    llmenv(dir.path())
        .args(["task", "start", "step-one", "--reopen"])
        .assert()
        .success()
        .stdout(predicates::str::contains("Wip"));
}

#[test]
fn session_finish_with_an_open_task_is_refused_and_lists_it() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Step one"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "session", "finish", "sprint"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("open step-one Step one"))
        .stderr(predicates::str::contains("--abandon-open"));
}

#[test]
fn session_finish_abandon_open_finishes_and_untags_the_task() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    llmenv(dir.path())
        .args(["task", "add", "Step one"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "session", "finish", "sprint", "--abandon-open"])
        .assert()
        .success()
        .stdout(predicates::str::contains("1 abandoned"))
        .stdout(predicates::str::contains(
            "abandoned open step-one Step one",
        ));
    llmenv(dir.path())
        .args(["task", "ls", "--session", "sprint"])
        .assert()
        .success()
        .stdout(predicates::str::contains("step-one").not());
}

#[test]
fn reopen_that_cannot_start_says_the_task_is_reopened() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    for title in ["Blocker", "Blocked"] {
        llmenv(dir.path())
            .args(["task", "add", title, "--no-parent"])
            .assert()
            .success();
    }
    llmenv(dir.path())
        .args(["task", "block", "blocked", "--on", "blocker"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "done", "blocked", "--force"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "start", "blocked", "--reopen"])
        .assert()
        .failure()
        .stderr(
            predicates::str::contains("now reopened").and(predicates::str::contains("blocked on")),
        );
}

// -- resume context (#2339) --

/// A scratch working directory that is not a git repo, so no branch is auto-detected.
fn plain_cwd() -> TempDir {
    TempDir::new().unwrap()
}

fn stdout_of(cmd: &mut assert_cmd::Command) -> String {
    let out = cmd.assert().success().get_output().stdout.clone();
    String::from_utf8(out).unwrap()
}

#[test]
fn session_start_flags_are_recorded_and_shown() {
    let (dir, cwd) = (TempDir::new().unwrap(), plain_cwd());
    llmenv(dir.path())
        .current_dir(cwd.path())
        .args([
            "task",
            "session",
            "start",
            "sprint",
            "--context",
            "pick up at step 4",
            "--issue",
            "2337",
            "--issue",
            "2339",
            "--doc",
            "docs/design/x.md",
            "--memory-topic",
            "decisions-llmenv",
            "--branch",
            "feat/x",
            "--base",
            "release/3.x",
        ])
        .assert()
        .success();
    let shown = stdout_of(
        llmenv(dir.path())
            .current_dir(cwd.path())
            .args(["task", "session", "show"]),
    );
    for needle in [
        "pick up at step 4",
        "gh issue view 2337",
        "gh issue view 2339",
        "docs/design/x.md",
        "decisions-llmenv",
        "icm_memory_recall",
        "feat/x",
        "release/3.x",
    ] {
        assert!(shown.contains(needle), "missing {needle:?} in:\n{shown}");
    }
}

#[test]
fn session_start_reads_context_from_a_file() {
    let (dir, cwd) = (TempDir::new().unwrap(), plain_cwd());
    let file = cwd.path().join("ctx.md");
    std::fs::write(&file, "from a file\nsecond line").unwrap();
    llmenv(dir.path())
        .current_dir(cwd.path())
        .args(["task", "session", "start", "s", "--context-file"])
        .arg(&file)
        .assert()
        .success();
    let shown = stdout_of(
        llmenv(dir.path())
            .current_dir(cwd.path())
            .args(["task", "session", "show"]),
    );
    assert!(
        shown.contains("from a file") && shown.contains("second line"),
        "{shown}"
    );
}

#[test]
fn session_start_rejects_a_missing_context_file_with_the_path() {
    let (dir, cwd) = (TempDir::new().unwrap(), plain_cwd());
    llmenv(dir.path())
        .current_dir(cwd.path())
        .args([
            "task",
            "session",
            "start",
            "s",
            "--context-file",
            "/no/such/ctx.md",
        ])
        .assert()
        .failure()
        .stderr(predicates::str::contains("/no/such/ctx.md"));
}

#[test]
fn session_start_in_a_git_repo_records_the_branch_and_issue() {
    let (dir, repo) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let init = std::process::Command::new("git")
        .args(["init", "-q", "-b", "feat/2337-foo"])
        .current_dir(repo.path())
        .status()
        .unwrap();
    assert!(init.success());
    llmenv(dir.path())
        .current_dir(repo.path())
        .args(["task", "session", "start", "s"])
        .assert()
        .success();
    let shown = stdout_of(
        llmenv(dir.path())
            .current_dir(repo.path())
            .args(["task", "session", "show"]),
    );
    assert!(
        shown.contains("feat/2337-foo") && shown.contains("gh issue view 2337"),
        "{shown}"
    );
}

#[test]
fn session_start_never_overwrites_an_explicit_issue_with_a_detected_one() {
    let (dir, repo) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    std::process::Command::new("git")
        .args(["init", "-q", "-b", "feat/2337-foo"])
        .current_dir(repo.path())
        .status()
        .unwrap();
    llmenv(dir.path())
        .current_dir(repo.path())
        .args(["task", "session", "start", "s", "--issue", "9"])
        .assert()
        .success();
    let shown = stdout_of(
        llmenv(dir.path())
            .current_dir(repo.path())
            .args(["task", "session", "show"]),
    );
    assert!(
        shown.contains("gh issue view 9") && !shown.contains("2337 "),
        "{shown}"
    );
}

#[test]
fn session_edit_and_note_change_the_context_after_start() {
    let (dir, cwd) = (TempDir::new().unwrap(), plain_cwd());
    llmenv(dir.path())
        .current_dir(cwd.path())
        .args(["task", "session", "start", "s", "--context", "first"])
        .assert()
        .success();
    llmenv(dir.path())
        .current_dir(cwd.path())
        .args([
            "task",
            "session",
            "edit",
            "--issue",
            "77",
            "--doc",
            "docs/a.md",
        ])
        .assert()
        .success();
    llmenv(dir.path())
        .current_dir(cwd.path())
        .args(["task", "session", "note", "second"])
        .assert()
        .success();
    let shown = stdout_of(
        llmenv(dir.path())
            .current_dir(cwd.path())
            .args(["task", "session", "show"]),
    );
    for needle in ["first", "second", "gh issue view 77", "docs/a.md"] {
        assert!(shown.contains(needle), "missing {needle:?} in:\n{shown}");
    }
}

#[test]
fn session_note_reads_stdin_when_no_text_is_given() {
    let (dir, cwd) = (TempDir::new().unwrap(), plain_cwd());
    start_session_in(dir.path(), cwd.path(), "s");
    llmenv(dir.path())
        .current_dir(cwd.path())
        .args(["task", "session", "note"])
        .write_stdin("from stdin")
        .assert()
        .success();
    let shown = stdout_of(
        llmenv(dir.path())
            .current_dir(cwd.path())
            .args(["task", "session", "show"]),
    );
    assert!(shown.contains("from stdin"), "{shown}");
}

fn start_session_in(dir: &std::path::Path, cwd: &std::path::Path, name: &str) {
    llmenv(dir)
        .current_dir(cwd)
        .args(["task", "session", "start", name])
        .assert()
        .success();
}

#[test]
fn session_start_without_context_prints_the_nudge_that_names_the_flags() {
    let (dir, cwd) = (TempDir::new().unwrap(), plain_cwd());
    llmenv(dir.path())
        .current_dir(cwd.path())
        .args(["task", "session", "start", "s"])
        .assert()
        .success()
        .stdout(predicates::str::contains("--context").and(predicates::str::contains("--issue")));
}

#[test]
fn session_start_with_context_prints_no_nudge() {
    let (dir, cwd) = (TempDir::new().unwrap(), plain_cwd());
    llmenv(dir.path())
        .current_dir(cwd.path())
        .args(["task", "session", "start", "s", "--issue", "5"])
        .assert()
        .success()
        .stdout(predicates::str::contains("No resume context").not());
}

// -- task detail (#2339) --

fn task_json(dir: &std::path::Path, cwd: &std::path::Path, slug: &str) -> serde_json::Value {
    let out = stdout_of(llmenv(dir).current_dir(cwd).args(["task", "show", slug]));
    serde_json::from_str(&out).unwrap()
}

#[test]
fn task_add_detail_is_stored_and_shown() {
    let (dir, cwd) = (TempDir::new().unwrap(), plain_cwd());
    start_session_in(dir.path(), cwd.path(), "s");
    llmenv(dir.path())
        .current_dir(cwd.path())
        .args([
            "task",
            "add",
            "Fix parser",
            "--detail",
            "files: src/parse.rs\ncriteria: no panic",
        ])
        .assert()
        .success()
        .stdout(predicates::str::contains("Added task"));
    let task = task_json(dir.path(), cwd.path(), "fix-parser");
    assert_eq!(task["detail"], "files: src/parse.rs\ncriteria: no panic");
}

#[test]
fn task_add_without_detail_has_no_detail_field() {
    let (dir, cwd) = (TempDir::new().unwrap(), plain_cwd());
    start_session_in(dir.path(), cwd.path(), "s");
    llmenv(dir.path())
        .current_dir(cwd.path())
        .args(["task", "add", "Plain"])
        .assert()
        .success();
    assert!(
        task_json(dir.path(), cwd.path(), "plain")
            .get("detail")
            .is_none()
    );
}

#[test]
fn task_add_reads_detail_from_a_file() {
    let (dir, cwd) = (TempDir::new().unwrap(), plain_cwd());
    start_session_in(dir.path(), cwd.path(), "s");
    let file = cwd.path().join("detail.md");
    std::fs::write(&file, "from a file\n").unwrap();
    llmenv(dir.path())
        .current_dir(cwd.path())
        .args(["task", "add", "From file", "--detail-file"])
        .arg(&file)
        .assert()
        .success();
    assert_eq!(
        task_json(dir.path(), cwd.path(), "from-file")["detail"],
        "from a file"
    );
}

#[test]
fn task_add_with_a_missing_detail_file_fails_and_adds_nothing() {
    let (dir, cwd) = (TempDir::new().unwrap(), plain_cwd());
    start_session_in(dir.path(), cwd.path(), "s");
    llmenv(dir.path())
        .current_dir(cwd.path())
        .args([
            "task",
            "add",
            "Ghost",
            "--detail-file",
            "/no/such/detail.md",
        ])
        .assert()
        .failure()
        .stderr(predicates::str::contains("/no/such/detail.md"));
    let listed = stdout_of(
        llmenv(dir.path())
            .current_dir(cwd.path())
            .args(["task", "ls", "--all"]),
    );
    assert!(!listed.contains("ghost"), "{listed}");
}

#[test]
fn task_edit_detail_replaces_and_an_empty_value_clears() {
    let (dir, cwd) = (TempDir::new().unwrap(), plain_cwd());
    start_session_in(dir.path(), cwd.path(), "s");
    llmenv(dir.path())
        .current_dir(cwd.path())
        .args(["task", "add", "Edit me", "--detail", "old"])
        .assert()
        .success();
    llmenv(dir.path())
        .current_dir(cwd.path())
        .args(["task", "edit", "edit-me", "--detail", "new"])
        .assert()
        .success();
    assert_eq!(
        task_json(dir.path(), cwd.path(), "edit-me")["detail"],
        "new"
    );
    llmenv(dir.path())
        .current_dir(cwd.path())
        .args(["task", "edit", "edit-me", "--detail", ""])
        .assert()
        .success();
    assert!(
        task_json(dir.path(), cwd.path(), "edit-me")
            .get("detail")
            .is_none()
    );
}

// -- resume context surfaced where a fresh agent looks (#2339) --

fn start_with_context(dir: &std::path::Path, cwd: &std::path::Path) {
    llmenv(dir)
        .current_dir(cwd)
        .args([
            "task",
            "session",
            "start",
            "s",
            "--context",
            "pick up at step 4",
            "--issue",
            "2337",
        ])
        .assert()
        .success();
}

#[test]
fn session_summary_json_carries_resume_context_and_task_detail() {
    let (dir, cwd) = (TempDir::new().unwrap(), plain_cwd());
    start_with_context(dir.path(), cwd.path());
    llmenv(dir.path())
        .current_dir(cwd.path())
        .args(["task", "add", "Do it", "--detail", "files: a.rs"])
        .assert()
        .success();
    let out = stdout_of(
        llmenv(dir.path())
            .current_dir(cwd.path())
            .args(["task", "session", "summary", "--format", "json"]),
    );
    let summary: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(summary["resume"]["context"], "pick up at step 4");
    assert_eq!(summary["resume"]["issues"][0], 2337);
    assert_eq!(summary["tasks"][0]["detail"], "files: a.rs");
}

#[test]
fn session_summary_human_prints_resume_context_and_task_detail() {
    let (dir, cwd) = (TempDir::new().unwrap(), plain_cwd());
    start_with_context(dir.path(), cwd.path());
    llmenv(dir.path())
        .current_dir(cwd.path())
        .args(["task", "add", "Do it", "--detail", "files: a.rs"])
        .assert()
        .success();
    let out = stdout_of(
        llmenv(dir.path())
            .current_dir(cwd.path())
            .args(["task", "session", "summary"]),
    );
    for needle in ["pick up at step 4", "gh issue view 2337", "files: a.rs"] {
        assert!(out.contains(needle), "missing {needle:?} in:\n{out}");
    }
}

#[test]
fn task_show_current_prints_resume_context_on_stderr_and_keeps_stdout_json() {
    let (dir, cwd) = (TempDir::new().unwrap(), plain_cwd());
    start_with_context(dir.path(), cwd.path());
    llmenv(dir.path())
        .current_dir(cwd.path())
        .args(["task", "add", "Do it"])
        .assert()
        .success();
    let output = llmenv(dir.path())
        .current_dir(cwd.path())
        .args(["task", "show", "--current"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["slug"], "do-it");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains("pick up at step 4") && stderr.contains("gh issue view 2337"),
        "{stderr}"
    );
}

// -- file flags are bounded (#2339 review) --

const FILE_FLAG_LIMIT: usize = 64 * 1024;

#[test]
fn context_file_refuses_a_device_instead_of_reading_it_forever() {
    let (dir, cwd) = (TempDir::new().unwrap(), plain_cwd());
    llmenv(dir.path())
        .current_dir(cwd.path())
        .timeout(std::time::Duration::from_secs(10))
        .args([
            "task",
            "session",
            "start",
            "s",
            "--context-file",
            "/dev/zero",
        ])
        .assert()
        .failure()
        .stderr(predicates::str::contains("not a regular file"));
}

#[test]
fn detail_file_refuses_a_device_instead_of_reading_it_forever() {
    let (dir, cwd) = (TempDir::new().unwrap(), plain_cwd());
    start_session_in(dir.path(), cwd.path(), "s");
    llmenv(dir.path())
        .current_dir(cwd.path())
        .timeout(std::time::Duration::from_secs(10))
        .args(["task", "add", "T", "--detail-file", "/dev/zero"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("not a regular file"));
}

#[test]
fn file_flags_accept_a_file_at_the_limit_and_refuse_one_byte_over() {
    let (dir, cwd) = (TempDir::new().unwrap(), plain_cwd());
    let at_limit = cwd.path().join("at.md");
    let over = cwd.path().join("over.md");
    std::fs::write(&at_limit, "a".repeat(FILE_FLAG_LIMIT)).unwrap();
    std::fs::write(&over, "a".repeat(FILE_FLAG_LIMIT + 1)).unwrap();
    llmenv(dir.path())
        .current_dir(cwd.path())
        .args(["task", "session", "start", "s", "--context-file"])
        .arg(&at_limit)
        .assert()
        .success();
    llmenv(dir.path())
        .current_dir(cwd.path())
        .args(["task", "session", "edit", "--context-file"])
        .arg(&over)
        .assert()
        .failure()
        .stderr(predicates::str::contains("more than 65536 bytes"));
}

#[test]
fn task_add_with_an_empty_detail_warns_and_stores_none() {
    let (dir, cwd) = (TempDir::new().unwrap(), plain_cwd());
    start_session_in(dir.path(), cwd.path(), "s");
    llmenv(dir.path())
        .current_dir(cwd.path())
        .args(["task", "add", "Empty", "--detail", ""])
        .assert()
        .success()
        .stderr(predicates::str::contains("detail is empty"));
    assert!(
        task_json(dir.path(), cwd.path(), "empty")
            .get("detail")
            .is_none()
    );
}

// --- Sub-tasks and the queue (#2455) ---

fn show_json(dir: &std::path::Path, slug: &str) -> serde_json::Value {
    let out = llmenv(dir).args(["task", "show", slug]).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap()
}

fn run_ok(dir: &std::path::Path, args: &[&str]) {
    llmenv(dir).args(args).assert().success();
}

#[test]
fn sub_tasks_run_in_parallel_and_the_parent_waits_for_them() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    run_ok(dir.path(), &["task", "add", "Review"]);
    for title in ["Scan", "Audit", "Hunt"] {
        run_ok(dir.path(), &["task", "add", title, "--child-of", "review"]);
    }
    for slug in ["scan", "audit", "hunt"] {
        run_ok(dir.path(), &["task", "start", slug]);
    }
    for slug in ["review", "scan", "audit", "hunt"] {
        assert_eq!(show_json(dir.path(), slug)["state"], "wip", "{slug}");
    }
    run_ok(dir.path(), &["task", "done", "scan"]);
    run_ok(dir.path(), &["task", "done", "audit"]);
    llmenv(dir.path())
        .args(["task", "done", "review"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("sub-tasks that are not done"))
        .stderr(predicates::str::contains("'hunt' (wip)"));
    run_ok(dir.path(), &["task", "done", "hunt"]);
    run_ok(dir.path(), &["task", "done", "review"]);
    assert_eq!(show_json(dir.path(), "review")["state"], "done");
}

#[test]
fn force_closes_a_parent_and_names_the_open_sub_tasks() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    run_ok(dir.path(), &["task", "add", "Review"]);
    run_ok(dir.path(), &["task", "add", "Scan", "--child-of", "review"]);
    run_ok(dir.path(), &["task", "start", "review"]);
    llmenv(dir.path())
        .args(["task", "done", "review", "--force"])
        .assert()
        .success()
        .stdout(predicates::str::contains("sub-tasks were not done (scan)"));
}

#[test]
fn a_queued_task_waits_for_the_task_ahead_of_it() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    run_ok(dir.path(), &["task", "add", "First"]);
    run_ok(dir.path(), &["task", "add", "Second"]);
    llmenv(dir.path())
        .args(["task", "start", "second"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("queued behind 'first' (open)"));
    run_ok(dir.path(), &["task", "start", "first"]);
    llmenv(dir.path())
        .args(["task", "start", "second"])
        .assert()
        .failure()
        .stderr(predicates::str::contains(
            "queued behind 'first' (in progress)",
        ));
    run_ok(dir.path(), &["task", "wait", "first", "needs a review"]);
    run_ok(dir.path(), &["task", "start", "second"]);
    assert_eq!(show_json(dir.path(), "second")["state"], "wip");
}

#[test]
fn force_and_parallel_skip_the_queue() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    run_ok(dir.path(), &["task", "add", "First"]);
    run_ok(dir.path(), &["task", "add", "Second"]);
    run_ok(dir.path(), &["task", "add", "Beside", "--parallel"]);
    run_ok(dir.path(), &["task", "start", "first"]);
    run_ok(dir.path(), &["task", "start", "beside"]);
    run_ok(dir.path(), &["task", "start", "second", "--force"]);
    assert_eq!(show_json(dir.path(), "beside")["state"], "wip");
    assert_eq!(show_json(dir.path(), "second")["state"], "wip");
}

#[test]
fn a_task_after_the_parent_waits_for_the_parent_and_not_its_children() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    run_ok(dir.path(), &["task", "add", "Review"]);
    run_ok(dir.path(), &["task", "add", "Scan", "--child-of", "review"]);
    run_ok(dir.path(), &["task", "add", "Summary"]);
    run_ok(dir.path(), &["task", "start", "scan"]);
    llmenv(dir.path())
        .args(["task", "start", "summary"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("queued behind 'review'"));
    run_ok(dir.path(), &["task", "done", "scan"]);
    run_ok(dir.path(), &["task", "done", "review"]);
    run_ok(dir.path(), &["task", "start", "summary"]);
}

#[test]
fn a_sub_task_can_wait_for_a_sibling() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    run_ok(dir.path(), &["task", "add", "Review"]);
    run_ok(dir.path(), &["task", "add", "Scan", "--child-of", "review"]);
    run_ok(
        dir.path(),
        &[
            "task",
            "add",
            "Report",
            "--child-of",
            "review",
            "--after",
            "scan",
        ],
    );
    llmenv(dir.path())
        .args(["task", "start", "report"])
        .assert()
        .failure()
        .stderr(predicates::str::contains(
            "blocked on not-done task(s): scan",
        ));
}

#[test]
fn child_of_rejects_a_done_parent_and_conflicting_flags() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path(), "sprint");
    run_ok(dir.path(), &["task", "add", "Review"]);
    llmenv(dir.path())
        .args(["task", "add", "Scan", "--child-of", "review", "--parallel"])
        .assert()
        .failure();
    llmenv(dir.path())
        .args([
            "task",
            "add",
            "Scan",
            "--child-of",
            "review",
            "--parent",
            "review",
        ])
        .assert()
        .failure();
    run_ok(dir.path(), &["task", "done", "review", "--force"]);
    llmenv(dir.path())
        .args(["task", "add", "Scan", "--child-of", "review"])
        .assert()
        .failure()
        .stderr(predicates::str::contains(
            "is done or abandoned, so it cannot take a sub-task",
        ));
}

#[test]
fn session_start_adds_the_first_tasks() {
    let dir = TempDir::new().unwrap();
    llmenv(dir.path())
        .args([
            "task", "session", "start", "sprint", "--task", "One", "--task", "Two",
        ])
        .assert()
        .success()
        .stdout(predicates::str::contains("Added task 'one'"))
        .stdout(predicates::str::contains("Added task 'two'"));
    let out = llmenv(dir.path())
        .args(["task", "ls", "--format", "json", "--all"])
        .output()
        .unwrap();
    let tasks: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(tasks.as_array().unwrap().len(), 2);
}

/// Two open sessions with no conversation id: the caller names neither, so a command that acts
/// on a session by id needs `--other-session` (#3478).
fn two_open_sessions(dir: &std::path::Path) {
    start_session(dir, "alpha");
    llmenv(dir)
        .args(["task", "session", "start", "beta", "--new"])
        .assert()
        .success();
    llmenv(dir)
        .args(["task", "add", "Beta step", "--session", "beta"])
        .assert()
        .success();
}

#[test]
fn session_finish_of_an_unowned_session_is_refused_without_other_session() {
    let dir = TempDir::new().unwrap();
    two_open_sessions(dir.path());

    llmenv(dir.path())
        .args(["task", "session", "finish", "beta", "--abandon-open"])
        .assert()
        .failure()
        .stderr(predicates::str::contains(
            "this command acts on session 'beta'",
        ));
    // The refusal left the task tagged to its session.
    llmenv(dir.path())
        .args(["task", "show", "beta-step"])
        .assert()
        .success()
        .stdout(predicates::str::contains("beta").and(predicates::str::contains("Dropped").not()));

    llmenv(dir.path())
        .args([
            "task",
            "session",
            "finish",
            "beta",
            "--abandon-open",
            "--other-session",
            "beta",
        ])
        .assert()
        .success();
    // The finish closed the session first, so the note must still land on the closed session (#3596).
    llmenv(dir.path())
        .args(["task", "session", "show", "beta"])
        .assert()
        .success()
        .stdout(predicates::str::contains(
            "acted on with --other-session beta",
        ));
}

#[test]
fn session_note_and_edit_of_an_unowned_session_are_refused_without_other_session() {
    let dir = TempDir::new().unwrap();
    two_open_sessions(dir.path());

    llmenv(dir.path())
        .args(["task", "session", "note", "a note", "--id", "beta"])
        .assert()
        .failure()
        .stderr(predicates::str::contains(
            "this command acts on session 'beta'",
        ));
    llmenv(dir.path())
        .args([
            "task",
            "session",
            "edit",
            "beta",
            "--other-session",
            "alpha",
        ])
        .assert()
        .failure()
        .stderr(predicates::str::contains("not 'alpha'"));
    llmenv(dir.path())
        .args([
            "task",
            "session",
            "note",
            "a note",
            "--id",
            "beta",
            "--other-session",
            "beta",
        ])
        .assert()
        .success();
}

// --- #3588: an implicit session read must not pick another conversation's session ---

#[test]
fn session_show_without_an_id_refuses_another_conversations_only_session() {
    let dir = TempDir::new().unwrap();
    llmenv(dir.path())
        .env("CLAUDE_CODE_SESSION_ID", "conv-owner")
        .args(["task", "session", "start", "solo"])
        .assert()
        .success();

    llmenv(dir.path())
        .args(["task", "session", "show"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("solo"));
    llmenv(dir.path())
        .env("CLAUDE_CODE_SESSION_ID", "conv-owner")
        .args(["task", "session", "show"])
        .assert()
        .success();
}

// --- #3596: a session override leaves a note that names the caller ---

#[test]
fn session_note_with_other_session_records_a_caller_note_on_the_session() {
    let dir = TempDir::new().unwrap();
    two_open_sessions(dir.path());

    llmenv(dir.path())
        .args([
            "task",
            "session",
            "note",
            "a note",
            "--id",
            "beta",
            "--other-session",
            "beta",
        ])
        .assert()
        .success();

    llmenv(dir.path())
        .args(["task", "session", "show", "beta"])
        .assert()
        .success()
        .stdout(predicates::str::contains(
            "acted on with --other-session beta",
        ));
}

// --- #3586: deleting a task with no session records the caller, or is refused ---

#[test]
fn clearing_a_task_with_no_session_records_on_the_callers_session_or_is_refused() {
    let dir = TempDir::new().unwrap();
    llmenv(dir.path())
        .env("CLAUDE_CODE_SESSION_ID", "conv-new")
        .args(["task", "session", "start", "second"])
        .assert()
        .success();
    // Two tasks that belong to no session, as a task file from before sessions does.
    let tasks = dir.path().join("tasks");
    std::fs::create_dir_all(&tasks).unwrap();
    for slug in ["orphan-one", "orphan-two"] {
        let file = format!(
            r#"{{"slug":"{slug}","title":"{slug}","created_at":"2026-01-01T00:00:00.000000000Z","updated_at":"2026-01-01T00:00:00.000000000Z"}}"#
        );
        std::fs::write(tasks.join(format!("{slug}.json")), file).unwrap();
    }

    // A caller with no conversation id has no session to record the deletion on.
    llmenv(dir.path())
        .args(["task", "clear", "orphan-two"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("no session to record"));

    llmenv(dir.path())
        .env("CLAUDE_CODE_SESSION_ID", "conv-new")
        .args(["task", "clear", "orphan-one"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "session", "show", "second"])
        .assert()
        .success()
        .stdout(predicates::str::contains(
            "Deleted tasks with no session: orphan-one",
        ));
}

// --- #3487: `session start --replace` of another conversation's session ---

#[test]
fn replace_of_another_conversations_session_needs_other_session() {
    let dir = TempDir::new().unwrap();
    llmenv(dir.path())
        .env("CLAUDE_CODE_SESSION_ID", "conv-old")
        .args(["task", "session", "start", "first"])
        .assert()
        .success();
    llmenv(dir.path())
        .env("CLAUDE_CODE_SESSION_ID", "conv-new")
        .args(["task", "session", "start", "second", "--replace"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("--other-session first"));
    llmenv(dir.path())
        .env("CLAUDE_CODE_SESSION_ID", "conv-new")
        .args([
            "task",
            "session",
            "start",
            "second",
            "--other-session",
            "first",
        ])
        .assert()
        .failure();
    llmenv(dir.path())
        .env("CLAUDE_CODE_SESSION_ID", "conv-new")
        .args([
            "task",
            "session",
            "start",
            "second",
            "--replace",
            "--other-session",
            "first",
        ])
        .assert()
        .success();
}
