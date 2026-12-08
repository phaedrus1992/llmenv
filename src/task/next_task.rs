//! Which task is current, and which comes next, in a session (#926, #1117).

use std::collections::HashMap;

use super::{
    Task, TaskState, ancestors, blockers, display_rows, most_recently_updated, startability,
};

/// Resolve the "current" task for `task show --current`/`--next` (#1117):
/// the `wip` task (most recently updated, if somehow more than one),
/// falling back to the most recently updated non-`done` task when nothing
/// is `wip`. `tasks` is expected to already be scoped to one session — this
/// makes no session judgment of its own.
#[must_use]
pub(crate) fn resolve_current_task(tasks: &[Task]) -> Option<Task> {
    most_recently_updated(tasks.iter().filter(|t| t.state == TaskState::Wip))
        .or_else(|| most_recently_updated(tasks.iter().filter(|t| !t.is_settled())))
        .cloned()
}

/// Resolve the next actionable task after `current`, in the same
/// parent-before-children execution order `task ls` displays (#926): walk
/// forward from `current`'s position among `session_tasks`, skipping `done`
/// and `waiting` tasks (a `waiting` task is paused on something outside the
/// agent's control, not a legitimate "next" step — see [`TaskState::Waiting`])
/// and any task whose `blocked_on` refs aren't all `done` (resolved against
/// `all_tasks`, since a blocker can live in a different session than the
/// task it blocks), and any task that `task start` refuses for the queue or an ancestor, as
/// [`startability::refusal`] decides (#3773). A task with a damaged parent link is skipped with no
/// message here. `None` if `current` isn't found in `session_tasks`, or nothing after it
/// qualifies.
#[must_use]
pub(crate) fn resolve_next_task(
    all_tasks: &[Task],
    session_tasks: &[Task],
    current: &Task,
) -> Option<Task> {
    let order = execution_order(session_tasks);
    let pos = order.iter().position(|t| t.slug == current.slug)?;
    let by_slug: HashMap<&str, &Task> = all_tasks.iter().map(|t| (t.slug.as_str(), t)).collect();
    order.into_iter().skip(pos + 1).find(|t| {
        !(t.is_settled() || t.state == TaskState::Waiting)
            && startability::refusal(t, all_tasks, &by_slug, true).is_none()
    })
}

/// Every task after `current` that `task show --next` cannot offer because its blocker walk
/// loops or a parent link is damaged (#3777), each with the text of the loop and its fix, in
/// execution order. `resolve_next_task` skips such a task with no sign, so the caller asks this to
/// name each one (#3618).
#[must_use]
pub(crate) fn next_task_loops(
    all_tasks: &[Task],
    session_tasks: &[Task],
    current: &Task,
) -> Vec<(String, String)> {
    let order = execution_order(session_tasks);
    let Some(pos) = order.iter().position(|t| t.slug == current.slug) else {
        return Vec::new();
    };
    let by_slug: HashMap<&str, &Task> = all_tasks.iter().map(|t| (t.slug.as_str(), t)).collect();
    order
        .iter()
        .skip(pos + 1)
        .filter(|t| !(t.is_settled() || t.state == TaskState::Waiting))
        .filter_map(|t| {
            blockers::blocker_walk_error(t, &by_slug)
                .or_else(|| ancestors::ancestor_damage(t, all_tasks))
                .map(|e| (t.slug.clone(), e))
        })
        .collect()
}

/// Parent-before-children execution order for a single session's tasks —
/// [`display_rows`]'s own forest ordering with a single (empty-priority)
/// group, reused as the walk order for `task show --next`'s parent/child
/// chaining so the two can never drift apart.
pub(crate) fn execution_order(tasks: &[Task]) -> Vec<Task> {
    display_rows(tasks.to_vec(), &[])
        .into_iter()
        .map(|r| r.task)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{resolve_current_task, resolve_next_task};
    use crate::task::{Relation, Task, TaskState};

    fn task(slug: &str, state: TaskState, abandoned: bool) -> Task {
        Task {
            slug: slug.to_owned(),
            title: slug.to_owned(),
            state,
            parent: None,
            relation: Relation::Queued,
            parallel: false,
            blocked_on: Vec::new(),
            notes: Vec::new(),
            detail: None,
            session: Some("s".to_owned()),
            created_at: format!("2026-01-01T00:00:00.00000000{}Z", slug.len()),
            updated_at: "2026-01-01T00:00:00.000000000Z".to_owned(),
            abandoned_at: abandoned.then(|| "2026-02-01T00:00:00.000000000Z".to_owned()),
        }
    }

    /// An abandoned task is finished for the work in hand, so it is not the current task (#4253).
    #[test]
    fn an_abandoned_task_is_not_current() {
        let tasks = [
            task("a", TaskState::Open, true),
            task("b", TaskState::Open, false),
        ];
        assert_eq!(
            resolve_current_task(&tasks).map(|t| t.slug),
            Some("b".to_owned())
        );
        let only_abandoned = [task("a", TaskState::Open, true)];
        assert!(resolve_current_task(&only_abandoned).is_none());
    }

    /// An abandoned task is never offered as the next task.
    #[test]
    fn an_abandoned_task_is_not_next() {
        let tasks = vec![
            task("aa", TaskState::Done, false),
            task("b", TaskState::Open, true),
            task("ccc", TaskState::Open, false),
        ];
        let current = tasks[0].clone();
        let next = resolve_next_task(&tasks, &tasks, &current);
        assert_eq!(next.map(|t| t.slug), Some("ccc".to_owned()));
    }
}
