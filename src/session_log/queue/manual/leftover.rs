//! The error of a drain that ends with work left (#4556).

use super::super::Drained;
use super::super::pending::Scan;

/// The job files of the queue folder that cannot be read, by what happened to each.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Files {
    /// Removed, so their records are lost.
    pub(super) lost: usize,
    /// Cannot be removed.
    pub(super) stuck: usize,
    /// Cannot be read now, and left in the queue.
    pub(super) kept: usize,
}

impl Files {
    /// The counts of one read of the queue folder. A file that the read removed is lost.
    pub(super) fn of(scan: &Scan) -> Self {
        Self {
            lost: scan.removed,
            stuck: scan.stuck,
            kept: scan.kept,
        }
    }
}

/// The error for a drain that ends with no failure and still leaves work: records that stay
/// queued, records that are lost, or job files that cannot be removed. A script that checks the
/// exit status then does not take the drain for a finished one. `None` when nothing is left.
///
/// `files` counts the job files that cannot be read. `left` is the count of jobs in the queue
/// after the drain.
pub(super) fn leftover(done: &Drained, files: Files, left: usize) -> Option<anyhow::Error> {
    let queued = left.saturating_sub(done.stuck + done.unremovable);
    let unremovable = files.stuck + done.unremovable + done.stuck;
    let mut parts = Vec::new();
    match queued {
        0 => {}
        1 => parts.push("1 record stays queued".to_string()),
        n => parts.push(format!("{n} records stay queued")),
    }
    match files.lost {
        0 => {}
        1 => parts.push("1 record is lost".to_string()),
        n => parts.push(format!("{n} records are lost")),
    }
    match files.kept {
        0 => {}
        1 => parts.push("1 job file cannot be read".to_string()),
        n => parts.push(format!("{n} job files cannot be read")),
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
