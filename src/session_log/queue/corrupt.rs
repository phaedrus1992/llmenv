//! The job files of the queue folder that cannot be read.

use std::path::Path;

use super::pending::is_absent;
use crate::hook_run::checkpoint;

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

/// The one notice for the queued job files that cannot be read now and stay queued.
fn kept_notice(count: usize, example: &str) -> String {
    let files = if count == 1 { "file" } else { "files" };
    format!(
        "llmenv: {count} queued session log job {files} cannot be read now, so the {files} stay \
         queued. The first is {example}, and the llmenv log lists each one. Fix: run `llmenv \
         doctor` to check the permissions of the state folder."
    )
}

/// The job files of one pass that cannot be read. Each outcome gives one notice when the value is
/// dropped, with the count and the first path. The log keeps each file with its cause.
pub(super) struct CorruptJobs {
    removed: crate::agent_notice::Batch,
    stuck: crate::agent_notice::Batch,
    kept: crate::agent_notice::Batch,
    /// The job files that this pass removed.
    pub(super) files_removed: usize,
    /// The job files that this pass could not remove.
    pub(super) files_stuck: usize,
    /// The job files that this pass could not read and left in the queue.
    pub(super) files_kept: usize,
}

impl CorruptJobs {
    pub(super) fn new() -> Self {
        Self {
            removed: crate::agent_notice::Batch::new(corrupt_removed_notice),
            stuck: crate::agent_notice::Batch::new(corrupt_stuck_notice),
            kept: crate::agent_notice::Batch::new(kept_notice),
            files_removed: 0,
            files_stuck: 0,
            files_kept: 0,
        }
    }

    /// Remove a job file that the listing could not read, when its content is bad. A read that
    /// failed for another reason leaves the file queued and counted, and the pass goes on, so one
    /// file that never reads does not block the jobs behind it.
    pub(super) fn settle(&mut self, path: &Path, reason: &str) {
        match checkpoint::load(path) {
            // A checkpoint of another job kind is not a lost record of this queue.
            Err(e) if is_corrupt(&e) && is_other_kind(path) => {
                tracing::debug!(file = %path.display(), "a checkpoint of another job kind stays");
            }
            Err(e) if is_corrupt(&e) => {
                // The counts and the notice of this value record whether the file is gone.
                let _removed = self.drop_file(path, reason);
            }
            // Another process removed the file after the listing.
            Err(_) if is_absent(path) => {}
            Err(e) => {
                self.files_kept += 1;
                let example = path.display().to_string();
                self.kept.add(
                    format!("the queued session log job {example} cannot be read now: {e:#}"),
                    example,
                );
            }
            // The file reads now, so the next pass lists it as a job.
            Ok(_) => {}
        }
    }

    /// Remove a job file that cannot be read, and count it. Its record is lost. Returns whether the
    /// file is gone.
    #[must_use]
    pub(super) fn drop_file(&mut self, path: &Path, reason: &str) -> bool {
        let example = path.display().to_string();
        match checkpoint::complete(path) {
            Ok(()) => {
                self.files_removed += 1;
                self.removed.add(
                    format!("removed the queued session log record {example}: {reason}"),
                    example,
                );
                true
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
                false
            }
        }
    }
}

/// Whether a load error says that the content of the job file is bad: a size above the limit, text
/// that is not UTF-8, a file that is not a regular file, or JSON that does not parse. Any other
/// error is a failed read, and a retry can succeed.
pub(super) fn is_corrupt(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause.is::<serde_json::Error>()
            || cause
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::InvalidData)
    })
}

/// More bytes than any checkpoint holds. A file that reached the parse is smaller than the limit.
const PROBE_MAX_BYTES: u64 = 8 * 1024 * 1024;

/// Whether the file is JSON that names a job kind other than a transcript record. Another version
/// of llmenv, or a build next to the installed release, writes such a file into the shared
/// checkpoint folder, and this drain must not remove it.
pub(super) fn is_other_kind(path: &Path) -> bool {
    let Ok(Some(text)) = llmenv_paths::read_text_bounded(path, PROBE_MAX_BYTES) else {
        return false;
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return false;
    };
    value
        .get("kind")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|kind| kind != checkpoint::JobKind::SessionLogRecord.as_str())
}

/// The error for a job file that cannot be read, with the fix. The file stays queued.
pub(super) fn read_error(path: &Path, error: &anyhow::Error) -> anyhow::Error {
    anyhow::anyhow!(
        "cannot read the queued job {}: {error:#}. The job stays queued. Fix: run `llmenv doctor` \
         to check the state folder, then run the drain again.",
        path.display()
    )
}
