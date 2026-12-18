//! The pending transcript records of the queue folder (#4035).

use std::path::{Path, PathBuf};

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
}

/// [`pending_records`], with the counts of the job files that cannot be read.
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
            Entry::Unreadable(path, _reason) if matches!(path.try_exists(), Ok(false)) => {}
            Entry::Unreadable(path, reason) => corrupt.drop_file(&path, &reason),
        }
    }
    let (removed, stuck) = (corrupt.files_removed, corrupt.files_stuck);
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
        removed,
        stuck,
    })
}

/// The one notice for the queued job files that were removed because they cannot be read (#4226).
/// The example is a path, because the notice spools to another project (#3507).
fn corrupt_removed_notice(count: usize, example: &str) -> String {
    let (records, are) = if count == 1 {
        ("record", "is")
    } else {
        ("records", "are")
    };
    format!(
        "llmenv: removed {count} queued session log {records} that cannot be read, so the \
         {records} {are} lost. The first is {example}, and the llmenv log lists each one. Fix: run \
         `llmenv doctor` to check the state folder."
    )
}

/// The one notice for the queued job files that cannot be read and cannot be removed (#4226).
fn corrupt_stuck_notice(count: usize, example: &str) -> String {
    let files = if count == 1 { "file" } else { "files" };
    format!(
        "llmenv: {count} queued session log job {files} cannot be read, and cannot be removed. \
         The first is {example}, and the llmenv log lists each one. Fix: run `llmenv doctor` to \
         check the state folder."
    )
}

/// The job files of one pass that cannot be read. Each outcome gives one notice when the value is
/// dropped, with the count and the first path. The log keeps each file with its cause.
struct CorruptJobs {
    removed: crate::agent_notice::Batch,
    stuck: crate::agent_notice::Batch,
    /// The job files that this pass removed.
    files_removed: usize,
    /// The job files that this pass could not remove.
    files_stuck: usize,
}

impl CorruptJobs {
    fn new() -> Self {
        Self {
            removed: crate::agent_notice::Batch::new(corrupt_removed_notice),
            stuck: crate::agent_notice::Batch::new(corrupt_stuck_notice),
            files_removed: 0,
            files_stuck: 0,
        }
    }

    /// Remove a job file that cannot be read, and count it. Its record is lost.
    fn drop_file(&mut self, path: &Path, reason: &str) {
        let example = path.display().to_string();
        match checkpoint::complete(path) {
            Ok(()) => {
                self.files_removed += 1;
                self.removed.add(
                    format!("removed the queued session log record {example}: {reason}"),
                    example,
                );
            }
            Err(e) => {
                self.files_stuck += 1;
                self.stuck.add(
                    format!(
                        "the queued session log record {example} cannot be read ({reason}) and \
                         its job file cannot be removed: {e:#}"
                    ),
                    example,
                );
            }
        }
    }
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
