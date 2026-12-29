//! The counts and the error of a drain that ends with work left (#4556).

use super::super::Drained;
use super::super::corrupt::Tally;
use super::unrecorded;

/// The job files that cannot be removed: unreadable ones, and the jobs of a drain whose file stays
/// after a record or after a removal. The report and the error both use this count.
pub(super) fn unremovable(done: &Drained, files: Tally) -> usize {
    files.stuck + done.unremovable + done.stuck
}

/// `n` and the matching phrase, or `None` when `n` is 0.
fn part(n: usize, one: &str, many: &str) -> Option<String> {
    match n {
        0 => None,
        1 => Some(format!("1 {one}")),
        n => Some(format!("{n} {many}")),
    }
}

/// The error for a drain that ends with no failure and still leaves work: records that stay
/// queued, records that are lost or removed with no write, or job files that cannot be read or
/// removed. A script that checks
/// the exit status then does not take the drain for a finished one. `None` when nothing is left.
///
/// `files` counts the job files that cannot be read. `left` is the count of jobs in the queue
/// after the drain.
pub(super) fn leftover(done: &Drained, files: Tally, left: usize) -> Option<anyhow::Error> {
    let because = if done.paused {
        "memory writes are paused, so "
    } else {
        ""
    };
    let parts: Vec<String> = [
        part(
            unrecorded(done, left),
            "record stays queued",
            "records stay queued",
        )
        .map(|text| format!("{because}{text}")),
        part(files.removed, "record is lost", "records are lost"),
        part(
            done.removed,
            "record is removed with no write",
            "records are removed with no write",
        ),
        part(
            files.kept,
            "job file cannot be read",
            "job files cannot be read",
        ),
        part(
            unremovable(done, files),
            "job file cannot be removed",
            "job files cannot be removed",
        ),
    ]
    .into_iter()
    .flatten()
    .collect();
    if parts.is_empty() {
        return None;
    }
    Some(anyhow::anyhow!(
        "llmenv drain ended with work left: {}. Fix: run `llmenv drain` again later, or run \
         `llmenv doctor` to check the state folder.",
        parts.join(", ")
    ))
}
