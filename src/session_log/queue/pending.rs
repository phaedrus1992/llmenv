//! The pending transcript records of the queue folder (#4035).

use std::path::{Path, PathBuf};

use super::corrupt::{CorruptJobs, Tally};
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
    /// The job files that cannot be read, by outcome.
    pub(super) files: Tally,
}

/// [`pending_records`], with the counts of the job files that cannot be read. It also removes a
/// job file with bad content, so a caller holds the drain lock, or accepts that removal.
pub(super) fn pending_counted(state_dir: &Path) -> anyhow::Result<Scan> {
    let dir = checkpoint::dir_path(state_dir);
    let mut jobs: Vec<(Option<i128>, PathBuf, Checkpoint)> = Vec::new();
    // One notice for each outcome of the pass, not one for each corrupt file (#4226).
    let mut corrupt = CorruptJobs::new();
    let mut files = Tally::default();
    for entry in checkpoint::list(state_dir) {
        match entry {
            Entry::Ready(path, checkpoint) => {
                if checkpoint.kind == JobKind::SessionLogRecord {
                    let millis = event_millis(&checkpoint);
                    if millis.is_none() {
                        tracing::warn!(
                            file = %path.display(),
                            "a queued record has no readable event time, so it is sent last"
                        );
                    }
                    jobs.push((millis, path, checkpoint));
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
            Entry::Unreadable(path, _) if crate::hook_run::job_lock::finished(&path) => {}
            Entry::Unreadable(path, _) => files.add(corrupt.settle(&path)),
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
    Ok(Scan { jobs, files })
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
