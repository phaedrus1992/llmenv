//! Stale tasks and sessions: what `llmenv clean` abandons and finishes (#4253).
//!
//! A task is stale when it is not settled and its last update is older than the limit of its
//! state. A task with no session is stale at once, because nothing tracks it. A session is stale
//! when it is open and has had no activity for the session limit. A stale item is closed and
//! never deleted. The plan is a pure function of the store and the clock, so a dry run and a real
//! run list the same items.

mod limits;
mod plan;

use std::path::Path;
use std::time::SystemTime;

pub(crate) use limits::Limits;
pub(crate) use plan::{Stale, plan};
use plan::{session_rule, task_rule};

use super::session;
use super::{TaskNote, now_rfc3339};

/// What a sweep did.
#[derive(Debug, Default)]
pub(crate) struct Swept {
    pub(crate) closed: usize,
    /// Items that were no longer stale when the sweep reached them, because they changed after the
    /// plan. They are left as they are.
    pub(crate) skipped: usize,
    /// Each item that could not be closed, with the cause.
    pub(crate) failed: Vec<(String, String)>,
}

/// Close each stale item: a task is abandoned, and a session is finished with its unfinished
/// tasks abandoned. Each item is read again under the lock and judged by the same rule, so an
/// item that an agent updated after the plan is left alone. A failure is kept with its cause, and
/// the sweep goes on.
pub(crate) fn apply(state_dir: &Path, stale: &[Stale], limits: &Limits, now: SystemTime) -> Swept {
    let mut swept = Swept::default();
    for entry in stale {
        let result = match entry {
            Stale::Task { slug, .. } => abandon_task(state_dir, slug, limits, now),
            Stale::Session { id, .. } => finish_stale_session(state_dir, id, limits, now),
        };
        match result {
            Ok(true) => swept.closed += 1,
            Ok(false) => swept.skipped += 1,
            Err(e) => swept.failed.push((entry.label(), format!("{e:#}"))),
        }
    }
    swept
}

/// Finish one session, when it is still stale. `false` means it changed since the plan.
fn finish_stale_session(
    state_dir: &Path,
    id: &str,
    limits: &Limits,
    now: SystemTime,
) -> anyhow::Result<bool> {
    super::with_store_lock(state_dir, || {
        let current = session::load_existing_session(state_dir, id)?;
        if session_rule(&current, limits, now).is_none() {
            return Ok(false);
        }
        session::finish_session(state_dir, id, true).map(|_| true)
    })
}

/// Abandon one task, under the store lock, when it is still stale by the rule of the plan. A task
/// that another process settled or updated meanwhile stays as it is, and `false` says so.
fn abandon_task(
    state_dir: &Path,
    slug: &str,
    limits: &Limits,
    now: SystemTime,
) -> anyhow::Result<bool> {
    super::with_store_lock(state_dir, || {
        let mut task = super::load_task(state_dir, slug)?;
        let Some(rule) = (!task.is_settled())
            .then(|| task_rule(&task, limits, now))
            .flatten()
        else {
            return Ok(false);
        };
        let stamp = now_rfc3339();
        task.notes.push(TaskNote {
            at: stamp.clone(),
            text: format!("Abandoned by `llmenv clean`: {rule}."),
        });
        task.abandoned_at = Some(stamp.clone());
        task.updated_at = stamp;
        super::save_task(state_dir, &task).map(|()| true)
    })
}

#[cfg(test)]
#[expect(clippy::unwrap_used, clippy::panic, reason = "test code")]
mod tests;
