//! The batch forms of `llmenv task add`, `start`, and `done`, and `done --next` (#3901).

use std::path::Path;

use anyhow::Context;

use super::caller_session_for_task;
use super::task_done;
use super::task_run::start_guarded;
use crate::task::ownership::Caller;
use crate::task::{self, Task, with_store_lock};

/// Run `step` for each of `items`, in order. The first failure stops the run. Its error names the
/// number of items that finished, the item that failed, and the items that did not run, because
/// the finished items are saved and the caller must not run them again.
///
/// # Errors
/// Returns the error of the first failed `step`, with that text added.
pub(super) fn each(
    verb: &str,
    items: &[String],
    mut step: impl FnMut(&str) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    for (index, item) in items.iter().enumerate() {
        step(item).with_context(|| {
            let not_run = &items[index + 1..];
            let rest = if not_run.is_empty() {
                String::new()
            } else {
                format!(". Not run: {}", not_run.join(", "))
            };
            format!(
                "`task {verb}` stopped: {index} of {} done, and it failed on '{item}'{rest}",
                items.len()
            )
        })?;
    }
    Ok(())
}

/// `llmenv task done [IDS...] [--next]`. Without ids, `--next` closes the current task of the
/// caller's session. With `--next`, the next task of that session starts after the last close.
///
/// # Errors
/// Returns the error of a failed close or of the start of the next task.
pub(super) fn done(
    state_dir: &Path,
    ids: &[String],
    force: bool,
    next: bool,
    other_session: Option<&str>,
) -> anyhow::Result<()> {
    let ids = if ids.is_empty() {
        vec![current_task_slug(state_dir)?]
    } else {
        ids.to_vec()
    };
    let mut last = String::new();
    each("done", &ids, |id| {
        last = task_done::run(state_dir, id, force, other_session)?;
        Ok(())
    })?;
    if next {
        start_next_after(state_dir, &last)?;
    }
    Ok(())
}

/// The slug of the current task of the session of this conversation.
fn current_task_slug(state_dir: &Path) -> anyhow::Result<String> {
    let session = match caller_session_for_task(state_dir)? {
        Caller::Session(id) => id,
        Caller::Unidentified(reason) => anyhow::bail!(
            "cannot find the current task: {reason}. Fix: pass the id of the task to close"
        ),
    };
    let all = task::list_tasks_strict(state_dir)?.into_vec();
    let session_tasks: Vec<Task> = all
        .into_iter()
        .filter(|t| t.session.as_deref() == Some(session.as_str()))
        .collect();
    task::resolve_current_task(&session_tasks)
        .map(|t| t.slug)
        .with_context(|| {
            format!("session '{session}' has no task to close. Fix: pass the id of a task")
        })
}

/// Start the task that follows `closed` in its session, or say that none follows.
fn start_next_after(state_dir: &Path, closed: &str) -> anyhow::Result<()> {
    let all = task::list_tasks_strict(state_dir)?.into_vec();
    let Some(closed_task) = all.iter().find(|t| t.slug == closed) else {
        anyhow::bail!(
            "the closed task '{closed}' is not in the task store. Fix: run `llmenv task ls`"
        );
    };
    let session_tasks: Vec<Task> = all
        .iter()
        .filter(|t| t.session == closed_task.session)
        .cloned()
        .collect();
    match task::resolve_next_task(&all, &session_tasks, closed_task) {
        Some(next) => with_store_lock(state_dir, || {
            start_guarded(state_dir, &next.slug, (false, false), None)
        }),
        None => {
            println!("No next task to start.");
            Ok(())
        }
    }
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test code")]
mod tests {
    use super::each;

    fn items(names: &[&str]) -> Vec<String> {
        names.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn every_item_runs_in_order() {
        let mut seen = Vec::new();
        each("add", &items(&["a", "b", "c"]), |item| {
            seen.push(item.to_string());
            Ok(())
        })
        .expect("every item runs");
        assert_eq!(seen, ["a", "b", "c"]);
    }

    #[test]
    fn the_first_failure_stops_the_run_and_names_the_rest() {
        let mut seen = Vec::new();
        let err = each("done", &items(&["a", "b", "c", "d"]), |item| {
            seen.push(item.to_string());
            if item == "b" {
                anyhow::bail!("cannot close b");
            }
            Ok(())
        })
        .expect_err("the second item fails");
        assert_eq!(seen, ["a", "b"], "items after the failure must not run");
        let text = format!("{err:#}");
        assert!(
            text.contains("`task done` stopped: 1 of 4 done, and it failed on 'b'. Not run: c, d"),
            "{text}"
        );
        assert!(
            text.contains("cannot close b"),
            "the cause must stay: {text}"
        );
    }

    #[test]
    fn a_failure_of_the_last_item_names_no_remaining_items() {
        let err = each("start", &items(&["a", "b"]), |item| {
            anyhow::ensure!(item != "b", "no");
            Ok(())
        })
        .expect_err("the last item fails");
        let text = format!("{err:#}");
        assert!(text.contains("1 of 2 done, and it failed on 'b'"), "{text}");
        assert!(!text.contains("Not run"), "{text}");
    }
}
