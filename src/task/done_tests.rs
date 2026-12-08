//! `task done` on a task that was never started (#2416, #4253).

use super::*;
use tempfile::TempDir;

/// A detached task in a test session.
fn mk(dir: &Path, title: &str, parent: Option<&str>) -> anyhow::Result<Task> {
    let parent_spec = match parent {
        Some(p) => ParentSpec::Explicit(p),
        None => ParentSpec::Detached,
    };
    add_task_for_session(dir, title, parent_spec, "test-session")
}

/// The work happened, so a start that would be accepted is not needed: the close stands for it.
#[test]
fn done_closes_an_open_task_whose_start_would_work_and_notes_the_skip() {
    let dir = TempDir::new().expect("test");
    let task = mk(dir.path(), "Never started", None).expect("test");
    let completed = complete_task(dir.path(), &task.slug, false).expect("a startable task closes");
    assert_eq!(completed.prior, TaskState::Open);
    assert_eq!(completed.task.state, TaskState::Done);
    let note = completed.skipped_start_note().expect("the skip is noted");
    assert!(note.contains(&format!("llmenv task start --reopen {}", task.slug)));
}

/// A task queued behind another one cannot start, so its close is refused. The refusal names the
/// task in the way and the command to run again, and `--force` stays the way out.
#[test]
fn done_refuses_an_open_task_behind_another_and_names_the_way_on() {
    let dir = TempDir::new().expect("test");
    let first = mk(dir.path(), "First", None).expect("test");
    let second = mk(dir.path(), "Second", None).expect("test");
    let err = complete_task(dir.path(), &second.slug, false).expect_err("the start is refused");
    let text = format!("{err:#}");
    assert!(text.contains(&first.slug), "{text}");
    assert!(
        text.contains(&format!("llmenv task done {}", second.slug)),
        "{text}"
    );
    assert!(text.contains("--force"), "{text}");
    assert_eq!(
        load_task(dir.path(), &second.slug).expect("test").state,
        TaskState::Open,
        "a refused done leaves the task open"
    );
    complete_task(dir.path(), &second.slug, true).expect("--force closes it");
}

/// An abandoned blocker is settled, so a task that waits on it can start.
#[test]
fn an_abandoned_blocker_no_longer_blocks() {
    let dir = TempDir::new().expect("test");
    let mut blocker = mk(dir.path(), "Blocker", None).expect("test");
    let task = mk(dir.path(), "Waiter", None).expect("test");
    blocker.abandoned_at = Some("2026-01-01T00:00:00.000000000Z".to_owned());
    let mut waiter = task;
    waiter.blocked_on.push(blocker.slug.clone());
    let by_slug: HashMap<&str, &Task> = [(blocker.slug.as_str(), &blocker)].into();
    assert_eq!(blockers::unmet_blocker(&waiter, &by_slug), None);
}
