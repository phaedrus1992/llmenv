//! The pending transcript records of the queue folder (#4035).

use std::path::{Path, PathBuf};

use crate::hook_run::checkpoint::{self, Checkpoint, Entry, JobKind};

/// The pending transcript records, in the order they happened. A corrupt job file is removed with
/// a notice: it cannot be recorded, and leaving it would repeat that notice on every drain run.
/// A queue folder that cannot be read is an error, because "no jobs" there would read as success.
pub(super) fn pending_records(state_dir: &Path) -> anyhow::Result<Vec<(PathBuf, Checkpoint)>> {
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
            Entry::Unreadable(path, reason) => corrupt.drop_file(&path, &reason),
        }
    }
    // A record whose time cannot be read sorts last. It is still recorded, and the file order
    // keeps it stable between two runs.
    jobs.sort_by(|a, b| {
        a.0.unwrap_or(i128::MAX)
            .cmp(&b.0.unwrap_or(i128::MAX))
            .then_with(|| a.1.cmp(&b.1))
    });
    Ok(jobs
        .into_iter()
        .map(|(_, path, checkpoint)| (path, checkpoint))
        .collect())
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
}

impl CorruptJobs {
    fn new() -> Self {
        Self {
            removed: crate::agent_notice::Batch::new(corrupt_removed_notice),
            stuck: crate::agent_notice::Batch::new(corrupt_stuck_notice),
        }
    }

    /// Remove a job file that cannot be read, and count it. Its record is lost.
    fn drop_file(&mut self, path: &Path, reason: &str) {
        let example = path.display().to_string();
        match checkpoint::complete(path) {
            Ok(()) => self.removed.add(
                format!("removed the queued session log record {example}: {reason}"),
                example,
            ),
            Err(e) => self.stuck.add(
                format!(
                    "the queued session log record {example} cannot be read ({reason}) and its \
                     job file cannot be removed: {e:#}"
                ),
                example,
            ),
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
