//! The batch forms of `llmenv task add`, `start`, and `done`, and `done --next` (#3901).

use std::path::Path;

use anyhow::Context;

use super::caller_session_for_task;
use super::task_done;
use super::task_run::start_guarded;
use super::tasks_of_session;
use crate::task::ownership::Caller;
use crate::task::{self, with_store_lock};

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
    done_with(
        &ids,
        |id| task_done::run(state_dir, id, force, other_session),
        next.then_some(|closed: &str| start_next_after(state_dir, closed, other_session)),
    )
}

/// The loop of [`done`], with the close and the start of the next task passed in. A close that is
/// saved counts as done even when its audit note failed: the batch goes on, starts the next task,
/// and then reports the audit failures, so a retry does not meet "already done" (#4273).
fn done_with(
    ids: &[String],
    mut close: impl FnMut(&str) -> anyhow::Result<task_done::Closed>,
    start_next: Option<impl FnOnce(&str) -> anyhow::Result<()>>,
) -> anyhow::Result<()> {
    let mut last = String::new();
    let mut audit_failures = Vec::new();
    let run = each("done", ids, |id| {
        let closed = close(id)?;
        if let Some(e) = closed.audit_error {
            audit_failures.push(format!("'{}': {e:#}", closed.slug));
        }
        last = closed.slug;
        Ok(())
    })
    .and_then(|()| start_next.map_or(Ok(()), |start| start(&last)));
    if audit_failures.is_empty() {
        return run;
    }
    // The audit failures are reported on every exit path, because a later failure must not hide a
    // close whose note is lost.
    let audit = format!(
        "the tasks that closed are saved, but the audit note of --other-session was not saved for {}",
        audit_failures.join("; ")
    );
    match run {
        Ok(()) => Err(anyhow::anyhow!(audit)),
        Err(e) => Err(e.context(audit)),
    }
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
    let session_tasks = tasks_of_session(&all, &session);
    task::resolve_current_task(&session_tasks)
        .map(|t| t.slug)
        .with_context(|| {
            format!("session '{session}' has no task to close. Fix: pass the id of a task")
        })
}

/// Start the task that follows `closed` in its session, or say that none follows. The start
/// uses the same `--other-session` as the close.
fn start_next_after(
    state_dir: &Path,
    closed: &str,
    other_session: Option<&str>,
) -> anyhow::Result<()> {
    let all = task::list_tasks_strict(state_dir)?.into_vec();
    let Some(closed_task) = all.iter().find(|t| t.slug == closed) else {
        anyhow::bail!(
            "the closed task '{closed}' is not in the task store. Fix: run `llmenv task ls`"
        );
    };
    let session_tasks = match closed_task.session.as_deref() {
        Some(session) => tasks_of_session(&all, session),
        None => all
            .iter()
            .filter(|t| t.session.is_none())
            .cloned()
            .collect(),
    };
    match task::resolve_next_task(&all, &session_tasks, closed_task) {
        Some(next) => with_store_lock(state_dir, || {
            start_guarded(state_dir, &next.slug, (false, false), other_session)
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
    use super::{done_with, each};
    use proptest::prelude::*;

    fn items(names: &[&str]) -> Vec<String> {
        names.iter().map(ToString::to_string).collect()
    }

    fn closed(slug: &str, audit: Option<&str>) -> super::task_done::Closed {
        super::task_done::Closed {
            slug: slug.to_string(),
            audit_error: audit.map(|a| anyhow::anyhow!("{a}")),
        }
    }

    /// #4273: a close that is saved with a failed audit note counts as done, the next task starts,
    /// and the error names the audit failure and says the tasks are closed.
    #[test]
    fn a_failed_audit_note_does_not_undo_the_close_or_skip_the_next_start() {
        let mut closes = Vec::new();
        let mut started = Vec::new();
        let err = done_with(
            &items(&["a", "b"]),
            |id| {
                closes.push(id.to_string());
                Ok(closed(id, (id == "a").then_some("disk full")))
            },
            Some(|slug: &str| {
                started.push(slug.to_string());
                Ok(())
            }),
        )
        .expect_err("the audit failure is reported");
        assert_eq!(closes, ["a", "b"], "the item after the audit failure runs");
        assert_eq!(started, ["b"], "--next starts after the last close");
        let text = format!("{err:#}");
        assert!(text.contains("the tasks that closed are saved"), "{text}");
        assert!(text.contains("'a': disk full"), "{text}");
    }

    /// A later failure keeps the audit failure of an earlier close in the error.
    #[test]
    fn a_later_failure_still_names_the_lost_audit_note() {
        let err = done_with(
            &items(&["a", "b"]),
            |id| {
                anyhow::ensure!(id != "b", "cannot close b");
                Ok(closed(id, Some("disk full")))
            },
            None::<fn(&str) -> anyhow::Result<()>>,
        )
        .expect_err("the second close fails");
        let text = format!("{err:#}");
        assert!(text.contains("cannot close b"), "{text}");
        assert!(text.contains("'a': disk full"), "{text}");
    }

    #[test]
    fn without_an_audit_failure_the_batch_succeeds() {
        done_with(
            &items(&["a"]),
            |id| Ok(closed(id, None)),
            None::<fn(&str) -> anyhow::Result<()>>,
        )
        .expect("a clean close");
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

    proptest! {
        // With `fail_at` set, the run stops there: `fail_at + 1` steps ran, and the error names the
        // count, the failed item, and exactly the items that did not run. With none, all run.
        #[test]
        fn the_run_stops_at_the_first_failure(
            names in proptest::collection::vec("[a-z]{1,6}", 1..8),
            fail_at in proptest::option::of(0usize..8),
        ) {
            let fail_at = fail_at.filter(|k| *k < names.len());
            let mut ran = Vec::new();
            let result = each("done", &names, |item| {
                ran.push(item.to_string());
                // The step fails at the index `fail_at`, not at every equal name.
                if Some(ran.len() - 1) == fail_at {
                    anyhow::bail!("boom");
                }
                Ok(())
            });
            match fail_at {
                None => {
                    prop_assert!(result.is_ok());
                    prop_assert_eq!(ran, names);
                }
                Some(k) => {
                    prop_assert_eq!(ran.len(), k + 1);
                    let text = format!("{:#}", result.expect_err("a failing step must fail the run"));
                    let head = format!("{k} of {} done, and it failed on '{}'", names.len(), names[k]);
                    prop_assert!(text.contains(&head), "{}", text);
                    let not_run = names[k + 1..].join(", ");
                    prop_assert_eq!(text.contains(". Not run: "), !not_run.is_empty());
                    if !not_run.is_empty() {
                        prop_assert!(text.contains(&format!(". Not run: {not_run}")), "{}", text);
                    }
                }
            }
        }
    }
}
