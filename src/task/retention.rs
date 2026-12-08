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

pub(crate) use limits::Limits;
pub(crate) use plan::{Stale, plan};

use super::session;
use super::{TaskNote, now_rfc3339};

/// What a sweep did.
#[derive(Debug, Default)]
pub(crate) struct Swept {
    pub(crate) closed: usize,
    /// Each item that could not be closed, with the cause.
    pub(crate) failed: Vec<(String, String)>,
}

/// Close each stale item: a task is abandoned, and a session is finished with its unfinished
/// tasks abandoned. A failure is kept with its cause, and the sweep goes on.
pub(crate) fn apply(state_dir: &Path, stale: &[Stale]) -> Swept {
    let mut swept = Swept::default();
    for entry in stale {
        let result = match entry {
            Stale::Task { slug, rule } => abandon_task(state_dir, slug, rule),
            Stale::Session { id, .. } => session::finish_session(state_dir, id, true).map(drop),
        };
        match result {
            Ok(()) => swept.closed += 1,
            Err(e) => swept.failed.push((entry.label(), format!("{e:#}"))),
        }
    }
    swept
}

/// Abandon one task, under the store lock. A task that another process settled meanwhile stays
/// as it is.
fn abandon_task(state_dir: &Path, slug: &str, rule: &str) -> anyhow::Result<()> {
    super::with_store_lock(state_dir, || {
        let mut task = super::load_task(state_dir, slug)?;
        if task.is_settled() {
            return Ok(());
        }
        let now = now_rfc3339();
        task.notes.push(TaskNote {
            at: now.clone(),
            text: format!("Abandoned by `llmenv clean`: {rule}."),
        });
        task.abandoned_at = Some(now.clone());
        task.updated_at = now;
        super::save_task(state_dir, &task)
    })
}

#[cfg(test)]
#[expect(clippy::unwrap_used, clippy::panic, reason = "test code")]
mod tests;
