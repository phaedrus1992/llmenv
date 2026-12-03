//! The one-line description of a checkpoint that doctor shows, and the notice for the jobs that
//! gave up.

use std::path::Path;

use super::{Checkpoint, MAX_ATTEMPTS, PRUNE_DAYS};

/// The one notice for every checkpoint that used all its attempts. One line for the set keeps a
/// long outage from printing a line for each job at every session start (#4182). The files stay
/// in `folder`, because each holds a job that did not finish.
#[must_use]
pub(super) fn gave_up_notice(count: usize, folder: &Path) -> String {
    let jobs = if count == 1 { "job" } else { "jobs" };
    format!(
        "llmenv: {count} background {jobs} gave up after {MAX_ATTEMPTS} attempts. The checkpoint \
         files stay in {} for {PRUNE_DAYS} days. Fix: run `llmenv doctor`, then start the jobs \
         again.",
        folder.display()
    )
}

/// Doctor's description of one checkpoint: kind, age, attempts, phase, and what to read.
#[must_use]
pub(crate) fn describe(checkpoint: &Checkpoint, now: u64, log: &Path) -> String {
    let age = now.saturating_sub(checkpoint.started_at);
    format!(
        "{} started {} ago, {}/{MAX_ATTEMPTS} attempts, phase {}; log: {}",
        checkpoint.kind.as_str(),
        crate::util::time::format_age(std::time::Duration::from_secs(age)),
        checkpoint.attempts,
        checkpoint.phase,
        log.display()
    )
}
