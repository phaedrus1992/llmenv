#![expect(clippy::unwrap_used, reason = "test scaffolding")]
//! An abandoned task keeps its session, is stamped, and `task ls` hides it (#4253).

use tempfile::TempDir;

use crate::support::isolated_llmenv_cmd as llmenv;

/// The slugs that `task ls --all` prints, with the extra flags.
fn listed(dir: &std::path::Path, extra: &[&str]) -> Vec<String> {
    let mut args = vec!["task", "ls", "--format", "json", "--all"];
    args.extend_from_slice(extra);
    let out = llmenv(dir).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let tasks: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    tasks
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["slug"].as_str().unwrap().to_string())
        .collect()
}

/// A session with one finished task and one that never finished, then `finish --abandon-open`.
fn abandon_one(dir: &std::path::Path) {
    llmenv(dir)
        .args([
            "task", "session", "start", "work", "--task", "kept", "--task", "left",
        ])
        .assert()
        .success();
    llmenv(dir)
        .args(["task", "start", "kept"])
        .assert()
        .success();
    llmenv(dir)
        .args(["task", "done", "kept"])
        .assert()
        .success();
    llmenv(dir)
        .args(["task", "session", "finish", "work", "--abandon-open"])
        .assert()
        .success();
}

#[test]
fn ls_hides_an_abandoned_task_and_abandoned_lists_only_it() {
    let dir = TempDir::new().unwrap();
    abandon_one(dir.path());

    assert_eq!(listed(dir.path(), &[]), ["kept"]);
    assert_eq!(listed(dir.path(), &["--abandoned"]), ["left"]);
}

#[test]
fn an_abandoned_task_keeps_its_session_and_a_stamp() {
    let dir = TempDir::new().unwrap();
    abandon_one(dir.path());

    let out = llmenv(dir.path())
        .args(["task", "show", "left"])
        .output()
        .unwrap();
    let task: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(task["session"].is_string(), "{task}");
    assert!(task["abandoned_at"].is_string(), "{task}");
    assert_eq!(task["state"], "open", "the state is not changed");
}

/// A task file with no session, as one from before sessions, or one that an old abandon left.
fn write_sessionless_task(dir: &std::path::Path, slug: &str) {
    let tasks = dir.join("tasks");
    std::fs::create_dir_all(&tasks).unwrap();
    let file = format!(
        r#"{{"slug":"{slug}","title":"{slug}","created_at":"2026-01-01T00:00:00.000000000Z","updated_at":"2026-01-01T00:00:00.000000000Z"}}"#
    );
    std::fs::write(tasks.join(format!("{slug}.json")), file).unwrap();
}

fn write_config(dir: &std::path::Path) {
    std::fs::write(
        dir.join("config.yaml"),
        "cache:\n  cache_dir: ~/cache\n  cache_retention_hours: 168\n",
    )
    .unwrap();
}

/// `clean --dry-run` lists a task with no session and the rule, and changes nothing. A real
/// `clean` abandons it and keeps its file (#4253).
#[test]
fn clean_lists_then_abandons_a_task_with_no_session_and_keeps_its_file() {
    let dir = TempDir::new().unwrap();
    write_config(dir.path());
    write_sessionless_task(dir.path(), "lost-one");

    let dry = llmenv(dir.path())
        .args(["clean", "--dry-run"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&dry.stderr);
    assert!(
        text.contains("task lost-one: belongs to no session"),
        "{text}"
    );
    assert_eq!(
        listed(dir.path(), &[]),
        ["lost-one"],
        "a dry run changes nothing"
    );

    let real = llmenv(dir.path()).args(["clean"]).output().unwrap();
    assert!(
        real.status.success(),
        "{}",
        String::from_utf8_lossy(&real.stderr)
    );
    assert!(
        listed(dir.path(), &[]).is_empty(),
        "ls hides the abandoned task"
    );
    assert_eq!(listed(dir.path(), &["--abandoned"]), ["lost-one"]);
    assert!(dir.path().join("tasks").join("lost-one.json").is_file());
}
