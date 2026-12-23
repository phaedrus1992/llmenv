//! The pending transcript records of the queue folder (#4035).

use std::path::{Path, PathBuf};

use super::corrupt::{CorruptJobs, FileFate};
use crate::hook_run::checkpoint::{self, Checkpoint, Entry, JobKind};

/// The pending transcript records, in the order they happened. A corrupt job file is removed with
/// a notice: it cannot be recorded, and leaving it would repeat that notice on every drain run.
/// A queue folder that cannot be read is an error, because "no jobs" there would read as success.
#[cfg(test)]
pub(super) fn pending_records(state_dir: &Path) -> anyhow::Result<Vec<(PathBuf, Checkpoint)>> {
    pending_counted(state_dir).map(|scan| scan.jobs)
}

/// What one pass over the queue folder found.
pub(super) struct Scan {
    /// The pending records, in the order they happened.
    pub(super) jobs: Vec<(PathBuf, Checkpoint)>,
    /// The job files that the pass removed because they cannot be read.
    pub(super) removed: usize,
    /// The job files that cannot be read and cannot be removed.
    pub(super) stuck: usize,
    /// The job files that cannot be read now, and stay in the queue.
    pub(super) kept: usize,
}

/// [`pending_records`], with the counts of the job files that cannot be read. It also removes a
/// job file with bad content, so a caller holds the drain lock, or accepts that removal.
pub(super) fn pending_counted(state_dir: &Path) -> anyhow::Result<Scan> {
    let dir = checkpoint::dir_path(state_dir);
    let mut jobs: Vec<(Option<i128>, PathBuf, Checkpoint)> = Vec::new();
    // One notice for each outcome of the pass, not one for each corrupt file (#4226).
    let mut corrupt = CorruptJobs::new();
    for entry in checkpoint::list(state_dir) {
        match entry {
            Entry::Ready(path, checkpoint) => {
                if checkpoint.kind == JobKind::SessionLogRecord {
                    jobs.push((event_millis(&checkpoint), path, checkpoint));
                }
            }
            Entry::Unreadable(path, reason) if path == dir => {
                return Err(anyhow::anyhow!(
                    "cannot read the transcript queue {}: {reason}",
                    dir.display()
                ));
            }
            // A job file that another process removed between the listing and the read is not
            // corrupt. A record child or the prune removes finished jobs at any time.
            Entry::Unreadable(path, _) if is_absent(&path) => {}
            Entry::Unreadable(path, _) => {
                // The counts of `corrupt` hold the fate of the file. A removed job leaves no
                // lock file behind.
                if corrupt.settle(&path) == FileFate::Removed {
                    crate::hook_run::job_lock::remove_if_finished(&path);
                }
            }
        }
    }
    // A record whose time cannot be read sorts last. It is still recorded, and the file order
    // keeps it stable between two runs.
    jobs.sort_by(|a, b| {
        a.0.unwrap_or(i128::MAX)
            .cmp(&b.0.unwrap_or(i128::MAX))
            .then_with(|| a.1.cmp(&b.1))
    });
    let jobs = jobs
        .into_iter()
        .map(|(_, path, checkpoint)| (path, checkpoint))
        .collect();
    Ok(Scan {
        jobs,
        removed: corrupt.files_removed,
        stuck: corrupt.files_stuck,
        kept: corrupt.files_kept,
    })
}

/// The event time in the checkpoint, in milliseconds, or `None` when it cannot be read.
pub(super) fn event_millis(checkpoint: &Checkpoint) -> Option<i128> {
    checkpoint
        .inputs
        .get("event")?
        .get("ts")?
        .as_str()?
        .parse::<jiff::Timestamp>()
        .ok()
        .map(|ts| i128::from(ts.as_millisecond()))
}

/// Whether the path is confirmed absent. A stat error is not a confirmed absence, and is logged.
pub(super) fn is_absent(path: &Path) -> bool {
    crate::hook_run::job_lock::finished(path)
}
