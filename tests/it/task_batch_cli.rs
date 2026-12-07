#![expect(clippy::unwrap_used, reason = "test scaffolding")]
//! The batch forms of `llmenv task add`, `start`, and `done`, and `done --next` (#3901).
//!
//! Each test drives the compiled binary with a temporary `LLMENV_STATE_DIR`, as `task_cli` does.

use predicates::prelude::PredicateBooleanExt;
use tempfile::TempDir;

use crate::support::isolated_llmenv_cmd as llmenv;

fn start_session(dir: &std::path::Path) {
    llmenv(dir)
        .args(["task", "session", "start", "batch"])
        .assert()
        .success();
}

/// The slug and state of every task, in the order of `task ls`.
fn slugs_and_states(dir: &std::path::Path) -> Vec<(String, String)> {
    let out = llmenv(dir)
        .args(["task", "ls", "--format", "json", "--all"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let tasks: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    tasks
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            (
                t["slug"].as_str().unwrap().to_string(),
                t["state"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

#[test]
fn add_takes_several_titles_and_keeps_their_order() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path());
    llmenv(dir.path())
        .args(["task", "add", "first step", "second step", "third step"])
        .assert()
        .success();
    let tasks = slugs_and_states(dir.path());
    let slugs: Vec<&str> = tasks.iter().map(|(s, _)| s.as_str()).collect();
    assert_eq!(slugs, ["first-step", "second-step", "third-step"]);
    assert!(tasks.iter().all(|(_, state)| state == "open"));
}

#[test]
fn add_needs_at_least_one_title() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path());
    llmenv(dir.path())
        .args(["task", "add"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("TITLE"));
}

#[test]
fn done_next_closes_the_current_task_and_starts_the_next_one() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path());
    llmenv(dir.path())
        .args(["task", "add", "one", "two", "three"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "start", "one"])
        .assert()
        .success();

    llmenv(dir.path())
        .args(["task", "done", "one", "--next"])
        .assert()
        .success()
        .stdout(
            predicates::str::contains("Completed 'one'")
                .and(predicates::str::contains("Started 'two'")),
        );

    // With no id, `--next` closes the current task, which is `two`.
    llmenv(dir.path())
        .args(["task", "done", "--next"])
        .assert()
        .success()
        .stdout(
            predicates::str::contains("Completed 'two'")
                .and(predicates::str::contains("Started 'three'")),
        );

    llmenv(dir.path())
        .args(["task", "done", "--next"])
        .assert()
        .success()
        .stdout(
            predicates::str::contains("Completed 'three'")
                .and(predicates::str::contains("No next task to start.")),
        );
    assert!(
        slugs_and_states(dir.path())
            .iter()
            .all(|(_, s)| s == "done")
    );
}

#[test]
fn done_without_an_id_or_next_is_refused() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path());
    llmenv(dir.path()).args(["task", "done"]).assert().failure();
}

#[test]
fn a_failed_batch_names_what_finished_and_what_did_not_run() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path());
    llmenv(dir.path())
        .args(["task", "add", "alpha", "beta"])
        .assert()
        .success();
    llmenv(dir.path())
        .args(["task", "start", "alpha"])
        .assert()
        .success();

    llmenv(dir.path())
        .args(["task", "done", "alpha", "no-such-task", "beta"])
        .assert()
        .failure()
        .stderr(
            predicates::str::contains("1 of 3 done, and it failed on 'no-such-task'")
                .and(predicates::str::contains("Not run: beta")),
        );
    let states = slugs_and_states(dir.path());
    assert!(
        states.contains(&("alpha".to_string(), "done".to_string())),
        "{states:?}"
    );
    assert!(
        states.contains(&("beta".to_string(), "open".to_string())),
        "{states:?}"
    );
}

#[test]
fn start_takes_several_ids_and_stops_at_the_first_refusal() {
    let dir = TempDir::new().unwrap();
    start_session(dir.path());
    llmenv(dir.path())
        .args(["task", "add", "head", "behind"])
        .assert()
        .success();
    // `behind` queues after `head`, so it cannot start while `head` is open.
    llmenv(dir.path())
        .args(["task", "start", "head", "behind"])
        .assert()
        .failure()
        .stderr(predicates::str::contains(
            "1 of 2 done, and it failed on 'behind'",
        ));
    let states = slugs_and_states(dir.path());
    assert!(
        states.contains(&("head".to_string(), "wip".to_string())),
        "{states:?}"
    );
}

/// Run `llmenv task ...` as the conversation `conv`.
fn as_conv(dir: &std::path::Path, conv: &str, args: &[&str]) -> assert_cmd::assert::Assert {
    llmenv(dir)
        .env("CLAUDE_CODE_SESSION_ID", conv)
        .args(args)
        .assert()
}

#[test]
fn done_next_with_other_session_starts_the_next_task_of_that_session() {
    let dir = TempDir::new().unwrap();
    as_conv(
        dir.path(),
        "conv-old",
        &["task", "session", "start", "first"],
    )
    .success();
    as_conv(dir.path(), "conv-old", &["task", "add", "alpha", "beta"]).success();
    as_conv(dir.path(), "conv-old", &["task", "start", "alpha"]).success();

    as_conv(
        dir.path(),
        "conv-new",
        &[
            "task",
            "done",
            "alpha",
            "--other-session",
            "first",
            "--next",
        ],
    )
    .success()
    .stdout(predicates::str::contains("Started 'beta'"));
}

#[test]
fn a_task_of_another_session_is_refused_without_the_override() {
    let dir = TempDir::new().unwrap();
    as_conv(
        dir.path(),
        "conv-old",
        &["task", "session", "start", "first"],
    )
    .success();
    as_conv(dir.path(), "conv-old", &["task", "add", "alpha", "beta"]).success();
    as_conv(dir.path(), "conv-old", &["task", "start", "alpha"]).success();
    as_conv(
        dir.path(),
        "conv-new",
        &["task", "session", "start", "mine", "--new"],
    )
    .success();
    as_conv(dir.path(), "conv-new", &["task", "add", "own"]).success();
    as_conv(dir.path(), "conv-new", &["task", "start", "own"]).success();

    // The first id is the caller's own task. The second belongs to another session, so the batch
    // stops there, and the first stays done.
    as_conv(dir.path(), "conv-new", &["task", "done", "own", "alpha"])
        .failure()
        .stderr(
            predicates::str::contains("1 of 2 done, and it failed on 'alpha'")
                .and(predicates::str::contains("--other-session")),
        );
    let states = slugs_and_states(dir.path());
    assert!(
        states.contains(&("own".to_string(), "done".to_string())),
        "{states:?}"
    );
    assert!(
        states.contains(&("alpha".to_string(), "wip".to_string())),
        "{states:?}"
    );
}
