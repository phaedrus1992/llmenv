//! The one-line description of a checkpoint that doctor shows, and the notice for the jobs that
//! gave up.

use std::path::Path;

use super::{Checkpoint, JobKind, MAX_ATTEMPTS, MAX_RESUMED_PER_START, PRUNE_DAYS};

/// Record the notices for the jobs that did not run: one for the jobs that gave up, and one for
/// the jobs that wait because a start runs at most [`MAX_RESUMED_PER_START`] of them.
pub(super) fn record_unrun_notices(gave_up: &[JobKind], waiting: usize, folder: &Path) {
    if !gave_up.is_empty() {
        crate::agent_notice::record_logged(gave_up_notice(gave_up, folder));
    }
    if waiting > 0 {
        crate::agent_notice::record_logged(format!(
            "llmenv: more than {MAX_RESUMED_PER_START} unfinished background jobs, so {waiting} \
             wait for the next session. Fix: finish or remove the older jobs with `llmenv doctor`."
        ));
    }
}

/// The one notice for every checkpoint that used all its attempts. One line for the set keeps a
/// long outage from printing a line for each job at every session start (#4182). The files stay
/// in `folder`, because each holds a job that did not finish. The notice names the kinds of job,
/// so the agent knows which part failed (#4233).
#[must_use]
pub(super) fn gave_up_notice(kinds: &[JobKind], folder: &Path) -> String {
    let count = kinds.len();
    let jobs = if count == 1 { "job" } else { "jobs" };
    let names: std::collections::BTreeSet<&str> = kinds.iter().map(|k| k.as_str()).collect();
    let names = names.into_iter().collect::<Vec<_>>().join(", ");
    format!(
        "llmenv: {count} background {jobs} ({names}) gave up after {MAX_ATTEMPTS} attempts. The \
         checkpoint files stay in {} for {PRUNE_DAYS} days. Fix: run `llmenv doctor` to check the \
         part that each kind names, then run `llmenv doctor --replay-jobs` to run the jobs again.",
        folder.display()
    )
}

/// The one notice for the jobs whose bumped checkpoint could not be saved. The cause of each job
/// is in the log (#4197).
#[must_use]
pub(super) fn not_saved_notice(count: usize, example: &str) -> String {
    let jobs = if count == 1 { "job" } else { "jobs" };
    format!(
        "llmenv: {count} background {jobs} not resumed, because the checkpoint cannot be saved. \
         The first is {example}, and the llmenv log lists each one. Fix: check the permissions \
         of the checkpoint folder."
    )
}

/// The one notice for the jobs that could not be started. The cause of each job is in the log
/// (#4197).
#[must_use]
pub(super) fn not_started_notice(count: usize, example: &str) -> String {
    let jobs = if count == 1 { "job" } else { "jobs" };
    format!(
        "llmenv: {count} background {jobs} not resumed, because the start failed. The first is \
         {example}, and the llmenv log lists each one with its cause. Fix: fix the cause in the \
         log, then start the jobs again."
    )
}

/// The one notice for the jobs that were removed because they can never run again (#4197).
#[must_use]
pub(crate) fn removed_notice(count: usize, example: &str) -> String {
    let jobs = if count == 1 { "job" } else { "jobs" };
    format!(
        "llmenv: removed {count} unfinished background {jobs} that cannot run again. The first \
         is {example}, and the llmenv log lists each one. Fix: none is needed. If a directory \
         was removed, start the {jobs} again in an existing directory."
    )
}

/// The one notice for the jobs that could not finish and were removed, so their work is lost. It
/// names a fix (#4217).
#[must_use]
pub(crate) fn failed_notice(count: usize, example: &str) -> String {
    let jobs = if count == 1 { "job" } else { "jobs" };
    format!(
        "llmenv: removed {count} background {jobs} that could not finish, so their work is lost. \
         The first is {example}, and the llmenv log lists each one. Fix: run `llmenv doctor` to \
         check the memory server and the state folder."
    )
}

/// The one notice for the jobs that cannot run again and whose checkpoint files could not be
/// removed (#4197).
#[must_use]
pub(crate) fn stuck_notice(count: usize, example: &str) -> String {
    let jobs = if count == 1 { "job" } else { "jobs" };
    format!(
        "llmenv: {count} background {jobs} cannot run again, and the checkpoint files could not \
         be removed. The first is {example}, and the llmenv log lists each one. Fix: run \
         `llmenv doctor` to check the state directory."
    )
}

/// Doctor's description of one checkpoint: kind, age, attempts, phase, and what to read.
#[must_use]
pub(crate) fn describe(checkpoint: &Checkpoint, now: u64, log: &Path) -> String {
    let failed = if checkpoint.is_exhausted() {
        " (failed: all attempts used)"
    } else {
        ""
    };
    format!(
        "{} started {}, {}/{MAX_ATTEMPTS} attempts{failed}, phase {}; log: {}",
        checkpoint.kind.as_str(),
        age_text(checkpoint.started_at, now),
        // An ended queued record that its drop could not remove holds one more than the cap.
        checkpoint.attempts.min(MAX_ATTEMPTS),
        checkpoint.phase,
        log.display()
    )
}

/// How long ago the job started. A start time later than now is named as clock skew rather than
/// shown as an age of zero (#4043).
fn age_text(started_at: u64, now: u64) -> String {
    let Some(age) = now.checked_sub(started_at) else {
        // The failed subtraction proves the start time is later than now.
        return format!(
            "{} ahead of the current time (clock skew)",
            crate::util::time::format_age(std::time::Duration::from_secs(
                started_at.saturating_sub(now)
            ))
        );
    };
    format!(
        "{} ago",
        crate::util::time::format_age(std::time::Duration::from_secs(age))
    )
}

#[cfg(test)]
mod tests {
    use super::age_text;
    use crate::util::time::format_age;
    use proptest::prelude::*;
    use std::time::Duration;

    proptest! {
        /// A start time at or before now reads as an age, and a later one names the skew. Neither
        /// branch shows an age of zero for a time in the future (#4043).
        #[test]
        fn age_text_names_the_age_or_the_skew(started_at in any::<u64>(), now in any::<u64>()) {
            let text = age_text(started_at, now);
            if started_at <= now {
                let age = format_age(Duration::from_secs(now - started_at));
                prop_assert_eq!(text, format!("{age} ago"));
            } else {
                let ahead = format_age(Duration::from_secs(started_at - now));
                prop_assert_eq!(&text, &format!("{ahead} ahead of the current time (clock skew)"));
                prop_assert!(!text.contains(" ago"), "{}", text);
            }
        }
    }
}
