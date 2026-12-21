//! The error of a drain that ends with work left (#4556).

use super::super::Drained;

/// The error for a drain that ends with no failure and still leaves work: records that stay
/// queued, records that are lost, or job files that cannot be removed. A script that checks the
/// exit status then does not take the drain for a finished one. `None` when nothing is left.
///
/// `unreadable` is the count of job files that were removed because they cannot be read, and
/// `stuck_files` is the count of unreadable job files that cannot be removed. `left` is the count
/// of jobs in the queue after the drain.
pub(super) fn leftover(
    done: &Drained,
    unreadable: usize,
    stuck_files: usize,
    left: usize,
) -> Option<anyhow::Error> {
    let queued = left.saturating_sub(done.stuck + done.unremovable);
    let unremovable = stuck_files + done.unremovable + done.stuck;
    let mut parts = Vec::new();
    match queued {
        0 => {}
        1 => parts.push("1 record stays queued".to_string()),
        n => parts.push(format!("{n} records stay queued")),
    }
    match unreadable {
        0 => {}
        1 => parts.push("1 record is lost".to_string()),
        n => parts.push(format!("{n} records are lost")),
    }
    match unremovable {
        0 => {}
        1 => parts.push("1 job file cannot be removed".to_string()),
        n => parts.push(format!("{n} job files cannot be removed")),
    }
    if parts.is_empty() {
        return None;
    }
    Some(anyhow::anyhow!(
        "llmenv drain ended with work left: {}. Fix: run `llmenv drain` again, or run `llmenv \
         doctor` to check the state folder.",
        parts.join(", ")
    ))
}
